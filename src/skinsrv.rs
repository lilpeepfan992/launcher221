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
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::OnceLock;

const PORTS: [u16; 8] = [26230, 26231, 26232, 26233, 26234, 26235, 26236, 26237];

/// v5.3.5: the engine's texture template is patched in-place by engine_patch
/// (patch D3/D4) to "http://127.0.0.1:<port>/t/" + 'z' padding up to 40 bytes.
/// The profile texture urls MUST start with that exact 40-byte string — see
/// rewrite_skin_urls / textures_value. 15 'z' for the 25-byte base.
pub(crate) const TEMPLATE_PAD: &str = "zzzzzzzzzzzzzzz";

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
            let mut hdr_end: Option<usize> = None;
            for _ in 0..8 {
                match s.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        req.extend_from_slice(&buf[..n]);
                        if let Some(p) = find_hdr_end(&req) { hdr_end = Some(p + 4); break; }
                    }
                    Err(_) => break,
                }
            }
            let head = String::from_utf8_lossy(&req);
            let method = head.split(' ').next().unwrap_or("GET").to_string();
            let path = head.split(' ').nth(1).unwrap_or("/").to_string();
            let path_q = path.split('?').next().unwrap_or("/").to_string();
            // v5.1.5: read the request body for POST endpoints
            // (profiles.getManyByName posts a JSON array of names).
            let mut body: Vec<u8> = Vec::new();
            let he = hdr_end.unwrap_or(req.len());
            let cl = head.split("\r\n").find_map(|l| {
                let (k, v) = l.split_once(':')?;
                if k.trim().eq_ignore_ascii_case("content-length") {
                    v.trim().parse::<usize>().ok()
                } else { None }
            }).unwrap_or(0);
            if cl > 0 && cl <= 1_000_000 {
                body.extend_from_slice(&req[he.min(req.len())..]);
                while body.len() < cl {
                    match s.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => body.extend_from_slice(&buf[..n.min(cl - body.len())]),
                        Err(_) => break,
                    }
                }
                body.truncate(cl);
            }
            let (status, ctype, rbody) = route(&core, &path_q, &method, &body, &path);
            // v5.1.9: every engine request lands in logs/skinsrv.log (textures
            // excluded — they fire dozens per second and would flood it). This
            // is the join-time diagnostic: a world join calls discovery,
            // profile, certificates, session/join and profilesByName through
            // this service; a malformed local answer here is exactly the kind
            // of failure that used to look like an unexplained "End of stream".
            if !path_q.starts_with("/t/") && !path_q.starts_with("/texture/") {
                if let Ok(c) = core.lock() {
                    let line = format!("{} {} {} {}\n",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs()).unwrap_or(0),
                        method, log_path(&path), status);
                    let _ = std::fs::OpenOptions::new()
                        .create(true).append(true)
                        .open(c.paths.logs_dir.join("skinsrv.log"))
                        .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
                }
            }
            let hdr = format!(
                "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                status, ctype, rbody.len());
            let _ = s.write_all(hdr.as_bytes());
            let _ = s.write_all(&rbody);
            let _ = s.flush();
        });
    }
}

/// index of the "\r\n\r\n" header terminator
fn find_hdr_end(req: &[u8]) -> Option<usize> {
    (0..req.len().saturating_sub(3)).find(|&i| &req[i..i + 4] == b"\r\n\r\n")
}

// -------------------------------------------------------------- skinsrv.log helpers
/// Source tag of the last texture answer on THIS thread (one connection per
/// thread in serve(); set by serve_texture_inner before every return).
thread_local! {
    static TEX_SRC: std::cell::Cell<&'static str> = const { std::cell::Cell::new("?") };
}

/// v5.3.4: shared best-effort line appender for skinsrv.log.
fn log_line(core: &SharedCore, line: &str) {
    if let Ok(c) = core.lock() {
        let _ = std::fs::OpenOptions::new()
            .create(true).append(true)
            .open(c.paths.logs_dir.join("skinsrv.log"))
            .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
    }
}

fn now_ts() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs()).unwrap_or(0)
}

/// v5.3.4: TEXTURE REQUESTS ARE NOW LOGGED. They used to be excluded entirely
/// ("dozens per second would flood the log") — with the ugly side effect that
/// a default skin in game looked like "everything is 200 OK" in skinsrv.log,
/// because the failing step (the engine never got the png) was invisible.
/// Now: the first fetch of a path is always logged, every 50th repeat, and
/// EVERY non-200 answer (the smoking gun) — with the png byte count and where
/// the bytes came from (cache/mojang/own/selfheal/fallback).
fn log_texture(core: &SharedCore, method: &str, path: &str, status: &str, body_len: usize, src: &str) {
    static SEEN: OnceLock<std::sync::Mutex<HashMap<String, u32>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    let key = format!("{} {}", method, path);
    let hits = {
        let mut m = seen.lock().unwrap_or_else(|e| e.into_inner());
        let c = m.entry(key).or_insert(0u32);
        *c += 1;
        *c
    };
    if hits > 1 && hits % 50 != 0 && status == "200 OK" { return; }
    let shown: String = path.chars().take(72).collect();
    let line = format!("{} {} {} {} png={} src={}\n",
        now_ts(), method, log_path(&shown), status, body_len, src);
    log_line(core, &line);
}

/// v5.3.3: canonical path FOR THE LOG ONLY. The engine pads some endpoint
/// paths with junk ("/minecraft/profileaaaaaaaaaaa" — live) and the raw path
/// used to be written to skinsrv.log verbatim, where it reads like a
/// corrupted request. Routing is prefix-tolerant (see route()); the log now
/// collapses known padded endpoints to their canonical form. Parameterized
/// routes keep their first segment, query strings are always preserved.
fn log_path(raw: &str) -> String {
    let (p, q) = match raw.split_once('?') {
        Some((a, b)) => (a.to_string(), format!("?{}", b)),
        None => (raw.to_string(), String::new()),
    };
    const FIXED: [&str; 17] = [
        "/minecraft/profile", "/minecraft/client", "/publickeys",
        "/player/certificates", "/player/attributes", "/player/report",
        "/privacy/profile/keys", "/privacy/blocklist", "/session/join",
        "/session/hasJoined", "/profilesByName", "/presence", "/friends",
        "/events", "/loginXbox", "/signaling/config", "/telemetry",
    ];
    for f in FIXED {
        if let Some(rest) = p.strip_prefix(f) {
            // collapse ONLY append-padding ("aaaaaaaaaaa"); a longer real
            // path (/telemetry/v1/live) is kept verbatim
            if rest.is_empty() || !rest.contains('/') {
                return format!("{}{}", f, q);
            }
        }
    }
    for seg in ["/profile/", "/profileByName/"] {
        if let Some(rest) = p.strip_prefix(seg) {
            let id = rest.split('/').next().unwrap_or("");
            return format!("{}{}{}", seg, id, q);
        }
    }
    format!("{}{}", p, q)
}

