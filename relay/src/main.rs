// horizon-relay — свой туннель-релей для мультиплеера launcher21 (self-hosted, open source).
// Один бинарник, ноль зависимостей, работает на любой VPS.
//
// Протокол (текстовые строки, \n):
//   ХОСТ:   подключается к :listen и шлёт "HOST <token>"
//           релей: выделяет публичный порт, отвечает "OK <pubhost> <pubport>"
//           на каждого гостя релей присылает "OPEN" (канал HOST-соединения)
//   ГОСТЬ:  соединяется с <pubhost>:<pubport> (обычное Direct Connect в Minecraft)
//   ХОСТ:   после каждого "OPEN" открывает второе соединение и шлёт "DATA <token>"
//           релей отвечает "READY" и сращивает потоки гость↔хост
//   Пинг:   "PING" → "PONG" (держать NAT-маппинг живым)
//
// Запуск: horizon-relay --listen 3567 --ports 20000-21000 --public vps.example.com
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

struct Room {
    open_tx: Sender<()>,
    guests: Arc<Mutex<VecDeque<TcpStream>>>,
    alive: Arc<AtomicBool>,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |k: &str| -> Option<String> {
        args.iter().position(|a| a == k).and_then(|i| args.get(i + 1).cloned())
    };
    let listen_port: u16 = arg("--listen").and_then(|v| v.parse().ok()).unwrap_or(3567);
    let public: Option<String> = arg("--public");
    let ports = arg("--ports").unwrap_or_else(|| "20000-21000".into());
    let (lo, hi) = match ports.split_once('-') {
        Some((a, b)) => (a.parse().unwrap_or(20000u16), b.parse().unwrap_or(21000u16)),
        None => (20000, 21000),
    };
    let rooms: Arc<Mutex<HashMap<String, Room>>> = Arc::new(Mutex::new(HashMap::new()));
    let used: Arc<Mutex<Vec<u16>>> = Arc::new(Mutex::new(vec![]));

    let listener = match TcpListener::bind(("0.0.0.0", listen_port)) {
        Ok(l) => l,
        Err(e) => { eprintln!("cannot bind :{} — {}", listen_port, e); std::process::exit(1); }
    };
    println!("horizon-relay 0.3.0: control :{}, guest ports {}-{}, public {:?}",
        listen_port, lo, hi, public);
    for stream in listener.incoming() {
        let Ok(s) = stream else { continue };
        let rooms2 = rooms.clone();
        let used2 = used.clone();
        let public2 = public.clone();
        let (lo2, hi2) = (lo, hi);
        thread::spawn(move || handle_conn(s, rooms2, used2, public2, lo2, hi2));
    }
}

fn handle_conn(stream: TcpStream, rooms: Arc<Mutex<HashMap<String, Room>>>,
               used: Arc<Mutex<Vec<u16>>>, public: Option<String>, lo: u16, hi: u16) {
    let Ok(w) = stream.try_clone() else { return };
    let mut w = w;
    let Ok(r) = stream.try_clone() else { return };
    let mut rd = BufReader::new(r);
    let mut line = String::new();
    if rd.read_line(&mut line).unwrap_or(0) == 0 { return; }
    let parts: Vec<&str> = line.split_whitespace().collect();
    match parts.first().copied() {
        Some("HOST") => {
            let token = parts.get(1).copied().unwrap_or("").to_string();
            if token.is_empty() { let _ = writeln!(w, "ERR empty token"); return; }
            // публичный порт для гостей
            let mut l: Option<TcpListener> = None;
            let mut port = 0u16;
            for p in lo..=hi {
                if used.lock().unwrap().contains(&p) { continue; }
                if let Ok(lis) = TcpListener::bind(("0.0.0.0", p)) {
                    l = Some(lis); port = p; break;
                }
            }
            let Some(l) = l else { let _ = writeln!(w, "ERR no free ports"); return; };
            used.lock().unwrap().push(port);
            let pubhost = public.unwrap_or_else(|| {
                stream.local_addr().map(|a| a.ip().to_string()).unwrap_or_default()
            });
            if writeln!(w, "OK {} {}", pubhost, port).is_err() { return; }
            println!("room {}: guest port {} (host {})", &token[..token.len().min(8)], port, pubhost);

            let (tx, rx) = channel::<()>();
            let alive = Arc::new(AtomicBool::new(true));
            let guests = Arc::new(Mutex::new(VecDeque::new()));
            rooms.lock().unwrap().insert(token.clone(),
                Room { open_tx: tx.clone(), guests: guests.clone(), alive: alive.clone() });

            // писатель OPEN (умирает вместе с rx, когда канал закрыт)
            let mut w2 = stream.try_clone().ok().unwrap();
            thread::spawn(move || {
                for _ in rx {
                    if writeln!(w2, "OPEN").is_err() { break; }
                }
            });
            // accept-поток публичного порта: каждый гость в очередь + OPEN
            let alive2 = alive.clone();
            let tx2 = tx.clone();
            thread::spawn(move || {
                let _ = l.set_nonblocking(true);
                while alive2.load(Ordering::Relaxed) {
                    match l.accept() {
                        Ok((s, _)) => {
                            guests.lock().unwrap().push_back(s);
                            if tx2.send(()).is_err() { break; }
                        }
                        Err(_) => thread::sleep(Duration::from_millis(120)),
                    }
                }
            });
            // чтение управляющего канала: PING/EOF
            loop {
                line.clear();
                match rd.read_line(&mut line) { Ok(0) | Err(_) => break, Ok(_) => {} }
                if line.trim() == "PING" { let _ = writeln!(w, "PONG"); }
            }
            alive.store(false, Ordering::Relaxed);
            rooms.lock().unwrap().remove(&token);
            used.lock().unwrap().retain(|&p| p != port);
            println!("room {} closed", &token[..token.len().min(8)]);
        }
        Some("DATA") => {
            let token = parts.get(1).copied().unwrap_or("").to_string();
            let room = rooms.lock().unwrap().get(&token)
                .map(|r| (r.guests.clone(), r.alive.clone()));
            let Some((guests, alive)) = room else {
                let _ = writeln!(w, "ERR no room"); return;
            };
            // ждём гостя (OPEN приходит раньше DATA, но на всякий случай подождём 5 c)
            let mut guest: Option<TcpStream> = None;
            for _ in 0..50 {
                if let Some(g) = guests.lock().unwrap().pop_front() { guest = Some(g); break; }
                if !alive.load(Ordering::Relaxed) { break; }
                thread::sleep(Duration::from_millis(100));
            }
            let Some(g) = guest else { let _ = writeln!(w, "ERR no guest"); return; };
            let _ = writeln!(w, "READY");
            pipe(g, stream);
        }
        _ => {}
    }
}

fn pipe(a: TcpStream, b: TcpStream) {
    let a2 = a.try_clone().ok();
    let b2 = b.try_clone().ok();
    if let Some(a2) = a2 {
        thread::spawn(move || { let _ = std::io::copy(&mut &a2, &mut &b); });
    }
    if let Some(b2) = b2 {
        thread::spawn(move || { let _ = std::io::copy(&mut &b2, &mut &a); });
    }
}
