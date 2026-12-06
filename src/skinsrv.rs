// skinsrv.rs — local HTTP service on 127.0.0.1 that feeds the engine with
// discovery endpoints (skins of ALL players resolve through ely.by) and the
// player's own skin (works even for offline sessions).
//
// Skin pipeline (v5.1): the Horizon engine can only download textures from
// textures.minecraft.net/texture/{id}. ely.by skins live on ely.by hosts, so
// the launcher now:
//   1. rewrites every SKIN url (own profile, other players, lookup-by-name)
//      to http://127.0.0.1:<port>/texture/<key>.png
//   2. downloads the real png into data/skins/cache/<key>.png
//   3. serves it on /texture/<key> (also on /t/<key> — the patched engine
//      template lands there, with the 'z' padding stripped)
use crate::core::SharedCore;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::TcpListener;

const PORTS: [u16; 8] = [26230, 26231, 26232, 26233, 26234, 26235, 26236, 26237];

pub struct SkinSrv {
    pub port: u16,
    pub discovery_url: String,
    pub profile_url: String,
}

/// Start the service in a background thread. Returns port + URLs it serves.
pub fn start(core: SharedCore) -> Option<SkinSrv> {
    let mut bound = None;
    for p in PORTS {
        if let Ok(l) = TcpListener::bind(("127.0.0.1", p)) {
            bound = Some(l);
            break;
        }
    }
    let listener = bound?;
    let port = listener.local_addr().ok()?.port();
    let discovery_url = format!("http://127.0.0.1:{}/minecraft/client", port);
    let profile_url = format!("http://127.0.0.1:{}/minecraft/profile", port);
    std::thread::spawn(move || serve(listener, core));
    Some(SkinSrv { port, discovery_url, profile_url })
}

fn serve(listener: TcpListener, core: SharedCore) {
    for stream in listener.incoming().flatten() {
        let core = core.clone();
        std::thread::spawn(move || {
            let mut s = stream;
            let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(10)));
            let mut buf = [0u8; 8192];
            let mut req = Vec::new();
            for _ in 0..8 {
                match s.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        req.extend_from_slice(&buf[..n]);
                        if req.windows(4).any(|w| w == b"\r\n\r\n") { break; }
                    }
                    Err(_) => break,
                }
            }
            let head = String::from_utf8_lossy(&req);
            let path = head.split(' ').nth(1).unwrap_or("/").to_string();
            let path_q = path.split('?').next().unwrap_or("/").to_string();
            let (status, ctype, body) = route(&core, &path_q);
            let resp = format!(
                "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                status, ctype, body.len());
            let _ = s.write_all(resp.as_bytes());
            let _ = s.write_all(&body);
            let _ = s.flush();
        });
    }
}

fn route(core: &SharedCore, path: &str) -> (&'static str, &'static str, Vec<u8>) {
    if path.starts_with("/minecraft/profile") {
        return own_profile(core);
    }
    // v5.1.4: local stubs for the MSA endpoints (chat signing / telemetry).
    // The engine used to call api.minecraftservices.com with an ely.by token
    // and logged "Failed to retrieve profile key pair: InvalidSession". The
    // discovery document now points those endpoints here, so the engine gets
    // a clean local answer (404/empty) and skips chat signing — no Microsoft
    // servers contacted at all.
    if path == "/publickeys" || path == "/player/certificates" {
        return ("404 Not Found", "application/json", b"{}".to_vec());
    }
    if path == "/player/attributes" || path == "/presence" || path == "/player/report" {
        return ("200 OK", "application/json", b"{}".to_vec());
    }
    if let Some(uuid) = path.strip_prefix("/profile/") {
        return profile_by_id(core, uuid.trim_matches('/').to_string());
    }
    if let Some(name) = path.strip_prefix("/profileByName/") {
        return profile_by_name_route(core, name.trim_matches('/').to_string());
    }
    if path.starts_with("/texture/") || path.starts_with("/t/") {
        return serve_texture(core, path);
    }
    if path.starts_with("/skin.png") {
        return local_skin(core);
    }
    // anything else (including /minecraft/client with any padding) => discovery
    let me = snapshot_me(core);
    ("200 OK", "application/json", discovery_json(&me))
}