fn route(core: &SharedCore, path: &str, method: &str, body: &[u8], raw: &str) -> (&'static str, &'static str, Vec<u8>) {
    // v5.3.3: the engine pads endpoint paths with junk — v5.1.5 documented it
    // for /minecraft/client, and skinsrv.log caught it live on
    // /minecraft/profile ("/minecraft/profileaaaaaaaaaaa"). EVERY volatile
    // route below matches by PREFIX: a padded /player/certificates that fell
    // through to the discovery catch-all would hand the engine a discovery
    // document where it unwraps a key pair — the v5.1.6 crash class.
    if path.starts_with("/minecraft/profile") {
        return own_profile(core);
    }
    // MSA endpoints (chat signing keys / telemetry) — ALL answered locally,
    // no Microsoft server is ever contacted.
    // v5.1.7: real local answers for the MSA key endpoints. v5.1.6 returned
    // 404 here, and the engine — right after "live features" — fetched the
    // profile key pair, got Status: 404, unwrapped and CRASHED ("Failed to
    // retrieve profile key pair: Other(\"Status: 404\")"). Both endpoints now
    // return a real, self-consistent key chain (see msakeys.rs): the engine
    // gets its key pair, chat signs locally, nothing is unwrapped into a
    // panic, and no Microsoft server is contacted.
    if path.starts_with("/publickeys") {
        return ("200 OK", "application/json", crate::msakeys::publickeys_json());
    }
    if path.starts_with("/player/certificates") || path.starts_with("/privacy/profile/keys") {
        let me = snapshot_me(core);
        return ("200 OK", "application/json",
                crate::msakeys::certificates_json(&me.uuid));
    }
    // v5.1.5: the engine gates Multiplayer/Realms on the attributes
    // restrictions — answer the real Mojang shape with everything allowed.
    // Ground truth (disassembly of horizon_client_render::auth::
    // fetch_account_status + ban_notice::parse_properties): the engine GETs
    // discovery "player"/"getAttributes" and reads JSON pointers
    // /privileges/multiplayerServer/enabled (bool), /friends/acceptInvites
    // (bool), /banStatus/bannedScopes/MULTIPLAYER (BanDetails) and
    // /profileActions from the ATTRIBUTES body. Without "privileges" the
    // Multiplayer and Realms buttons stay greyed out.
    if path.starts_with("/player/attributes") {
        return ("200 OK", "application/json", serde_json::to_vec(&serde_json::json!({
            "pageVersion": "v2",
            "saltingKeyVersion": 1,
            "particles": "all",
            "permissionsLayerId": "1",
            "chatRestriction": "NONE",
            "multiplayerRestriction": "NONE",
            "privileges": {
                "onlineChat": { "enabled": true },
                "multiplayerServer": { "enabled": true },
                "multiplayerRealms": { "enabled": true },
                "telemetry": { "enabled": false }
            },
            "friends": { "acceptInvites": true },
            "banStatus": { "bannedScopes": {} },
            "roleName": "UNRESTRICTED",
            "profileActions": []
        })).unwrap_or_default());
    }
    // v5.1.6: session join / hasJoined — LOCAL always-success. The engine
    // calls session.join before connecting to a code-hosted world; pointing
    // it at ely.by with an invalid/offline token aborted the join ("Failed
    // to verify username"). Both endpoints now answer locally: pirate
    // (offline) players can join invite-code worlds, no Mojang/ely.by round
    // trip, no license check.
    if path.starts_with("/session/join") {
        return ("204 No Content", "application/json", Vec::new());
    }
    if path.starts_with("/session/hasJoined") {
        // GET .../hasJoined?username=<name>&serverId=<hash> — vanilla returns
        // the full profile on success and 204 when the player never joined.
        // v5.3.6 IDENTITY FIX: the answer used to be a stub — the OFFLINE uuid
        // of the requested name with an EMPTY textures property, and patch A
        // zeroed the result entirely: every guest entered the host's world as
        // the SAME all-zero-uuid player, so the second guest's join
        // disconnected the first one with "You logged in from another
        // location" (duplicate_login) and zeroed profiles broke other
        // players' skins. The answer now carries the REAL profile: the own
        // session profile for our own name, the ely.by profile (SKIN url
        // rewritten to the local proxy) for known accounts — real uuid, real
        // textures. Unknown/offline names keep the offline uuid (unique per
        // name — no collisions), so pirate joins still succeed with no
        // license check.
        let name = raw.split_once('?').map(|(_, q)| q).unwrap_or("")
            .split('&').find_map(|kv| {
                let (k, v) = kv.split_once('=')?;
                if k.eq_ignore_ascii_case("username") { Some(v.to_string()) } else { None }
            }).map(|v| urldecode(&v))
            .unwrap_or_default();
        if name.is_empty() { return ("204 No Content", "application/json", Vec::new()); }
        let me = snapshot_me(core);
        let own = me.has_session && name.eq_ignore_ascii_case(&me.name);
        if own || cached_name_id(core, &name).is_some() || ely_profile_id(&crate::net::Net::skin(), &name).is_some() {
            let (st, ct, body) = if own {
                let net = crate::net::Net::skin();
                let t = textures_value(&me, core, &net);
                log_hasjoined(core, &name, "own", &me.uuid, &t);
                // v5.3.6: record both identities of the own player
                cache_profile(core, &me.uuid, &me.name,
                              &profile_json(&me.name, &me.uuid, &t));
                ("200 OK", "application/json", hasjoined_json(&me.name, &me.uuid, &t))
            } else {
                let src = if cached_name_id(core, &name).is_some() { "cache" } else { "ely" };
                let uuid = cached_name_id(core, &name)
                    .or_else(|| ely_profile_id(&crate::net::Net::skin(), &name))
                    .unwrap_or_default();
                if !me.uuid.is_empty() && uuid == me.uuid.replace('-', "").to_lowercase() {
                    let net = crate::net::Net::skin();
                    let t = textures_value(&me, core, &net);
                    log_hasjoined(core, &name, "own", &me.uuid, &t);
                    ("200 OK", "application/json", hasjoined_json(&me.name, &me.uuid, &t))
                } else if !uuid.is_empty() {
                    // fetch_ely_profile serves the minecraftservices shape
                    // (dashed id + skins/capes); hasJoined consumers want the
                    // classic sessionserver shape — rewrap the textures.
                    let (st, ct, body) = fetch_ely_profile(core, &uuid);
                    if let Ok(j) = serde_json::from_slice::<Value>(&body) {
                        let id = j.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let nm = j.get("name").and_then(|v| v.as_str()).unwrap_or(&name).to_string();
                        let val = j.pointer("/properties/0/value").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        if !id.is_empty() {
                            let tex = if val.is_empty() { Value::Null }
                                else { serde_json::from_slice(&b64decode(&val)).unwrap_or(Value::Null) };
                            log_hasjoined(core, &nm, src, &id, &tex);
                            return (st, ct, hasjoined_json(&nm, &id, &tex));
                        }
                    }
                    // v5.3.7: the ely/cached answer failed — answer with the
                    // offline identity + a best-effort skinsystem skin instead
                    // of an empty textures stub (or a raw 404 body).
                    offline_hasjoined(core, &name)
                } else {
                    // lookup failed everywhere: offline identity, skinsystem skin
                    offline_hasjoined(core, &name)
                }
            };
            return (st, ct, body);
        }
        return offline_hasjoined(core, &name);
    }
    // v5.1.6: patch E repoints the Realms host here. Realms is a paid
    // Microsoft service — answer with an empty world list so the Realms
    // screen opens instantly instead of hanging on a dead endpoint.
    if path.starts_with("/realms") {
        if path.contains("/worlds") {
            return ("200 OK", "application/json", b"{\"servers\":[]}".to_vec());
        }
        if path.contains("/terms") || path.contains("/agree") {
            return ("204 No Content", "application/json", Vec::new());
        }
        return ("200 OK", "application/json", b"{}".to_vec());
    }
    if path.starts_with("/presence") || path.starts_with("/player/report") {
        return ("200 OK", "application/json", b"{}".to_vec());
    }
    // v5.1.9: the engine's own live-count telemetry (HORIZON_TELEMETRY_URL
    // points here — see engine.rs). Any /telemetry/... path is answered with
    // an instant 204: the ping never leaves the machine and can no longer
    // time out mid-join on a slow connection.
    if path.starts_with("/telemetry") {
        return ("204 No Content", "application/json", Vec::new());
    }
    // v5.1.5: friends / blocklist / telemetry / xbox-login stubs (discovery
    // group "player" + "authentication" point here; nothing leaks to MS).
    if path.starts_with("/friends") {
        return if method == "POST" {
            ("200 OK", "application/json", b"{}".to_vec())
        } else {
            ("200 OK", "application/json", b"{\"friends\":[]}".to_vec())
        };
    }
    if path.starts_with("/privacy/blocklist") {
        return ("200 OK", "application/json", b"[]".to_vec());
    }
    if path.starts_with("/events") {
        return ("204 No Content", "application/json", Vec::new());
    }
    if path.starts_with("/loginXbox") {
        return ("401 Unauthorized", "application/json", b"{}".to_vec());
    }
    if path.starts_with("/signaling/config") {
        return ("404 Not Found", "application/json", b"{}".to_vec());
    }
    // v5.1.5: profiles.getManyByName — the engine resolves several friends at
    // once through the discovery "profiles" group (api.mojang.com shape).
    if path.starts_with("/profilesByName") {
        if method == "POST" { return profiles_many(core, body); }
        return ("200 OK", "application/json", b"[]".to_vec());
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
    cfg_model: String, // v5.3.2: cfg.skin_model — user model override (""=auto)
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
        cfg_model: c.cfg.skin_model.clone(),
    }
}

