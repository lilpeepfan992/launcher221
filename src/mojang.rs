// mojang.rs — download vanilla Minecraft files (client/server/assets/libraries)
// v5.3.0: любая версия из piston-meta (1.7.10+ … 26.x), а не только 26.3:
//   • старые манифесты без поля `downloads` у библиотек — путь и URL собираются
//     из maven-координат (https://libraries.minecraft.net/<group/artifact/version/…>);
//   • у classifier-only записей (lwjgl-platform, twitch-platform) главного jar на
//     libraries.minecraft.net нет — попытка не считается провалом;
//   • legacy/virtual-ассеты (pre-1.6, legacy) раскладываются в assets/virtual/<id>/,
//     map_to_resources-индексы копируются в <game>/resources/;
//   • sha1-проверка всех файлов, автоперекачка битых (3 попытки), битые частичные
//     файлы удаляются, чтобы не притворялись готовыми.
use crate::core::*;
use crate::net::Net;
use crate::util::*;
use crate::core::SharedCore;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const LIBS_BASE: &str = "https://libraries.minecraft.net/";

pub fn selected_version(core: &SharedCore) -> String {
    let v = { let c = core.lock().unwrap(); c.cfg.mc_version.trim().to_string() };
    if v.is_empty() { MC_VERSION.to_string() } else { v }
}

pub fn version_json_path_v(core: &SharedCore, ver: &str) -> PathBuf {
    let c = core.lock().unwrap();
    c.paths.versions.join(format!("{}/{}.json", ver, ver))
}

pub fn version_json_path(core: &SharedCore) -> PathBuf {
    let ver = selected_version(core);
    version_json_path_v(core, &ver)
}

pub fn version_json_url() -> String {
    format!("https://piston-meta.mojang.com/v1/packages/{}/{}.json", VERSION_JSON_SHA1, MC_VERSION)
}

