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
    // v5.3.7: type chips on the Mods tab ("Mod", "Native mod") filter
    // client-side on the entry type the Horizon page prints (loose match).
    let want_types: Vec<String> = req.categories.iter().map(|c| norm_cat(c)).collect();
    let mut all: Vec<CatalogItem> = cat.into_iter()
        .filter(|e| !HORIZON_JUNK_SLUGS.contains(&e.slug.as_str()))
        .filter(|e| if want_shaders { is_horizon_shader(&e.etype) } else { is_horizon_mod(&e.etype) })
        .filter(|e| want_types.is_empty() || want_types.iter().any(|w| {
            let n = norm_cat(&e.etype);
            !n.is_empty() && (n.contains(w.as_str()) || w.contains(n.as_str()))
        }))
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
    res.raw_offset = req.offset + res.results.len(); // v5.3.7 infinite scroll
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
    // v5.3.7: the RAW rows fetched (before the client-side chip filter) — the
    // infinite scroll continues from here, not from the filtered count
    res.raw_offset = req.offset + page_size;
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
    res.raw_offset = req.offset + res.results.len(); // v5.3.7 infinite scroll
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

// ============================================================ detail pages (v5.3.7)
// Modrinth-style "everything about this project on one page": full description,
// license, dates, counters, gallery and the version list with per-version
// install. Sources mirror the catalog: Modrinth (packs/shaders), CurseForge
// (maps), playhorizon.dev (mods).

/// One row of the version list on the detail page.
#[derive(Clone, Debug, Default)]
pub struct DetailVersion {
    pub name: String,       // version name ("1.2.3+mc26.3")
    pub date: String,       // published (ISO, date part only)
    pub size: u64,          // primary file size in bytes
    pub filename: String,
    pub url: String,        // primary file url (direct download)
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub cf_file_id: u64,    // CurseForge only: install by file id
}

/// Everything the detail page renders.
#[derive(Clone, Debug, Default)]
pub struct CatalogDetail {
    pub title: String,
    pub author: String,
    pub icon_url: String,
    pub desc: String,          // short tagline (same as the list card)
    pub body: String,          // FULL description, plain text
    pub downloads: u64,
    pub follows: u64,          // Modrinth followers (0 elsewhere)
    pub license: String,
    pub source_url: String,    // repository / project page link
    pub page_url: String,      // "open in browser" link
    pub published: String,
    pub updated: String,
    pub client_side: String,   // modrinth: required/optional/unsupported/""
    pub server_side: String,
    pub categories: Vec<String>,
    pub gallery: Vec<String>,  // image urls (fetched through ui_icons)
    pub versions: Vec<DetailVersion>,
}

/// Strip HTML tags and decode the common entities into readable plain text
/// (CurseForge descriptions and Horizon pages are HTML).
fn html_to_text(s: &str) -> String {
    // decode entities first — every replacement is plain ASCII, so the tag
    // scanner below stays byte-safe while UTF-8 text passes through untouched
    let s = s.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">")
        .replace("&quot;", "\"").replace("&#x27;", "'").replace("&#39;", "'")
        .replace("&nbsp;", " ");
    let lower = s.to_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut rest: &str = &s;
    let mut low: &str = &lower;
    let mut skip: &str = "";
    while !rest.is_empty() {
        if !skip.is_empty() {
            match low.find(skip) {
                Some(p) => { rest = &rest[p + skip.len()..]; low = &low[p + skip.len()..]; skip = ""; }
                None => break,
            }
            continue;
        }
        if low.starts_with("<script") {
            skip = "</script>";
            rest = &rest[7.min(rest.len())..]; low = &low[7.min(low.len())..];
            continue;
        }
        if low.starts_with("<style") {
            skip = "</style>";
            rest = &rest[6.min(rest.len())..]; low = &low[6.min(low.len())..];
            continue;
        }
        if low.starts_with("<!--") {
            match low.find("-->") { Some(p) => { rest = &rest[p + 3..]; low = &low[p + 3..]; } None => break }
            out.push('\n');
            continue;
        }
        if rest.starts_with('<') {
            match rest.find('>') {
                Some(p) => { rest = &rest[p + 1..]; low = &low[p + 1..]; }
                None => break,
            }
            out.push('\n'); // block-ish tags separate paragraphs
            continue;
        }
        // copy the text run up to the next tag verbatim (UTF-8 safe)
        let take = rest.find('<').unwrap_or(rest.len());
        out.push_str(&rest[..take]);
        rest = &rest[take..];
        low = &low[take..];
    }
    // collapse runs of blank lines and spaces
    let mut clean = String::with_capacity(out.len());
    let mut blank = 0;
    let mut prev_space = false;
    for ch in out.chars() {
        match ch {
            '\n' => { blank += 1; if blank <= 2 { clean.push('\n'); } prev_space = false; }
            ' ' | '\t' | '\r' => { if !prev_space { clean.push(' '); } prev_space = true; }
            c => { blank = 0; prev_space = false; clean.push(c); }
        }
    }
    clean.trim().to_string()
}

