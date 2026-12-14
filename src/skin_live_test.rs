// skin_live_test.rs — live regression for the user report "skin shows
// default": the ely.by skin for the nickname "lilpeepfan-" (pink hair, NOT
// the default Steve/Alex) must resolve byte-for-byte through EVERY launcher
// path of the skinsrv pipeline:
//   other player byName -> authserver name lookup + sessionserver textures
//                          + local /texture proxy
//   other player byId   -> sessionserver by uuid + local /texture proxy
//   own profile         -> skinsystem.ely.by/skins/<name> (301 -> ely.by
//                          storage png; ureq follows redirects) + proxy
// Pixel content was verified separately (scripts/ely_skin_check.py):
//   hair top 32/32 pink px, avg RGB 248,181,205 — neither Steve brown nor
//   Alex orange; preview saved to download/lilpeepfan-skin-check.png.
// Golden bytes: 446-byte PNG, sha256 450bd9d3942c29b1cbc4b90b664f8fa7134dcd
//               03b0f3e7aef1b3feb4da210d8d (same bytes on skinsystem.ely.by
//               and ely.by/storage — both hosts serve the identical file).

use crate::core::Core;
use crate::skinsrv::TEMPLATE_PAD;

/// Minimal base64 decoder (skinsrv::b64decode is private; this test module
/// only needs to unwrap the "textures" property value).
fn b64decode(s: &str) -> Vec<u8> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut val: u32 = 0;
    let mut bits: i32 = 0;
    let mut out = Vec::new();
    for ch in s.bytes() {
        let v = match ch {
            b'A'..=b'Z' => (ch - b'A') as u32,
            b'a'..=b'z' => (ch - b'a' + 26) as u32,
            b'0'..=b'9' => (ch - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            _ => continue, // skips '=', '\n', whitespace
        };
        val = (val << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((val >> bits) as u8);
        }
    }
    out
}

fn b64get(body: &[u8]) -> serde_json::Value {
    let j: serde_json::Value = serde_json::from_slice(body).unwrap();
    let val = j.pointer("/properties/0/value").and_then(|v| v.as_str()).unwrap();
    serde_json::from_slice(&b64decode(val)).unwrap()
}

#[test]
fn ely_by_skin_lilpeepfan_not_default() {
    let net = crate::net::Net::new();
    // golden bytes: exactly what skinsrv's own-profile path fetches
    let direct = net.http_get("https://skinsystem.ely.by/skins/lilpeepfan-")
        .expect("skinsystem.ely.by reachable");
    assert!(direct.starts_with(&[0x89, b'P', b'N', b'G']),
            "ely.by skin is not a png (got {} bytes)", direct.len());
    assert_eq!(direct.len(), 446, "unexpected ely.by skin size (skin changed upstream?)");
    let golden = crate::util::sha256_bytes(&direct);

    let base = std::env::temp_dir().join(format!("l21-skin-live-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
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
    let srv = crate::skinsrv::start(core.clone()).expect("skinsrv starts");
    {
        let mut c = core.lock().unwrap();
        c.skinsrv_port = srv.port;
    }
    let b = format!("http://127.0.0.1:{}", srv.port);

    // 1) other player by NAME: authserver name lookup -> sessionserver
    //    textures -> SKIN url rewritten -> served bytes == ely.by skin
    let prof = net.http_get(&format!("{}/profileByName/lilpeepfan-", b)).unwrap();
    let u = b64get(&prof).pointer("/textures/SKIN/url").and_then(|v| v.as_str())
        .expect("byName profile must carry SKIN").to_string();
    assert!(u.starts_with(&format!("http://127.0.0.1:{}/t/{}", srv.port, TEMPLATE_PAD)),
            "byName SKIN not rewritten: {}", u);
    let png = net.http_get(&u).unwrap();
    assert_eq!(crate::util::sha256_bytes(&png), golden, "byName texture != ely.by skin");

    // 2) same player by UUID (discovery getProfileById path)
    let prof2 = net.http_get(&format!("{}/profile/ed85d6703ddd4533a6e22101b45bf5f0", b)).unwrap();
    let u2 = b64get(&prof2).pointer("/textures/SKIN/url").and_then(|v| v.as_str())
        .expect("byId profile must carry SKIN").to_string();
    assert!(u2.starts_with(&format!("http://127.0.0.1:{}/t/{}", srv.port, TEMPLATE_PAD)),
            "byId SKIN not rewritten: {}", u2);
    let png2 = net.http_get(&u2).unwrap();
    assert_eq!(crate::util::sha256_bytes(&png2), golden, "byId texture != ely.by skin");

    // 3) own-profile path: offline session with the nickname (no skin_url)
    //    -> skinsystem.ely.by/skins/lilpeepfan- through the local proxy
    {
        let mut c = core.lock().unwrap();
        let s = c.session.as_mut().unwrap();
        s.name = "lilpeepfan-".into();
        s.uuid = crate::util::offline_uuid("lilpeepfan-");
    }
    let own = net.http_get(&format!("{}/minecraft/profile", b)).unwrap();
    let u3 = b64get(&own).pointer("/textures/SKIN/url").and_then(|v| v.as_str())
        .expect("own profile must carry SKIN for a known ely.by nickname").to_string();
    assert!(u3.starts_with(&format!("http://127.0.0.1:{}/t/{}", srv.port, TEMPLATE_PAD)),
            "own SKIN not rewritten: {}", u3);
    let png3 = net.http_get(&u3).unwrap();
    assert_eq!(crate::util::sha256_bytes(&png3), golden, "own-profile texture != ely.by skin");

    // 4) v5.3.5: the NEW minecraftservices profile shape the engine actually
    //    reads ("Own profile" thread -> services_profile_textures): top-level
    //    skins[] with the template-prefixed url + variant, capes[] present.
    let own_j: serde_json::Value = serde_json::from_slice(&own).unwrap();
    let skin_entry = own_j.pointer("/skins/0").expect("own profile must carry skins[0]");
    assert_eq!(skin_entry.get("state").and_then(|v| v.as_str()), Some("ACTIVE"),
               "skins[0].state must be ACTIVE");
    let nu = skin_entry.get("url").and_then(|v| v.as_str())
        .expect("skins[0].url missing").to_string();
    assert!(nu.starts_with(&format!("http://127.0.0.1:{}/t/{}", srv.port, TEMPLATE_PAD)),
            "skins[0].url must carry the patched-template prefix: {}", nu);
    let variant = skin_entry.get("variant").and_then(|v| v.as_str()).unwrap_or("");
    assert!(variant == "slim" || variant == "classic", "bad variant: {}", variant);
    let png4 = net.http_get(&nu).unwrap();
    assert_eq!(crate::util::sha256_bytes(&png4), golden, "skins[0].url texture != ely.by skin");
    assert!(own_j.get("capes").map(|c| c.is_array()).unwrap_or(false), "capes array missing");

    let _ = std::fs::remove_dir_all(&base);
    eprintln!("LILPEEPFAN SKIN OK: {} bytes, sha {} — pink-hair ely.by skin through all paths",
              direct.len(), golden);
}
