// engine.rs — horizon-prepare (check/run) + horizon client launch + brand pack
use crate::core::*;
use crate::net::Net;
use crate::util::*;
use crate::core::SharedCore;
use serde_json::Value;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

// ---------------------------------------------------------------- prepare
/// v5.1.5b: `prepared/.l21-ready` caches the last successful prepare check
/// (manifest size + mtime). prepare --check hashes the whole prepared tree
/// and made every launch slow; when the manifest hasn't changed the check is
/// skipped. A manual re-check (or a changed manifest) falls back to --check.
fn ready_stamp_path(prepared: &Path) -> PathBuf { prepared.join(".l21-ready") }

fn ready_stamp_matches(prepared: &Path) -> bool {
    let manifest = prepared.join("horizon-resources.json");
    let Ok(text) = std::fs::read_to_string(ready_stamp_path(prepared)) else { return false };
    let mut it = text.trim().split_whitespace();
    let (Some(sz), Some(mt)) = (it.next().and_then(|v| v.parse::<u64>().ok()),
                                it.next().and_then(|v| v.parse::<i64>().ok())) else { return false };
    let Ok(md) = std::fs::metadata(&manifest) else { return false };
    let dur = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    match dur { Some(d) => md.len() == sz && d.as_secs() as i64 == mt, None => false }
}

fn write_ready_stamp(prepared: &Path) {
    let manifest = prepared.join("horizon-resources.json");
    if let Ok(md) = std::fs::metadata(&manifest) {
        if let Some(dur) = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()) {
            let _ = std::fs::write(ready_stamp_path(prepared),
                                   format!("{} {}", md.len(), dur.as_secs() as i64));
        }
    }
}

pub fn resources_ready(core: &SharedCore, prepared: &Path, base: &Path) -> bool {
    if !prepared.is_dir() { return false; }
    // v5.1.5b fast path: manifest unchanged since the last successful check
    if ready_stamp_matches(prepared) { return true; }
    let prepare_bin = {
        let c = core.lock().unwrap();
        c.paths.prepare_bin.clone()
    };
    let mut chk = Command::new(&prepare_bin);
    chk.args(["--check", "--output"]).arg(prepared).current_dir(base);
    crate::util::no_window(&mut chk);
    match chk.output()
    {
        Ok(o) => o.status.success(),
        Err(_) => false,
    }
}

