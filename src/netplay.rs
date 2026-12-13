// netplay.rs — игра с друзьями без лишних телодвижений.
// Когда игрок в Minecraft жмёт «Открыть для сети», интегрированный сервер
// открывает локальный TCP-порт. Лаунчер замечает новый LISTENING-порт процесса
// игры и за секунду собирает приглашение:
//   • друзья в той же Wi-Fi сети: <LAN-IP>:<порт>;
//   • друзья из интернета: либо туннель horizon-relay (если задан relay_addr),
//     либо <публичный-IP>:<порт> (тогда на роутере нужен проброс порта).
// Приглашение:
//   1) печатается в лог лаунчера (статусная строка = «ссылка пришла»);
//   2) пишется в <game>/horizonlink/invite.json — его читает HorizonCore (26.x)
//      и присылает ссылку прямо в чат Minecraft (клик — копирование);
//      для остальных версий в чате линк появится с пер-версионными сборками
//      HorizonLink (дорожная карта), лаунчер-приглашение работает везде.
// Гостям ничего ставить не надо: обычное «Прямое подключение» по адресу.
use crate::core::*;
use crate::core::SharedCore;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpStream, UdpSocket};
use std::path::PathBuf;
use std::time::Duration;

const POLL_MS: u64 = 800;
const MAX_WATCH_SECS: u64 = 60 * 60 * 8;
const RELAY_DEF_PORT: u16 = 3567;

/// Запустить поток-наблюдатель за портами процесса игры (вызывается из launch()).
pub fn start_lan_watch(core: SharedCore, pid: u32, game_dir: PathBuf, version: String) {
    std::thread::spawn(move || watch_loop(core, pid, game_dir, version));
}

fn watch_loop(core: SharedCore, pid: u32, game_dir: PathBuf, version: String) {
    let lan_on = { let c = core.lock().unwrap(); c.cfg.lan_invite };
    if !lan_on { return; }
    let baseline = listening_ports(pid);
    let mut seen: HashSet<u16> = baseline.iter().copied().collect();
    let t0 = std::time::Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(POLL_MS));
        let running = core.lock().map(|c| c.game_running).unwrap_or(false);
        if !running || t0.elapsed().as_secs() > MAX_WATCH_SECS { return; }
        let now = listening_ports(pid);
        let mut fresh: Vec<u16> = vec![];
        for p in &now {
            if !seen.contains(p) { fresh.push(*p); }
            seen.insert(*p);
        }
        for port in fresh {
            handle_lan_port(&core, port, &game_dir, &version);
        }
    }
}

/// Все LISTENING TCP-порты процесса (std-only).
#[cfg(unix)]
fn listening_ports(pid: u32) -> Vec<u16> {
    // inode → порт из /proc/net/tcp{,6}
    let mut inode_port: std::collections::HashMap<String, u16> = std::collections::HashMap::new();
    for f in ["/proc/net/tcp", "/proc/net/tcp6"] {
        if let Ok(s) = std::fs::read_to_string(f) {
            for line in s.lines().skip(1) {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() > 9 && cols[3] == "0A" {
                    if let Some(port) = cols[1].rsplit(':').next().and_then(|p| u16::from_str_radix(p, 16).ok()) {
                        inode_port.insert(cols[9].to_string(), port);
                    }
                }
            }
        }
    }
    if inode_port.is_empty() { return vec![]; }
    let mut out: Vec<u16> = vec![];
    let fd_dir = format!("/proc/{}/fd", pid);
    if let Ok(rd) = std::fs::read_dir(&fd_dir) {
        for e in rd.flatten() {
            if let Ok(link) = std::fs::read_link(e.path()) {
                let s = link.to_string_lossy().to_string();
                if let Some(rest) = s.strip_prefix("socket:[") {
                    let ino = rest.trim_end_matches(']');
                    if let Some(p) = inode_port.get(ino) {
                        if !out.contains(p) { out.push(*p); }
                    }
                }
            }
        }
    }
    out
}

#[cfg(windows)]
fn listening_ports(pid: u32) -> Vec<u16> {
    let mut cmd = std::process::Command::new("netstat");
    cmd.args(["-ano", "-p", "TCP"]);
    crate::util::no_window(&mut cmd);
    let Ok(out) = cmd.output() else { return vec![] };
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let mut outv: Vec<u16> = vec![];
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        // TCP    0.0.0.0:25565    0.0.0.0:0    LISTENING    12345
        if cols.len() >= 5 && cols[0] == "TCP" && cols[3] == "LISTENING"
            && cols[4] == pid.to_string() {
            if let Some(port) = cols[1].rsplit(':').next().and_then(|p| p.parse::<u16>().ok()) {
                if !outv.contains(&port) { outv.push(port); }
            }
        }
    }
    outv
}