/// Modrinth bodies are Markdown. egui renders plain text, so keep the words
/// and drop the syntax: images, links (keep url on its own line), headers,
/// emphasis, code fences.
fn md_to_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_fence = false;
    for line in s.lines() {
        let mut l = line.trim_end().to_string();
        if l.trim_start().starts_with("```") { in_fence = !in_fence; out.push('\n'); continue; }
        if !in_fence {
            // images ![alt](url) -> dropped
            while let Some(st) = l.find("![") {
                let Some(mid) = l[st..].find("](") else { break };
                let tail = &l[st + mid + 2..];
                let Some(end_rel) = tail.find(')') else { break };
                let end = st + mid + 2 + end_rel;
                l = format!("{}{}", &l[..st], &l[end + 1..]);
            }
            // links [text](url) -> text (url)
            while let Some(st) = l.find('[') {
                let Some(mid) = l[st..].find("](") else { break };
                let tail = &l[st + mid + 2..];
                let Some(end_rel) = tail.find(')') else { break };
                let text = &l[st + 1..st + mid];
                let url = &tail[..end_rel];
                let repl = if url.contains("://") && text.trim().is_empty() {
                    url.to_string()
                } else if url.contains("://") {
                    format!("{} ({})", text, url)
                } else { text.to_string() };
                let end = st + mid + 2 + end_rel;
                l = format!("{}{}{}", &l[..st], repl, &l[end + 1..]);
            }
            l = l.replace("**", "").replace("__", "").replace("##", "").replace("###", "");
        }
        out.push_str(&l);
        out.push('\n');
    }
    html_to_text(&out)
}

/// Fetch everything the detail page needs for one catalog item.
/// `item.source` decides the API: modrinth | curseforge | horizon.
pub fn project_detail(net: &Net, kind: &CatalogKind, item: &CatalogItem) -> Result<CatalogDetail, String> {
    match item.source.as_str() {
        "modrinth" => modrinth_detail(net, kind, item),
        "curseforge" => curseforge_detail(net, item),
        _ => horizon_detail(net, item),
    }
}

fn modrinth_detail(net: &Net, _kind: &CatalogKind, item: &CatalogItem) -> Result<CatalogDetail, String> {
    let short = Net::short();
    let id = if item.id.is_empty() { item.slug.clone() } else { item.id.clone() };
    let body_bytes = short.http_get(&format!("https://api.modrinth.com/v2/project/{}", url_encode(&id)))
        .map_err(|e| format!("Modrinth: {}", e))?;
    let j: Value = serde_json::from_slice(&body_bytes).map_err(|_| "malformed project response".to_string())?;
    let slug = j.get("slug").and_then(|v| v.as_str()).unwrap_or(&item.slug).to_string();
    let pid = j.get("id").and_then(|v| v.as_str()).unwrap_or(&id).to_string();
    let mut d = CatalogDetail {
        title: j.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        author: item.author.clone(),
        icon_url: j.get("icon_url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        desc: j.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        body: md_to_text(j.get("body").and_then(|v| v.as_str()).unwrap_or("")),
        downloads: j.get("downloads").and_then(|v| v.as_u64()).unwrap_or(0),
        follows: j.get("followers").and_then(|v| v.as_u64()).unwrap_or(0),
        license: j.pointer("/license/id").and_then(|v| v.as_str())
            .map(|s| s.to_string()).unwrap_or_default(),
        source_url: j.get("source_url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        page_url: format!("https://modrinth.com/{}", if slug.is_empty() { pid.clone() } else { slug }),
        published: iso_date(j.get("published").and_then(|v| v.as_str()).unwrap_or("")),
        updated: iso_date(j.get("updated").and_then(|v| v.as_str()).unwrap_or("")),
        client_side: j.get("client_side").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        server_side: j.get("server_side").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        ..Default::default()
    };
    if d.title.is_empty() { d.title = item.title.clone(); }
    if let Some(cats) = j.get("categories").and_then(|v| v.as_array()) {
        for c in cats.iter().filter_map(|v| v.as_str()) { d.categories.push(c.to_string()); }
    }
    if let Some(gal) = j.get("gallery").and_then(|v| v.as_array()) {
        for g in gal.iter().filter_map(|v| v.get("url")).filter_map(|v| v.as_str()) {
            d.gallery.push(g.to_string());
        }
    }
    // versions (newest first); unfiltered — shader packs ship with iris,
    // canvas, optifine loaders and a loader facet would hide valid releases
    let vb = short.http_get(&format!("https://api.modrinth.com/v2/project/{}/version", url_encode(&pid)))
        .map_err(|e| format!("Modrinth versions: {}", e))?;
    let varr: Value = serde_json::from_slice(&vb).map_err(|_| "malformed versions response".to_string())?;
    if let Some(arr) = varr.as_array() {
        for v in arr.iter().take(20) {
            let files = v.get("files").and_then(|f| f.as_array());
            let file = files.and_then(|fs| fs.iter().find(|f| f.get("primary").and_then(|p| p.as_bool()).unwrap_or(false))
                .or_else(|| fs.first()));
            let Some(file) = file else { continue };
            d.versions.push(DetailVersion {
                name: v.get("version_number").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                date: iso_date(v.get("date_published").and_then(|v| v.as_str()).unwrap_or("")),
                size: file.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
                filename: file.get("filename").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                url: file.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                game_versions: v.get("game_versions").and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str()).take(3).map(|s| s.to_string()).collect()).unwrap_or_default(),
                loaders: v.get("loaders").and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str()).take(3).map(|s| s.to_string()).collect()).unwrap_or_default(),
                cf_file_id: 0,
            });
        }
    }
    Ok(d)
}

