// session.rs — game session built from the launcher login (data/session.json)
use crate::core::*;
use crate::net::Net;
use crate::core::SharedCore;

/// Build the launch session from the saved login session.
/// The engine gets: nickname, UUID (ely.by or offline) and access token.
pub fn build_session(core: &SharedCore, _net: &Net) -> SessionInfo {
    let saved = core.lock().unwrap().session.clone();
    if let Some(s) = saved.clone() {
        {
            let mut c = core.lock().unwrap();
            c.cfg.nickname = s.name.clone();
            c.save_cfg();
        }
        say(core, &format!("Playing as '{}'", s.name));
        ensure_skin_fetched(core, &s.skin_url);
        core.lock().unwrap().refresh_skin();
        let (nm, uid, tok, on_ely) = (s.name.clone(), s.uuid.clone(), s.access_token.clone(), s.on_ely());
        return SessionInfo { name: nm, uuid: uid,
            token: if tok.is_empty() { crate::util::random_hex(16) } else { tok },
            on_ely };
    }
    // fallback (should not happen behind the login gate): offline from config
    let nickname = {
        let mut c = core.lock().unwrap();
        let n = c.cfg.nickname.trim().to_string();
        if n.is_empty() {
            let gen = format!("Player{}", crate::util::random_hex(4));
            c.cfg.nickname = gen.clone();
            c.save_cfg();
            gen
        } else { n }
    };
    let s = SessionInfo { name: nickname.clone(), token: crate::util::random_hex(16),
        uuid: crate::util::offline_uuid(&nickname), on_ely: false };
    say(core, &format!("Playing as '{}'", s.name));
    core.lock().unwrap().refresh_skin();
    s
}

/// If the account has an ely.by skin URL, cache the PNG locally for the UI avatar.
fn ensure_skin_fetched(core: &SharedCore, skin_url: &str) {
    if skin_url.is_empty() { return; }
    let cache = core.lock().unwrap().paths.skins.join("player.png");
    if !cache.is_file() {
        let net = Net::new();
        if let Ok(b) = net.http_get(skin_url) {
            let _ = crate::util::write_file(&cache, &b);
        }
    }
}
