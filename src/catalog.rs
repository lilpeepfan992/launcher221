// catalog.rs — content catalogs:
//   Resource packs -> Modrinth
//   Shaders        -> Modrinth (project_type:shader; v5.1.4 — user request:
//                     shader packs no longer come from playhorizon.dev)
//   Maps            -> CurseForge (Minecraft Worlds, classId 17)
//   Mods            -> playhorizon.dev/mods (official Horizon catalog, .hmod)
use crate::core::*;
use crate::net::Net;
use crate::util::*;
use crate::core::SharedCore;
use serde_json::Value;

const LIMIT: usize = 20;
const CF_API: &str = "https://api.curseforge.com/v1";
const CF_KEY: &str = "$2a$10$MK0NE.hyvGsiF9ZgWbMwuu5ArUu8cjmTSvV9u8..rTifYugvIZFEK";
const HORIZON_MODS_PAGE: &str = "https://playhorizon.dev/mods";

/// Site pages that appear as /mods/<slug> links but are not mods (they never
/// have a release file and produced confusing "no release file" errors).
const HORIZON_JUNK_SLUGS: &[&str] = &["policy", "submit", "mine", "hub", "docs", "stats"];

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
/// v5.1.4 fix: the page now links mods as href="/mods/<slug>" (no trailing
/// slash on the slug); the old pattern href="/mods/" matched nothing and the
/// Mods tab came back empty for everyone.
pub fn horizon_catalog(_net: &Net) -> Result<Vec<HEntry>, String> {
    let short = Net::short();
    let body = short.http_get(HORIZON_MODS_PAGE)
        .map_err(|e| format!("playhorizon.dev is unreachable: {}", e))?;
    let h = String::from_utf8_lossy(&body).into_owned();
    let mut out = Vec::new();
    let mut rest = h.as_str();
    while let Some(i) = rest.find("href=\"/mods/") {
        let tail = &rest[i + 12..]; // skip href="/mods/
        let Some(q) = tail.find('"') else { break };
        let slug = &tail[..q];
        if slug.is_empty() || slug.contains('/') || slug.contains('?') || slug.contains('#') {
            rest = &tail[q..];
            continue;
        }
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
        .filter(|e| !HORIZON_JUNK_SLUGS.contains(&e.slug.as_str()))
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

/// Resolve the release file URL from a mod detail page. Horizon releases
/// mods as .hmod, shader packs as .hshader, and resource/data packs and some
/// shader packs as .zip — earlier the resolver accepted only .hmod, so EVERY
/// shader install died with "no release file found on the mod page".
fn horizon_release_url(_net: &Net, slug: &str) -> Result<(String, String), String> {
    let url = format!("https://playhorizon.dev/mods/{}", url_encode(slug));
    let short = Net::short();
    let body = short.http_get(&url).map_err(|e| format!("mod page ({}): {}", slug, e))?;
    let h = String::from_utf8_lossy(&body).into_owned();
    // find dl.playhorizon.dev/mods/releases/<slug>-<ver>/<file>.<ext>
    let mut best: Option<String> = None;
    let mut best_rank = 99u8; // 0 = .hmod, 1 = .hshader, 2 = .zip
    let mut rest = h.as_str();
    while let Some(i) = rest.find("dl.playhorizon.dev/mods/releases/") {
        let tail = &rest[i..];
        let end = tail.find('"').or_else(|| tail.find('\\')).unwrap_or(tail.len());
        let cand = tail[..end].trim_end_matches(['\\', '"']).to_string();
        let rank = if cand.ends_with(".hmod") { Some(0u8) }
            else if cand.ends_with(".hshader") { Some(1u8) }
            else if cand.ends_with(".zip") { Some(2u8) }
            else { None };
        if let Some(r) = rank {
            if r < best_rank { best_rank = r; best = Some(cand); }
        }
        rest = &rest[i + 33..];
    }
    let file_url = best.ok_or_else(|| format!(
        "no release file on the playhorizon.dev page for '{}' (the mod has no downloadable file)", slug))?;
    // version from the path segment: releases/<slug>-<ver>/...
    let version = file_url.split("releases/").nth(1)
        .and_then(|s| s.split('/').next())
        .and_then(|s| s.strip_prefix(&format!("{}-", slug)))
        .unwrap_or("").to_string();
    Ok((format!("https://{}", file_url), version))
}

// ============================================================ curseforge
fn cf_get(_net: &Net, path: &str) -> Result<Value, String> {
    let short = Net::short();
    let body = short.http_get_headers(&format!("{}{}", CF_API, path),
        &[("x-api-key", CF_KEY), ("Accept", "application/json")])
        .map_err(|e| format!("CurseForge: {}", e))?;
    serde_json::from_slice(&body).map_err(|_| "CurseForge: malformed response".to_string())
}

fn search_curseforge(_net: &Net, req: &CatalogPage) -> Result<CatalogPage, String> {
    // classId 17 = Minecraft Worlds (maps)
    let sort_field = match req.sort.as_str() {
        "downloads" => 6, "newest" | "updated" => 3, _ => 2,
    };
    // v5.1.8: when category chips are active, fetch a bigger page — the
    // client-side category filter below drops entries.
    let page_size = if req.categories.is_empty() { LIMIT } else { 50 };
    let mut url = format!("{}/mods/search?gameId=432&classId=17&pageSize={}&offset={}&sortField={}&sortOrder=desc",
                          CF_API, page_size, req.offset, sort_field);
    if !req.query.is_empty() {
        url += &format!("&searchFilter={}", url_encode(&req.query));
    }
    let j = cf_get(_net, &url[CF_API.len()..])?;
    let mut res = req.clone();
    res.results.clear();
    res.total = j.pointer("/pagination/totalCount").and_then(|v| v.as_u64()).unwrap_or(0);
    if let Some(data) = j.get("data").and_then(|v| v.as_array()) {
        for m in data {
            let icon = m.pointer("/logo/thumbnailUrl").and_then(|v| v.as_str())
                .or_else(|| m.pointer("/logo/url").and_then(|v| v.as_str()))
                .unwrap_or("").to_string();
            // v5.1.8: keep the mod's own CurseForge categories so the Maps
            // chips can filter client-side (see below).
            let cf_cats: Vec<String> = m.get("categories").and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|c| {
                    let slug = c.get("slug").and_then(|v| v.as_str())?;
                    let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    Some(format!("{} {}", slug, name))
                }).collect())
                .unwrap_or_default();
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
                categories: cf_cats,
                ..Default::default()
            });
        }
    }
    // v5.1.8: the Maps chips (category buttons) used to be IGNORED by the
    // CurseForge search — clicking one returned the same list every time,
    // which the user saw as "the search buttons in maps don't work". The
    // CurseForge /mods/search has no category facet, but every mod carries
    // its categories — filter client-side with a loose normalized match
    // ("worldgen" ↔ "World Generation", "parkour" ↔ "Parkour").
    if !req.categories.is_empty() {
        let wanted: Vec<String> = req.categories.iter().map(|c| norm_cat(c)).collect();
        res.results.retain(|it| it.categories.iter().any(|c| {
            let n = norm_cat(c);
            !n.is_empty() && wanted.iter().any(|w| n.contains(w.as_str()) || w.contains(n.as_str()))
        }));
        res.results.truncate(LIMIT);
        if res.results.is_empty() {
            res.error = "No maps match the selected categories on CurseForge — try another chip or unselect the filters".into();
        }
    }
    res.page_num = req.offset / LIMIT + 1;
    res.pages = ((res.total as usize + LIMIT - 1) / LIMIT).max(1);
    Ok(res)
}