/// Snapshot of what we need from the core (taken under a single short lock).
struct Me {
    port: u16,
    name: String,
    uuid: String,
    has_session: bool,
    use_local_skin: bool,
    skin_url: String,
    skin_model: String,
}

fn snapshot_me(core: &SharedCore) -> Me {
    let c = core.lock().unwrap();
    Me {
        port: c.skinsrv_port,
        name: c.session.as_ref().map(|s| s.name.clone()).unwrap_or_default(),
        uuid: c.session.as_ref().map(|s| s.uuid.clone()).unwrap_or_default(),
        has_session: c.session.is_some(),
        use_local_skin: c.local_skin.is_file(),
        skin_url: c.session.as_ref().map(|s| s.skin_url.clone()).unwrap_or_default(),
        skin_model: c.session.as_ref().map(|s| s.skin_model.clone()).unwrap_or_default(),
    }
}

/// Mojang-style discovery document; session endpoints point at ely.by.
/// The engine also resolves players by NAME (getByName) — required for
/// other players' skins to resolve at all.
/// v5.1.4: getPublicKeys/getCertificates/getAttributes/updateAttributes/
/// updatePresence/sendReport point at the local service (see route() stubs).
fn discovery_json(me: &Me) -> Vec<u8> {
    let base = format!("http://127.0.0.1:{}", me.port);
    let ely = "https://authserver.ely.by/api/authlib-injector";
    let j = serde_json::json!({
        "environment": "prod",
        "product": "minecraft",
        "discovery": {
            "authentication": { "endpoints": {
                "getPublicKeys": { "uri": format!("{}/publickeys", base) }
            }},
            "session": { "endpoints": {
                "getProfileById": { "uri": format!("{}/profile/{{profileId}}", base) },
                "getByName": { "uri": format!("{}/profileByName/{{name}}", base) },
                "verify": { "uri": format!("{}/authserver/hasJoined", ely) },
                "join": { "uri": format!("{}/authserver/join", ely) }
            }},
            "player": { "endpoints": {
                "updatePresence": { "uri": format!("{}/presence", base) },
                "sendReport": { "uri": format!("{}/player/report", base) },
                "getAttributes": { "uri": format!("{}/player/attributes", base) },
                "getCertificates": { "uri": format!("{}/player/certificates", base) },
                "updateAttributes": { "uri": format!("{}/player/attributes", base) }
            }}
        }
    });
    serde_json::to_vec(&j).unwrap_or_default()
}

