// catalog.rs — content catalogs:
//   Resource packs -> Modrinth (the only place Modrinth API is used)
//   Maps            -> CurseForge (Minecraft Worlds, classId 17)
//   Mods + Shaders  -> playhorizon.dev/mods (official Horizon catalog, .hmod)
use crate::core::*;
use crate::net::Net;
use crate::util::*;
use crate::core::SharedCore;
use serde_json::Value;

const LIMIT: usize = 20;
const CF_API: &str = "https://api.curseforge.com/v1";
const CF_KEY: &str = "$2a$10$MK0NE.hyvGsiF9ZgWbMwuu5ArUu8cjmTSvV9u8..rTifYugvIZFEK";
const HORIZON_MODS_PAGE: &str = "https://playhorizon.dev/mods";

// ============================================================ playhorizon.dev
pub struct HEntry {
    pub slug: String, pub title: String, pub desc: String,
    pub etype: String, pub version: String, pub author: String,
    pub downloads: u64,
}

fn parse_downloads(s: &str) -> u64 {
    let s = s.trim().trim_end_matches("downloads").trim();
    let (num, mult) = if let Some(n) = s.strip_suffix('k') { (n, 1_000u64) }
        else if let Some(n) = s.strip_suffix('m') { (n, 1_000_000u64) }
        else { (s, 1u64) };
    num.trim().parse::<f64>().map(|v| (v * mult as f64) as u64).unwrap_or(0)
}

/// Scrape the official Horizon mod catalog (one page, all entries).
pub fn horizon_catalog(net: &Net) -> Result<Vec<HEntry>, String> {
    let body = net.http_get(HORIZON_MODS_PAGE)
        .map_err(|e| format!("playhorizon.dev is unreachable: {}", e))?;
    let h = String::from_utf8_lossy(&body).into_owned();
    let mut out = Vec::new();
    let mut rest = h.as_str();
    while let Some(i) = rest.find("href=\"/mods/") {
        let tail = &rest[i + 12..];
        let Some(q) = tail.find('"') else { break };
        let slug = &tail[..q];
        if slug.is_empty() || slug.contains('/') { rest = &tail[q..]; continue; }
        let after = &tail[q..];
        let end = after.find("</li>").unwrap_or(after.len());
        let chunk = &after[..end.min(after.len())];
        // title
        let title = chunk.find("font-semibold text-white\">")
            .and_then(|p| { let s = &chunk[p + 26..]; s.find("</span>").map(|e| s[..e].to_string()) })
            .unwrap_or_else(|| slug.to_string());
        // description
        let desc = chunk.find("text-white/60\">")
            .and_then(|p| { let s = &chunk[p + 15..]; s.find("</span>").map(|e| s[..e].to_string()) })
            .unwrap_or_default();
        // downloads: the span that ends with " downloads" (not the star count)
        let dls = {
            let mut n = 0u64;
            let mut idx = 0usize;
            while let Some(p) = chunk[idx..].find("tabular-nums\">") {
                let abs = idx + p + 14;
                let rest2 = &chunk[abs..];
                let e2 = rest2.find("</span>").unwrap_or(rest2.len());
                let val = &rest2[..e2];
                if val.contains("downloads") {
                    n = parse_downloads(val);
                    break;
                }
                idx = abs;
            }
            n
        };
        // meta line: type · version · author
        const META_TAG: &str = "<span class=\"mt-1 block\">";
        let meta = chunk.find(META_TAG)
            .and_then(|p| { let s = &chunk[p + META_TAG.len()..]; s.find("</span>").map(|e| s[..e].to_string()) })
            .unwrap_or_default();
        let meta = meta.replace("<!-- -->", " ");
        let parts: Vec<String> = meta.split('·').map(|p| html_trim(p)).collect();
        let etype = parts.first().cloned().unwrap_or_default();
        let version = parts.get(1).cloned().unwrap_or_default();
        let author = parts.get(2).cloned().unwrap_or_default();
        out.push(HEntry {
            slug: slug.to_string(),
            title: html_trim(&title),
            desc: html_trim(&desc),
            etype, version, author, downloads: dls,
        });
        rest = &after[end.min(after.len())..];
    }
    Ok(out)
}

fn html_trim(s: &str) -> String {
    let s = s.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">")
        .replace("&quot;", "\"").replace("&#x27;", "'").replace("&#39;", "'");
    s.trim().chars().take(120).collect()
}

fn is_horizon_mod(t: &str) -> bool { t == "Mod" || t == "Native mod" }
fn is_horizon_shader(t: &str) -> bool { t.starts_with("Shader pack") }