pub fn run_prepare(core: &SharedCore, _net: &Net, version_json: &Path, java_home: &Path) -> bool {
    let (prepare_bin, prepared, base, libs, assets, versions) = {
        let c = core.lock().unwrap();
        (c.paths.prepare_bin.clone(), c.paths.prepared.clone(), c.paths.base.clone(),
         c.paths.libs.clone(), c.paths.assets.clone(), c.paths.versions.clone())
    };
    mkdir_p(&prepared);
    let client_jar = versions.join(format!("{}/{}.jar", MC_VERSION, MC_VERSION));
    let server_jar = versions.join(format!("{}/server.jar", MC_VERSION));
    let prepared_s = prepared.to_string_lossy().into_owned();
    let vjson_s = version_json.to_string_lossy().into_owned();
    let client_jar_s = client_jar.to_string_lossy().into_owned();
    let libs_s = libs.to_string_lossy().into_owned();
    let assets_s = assets.to_string_lossy().into_owned();
    let server_jar_s = server_jar.to_string_lossy().into_owned();
    let java_s = java_home.to_string_lossy().into_owned();
    let cmd = [
        "--prepare", "--output", prepared_s.as_str(),
        "--complete", "--progress", "json",
        "--version-json", vjson_s.as_str(),
        "--client-jar", client_jar_s.as_str(),
        "--libraries-dir", libs_s.as_str(),
        "--assets-dir", assets_s.as_str(),
        "--server-jar", server_jar_s.as_str(),
        "--java-home", java_s.as_str(),
    ];
    say(core, "Preparing game resources (data generator, asset unpacking)...");
    let mut prep = Command::new(&prepare_bin);
    prep.args(cmd).current_dir(&base).stdout(Stdio::piped()).stderr(Stdio::piped());
    crate::util::no_window(&mut prep);
    let mut child = match prep.spawn()
    {
        Ok(c) => c, Err(e) => { say(core, &format!("failed to run horizon-prepare: {}", e)); return false; }
    };
    if let Some(stdout) = child.stdout.take() {
        let reader = std::io::BufReader::new(stdout);
        for line in reader.lines().flatten() {
            if line.trim().is_empty() { continue; }
            match serde_json::from_str::<Value>(&line) {
                Ok(j) => {
                    if let Some(e) = j.get("error").and_then(|v| v.as_str()) {
                        say(core, &format!("prepare error: {}", e));
                    }
                    if let Some(f) = j.get("fraction").and_then(|v| v.as_f64()) {
                        set_progress(core, Some((f as f32, "preparing".into())));
                    }
                    if let Some(m) = j.get("message").and_then(|v| v.as_str()) {
                        say(core, m);
                    }
                }
                Err(_) => say(core, &line),
            }
        }
    }
    let mut err_tail = String::new();
    if let Some(stderr) = child.stderr.take() {
        let reader = std::io::BufReader::new(stderr);
        for line in reader.lines().flatten() { err_tail.push_str(&line); err_tail.push('\n'); }
    }
    let code = match child.wait() {
        Ok(s) => s.code().unwrap_or(-1),
        Err(_) => -1,
    };
    set_progress(core, None);
    if code != 0 {
        let tail: Vec<&str> = err_tail.lines().collect();
        let tail_last: Vec<&str> = if tail.len() > 10 { tail[tail.len() - 10..].to_vec() } else { tail };
        say(core, &format!("horizon-prepare exited with code {}\n{}", code, tail_last.join("\n")));
        return false;
    }
    // v5.1.5b: stamp the verified resources so launches skip prepare --check
    write_ready_stamp(&prepared);
    say(core, "Game resources are ready.");
    true
}

// ---------------------------------------------------------------- brand pack (launcher21 title screen)
const BRAND_PACK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/assets/launcher21-brand.zip"));
const BRAND_PACK_NAME: &str = "launcher21-brand.zip";

fn ensure_brand_pack(core: &SharedCore) {
    let rp_dir = core.lock().unwrap().paths.rp_dir.clone();
    let dest = rp_dir.join(BRAND_PACK_NAME);
    // always rewrite: v5.1.3 rebrands the in-game title screen (creeper
    // design) and older installs keep the old pack file otherwise
    write_file(&dest, BRAND_PACK);
    let options = core.lock().unwrap().paths.game_dir.join("options.txt");
    let want_line = format!("resourcePacks:[\"vanilla\",\"file/{}\"]", BRAND_PACK_NAME);
    match read_text(&options) {
        Some(text) => {
            if !text.contains(BRAND_PACK_NAME) {
                let mut changed = false;
                let mut out_lines: Vec<String> = vec![];
                for line in text.lines() {
                    if line.starts_with("resourcePacks:") {
                        // insert our pack after vanilla, keeping other entries
                        let inner = line["resourcePacks:".len()..].trim();
                        if inner.contains(BRAND_PACK_NAME) {
                            out_lines.push(line.to_string());
                        } else if inner.starts_with('[') {
                            let body = inner.trim_start_matches('[').trim_end_matches(']');
                            let mut entries: Vec<String> = body.split(',')
                                .map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                            if !entries.iter().any(|e| e.contains(BRAND_PACK_NAME)) {
                                match entries.iter().position(|e| e.contains("vanilla")) {
                                    Some(i) => entries.insert(i + 1, format!("\"file/{}\"", BRAND_PACK_NAME)),
                                    None => entries.insert(0, format!("\"file/{}\"", BRAND_PACK_NAME)),
                                }
                            }
                            out_lines.push(format!("resourcePacks:[{}]", entries.join(",")));
                            changed = true;
                        } else {
                            out_lines.push(want_line.clone());
                            changed = true;
                        }
                    } else {
                        out_lines.push(line.to_string());
                    }
                }
                if changed {
                    let _ = std::fs::write(&options, out_lines.join("\n") + "\n");
                    say(core, "Brand pack enabled in options.txt");
                }
            }
        }
        None => {
            write_file(&options, format!("{}\n", want_line).as_bytes());
            say(core, "options.txt created with the brand pack");
        }
    }
}

