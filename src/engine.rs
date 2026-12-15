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
    let (client_bin, bin_dir, game_dir, logs_dir) = {
        let mut c = core.lock().unwrap();
        // fresh launch: forget the previous exit/crash state
        c.game_exit.clear();
        c.game_crashed = false;
        c.crash_report = None;
        c.crash_tail.clear();
        (c.paths.client_bin.clone(), c.paths.bin_dir.clone(),
         c.paths.game_dir.clone(), c.paths.logs_dir.clone())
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
            say(core, &format!("Engine patch chain: OK (unique guest identities, 100-player limit, skins on 127.0.0.1:{})",
                emb.map(|p| p.to_string()).unwrap_or_else(|| "?".into())));
            repoint_client_port(core, &mut client_data);
        } else {
            // v5.3.6: SELF-HEAL instead of a warning. A client installed by a
            // pre-v5.3.6 launcher still carries the patch-A zero-uuid stub —
            // worlds hosted by such a client kick an existing friend with
            // "You logged in from another location" when a second guest joins
            // (every guest got the same all-zero uuid). The patch chain is
            // idempotent, so re-running it on the installed binary applies
            // exactly the missing steps — no 173 MB re-download.
            say(core, "Engine patch chain incomplete — repairing in place...");
            let is_elf = client_data.starts_with(b"\x7fELF");
            let rep = crate::engine_patch::apply_all(&mut client_data, is_elf,
                                                     crate::engine_patch::patch_port());
            if rep.all_ok() && crate::github::client_patched_bytes(&client_data) {
                if crate::util::write_file(&client_bin, &client_data) {
                    crate::github::refresh_client_stamp(&bin_dir, &client_bin, Some(&client_data));
                    say(core, "Engine patch chain repaired: unique guest identities, 100-player limit, skins proxy, frame cap, chat key cap — all ON.");
                    repoint_client_port(core, &mut client_data);
                } else {
                    say(core, "Warning: the engine client is NOT launcher21-patched and the repair could not be written (file locked by a running game?).");
                }
            } else {
                // e.g. the engine archive changed upstream and the patterns no
                // longer match: say exactly what breaks so the user can act.
                say(core, &format!("Warning: engine patch repair failed ({}). Use Reinstall engine in the launcher to fix it.", rep.failed()));
            }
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
    cmd.stdin(Stdio::piped());
    // v5.1.9: BOTH stdout and stderr go to client.log. stdout used to be
    // discarded — half of the engine's log (including the server-side reason
    // for every disconnect, printed by the log crate) never reached the file,
    // which made "End of stream" loops impossible to diagnose from the log.
    let logp = logs_dir.join("client.log");
    if let Ok(f) = std::fs::File::create(&logp) {
        let f2 = f.try_clone().ok();
        cmd.stdout(Stdio::from(f));
        match f2 { Some(f2) => { cmd.stderr(Stdio::from(f2)); }, None => { cmd.stderr(Stdio::null()); } }
    } else {
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
    }
    cmd.env("HORIZON_PLAYER_NAME", &sess.name);
    // v5.1.9: net-layer diagnostics. The engine's lan module logs connection
    // teardown reasons only when this is set; without it a "End of stream"
    // loop shows nothing about WHY the server dropped the join.
    cmd.env("HORIZON_NET_DEBUG", "1");
    // point the engine at our local discovery/skin service: this is what makes
    // ALL ely.by skins (own + friends) render inside the game, even offline
    // (the baked-in port was already repointed above, on the same read)
    let port = { let c = core.lock().unwrap(); c.skinsrv_port };
    if port > 0 {
        cmd.env("HORIZON_API_DISCOVERY", format!("http://127.0.0.1:{}/minecraft/client", port));
        // v5.1.9: keep the engine's live-count telemetry OFF the real network.
        // The ping used to hit telemetry.playhorizon.dev directly; on a slow
        // or blocked connection it timed out ("the live count ping failed ...
        // timed out reading response") right in the middle of the join loop.
        // The local skin service answers /telemetry/... with 204 instantly.
        cmd.env("HORIZON_TELEMETRY_URL", format!("http://127.0.0.1:{}/telemetry", port));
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
            if killed {
                c.game_exit = "Game stopped.".into();
                c.game_crashed = false;
                c.crash_report = None;
                c.crash_tail.clear();
                c.say("Game stopped.");
            } else if code == 0 {
                let msg = format!("Game exited (code 0). Log: {}", logp.display());
                c.game_exit = msg.clone();
                c.game_crashed = false;
                c.crash_report = None;
                c.crash_tail.clear();
                c.say(&msg);
            } else {
                // v5.1.8: the game crashed — explain WHY instead of a bare code.
                // The reason (EN + RU) comes from the engine stderr tail
                // (logs/client.log) and the exit code, so the Play page answers
                // "почему крашит?" with a named cause and a fix hint.
                let diag = diagnose_exit(code, &logp);
                c.game_exit = diag.msg.clone();
                c.game_crashed = true;
                c.crash_report = diag.report.clone();
                c.crash_tail = diag.tail.clone();
                for line in diag.msg.lines() { c.say(line); }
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

// ---------------------------------------------------------------- crash diagnosis (v5.1.8)
/// Why did the game exit with an error? Horizon is a Rust/wgpu engine, so a
/// crash is either a Rust panic (exit 101), a wgpu graphics failure (adapter /
/// surface), an OOM kill, an auth rejection or corrupted resources. The engine
/// prints all of that to stderr, which the launcher keeps in logs/client.log.
/// diagnose_exit turns that stderr tail + the exit code into a short human
/// reason (EN + RU) with a fix hint — the Play page shows it instead of a bare
/// "Game exited (code N)".
pub struct CrashDiag {
    pub msg: String,             // multi-line message for the Play page / log
    pub report: Option<PathBuf>, // engine crash report file if the log names one
    pub tail: Vec<String>,       // last engine log lines (for "Copy crash info")
}

type Reason = (&'static str, &'static str, &'static str, &'static str); // en, ru, fix_en, fix_ru

/// Known error signatures, checked on the log tail FROM THE END (the last
/// error is the real one) with the most specific causes first. A panic line
/// mentioning "No suitable adapter" therefore reports the graphics cause,
/// not the generic panic.
const SIG: &[(&[&str], Reason)] = &[
    (&["profile key pair", "player/certificates", "publickeys"],
     ("the engine could not fetch the profile key pair (local key service did not answer)",
      "игра не получила профильный ключ — локальный сервис ключей не ответил",
      "run the NEW launcher21 build (v5.1.7+): the old one does not serve /publickeys",
      "запусти свежую сборку launcher21 (v5.1.7+): в старой нет сервиса ключей")),
    (&["no suitable adapter", "unable to find a gpu", "no adapter", "adapter was not found",
       "failed to create surface", "failed to initialize graphics", "failed to init wgpu",
       "device lost", "out of video memory", "invalidated device"],
     ("graphics initialization failed (wgpu) — video driver / GPU problem",
      "не запустилась графика (wgpu) — проблема с видеодрайвером или видеокартой",
      "update the GPU driver; Vulkan or DX12 support is required (old laptops, VMs and remote desktops often lack it); try a smaller window",
      "обнови драйвер видеокарты; нужен Vulkan или DX12 (на старых ноутбуках, в виртуалках и по RDP его часто нет); попробуй уменьшить окно")),
    (&["out of memory", "outofmemory", "allocation error", "bad_alloc"],
     ("the game ran out of memory",
      "игре не хватило памяти",
      "close other programs, lower the window resolution; make sure antivirus is not killing the game",
      "закрой другие программы, уменьши разрешение окна; проверь, что антивирус не убивает игру")),
    (&["failed to verify username", "has_joined", "invalid session", "session expired",
       "not authenticated", "unauthorized"],
     ("the session was rejected (authentication)",
      "игра отклонила сессию (авторизация)",
      "press Switch account and sign in again, then start the game",
      "нажми Switch account и заново войди в аккаунт, потом запусти игру")),
    (&["no such file", "file not found", "missing resource", "failed to load", "corrupted"],
     ("missing or corrupted game files",
      "отсутствуют или повреждены файлы игры",
      "press Re-download in the launcher to re-fetch the game files",
      "нажми Re-download в лаунчере — он перекачает файлы игры")),
    (&["panicked at"],
     ("engine panic (program error)",
      "паника движка (ошибка программы)",
      "press Copy crash info and send the log — the panic line shows the exact spot",
      "нажми Copy crash info и пришли лог — по строке паники видно, где именно сломался движок")),
];

/// Fallback for an empty/unrecognizable log: the exit code narrows it down.
/// On Unix a signal death has no exit code and arrives as -1 here (the launch
/// wait loop maps `ExitStatus::code() == None` to -1).
fn code_reason(code: i32) -> Reason {
    let u = code as u32;
    match code {
        -1 => ("killed by a signal (GPU driver crash, OOM-killer or antivirus)",
               "процесс убит сигналом (краш драйвера, OOM-killer или антивирус)",
               "check free RAM and antivirus exclusions; if it repeats, send the log",
               "проверь свободную память и исключения антивируса; если повторится — пришли лог"),
        1 => ("startup error — resources or launch arguments",
              "ошибка запуска — ресурсы или аргументы запуска",
              "press Re-download; if it repeats, send the log",
              "нажми Re-download; если повторится — пришли лог"),
        101 => ("engine panic (Rust exit code 101)",
                "паника движка (код выхода 101)",
                "press Copy crash info and send the log — the panic text shows the exact spot",
                "нажми Copy crash info и пришли лог — по строке паники видно точное место"),
        _ if u == 0xC0000005 => ("access violation — usually the GPU driver or antivirus",
               "нарушение доступа памяти — обычно драйвер видеокарты или антивирус",
               "update the GPU driver and add the game folder to antivirus exclusions",
               "обнови драйвер видеокарты и добавь папку игры в исключения антивируса"),
        _ if u == 0xC0000409 => ("stack buffer overrun — native crash (driver or antivirus)",
               "переполнение стека — нативный краш (драйвер или антивирус)",
               "update the GPU driver and add the game folder to antivirus exclusions",
               "обнови драйвер видеокарты и добавь папку игры в исключения антивируса"),
        _ if u == 0xC000013A => ("interrupted by the user (Ctrl+C or PC shutdown)",
               "прервано пользователем (Ctrl+C или выключение ПК)",
               "just start the game again", "просто запусти игру снова"),
        _ => ("error exit", "ошибка",
              "press Copy crash info and send the log to get the exact reason",
              "нажми Copy crash info и пришли лог — скажу точную причину"),
    }
}

fn diagnose_log(tail: &[String], code: i32) -> Reason {
    for line in tail.iter().rev() {
        let ll = line.to_lowercase();
        for (needles, reason) in SIG {
            if needles.iter().any(|n| ll.contains(n)) { return *reason; }
        }
    }
    code_reason(code)
}

/// last `max_bytes` of the log as lines (the file can grow large, read the tail only)
fn log_tail_lines(logp: &Path, max_bytes: u64) -> Vec<String> {
    let Ok(mut f) = std::fs::File::open(logp) else { return vec![] };
    use std::io::{Read, Seek, SeekFrom};
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(max_bytes);
    if f.seek(SeekFrom::Start(start)).is_err() { return vec![]; }
    let mut raw = Vec::new();
    let _ = f.read_to_end(&mut raw);
    String::from_utf8_lossy(&raw).lines().map(|s| s.to_string()).collect()
}

pub fn diagnose_exit(code: i32, logp: &Path) -> CrashDiag {
    let tail = log_tail_lines(logp, 64 * 1024);
    // engine crash report mentioned in the log? ("crash report saved to <path>")
    let mut report: Option<PathBuf> = None;
    for line in tail.iter().rev() {
        if let Some(pos) = line.find("crash report saved to") {
            let p = line[pos + 21..].trim().trim_matches('"').to_string();
            if !p.is_empty() { report = Some(PathBuf::from(p)); }
            break;
        }
    }
    if code == 0 {
        return CrashDiag {
            msg: format!("Game exited (code 0). Log: {}", logp.display()),
            report: None, tail,
        };
    }
    let (ren, rru, fen, fru) = diagnose_log(&tail, code);
    let mut msg = format!(
        "Game crashed (exit code {}).\nReason: {}\nПричина: {}\nFix: {}\nЧто делать: {}",
        code, ren, rru, fen, fru);
    // attach the panic line itself — it names the exact engine spot
    if let Some(pl) = tail.iter().rev().find(|l| l.contains("panicked at")) {
        let short: String = if pl.chars().count() > 240 {
            let mut s: String = pl.chars().take(240).collect();
            s.push_str("...");
            s
        } else { pl.clone() };
        msg.push_str(&format!("\nPanic line: {}", short));
    }
    if let Some(rp) = &report { msg.push_str(&format!("\nCrash report: {}", rp.display())); }
    msg.push_str(&format!("\nLog: {}", logp.display()));
    CrashDiag { msg, report, tail }
}

#[cfg(test)]
mod crash_diag_tests {
    use super::*;

    fn write_log(text: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("l21_diag_{}_{}.log",
            std::process::id(), std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos()));
        std::fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn clean_exit_is_not_a_crash() {
        let d = diagnose_exit(0, Path::new("/definitely/not/here.log"));
        assert!(!d.msg.contains("Reason"), "msg: {}", d.msg);
        assert!(d.msg.contains("code 0"));
    }

    #[test]
    fn missing_log_falls_back_to_exit_code() {
        let d = diagnose_exit(101, Path::new("/definitely/not/here.log"));
        assert!(d.msg.contains("101"), "msg: {}", d.msg);
        assert!(d.msg.contains("panic") || d.msg.contains("Panic"), "msg: {}", d.msg);
        let d = diagnose_exit(-1073741819, Path::new("/definitely/not/here.log")); // 0xC0000005
        assert!(d.msg.contains("driver") || d.msg.contains("Driver"), "msg: {}", d.msg);
        let d = diagnose_exit(-1, Path::new("/definitely/not/here.log")); // unix signal
        assert!(d.msg.contains("signal"), "msg: {}", d.msg);
    }

    #[test]
    fn gpu_failure_beats_generic_panic() {
        let p = write_log("starting render\nthread 'main' panicked at render.rs:7:5:\nNo suitable adapter found\n");
        let d = diagnose_exit(101, &p);
        assert!(d.msg.contains("graphics") || d.msg.contains("driver"), "msg: {}", d.msg);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn panic_with_missing_files_reports_files() {
        let p = write_log("thread 'main' panicked at assets.rs:10:5:\ncalled `Result::unwrap()` on an `Err` value: Os { code: 2, kind: NotFound, message: \"No such file or directory\" }\nnote: run with `RUST_BACKTRACE=1`\n");
        let d = diagnose_exit(101, &p);
        assert!(d.msg.contains("files"), "msg: {}", d.msg);
        assert!(d.tail.iter().any(|l| l.contains("panicked at")));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn old_build_key_pair_signature() {
        let p = write_log("live features ready\nthread 'main' panicked at net.rs:88:9:\nFailed to retrieve profile key pair: 404\n");
        let d = diagnose_exit(101, &p);
        assert!(d.msg.contains("key pair") || d.msg.contains("v5.1.7"), "msg: {}", d.msg);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn crash_report_path_is_extracted() {
        let p = write_log("fatal error\ncrash report saved to /tmp/crash-2026-12-08.txt\n");
        let d = diagnose_exit(1, &p);
        assert_eq!(d.report, Some(PathBuf::from("/tmp/crash-2026-12-08.txt")));
        assert!(d.msg.contains("crash-2026-12-08.txt"), "msg: {}", d.msg);
        let _ = std::fs::remove_file(&p);
    }
}
