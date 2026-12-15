// net.rs — HTTP layer (ureq + rustls, bundled CA roots => zero system deps)
use std::path::Path;
use std::time::Duration;

#[derive(Clone)]
pub struct Net {
    pub agent: ureq::Agent,
}

impl Net {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .user_agent("launcher21/5.1 (Rust; linux+windows)")
            .timeout_connect(Duration::from_secs(20))
            .timeout_read(Duration::from_secs(120))
            .timeout_write(Duration::from_secs(120))
            .build();
        Net { agent }
    }

    /// Short-timeout agent for catalog API/page calls: a dead or blocked
    /// source must surface as an error in seconds, not hang the tab in an
    /// endless spinner. Big file downloads keep using the regular agent.
    pub fn short() -> Self {
        let agent = ureq::AgentBuilder::new()
            .user_agent("launcher21/5.1 (Rust; linux+windows)")
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(25))
            .build();
        Net { agent }
    }

    /// Extra-short agent for the LOCAL skin service: the Horizon engine blocks
    /// on skinsrv answers (discovery, profiles, textures). Every upstream
    /// fetch skinsrv makes must fail fast (seconds), otherwise a slow ely.by
    /// freezes the game — the player gets stuck in a chunk and crashes out.
    /// v5.1.4: skinsrv no longer uses Net::new() (120s read timeout!) anywhere.
    pub fn skin() -> Self {
        let agent = ureq::AgentBuilder::new()
            .user_agent("launcher21/5.1 (Rust; linux+windows)")
            .timeout_connect(Duration::from_secs(4))
            .timeout(Duration::from_secs(8))
            .build();
        Net { agent }
    }

    pub fn http_get(&self, url: &str) -> Result<Vec<u8>, String> {
        match self.agent.get(url).call() {
            Ok(r) => read_all(r),
            Err(e) => Err(format!("{}", e)),
        }
    }

    /// v5.3.8: HARD DEADLINE for catalog requests. ureq's timeout() does not
    /// cover DNS resolution (std::net::ToSocketAddrs blocks without any
    /// timeout), so a stuck resolver — the real-world cause of "a catalog tab
    /// sits on Loading forever" — used to hang the search thread for minutes.
    /// The call now runs on a helper thread and is abandoned after `secs`
    /// seconds with a clear error; the abandoned thread finishes (or leaks)
    /// harmlessly in the background.
    pub fn http_get_watchdog(&self, url: &str, secs: u64) -> Result<Vec<u8>, String> {
        let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<u8>, String>>();
        let agent = self.agent.clone();
        let url = url.to_string();
        std::thread::Builder::new().name("l21-get".into()).spawn(move || {
            let res = match agent.get(&url).call() {
                Ok(r) => read_all(r),
                Err(e) => Err(format!("{}", e)),
            };
            let _ = tx.send(res);
        }).map_err(|e| format!("spawn: {}", e))?;
        match rx.recv_timeout(std::time::Duration::from_secs(secs)) {
            Ok(res) => res,
            Err(_) => Err(format!(
                "no answer in {}s (the source or your DNS may be stuck) — try again", secs)),
        }
    }

    /// v5.3.8: watchdog variant of http_get_headers (CurseForge API + CDN).
    pub fn http_get_headers_watchdog(&self, url: &str, headers: &[(&str, &str)], secs: u64) -> Result<Vec<u8>, String> {
        let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<u8>, String>>();
        let agent = self.agent.clone();
        let url = url.to_string();
        let hdrs: Vec<(String, String)> = headers.iter()
            .map(|(k, v)| (k.to_string(), v.to_string())).collect();
        std::thread::Builder::new().name("l21-get".into()).spawn(move || {
            let mut req = agent.get(&url);
            for (k, v) in &hdrs { req = req.set(k, v); }
            let res = match req.call() {
                Ok(r) => read_all(r),
                Err(e) => Err(format!("{}", e)),
            };
            let _ = tx.send(res);
        }).map_err(|e| format!("spawn: {}", e))?;
        match rx.recv_timeout(std::time::Duration::from_secs(secs)) {
            Ok(res) => res,
            Err(_) => Err(format!(
                "no answer in {}s (the source or your DNS may be stuck) — try again", secs)),
        }
    }

    pub fn http_get_headers(&self, url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>, String> {
        let mut req = self.agent.get(url);
        for (k, v) in headers { req = req.set(k, v); }
        match req.call() {
            Ok(r) => read_all(r),
            Err(e) => Err(format!("{}", e)),
        }
    }

    pub fn http_post_json(&self, url: &str, body: &str) -> Result<Vec<u8>, String> {
        match self.agent.post(url)
            .set("Content-Type", "application/json")
            .send_string(body)
        {
            Ok(r) => read_all(r),
            Err(e) => Err(format!("{}", e)),
        }
    }

    /// Download to file with progress callback (done, total). Retries x3.
    pub fn http_download(&self, url: &str, dest: &Path, label: &str,
                         progress: &dyn Fn(f64, &str)) -> Result<(), String> {
        self.http_download_headers(url, dest, label, &[], progress)
    }

    /// v5.1.6: download with a LONG idle window — the 77 MB engine archive on
    /// a slow connection must not die with the catalog's 35 s timeout. A 75 s
    /// read-idle window + 4 attempts (the caller retries) makes the first run
    /// survive flaky networks; no internal retry loop (caller controls it).
    pub fn http_download_long(&self, url: &str, dest: &Path, label: &str,
                              progress: &dyn Fn(f64, &str)) -> Result<(), String> {
        self.http_download_with_agent(url, dest, label, &[],
            ureq::AgentBuilder::new()
                .user_agent("launcher21/5.1 (Rust; linux+windows)")
                .timeout_connect(Duration::from_secs(15))
                .timeout_read(Duration::from_secs(75))
                .timeout_write(Duration::from_secs(75))
                .build(), progress)
    }

    /// Download with extra request headers (e.g. CurseForge x-api-key). Retries x3.
    /// v5.1.5: dedicated download agent — a stalled CDN connection now errors
    /// after ~35s instead of 120s (3 retries used to hang an item for 6
    /// minutes); progress reports MB + speed (throttled, so the UI thread is
    /// not flooded); errors name the host so a blocked CDN is obvious.
    pub fn http_download_headers(&self, url: &str, dest: &Path, label: &str,
                                 headers: &[(&str, &str)],
                                 progress: &dyn Fn(f64, &str)) -> Result<(), String> {
        let dl_agent = ureq::AgentBuilder::new()
            .user_agent("launcher21/5.1 (Rust; linux+windows)")
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(35))
            .timeout_write(Duration::from_secs(35))
            .build();
        self.http_download_with_agent(url, dest, label, headers, dl_agent, progress)
    }

    fn http_download_with_agent(&self, url: &str, dest: &Path, label: &str,
                                headers: &[(&str, &str)],
                                dl_agent: ureq::Agent,
                                progress: &dyn Fn(f64, &str)) -> Result<(), String> {
        if let Some(par) = dest.parent() { crate::util::mkdir_p(par); }
        let host = url.split("//").nth(1).unwrap_or(url)
            .split('/').next().unwrap_or(url).to_string();
        let mut last_err = String::new();
        for _attempt in 0..3 {
            let mut req = dl_agent.get(url);
            for (k, v) in headers { req = req.set(k, v); }
            req = req.set("User-Agent", "launcher21/5.1");
            match req.call() {
                Ok(mut r) => {
                    let total = r.header("Content-Length")
                        .and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                    use std::io::Read;
                    let mut reader = r.into_reader();
                    let mut out = match std::fs::File::create(dest) {
                        Ok(f) => f, Err(e) => return Err(format!("create file: {}", e)),
                    };
                    let mut done: u64 = 0;
                    let mut buf = [0u8; 65536];
                    let mut ok = true;
                    let t0 = std::time::Instant::now();
                    let mut last_report = t0;
                    let mut last_p = -1.0_f64;
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                use std::io::Write;
                                if out.write_all(&buf[..n]).is_err() { ok = false; break; }
                                done += n as u64;
                                let now = std::time::Instant::now();
                                // report at most ~4x per second or on a 1% step
                                if now.duration_since(last_report).as_millis() >= 250
                                    || (total > 0 && (done as f64 / total as f64) - last_p > 0.01)
                                {
                                    last_report = now;
                                    let secs = now.duration_since(t0).as_secs_f64().max(0.05);
                                    let mb = done as f64 / (1 << 20) as f64;
                                    let speed = mb / secs;
                                    let frac = if total > 0 { done as f64 / total as f64 }
                                               else { (secs * 0.1).min(0.95) };
                                    progress(frac, &format!("{} · {:.1} MB · {:.1} MB/s", label, mb, speed));
                                    last_p = if total > 0 { frac } else { last_p };
                                }
                            }
                            Err(e) => { last_err = format!("{}: read: {}", host, e); ok = false; break; }
                        }
                    }
                    if ok {
                        use std::io::Write;
                        let _ = out.flush();
                        return Ok(());
                    }
                }
                Err(e) => { last_err = format!("{}: {}", host, e); }
            }
            std::thread::sleep(Duration::from_millis(700));
        }
        Err(last_err)
    }
}

fn read_all(r: ureq::Response) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut buf = Vec::new();
    match r.into_reader().read_to_end(&mut buf) {
        Ok(_) => Ok(buf),
        Err(e) => Err(format!("read: {}", e)),
    }
}