fn search_horizon(net: &Net, req: &CatalogPage) -> Result<CatalogPage, String> {
    let cat = horizon_catalog(net)?;
    let q = req.query.to_lowercase();
    let want_shaders = req.kind == CatalogKind::Shaders;
    let mut all: Vec<CatalogItem> = cat.into_iter()
        .filter(|e| if want_shaders { is_horizon_shader(&e.etype) } else { is_horizon_mod(&e.etype) })
        .filter(|e| q.is_empty()
            || e.slug.to_lowercase().contains(&q)
            || e.title.to_lowercase().contains(&q)
            || e.author.to_lowercase().contains(&q))
        .map(|e| CatalogItem {
            source: "horizon".into(),
            id: e.slug.clone(),
            slug: e.slug.clone(),
            title: if e.title.is_empty() { e.slug.clone() } else { e.title },
            author: e.author,
            desc: if e.desc.is_empty() { e.etype.clone() } else { e.desc },
            icon_url: format!("https://dl.playhorizon.dev/mods/pages/icons/{}.png", e.slug),
            downloads: e.downloads,
            categories: vec![e.etype],
            ..Default::default()
        })
        .collect();
    all.sort_by(|a, b| b.downloads.cmp(&a.downloads));
    let total = all.len();
    let mut res = req.clone();
    res.results = all.into_iter().skip(req.offset).take(LIMIT).collect();
    res.total = total as u64;
    res.page_num = req.offset / LIMIT + 1;
    res.pages = ((total + LIMIT - 1) / LIMIT).max(1);
    Ok(res)
}

/// Resolve the .hmod release URL from a mod detail page.
fn horizon_release_url(net: &Net, slug: &str) -> Result<(String, String), String> {
    let url = format!("https://playhorizon.dev/mods/{}", url_encode(slug));
    let body = net.http_get(&url).map_err(|e| format!("mod page: {}", e))?;
    let h = String::from_utf8_lossy(&body).into_owned();
    // find dl.playhorizon.dev/mods/releases/<slug>-<ver>/<file>.hmod
    let mut best: Option<String> = None;
    let mut rest = h.as_str();
    while let Some(i) = rest.find("dl.playhorizon.dev/mods/releases/") {
        let tail = &rest[i..];
        let end = tail.find('"').or_else(|| tail.find('\\')).unwrap_or(tail.len());
        let cand = tail[..end].trim_end_matches(['\\', '"']).to_string();
        if cand.ends_with(".hmod") { best = Some(cand); }
        rest = &rest[i + 33..];
    }
    let file_url = best.ok_or("no release file found on the mod page")?;
    // version from the path segment: releases/<slug>-<ver>/...
    let version = file_url.split("releases/").nth(1)
        .and_then(|s| s.split('/').next())
        .and_then(|s| s.strip_prefix(&format!("{}-", slug)))
        .unwrap_or("").to_string();
    Ok((format!("https://{}", file_url), version))
}

// ============================================================ curseforge
fn cf_get(net: &Net, path: &str) -> Result<Value, String> {
    let body = net.http_get_headers(&format!("{}{}", CF_API, path),
        &[("x-api-key", CF_KEY), ("Accept", "application/json")])
        .map_err(|e| format!("CurseForge: {}", e))?;
    serde_json::from_slice(&body).map_err(|_| "CurseForge: malformed response".to_string())
}

fn search_curseforge(net: &Net, req: &CatalogPage) -> Result<CatalogPage, String> {
    // classId 17 = Minecraft Worlds (maps)
    let sort_field = match req.sort.as_str() {
        "downloads" => 6, "newest" | "updated" => 3, _ => 2,
    };
    let mut url = format!("{}/mods/search?gameId=432&classId=17&pageSize={}&offset={}&sortField={}&sortOrder=desc",
                          CF_API, LIMIT, req.offset, sort_field);
    if !req.query.is_empty() {
        url += &format!("&searchFilter={}", url_encode(&req.query));
    }
    let j = cf_get(net, &url[CF_API.len()..])?;
    let mut res = req.clone();
    res.results.clear();
    res.total = j.pointer("/pagination/totalCount").and_then(|v| v.as_u64()).unwrap_or(0);
    if let Some(data) = j.get("data").and_then(|v| v.as_array()) {
        for m in data {
            let icon = m.pointer("/logo/thumbnailUrl").and_then(|v| v.as_str())
                .or_else(|| m.pointer("/logo/url").and_then(|v| v.as_str()))
                .unwrap_or("").to_string();
            res.results.push(CatalogItem {
                source: "curseforge".into(),
                id: m.get("id").and_then(|v| v.as_u64()).unwrap_or(0).to_string(),
                slug: m.get("slug").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                title: m.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                author: m.get("authors").and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                    .and_then(|a| a.get("name")).and_then(|v| v.as_str())
                    .unwrap_or("").to_string(),
                desc: m.get("summary").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                icon_url: icon,
                downloads: m.get("downloadCount").and_then(|v| v.as_u64()).unwrap_or(0),
                ..Default::default()
            });
        }
    }
    res.page_num = req.offset / LIMIT + 1;
    res.pages = ((res.total as usize + LIMIT - 1) / LIMIT).max(1);
    Ok(res)
}

