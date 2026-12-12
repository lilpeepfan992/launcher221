// mojang.rs — download vanilla 26.3 files (client/server/assets/libraries)
use crate::core::*;
use crate::net::Net;
use crate::util::*;
use crate::core::SharedCore;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub fn version_json_path(core: &SharedCore) -> PathBuf {
    let c = core.lock().unwrap();
    c.paths.versions.join(format!("{}/{}.json", MC_VERSION, MC_VERSION))
}

pub fn version_json_url() -> String {
    format!("https://piston-meta.mojang.com/v1/packages/{}/{}.json", VERSION_JSON_SHA1, MC_VERSION)
}

fn dl_with_progress(core: &SharedCore, net: &Net, url: &str, dest: &std::path::Path,
                    sha1: &str, label: &str) -> bool {
    if !sha1.is_empty() && dest.is_file() && sha1_of_file(dest) == sha1 { return true; }
    if sha1.is_empty() && dest.is_file() { return true; }
    let core2 = core.clone();
    let label2 = label.to_string();
    let prog = move |p: f64, _l: &str| { set_progress(&core2, Some((p as f32, label2.clone()))); };
    for attempt in 0..3 {
        match net.http_download(url, dest, label, &prog) {
            Ok(()) => break,
            Err(e) => {
                if attempt == 2 { say(core, &format!("Download error {}: {}", label, e)); return false; }
                std::thread::sleep(std::time::Duration::from_millis(800));
            }
        }
    }
    if !sha1.is_empty() {
        let got = sha1_of_file(dest);
        if got != sha1 {
            remove_file(dest);
            say(core, &format!("Checksum mismatch: {} ({} != {})", label, got, sha1));
            return false;
        }
    }
    true
}

pub fn fetch_version_json(core: &SharedCore, net: &Net) -> bool {
    let (vjson, versions_dir, bin_dir) = {
        let c = core.lock().unwrap();
        (c.paths.versions.join(format!("{}/{}.json", MC_VERSION, MC_VERSION)),
         c.paths.versions.clone(), c.paths.bin_dir.clone())
    };
    if !vjson.is_file() {
        say(core, "Downloading the 26.3 version JSON...");
        if !dl_with_progress(core, net, &version_json_url(), &vjson, VERSION_JSON_SHA1, "version JSON") {
            say(core, "Fixed JSON unavailable; trying the Mojang manifest");
            let manifest: Value = match net.http_get("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")
                .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
            {
                Ok(v) => v, Err(e) => { say(core, &format!("manifest: {}", e)); return false; }
            };
            let entry = manifest.get("versions").and_then(|v| v.as_array())
                .and_then(|arr| arr.iter().find(|v| v.get("id").and_then(|i| i.as_str()) == Some(MC_VERSION)).cloned());
            let url = match entry.and_then(|e| e.get("url").and_then(|u| u.as_str()).map(|s| s.to_string())) {
                Some(u) => u, None => { say(core, "26.3 not found in the manifest"); return false; }
            };
            if !dl_with_progress(core, net, &url, &vjson, "", "version JSON (manifest)") { return false; }
        }
    }
    // mirror for horizon-prepare import layout
    let mirror_dir = bin_dir.join(format!(".local/minecraft/{}", MC_VERSION));
    mkdir_p(&mirror_dir);
    let mir = mirror_dir.join("manifest.json");
    if let Some(b) = read_file(&vjson) { let _ = write_file(&mir, &b); }
    true
}

fn rule_allows(rules: Option<&Value>, os: &str) -> bool {
    rule_allows_feat(rules, os, None)
}