// ---------------------------------------------------------------- probe + horizon client
/// Make the patched client point at the LIVE skinsrv port. The engine binary
/// carries the skin-service port baked in at download time (26230); if that
/// port was taken on this machine (another launcher copy, a Windows reserved
/// port range), the skin service silently binds another one and skins of all
/// players stop loading. Rewriting the 5-digit port in place is same-size.
/// v5.1.5b: operates on the ALREADY loaded bytes (the launch used to read the
/// ~173 MB binary twice — once for diagnostics, once here), and refreshes the
/// verified-client stamp so the next launch skips the full hash.
fn repoint_client_port(core: &SharedCore, data: &mut Vec<u8>) -> bool {
    let (client_bin, bin_dir) = {
        let c = core.lock().unwrap();
        (c.paths.client_bin.clone(), c.paths.bin_dir.clone())
    };
    let cur = match crate::engine_patch::current_embedded_port(data) {
        Some(p) => p,
        None => return false, // not patched / unknown layout — nothing to do
    };
    let port = { let c = core.lock().unwrap(); c.skinsrv_port };
    if cur == port { return false; }
    if !crate::engine_patch::repoint_port(data, port) {
        say(core, &format!("Warning: could not repoint the engine to skin service port {}", port));
        return false;
    }
    if crate::util::write_file(&client_bin, data) {
        crate::github::refresh_client_stamp(&bin_dir, &client_bin, Some(data));
        say(core, &format!("Engine skin service repointed to port {} (was {})", port, cur));
        return true;
    }
    false
}

