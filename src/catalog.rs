// catalog.rs — Modrinth catalog (Java Edition, game version 26.3), install flow
use crate::core::*;
use crate::net::Net;
use crate::util::*;
use crate::core::SharedCore;
use serde_json::Value;

const LIMIT: usize = 20;

pub fn facets_json(kind: &CatalogKind, categories: &[String]) -> String {
    // NOTE: Modrinth hosts maps/datapacks as project_type "datapack"
    // (project_type "world" does not exist in the API).
    // Each condition goes into its OWN facet group: groups are ANDed, entries
    // inside a group are ORed. Mixing versions + project_type inside one group
    // makes the current Modrinth API ignore the project_type filter entirely
    // (every catalog page would show the same default mod list).
    let ptype = match kind { CatalogKind::Packs => "resourcepack", CatalogKind::Maps => "datapack" };
    let mut groups = vec![
        format!("[\"versions:{}\"]", MC_VERSION),
        format!("[\"project_type:{}\"]", ptype),
    ];
    let cats: Vec<String> = categories.iter().filter(|c| !c.is_empty())
        .map(|c| format!("\"categories:{}\"", c)).collect();
    if !cats.is_empty() {
        groups.push(format!("[{}]", cats.join(",")));
    }
    format!("[{}]", groups.join(","))
}