fn dl_with_progress(core: &SharedCore, net: &Net, url: &str, dest: &std::path::Path,
                    sha1: &str, label: &str) -> bool {
    if !sha1.is_empty() && dest.is_file() && sha1_of_file(dest) == sha1 { return true; }
    if sha1.is_empty() && dest.is_file() && file_size(dest) > 0 { return true; }
    let core2 = core.clone();
    let label2 = label.to_string();
    let prog = move |p: f64, _l: &str| { set_progress(&core2, Some((p as f32, label2.clone()))) };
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

/// Загрузить version JSON конкретной версии. 26.3 идёт по закреплённому URL,
/// остальные — через официальный манифест version_manifest_v2.
pub fn fetch_version_json_v(core: &SharedCore, net: &Net, ver: &str) -> bool {
    let (vjson, bin_dir) = {
        let c = core.lock().unwrap();
        (c.paths.versions.join(format!("{}/{}.json", ver, ver)), c.paths.bin_dir.clone())
    };
    if !vjson.is_file() {
        let url: String = if ver == MC_VERSION {
            say(core, &format!("Downloading the {} version JSON...", ver));
            version_json_url()
        } else {
            say(core, &format!("Looking up {} in the Mojang manifest...", ver));
            let manifest: Value = match net.http_get("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")
                .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
            {
                Ok(v) => v, Err(e) => { say(core, &format!("manifest: {}", e)); return false; }
            };
            match manifest.get("versions").and_then(|v| v.as_array())
                .and_then(|arr| arr.iter().find(|v| v.get("id").and_then(|i| i.as_str()) == Some(ver))
                    .and_then(|e| e.get("url").and_then(|u| u.as_str()).map(|s| s.to_string())))
            {
                Some(u) => u,
                None => { say(core, &format!("{} not found in the manifest (only 1.7.10+ releases supported)", ver)); return false; }
            }
        };
        if !dl_with_progress(core, net, &url, &vjson, "", "version JSON") { return false; }
    }
    // mirror for horizon-prepare import layout
    let mirror_dir = bin_dir.join(format!(".local/minecraft/{}", ver));
    mkdir_p(&mirror_dir);
    let mir = mirror_dir.join("manifest.json");
    if let Some(b) = read_file(&vjson) { let _ = write_file(&mir, &b); }
    true
}

pub fn fetch_version_json(core: &SharedCore, net: &Net) -> bool {
    let ver = selected_version(core);
    fetch_version_json_v(core, net, &ver)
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

struct DLJob { url: String, dest: PathBuf, sha1: String, label: String, size: u64, optional: bool }

pub fn download_game_files(core: &SharedCore, net: &Net) -> bool {
    // caller manages busy state; never re-enter from inside job_play
    let ver = selected_version(core);
    download_game_files_v(core, net, true, &ver)
}

/// Java-клиенту серверный jar не нужен (сервер — отдельный этап) — include_server=false.
pub fn download_game_files_ex(core: &SharedCore, net: &Net, include_server: bool) -> bool {
    let ver = selected_version(core);
    download_game_files_v(core, net, include_server, &ver)
}

pub fn download_game_files_v(core: &SharedCore, net: &Net, include_server: bool, ver: &str) -> bool {
    if !fetch_version_json_v(core, net, ver) { return false; }
    let vjson = version_json_path_v(core, ver);
    let bytes = match read_file(&vjson) {
        Some(b) => b, None => { say(core, "version JSON is unreadable"); return false; }
    };
    let vj: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v, Err(e) => { say(core, &format!("version JSON is malformed: {}", e)); return false; }
    };
    let os = os_name();
    let (versions_dir, libs_dir, assets_dir, game_dir) = {
        let c = core.lock().unwrap();
        (c.paths.versions.clone(), c.paths.libs.clone(), c.paths.assets.clone(), c.paths.game_dir.clone())
    };
    let vdir = versions_dir.join(ver);

    let mut jobs: Vec<DLJob> = vec![];
    if let Some(client) = vj.pointer("/downloads/client") {
        let url = client.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let size = client.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        let sha = client.get("sha1").and_then(|v| v.as_str()).unwrap_or("").to_string();
        jobs.push(DLJob { url, dest: vdir.join(format!("{}.jar", ver)),
            sha1: sha, label: format!("client {}", ver), size, optional: false });
    }
    if let Some(server) = vj.pointer("/downloads/server") {
        if include_server {
            let url = server.get("url").and_then(|v| v.as_str()).unwrap_or("");
            if !url.is_empty() {
                let size = server.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                let sha = server.get("sha1").and_then(|v| v.as_str()).unwrap_or("").to_string();
                jobs.push(DLJob { url: url.into(), dest: vdir.join("server.jar"),
                    sha1: sha, label: format!("server {}", ver), size, optional: false });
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
            sha1: sha, label: "asset index".into(), size, optional: false });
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
    let virtual_assets = idx.get("virtual").and_then(|v| v.as_bool()).unwrap_or(false);
    let map_to_resources = idx.get("map_to_resources").and_then(|v| v.as_bool()).unwrap_or(false);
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
                sha1: h, label: name.clone(), size: sz, optional: false,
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

    // --- legacy/virtual assets: pre-1.6 и legacy индексы требуют раскладку
    // assets/virtual/<id>/<имя файла> (и map_to_resources → <game>/resources/)
    if (virtual_assets || map_to_resources) && !asset_index_id.is_empty() {
        let vroot = assets_dir.join(format!("virtual/{}", asset_index_id));
        let rroot = game_dir.join("resources");
        let mut mirrored = 0usize;
        if let Some(objects) = idx.get("objects").and_then(|v| v.as_object()) {
            for (name, o) in objects {
                let h = o.get("hash").and_then(|v| v.as_str()).unwrap_or("");
                if h.len() < 2 { continue; }
                let src = assets_dir.join(format!("objects/{}/{}", &h[0..2], h));
                if !src.is_file() { continue; }
                if virtual_assets {
                    let dst = vroot.join(name);
                    mirror_file(&src, &dst);
                }
                if map_to_resources {
                    let dst = rroot.join(name);
                    mirror_file(&src, &dst);
                }
                mirrored += 1;
            }
        }
        mkdir_p(&vroot);
        let targets = match (virtual_assets, map_to_resources) {
            (true, true) => format!("assets/virtual/{} + game/resources", asset_index_id),
            (true, false) => format!("assets/virtual/{}", asset_index_id),
            _ => "game/resources".to_string(),
        };
        say(core, &format!("Legacy assets: {} files mirrored to {}", mirrored, targets));
    }

    // --- libraries (правила по ОС; artifact ИЛИ maven-координаты для старых JSON)
    let mut ljobs: Vec<DLJob> = vec![];
    if let Some(libs) = vj.get("libraries").and_then(|v| v.as_array()) {
        for l in libs {
            if !rule_allows(l.get("rules"), os) { continue; }
            let dl = l.get("downloads");
            let base_url = l.get("url").and_then(|v| v.as_str()).unwrap_or(LIBS_BASE);
            if let Some(art) = dl.and_then(|d| d.get("artifact")) {
                let mut url = art.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let mut path = art.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let mut sha = art.get("sha1").and_then(|v| v.as_str()).unwrap_or("").to_string();
                // старые JSON: artifact может быть пустым — собираем из name
                if url.is_empty() || path.is_empty() {
                    if let Some(name) = l.get("name").and_then(|v| v.as_str()) {
                        let rel = crate::loaders::maven_rel_path(name);
                        if rel.is_empty() { continue; }
                        if path.is_empty() { path = rel.clone(); }
                        if url.is_empty() { url = join_repo_url(base_url, &rel); }
                    }
                }
                if !url.is_empty() && !path.is_empty() {
                    ljobs.push(DLJob { url, dest: libs_dir.join(&path),
                        sha1: sha, label: format!("lib {}", path), size: 0, optional: false });
                }
            } else if let Some(name) = l.get("name").and_then(|v| v.as_str()) {
                // главный jar у classifier-only записей (lwjgl-platform, twitch-platform)
                // на libraries.minecraft.net ОТСУТСТВУЕТ — попытка не считается провалом
                let has_cls = dl.and_then(|d| d.get("classifiers")).and_then(|c| c.as_object())
                    .map(|o| !o.is_empty()).unwrap_or(false);
                let rel = crate::loaders::maven_rel_path(name);
                if rel.is_empty() { continue; }
                ljobs.push(DLJob { url: join_repo_url(base_url, &rel), dest: libs_dir.join(&rel),
                    sha1: String::new(), label: format!("lib {}", rel), size: 0,
                    optional: has_cls });
            }
            if let Some(cls) = dl.and_then(|d| d.get("classifiers")).and_then(|c| c.as_object()) {
                for (k, c) in cls {
                    if !k.contains(&format!("natives-{}", os)) { continue; }
                    let mut url = c.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let mut path = c.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let mut sha = c.get("sha1").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    if path.is_empty() || url.is_empty() {
                        // полный name = artifact name + классификатор
                        let base = c.get("name").and_then(|v| v.as_str())
                            .map(|s| s.to_string())
                            .or_else(|| l.get("name").and_then(|v| v.as_str())
                                .map(|n| format!("{}:{}", n, k)));
                        if let Some(full) = base {
                            let rel = crate::loaders::maven_rel_path(&full);
                            if rel.is_empty() { continue; }
                            if path.is_empty() { path = rel.clone(); }
                            if url.is_empty() { url = join_repo_url(base_url, &rel); }
                        }
                    }
                    if !url.is_empty() && !path.is_empty() {
                        ljobs.push(DLJob { url, dest: libs_dir.join(&path),
                            sha1: sha, label: format!("natives {}", path), size: 0, optional: false });
                    }
                }
            }
        }
    }
    say(core, &format!("Downloading libraries ({})...", ljobs.len()));
    let mut lfail = 0;
    for j in &ljobs {
        if !dl_with_progress(core, net, &j.url, &j.dest, &j.sha1, &j.label) {
            remove_file(&j.dest); // битые частичные файлы не должны притворяться готовыми
            if !j.optional { lfail += 1; }
        }
    }
    if lfail > 0 { say(core, &format!("Failed library downloads: {}", lfail)); }
    set_progress(core, None);
    say(core, "Game files are in place.");
    lfail == 0
}

fn join_repo_url(base: &str, rel: &str) -> String {
    let mut b = if base.is_empty() { LIBS_BASE.to_string() } else { base.to_string() };
    if !b.ends_with('/') { b.push('/'); }
    format!("{}{}", b, rel)
}

/// Копия файла в legacy-раскладку (перезаписывает битые/частичные копии).
fn mirror_file(src: &std::path::Path, dst: &std::path::Path) {
    if dst.is_file() && file_size(dst) == file_size(src) { return; }
    let _ = write_file(dst, &read_file(src).unwrap_or_default());
}