/// Сборка и публикация приглашения для открывшегося порта.
fn handle_lan_port(core: &SharedCore, port: u16, game_dir: &PathBuf, version: &str) {
    let (relay_addr, _lan_on) = {
        let c = core.lock().unwrap();
        (c.cfg.relay_addr.trim().to_string(), c.cfg.lan_invite)
    };
    say(core, &format!("[LAN] Minecraft открыл локальный порт {} (Открыть для сети)", port));
    let lan_ip = local_lan_ip();
    let pub_ip = public_ip();
    let tunnel = if relay_addr.is_empty() { None } else {
        match relay_host(core, &relay_addr, port) {
            Some(ep) => Some(ep),
            None => { say(core, "[LAN] horizon-relay недоступен — использую прямое подключение по IP"); None }
        }
    };
    let best: String;
    let note: String;
    if let Some(t) = &tunnel {
        best = t.clone();
        note = "relay-туннель: работает без проброса портов".into();
    } else if !pub_ip.is_empty() {
        best = format!("{}:{}", pub_ip, port);
        note = "прямое подключение: на роутере хоста может понадобиться проброс порта (или настройте relay_addr)".into();
    } else {
        best = format!("127.0.0.1:{}", port);
        note = "публичный IP не определён: друзья в той же сети могут подключиться по LAN-адресу".into();
    }
    let inv = serde_json::json!({
        "version": version,
        "port": port,
        "lan": if lan_ip.is_empty() { serde_json::Value::Null } else { serde_json::json!(format!("{}:{}", lan_ip, port)) },
        "public": if pub_ip.is_empty() { serde_json::Value::Null } else { serde_json::json!(format!("{}:{}", pub_ip, port)) },
        "tunnel": tunnel.clone().map(serde_json::Value::String).unwrap_or(serde_json::Value::Null),
        "best": best,
        "note": note,
        "ts": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs()).unwrap_or(0),
    });
    let dir = game_dir.join("horizonlink");
    crate::util::mkdir_p(&dir);
    let p = dir.join("invite.json");
    let ok = std::fs::write(&p, serde_json::to_string_pretty(&inv).unwrap_or_default()).is_ok();
    if !lan_ip.is_empty() {
        say(core, &format!("[LAN] Приглашение для друзей в той же Wi-Fi сети: {}:{}", lan_ip, port));
    }
    match &tunnel {
        Some(t) => say(core, &format!("[LAN] Приглашение для друзей из интернета: {} (туннель, ничего пробрасывать не нужно)", t)),
        None if !pub_ip.is_empty() => say(core, &format!("[LAN] Приглашение для друзей из интернета: {}:{} (проверьте проброс порта)", pub_ip, port)),
        None => say(core, "[LAN] Публичный IP не определён — друзья в той же сети могут подключиться по LAN-адресу выше"),
    }
    if ok {
        say(core, &format!("[LAN] Инвайт сохранён: {} (HorizonCore пришлёт ссылку в чат игры на 26.x)", p.display()));
    }
}

/// LAN-IP машины: UDP-connect к внешнему адресу, локальный адрес сокета.
fn local_lan_ip() -> String {
    let Ok(s) = UdpSocket::bind("0.0.0.0:0") else { return String::new() };
    if s.connect("1.1.1.1:80").is_err() { return String::new(); }
    s.local_addr().map(|a| a.ip().to_string()).unwrap_or_default()
}

fn public_ip() -> String {
    let net = crate::net::Net::short();
    for _ in 0..2 {
        if let Ok(b) = net.http_get("https://api.ipify.org") {
            let s = String::from_utf8_lossy(&b).trim().to_string();
            if !s.is_empty() && s.len() < 64 { return s; }
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    String::new()
}

// ---------------------------------------------------------------- relay client
/// Подключиться к своему horizon-relay как хост: регистрируем MC-порт,
/// получаем публичный endpoint для друзей и держим мост DATA↔127.0.0.1:mc_port.
/// Протокол (строки \n): HOST <token> → OK <pubhost> <pubport>; по каждому
/// гостю релей присылает OPEN, мы отвечаем соединением DATA <token> → READY.
fn relay_host(core: &SharedCore, relay_addr: &str, mc_port: u16) -> Option<String> {
    let (host, cport) = match relay_addr.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().unwrap_or(RELAY_DEF_PORT)),
        None => (relay_addr.to_string(), RELAY_DEF_PORT),
    };
    let stream = TcpStream::connect((host.as_str(), cport)).ok()?;
    let mut w = stream.try_clone().ok()?;
    let token = crate::util::random_hex(12);
    writeln!(w, "HOST {}", token).ok()?;
    let mut rd = BufReader::new(stream);
    let mut line = String::new();
    rd.read_line(&mut line).ok()?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    if cols.len() >= 3 && cols[0] == "OK" {
        let endpoint = format!("{}:{}", cols[1], cols[2]);
        let ctrl = rd.get_ref().try_clone().ok()?;
        let rh = host.clone();
        let rp = cport;
        std::thread::spawn(move || relay_bridge(ctrl, rh, rp, mc_port));
        say(core, &format!("[LAN] Туннель через {} поднят (токен {})", relay_addr, token));
        return Some(endpoint);
    }
    None
}

/// Мост: читаем OPEN от релея, поднимаем DATA-соединение и пипим его к MC-порту.
fn relay_bridge(ctrl: TcpStream, rh: String, rp: u16, mc_port: u16) {
    let mut rd = BufReader::new(ctrl);
    loop {
        let mut line = String::new();
        match rd.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if line.trim().starts_with("OPEN") {
            let Ok(ds) = TcpStream::connect((rh.as_str(), rp)) else { return };
            let mut dw = ds.try_clone().ok().unwrap();
            if writeln!(dw, "DATA").is_err() { return; }
            let mut dr = BufReader::new(ds.try_clone().ok().unwrap());
            let mut ok_line = String::new();
            if dr.read_line(&mut ok_line).is_err() { return; }
            if !ok_line.trim().starts_with("READY") { return; }
            if let Ok(mc) = TcpStream::connect(("127.0.0.1", mc_port)) {
                pipe(ds, mc);
            }
        }
    }
}

/// Двусторонняя перекачка TCP (по потоку в каждую сторону).
fn pipe(a: TcpStream, b: TcpStream) {
    let a2 = a.try_clone().ok();
    let b2 = b.try_clone().ok();
    if let Some(a2) = a2 {
        std::thread::spawn(move || { let _ = std::io::copy(&mut &a2, &mut &b); });
    }
    if let Some(b2) = b2 {
        std::thread::spawn(move || { let _ = std::io::copy(&mut &b2, &mut &a); });
    }
}