pub fn search(net: &Net, req: &CatalogPage) -> Result<CatalogPage, String> {
    let mut url = format!(
        "https://api.modrinth.com/v2/search?limit={}&offset={}&query={}&facets={}",
        LIMIT, req.offset, url_encode(&req.query), url_encode(&facets_json(&req.kind, &req.categories)));
    match req.sort.as_str() {
        "downloads" => url += "&index=downloads",
        "newest" => url += "&index=newest",
        "updated" => url += "&index=updated",
        _ => url += "&index=relevance",
    }
    let body = net.http_get(&url).map_err(|e| format!("Modrinth is unreachable: {}", e))?;
    let j: Value = serde_json::from_slice(&body).map_err(|_| "malformed response".to_string())?;
    let mut res = req.clone();
    res.results.clear();
    res.total = j.get("total_hits").and_then(|v| v.as_u64()).unwrap_or(0);
    if let Some(hits) = j.get("hits").and_then(|v| v.as_array()) {
        for h in hits {
            let mut it = CatalogItem {
                source: "modrinth".into(),
                id: h.get("project_id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                slug: h.get("slug").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                title: h.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                author: h.get("author").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                desc: h.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                icon_url: h.get("icon_url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                downloads: h.get("downloads").and_then(|v| v.as_u64()).unwrap_or(0),
                ..Default::default()
            };
            if it.title.is_empty() { it.title = it.slug.clone(); }
            if let Some(loaders) = h.get("loaders").and_then(|v| v.as_array()) {
                for l in loaders.iter().filter_map(|v| v.as_str()) { it.loaders.push(l.to_string()); }
            }
            if let Some(cats) = h.get("categories").and_then(|v| v.as_array()) {
                for c in cats.iter().filter_map(|v| v.as_str()) { it.categories.push(c.to_string()); }
            }
            res.results.push(it);
        }
    }
    res.page_num = req.offset / LIMIT + 1;
    res.pages = ((res.total as usize + LIMIT - 1) / LIMIT).max(1);
    Ok(res)
}

// -------------------------------------------------------------- install
pub type ProgressFn = dyn Fn(f64, &str) + Send + Sync;

pub fn do_install(core: &SharedCore, net: &Net,
                  kind: CatalogKind, item: &CatalogItem, progress: &ProgressFn) -> String {
    let (mods_dir, rp_dir, cache_dir, saves_dir, datapacks_dir) = {
        let c = core.lock().unwrap();
        (c.paths.mods_dir.clone(), c.paths.rp_dir.clone(), c.paths.cache.clone(),
         c.paths.saves_dir.clone(), c.paths.datapacks_dir.clone())
    };
    // pick the best version for MC 26.3 (primary file)
    let mut u = format!("https://api.modrinth.com/v2/project/{}/version?game_versions={}",
                        item.id, url_encode(&format!("[\"{}\"]", MC_VERSION)));
    let body = match net.http_get(&u) {
        Ok(b) => b, Err(e) => return format!("failed to list versions: {}", e),
    };
    let j: Value = match serde_json::from_slice(&body) {
        Ok(v) => v, Err(_) => return "malformed versions response".into(),
    };
    let arr = match j.as_array() { Some(a) => a, None => return format!("no build for {}", MC_VERSION) };
    if arr.is_empty() { return format!("no build for {}", MC_VERSION); }
    let v = &arr[0];
    let files = v.get("files").and_then(|f| f.as_array());
    let mut file: Option<&Value> = None;
    if let Some(fs) = files {
        file = fs.iter().find(|f| f.get("primary").and_then(|p| p.as_bool()).unwrap_or(false))
            .or_else(|| fs.first());
    }
    let file = match file { Some(f) => f, None => return "file not found".into() };
    let url = file.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let filename = file.get("filename").and_then(|v| v.as_str()).unwrap_or("file").to_string();

    let _ = mods_dir;
    let dest = match kind { CatalogKind::Packs => rp_dir.join(&filename),
        CatalogKind::Maps => cache_dir.join(format!("map_{}", filename)) };
    let label = filename.clone();
    match net.http_download(&url, &dest, &label, progress) {
        Ok(()) => {}
        Err(e) => return format!("download error: {}", e),
    }
    match kind {
        CatalogKind::Maps => {
            let worldname = install_map_zip(&dest, &item.title, &saves_dir);
            match worldname {
                Some(w) => {
                    let _ = std::fs::remove_file(&dest);
                    say(core, &format!("Map installed: game/saves/{}", w));
                }
                None => {
                    // not a world zip: install as datapack instead
                    let dp = datapacks_dir.join(&filename);
                    if std::fs::rename(&dest, &dp).is_err() {
                        let _ = std::fs::copy(&dest, &dp);
                        let _ = std::fs::remove_file(&dest);
                    }
                    say(core, &format!("Datapack installed: game/datapacks/{}", filename));
                }
            }
        }
        CatalogKind::Packs => say(core, &format!("Resource pack installed: {}", filename)),
    }
    String::new()
}

pub fn install_map_zip(zip_path: &std::path::Path, title: &str, saves_dir: &std::path::Path) -> Option<String> {
    let f = std::fs::File::open(zip_path).ok()?;
    let mut z = zip::ZipArchive::new(f).ok()?;
    // find prefix containing level.dat
    let mut prefix = String::new();
    for i in 0..z.len() {
        let name = z.by_index(i).ok()?.name().to_string();
        if name.ends_with("level.dat") {
            let pos = name.find("level.dat").unwrap();
            prefix = name[..pos].to_string();
            break;
        }
    }
    if prefix.is_empty() { return None; }
    let mut worldname = sanitize_filename(title);
    if worldname.is_empty() { worldname = "Map".into(); }
    let mut dest = saves_dir.join(&worldname);
    let mut n = 1;
    while dest.is_dir() {
        dest = saves_dir.join(format!("{} {}", worldname, n + 1));
        n += 1;
        if n > 100 { return None; }
    }
    mkdir_p(&dest);
    let mut count = 0;
    for i in 0..z.len() {
        let mut e = match z.by_index(i) { Ok(e) => e, Err(_) => continue };
        let name = e.name().to_string();
        if !name.starts_with(&prefix) { continue; }
        let rel = name[prefix.len()..].to_string();
        if rel.is_empty() || rel.contains("..") { continue; }
        let out = dest.join(&rel);
        if e.is_dir() { mkdir_p(&out); continue; }
        if let Some(par) = out.parent() { mkdir_p(par); }
        let mut w = match std::fs::File::create(&out) { Ok(w) => w, Err(_) => continue };
        if std::io::copy(&mut e, &mut w).is_ok() { count += 1; }
    }
    if count > 0 { dest.file_name().map(|f| f.to_string_lossy().into()) } else { None }
}