/// Rule evaluation with feature support (game args: has_custom_resolution,
/// has_quick_plays_support). `feats` — карта разрешённых feature-флагов.
pub(crate) fn rule_allows_feat(rules: Option<&Value>, os: &str,
                               feats: Option<&serde_json::Map<String, Value>>) -> bool {
    let rules = match rules { Some(r) => r, None => return true };
    let arr = match rules.as_array() { Some(a) => a, None => return true };
    if arr.is_empty() { return true; }
    let mut allowed = false;
    for r in arr {
        let mut ok = true;
        if let Some(osobj) = r.get("os") {
            if let Some(name) = osobj.get("name").and_then(|v| v.as_str()) {
                if name != os { ok = false; }
            }
            if let Some(arch) = osobj.get("arch").and_then(|v| v.as_str()) {
                if arch != std::env::consts::ARCH { ok = false; }
            }
        }
        if let Some(f) = r.get("features").and_then(|v| v.as_object()) {
            if !f.is_empty() {
                match feats {
                    None => ok = false,
                    Some(fm) => {
                        for (k, want) in f {
                            if fm.get(k) != Some(want) { ok = false; }
                        }
                    }
                }
            }
        }
        if ok {
            match r.get("action").and_then(|a| a.as_str()) {
                Some("allow") => allowed = true,
                Some("disallow") => allowed = false,
                _ => {}
            }
        }
    }
    allowed
}

struct DLJob { url: String, dest: PathBuf, sha1: String, label: String, size: u64 }

pub fn download_game_files(core: &SharedCore, net: &Net) -> bool {
    // caller manages busy state; never re-enter from inside job_play
    download_game_files_inner(core, net, true)
}

/// Java-клиенту серверный jar не нужен (сервер — отдельный этап) — include_server=false.
pub fn download_game_files_ex(core: &SharedCore, net: &Net, include_server: bool) -> bool {
    download_game_files_inner(core, net, include_server)
}

