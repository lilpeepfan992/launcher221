// java.rs — find / download Java (Adoptium Temurin JDK), used by horizon-prepare and Java mode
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
        if !t.is_empty() && t.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
            let maj: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
            return maj.parse().unwrap_or(-1);
        }
    }
    -1
}

pub fn find_java(core: &SharedCore) -> Option<PathBuf> {
    let (override_path, java_root) = {
        let c = core.lock().unwrap();
        (c.cfg.java_home_override.trim().to_string(), c.paths.java_root.clone())
    };
    if !override_path.is_empty() {
        let j = std::path::Path::new(&override_path).join(&java_bin_name());
        if j.is_file() { return Some(PathBuf::from(&override_path)); }
    }
    if java_root.is_dir() {
        for name in list_dir(&java_root) {
            let cand = java_root.join(&name).join(&java_bin_name());
            if cand.is_file() && java_major_of(&cand) == JAVA_MAJOR as i32 {
                return Some(java_root.join(name));
            }
        }
    }
    // system java on PATH
    let path_env = std::env::var("PATH").unwrap_or_default();
    for dir in path_env.split(if cfg!(windows) { ';' } else { ':' }) {
        if dir.is_empty() { continue; }
        let cand = std::path::Path::new(dir).join(&java_bin_name());
        if cand.is_file() && java_major_of(&cand) == JAVA_MAJOR as i32 {
            let real = std::fs::canonicalize(&cand).unwrap_or(cand);
            return real.parent().and_then(|p| p.parent()).map(|p| p.to_path_buf());
        }
    }
    None
}

pub fn adoptium_url() -> String {
    let os = if cfg!(windows) { "windows" } else { "linux" };
    let arch = match std::env::consts::ARCH { "aarch64" => "aarch64", _ => "x64" };
    // JDK (not JRE): horizon-prepare needs javac for asset exporters
    format!("https://api.adoptium.net/v3/binary/latest/{}/ga/{}/{}/jdk/hotspot/normal/eclipse",
            JAVA_MAJOR, os, arch)
}

pub fn ensure_java(core: &SharedCore, net: &Net) -> Result<PathBuf, String> {
    if let Some(j) = find_java(core) { return Ok(j); }
    say(core, &format!("Downloading Java {} (Adoptium Temurin)...", JAVA_MAJOR));
    let java_root = core.lock().unwrap().paths.java_root.clone();
    mkdir_p(&java_root);
    let (is_zip, archive) = if cfg!(windows) {
        (true, java_root.join("jre.zip"))
    } else {
        (false, java_root.join("jre.tar.gz"))
    };
    let core2 = core.clone();
    let prog = move |p: f64, _l: &str| { set_progress(&core2, Some((p as f32, "Java runtime".into()))); };
    net.http_download(&adoptium_url(), &archive, "Java runtime", &prog)
        .map_err(|e| format!("Java download error: {}", e))?;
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
    match find_java(core) {
        Some(j) => Ok(j),
        None => Err("Java installed but not found".into()),
    }
}