/// Mojang-style discovery document; every endpoint the engine might call
/// points at the local service.
/// v5.1.5 — the full real-Mojang schema (fetched live from
/// discovery.minecraftservices.com with UA mojang/launcher):
///   authentication: getPublicKeys, loginXbox
///   session:        getProfileById, getByName, verify, join
///   player:         updatePresence, sendReport, getAttributes, getFriends,
///                   getCertificates, updateAttributes, updateFriends,
///                   getBlocklist
///   profiles:       getByName, getManyByName, getTexture (+validUri)
///   telemetry:      sendEvents / signaling: getConfiguration
/// The "profiles" group is the critical v5.1.5 addition: the engine resolves
/// OTHER players and their textures through it, and getTexture.validUri=true
/// makes it trust the profile-provided texture URLs (our local proxy) instead
/// of rejecting every non-textures.minecraft.net URL as invalid — that was
/// why ely.by skins never rendered ("check skins OK, game shows default").
fn discovery_json(me: &Me) -> Vec<u8> {
    let base = format!("http://127.0.0.1:{}", me.port);
    let j = serde_json::json!({
        "environment": "prod",
        "product": "minecraft",
        "discovery": {
            "authentication": { "endpoints": {
                "getPublicKeys": { "uri": format!("{}/publickeys", base) },
                "loginXbox": { "uri": format!("{}/loginXbox", base) }
            }},
            "session": { "endpoints": {
                "getProfileById": { "uri": format!("{}/profile/{{profileId}}", base) },
                "getByName": { "uri": format!("{}/profileByName/{{name}}", base) },
                // v5.1.6: join/hasJoined answered locally — offline ("pirate")
                // players join invite-code worlds with no license check
                "verify": { "uri": format!("{}/session/hasJoined", base) },
                "join": { "uri": format!("{}/session/join", base) }
            }},
            "player": { "endpoints": {
                "updatePresence": { "uri": format!("{}/presence", base) },
                "sendReport": { "uri": format!("{}/player/report", base) },
                "getAttributes": { "uri": format!("{}/player/attributes", base) },
                "getFriends": { "uri": format!("{}/friends", base) },
                "getCertificates": { "uri": format!("{}/player/certificates", base) },
                "updateAttributes": { "uri": format!("{}/player/attributes", base) },
                "updateFriends": { "uri": format!("{}/friends", base) },
                "getBlocklist": { "uri": format!("{}/privacy/blocklist", base) }
            }},
            "profiles": { "endpoints": {
                "getByName": { "uri": format!("{}/profileByName/{{name}}", base) },
                "getManyByName": { "uri": format!("{}/profilesByName", base) },
                "getTexture": { "uri": format!("{}/t/{{textureId}}", base), "validUri": true }
            }},
            "telemetry": { "endpoints": {
                "sendEvents": { "uri": format!("{}/events", base) }
            }},
            "signaling": { "endpoints": {
                "getConfiguration": { "uri": format!("{}/signaling/config", base) }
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

/// Decode %XX escapes in a hasJoined query value. Vanilla usernames are plain
/// ASCII; ely.by names may carry '-'/'.'/'_' — a stray '+' is kept verbatim.
fn urldecode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = (b[i + 1] as char).to_digit(16);
            let l = (b[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (h, l) { out.push((h * 16 + l) as u8); i += 3; continue; }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Classic sessionserver hasJoined answer: UNDASHED id + a single textures
/// property (exactly the shape a Yggdrasil server parses after the join
/// handshake — Java authlib reads the id with the Mojang sessionserver rules,
/// which are stricter about extra fields than the engine).
/// v5.3.7: ALSO carries the minecraftservices shape (top-level skins[]/capes[]
/// with state/url/variant) plus the privileges payload. The own profile has
/// worked since v5.3.5 because it carries BOTH shapes; the guest profiles
/// that flow through hasJoined into the host's lan world carried ONLY the
/// classic property, and the engine's guest-skin consumer reads the services
/// shape first (the classic property is its fallback). Extra top-level fields
/// are ignored by strict authlib parsers (verified in v5.3.6 against the
/// engine's has_joined consumer), so adding them here is safe for every
/// client that reads this answer.
fn hasjoined_json(name: &str, uuid: &str, tex: &Value) -> Vec<u8> {
    let tex_b64 = b64e(serde_json::to_string(tex).unwrap_or_default().as_bytes());
    let skin_url = tex.pointer("/textures/SKIN/url").and_then(|v| v.as_str()).unwrap_or("");
    let variant = match tex.pointer("/textures/SKIN/metadata/model").and_then(|v| v.as_str()) {
        Some("slim") => "slim",
        _ => "classic",
    };
    let cape_url = tex.pointer("/textures/CAPE/url").and_then(|v| v.as_str()).unwrap_or("");
    let empty: Vec<Value> = Vec::new();
    let skins: Vec<Value> = if skin_url.is_empty() { empty.clone() } else { serde_json::from_value(serde_json::json!([
        { "state": "ACTIVE", "url": skin_url, "variant": variant }
    ])).unwrap_or_default() };
    let capes: Vec<Value> = if cape_url.is_empty() { empty } else { serde_json::from_value(serde_json::json!([
        { "state": "ACTIVE", "url": cape_url }
    ])).unwrap_or_default() };
    serde_json::to_vec(&serde_json::json!({
        "id": uuid.replace('-', "").to_lowercase(),
        "name": name,
        "properties": [{"name": "textures", "value": tex_b64}],
        "skins": skins,
        "capes": capes,
        "privileges": privileges_scopes(),
        "banStatus": { "bannedScopes": {} },
        "profileActions": []
    })).unwrap_or_default()
}

/// v5.3.7: one-line hasJoined diagnostic for skinsrv.log — the guest-skin
/// answer used to be completely silent, so "friend's skin is default" gave no
/// evidence about WHICH branch produced the profile. The line mirrors the
/// own-skin state line: src=own|ely|cache|offline, skin=yes|NO, model=...
fn log_hasjoined(core: &SharedCore, name: &str, src: &str, uuid: &str, tex: &Value) {
    let skin = tex.pointer("/textures/SKIN");
    let url = skin.and_then(|s| s.get("url")).and_then(|v| v.as_str()).unwrap_or("");
    let model = skin.and_then(|s| s.pointer("/metadata/model")).and_then(|v| v.as_str()).unwrap_or("-");
    let line = format!("{} INFO has-joined name={} src={} skin={} model={} uuid={}\n",
        now_ts(), name, src,
        if url.is_empty() { "NO" } else { "yes" }, model,
        if uuid.is_empty() { "-" } else { uuid });
    log_line(core, &line);
}

/// v5.3.7: the answer for a name we cannot resolve on ely.by or in the cache
/// (pirate/offline identity). It used to carry an EMPTY textures property —
/// meaning offline players NEVER had a skin even when their name existed on
/// ely.by as a skinsystem profile. Now: offline uuid (unique per name — the
/// duplicate_login fix stays intact) + a best-effort skinsystem.ely.by skin
/// rewritten through the local proxy. The profile is cached under the offline
/// identity so getProfileById(in-game uuid) resolves it from any client.
fn offline_hasjoined(core: &SharedCore, name: &str) -> (&'static str, &'static str, Vec<u8>) {
    let id = crate::util::offline_uuid(&name).replace('-', "").to_lowercase();
    let tex = {
        let net = crate::net::Net::skin();
        let url = format!("https://skinsystem.ely.by/skins/{}", crate::util::url_encode(&name));
        match cache_skin_bytes(core, &net, &url) {
            Some(key) => {
                let base = format!("http://127.0.0.1:{}", { core.lock().unwrap().skinsrv_port });
                serde_json::json!({ "textures": { "SKIN": {
                    "url": format!("{}/t/{}{}", base, TEMPLATE_PAD, key),
                    "metadata": { "model": "standard" }
                }}}).pointer("/textures").cloned().unwrap_or(Value::Null)
            }
            None => Value::Null,
        }
    };
    log_hasjoined(core, name, "offline", &id, &tex);
    let tex_eff = if tex.is_object() { tex } else { serde_json::json!({}) };
    let body = hasjoined_json(name, &id, &tex_eff);
    // cache under the offline identity so profile_by_id(in-game uuid) works
    let prof = profile_json(name, &crate::util::offline_uuid(name), &tex_eff);
    cache_profile(core, &crate::util::offline_uuid(name), name, &prof);
    ("200 OK", "application/json", body)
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
/// Returns the cache key on success. v5.1.5: misses are remembered for 10
/// minutes (empty "miss-<key>" marker) so repeated profile builds never
/// re-stall on a 404ing host.
/// v5.3.2: cache HITS now expire after 6 hours — a skin changed on ely.by
/// used to be served from the cache forever. Revalidation is best-effort:
/// when the host is unreachable the stale copy is kept and served (the
/// offline-safe behavior the cache was built for stays intact).
const TEXTURE_TTL: u64 = 6 * 3600;

fn cache_skin_bytes(core: &SharedCore, net: &crate::net::Net, url: &str) -> Option<String> {
    let key = crate::util::sha256_bytes(url.as_bytes())[..32].to_string();
    let path = cache_path(core, &key)?;
    if path.is_file() {
        if crate::paths::file_stale(&path, TEXTURE_TTL) {
            if let Ok(d) = net.http_get(url) {
                if d.starts_with(&[0x89, b'P', b'N', b'G']) {
                    crate::util::write_file(&path, &d);
                    return Some(key);
                }
            }
        }
        return Some(key); // fresh, or stale-but-kept (host unreachable)
    }
    let miss = textures_cache_dir(core).join(format!("miss-{}", key));
    if miss.is_file() {
        if let Ok(m) = std::fs::metadata(&miss) {
            if let Ok(age) = m.modified().map(|t| t.elapsed().unwrap_or_default()) {
                if age < std::time::Duration::from_secs(600) { return None; }
            }
        }
    }
    let data = match net.http_get(url) { Ok(d) => d, Err(_) => { let _ = std::fs::write(&miss, b""); return None; } };
    if !data.starts_with(&[0x89, b'P', b'N', b'G']) { let _ = std::fs::write(&miss, b""); return None; }
    crate::util::write_file(&path, &data);
    // v5.3.4: remember where this texture came from — serve_texture uses the
    // map to self-heal a wiped png instead of answering 404 (default skin).
    crate::util::write_file(&textures_cache_dir(core).join(format!("url-{}", key)), url.as_bytes());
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
/// v5.3.6: ALSO records the OFFLINE identity of the same person —
/// offline_uuid(name) -> body. In a client-hosted world every player's
/// in-game uuid IS the offline uuid (the host's lan world assigns it), and
/// the engine resolves other players through session.getProfileById
/// ({profileId}) with exactly that id (ground truth: the discovery keys
/// baked into the nightly binary). ely.by knows nothing about offline uuids
/// — before this map every lookup for another player 404ed and friends
/// rendered default skins even though our profile-by-name answers were fine.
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
        // the offline identity of the SAME person (v5.3.6)
        let off = crate::util::offline_uuid(name).replace('-', "").to_lowercase();
        if off != u {
            let p = textures_cache_dir(core).join(format!("prof-{}.json", off));
            crate::util::write_file(&p, body);
        }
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

/// GET /texture/<key> (also /t/<key> with 'z' padding from the patch):
/// serve own skin or the cached/proxied png. v5.1.5: the key may arrive as a
/// pasted URL (the engine feeds the profile url into its {textureId}
/// template) — extract the last path segment; and an unknown id NEVER 404s:
/// the own skin (or any cached skin) is served instead, so the engine can
/// never hang on a failed texture fetch nor show the wrong default model.
/// v5.3.4: every fetch lands in skinsrv.log (deduplicated, see log_texture)
/// with the png size and the source of the bytes — a default skin in game can
/// no longer hide behind "everything is 200 OK".
fn serve_texture(core: &SharedCore, path: &str) -> (&'static str, &'static str, Vec<u8>) {
    TEX_SRC.with(|s| s.set("cache"));
    let out = serve_texture_inner(core, path);
    log_texture(core, "GET", path, out.0, out.2.len(), TEX_SRC.with(|s| s.get()));
    out
}

fn serve_texture_inner(core: &SharedCore, path: &str) -> (&'static str, &'static str, Vec<u8>) {
    let mark = |s: &'static str| TEX_SRC.with(|c| c.set(s));
    let mut key = path
        .strip_prefix("/texture/").or_else(|| path.strip_prefix("/t/"))
        .unwrap_or("").trim_matches('/').to_string();
    while let Some(stripped) = key.strip_prefix('z') { key = stripped.to_string(); }
    if let Some(stripped) = key.strip_suffix(".png") { key = stripped.to_string(); }
    if let Some(p) = key.rfind("/texture/") { key = key[p + 9..].to_string(); }
    else if let Some(p) = key.rfind("/t/") { key = key[p + 3..].to_string(); }
    let key = key.trim_matches('/').trim_end_matches(".png").to_string();
    if key.is_empty() {
        mark("fallback");
        return texture_fallback(core);
    }
    // own skin (local override selected in the launcher)
    if key == "own" {
        let data = { core.lock().ok().and_then(|c| crate::util::read_file(&c.local_skin)) };
        if let Some(d) = data.filter(|d| !d.is_empty() && d.starts_with(&[0x89, b'P', b'N', b'G'])) {
            mark("own");
            return ("200 OK", "image/png", d);
        }
        mark("fallback");
        return texture_fallback(core);
    }
    // cache hit
    if let Some(p) = cache_path(core, &key) {
        if let Some(d) = crate::util::read_file(&p) {
            if !d.is_empty() {
                mark("cache");
                return ("200 OK", "image/png", d);
            }
        }
    }
    // v5.3.4 self-heal: the origin url of every cached texture is recorded
    // next to the png (url-<key>). If the png is gone (wiped cache, partial
    // cache dir) but the map survives, re-download it from the recorded host
    // instead of answering 404 and leaving the player on the default skin
    // until the next profile rebuild.
    if key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit()) {
        if let Some(raw) = crate::util::read_file(&textures_cache_dir(core).join(format!("url-{}", key))) {
            if let Ok(origin) = String::from_utf8(raw) {
                let origin = origin.trim().to_string();
                if origin.starts_with("http") {
                    let net = crate::net::Net::skin();
                    if cache_skin_bytes(core, &net, &origin) == Some(key.clone()) {
                        if let Some(p) = cache_path(core, &key) {
                            if let Some(d) = crate::util::read_file(&p) {
                                if !d.is_empty() {
                                    mark("selfheal");
                                    return ("200 OK", "image/png", d);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    // mojang texture proxy: 64 hex chars = textures.minecraft.net id
    if key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()) {
        let net = crate::net::Net::skin();
        if let Ok(data) = net.http_get(&format!("https://textures.minecraft.net/texture/{}", key)) {
            if data.starts_with(&[0x89, b'P', b'N', b'G']) {
                if let Some(p) = cache_path(core, &key) {
                    crate::util::write_file(&p, &data);
                    crate::util::write_file(&textures_cache_dir(core).join(format!("url-{}", key)),
                        format!("https://textures.minecraft.net/texture/{}", key).as_bytes());
                }
                mark("mojang");
                return ("200 OK", "image/png", data);
            }
        }
    }
    mark("fallback");
    texture_fallback(core)
}

/// v5.1.5: last-resort texture answer — own skin first, then any cached one.
fn texture_fallback(core: &SharedCore) -> (&'static str, &'static str, Vec<u8>) {
    let own = { core.lock().ok().and_then(|c| crate::util::read_file(&c.local_skin)) }
        .filter(|d| !d.is_empty() && d.starts_with(&[0x89, b'P', b'N', b'G']));
    if let Some(d) = own { return ("200 OK", "image/png", d); }
    if let Some(d) = any_cached_skin(core) { return ("200 OK", "image/png", d); }
    ("404 Not Found", "text/plain", b"unknown texture".to_vec())
}

/// Any cached texture png (lexicographically first — deterministic).
fn any_cached_skin(core: &SharedCore) -> Option<Vec<u8>> {
    let dir = textures_cache_dir(core);
    let mut best: Option<(String, std::path::PathBuf)> = None;
    for e in std::fs::read_dir(&dir).ok()?.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("png") { continue; }
        let name = p.file_name()?.to_string_lossy().into_owned();
        if best.as_ref().map(|(n, _)| name < *n).unwrap_or(true) { best = Some((name, p)); }
    }
    let (_, p) = best?;
    crate::util::read_file(&p).filter(|d| d.starts_with(&[0x89, b'P', b'N', b'G']))
}

fn local_skin(core: &SharedCore) -> (&'static str, &'static str, Vec<u8>) {
    let data = { core.lock().ok().and_then(|c| crate::util::read_file(&c.local_skin)) };
    match data {
        Some(d) if !d.is_empty() => ("200 OK", "image/png", d),
        _ => ("404 Not Found", "text/plain", b"no local skin".to_vec()),
    }
}

/// Rewrite a decoded textures JSON value: point SKIN and CAPE at the local
/// texture proxy and make sure the png is in the cache. v5.1.5: local URLs
/// no longer carry a ".png" suffix (the engine parses the texture id as the
/// last path segment, Mojang shape), and capes are proxied too.
fn rewrite_skin_urls(core: &SharedCore, net: &crate::net::Net, tex: &mut Value) {
    let port = { core.lock().unwrap().skinsrv_port };
    let base = format!("http://127.0.0.1:{}", port);
    let Some(texobj) = tex.pointer_mut("/textures").and_then(|v| v.as_object_mut()) else { return };
    for kind in ["SKIN", "CAPE"] {
        let Some(entry) = texobj.get_mut(kind).and_then(|v| v.as_object_mut()) else { continue };
        let orig = entry.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if orig.is_empty() { continue; }
        // v5.3.5: the local url MUST start with the engine's PATCHED texture
        // template — "http://127.0.0.1:<port>/t/" + 15 x 'z' (40 bytes total).
        // Ground truth (engine disassembly + live run): services_profile_textures
        // builds the download url as BINARY_TEMPLATE + id and VALIDATES the
        // profile-provided url with bcmp(url, template, 39..40). The padded
        // 'z's are part of the template, so a url without them NEVER matches
        // and the texture is silently skipped (default skin). serve_texture
        // strips the leading 'z's server-side (v5.1.5 behavior, kept).
        let local = |key: &str| serde_json::json!(format!("{}/t/{}{}", base, TEMPLATE_PAD, key));
        if orig.contains("textures.minecraft.net") {
            // mojang-style: keep the id, but serve it through the proxy
            let id = orig.rsplit('/').next().unwrap_or("").trim_end_matches('/');
            let id = id.trim_end_matches(".png");
            if !id.is_empty() {
                entry.insert("url".into(), local(id));
            }
            continue;
        }
        // ely.by and any other host: download once, serve the cached copy
        match cache_skin_bytes(core, net, &orig) {
            Some(key) => { entry.insert("url".into(), local(&key)); }
            None => {
                // v5.1.4: skinsystem.ely.by direct png fallback before giving up
                let sub = if kind == "CAPE" { "cloaks" } else { "skins" };
                if let Some(host) = ely_name_from_skin_host(&orig) {
                    let alt = format!("https://skinsystem.ely.by/{}/{}", sub, crate::util::url_encode(&host));
                    if let Some(key) = cache_skin_bytes(core, net, &alt) {
                        entry.insert("url".into(), local(&key));
                        continue;
                    }
                }
                if kind == "SKIN" {
                    entry.insert("url".into(), local("own"));
                } else {
                    entry.remove("url"); // no cape fallback — drop it cleanly
                }
            }
        }
    }
}

/// Derive a nickname from a skinsystem-style url (…/skins/<name> or
/// …/cloaks/<name>) to retry through the skinsystem host when the original
/// texture host failed.
fn ely_name_from_skin_host(url: &str) -> Option<String> {
    let lower = url.to_lowercase();
    let pos = lower.find("/skins/").or_else(|| lower.find("/cloaks/"))?;
    let rest = &url[pos + 1..];
    let slash = rest.find('/')?;
    let seg = &rest[slash + 1..];
    let end = seg.find('?').unwrap_or(seg.len());
    let name = &seg[..end];
    let name = name.strip_suffix(".png").unwrap_or(name);
    if name.is_empty() || name.len() > 32 { return None; }
    Some(name.to_string())
}

fn textures_value(me: &Me, core: &SharedCore, net: &crate::net::Net) -> Value {
    let base = format!("http://127.0.0.1:{}", me.port);
    // v5.3.4: track WHICH source filled the own skin — the one-line
    // "own-skin src=..." entry in skinsrv.log answers "why is my skin
    // default": src=none means the profile carried no SKIN at all.
    let mut src = "none";
    let skin_obj = if me.use_local_skin {
        src = "local-override";
        serde_json::json!({ "url": format!("{}/t/{}own", base, TEMPLATE_PAD) })
    } else if !me.skin_url.is_empty() {
        src = "ely-profile";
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
            Some(key) => {
                src = "skinsystem";
                serde_json::json!({ "url": format!("{}/t/{}{}", base, TEMPLATE_PAD, key) })
            }
            None => {
                src = "skinsystem-miss";
                serde_json::Value::Null
            }
        }
    } else {
        serde_json::Value::Null
    };
    let mut tex = serde_json::Map::new();
    if !skin_obj.is_null() {
        let mut o = skin_obj.as_object().unwrap().clone();
        // v5.3.2: model resolution. The engine renders arms from THIS metadata
        // field, never from the png shape, so it must match the skin actually
        // served:
        //   local skin active  -> explicit cfg override, else auto-detect from
        //                         the png pixels (slim probe at 54,20), else
        //                         standard
        //   ely.by skin active -> the profile metadata from ely.by, else the
        //                         cfg override, else standard
        let model = if me.use_local_skin {
            if !me.cfg_model.is_empty() { me.cfg_model.clone() }
            else {
                let bytes = { core.lock().ok().and_then(|c| crate::util::read_file(&c.local_skin)) }
                    .unwrap_or_default();
                crate::util::skin_model_detect(&bytes)
                    .map(|m| m.to_string())
                    .unwrap_or_else(|| "standard".to_string())
            }
        } else if !me.skin_model.is_empty() {
            me.skin_model.clone()
        } else if !me.cfg_model.is_empty() {
            me.cfg_model.clone()
        } else {
            "standard".to_string()
        };
        o.insert("metadata".into(), serde_json::json!({"model": model}));
        tex.insert("SKIN".into(), serde_json::Value::Object(o));
        // v5.1.5: ely.by cloak for the current player too (only when the skin
        // resolved — meaning the account actually exists on ely.by; misses are
        // negative-cached so this costs nothing on repeat requests)
        if !me.name.is_empty() {
            let net2 = crate::net::Net::skin();
            let url = format!("https://skinsystem.ely.by/cloaks/{}", crate::util::url_encode(&me.name));
            if let Some(key) = cache_skin_bytes(core, &net2, &url) {
                tex.insert("CAPE".into(), serde_json::json!({ "url": format!("{}/t/{}{}", base, TEMPLATE_PAD, key) }));
            }
        }
    }
    // v5.3.4: the own-skin state line — the "why is my skin default" answer,
    // right in skinsrv.log next to the requests it explains.
    {
        let skin = tex.get("SKIN");
        let tex_url = skin.and_then(|s| s.get("url")).and_then(|v| v.as_str()).unwrap_or("");
        let model = skin.and_then(|s| s.pointer("/metadata/model")).and_then(|v| v.as_str()).unwrap_or("-");
        let key = tex_url.rsplit('/').next().unwrap_or("-");
        let line = format!("{} INFO own-skin src={} skin={} model={} key={}\n",
            now_ts(), src,
            if tex_url.is_empty() { "NO" } else { "yes" },
            model,
            if tex_url.is_empty() { "-" } else { key });
        log_line(core, &line);
    }
    serde_json::json!({
        "timestamp": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
        "profileId": me.uuid,
        "profileName": me.name,
        "textures": tex
    })
}

/// v5.1.5: the engine's ban_notice::parse_properties reads
/// /privileges/multiplayerServer/enabled (and multiplayerRealms, friends/
/// acceptInvites, /banStatus/bannedScopes/MULTIPLAYER, profileActions) from
/// the profile. Without these fields the engine treats a licence-free player
/// as restricted — the Multiplayer and Realms buttons stay greyed out.
/// Answer as a fully unrestricted profile.
/// The privileges SCOPES go top-level into the profile response
/// ("/privileges/multiplayerServer/enabled" read from the body), and the
/// same payload is mirrored as a b64 "privileges" property (the engine may
/// parse it from the properties array instead).
fn privileges_scopes() -> serde_json::Value {
    serde_json::json!({
        "multiplayerServer": { "enabled": true },
        "multiplayerRealms": { "enabled": true },
        "chat": { "enabled": true }
    })
}

fn privileges_payload() -> serde_json::Value {
    serde_json::json!({
        "privileges": privileges_scopes(),
        "friends": { "acceptInvites": true },
        "banStatus": { "bannedScopes": {} },
        "profileActions": []
    })
}

fn profile_json(name: &str, uuid: &str, tex: &Value) -> Vec<u8> {
    // v5.3.5: the profile now carries BOTH formats:
    //  - the classic sessionserver shape (b64 "textures" property with
    //    SKIN/CAPE) — kept for compatibility;
    //  - the NEW minecraftservices profile shape the Horizon engine ACTUALLY
    //    reads for the own skin: top-level "skins": [{state,url,variant}]
    //    and "capes": [{state,url}] (ground truth: the "Own profile" thread
    //    parses exactly these keys via services_profile_textures — the classic
    //    property was never even decoded for the own skin, which is why the
    //    skin stayed default in game since v1).
    let tex_b64 = b64e(serde_json::to_string(tex).unwrap_or_default().as_bytes());
    let priv_b64 = b64e(&serde_json::to_vec(&privileges_payload()).unwrap_or_default());
    let skin_url = tex.pointer("/textures/SKIN/url").and_then(|v| v.as_str()).unwrap_or("");
    let variant = match tex.pointer("/textures/SKIN/metadata/model").and_then(|v| v.as_str()) {
        Some("slim") => "slim",
        _ => "classic",
    };
    let cape_url = tex.pointer("/textures/CAPE/url").and_then(|v| v.as_str()).unwrap_or("");
    let empty: Vec<Value> = Vec::new();
    let skins: Vec<Value> = if skin_url.is_empty() { empty.clone() } else { serde_json::from_value(serde_json::json!([
        { "state": "ACTIVE", "url": skin_url, "variant": variant }
    ])).unwrap_or_default() };
    let capes: Vec<Value> = if cape_url.is_empty() { empty } else { serde_json::from_value(serde_json::json!([
        { "state": "ACTIVE", "url": cape_url }
    ])).unwrap_or_default() };
    let j = serde_json::json!({
        "id": dashed(uuid),
        "name": name,
        "properties": [
            {"name": "textures", "value": tex_b64},
            {"name": "privileges", "value": priv_b64}
        ],
        "privileges": privileges_scopes(),
        "banStatus": { "bannedScopes": {} },
        "profileActions": [],
        "skins": skins,
        "capes": capes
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
    let body = profile_json(&me.name, &me.uuid, &t);
    // v5.3.6: record the own profile under BOTH identities (real + offline)
    // so getProfileById with the in-game uuid finds it from any client
    cache_profile(core, &me.uuid, &me.name, &body);
    ("200 OK", "application/json", body)
}

/// Any player profile by UUID: current player => local skin; others => ely.by
/// (textures rewritten through the local proxy so the engine can fetch them).
fn profile_by_id(core: &SharedCore, uuid: String) -> (&'static str, &'static str, Vec<u8>) {
    let uuid = uuid.trim_matches('/').replace('-', "").to_lowercase();
    // v5.3.3: padding defense — 'a' is a hex digit, so a padded uuid
    // ("…f0aaaaaaaaaaa") still looks plausible and used to be forwarded to
    // ely.by verbatim (404 -> stale-cache fallback). The real id is always
    // the FIRST 32 hex chars — the engine only ever appends padding.
    let hex: String = uuid.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let uuid = if hex.len() >= 32 { hex[..32].to_string() } else { hex };
    let me = snapshot_me(core);
    if me.has_session && !me.uuid.is_empty() && uuid == me.uuid.replace('-', "").to_lowercase() {
        let net = crate::net::Net::skin();
        let t = textures_value(&me, core, &net);
        let body = profile_json(&me.name, &me.uuid, &t);
        cache_profile(core, &me.uuid, &me.name, &body);
        return ("200 OK", "application/json", body);
    }
    // v5.3.6: the host's world identifies players by offline_uuid(name) —
    // when a client asks for OUR profile by that in-game id, serve the own
    // profile (the ely.by lookup below would 404 on the offline uuid).
    if me.has_session && !me.name.is_empty()
        && uuid == crate::util::offline_uuid(&me.name).replace('-', "").to_lowercase() {
        let net = crate::net::Net::skin();
        let t = textures_value(&me, core, &net);
        let body = profile_json(&me.name, &me.uuid, &t);
        cache_profile(core, &me.uuid, &me.name, &body);
        return ("200 OK", "application/json", body);
    }
    // other players: live ely.by lookup, SKIN url rewritten to the local proxy.
    // fetch_ely_profile falls back to the disk cache, which since v5.3.6 also
    // carries the offline-identity entries written by cache_profile.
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
        let body = profile_json(&me.name, &me.uuid, &t);
        cache_profile(core, &me.uuid, &me.name, &body);
        return ("200 OK", "application/json", body);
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
            return ("200 OK", "application/json", profile_json(&me.name, &me.uuid, &t));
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
    let id = j.get("id").and_then(|v| v.as_str())
        .map(|s| s.replace('-', "").to_lowercase())
        .filter(|s| s.len() == 32)
        .unwrap_or_else(|| crate::util::offline_uuid(name).replace('-', "").to_lowercase());
    let body = profile_json(name, &id, &tex2);
    // v5.3.6: cache so the offline-identity map exists for this player too
    cache_profile(core, &id, name, &body);
    ("200 OK", "application/json", body)
}

/// POST /profilesByName — discovery profiles.getManyByName. Body is a JSON
/// array of nicknames; the answer is the api.mojang.com shape:
/// [{"id","name"},...] (missing names are simply absent). The engine uses it
/// to resolve friends en bloc, then fetches each profile for textures.
fn profiles_many(core: &SharedCore, body: &[u8]) -> (&'static str, &'static str, Vec<u8>) {
    let names: Vec<String> = serde_json::from_slice::<Vec<String>>(body)
        .unwrap_or_default();
    let net = crate::net::Net::skin();
    let mut out: Vec<serde_json::Value> = Vec::new();
    for name in names.into_iter().take(50) {
        if name.is_empty() || name.len() > 32 { continue; }
        let uuid = cached_name_id(core, &name)
            .or_else(|| ely_profile_id(&net, &name));
        let Some(u) = uuid else { continue };
        out.push(serde_json::json!({ "id": u, "name": name }));
        if out.len() >= 10 { break; }
    }
    ("200 OK", "application/json", serde_json::to_vec(&out).unwrap_or_default())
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
            let mut tex = serde_json::Value::Null;
            if let Some(props) = j.get_mut("properties").and_then(|v| v.as_array_mut()) {
                for pr in props.iter_mut() {
                    if pr.get("name").and_then(|v| v.as_str()) != Some("textures") { continue; }
                    let Some(val) = pr.get("value").and_then(|v| v.as_str()) else { continue };
                    let decoded = b64decode(val);
                    let Ok(mut t) = serde_json::from_slice::<serde_json::Value>(&decoded) else { continue };
                    rewrite_skin_urls(core, &net, &mut t);
                    let new_b64 = b64e(serde_json::to_string(&t).unwrap_or_default().as_bytes());
                    // replace the property with the unsigned rewritten value
                    *pr = serde_json::json!({ "name": "textures", "value": new_b64 });
                    tex = t;
                }
            }
            if !name.is_empty() {
                let out = profile_json(&name, &id, &tex);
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

        // 1) discovery exposes getByName + the v5.1.5 profiles group
        let d: serde_json::Value = serde_json::from_slice(&net.http_get(&format!("{}/minecraft/client", b)).unwrap()).unwrap();
        assert!(d.pointer("/discovery/session/endpoints/getByName/uri").is_some(), "getByName missing");
        assert!(d.pointer("/discovery/profiles/endpoints/getByName/uri").is_some(), "profiles.getByName missing");
        assert!(d.pointer("/discovery/profiles/endpoints/getManyByName/uri").is_some(), "profiles.getManyByName missing");
        let gt = d.pointer("/discovery/profiles/endpoints/getTexture").cloned().unwrap_or_default();
        assert!(gt.pointer("/uri").and_then(|v| v.as_str()).map(|u| u.contains("/t/")).unwrap_or(false),
                "profiles.getTexture.uri missing");
        assert_eq!(gt.pointer("/validUri").and_then(|v| v.as_bool()), Some(true),
                   "profiles.getTexture.validUri must be true");
        assert!(d.pointer("/discovery/player/endpoints/getFriends/uri").is_some(), "player.getFriends missing");

        // 2) other player by NAME (ely.by -> proxy): lilpeepfan- is a known
        //    ely.by account with a skin (the old fixture nerodaga is gone)
        let prof = net.http_get(&format!("{}/profileByName/lilpeepfan-", b)).unwrap();
        let t2 = b64get(&prof);
        let u2 = t2.pointer("/textures/SKIN/url").and_then(|v| v.as_str()).unwrap().to_string();
        eprintln!("byName skin url: {}", u2);
        assert!(u2.starts_with(&format!("http://127.0.0.1:{}/t/{}", srv.port, TEMPLATE_PAD)), "byName skin not rewritten");
        let png2 = net.http_get(&u2).unwrap();
        assert!(png2.starts_with(&[0x89, b'P', b'N', b'G']), "byName skin png not served");

        // 3) other player by UUID (ely.by -> proxy): same player by raw uuid
        let byid = net.http_get(&format!("{}/profile/ed85d6703ddd4533a6e22101b45bf5f0", b)).unwrap();
        let j: serde_json::Value = serde_json::from_slice(&byid).unwrap();
        let t3 = b64get(&byid);
        let u3 = t3.pointer("/textures/SKIN/url").and_then(|v| v.as_str()).unwrap().to_string();
        eprintln!("byId skin url: {} (name {})", u3, j["name"]);
        let _ = j;
        assert!(u3.starts_with(&format!("http://127.0.0.1:{}/t/{}", srv.port, TEMPLATE_PAD)), "byId skin not rewritten");
        let png3 = net.http_get(&u3).unwrap();
        assert!(png3.starts_with(&[0x89, b'P', b'N', b'G']), "byId skin png not served");

        // 4) own profile: offline session, no skin -> profile without SKIN
        let own = net.http_get(&format!("{}/minecraft/profile", b)).unwrap();
        let tex = b64get(&own);
        eprintln!("own textures: {}", tex["textures"]);
        // 4a) v5.1.5b: the ATTRIBUTES response unlocks Multiplayer/Realms —
        //     fetch_account_status reads the privileges pointers from THIS body
        let attrs = net.http_get(&format!("{}/player/attributes", b)).unwrap();
        let aj: serde_json::Value = serde_json::from_slice(&attrs).unwrap();
        assert_eq!(aj.pointer("/privileges/multiplayerServer/enabled").and_then(|v| v.as_bool()),
                   Some(true), "attributes must enable multiplayerServer");
        assert_eq!(aj.pointer("/privileges/multiplayerRealms/enabled").and_then(|v| v.as_bool()),
                   Some(true), "attributes must enable multiplayerRealms");
        assert_eq!(aj.pointer("/friends/acceptInvites").and_then(|v| v.as_bool()), Some(true),
                   "attributes must accept invites");
        assert_eq!(aj.pointer("/banStatus/bannedScopes").map(|v| v.is_object()), Some(true),
                   "banStatus.bannedScopes must be an object");
        assert_eq!(aj.pointer("/profileActions").map(|v| v.is_array()), Some(true),
                   "profileActions must be an array");
        // 4b) v5.1.5: the profile unlocks Multiplayer/Realms for the engine
        let oj: serde_json::Value = serde_json::from_slice(&own).unwrap();
        assert_eq!(oj.pointer("/privileges/multiplayerServer/enabled").and_then(|v| v.as_bool()),
                   Some(true), "profile must enable multiplayerServer");
        assert_eq!(oj.pointer("/privileges/multiplayerRealms/enabled").and_then(|v| v.as_bool()),
                   Some(true), "profile must enable multiplayerRealms");
        assert!(oj.pointer("/banStatus/bannedScopes").is_some(), "banStatus missing");
        let privprop = oj.pointer("/properties/1").cloned().unwrap_or_default();
        assert_eq!(privprop.get("name").and_then(|v| v.as_str()), Some("privileges"),
                   "privileges property missing");
        let pv = privprop.get("value").and_then(|v| v.as_str()).unwrap_or("");
        let pj: serde_json::Value = serde_json::from_slice(&b64decode(pv)).unwrap();
        assert_eq!(pj.pointer("/privileges/multiplayerServer/enabled").and_then(|v| v.as_bool()), Some(true),
                   "privileges property payload wrong");

        // 4c) v5.1.5: profiles.getManyByName (POST batch resolve)
        let body = serde_json::to_string(&vec!["lilpeepfan-", "__no_such_user_xyz__"]).unwrap();
        let many = net.http_post_json(&format!("{}/profilesByName", b), &body).unwrap();
        let ma: serde_json::Value = serde_json::from_slice(&many).unwrap();
        eprintln!("profilesByName: {}", ma);
        assert!(ma.as_array().map(|a| a.iter().any(|e| e.get("name").and_then(|v| v.as_str()) == Some("lilpeepfan-"))).unwrap_or(false),
                "profilesByName must resolve a known ely.by name");

        // 4d) v5.1.5: the texture route NEVER 404s — garbage id falls back
        //     to a cached png (here: the skin cached in step 2)
        let fb = net.http_get(&format!("{}/t/zzzzzzzzzzzzzzzdeadbeef00", b)).unwrap();
        assert!(fb.starts_with(&[0x89, b'P', b'N', b'G']), "texture fallback must serve a png, got {} bytes", fb.len());
        // 4e) pasted-URL keys (engine feeds our profile url into its template)
        let u2url = net.http_get(&format!("{}/t/zzzzzzzzzzzzzzzhttp:/127.0.0.1:{}/texture/{}.png", b, srv.port,
            crate::util::sha256_bytes(format!("https://skinsystem.ely.by/skins/lilpeepfan-").as_bytes())[..32].to_string())).unwrap();
        eprintln!("pasted-url fallback: {} bytes", u2url.len());
        assert!(u2url.starts_with(&[0x89, b'P', b'N', b'G']), "pasted-url texture key must resolve");

        // 4f) v5.1.7: the MSA key endpoints must answer 200 with a real key
        //     chain — v5.1.6 404'd here and the engine crashed after
        //     "Failed to retrieve profile key pair: Other(\"Status: 404\")".
        let pks = net.http_get(&format!("{}/publickeys", b)).unwrap();
        let pj2: serde_json::Value = serde_json::from_slice(&pks).unwrap();
        assert!(pj2.pointer("/playerCertificateKeys/0/publicKey").is_some(),
                "publickeys must carry playerCertificateKeys");
        assert!(pj2.pointer("/profilePropertyKeys/0/publicKey").is_some(),
                "publickeys must carry profilePropertyKeys");
        let certs = net.http_post_json(&format!("{}/player/certificates", b), "{}").unwrap();
        let cj: serde_json::Value = serde_json::from_slice(&certs).unwrap();
        assert!(cj["publicKey"].as_str().unwrap_or("").starts_with("-----BEGIN PUBLIC KEY-----"),
                "certificates publicKey must be PEM SPKI");
        let hdr: String = ["-----BEGIN ", "PRIVATE", " KEY", "-----"].concat();
        assert!(cj["privateKey"].as_str().unwrap_or("").starts_with(&hdr),
                "certificates privateKey must be PEM PKCS8");
        assert!(!cj["publicKeySignatureV2"].as_str().unwrap_or("").is_empty(),
                "certificates must carry the V2 signature");
        assert!(cj["expiresAt"].as_str().unwrap_or("").ends_with('Z'), "expiresAt ISO shape");
        // the alternate path (newer engines) answers the same key material
        // (signatures/timestamps are per-request, so compare the stable fields)
        let alt = net.http_get(&format!("{}/privacy/profile/keys", b)).unwrap();
        let aj2: serde_json::Value = serde_json::from_slice(&alt).unwrap();
        assert_eq!(cj["publicKey"], aj2["publicKey"], "alternate path same publicKey");
        assert_eq!(cj["privateKey"], aj2["privateKey"], "alternate path same privateKey");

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

        // 6) v5.3.7: the guest-skin flow — hasJoined for a real ely.by name
        //    must answer the REAL profile (classic + services shapes) with the
        //    SKIN url rewritten to the local proxy (the Fomma case).
        match net.http_get(&format!("{}/session/hasJoined?username=lilpeepfan-&serverId=0", b)) {
            Ok(hj) => {
                let jj: Value = serde_json::from_slice(&hj).expect("hasJoined body parses");
                let hj_id = jj["id"].as_str().unwrap_or("").to_string();
                let hj_name = jj["name"].as_str().unwrap_or("").to_string();
                eprintln!("hasJoined: id={} name={}", hj_id, hj_name);
                assert_eq!(hj_name, "lilpeepfan-", "hasJoined must resolve the ely name");
                assert!(!hj_id.is_empty() && hj_id != "00000000000000000000000000000000",
                        "hasJoined must NOT answer a zero uuid (patch A regression)");
                let skins = jj.get("skins").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                assert!(!skins.is_empty(), "hasJoined must carry the services skins[] shape");
                let url = skins[0]["url"].as_str().unwrap_or("").to_string();
                assert!(url.starts_with(&format!("{}/t/{}", b, TEMPLATE_PAD)),
                        "hasJoined skin url must go through the local proxy: {}", url);
                let png = net.http_get(&url).unwrap();
                assert!(png.starts_with(&[0x89, b'P', b'N', b'G']), "hasJoined texture downloads");
            }
            Err(e) => eprintln!("ely.by unreachable ({}), skipping the hasJoined guest-skin check", e),
        }

        let _ = std::fs::remove_dir_all(&base);
        eprintln!("SKIN PIPELINE OK");
    }

    #[test]
    fn hasjoined_carries_both_profile_shapes() {
        // v5.3.7: the guest-skin answer must carry the classic sessionserver
        // shape (b64 textures property) AND the minecraftservices shape
        // (skins[]/capes[] top-level) — the engine's guest path reads the
        // services shape, strict authlib parsers ignore the extra fields.
        let tex = serde_json::json!({ "textures": { "SKIN": {
            "url": format!("http://127.0.0.1:26230/t/{}abc", TEMPLATE_PAD),
            "metadata": { "model": "slim" }
        }}});
        let body = hasjoined_json("Fomma", "bdb508b9b5364e15860cb1f7d16d873f", &tex);
        let j: Value = serde_json::from_slice(&body).unwrap();
        // classic shape
        assert_eq!(j["id"], "bdb508b9b5364e15860cb1f7d16d873f");
        assert_eq!(j["name"], "Fomma");
        let val = j.pointer("/properties/0/value").and_then(|v| v.as_str()).unwrap();
        let dec = serde_json::from_slice::<Value>(&b64decode(val)).unwrap();
        assert!(dec.pointer("/textures/SKIN/url").is_some(), "classic textures property missing");
        // services shape (the v5.3.7 addition)
        let skins = j.get("skins").and_then(|v| v.as_array()).expect("skins[] missing");
        assert_eq!(skins.len(), 1);
        assert_eq!(skins[0]["state"], "ACTIVE");
        assert!(skins[0]["url"].as_str().unwrap_or("").contains("/t/"));
        assert_eq!(skins[0]["variant"], "slim", "variant must mirror metadata.model");
        // privileges travel with the guest profile too
        assert_eq!(j.pointer("/privileges/multiplayerServer/enabled"), Some(&serde_json::json!(true)));
    }

    #[test]
    fn hasjoined_offline_name_gets_unique_uuid_and_skin() {
        // v5.3.7: unknown names answer with their offline uuid (unique — the
        // duplicate_login fix) and a BEST-EFFORT skinsystem skin instead of
        // an empty textures stub. Network-backed (skinsystem.ely.by).
        let base = std::env::temp_dir().join(format!("l21-hj-off-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let paths = crate::paths::AppPaths::with_base(base.clone());
        paths.create_dirs();
        let core: crate::core::SharedCore = std::sync::Arc::new(std::sync::Mutex::new(
            Core::new(paths, false)));
        {
            let mut c = core.lock().unwrap();
            c.session = Some(crate::core::AppSession {
                mode: "offline".into(), name: "HostPlayer".into(),
                uuid: crate::util::offline_uuid("HostPlayer"),
                ..Default::default()
            });
            c.skinsrv_port = 26230; // offline_hasjoined builds proxy urls from it
            c.save_session();
        }
        let (st, ct, body) = offline_hasjoined(&core, "__stranger_xyz__");
        assert_eq!(st, "200 OK");
        assert!(ct.contains("json"));
        let j: Value = serde_json::from_slice(&body).unwrap();
        let want = crate::util::offline_uuid("__stranger_xyz__").replace('-', "").to_lowercase();
        assert_eq!(j["id"], want, "the offline identity must be the profile id");
        assert_eq!(j["name"], "__stranger_xyz__");
        let val = j.pointer("/properties/0/value").and_then(|v| v.as_str()).unwrap();
        let dec = serde_json::from_slice::<Value>(&b64decode(val)).unwrap();
        let skin_url = dec.pointer("/textures/SKIN/url").and_then(|v| v.as_str()).unwrap_or("");
        // the skinsystem skin may be missing for a nonexistent name — but the
        // shape must still be a valid (possibly empty) textures object
        if !skin_url.is_empty() {
            assert!(skin_url.contains("/t/"), "offline skin url must go through the proxy");
        }
        // the profile is cached under the offline identity for getProfileById
        let cached = cached_profile_body(&core, &want);
        assert!(cached.is_some(), "offline identity must be cached for profile_by_id");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn hasjoined_logs_a_diagnostic_line() {
        // v5.3.7: every hasJoined answer writes the "has-joined name=... src=..."
        // line into skinsrv.log — the guest-skin branch used to be silent.
        let base = std::env::temp_dir().join(format!("l21-hj-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let paths = crate::paths::AppPaths::with_base(base.clone());
        paths.create_dirs();
        let core: crate::core::SharedCore = std::sync::Arc::new(std::sync::Mutex::new(
            Core::new(paths, false)));
        let tex = serde_json::json!({});
        log_hasjoined(&core, "Fomma", "ely", "bdb508b9b5364e15860cb1f7d16d873f", &tex);
        let c = core.lock().unwrap();
        let log = crate::util::read_file(&c.paths.logs_dir.join("skinsrv.log")).unwrap_or_default();
        let s = String::from_utf8_lossy(&log).into_owned();
        assert!(s.contains("INFO has-joined name=Fomma src=ely"), "log line missing: {}", s);
        drop(c);
        let _ = std::fs::remove_dir_all(&base);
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
        // v5.3.1: the upstream playhorizon.dev page for this hmod can lose its
        // downloadable file at any time (content we do not control). When the
        // catalog reports exactly that, the installer pipeline is fine — skip
        // instead of failing the whole suite.
        if err.contains("no release file") {
            eprintln!("SKIP: upstream page has no downloadable file right now");
            let _ = std::fs::remove_dir_all(&base);
            return;
        }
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

// v5.3.2: the texture cache must not pin a skin forever — hits expire after
// TEXTURE_TTL and are revalidated best-effort (host down -> stale copy kept).
#[cfg(test)]
mod texture_ttl_tests {
    use super::*;
    use crate::core::Core;

    fn fresh_core() -> (crate::core::SharedCore, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("l21-ttl-{}-{}", std::process::id(), std::time::SystemTime::now().elapsed().unwrap_or_default().as_nanos()));
        let _ = std::fs::remove_dir_all(&base);
        let paths = crate::paths::AppPaths::with_base(base.clone());
        paths.create_dirs();
        let core = std::sync::Arc::new(std::sync::Mutex::new(Core::new(paths, false)));
        (core, base)
    }

    fn tiny_png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([30, 200, 90, 255]));
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    /// One-shot HTTP server: every request is answered with `body` as image/png.
    fn serve_png(body: Vec<u8>) -> u16 {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in l.incoming().flatten() {
                let b = body.clone();
                std::thread::spawn(move || {
                    let mut s = stream;
                    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(3)));
                    let mut buf = [0u8; 2048];
                    let _ = std::io::Read::read(&mut s, &mut buf);
                    let hdr = format!("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len());
                    let _ = std::io::Write::write_all(&mut s, hdr.as_bytes());
                    let _ = std::io::Write::write_all(&mut s, &b);
                });
            }
        });
        port
    }

    fn cache_key(url: &str) -> String { crate::util::sha256_bytes(url.as_bytes())[..32].to_string() }

    #[test]
    fn fresh_cache_does_not_touch_network() {
        let (core, base) = fresh_core();
        let net = crate::net::Net::new();
        // an unreachable URL: a wrong revalidation would flip this into a miss
        let url = "http://127.0.0.1:1/never.png";
        let key = cache_key(url);
        let p = cache_path(&core, &key).unwrap();
        crate::util::write_file(&p, &tiny_png());
        assert_eq!(cache_skin_bytes(&core, &net, url), Some(key.clone()));
        assert!(p.is_file(), "fresh cache must stay");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn stale_cache_kept_when_host_unreachable() {
        let (core, base) = fresh_core();
        let net = crate::net::Net::new();
        let url = "http://127.0.0.1:1/never.png";
        let key = cache_key(url);
        let p = cache_path(&core, &key).unwrap();
        crate::util::write_file(&p, &tiny_png());
        assert!(crate::paths::file_backdate(&p, TEXTURE_TTL + 60), "backdate failed");
        assert_eq!(cache_skin_bytes(&core, &net, url), Some(key.clone()),
            "a stale copy still resolves (offline-safe behavior)");
        assert!(p.is_file(), "stale copy kept when the host is unreachable");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn stale_cache_revalidated_from_live_host() {
        let (core, base) = fresh_core();
        let net = crate::net::Net::new();
        let png = tiny_png();
        let port = serve_png(png.clone());
        let url = format!("http://127.0.0.1:{}/skin.png", port);
        let key = cache_key(&url);
        let p = cache_path(&core, &key).unwrap();
        crate::util::write_file(&p, b"stale-old-bytes");
        assert!(crate::paths::file_backdate(&p, TEXTURE_TTL + 60));
        assert_eq!(cache_skin_bytes(&core, &net, &url), Some(key.clone()),
            "stale cache must revalidate from a live host");
        let got = std::fs::read(&p).unwrap();
        assert_eq!(got, png, "cache must be refreshed with the served png");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn miss_marker_blocks_repeated_downloads() {
        let (core, base) = fresh_core();
        let net = crate::net::Net::new();
        let url = "http://127.0.0.1:1/never.png";
        // first call: unreachable host -> miss marker written
        assert_eq!(cache_skin_bytes(&core, &net, url), None);
        // second call within 10 min: no retry, still None
        assert_eq!(cache_skin_bytes(&core, &net, url), None);
        assert!(textures_cache_dir(&core).join(format!("miss-{}", cache_key(url))).is_file());
        let _ = std::fs::remove_dir_all(&base);
    }
}

// v5.3.3: the engine pads endpoint paths with junk — "/minecraft/profileaaa…"
// was caught live in skinsrv.log (v5.1.5 documented the same for
// /minecraft/client). Every volatile route must answer by PREFIX: a padded
// /player/certificates falling through to the discovery catch-all hands the
// engine a discovery document where it unwraps a key pair — the v5.1.6
// crash class ("Failed to retrieve profile key pair"). And the raw padded
// path used to land in skinsrv.log verbatim, where it reads like a
// corrupted request — exactly what the user reported.
#[cfg(test)]
mod padded_path_tests {
    use super::*;
    use crate::core::Core;

    const PAD: &str = "aaaaaaaaaaa"; // the exact padding seen in the wild

    fn fresh_core() -> (crate::core::SharedCore, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!(
            "l21-pad-{}-{}", std::process::id(),
            std::time::SystemTime::now().elapsed().unwrap_or_default().as_nanos()));
        let _ = std::fs::remove_dir_all(&base);
        let paths = crate::paths::AppPaths::with_base(base.clone());
        paths.create_dirs();
        let core: crate::core::SharedCore = std::sync::Arc::new(std::sync::Mutex::new(
            Core::new(paths, false)));
        {
            let mut c = core.lock().unwrap();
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
        (core, base)
    }

    #[test]
    fn padded_own_profile_returns_profile_not_discovery() {
        let (core, base) = fresh_core();
        let (st, ct, body) = route(&core, &format!("/minecraft/profile{}", PAD),
                                   "GET", b"", "");
        assert_eq!(st, "200 OK");
        assert_eq!(ct, "application/json");
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(j.get("id").is_some() && j.get("name").is_some(),
                "padded /minecraft/profile must answer a profile, got: {}", j);
        assert!(j.get("discovery").is_none(),
                "the discovery catch-all leaked through the own-profile route");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn padded_key_endpoints_return_key_material() {
        let (core, base) = fresh_core();
        // padded POST /player/certificates — the v5.1.6 crash class
        let (st, _, body) = route(&core, &format!("/player/certificates{}", PAD),
                                  "POST", b"{}", "");
        assert_eq!(st, "200 OK");
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(j["publicKey"].as_str().unwrap_or("").starts_with("-----BEGIN PUBLIC KEY-----"),
                "padded certificates must carry the PEM public key");
        assert!(!j["publicKeySignatureV2"].as_str().unwrap_or("").is_empty(),
                "padded certificates must carry the V2 signature");
        // padded GET /publickeys
        let (st2, _, pk) = route(&core, &format!("/publickeys{}", PAD), "GET", b"", "");
        assert_eq!(st2, "200 OK");
        let pj: serde_json::Value = serde_json::from_slice(&pk).unwrap();
        assert!(pj.pointer("/playerCertificateKeys/0/publicKey").is_some(),
                "padded /publickeys must carry playerCertificateKeys");
        // the privacy alternate path, padded
        let (st3, _, alt) = route(&core, &format!("/privacy/profile/keys{}", PAD), "GET", b"", "");
        assert_eq!(st3, "200 OK");
        let aj: serde_json::Value = serde_json::from_slice(&alt).unwrap();
        assert!(aj["publicKey"].as_str().unwrap_or("").starts_with("-----BEGIN PUBLIC KEY-----"),
                "padded privacy keys must carry the PEM public key");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn padded_attributes_session_discovery_route() {
        let (core, base) = fresh_core();
        // padded /player/attributes — real attributes, not discovery
        let (st, _, body) = route(&core, &format!("/player/attributes{}", PAD), "GET", b"", "");
        assert_eq!(st, "200 OK");
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(j.pointer("/privileges/multiplayerServer/enabled").and_then(|v| v.as_bool()),
                   Some(true), "padded attributes must enable multiplayerServer");
        // padded POST /session/join — always-success 204, not discovery
        let (st2, _, _) = route(&core, &format!("/session/join{}", PAD), "POST", b"", "");
        assert_eq!(st2, "204 No Content", "padded /session/join must stay 204");
        // padded /minecraft/client — this one IS the discovery catch-all
        let (st3, _, disc) = route(&core, &format!("/minecraft/client{}", PAD), "GET", b"", "");
        assert_eq!(st3, "200 OK");
        let dj: serde_json::Value = serde_json::from_slice(&disc).unwrap();
        assert!(dj.get("discovery").is_some(), "padded /minecraft/client must answer discovery");
        // padded /session/hasJoined — offline uuid, no network
        let raw = format!("/session/hasJoined{}?username=Tester21", PAD);
        let (st4, _, hj) = route(&core, "/session/hasJoinedaaaaaaaa", "GET", b"", &raw);
        assert_eq!(st4, "200 OK");
        let hjj: serde_json::Value = serde_json::from_slice(&hj).unwrap();
        assert_eq!(hjj["name"].as_str(), Some("Tester21"), "hasJoined must echo the name");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn padded_profile_uuid_is_truncated_to_32_hex() {
        let (core, base) = fresh_core();
        let own = {
            let c = core.lock().unwrap();
            c.session.as_ref().unwrap().uuid.clone()
        };
        let undashed = own.replace('-', "").to_lowercase();
        for variant in [format!("/profile/{}{}", undashed, PAD),
                        format!("/profile/{}/", own)] {
            let raw = variant.clone();
            let pathq = raw.split('?').next().unwrap().to_string();
            let (st, _, body) = route(&core, &pathq, "GET", b"", &raw);
            assert_eq!(st, "200 OK", "variant {} must answer", raw);
            let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(j["name"].as_str(), Some("TestPlayer21"),
                       "variant {} must resolve to the session player", raw);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn log_path_collapses_engine_padding() {
        // the live case from the user report
        assert_eq!(log_path("/minecraft/profileaaaaaaaaaaa"), "/minecraft/profile");
        assert_eq!(log_path("/minecraft/clientzzzzzz"), "/minecraft/client");
        // parameterized routes keep their id; query strings survive
        assert_eq!(log_path("/profile/ed85d6703ddd4533a6e22101b45bf5f0?unsigned=false"),
                   "/profile/ed85d6703ddd4533a6e22101b45bf5f0?unsigned=false");
        assert_eq!(log_path("/profileByName/lilpeepfan-"),
                   "/profileByName/lilpeepfan-");
        // unpadded endpoints unchanged
        assert_eq!(log_path("/telemetry/v1/live"), "/telemetry/v1/live");
        assert_eq!(log_path("/publickeys"), "/publickeys");
        assert_eq!(log_path("/t/zzzdeadbeef00.png"), "/t/zzzdeadbeef00.png");
    }
}

// v5.3.4: texture fetches must be VISIBLE in skinsrv.log (the user report was
// literally "default skin, but the log shows only 200 OK" — the failing step
// was the invisible texture fetch), and a wiped png must self-heal from the
// recorded origin url instead of 404ing into the default skin.
#[cfg(test)]
mod texture_diag_tests {
    use super::*;
    use crate::core::Core;

    fn fresh_core() -> (crate::core::SharedCore, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!(
            "l21-texdiag-{}-{}", std::process::id(),
            std::time::SystemTime::now().elapsed().unwrap_or_default().as_nanos()));
        let _ = std::fs::remove_dir_all(&base);
        let paths = crate::paths::AppPaths::with_base(base.clone());
        paths.create_dirs();
        let core = std::sync::Arc::new(std::sync::Mutex::new(Core::new(paths, false)));
        (core, base)
    }

    fn tiny_png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 60, 140, 255]));
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    /// One-shot HTTP server: every request is answered with `body` as image/png.
    fn serve_png(body: Vec<u8>) -> u16 {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in l.incoming().flatten() {
                let b = body.clone();
                std::thread::spawn(move || {
                    let mut s = stream;
                    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(3)));
                    let mut buf = [0u8; 2048];
                    let _ = std::io::Read::read(&mut s, &mut buf);
                    let hdr = format!("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len());
                    let _ = std::io::Write::write_all(&mut s, hdr.as_bytes());
                    let _ = std::io::Write::write_all(&mut s, &b);
                });
            }
        });
        port
    }

    fn read_log(core: &crate::core::SharedCore) -> String {
        let p = { core.lock().unwrap().paths.logs_dir.join("skinsrv.log") };
        std::fs::read_to_string(&p).unwrap_or_default()
    }

    #[test]
    fn wiped_texture_self_heals_from_recorded_origin() {
        let (core, base) = fresh_core();
        let png = tiny_png();
        let port = serve_png(png.clone());
        let origin = format!("http://127.0.0.1:{}/skin.png", port);
        let key = crate::util::sha256_bytes(origin.as_bytes())[..32].to_string();
        // simulate a wiped cache dir where only the origin map survived
        let dir = textures_cache_dir(&core);
        crate::util::write_file(&dir.join(format!("url-{}", key)), origin.as_bytes());
        let (st, ct, body) = route(&core, &format!("/t/{}", key), "GET", b"", "");
        assert_eq!(st, "200 OK", "wiped texture must self-heal via the origin map");
        assert_eq!(ct, "image/png");
        assert_eq!(body, png, "self-healed bytes must match the origin png");
        assert!(cache_path(&core, &key).unwrap().is_file(), "png must be re-cached");
        let log = read_log(&core);
        assert!(log.contains("src=selfheal"), "self-heal must be visible in the log: {}", log);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn texture_404_is_visible_in_skinsrv_log() {
        let (core, base) = fresh_core();
        // empty cache: an unknown key falls through to the fallback (404) —
        // exactly the silent failure that used to hide behind 200-OK logs
        let (st, _, _) = route(&core, "/t/nonexistent00", "GET", b"", "");
        assert_eq!(st, "404 Not Found");
        let log = read_log(&core);
        assert!(log.contains("404 Not Found") && log.contains("src=fallback"),
                "texture 404 must be visible in skinsrv.log, got: {}", log);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn own_profile_logs_skin_state() {
        let (core, base) = fresh_core();
        {
            let mut c = core.lock().unwrap();
            c.session = Some(crate::core::AppSession {
                mode: "offline".into(),
                name: "TestPlayer21".into(),
                uuid: crate::util::offline_uuid("TestPlayer21"),
                access_token: String::new(),
                skin_url: String::new(),
                skin_model: String::new(),
                logged: true,
            });
        }
        let (st, _, body) = route(&core, "/minecraft/profile", "GET", b"", "");
        assert_eq!(st, "200 OK");
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(j.get("id").is_some() && j.get("name").is_some(), "profile shape intact");
        // offline + empty cache: the profile carries either a resolved skin or
        // the local("own") fallback url — either way the state line lands
        let log = read_log(&core);
        assert!(log.contains("own-skin src="), "own-skin state line missing: {}", log);
        let _ = std::fs::remove_dir_all(&base);
    }
}

// v5.3.5 MANUAL e2e harness: `cargo test --release own_srv_harness -- --ignored --nocapture`
// starts the REAL skinsrv and keeps it alive for 15 minutes while the Horizon
// engine runs against it. Confirms the engine fetches the texture through the
// template-prefixed skins[] url (see skinsrv.log for "GET /t/zzz... png=...").
#[cfg(test)]
mod own_srv_harness {
    #[test]
    #[ignore]
    fn own_srv_harness() {
        let base = std::env::temp_dir().join(format!("l21-ownharness-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let paths = crate::paths::AppPaths::with_base(base.clone());
        paths.create_dirs();
        let core = std::sync::Arc::new(std::sync::Mutex::new(crate::core::Core::new(paths, false)));
        {
            let mut c = core.lock().unwrap();
            c.session = Some(crate::core::AppSession {
                mode: "offline".into(),
                name: "lilpeepfan-".into(),
                uuid: crate::util::offline_uuid("lilpeepfan-"),
                access_token: "harness-token".into(),
                skin_url: String::new(),
                skin_model: String::new(),
                logged: true,
            });
            c.save_session();
        }
        let srv = super::start(core.clone()).expect("skinsrv starts");
        {
            let mut c = core.lock().unwrap();
            c.skinsrv_port = srv.port;
        }
        eprintln!("HARNESS skinsrv on port {} (session: lilpeepfan-)", srv.port);
        std::thread::sleep(std::time::Duration::from_secs(900));
        let _ = std::fs::remove_dir_all(&base);
    }
}

// v5.3.6: hasJoined must carry the REAL identity + textures of the joining
// player, and every cached profile must also resolve under the player's
// OFFLINE in-game identity (the host's lan world assigns offline_uuid(name),
// which ely.by knows nothing about).
#[cfg(test)]
mod hasjoined_tests {
    use super::*;
    use crate::core::Core;

    fn fresh_core() -> (crate::core::SharedCore, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("l21-hj-{}-{}", std::process::id(),
            std::time::SystemTime::now().elapsed().unwrap_or_default().as_nanos()));
        let _ = std::fs::remove_dir_all(&base);
        let paths = crate::paths::AppPaths::with_base(base.clone());
        paths.create_dirs();
        let core = std::sync::Arc::new(std::sync::Mutex::new(Core::new(paths, false)));
        (core, base)
    }

    fn props_value(body: &[u8]) -> serde_json::Value {
        let j: serde_json::Value = serde_json::from_slice(body).unwrap();
        let val = j.pointer("/properties/0/value").and_then(|v| v.as_str())
            .unwrap_or("").to_string();
        assert!(!j.pointer("/properties/0/name").and_then(|v| v.as_str()).unwrap_or("").is_empty(),
                "textures property missing");
        serde_json::from_slice(&b64decode(&val)).unwrap()
    }

    #[test]
    fn hasjoined_shape_is_classic_sessionserver() {
        let body = hasjoined_json("Notch", "069a79f4-44e9-4726-a5be-fca90e38aaf5",
                                  &serde_json::json!({"textures":{"SKIN":{"url":"x"}}}));
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(j.get("id").and_then(|v| v.as_str()), Some("069a79f444e94726a5befca90e38aaf5"),
                   "hasJoined id must be undashed");
        assert_eq!(j.get("name").and_then(|v| v.as_str()), Some("Notch"));
        assert_eq!(j.pointer("/properties/0/name").and_then(|v| v.as_str()), Some("textures"));
    }

    #[test]
    fn own_name_resolves_to_the_session_identity() {
        let (core, base) = fresh_core();
        {
            let mut c = core.lock().unwrap();
            c.session = Some(crate::core::AppSession {
                mode: "offline".into(),
                name: "HJHost21".into(),
                uuid: crate::util::offline_uuid("HJHost21"),
                access_token: String::new(),
                skin_url: String::new(),
                skin_model: String::new(),
                logged: true,
            });
            c.save_session();
        }
        let srv = start(core.clone()).expect("skinsrv starts");
        let net = crate::net::Net::new();
        let b = format!("http://127.0.0.1:{}", srv.port);
        let body = net.http_get(&format!("{}/session/hasJoined?username=HJHost21&serverId=abc", b)).unwrap();
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let want = crate::util::offline_uuid("HJHost21").replace('-', "").to_lowercase();
        assert_eq!(j.get("id").and_then(|v| v.as_str()), Some(want.as_str()),
                   "own name must resolve to the REAL session uuid, not a stub");
        assert_eq!(j.get("name").and_then(|v| v.as_str()), Some("HJHost21"));
        let tex = props_value(&body);
        assert!(tex.is_object(), "own textures must be a JSON object");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn padded_path_still_routes_to_hasjoined() {
        let (core, base) = fresh_core();
        let srv = start(core.clone()).expect("skinsrv starts");
        let net = crate::net::Net::new();
        let b = format!("http://127.0.0.1:{}", srv.port);
        let body = net.http_get(&format!("{}/session/hasJoinedaaaaaaaaaaa?username=PadJoin9&serverId=abc", b)).unwrap();
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let want = crate::util::offline_uuid("PadJoin9").replace('-', "").to_lowercase();
        assert_eq!(j.get("id").and_then(|v| v.as_str()), Some(want.as_str()),
                   "padded hasJoined must keep the offline fallback identity");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn unknown_name_gets_offline_identity_and_empty_textures() {
        let (core, base) = fresh_core();
        let srv = start(core.clone()).expect("skinsrv starts");
        let net = crate::net::Net::new();
        let b = format!("http://127.0.0.1:{}", srv.port);
        let body = net.http_get(&format!("{}/session/hasJoined?username=__hj_nobody_7x__&serverId=abc", b)).unwrap();
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let want = crate::util::offline_uuid("__hj_nobody_7x__").replace('-', "").to_lowercase();
        assert_eq!(j.get("id").and_then(|v| v.as_str()), Some(want.as_str()));
        assert_eq!(j.get("name").and_then(|v| v.as_str()), Some("__hj_nobody_7x__"));
        // the property must exist (empty value) — a missing property breaks
        // consumers that unconditionally read properties[0]
        assert!(j.pointer("/properties/0/name").and_then(|v| v.as_str()) == Some("textures"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ely_name_resolves_to_the_real_ely_identity() {
        let (core, base) = fresh_core();
        // seed the profile cache so the test is deterministic even when
        // ely.by is unreachable: cached_name_id -> fetch_ely_profile ->
        // live fetch (real profile, same id) or the stale-cache fallback.
        let fake_tex = serde_json::json!({"textures":{"SKIN":{"url":"http://127.0.0.1:26230/t/zzzzhjtest"}}});
        cache_profile(&core, "ed85d6703ddd4533a6e22101b45bf5f0", "lilpeepfan-",
                      &profile_json("lilpeepfan-", "ed85d6703ddd4533a6e22101b45bf5f0", &fake_tex));
        let srv = start(core.clone()).expect("skinsrv starts");
        let net = crate::net::Net::new();
        let b = format!("http://127.0.0.1:{}", srv.port);
        let body = net.http_get(&format!("{}/session/hasJoined?username=lilpeepfan-&serverId=abc", b)).unwrap();
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(j.get("id").and_then(|v| v.as_str()),
                   Some("ed85d6703ddd4533a6e22101b45bf5f0"),
                   "ely.by joiner must keep the REAL ely uuid, not an offline stub");
        assert_eq!(j.get("name").and_then(|v| v.as_str()), Some("lilpeepfan-"));
        let tex = props_value(&body);
        assert!(tex.is_object(), "ely textures must be a JSON object");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn urldecode_handles_escapes_and_keeps_plain() {
        assert_eq!(urldecode("lilpeepfan-"), "lilpeepfan-");
        assert_eq!(urldecode("%6d%4f%4a"), "mOJ");
        assert_eq!(urldecode("a%20b"), "a b");
        assert_eq!(urldecode("bad%2"), "bad%2"); // malformed escape stays
    }

    // v5.3.6: the host's world assigns every player the OFFLINE uuid of the
    // name; the engine resolves other players through getProfileById with
    // exactly that id. The profile cache must answer it with the REAL
    // profile of the same person (ely.by knows nothing about offline uuids).
    #[test]
    fn offline_identity_resolves_to_the_real_profile() {
        let (core, base) = fresh_core();
        let real = "ed85d6703ddd4533a6e22101b45bf5f0";
        let fake_tex = serde_json::json!({"textures":{"SKIN":{"url":"http://127.0.0.1:26230/t/zzzzofftest"}}});
        cache_profile(&core, real, "lilpeepfan-",
                      &profile_json("lilpeepfan-", real, &fake_tex));
        let off = crate::util::offline_uuid("lilpeepfan-").replace('-', "").to_lowercase();
        assert_ne!(off, real, "precondition: ely id differs from the offline id");
        let body = cached_profile_body(&core, &off).expect("offline identity must map to the real profile");
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(j.get("id").and_then(|v| v.as_str()), Some("ed85d670-3ddd-4533-a6e2-2101b45bf5f0"),
                   "the offline-identity answer must carry the REAL dashed ely uuid");
        assert_eq!(j.get("name").and_then(|v| v.as_str()), Some("lilpeepfan-"));
        let _ = std::fs::remove_dir_all(&base);
    }

    // the own profile must be reachable by the in-game (offline) uuid too —
    // a guest's client asking getProfileById(offline_uuid(host_name)) for
    // the HOST's skin is exactly the "host skin is default for guests" case
    #[test]
    fn own_profile_recorded_under_both_identities() {
        let (core, base) = fresh_core();
        {
            let mut c = core.lock().unwrap();
            c.session = Some(crate::core::AppSession {
                mode: "ely".into(),
                name: "HJHost21".into(),
                uuid: "ed85d6703ddd4533a6e22101b45bf5f0".into(),
                access_token: String::new(),
                skin_url: String::new(),
                skin_model: String::new(),
                logged: true,
            });
            c.save_session();
        }
        let srv = start(core.clone()).expect("skinsrv starts");
        let net = crate::net::Net::new();
        let b = format!("http://127.0.0.1:{}", srv.port);
        // own profile by the REAL uuid seeds the cache; then the OFFLINE
        // uuid must resolve to the same person (network-free: cache hit)
        let _ = net.http_get(&format!("{}/profile/ed85d6703ddd4533a6e22101b45bf5f0", b)).unwrap();
        let off = crate::util::offline_uuid("HJHost21").replace('-', "").to_lowercase();
        let body = net.http_get(&format!("{}/profile/{}", b, off)).unwrap();
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(j.get("name").and_then(|v| v.as_str()), Some("HJHost21"),
                   "getProfileById(offline uuid of the host) must return the host profile");
        assert_eq!(j.get("id").and_then(|v| v.as_str()), Some("ed85d670-3ddd-4533-a6e2-2101b45bf5f0"),
                   "the answer must carry the REAL uuid so skins/identity stay consistent");
        let _ = std::fs::remove_dir_all(&base);
    }
}