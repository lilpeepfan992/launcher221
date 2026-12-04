// skinsrv.rs — local HTTP service on 127.0.0.1 that feeds the engine with
// discovery endpoints (skins of ALL players resolve through ely.by) and the
// player's own skin (works even for offline sessions).
use crate::core::SharedCore;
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
    if let Some(uuid) = path.strip_prefix("/profile/") {
        return profile_by_id(core, uuid.trim_matches('/').to_string());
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
fn discovery_json(me: &Me) -> Vec<u8> {
    let base = format!("http://127.0.0.1:{}", me.port);
    let ely = "https://authserver.ely.by/api/authlib-injector";
    let j = serde_json::json!({
        "environment": "prod",
        "product": "minecraft",
        "discovery": {
            "authentication": { "endpoints": {
                "getPublicKeys": { "uri": "https://api.minecraftservices.com/publickeys" }
            }},
            "session": { "endpoints": {
                "getProfileById": { "uri": format!("{}/profile/{{profileId}}", base) },
                "verify": { "uri": format!("{}/authserver/hasJoined", ely) },
                "join": { "uri": format!("{}/authserver/join", ely) }
            }},
            "player": { "endpoints": {
                "updatePresence": { "uri": "https://api.minecraftservices.com/presence" },
                "sendReport": { "uri": "https://api.minecraftservices.com/player/report" },
                "getAttributes": { "uri": "https://api.minecraftservices.com/player/attributes" },
                "getCertificates": { "uri": "https://api.minecraftservices.com/player/certificates" },
                "updateAttributes": { "uri": "https://api.minecraftservices.com/player/attributes" }
            }}
        }
    });
    serde_json::to_vec(&j).unwrap_or_default()
}

fn textures_value(me: &Me) -> String {
    let base = format!("http://127.0.0.1:{}", me.port);
    let skin_obj = if me.use_local_skin {
        serde_json::json!({ "url": format!("{}/skin.png", base) })
    } else if !me.skin_url.is_empty() {
        serde_json::json!({ "url": me.skin_url })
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
    }).to_string()
}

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

fn dashed(uuid: &str) -> String {
    if uuid.contains('-') { return uuid.to_string(); }
    if uuid.len() == 32 {
        format!("{}-{}-{}-{}-{}", &uuid[0..8], &uuid[8..12], &uuid[12..16], &uuid[16..20], &uuid[20..32])
    } else { uuid.to_string() }
}

fn profile_json(name: &str, uuid: &str, textures_b64: &str) -> Vec<u8> {
    let j = serde_json::json!({
        "id": dashed(uuid),
        "name": name,
        "properties": [ {"name": "textures", "value": textures_b64} ]
    });
    serde_json::to_vec(&j).unwrap_or_default()
}

/// Own profile (GET /minecraft/profile): full Mojang profile shape with textures.
fn own_profile(core: &SharedCore) -> (&'static str, &'static str, Vec<u8>) {
    let me = snapshot_me(core);
    if !me.has_session {
        return ("404 Not Found", "application/json", b"{}".to_vec());
    }
    let t = textures_value(&me);
    ("200 OK", "application/json", profile_json(&me.name, &me.uuid, &b64e(t.as_bytes())))
}

/// Any player profile by UUID: current player => local skin; others => ely.by.
fn profile_by_id(core: &SharedCore, uuid: String) -> (&'static str, &'static str, Vec<u8>) {
    let me = snapshot_me(core);
    if me.has_session && uuid == me.uuid {
        let t = textures_value(&me);
        return ("200 OK", "application/json", profile_json(&me.name, &me.uuid, &b64e(t.as_bytes())));
    }
    // other players: live ely.by lookup (this is how ALL ely.by skins appear in game)
    let net = crate::net::Net::new();
    let url = format!("{}/sessionserver/session/minecraft/profile/{}?unsigned=false",
                      crate::ely::AUTH_ROOT, uuid);
    match net.http_get(&url) {
        Ok(body) if !body.is_empty() => ("200 OK", "application/json", body),
        _ => ("404 Not Found", "application/json", b"{}".to_vec()),
    }
}

fn local_skin(core: &SharedCore) -> (&'static str, &'static str, Vec<u8>) {
    let data = { core.lock().ok().and_then(|c| crate::util::read_file(&c.local_skin)) };
    match data {
        Some(d) if !d.is_empty() => ("200 OK", "image/png", d),
        _ => ("404 Not Found", "text/plain", b"no local skin".to_vec()),
    }
}