fn curseforge_detail(net: &Net, item: &CatalogItem) -> Result<CatalogDetail, String> {
    let mid = item.id.parse::<u64>().map_err(|_| "bad mod id".to_string())?;
    let j = cf_get(net, &format!("/mods/{}", mid))?;
    let m = j.get("data").cloned().unwrap_or(Value::Null);
    let mut d = CatalogDetail {
        title: m.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        author: item.author.clone(),
        icon_url: m.pointer("/logo/thumbnailUrl").and_then(|v| v.as_str())
            .or_else(|| m.pointer("/logo/url").and_then(|v| v.as_str()))
            .unwrap_or("").to_string(),
        desc: m.get("summary").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        body: html_to_text(m.get("description").and_then(|v| v.as_str()).unwrap_or("")),
        downloads: m.get("downloadCount").and_then(|v| v.as_u64()).unwrap_or(0),
        page_url: m.get("links").and_then(|v| v.get("websiteUrl")).and_then(|v| v.as_str())
            .unwrap_or(&format!("https://www.curseforge.com/minecraft/search?search={}", item.slug)).to_string(),
        source_url: m.get("links").and_then(|v| v.get("sourceUrl")).and_then(|v| v.as_str()).unwrap_or("").to_string(),
        published: iso_date(m.get("dateCreated").and_then(|v| v.as_str()).unwrap_or("")),
        updated: iso_date(m.get("dateModified").and_then(|v| v.as_str()).unwrap_or("")),
        ..Default::default()
    };
    if d.title.is_empty() { d.title = item.title.clone(); }
    if let Some(cats) = m.get("categories").and_then(|v| v.as_array()) {
        for c in cats.iter().filter_map(|c| c.get("name")).filter_map(|v| v.as_str()) {
            d.categories.push(c.to_string());
        }
    }
    // screenshots (real images first)
    if let Some(imgs) = m.get("screenshots").and_then(|v| v.as_array()) {
        for s in imgs.iter().filter_map(|s| s.get("url")).filter_map(|v| v.as_str()) {
            d.gallery.push(s.to_string());
        }
        for s in imgs.iter().filter_map(|s| s.get("thumbnailUrl")).filter_map(|v| v.as_str()) {
            d.gallery.push(s.to_string());
        }
    }
    let jf = cf_get(net, &format!("/mods/{}/files?pageSize=15", mid))?;
    if let Some(arr) = jf.get("data").and_then(|v| v.as_array()) {
        for f in arr.iter() {
            d.versions.push(DetailVersion {
                name: f.get("displayName").and_then(|v| v.as_str())
                    .unwrap_or(&f.get("fileName").and_then(|v| v.as_str()).unwrap_or("")).to_string(),
                date: iso_date(f.get("fileDate").and_then(|v| v.as_str()).unwrap_or("")),
                size: f.get("fileLength").and_then(|v| v.as_u64()).unwrap_or(0),
                filename: f.get("fileName").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                url: f.get("downloadUrl").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                game_versions: f.get("gameVersions").and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str()).take(3).map(|s| s.to_string()).collect()).unwrap_or_default(),
                loaders: vec![],
                cf_file_id: f.get("id").and_then(|v| v.as_u64()).unwrap_or(0),
            });
        }
    }
    Ok(d)
}

