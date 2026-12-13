// java.rs — find / download Java runtimes (Adoptium Temurin), per-version selection.
// v5.3.0: каждая версия MC требует свою мажорную Java (javaVersion из version JSON):
//   1.7.10–1.16.4 → 8, 1.17–1.20.4 → 17, 1.20.5–1.21.x → 21, 26.x → 25.
//   Нужной мажорной нет на машине — качаем Temurin соответствующей версии в data/java.
use crate::core::*;
use crate::net::Net;
use crate::util::*;
use crate::core::SharedCore;
use std::path::PathBuf;

fn java_bin_name() -> String {
    if cfg!(windows) { "bin/java.exe".into() } else { "bin/java".into() }
}

pub fn java_major_of(java_bin: &std::path::Path) -> i32 {
    let mut jv = std::process::Command::new(java_bin);
    jv.arg("-version");
    crate::util::no_window(&mut jv);
    let out = match jv.output() {
        Ok(o) => o, Err(_) => return -1,
    };
    let text = format!("{} {}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    let line0 = text.lines().next().unwrap_or("").replace('"', " ");
    for tok in line0.split(' ') {
        let t = tok.trim();
        let Some(first) = t.chars().next() else { continue };
        if !first.is_ascii_digit() { continue; }
        // "1.8.0_422" (Java 8 style) → 8; "25.0.5" / "25" → 25
        let mut it = t.split('.');
        let a: i32 = it.next().and_then(|s| s.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()).unwrap_or(-1);
        if a == 1 {
            let b = it.next().and_then(|s| s.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse::<i32>().ok()).unwrap_or(0);
            return b;
        }
        return a;
    }
    -1
}

/// Найти Java конкретной мажорной версии: override → data/java/* → PATH.
pub fn find_java_of_major(core: &SharedCore, major: u32) -> Option<PathBuf> {
    let (override_path, java_root) = {
        let c = core.lock().unwrap();
        (c.cfg.java_home_override.trim().to_string(), c.paths.java_root.clone())
    };
    if !override_path.is_empty() {
        let j = std::path::Path::new(&override_path).join(&java_bin_name());
        if j.is_file() && java_major_of(&j) == major as i32 {
            return Some(PathBuf::from(&override_path));
        }
    }
    if java_root.is_dir() {
        for name in list_dir(&java_root) {
            let cand = java_root.join(&name).join(&java_bin_name());
            if cand.is_file() && java_major_of(&cand) == major as i32 {
                return Some(java_root.join(name));
            }
        }
    }
    // system java on PATH
    let path_env = std::env::var("PATH").unwrap_or_default();
    for dir in path_env.split(if cfg!(windows) { ';' } else { ':' }) {
        if dir.is_empty() { continue; }
        let cand = std::path::Path::new(dir).join(&java_bin_name());
        if cand.is_file() && java_major_of(&cand) == major as i32 {
            let real = std::fs::canonicalize(&cand).unwrap_or(cand);
            return real.parent().and_then(|p| p.parent()).map(|p| p.to_path_buf());
        }
    }
    None
}

/// JDK для мажора ≥ 25 (движку horizon-prepare нужен javac), JRE — для старых версий.
fn adoptium_url(major: u32) -> String {
    let os = if cfg!(windows) { "windows" } else { "linux" };
    let arch = match std::env::consts::ARCH { "aarch64" => "aarch64", _ => "x64" };
    let kind = if major >= crate::core::JAVA_MAJOR { "jdk" } else { "jre" };
    format!("https://api.adoptium.net/v3/binary/latest/{}/ga/{}/{}/{}/hotspot/normal/eclipse",
            major, os, arch, kind)
}

pub fn ensure_java_for(core: &SharedCore, net: &Net, major: u32) -> Result<PathBuf, String> {
    if let Some(j) = find_java_of_major(core, major) { return Ok(j); }
    say(core, &format!("Downloading Java {} (Adoptium Temurin)...", major));
    let java_root = core.lock().unwrap().paths.java_root.clone();
    mkdir_p(&java_root);
    let (is_zip, archive) = if cfg!(windows) {
        (true, java_root.join(format!("jre{}.zip", major)))
    } else {
        (false, java_root.join(format!("jre{}.tar.gz", major)))
    };
    let core2 = core.clone();
    let prog = move |p: f64, _l: &str| { set_progress(&core2, Some((p as f32, format!("Java {}", major)))) };
    net.http_download(&adoptium_url(major), &archive, &format!("Java {}", major), &prog)
        .map_err(|e| format!("Java {} download error: {}", major, e))?;
    say(core, "Unpacking Java...");
    if is_zip {
        let f = std::fs::File::open(&archive).map_err(|e| e.to_string())?;
        let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
        for i in 0..z.len() {
            let mut e = z.by_index(i).map_err(|e| e.to_string())?;
            let Some(rel) = e.enclosed_name().map(|p| p.to_path_buf()) else { continue };
            let out = java_root.join(rel);
            if e.is_dir() { mkdir_p(&out); continue; }
            mkdir_p(out.parent().unwrap_or(&java_root));
            let mut w = std::fs::File::create(&out).map_err(|e| e.to_string())?;
            std::io::copy(&mut e, &mut w).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Some(mode) = e.unix_mode() { let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode)); }
            }
        }
    } else {
        let f = std::fs::File::open(&archive).map_err(|e| e.to_string())?;
        let gz = flate2::read::GzDecoder::new(f);
        let mut ar = tar::Archive::new(gz);
        ar.unpack(&java_root).map_err(|e| format!("Java unpack error: {}", e))?;
        // ensure executables
        for name in list_dir(&java_root) {
            let sub = java_root.join(&name);
            if sub.is_dir() {
                make_executable(&sub.join("bin/java"));
            }
        }
    }
    remove_file(&archive);
    match find_java_of_major(core, major) {
        Some(j) => Ok(j),
        None => Err(format!("Java {} installed but not found", major)),
    }
}

/// Старые точки входа: Java по умолчанию (мажор из JAVA_MAJOR, сейчас 25).
pub fn find_java(core: &SharedCore) -> Option<PathBuf> { find_java_of_major(core, crate::core::JAVA_MAJOR) }
pub fn ensure_java(core: &SharedCore, net: &Net) -> Result<PathBuf, String> { ensure_java_for(core, net, crate::core::JAVA_MAJOR) }