fn download_game_files_inner(core: &SharedCore, net: &Net, include_server: bool) -> bool {
    if !fetch_version_json(core, net) { return false; }
    let vjson = version_json_path(core);
    let bytes = match read_file(&vjson) {
        Some(b) => b, None => { say(core, "version JSON is unreadable"); return false; }
    };
    let vj: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v, Err(e) => { say(core, &format!("version JSON is malformed: {}", e)); return false; }
    };
    let os = os_name();
    let (versions_dir, libs_dir, assets_dir) = {
        let c = core.lock().unwrap();
        (c.paths.versions.clone(), c.paths.libs.clone(), c.paths.assets.clone())
    };
    let vdir = versions_dir.join(MC_VERSION);

    let mut jobs: Vec<DLJob> = vec![];
    if let Some(client) = vj.pointer("/downloads/client") {
        let url = client.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let size = client.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        jobs.push(DLJob { url, dest: vdir.join(format!("{}.jar", MC_VERSION)),
            sha1: CLIENT_SHA1.into(), label: "client 26.3".into(), size });
    }
    if let Some(server) = vj.pointer("/downloads/server") {
        if include_server {
            let url = server.get("url").and_then(|v| v.as_str()).unwrap_or("");
            if !url.is_empty() {
                let size = server.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                jobs.push(DLJob { url: url.into(), dest: vdir.join("server.jar"),
                    sha1: SERVER_SHA1.into(), label: "server 26.3".into(), size });
            }
        }
    }
    let mut asset_index_id = String::new();
    if let Some(ai) = vj.get("assetIndex") {
        asset_index_id = ai.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let url = ai.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let sha = ai.get("sha1").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let size = ai.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        jobs.push(DLJob { url, dest: assets_dir.join(format!("indexes/{}.json", asset_index_id)),
            sha1: sha, label: "asset index".into(), size });
    }
    {
        let mut c = core.lock().unwrap();
        if !asset_index_id.is_empty() { c.asset_index_id = asset_index_id.clone(); }
    }
    for j in &jobs {
        say(core, &format!("Downloading: {}...", j.label));
        if !dl_with_progress(core, net, &j.url, &j.dest, &j.sha1, &j.label) { return false; }
    }

    // --- assets (parallel pool)
    let idx_path = assets_dir.join(format!("indexes/{}.json", asset_index_id));
    let idx_bytes = match read_file(&idx_path) {
        Some(b) => b, None => { say(core, "cannot read the asset index"); return false; }
    };
    let idx: Value = match serde_json::from_slice(&idx_bytes) {
        Ok(v) => v, Err(_) => { say(core, "asset index parse failed"); return false; }
    };
    let mut ajobs: Vec<DLJob> = vec![];
    let mut atotal: u64 = 0;
    if let Some(objects) = idx.get("objects").and_then(|v| v.as_object()) {
        for (name, o) in objects {
            let h = o.get("hash").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if h.len() < 2 { continue; }
            let sz = o.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            atotal += sz;
            ajobs.push(DLJob {
                url: format!("https://resources.download.minecraft.net/{}/{}", &h[0..2], h),
                dest: assets_dir.join(format!("objects/{}/{}", &h[0..2], h)),
                sha1: h, label: name.clone(), size: sz,
            });
        }
    }
    say(core, &format!("Downloading {} asset files ({} MB)...", ajobs.len(), atotal / (1 << 20)));
    let queue = Arc::new(std::sync::Mutex::new(ajobs));
    let adone = Arc::new(AtomicU64::new(0));
    let afail = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut pool = vec![];
    for _ in 0..16 {
        let q = queue.clone(); let done = adone.clone(); let fail = afail.clone();
        let st = stop.clone(); let net2 = net.clone();
        pool.push(std::thread::spawn(move || {
            loop {
                if st.load(Ordering::Relaxed) { return; }
                let job = {
                    let mut guard = q.lock().unwrap();
                    if guard.is_empty() { return; }
                    guard.remove(0)
                };
                if job.dest.is_file() && file_size(&job.dest) == job.size {
                    done.fetch_add(job.size.max(1), Ordering::Relaxed);
                    continue;
                }
                let ok = (0..2).any(|_| net2.http_download(&job.url, &job.dest, "asset", &|_,_|{}).is_ok());
                if !ok { fail.fetch_add(1, Ordering::Relaxed); }
                done.fetch_add(job.size.max(1), Ordering::Relaxed);
            }
        }));
    }
    while !queue.lock().unwrap().is_empty() {
        let d = adone.load(Ordering::Relaxed);
        set_progress(core, Some((d as f32 / atotal.max(1) as f32, "assets".into())));
        std::thread::sleep(Duration::from_millis(150));
    }
    for t in pool { let _ = t.join(); }
    let failed = afail.load(Ordering::Relaxed);
    if failed > 0 { say(core, &format!("WARNING: failed asset downloads: {}", failed)); }

    // --- libraries
    let mut ljobs: Vec<DLJob> = vec![];
    if let Some(libs) = vj.get("libraries").and_then(|v| v.as_array()) {
        for l in libs {
            if !rule_allows(l.get("rules"), os) { continue; }
            let dl = l.get("downloads");
            if let Some(art) = dl.and_then(|d| d.get("artifact")) {
                let url = art.get("url").and_then(|v| v.as_str()).unwrap_or("");
                let path = art.get("path").and_then(|v| v.as_str()).unwrap_or("");
                if !url.is_empty() && !path.is_empty() {
                    ljobs.push(DLJob { url: url.into(), dest: libs_dir.join(path),
                        sha1: art.get("sha1").and_then(|v| v.as_str()).unwrap_or("").into(),
                        label: format!("lib {}", path), size: 0 });
                }
            }
            if let Some(cls) = dl.and_then(|d| d.get("classifiers")).and_then(|c| c.as_object()) {
                for (k, c) in cls {
                    if !k.contains(&format!("natives-{}", os)) { continue; }
                    let url = c.get("url").and_then(|v| v.as_str()).unwrap_or("");
                    let path = c.get("path").and_then(|v| v.as_str()).unwrap_or("");
                    if !url.is_empty() && !path.is_empty() {
                        ljobs.push(DLJob { url: url.into(), dest: libs_dir.join(path),
                            sha1: c.get("sha1").and_then(|v| v.as_str()).unwrap_or("").into(),
                            label: format!("natives {}", path), size: 0 });
                    }
                }
            }
        }
    }
    say(core, &format!("Downloading libraries ({})...", ljobs.len()));
    let mut lfail = 0;
    for j in &ljobs {
        if !dl_with_progress(core, net, &j.url, &j.dest, &j.sha1, &j.label) { lfail += 1; }
    }
    if lfail > 0 { say(core, &format!("Failed library downloads: {}", lfail)); }
    set_progress(core, None);
    say(core, "Game files are in place.");
    lfail == 0
}