// -------------------------------------------------------------- textures
fn b64e(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | (b[2] as u32);
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn b64decode(s: &str) -> Vec<u8> {
    const TBL: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut val: u32 = 0;
    let mut valb: i32 = -8;
    for c in s.bytes() {
        if c == b'=' { break; }
        let f = match TBL.iter().position(|&t| t == c) { Some(f) => f, None => continue };
        val = (val << 6) | f as u32;
        valb += 6;
        if valb >= 0 { out.push(((val >> valb) & 0xFF) as u8); valb -= 8; }
    }
    out
}

fn dashed(uuid: &str) -> String {
    if uuid.contains('-') { return uuid.to_string(); }
    if uuid.len() == 32 {
        format!("{}-{}-{}-{}-{}", &uuid[0..8], &uuid[8..12], &uuid[12..16], &uuid[16..20], &uuid[20..32])
    } else { uuid.to_string() }
}

fn textures_cache_dir(core: &SharedCore) -> std::path::PathBuf {
    let d = { core.lock().unwrap().paths.skins.join("cache") };
    crate::util::mkdir_p(&d);
    d
}

fn key_ok(key: &str) -> bool {
    !key.is_empty() && key.len() <= 80
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn cache_path(core: &SharedCore, key: &str) -> Option<std::path::PathBuf> {
    if !key_ok(key) { return None; }
    Some(textures_cache_dir(core).join(format!("{}.png", key)))
}

/// Download a skin png (ely.by or any other host) into the texture cache.
/// Returns the cache key on success.
fn cache_skin_bytes(core: &SharedCore, net: &crate::net::Net, url: &str) -> Option<String> {
    let key = crate::util::sha256_bytes(url.as_bytes())[..32].to_string();
    let path = cache_path(core, &key)?;
    if path.is_file() { return Some(key); }
    let data = net.http_get(url).ok()?;
    if !data.starts_with(&[0x89, b'P', b'N', b'G']) { return None; }
    crate::util::write_file(&path, &data);
    Some(key)
}

// -------------------------------------------------------------- profile cache
// v5.1.4: profile answers are cached on disk and served stale when ely.by is
// slow or unreachable. Together with the 4s/8s Net::skin() agent this makes
// sure the engine NEVER waits on a blocked network thread (the old 120s read
// timeout froze the game — stuck-in-chunk, then crash).

fn cache_name_key(name: &str) -> String {
    let lower = name.to_lowercase();
    crate::util::sha256_bytes(lower.as_bytes())[..24].to_string()
}

/// Store a rewritten profile body by uuid, plus the name->uuid mapping.
fn cache_profile(core: &SharedCore, uuid: &str, name: &str, body: &[u8]) {
    let u = uuid.replace('-', "").to_lowercase();
    if u.len() == 32 {
        let p = textures_cache_dir(core).join(format!("prof-{}.json", u));
        crate::util::write_file(&p, body);
    }
    if !name.is_empty() {
        let p = textures_cache_dir(core).join(format!("name-{}.json", cache_name_key(name)));
        crate::util::write_file(&p,
            format!("{{\"id\":\"{}\",\"name\":\"{}\"}}", u, name).as_bytes());
    }
}

fn cached_profile_body(core: &SharedCore, uuid: &str) -> Option<Vec<u8>> {
    let u = uuid.replace('-', "").to_lowercase();
    if u.len() != 32 { return None; }
    crate::util::read_file(&textures_cache_dir(core).join(format!("prof-{}.json", u)))
        .filter(|b| !b.is_empty())
}

fn cached_name_id(core: &SharedCore, name: &str) -> Option<String> {
    let p = textures_cache_dir(core).join(format!("name-{}.json", cache_name_key(name)));
    let b = crate::util::read_file(&p)?;
    let j: serde_json::Value = serde_json::from_slice(&b).ok()?;
    let id = j.get("id").and_then(|v| v.as_str())?.to_string();
    if id.len() == 32 { Some(id) } else { None }
}

/// GET /texture/<key>.png (also /t/<key> with 'z' padding from the patch):
/// serve own skin or the cached/proxied png.
fn serve_texture(core: &SharedCore, path: &str) -> (&'static str, &'static str, Vec<u8>) {
    let mut key = path
        .strip_prefix("/texture/").or_else(|| path.strip_prefix("/t/"))
        .unwrap_or("").trim_matches('/').to_string();
    while let Some(stripped) = key.strip_prefix('z') { key = stripped.to_string(); }
    if let Some(stripped) = key.strip_suffix(".png") { key = stripped.to_string(); }
    if key.is_empty() {
        return ("404 Not Found", "text/plain", b"no key".to_vec());
    }
    // own skin (local override selected in the launcher)
    if key == "own" {
        let data = { core.lock().ok().and_then(|c| crate::util::read_file(&c.local_skin)) };
        if let Some(d) = data.filter(|d| !d.is_empty() && d.starts_with(&[0x89, b'P', b'N', b'G'])) {
            return ("200 OK", "image/png", d);
        }
        return ("404 Not Found", "text/plain", b"no own skin".to_vec());
    }
    // cache hit
    if let Some(p) = cache_path(core, &key) {
        if let Some(d) = crate::util::read_file(&p) {
            if !d.is_empty() { return ("200 OK", "image/png", d); }
        }
    }
    // mojang texture proxy: 64 hex chars = textures.minecraft.net id
    if key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()) {
        let net = crate::net::Net::skin();
        if let Ok(data) = net.http_get(&format!("https://textures.minecraft.net/texture/{}", key)) {
            if data.starts_with(&[0x89, b'P', b'N', b'G']) {
                if let Some(p) = cache_path(core, &key) { crate::util::write_file(&p, &data); }
                return ("200 OK", "image/png", data);
            }
        }
    }
    ("404 Not Found", "text/plain", b"unknown texture".to_vec())
}

fn local_skin(core: &SharedCore) -> (&'static str, &'static str, Vec<u8>) {
    let data = { core.lock().ok().and_then(|c| crate::util::read_file(&c.local_skin)) };
    match data {
        Some(d) if !d.is_empty() => ("200 OK", "image/png", d),
        _ => ("404 Not Found", "text/plain", b"no local skin".to_vec()),
    }
}

/// Rewrite a decoded textures JSON value: point SKIN at the local texture
/// proxy and make sure the png is in the cache. Returns the new JSON string.
fn rewrite_skin_urls(core: &SharedCore, net: &crate::net::Net, tex: &mut Value) {
    let Some(skin) = tex.pointer_mut("/textures/SKIN").and_then(|v| v.as_object_mut()) else { return };
    let orig = skin.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if orig.is_empty() { return; }
    let port = { core.lock().unwrap().skinsrv_port };
    let base = format!("http://127.0.0.1:{}", port);
    if orig.contains("textures.minecraft.net") {
        // mojang-style: keep the id, but serve it through the proxy
        let id = orig.rsplit('/').next().unwrap_or("").trim_end_matches('/');
        let id = id.trim_end_matches(".png");
        if !id.is_empty() {
            skin.insert("url".into(), serde_json::json!(format!("{}/texture/{}.png", base, id)));
        }
        return;
    }
    // ely.by and any other host: download once, serve the cached copy
    match cache_skin_bytes(core, net, &orig) {
        Some(key) => { skin.insert("url".into(), serde_json::json!(format!("{}/texture/{}.png", base, key))); }
        None => {
            // v5.1.4: skinsystem.ely.by direct png fallback before giving up
            if let Some(host) = ely_name_from_skin_host(&orig) {
                let alt = format!("https://skinsystem.ely.by/skins/{}", crate::util::url_encode(&host));
                if let Some(key) = cache_skin_bytes(core, net, &alt) {
                    skin.insert("url".into(), serde_json::json!(format!("{}/texture/{}.png", base, key)));
                    return;
                }
            }
            skin.insert("url".into(), serde_json::json!(format!("{}/texture/own.png", base)));
        }
    }
}

/// Derive a nickname from a skinsystem-style url (…/skins/<name>.png) to
/// retry through the skinsystem host when the original skin host failed.
fn ely_name_from_skin_host(url: &str) -> Option<String> {
    let lower = url.to_lowercase();
    let pos = lower.find("/skins/")?;
    let rest = &url[pos + 7..];
    let end = rest.find('?').unwrap_or(rest.len());
    let name = &rest[..end];
    let name = name.strip_suffix(".png").unwrap_or(name);
    if name.is_empty() || name.len() > 32 { return None; }
    Some(name.to_string())
}

fn textures_value(me: &Me, core: &SharedCore, net: &crate::net::Net) -> Value {
    let base = format!("http://127.0.0.1:{}", me.port);
    let skin_obj = if me.use_local_skin {
        serde_json::json!({ "url": format!("{}/texture/own.png", base) })
    } else if !me.skin_url.is_empty() {
        // wrap into the textures-JSON shape so rewrite_skin_urls can work on it
        let mut dummy = serde_json::json!({ "textures": { "SKIN": { "url": me.skin_url } } });
        rewrite_skin_urls(core, net, &mut dummy);
        dummy.pointer("/textures/SKIN").cloned().unwrap_or(serde_json::Value::Null)
    } else if !me.name.is_empty() {
        // v5.1.4: offline sessions (and ely.by logins where the sessionserver
        // returned no textures) still get their skin — fetch the public
        // skinsystem png by nickname and serve it through the local proxy.
        let net2 = crate::net::Net::skin();
        let url = format!("https://skinsystem.ely.by/skins/{}", crate::util::url_encode(&me.name));
        match cache_skin_bytes(core, &net2, &url) {
            Some(key) => serde_json::json!({ "url": format!("{}/texture/{}.png", base, key) }),
            None => serde_json::Value::Null,
        }
    } else {
        serde_json::Value::Null
    };
    let mut tex = serde_json::Map::new();
    if !skin_obj.is_null() {
        let mut o = skin_obj.as_object().unwrap().clone();
        let model = if me.skin_model.is_empty() { "standard".to_string() } else { me.skin_model.clone() };
        o.insert("metadata".into(), serde_json::json!({"model": model}));
        tex.insert("SKIN".into(), serde_json::Value::Object(o));
    }
    serde_json::json!({
        "timestamp": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
        "profileId": me.uuid,
        "profileName": me.name,
        "textures": tex
    })
}

fn profile_json(name: &str, uuid: &str, textures_b64: &str) -> Vec<u8> {
    let j = serde_json::json!({
        "id": dashed(uuid),
        "name": name,
        "properties": [ {"name": "textures", "value": textures_b64} ]
    });
    serde_json::to_vec(&j).unwrap_or_default()
}

/// Diagnostics helper (v5.1.4): does a profile response carry a SKIN texture?
pub fn profile_has_skin(profile_body: &[u8]) -> bool {
    let Ok(j) = serde_json::from_slice::<serde_json::Value>(profile_body) else { return false };
    let Some(val) = j.pointer("/properties/0/value").and_then(|v| v.as_str()) else { return false };
    let dec = b64decode(val);
    let Ok(tex) = serde_json::from_slice::<serde_json::Value>(&dec) else { return false };
    tex.pointer("/textures/SKIN").is_some()
}

/// Own profile (GET /minecraft/profile): full Mojang profile shape with textures.
fn own_profile(core: &SharedCore) -> (&'static str, &'static str, Vec<u8>) {
    let me = snapshot_me(core);
    if !me.has_session {
        return ("404 Not Found", "application/json", b"{}".to_vec());
    }
    let net = crate::net::Net::skin();
    let t = textures_value(&me, core, &net);
    let b64 = b64e(serde_json::to_string(&t).unwrap_or_default().as_bytes());
    ("200 OK", "application/json", profile_json(&me.name, &me.uuid, &b64))
}

/// Any player profile by UUID: current player => local skin; others => ely.by
/// (textures rewritten through the local proxy so the engine can fetch them).
fn profile_by_id(core: &SharedCore, uuid: String) -> (&'static str, &'static str, Vec<u8>) {
    let uuid = uuid.trim_matches('/').replace('-', "").to_lowercase();
    let me = snapshot_me(core);
    if me.has_session && !me.uuid.is_empty() && uuid == me.uuid.replace('-', "").to_lowercase() {
        let net = crate::net::Net::skin();
        let t = textures_value(&me, core, &net);
        let b64 = b64e(serde_json::to_string(&t).unwrap_or_default().as_bytes());
        return ("200 OK", "application/json", profile_json(&me.name, &me.uuid, &b64));
    }
    // other players: live ely.by lookup, SKIN url rewritten to the local proxy
    fetch_ely_profile(core, &uuid)
}

/// Player profile by NAME (engine discovery endpoint getByName).
fn profile_by_name_route(core: &SharedCore, name: String) -> (&'static str, &'static str, Vec<u8>) {
    let name = name.trim_matches('/').to_string();
    let me = snapshot_me(core);
    // fast path: the engine asked for the current player by name
    if me.has_session && name.eq_ignore_ascii_case(&me.name) {
        let net = crate::net::Net::skin();
        let t = textures_value(&me, core, &net);
        let b64 = b64e(serde_json::to_string(&t).unwrap_or_default().as_bytes());
        return ("200 OK", "application/json", profile_json(&me.name, &me.uuid, &b64));
    }
    let uuid = match cached_name_id(core, &name) {
        Some(u) => Some(u),
        None => {
            let net = crate::net::Net::skin();
            ely_profile_id(&net, &name)
        }
    };
    if let Some(uuid) = uuid {
        if me.has_session && !me.uuid.is_empty() && uuid == me.uuid.replace('-', "").to_lowercase() {
            let net = crate::net::Net::skin();
            let t = textures_value(&me, core, &net);
            let b64 = b64e(serde_json::to_string(&t).unwrap_or_default().as_bytes());
            return ("200 OK", "application/json", profile_json(&me.name, &me.uuid, &b64));
        }
        return fetch_ely_profile(core, &uuid);
    }
    // v5.1.4 fallback: the authserver name lookup failed — try the public
    // skinsystem textures endpoint so friends' skins still resolve.
    skinsystem_profile(core, &name)
}

fn ely_profile_id(net: &crate::net::Net, name: &str) -> Option<String> {
    let url = format!("{}/api/users/profiles/minecraft/{}",
                      crate::ely::LEGACY_ROOT, crate::util::url_encode(name));
    let body = net.http_get(&url).ok()?;
    let j: serde_json::Value = serde_json::from_slice(&body).ok()?;
    let id = j.get("id").and_then(|v| v.as_str())?.replace('-', "").to_lowercase();
    if id.is_empty() { None } else { Some(id) }
}

/// Last-resort profile for a player: skinsystem.ely.by/textures/<name>.
/// Used when the authserver profile/name lookup fails but the account exists.
fn skinsystem_profile(core: &SharedCore, name: &str) -> (&'static str, &'static str, Vec<u8>) {
    let net = crate::net::Net::skin();
    let url = format!("https://skinsystem.ely.by/textures/{}", crate::util::url_encode(name));
    let Ok(body) = net.http_get(&url) else {
        return ("404 Not Found", "application/json", b"{}".to_vec());
    };
    let Ok(j) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return ("404 Not Found", "application/json", b"{}".to_vec());
    };
    let tex = j.get("textures").cloned().unwrap_or(serde_json::Value::Null);
    if !tex.is_object() {
        return ("404 Not Found", "application/json", b"{}".to_vec());
    }
    let mut wrapper = serde_json::json!({ "textures": tex });
    let net2 = crate::net::Net::skin();
    rewrite_skin_urls(core, &net2, &mut wrapper);
    let tex2 = wrapper.pointer("/textures").cloned().unwrap_or(serde_json::Value::Null);
    if tex2.pointer("/SKIN").is_none() {
        return ("404 Not Found", "application/json", b"{}".to_vec());
    }
    let b64 = b64e(serde_json::to_string(&tex2).unwrap_or_default().as_bytes());
    let id = j.get("id").and_then(|v| v.as_str())
        .map(|s| s.replace('-', "").to_lowercase())
        .filter(|s| s.len() == 32)
        .unwrap_or_else(|| crate::util::offline_uuid(name).replace('-', "").to_lowercase());
    ("200 OK", "application/json", profile_json(name, &id, &b64))
}

