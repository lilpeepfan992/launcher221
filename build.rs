// build.rs — decode the base64-embedded assets (src/assets_b64*.rs, split across
// part files to keep each file small) into OUT_DIR/assets so the repository
// itself stays text-only.
use std::path::PathBuf;

fn b64decode(s: &str) -> Vec<u8> {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut val: u32 = 0;
    let mut valb: i32 = -8;
    for c in s.bytes() {
        if c == b'=' { break; }
        let f = match TBL.iter().position(|&t| t == c) { Some(f) => f as u32, None => continue };
        val = (val << 6) | f;
        valb += 6;
        if valb >= 0 {
            out.push(((val >> valb) & 0xFF) as u8);
            valb -= 8;
        }
    }
    out
}

/// Parse `pub const NAME_B64: &str = concat!("..", "..",);` blocks.
fn load_consts(text: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut rest = text;
    while let Some(i) = rest.find("pub const ") {
        let tail = &rest[i + 10..];
        let Some(cend) = tail.find("_B64") else { break };
        let name = tail[..cend].to_string();
        let after = &tail[cend..];
        let Some(p0) = after.find("concat!(") else { break };
        let after2 = &after[p0 + 8..];
        let Some(p1) = after2.find(");") else { break };
        let body = &after2[..p1];
        let b64: String = body.chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '+' || *c == '/' || *c == '=')
            .collect();
        out.push((name, b64));
        rest = &after2[p1..];
    }
    out
}

const FILES: &[(&str, &str)] = &[
    ("MINECRAFT_RUS_TTF", "minecraft_rus.ttf"),
    ("CREEPER_PNG", "creeper.png"),
    ("BLOCK_PLAY_PNG", "block_play.png"),
    ("BLOCK_PACKS_PNG", "block_packs.png"),
    ("BLOCK_MAPS_PNG", "block_maps.png"),
    ("BLOCK_SETTINGS_PNG", "block_settings.png"),
    ("BLOCK_HOME_PNG", "block_home.png"),
    ("BLOCK_FOLDER_PNG", "block_folder.png"),
    ("BLOCK_MODS_PNG", "block_mods.png"),
    ("BLOCK_SHADERS_PNG", "block_shaders.png"),
    ("BANNER_PNG", "banner.png"),
    ("LAUNCHER21_ICON_PNG", "launcher21_icon.png"),
    ("LAUNCHER21_BRAND_ZIP", "launcher21-brand.zip"),
];

const PARTS: &[&str] = &[
    "assets_b64.rs", "assets_b64b.rs", "assets_b64c.rs", "assets_b64d.rs",
    "assets_b64e.rs",
];

fn main() {
    let src_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("src");
    for p in PARTS {
        println!("cargo:rerun-if-changed=src/{p}");
    }
    let dir = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("assets");
    std::fs::create_dir_all(&dir).unwrap();
    let mut text = String::new();
    for p in PARTS {
        text.push_str(&std::fs::read_to_string(src_dir.join(p))
            .unwrap_or_else(|e| panic!("{p} readable: {e}")));
    }
    let consts = load_consts(&text);
    // Later parts override earlier ones (assets_b64e.rs carries the current
    // LAUNCHER21_BRAND_ZIP; a clone that still has the older brand-zip const
    // inside assets_b64c.rs is tolerated — the last definition wins).
    let mut dedup: Vec<(String, String)> = Vec::new();
    for (name, b64) in consts {
        match dedup.iter().position(|(n, _)| *n == name) {
            Some(i) => dedup[i] = (name, b64),
            None => dedup.push((name, b64)),
        }
    }
    assert_eq!(dedup.len(), FILES.len(), "expected all 13 assets parsed from assets_b64* parts");
    for (name, b64) in dedup {
        let Some((_, file)) = FILES.iter().find(|(k, _)| *k == name) else { continue };
        let p = dir.join(file);
        std::fs::write(&p, b64decode(&b64)).expect("write asset");
    }
}