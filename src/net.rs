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

    /// Download with extra request headers (e.g. CurseForge x-api-key). Retries x3.
    pub fn http_download_headers(&self, url: &str, dest: &Path, label: &str,
                                 headers: &[(&str, &str)],
                                 progress: &dyn Fn(f64, &str)) -> Result<(), String> {
        if let Some(par) = dest.parent() { crate::util::mkdir_p(par); }
        let mut last_err = String::new();
        for _attempt in 0..3 {
            let mut req = self.agent.get(url);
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
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                use std::io::Write;
                                if out.write_all(&buf[..n]).is_err() { ok = false; break; }
                                done += n as u64;
                                if total > 0 { progress(done as f64 / total as f64, label); }
                            }
                            Err(e) => { last_err = format!("read: {}", e); ok = false; break; }
                        }
                    }
                    if ok {
                        use std::io::Write;
                        let _ = out.flush();
                        return Ok(());
                    }
                }
                Err(e) => { last_err = format!("{}", e); }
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