/// Fetch a player profile from ely.by and rewrite the SKIN url through the
/// local texture proxy. The profile is returned unsigned (engine-safe).
/// v5.1.4: the successful answer is cached on disk; when ely.by is down the
/// last known-good profile is served stale instead of a 404.
fn fetch_ely_profile(core: &SharedCore, uuid: &str) -> (&'static str, &'static str, Vec<u8>) {
    let net = crate::net::Net::skin();
    let url = format!("{}/sessionserver/session/minecraft/profile/{}?unsigned=false",
                      crate::ely::AUTH_ROOT, uuid);
    if let Ok(body) = net.http_get(&url) {
        if let Ok(mut j) = serde_json::from_slice::<serde_json::Value>(&body) {
            let name = j.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let id = j.get("id").and_then(|v| v.as_str()).unwrap_or(uuid).to_string();
            if let Some(props) = j.get_mut("properties").and_then(|v| v.as_array_mut()) {
                for pr in props.iter_mut() {
                    if pr.get("name").and_then(|v| v.as_str()) != Some("textures") { continue; }
                    let Some(val) = pr.get("value").and_then(|v| v.as_str()) else { continue };
                    let decoded = b64decode(val);
                    let Ok(mut tex) = serde_json::from_slice::<serde_json::Value>(&decoded) else { continue };
                    rewrite_skin_urls(core, &net, &mut tex);
                    let new_b64 = b64e(serde_json::to_string(&tex).unwrap_or_default().as_bytes());
                    // replace the property with the unsigned rewritten value
                    *pr = serde_json::json!({ "name": "textures", "value": new_b64 });
                }
            }
            if !name.is_empty() {
                let out = profile_json(&name, &id,
                    j.get("properties").and_then(|p| p.get(0))
                        .and_then(|p| p.get("value")).and_then(|v| v.as_str()).unwrap_or(""));
                cache_profile(core, &id, &name, &out);
                return ("200 OK", "application/json", out);
            }
        }
    }
    // network failed / malformed: serve the last known-good profile
    if let Some(b) = cached_profile_body(core, uuid) {
        return ("200 OK", "application/json", b);
    }
    ("404 Not Found", "application/json", b"{}".to_vec())
}