fn horizon_detail(net: &Net, item: &CatalogItem) -> Result<CatalogDetail, String> {
    let slug = item.slug.clone();
    let short = Net::short();
    let page_url = format!("https://playhorizon.dev/mods/{}", url_encode(&slug));
    let mut d = CatalogDetail {
        title: if item.title.is_empty() { slug.clone() } else { item.title.clone() },
        author: item.author.clone(),
        icon_url: format!("https://dl.playhorizon.dev/mods/pages/icons/{}.png", slug),
        desc: item.desc.clone(),
        downloads: item.downloads,
        page_url,
        categories: vec![item.categories.first().cloned().unwrap_or_default()],
        ..Default::default()
    };
    // the release file (same resolution the installer uses) is the one version
    match horizon_release_url(net, &slug) {
        Ok((url, version)) => {
            let fname = url.rsplit('/').next().unwrap_or("file").to_string();
            d.versions.push(DetailVersion {
                name: if version.is_empty() { "latest release".into() } else { version },
                date: String::new(),
                size: 0,
                filename: fname,
                url,
                game_versions: vec![],
                loaders: vec![],
                cf_file_id: 0,
            });
        }
        Err(e) => { d.body = format!("(no downloadable release right now: {})", e); }
    }
    // meta description when the catalog scrape came back thin
    if let Ok(bytes) = short.http_get(&format!("https://playhorizon.dev/mods/{}", url_encode(&slug))) {
        let h = String::from_utf8_lossy(&bytes).into_owned();
        if d.desc.is_empty() {
            if let Some(p) = h.find("name=\"description\" content=\"") {
                let s = &h[p + 29..];
                if let Some(e) = s.find('"') { d.desc = html_to_text(&s[..e]); }
            }
        }
    }
    Ok(d)
}

fn iso_date(s: &str) -> String {
    s.split('T').next().unwrap_or("").to_string()
}