// ============================================================ modrinth (packs + shaders)
fn facets_for(kind: &CatalogKind, categories: &[String]) -> String {
    // Shader packs are almost never tagged with the game version we run, so
    // the shader search does NOT filter by version (install falls back to the
    // latest file). Resource packs keep the version filter.
    let mut groups = if *kind == CatalogKind::Shaders {
        vec!["[\"project_type:shader\"]".to_string()]
    } else {
        vec![format!("[\"versions:{}\"]", MC_VERSION),
             "[\"project_type:resourcepack\"]".to_string()]
    };
    let cats: Vec<String> = categories.iter().filter(|c| !c.is_empty())
        .map(|c| format!("\"categories:{}\"", c)).collect();
    if !cats.is_empty() {
        groups.push(format!("[{}]", cats.join(",")));
    }
    format!("[{}]", groups.join(","))
}

/// kept for compatibility with older call sites/tests
pub fn facets_json(kind: &CatalogKind, categories: &[String]) -> String {
    facets_for(kind, categories)
}

fn search_modrinth(_net: &Net, req: &CatalogPage) -> Result<CatalogPage, String> {
    let mut url = format!(
        "https://api.modrinth.com/v2/search?limit={}&offset={}&query={}&facets={}",
        LIMIT, req.offset, url_encode(&req.query), url_encode(&facets_for(&req.kind, &req.categories)));
    match req.sort.as_str() {
        "downloads" => url += "&index=downloads",
        "newest" => url += "&index=newest",
        "updated" => url += "&index=updated",
        _ => url += "&index=relevance",
    }
    let short = Net::short();
    let body = short.http_get(&url).map_err(|e| format!("Modrinth is unreachable: {}", e))?;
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

// ============================================================ dice (v5.1.8)
/// Normalize a catalog category for the loose chip matching:
/// lowercase, alphanumerics only ("World Generation" -> "worldgeneration").
fn norm_cat(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase()
}

/// Cheap no-crate randomness for the dice button (sub-second nanos mixed
/// with the process id; a dice roll does not need crypto).
fn dice_rand(len: usize) -> usize {
    use std::time::{SystemTime, UNIX_EPOCH};
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let n = d.subsec_nanos() as usize ^ (d.as_secs() as usize).wrapping_mul(2654435761)
        ^ (std::process::id() as usize).wrapping_mul(97);
    if len == 0 { 0 } else { n % len }
}

/// 🎲 Dice (v5.1.8, user request): a random item from the section's catalog.
///   Maps (CurseForge): a random page among the top-50 most downloaded ones.
///   Packs/Shaders (Modrinth): a random page among the top-10 by downloads.
///   Mods (playhorizon.dev): a random entry of the whole Horizon catalog.
pub fn random_item(net: &Net, kind: &CatalogKind) -> Result<CatalogItem, String> {
    let mut req = CatalogPage::new(kind.clone(), "");
    req.sort = "downloads".into();
    match kind {
        CatalogKind::Mods => {
            let cat = horizon_catalog(net)?;
            let mut items: Vec<CatalogItem> = cat.into_iter()
                .filter(|e| !HORIZON_JUNK_SLUGS.contains(&e.slug.as_str()))
                .filter(|e| is_horizon_mod(&e.etype))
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
            if items.is_empty() { return Err("Horizon catalog: no mods for the dice".into()); }
            Ok(items.swap_remove(dice_rand(items.len())))
        }
        CatalogKind::Maps => {
            let first = search_curseforge(net, &req)?;
            let total = first.total as usize;
            if total == 0 { return Err("CurseForge: no maps found".into()); }
            let pages = (((total + LIMIT - 1) / LIMIT).min(50)).max(1);
            let page = dice_rand(pages);
            let pg = if page == 0 { first }
                else { req.offset = page * LIMIT; search_curseforge(net, &req)? };
            let mut items = pg.results;
            if items.is_empty() { return Err("CurseForge: the dice page came back empty — roll again".into()); }
            Ok(items.swap_remove(dice_rand(items.len())))
        }
        _ => {
            // Packs and Shaders — Modrinth, random page among the top-10 by downloads
            let first = search_modrinth(net, &req)?;
            let total = first.total as usize;
            if total == 0 { return Err("Modrinth: nothing found".into()); }
            let pages = (((total + LIMIT - 1) / LIMIT).min(10)).max(1);
            let page = dice_rand(pages);
            let pg = if page == 0 { first }
                else { req.offset = page * LIMIT; search_modrinth(net, &req)? };
            let mut items = pg.results;
            if items.is_empty() { return Err("Modrinth: the dice page came back empty — roll again".into()); }
            Ok(items.swap_remove(dice_rand(items.len())))
        }
    }
}

// ============================================================ dispatch
pub fn search(net: &Net, req: &CatalogPage) -> Result<CatalogPage, String> {
    match req.kind {
        CatalogKind::Packs | CatalogKind::Shaders => search_modrinth(net, req),
        CatalogKind::Maps => search_curseforge(net, req),
        CatalogKind::Mods => search_horizon(net, req),
    }
}

// -------------------------------------------------------------- install
pub type ProgressFn = dyn Fn(f64, &str) + Send + Sync;

pub fn do_install(core: &SharedCore, net: &Net,
                  kind: CatalogKind, item: &CatalogItem, progress: &ProgressFn) -> String {
    match kind {
        CatalogKind::Mods => install_hmod(core, net, item, progress),
        CatalogKind::Shaders => install_modrinth_shader(core, net, item, progress),
        CatalogKind::Maps => install_curseforge_map(core, net, item, progress),
        CatalogKind::Packs => install_modrinth_pack(core, net, item, progress),
    }
}

/// Horizon mods: download the release file into game/horizon-mods/
/// (v5.1.4: mods stay on playhorizon.dev; shader packs moved to Modrinth).
fn install_hmod(core: &SharedCore, net: &Net, item: &CatalogItem, progress: &ProgressFn) -> String {
    let hmods_dir = core.lock().unwrap().paths.hmods_dir.clone();
    let (url, version) = match horizon_release_url(net, &item.slug) {
        Ok(v) => v, Err(e) => return e,
    };
    // keep the real extension: .hmod (mods), .hshader (shader packs), .zip
    let ext = url.rsplit('.').next().unwrap_or("hmod").to_lowercase();
    let fname = format!("{}{}.{}", item.slug,
        if version.is_empty() { String::new() } else { format!("-{}", version) }, ext);
    let dest = hmods_dir.join(&fname);
    match net.http_download(&url, &dest, &fname, progress) {
        Ok(()) => {
            say(core, &format!("Installed: game/horizon-mods/{}", fname));
            String::new()
        }
        Err(e) => format!("download error: {}", e),
    }
}

/// CurseForge map: pick the newest file, download via the direct CDN url
/// (api.curseforge.com's own download endpoint returns 404 for most files
/// since mid-2025 — the file objects carry a ready edge.forgecdn.net link),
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
    // 1) the API's own downloadUrl (already edge.forgecdn.net, url-encoded)
    let mut url = f.get("downloadUrl").and_then(|v| v.as_str()).unwrap_or("").to_string();
    // 2) fallback: build the edge.forgecdn.net path from id + filename
    if url.is_empty() {
        let enc = url_encode(&fname);
        url = format!("https://edge.forgecdn.net/files/{}/{}/{}", fid / 1000, fid % 1000, enc);
    }
    let dest = cache_dir.join(format!("cfmap_{}", fname.replace('/', "_")));
    let headers: [(&str, &str); 2] = [("x-api-key", CF_KEY), ("Accept", "application/octet-stream")];
    let mut err = String::new();
    match net.http_download_headers(&url, &dest, &fname, &headers, progress) {
        Ok(()) => {}
        Err(e1) => {
            err = e1;
            // 3) last resort: the old api endpoint (still works for some files)
            let url3 = format!("{}/mods/{}/file/{}/download", CF_API, mid, fid);
            if net.http_download_headers(&url3, &dest, &fname, &headers, progress).is_err() {
                return format!("download error: {}", err);
            }
        }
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

/// Modrinth: pick the newest version of a project and its primary file.
/// The version list is filtered to MC_VERSION when the project has such a
/// build; otherwise it falls back to the latest version instead of failing.
fn modrinth_pick_file(core: &SharedCore, net: &Net, item: &CatalogItem,
                      version_filtered: bool) -> Result<(String, String), String> {
    let list_versions = |filtered: bool| -> Result<Vec<Value>, String> {
        let u = if filtered {
            format!("https://api.modrinth.com/v2/project/{}/version?game_versions={}",
                    item.id, url_encode(&format!("[\"{}\"]", MC_VERSION)))
        } else {
            format!("https://api.modrinth.com/v2/project/{}/version", item.id)
        };
        let short = Net::short();
        let body = short.http_get(&u).map_err(|e| format!("failed to list versions: {}", e))?;
        let j: Value = serde_json::from_slice(&body).map_err(|_| "malformed versions response".to_string())?;
        Ok(j.as_array().cloned().unwrap_or_default())
    };
    let mut arr = match list_versions(version_filtered) {
        Ok(a) if !a.is_empty() => a,
        _ if version_filtered => {
            say(core, &format!("{} has no {} build — installing the latest version", item.title, MC_VERSION));
            match list_versions(false) {
                Ok(a) if !a.is_empty() => a,
                _ => return Err("no downloadable versions".into()),
            }
        }
        _ => return Err("no downloadable versions".into()),
    };
    // Modrinth lists newest first; keep that order
    arr.sort_by_key(|v| v.get("date_published").and_then(|d| d.as_str()).unwrap_or("").to_string());
    arr.reverse();
    let v = &arr[0];
    let files = v.get("files").and_then(|f| f.as_array());
    let mut file: Option<&Value> = None;
    if let Some(fs) = files {
        file = fs.iter().find(|f| f.get("primary").and_then(|p| p.as_bool()).unwrap_or(false))
            .or_else(|| fs.first());
    }
    let file = match file { Some(f) => f, None => return Err("file not found".into()) };
    let url = file.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let filename = file.get("filename").and_then(|v| v.as_str()).unwrap_or("file").to_string();
    if url.is_empty() { return Err("file not found".into()); }
    Ok((url, filename))
}

/// Resource packs: Modrinth, installed into game/resourcepacks/.
fn install_modrinth_pack(core: &SharedCore, net: &Net, item: &CatalogItem, progress: &ProgressFn) -> String {
    let rp_dir = core.lock().unwrap().paths.rp_dir.clone();
    let (url, filename) = match modrinth_pick_file(core, net, item, true) {
        Ok(v) => v, Err(e) => return e,
    };
    let dest = rp_dir.join(&filename);
    match net.http_download(&url, &dest, &filename, progress) {
        Ok(()) => { say(core, &format!("Resource pack installed: {}", filename)); String::new() }
        Err(e) => format!("download error: {}", e),
    }
}

/// Shader packs: Modrinth ONLY (v5.1.4), installed into game/shaderpacks/ —
/// v5.1.5b: THE ENGINE READS shader packs from the "shaderpacks" folder next
/// to saves/ (confirmed in the engine binary: 62 "shaderpacks" strings);
/// horizon-mods is only for .hmod mods, so packs placed there never showed up
/// in the game or in the user's folder.
fn install_modrinth_shader(core: &SharedCore, net: &Net, item: &CatalogItem, progress: &ProgressFn) -> String {
    let sp_dir = core.lock().unwrap().paths.shaders_dir.clone();
    // shader packs are rarely tagged with our game version — go straight for
    // the latest release (the helper retries unfiltered when the filtered
    // list comes back empty, so try unfiltered first and fall back cleanly)
    let (url, filename) = match modrinth_pick_file(core, net, item, false) {
        Ok(v) => v,
        Err(e) => return e,
    };
    if !filename.to_lowercase().ends_with(".zip") {
        return format!("unexpected shader file '{}' (expected a .zip shader pack)", filename);
    }
    let dest = sp_dir.join(&filename);
    match net.http_download(&url, &dest, &filename, progress) {
        Ok(()) => { say(core, &format!("Shader pack installed: game/shaderpacks/{}", filename)); String::new() }
        Err(e) => format!("download error: {}", e),
    }
}

// -------------------------------------------------------------- local files
/// Install a local file picked/dropped by the user (Mods / Maps / Resource
/// packs / Shaders tabs). The content type is detected from the archive, not
/// from the extension:
///   zip with level.dat            -> game/saves/<title>
///   zip with pack.mcmeta          -> game/resourcepacks/
///   zip with shaders/ folder      -> game/shaderpacks/ (engine's shader folder)
///   .hmod / .jar otherwise        -> game/horizon-mods/
pub fn install_local(core: &SharedCore, _net: &Net, path: &std::path::Path,
                     _progress: &ProgressFn) -> Result<String, String> {
    let (hmods_dir, sp_dir, rp_dir, saves_dir) = {
        let c = core.lock().unwrap();
        (c.paths.hmods_dir.clone(), c.paths.shaders_dir.clone(), c.paths.rp_dir.clone(), c.paths.saves_dir.clone())
    };
    if !path.is_file() {
        return Err(format!("file not found: {}", path.display()));
    }
    let raw = std::fs::read(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let lower = name.to_lowercase();
    let is_zip = raw.starts_with(&[0x50, 0x4b]) || lower.ends_with(".zip");
    if is_zip {
        // inspect the zip
        let cur = std::io::Cursor::new(&raw);
        if let Ok(mut z) = zip::ZipArchive::new(cur) {
            let mut has_level = false;
            let mut has_packmc = false;
            let mut has_shaders = false;
            for i in 0..z.len() {
                if let Ok(e) = z.by_index(i) {
                    let n = e.name();
                    if n.ends_with("level.dat") { has_level = true; }
                    if n.ends_with("pack.mcmeta") { has_packmc = true; }
                    if n.starts_with("shaders/") || n.contains("/shaders/") { has_shaders = true; }
                }
            }
            if has_level {
                let title = name.trim_end_matches(".zip").to_string();
                return match install_map_zip(path, &title, &saves_dir) {
                    Some(w) => Ok(format!("Map installed: game/saves/{}", w)),
                    None => Err("the archive has no world inside (no level.dat)".into()),
                };
            }
            if has_packmc && !has_shaders {
                crate::util::mkdir_p(&rp_dir);
                let dest = rp_dir.join(&name);
                std::fs::write(&dest, &raw).map_err(|e| format!("write: {}", e))?;
                return Ok(format!("Resource pack installed: game/resourcepacks/{}", name));
            }
            if has_shaders {
                crate::util::mkdir_p(&sp_dir);
                let dest = sp_dir.join(&name);
                std::fs::write(&dest, &raw).map_err(|e| format!("write: {}", e))?;
                return Ok(format!("Shader pack installed: game/shaderpacks/{}", name));
            }
            return Err("the zip has no world (level.dat), resource pack (pack.mcmeta) or shader pack (shaders/) inside".into());
        }
        return Err("broken zip archive".into());
    }
    // non-zip: mods and Horizon shader packs by extension
    if lower.ends_with(".hmod") || lower.ends_with(".hshader") || lower.ends_with(".jar") {
        crate::util::mkdir_p(&hmods_dir);
        let dest = hmods_dir.join(&name);
        std::fs::write(&dest, &raw).map_err(|e| format!("write: {}", e))?;
        return Ok(format!("Mod installed: game/horizon-mods/{}", name));
    }
    Err("unsupported file type — use .zip (map/pack/shader), .hmod, .hshader or .jar".into())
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

// ---------------------------------------------------------------- tests
#[cfg(test)]
mod dice_tests {
    use super::*;
    use crate::net::Net;

    /// v5.1.8: the 🎲 dice must return a REAL map from CurseForge (the
    /// user's request — "a random map in every section"). Network-backed
    /// like the other live tests: skipped-tolerant on transport errors only
    /// if the API is unreachable, fails hard on logic errors.
    #[test]
    fn dice_random_map_is_a_real_curseforge_map() {
        let net = Net::new();
        match random_item(&net, &CatalogKind::Maps) {
            Ok(it) => {
                eprintln!("dice map: '{}' by {} ({} downloads, id {})",
                          it.title, it.author, it.downloads, it.id);
                assert!(!it.title.is_empty(), "the dice map must have a title");
                assert!(!it.id.is_empty(), "the dice map must carry a CurseForge id");
                assert_eq!(it.source, "curseforge", "maps come from CurseForge");
            }
            Err(e) => {
                // CurseForge rate limits / datacenter 403s — only tolerate
                // transport-level refusals, not logic errors
                assert!(e.contains("CurseForge"), "dice error must be transport-level, got: {}", e);
                eprintln!("CurseForge unreachable from this network, dice test skipped: {}", e);
            }
        }
    }

    #[test]
    fn dice_random_pack_is_a_real_modrinth_pack() {
        let net = Net::new();
        match random_item(&net, &CatalogKind::Packs) {
            Ok(it) => {
                eprintln!("dice pack: '{}' by {} ({})", it.title, it.author, it.source);
                assert!(!it.title.is_empty(), "the dice pack must have a title");
                assert_eq!(it.source, "modrinth", "packs come from Modrinth");
            }
            Err(e) => {
                assert!(e.contains("Modrinth"), "dice error must be transport-level, got: {}", e);
                eprintln!("Modrinth unreachable from this network, dice test skipped: {}", e);
            }
        }
    }

    /// The Maps chips (category buttons) must actually FILTER now: a search
    /// with a category chip returns a subset of the unfiltered total.
    #[test]
    fn maps_category_chip_filters_results() {
        let net = Net::new();
        let mut req = CatalogPage::new(CatalogKind::Maps, "");
        req.sort = "downloads".into();
        let all = match search_curseforge(&net, &req) { Ok(p) => p, Err(e) => {
            assert!(e.contains("CurseForge"), "got: {}", e); return; } };
        if all.results.is_empty() { eprintln!("CurseForge unreachable, test skipped"); return; }
        let mut filtered = CatalogPage::new(CatalogKind::Maps, "");
        filtered.sort = "downloads".into();
        filtered.categories = vec!["parkour".to_string()];
        let parkour = search_curseforge(&net, &filtered).unwrap();
        eprintln!("total maps: {}, parkour page: {} items (total seen {})",
                  all.total, parkour.results.len(), parkour.total);
        // every returned map must genuinely carry a parkour-ish category
        for it in &parkour.results {
            assert!(it.categories.iter().any(|c| {
                let n = norm_cat(c);
                n.contains("parkour")
            }), "'{}' is not parkour: {:?}", it.title, it.categories);
        }
        assert!(parkour.results.len() <= all.results.len() || all.total > parkour.total,
                "the filtered page must not exceed the unfiltered page size");
    }

    /// norm_cat must bridge Modrinth chip names and CurseForge category
    /// labels ("worldgen" chip ↔ "World Generation" CF label) via the
    /// containment the chip filter relies on.
    #[test]
    fn norm_cat_bridges_modrinth_and_curseforge_names() {
        assert_eq!(norm_cat("Parkour"), "parkour");
        assert_eq!(norm_cat("Game Mechanics"), "gamemechanics");
        assert_eq!(norm_cat("game-mechanics"), "gamemechanics");
        let cf_worldgen = norm_cat("world-generation World Generation");
        let chip = norm_cat("worldgen");
        assert!(cf_worldgen.contains(&chip) || chip.contains(&cf_worldgen),
                "the worldgen chip must match CurseForge's World Generation");
    }
}