// ---------------------------------------------------------------- tests
#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Core;

    fn b64get(body: &[u8]) -> serde_json::Value {
        let j: serde_json::Value = serde_json::from_slice(body).unwrap();
        let val = j.pointer("/properties/0/value").and_then(|v| v.as_str()).unwrap();
        serde_json::from_slice(&b64decode(val)).unwrap()
    }

    #[test]
    fn skin_pipeline_end_to_end() {
        let base = std::env::temp_dir().join(format!("l21-skin-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let paths = crate::paths::AppPaths::with_base(base.clone());
        paths.create_dirs();
        let core: crate::core::SharedCore = std::sync::Arc::new(std::sync::Mutex::new(
            Core::new(paths, false)));
        {
            let mut c = core.lock().unwrap();
            // session player is intentionally NOT nerodaga, so nerodaga goes
            // through the "other player" ely.by path with a known-good skin
            c.session = Some(crate::core::AppSession {
                mode: "offline".into(),
                name: "TestPlayer21".into(),
                uuid: crate::util::offline_uuid("TestPlayer21"),
                access_token: String::new(),
                skin_url: String::new(),
                skin_model: String::new(),
                logged: true,
            });
            c.save_session();
        }
        let srv = start(core.clone()).expect("skinsrv starts");
        {
            let mut c = core.lock().unwrap();
            c.skinsrv_port = srv.port;
        }
        let net = crate::net::Net::new();
        let b = format!("http://127.0.0.1:{}", srv.port);

        // 1) discovery exposes getByName
        let d: serde_json::Value = serde_json::from_slice(&net.http_get(&format!("{}/minecraft/client", b)).unwrap()).unwrap();
        assert!(d.pointer("/discovery/session/endpoints/getByName/uri").is_some(), "getByName missing");

        // 2) other player by NAME (ely.by -> proxy): lilpeepfan- is a known
        //    ely.by account with a skin (the old fixture nerodaga is gone)
        let prof = net.http_get(&format!("{}/profileByName/lilpeepfan-", b)).unwrap();
        let t2 = b64get(&prof);
        let u2 = t2.pointer("/textures/SKIN/url").and_then(|v| v.as_str()).unwrap().to_string();
        eprintln!("byName skin url: {}", u2);
        assert!(u2.starts_with(&format!("http://127.0.0.1:{}/texture/", srv.port)), "byName skin not rewritten");
        let png2 = net.http_get(&u2).unwrap();
        assert!(png2.starts_with(&[0x89, b'P', b'N', b'G']), "byName skin png not served");

        // 3) other player by UUID (ely.by -> proxy): same player by raw uuid
        let byid = net.http_get(&format!("{}/profile/ed85d6703ddd4533a6e22101b45bf5f0", b)).unwrap();
        let j: serde_json::Value = serde_json::from_slice(&byid).unwrap();
        let t3 = b64get(&byid);
        let u3 = t3.pointer("/textures/SKIN/url").and_then(|v| v.as_str()).unwrap().to_string();
        eprintln!("byId skin url: {} (name {})", u3, j["name"]);
        let _ = j;
        assert!(u3.starts_with(&format!("http://127.0.0.1:{}/texture/", srv.port)), "byId skin not rewritten");
        let png3 = net.http_get(&u3).unwrap();
        assert!(png3.starts_with(&[0x89, b'P', b'N', b'G']), "byId skin png not served");

        // 4) own profile: offline session, no skin -> profile without SKIN
        let own = net.http_get(&format!("{}/minecraft/profile", b)).unwrap();
        let tex = b64get(&own);
        eprintln!("own textures: {}", tex["textures"]);

        // 5) mojang-style texture id passes through the proxy too:
        //    take Notch's real skin texture id from Mojang's sessionserver.
        //    Skipped (not failed) when Mojang refuses this network — some
        //    datacenter IPs get 403 from sessionserver.mojang.com; the ely.by
        //    path above is what production uses.
        match net.http_get("https://sessionserver.mojang.com/session/minecraft/profile/069a79f444e94726a5befca90e38aaf5") {
            Ok(notch) => {
                let nj: serde_json::Value = serde_json::from_slice(&notch).unwrap();
                let nval = nj.pointer("/properties/0/value").and_then(|v| v.as_str()).unwrap();
                let ntex: serde_json::Value = serde_json::from_slice(&b64decode(nval)).unwrap();
                let nurl = ntex.pointer("/textures/SKIN/url").and_then(|v| v.as_str()).unwrap();
                let nid = nurl.rsplit('/').next().unwrap().trim_end_matches('/');
                eprintln!("mojang skin id: {} from {}", nid, nurl);
                let prox = net.http_get(&format!("{}/t/zzzzzzzzzzzzzzz{}.png", b, nid)).unwrap();
                eprintln!("mojang proxy: {} bytes", prox.len());
                assert!(prox.starts_with(&[0x89, b'P', b'N', b'G']), "mojang texture proxy failed");
            }
            Err(e) => eprintln!("mojang sessionserver unreachable ({}), skipping the texture-proxy check", e),
        }

        let _ = std::fs::remove_dir_all(&base);
        eprintln!("SKIN PIPELINE OK");
    }
}

#[cfg(test)]
mod horizon_catalog_test {
    #[test]
    fn catalog_search_horizon_works() {
        let net = crate::net::Net::new();
        let req = crate::core::CatalogPage::new(crate::core::CatalogKind::Mods, "Mods");
        let res = crate::catalog::search(&net, &req).expect("search ok");
        eprintln!("Mods: total {}, page results {}", res.total, res.results.len());
        for it in res.results.iter().take(3) {
            eprintln!("  - {} [{}] dl={} {}", it.title, it.id, it.downloads, it.icon_url);
        }
        assert!(res.total > 100, "mods catalog too small");
        assert!(res.results.iter().all(|i| i.source == "horizon"), "mods must come from horizon");
    }

    /// v5.1.4: shader packs come from Modrinth ONLY (user request).
    #[test]
    fn catalog_search_shaders_modrinth() {
        let net = crate::net::Net::new();
        let req = crate::core::CatalogPage::new(crate::core::CatalogKind::Shaders, "Shaders");
        let res = crate::catalog::search(&net, &req).expect("search shaders ok");
        eprintln!("Shaders (modrinth): total {}, page results {}", res.total, res.results.len());
        for it in res.results.iter().take(3) {
            eprintln!("  - {} [{}] source={}", it.title, it.id, it.source);
        }
        assert!(res.total >= 10, "modrinth shaders catalog too small");
        assert!(res.results.iter().all(|i| i.source == "modrinth"), "shaders must come from modrinth");
    }
}

#[cfg(test)]
mod install_tests {
    use crate::core::Core;
    use std::sync::{Arc, Mutex};

    #[test]
    fn horizon_hmod_install() {
        let base = std::env::temp_dir().join(format!("l21-inst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let paths = crate::paths::AppPaths::with_base(base.clone());
        paths.create_dirs();
        let core: crate::core::SharedCore = Arc::new(Mutex::new(Core::new(paths, false)));
        let net = crate::net::Net::new();
        let item = crate::core::CatalogItem {
            source: "horizon".into(), id: "fps_overlay".into(), slug: "fps_overlay".into(),
            title: "FPS Counter".into(), ..Default::default()
        };
        let prog = |_p: f64, _l: &str| {};
        let err = crate::catalog::do_install(&core, &net, crate::core::CatalogKind::Mods, &item, &prog);
        eprintln!("install err: {:?}", err);
        assert!(err.is_empty(), "install failed: {}", err);
        let c = core.lock().unwrap();
        let files: Vec<_> = std::fs::read_dir(&c.paths.hmods_dir).unwrap()
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect();
        eprintln!("hmods: {:?}", files);
        assert!(files.iter().any(|f| f.starts_with("fps_overlay")), "hmod not installed");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn curseforge_maps_search() {
        let net = crate::net::Net::new();
        let req = crate::core::CatalogPage::new(crate::core::CatalogKind::Maps, "Maps");
        let res = crate::catalog::search(&net, &req).expect("cf search");
        eprintln!("CF maps: total {}, page {}", res.total, res.results.len());
        for it in res.results.iter().take(3) {
            eprintln!("  - {} [{}] dl={} by {}", it.title, it.id, it.downloads, it.author);
        }
        assert!(res.total > 50, "curseforge maps search too small");
    }
}