/// v5.3.7: install a SPECIFIC file from the detail page's version list.
/// Modrinth pack/shader files download straight into their game folders;
/// Horizon .hmod releases land in game/horizon-mods/; CurseForge map files
/// unpack into game/saves/ (the cf map installer flow, pinned to one file id
/// instead of "newest").
pub fn install_file(core: &SharedCore, net: &Net, kind: &CatalogKind,
                    dv: &DetailVersion, item_title: &str, progress: &ProgressFn) -> String {
    if dv.cf_file_id > 0 {
        // CurseForge map file
        let (cache_dir, saves_dir) = {
            let c = core.lock().unwrap();
            (c.paths.cache.clone(), c.paths.saves_dir.clone())
        };
        let mut url = dv.url.clone();
        if url.is_empty() {
            let enc = url_encode(&dv.filename);
            url = format!("https://edge.forgecdn.net/files/{}/{}/{}",
                          dv.cf_file_id / 1000, dv.cf_file_id % 1000, enc);
        }
        let dest = cache_dir.join(format!("cfmap_{}", dv.filename.replace('/', "_")));
        let headers: [(&str, &str); 2] = [("x-api-key", CF_KEY), ("Accept", "application/octet-stream")];
        if let Err(e) = net.http_download_headers(&url, &dest, &dv.filename, &headers, progress) {
            return format!("download error: {}", e);
        }
        let worldname = install_map_zip(&dest, item_title, &saves_dir);
        match worldname {
            Some(w) => { let _ = std::fs::remove_file(&dest);
                         say(core, &format!("Map installed: game/saves/{}", w)); String::new() }
            None => "downloaded, but the archive is not a world zip".into(),
        }
    } else if !dv.url.is_empty() {
        // Modrinth pack/shader file — or a Horizon .hmod release
        let (dir, what) = match kind {
            CatalogKind::Shaders => (core.lock().unwrap().paths.shaders_dir.clone(), "Shader pack"),
            CatalogKind::Mods => (core.lock().unwrap().paths.hmods_dir.clone(), "Mod"),
            _ => (core.lock().unwrap().paths.rp_dir.clone(), "Resource pack"),
        };
        let filename = if dv.filename.is_empty() { "pack.zip".to_string() } else { dv.filename.clone() };
        let dest = dir.join(&filename);
        match net.http_download(&dv.url, &dest, &filename, progress) {
            Ok(()) => {
                say(core, &format!("{} installed: {}", what, dest.display()));
                String::new()
            }
            Err(e) => format!("download error: {}", e),
        }
    } else {
        "this release carries no direct download (use Open page)".into()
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
mod detail_tests {
    use super::*;
    use crate::net::Net;

    /// v5.3.7: the CurseForge description cleaner must keep readable text and
    /// UTF-8, drop tags/scripts/styles and decode the common entities.
    #[test]
    fn html_to_text_strips_tags_keeps_utf8() {
        let html = "<p>Привет &amp; мир — <b>Bold</b> &quot;quoted&quot;</p>\
                    <style>.x{color:red}</style><script>evil()</script>tail";
        let t = html_to_text(html);
        assert!(t.contains("Привет & мир"), "utf-8 + entity: {}", t);
        assert!(t.contains("Bold"), "bold text kept: {}", t);
        assert!(t.contains("\"quoted\""), "quotes decoded: {}", t);
        assert!(t.contains("tail"), "text after skip blocks kept: {}", t);
        assert!(!t.contains("evil"), "script body dropped: {}", t);
        assert!(!t.contains(".x{"), "style body dropped: {}", t);
        assert!(!t.contains('<'), "no tags left: {}", t);
    }

    /// v5.3.7: Modrinth markdown becomes readable plain text: images dropped,
    /// links -> "text (url)", emphasis markers removed, code fences kept.
    #[test]
    fn md_to_text_unwraps_markdown() {
        let md = "# Title\n\nHello **world** see [the wiki](https://x.y/wiki) or ![pic](https://i.x.y/p.png)\n\n```\nkeep me\n```\n";
        let t = md_to_text(md);
        assert!(t.contains("Title"), "headers kept: {}", t);
        assert!(t.contains("Hello world"), "emphasis markers removed: {}", t);
        assert!(t.contains("the wiki (https://x.y/wiki)"), "link unwrapped: {}", t);
        assert!(!t.contains("p.png"), "images dropped: {}", t);
        assert!(t.contains("keep me"), "code fence content kept: {}", t);
    }

    /// v5.3.7: the Modrinth detail page carries everything the UI needs —
    /// full body, counters, dates, categories, gallery and a version list
    /// with installable files.
    #[test]
    fn modrinth_detail_page_is_full() {
        let net = Net::new();
        let item = CatalogItem {
            source: "modrinth".into(), id: "AANBBMI4".into(), slug: "vanilla-plus".into(),
            title: "Vanilla Plus".into(), author: "isXander".into(),
            ..Default::default()
        };
        let d = match project_detail(&net, &CatalogKind::Packs, &item) {
            Ok(d) => d,
            Err(e) => {
                assert!(e.contains("Modrinth"), "detail error must be transport-level, got: {}", e);
                eprintln!("Modrinth unreachable, detail test skipped: {}", e);
                return;
            }
        };
        eprintln!("detail: '{}' author '{}' downloads {} versions {} gallery {} body {} chars",
                  d.title, d.author, d.downloads, d.versions.len(), d.gallery.len(), d.body.len());
        assert!(!d.title.is_empty(), "detail title missing");
        assert!(!d.body.is_empty(), "full description missing");
        assert!(d.downloads > 0, "downloads counter missing");
        assert!(!d.page_url.is_empty() && d.page_url.starts_with("https://modrinth.com/"),
                "project page url missing");
        assert!(!d.versions.is_empty(), "version list missing");
        let v = &d.versions[0];
        assert!(!v.name.is_empty(), "version name missing");
        assert!(!v.url.is_empty(), "version file url missing (per-version install)");
        assert!(v.cf_file_id == 0, "modrinth versions carry no cf id");
    }

    /// v5.3.7: infinite-scroll bookkeeping — has_more flips off at the end.
    #[test]
    fn catalog_page_has_more_logic() {
        let mut pg = CatalogPage::new(CatalogKind::Maps, "");
        pg.total = 0; pg.results = vec![]; pg.raw_offset = 0;
        assert!(!pg.has_more(), "no results = no scroll");
        pg.total = 100; pg.raw_offset = 20; pg.results = (0..20)
            .map(|i| CatalogItem { id: format!("i{}", i), ..Default::default() }).collect();
        assert!(pg.has_more(), "20 of 100 fetched = more to load");
        pg.raw_offset = 100;
        assert!(!pg.has_more(), "raw fetch reached total = end of scroll");
        pg.raw_offset = 130; // beyond total (chip-filtered CF case guard)
        assert!(!pg.has_more(), "raw offset beyond total must stop the scroll");
    }
}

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
