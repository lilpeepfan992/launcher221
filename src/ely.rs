// ely.rs — ely.by account services (nickname and email+password login, skins)
use crate::net::Net;
use serde_json::Value;

pub const REGISTER_URL: &str = "https://account.ely.by/register";
pub const SKIN_PAGE_URL: &str = "https://account.ely.by/skin";
pub const AUTH_ROOT: &str = "https://authserver.ely.by/api/authlib-injector";
pub const LEGACY_ROOT: &str = "https://authserver.ely.by";

/// Result of a successful login, stored in data/session.json (password is never saved).
#[derive(Clone, Debug, Default)]
pub struct ElyAccount {
    pub mode: String,          // "ely" | "ely_pw" | "offline"
    pub name: String,
    pub uuid: String,          // undashed as returned by ely.by
    pub access_token: String,
    pub skin_url: String,      // direct skin png url (textures.ely.by) or local override
    pub skin_model: String,    // "slim" | "standard" | ""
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

/// Parse textures property from a sessionserver profile response and fill skin fields.
fn extract_skin(acc: &mut ElyAccount, profile: &Value) {
    let Some(props) = profile.get("properties").and_then(|v| v.as_array()) else { return };
    for pr in props {
        if pr.get("name").and_then(|v| v.as_str()) == Some("textures") {
            if let Some(val) = pr.get("value").and_then(|v| v.as_str()) {
                let tex = b64decode(val);
                if let Ok(tj) = serde_json::from_slice::<Value>(&tex) {
                    if let Some(url) = tj.pointer("/textures/SKIN/url").and_then(|v| v.as_str()) {
                        acc.skin_url = url.to_string();
                    }
                    if let Some(m) = tj.pointer("/textures/SKIN/metadata/model").and_then(|v| v.as_str()) {
                        acc.skin_model = m.to_string();
                    }
                }
            }
        }
    }
}

/// Profile lookup by nickname: GET authserver.ely.by/api/users/profiles/minecraft/<name>
pub fn profile_by_name(net: &Net, name: &str) -> Result<ElyAccount, String> {
    let url = format!("{}/api/users/profiles/minecraft/{}", LEGACY_ROOT, urlenc(name));
    let body = net.http_get(&url).map_err(|e| format!("ely.by unreachable: {}", e))?;
    let j: Value = serde_json::from_slice(&body).map_err(|_| "malformed ely.by response".to_string())?;
    let id = j.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let nm = j.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if id.is_empty() || nm.is_empty() {
        return Err(format!("name '{}' not found on ely.by", name));
    }
    let mut acc = ElyAccount { mode: "ely".into(), name: nm, uuid: id, ..Default::default() };
    fetch_skin(net, &mut acc);
    Ok(acc)
}

/// Load skin info for an account by UUID via the sessionserver.
/// v5.1.4: when the sessionserver refuses (rate limits, network problems,
/// datacenter 403s) the public skinsystem png endpoint is used as a fallback
/// so the profile still carries a skin url.
pub fn fetch_skin(net: &Net, acc: &mut ElyAccount) {
    if acc.uuid.is_empty() { return; }
    let url = format!("{}/sessionserver/session/minecraft/profile/{}?unsigned=false",
                      AUTH_ROOT, acc.uuid);
    if let Ok(body) = net.http_get(&url) {
        if let Ok(j) = serde_json::from_slice::<Value>(&body) {
            extract_skin(acc, &j);
        }
    }
    if acc.skin_url.is_empty() && !acc.name.is_empty() {
        let u = format!("https://skinsystem.ely.by/skins/{}", urlenc(&acc.name));
        if let Ok(b) = net.http_get(&u) {
            if b.starts_with(&[0x89, b'P', b'N', b'G']) {
                acc.skin_url = u;
            }
        }
    }
}

/// Login with email/username + password via the authlib-injector Yggdrasil endpoint.
pub fn login_by_password(net: &Net, login: &str, password: &str) -> Result<ElyAccount, String> {
    let url = format!("{}/authserver/authenticate", AUTH_ROOT);
    let body = format!(
        "{{\"username\":\"{}\",\"password\":\"{}\",\"clientToken\":\"launcher21-client\"}}",
        jstr(login), jstr(password));
    let resp = net.http_post_json(&url, &body).map_err(|e| format!("ely.by is unreachable: {}", e))?;
    let j: Value = serde_json::from_slice(&resp).map_err(|_| "malformed authentication response".to_string())?;
    if let Some(err) = j.get("errorMessage").and_then(|v| v.as_str()) {
        return Err(err.to_string());
    }
    let token = j.get("accessToken").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if token.is_empty() { return Err("ely.by did not return accessToken".to_string()); }
    let prof = j.get("selectedProfile").cloned()
        .filter(|v| v.is_object())
        .or_else(|| j.get("availableProfiles").and_then(|v| v.as_array()).and_then(|a| a.first().cloned()));
    let prof = match prof {
        Some(p) => p,
        None => return Err("this account has no game profile (create a nickname on ely.by)".to_string()),
    };
    let uuid = prof.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let name = prof.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if uuid.is_empty() { return Err("empty profile UUID".to_string()); }
    let mut acc = ElyAccount { mode: "ely_pw".into(), name, uuid, access_token: token, ..Default::default() };
    fetch_skin(net, &mut acc);
    Ok(acc)
}

/// Offline mode: deterministic UUID like offline servers do.
pub fn offline_account(name: &str) -> ElyAccount {
    ElyAccount { mode: "offline".into(), name: name.to_string(),
        uuid: crate::util::offline_uuid(name), ..Default::default() }
}

fn jstr(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn urlenc(s: &str) -> String { crate::util::url_encode(s) }