pub fn launch_horizon_client(core: &SharedCore, sess: &SessionInfo) -> bool {
    let (client_bin, game_dir, logs_dir) = {
        let c = core.lock().unwrap();
        (c.paths.client_bin.clone(), c.paths.game_dir.clone(), c.paths.logs_dir.clone())
    };
    mkdir_p(&logs_dir);
    ensure_brand_pack(core);
    // v5.1.4: surface the patch state; v5.1.5b: ONE read of the ~173 MB binary
    // feeds both the diagnostics and the live-port repoint (the double read
    // added several seconds to every launch).
    let mut client_data = std::fs::read(&client_bin).unwrap_or_default();
    if !client_data.is_empty() {
        let patched = crate::github::client_patched_bytes(&client_data);
        let emb = crate::engine_patch::current_embedded_port(&client_data);
        if patched {
            say(core, &format!("Engine patch chain: OK (100-player limit, offline sessions, skins on 127.0.0.1:{})",
                emb.map(|p| p.to_string()).unwrap_or_else(|| "?".into())));
        } else {
            say(core, "Warning: the engine client is NOT launcher21-patched (skins + 100-player limit inactive). It will be re-patched on the next launch.");
        }
        if patched {
            repoint_client_port(core, &mut client_data);
        }
    }
    let (w, h, fullscreen, server) = {
        let c = core.lock().unwrap();
        (c.cfg.width, c.cfg.height, c.cfg.fullscreen, c.cfg.server.trim().to_string())
    };
    let mut cmd = Command::new(&client_bin);
    crate::util::no_window(&mut cmd);
    cmd.args(["--resources"])
        .arg(prepared_dir(core))
        .args(["--game-dir"]).arg(&game_dir)
        .args(["--home"]).arg(&game_dir)
        .args(["--width", &w.to_string(), "--height", &h.to_string()]);
    if fullscreen { cmd.arg("--fullscreen"); }
    if !server.is_empty() { cmd.arg(format!("--quickPlayMultiplayer={}", server)); }
    cmd.arg("--session-stdin");
    cmd.current_dir(&game_dir);
    cmd.stdin(Stdio::piped()).stdout(Stdio::null());
    let logp = logs_dir.join("client.log");
    cmd.stderr(std::fs::File::create(&logp).ok().map(Stdio::from).unwrap_or(Stdio::null()));
    cmd.env("HORIZON_PLAYER_NAME", &sess.name);
    // point the engine at our local discovery/skin service: this is what makes
    // ALL ely.by skins (own + friends) render inside the game, even offline
    // (the baked-in port was already repointed above, on the same read)
    let port = { let c = core.lock().unwrap(); c.skinsrv_port };
    if port > 0 {
        cmd.env("HORIZON_API_DISCOVERY", format!("http://127.0.0.1:{}/minecraft/client", port));
        say(core, &format!("Skin service: 127.0.0.1:{} (ely.by skins for all players)", port));
    }

    say(core, "Starting the game engine...");
    let mut child = match cmd.spawn() {
        Ok(c) => c, Err(e) => { say(core, &format!("Failed to start the engine: {}", e)); return false; }
    };
    if let Some(mut sin) = child.stdin.take() {
        let json = format!("{{\"name\":\"{}\",\"uuid\":\"{}\",\"access_token\":\"{}\"}}",
                           sess.name, sess.uuid, sess.token);
        use std::io::Write;
        let _ = sin.write_all(json.as_bytes());
        drop(sin);
    }
    {
        let mut c = core.lock().unwrap();
        c.game_running = true;
        c.game_exit.clear();
        c.status = "Game is running — you can minimize the launcher".into();
        c.phase.clear();
        c.game_child = Some(child);
    }
    // wait loop
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let (exited, code, killed) = {
            let mut c = core.lock().unwrap();
            match c.game_child.as_mut() {
                Some(ch) => match ch.try_wait() {
                    Ok(Some(st)) => (true, st.code().unwrap_or(-1), false),
                    Ok(None) => (false, 0, false),
                    Err(_) => (true, -1, false),
                },
                None => (true, 0, true),
            }
        };
        if exited {
            let mut c = core.lock().unwrap();
            c.game_child = None;
            c.game_running = false;
            let msg = if killed { "Game stopped.".into() }
                else { format!("Game exited (code {}). Log: {}", code, logp.display()) };
            c.game_exit = msg.clone();
            c.say(&msg);
            if (code == 1 || code == 101) && !killed {
                if let Some(log) = read_text(&logp) {
                    for line in log.lines().rev() {
                        if line.contains("crash report saved to") { c.say(line); break; }
                    }
                }
            }
            let clean = code == 0 || killed;
            drop(c);
            if clean { mark_clean_shutdown(core); }
            return code == 0 || killed;
        }
    }
}

fn prepared_dir(core: &SharedCore) -> PathBuf {
    core.lock().unwrap().paths.prepared.clone()
}

/// Best-effort clean-exit marker (v5.1.4). The engine keeps `startedCleanly`
/// in its internal options file; when it is false the next start logs
/// "Detected unexpected shutdown during last game startup: resetting fullscreen
/// mode". After a normal exit (or a user Stop) flip the flag back so the next
/// launch starts quietly. Missing file / unknown format = no-op.
fn mark_clean_shutdown(core: &SharedCore) {
    let game_dir = { core.lock().unwrap().paths.game_dir.clone() };
    let p = game_dir.join(".horizon-options");
    let Ok(text) = std::fs::read_to_string(&p) else { return };
    if !text.contains("startedCleanly") { return; }
    let out = text
        .replace("\"startedCleanly\":false", "\"startedCleanly\":true")
        .replace("\"startedCleanly\": false", "\"startedCleanly\": true")
        .replace("startedCleanly=false", "startedCleanly=true")
        .replace("startedCleanly false", "startedCleanly true");
    if out != text { let _ = std::fs::write(&p, out); }
}