// ============================================================ modrinth (packs)
pub fn facets_json(kind: &CatalogKind, categories: &[String]) -> String {
    let _ = kind; // only Packs reaches Modrinth now
    let mut groups = vec![
        format!("[\"versions:{}\"]", MC_VERSION),
        "[\"project_type:resourcepack\"]".to_string(),
    ];
    let cats: Vec<String> = categories.iter().filter(|c| !c.is_empty())
        .map(|c| format!("\"categories:{}\"", c)).collect();
    if !cats.is_empty() {
        groups.push(format!("[{}]", cats.join(",")));
    }
    format!("[{}]", groups.join(","))
}

fn search_modrinth(net: &Net, req: &CatalogPage) -> Result<CatalogPage, String> {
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

// ============================================================ dispatch
pub fn search(net: &Net, req: &CatalogPage) -> Result<CatalogPage, String> {
    match req.kind {
        CatalogKind::Packs => search_modrinth(net, req),
        CatalogKind::Maps => search_curseforge(net, req),
        CatalogKind::Mods | CatalogKind::Shaders => search_horizon(net, req),
    }
}

// -------------------------------------------------------------- install
pub type ProgressFn = dyn Fn(f64, &str) + Send + Sync;

pub fn do_install(core: &SharedCore, net: &Net,
                  kind: CatalogKind, item: &CatalogItem, progress: &ProgressFn) -> String {
    match kind {
        CatalogKind::Mods | CatalogKind::Shaders => install_hmod(core, net, item, progress),
        CatalogKind::Maps => install_curseforge_map(core, net, item, progress),
        CatalogKind::Packs => install_modrinth_pack(core, net, item, progress),
    }
}

/// Horizon mods/shaders: download the .hmod into game/horizon-mods/
fn install_hmod(core: &SharedCore, net: &Net, item: &CatalogItem, progress: &ProgressFn) -> String {
    let hmods_dir = core.lock().unwrap().paths.hmods_dir.clone();
    let (url, version) = match horizon_release_url(net, &item.slug) {
        Ok(v) => v, Err(e) => return e,
    };
    let fname = format!("{}{}.hmod", item.slug,
        if version.is_empty() { String::new() } else { format!("-{}", version) });
    let dest = hmods_dir.join(&fname);
    match net.http_download(&url, &dest, &fname, progress) {
        Ok(()) => {
            say(core, &format!("Installed: game/horizon-mods/{}", fname));
            String::new()
        }
        Err(e) => format!("download error: {}", e),
    }
}

/// CurseForge map: pick the newest file, download via the redirect endpoint,
/// unpack the world zip into game/saves/
fn install_curseforge_map(core: &SharedCore, net: &Net, item: &CatalogItem, progress: &ProgressFn) -> String {
    let (cache_dir, saves_dir) = {
        let c = core.lock().unwrap();
        (c.paths.cache.clone(), c.paths.saves_dir.clone())
    };
    let mid = match item.id.parse::<u64>() {
        Ok(v) => v, Err(_) => return "bad mod id".into(),
    };
    let j = match cf_get(net, &format!("/mods/{}/files?pageSize=30", mid)) {
        Ok(v) => v, Err(e) => return e,
    };
    let arr = match j.get("data").and_then(|v| v.as_array()) {
        Some(a) => a.clone(), None => return "no files".into(),
    };
    if arr.is_empty() { return "no files".into(); }
    // newest file by id (ids are monotonic)
    let best = arr.iter().max_by_key(|f| f.get("id").and_then(|v| v.as_u64()).unwrap_or(0));
    let Some(f) = best else { return "no files".into() };
    let fid = f.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
    let fname = f.get("fileName").and_then(|v| v.as_str())
        .unwrap_or(&format!("cf-map-{}.zip", mid)).to_string();
    let url = format!("{}/mods/{}/file/{}/download", CF_API, mid, fid);
    let dest = cache_dir.join(format!("cfmap_{}", fname));
    match net.http_download_headers(&url, &dest, &fname,
        &[("x-api-key", CF_KEY), ("Accept", "application/octet-stream")], progress) {
        Ok(()) => {}
        Err(e) => return format!("download error: {}", e),
    }
    let worldname = install_map_zip(&dest, &item.title, &saves_dir);
    match worldname {
        Some(w) => {
            let _ = std::fs::remove_file(&dest);
            say(core, &format!("Map installed: game/saves/{}", w));
            String::new()
        }
        None => format!("downloaded {} but it is not a world zip", fname),
    }
}

/// Resource packs: Modrinth (only remaining Modrinth use)
fn install_modrinth_pack(core: &SharedCore, net: &Net, item: &CatalogItem, progress: &ProgressFn) -> String {
    let rp_dir = core.lock().unwrap().paths.rp_dir.clone();
    let u = format!("https://api.modrinth.com/v2/project/{}/version?game_versions={}",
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
    let dest = rp_dir.join(&filename);
    match net.http_download(&url, &dest, &filename, progress) {
        Ok(()) => { say(core, &format!("Resource pack installed: {}", filename)); String::new() }
        Err(e) => format!("download error: {}", e),
    }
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
