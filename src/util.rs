// util.rs — misc helpers
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use sha1::{Digest, Sha1};

pub fn path_join(a: &Path, b: &str) -> PathBuf { a.join(b) }

pub fn mkdir_p(p: &Path) { let _ = fs::create_dir_all(p); }

pub fn file_exists(p: &Path) -> bool { p.is_file() }
pub fn dir_exists(p: &Path) -> bool { p.is_dir() }

pub fn read_file(p: &Path) -> Option<Vec<u8>> { fs::read(p).ok() }
pub fn read_text(p: &Path) -> Option<String> { fs::read_to_string(p).ok() }

pub fn write_file(p: &Path, data: &[u8]) -> bool {
    if let Some(par) = p.parent() { mkdir_p(par); }
    fs::write(p, data).is_ok()
}
pub fn write_text(p: &Path, s: &str) -> bool { write_file(p, s.as_bytes()) }

pub fn file_size(p: &Path) -> u64 { fs::metadata(p).map(|m| m.len()).unwrap_or(0) }

pub fn remove_file(p: &Path) { let _ = fs::remove_file(p); }
pub fn remove_dir_all(p: &Path) { let _ = fs::remove_dir_all(p); }

pub fn list_dir(p: &Path) -> Vec<String> {
    let mut out = vec![];
    if let Ok(rd) = fs::read_dir(p) {
        for e in rd.flatten() {
            if let Some(n) = e.file_name().to_str() { out.push(n.to_string()); }
        }
    }
    out.sort();
    out
}

pub fn make_executable(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(md) = fs::metadata(p) {
            let mut perm = md.permissions();
            perm.set_mode(perm.mode() | 0o111);
            let _ = fs::set_permissions(p, perm);
        }
    }
}

pub fn sha1_of_file(p: &Path) -> String {
    if let Ok(mut f) = fs::File::open(p) {
        let mut h = Sha1::new();
        let mut buf = [0u8; 65536];
        loop {
            match f.read(&mut buf) { Ok(0) => break, Ok(n) => { h.update(&buf[..n]); }, Err(_) => return String::new() }
        }
        let d = h.finalize();
        hex(&d)
    } else { String::new() }
}

pub fn sha256_bytes(b: &[u8]) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(b);
    hex(&h.finalize())
}

pub fn sha256_of_file(p: &Path) -> String {
    if let Ok(mut f) = fs::File::open(p) {
        use sha2::Digest;
        let mut h = sha2::Sha256::new();
        let mut buf = [0u8; 65536];
        loop {
            match f.read(&mut buf) { Ok(0) => break, Ok(n) => { h.update(&buf[..n]); }, Err(_) => return String::new() }
        }
        hex(&h.finalize())
    } else { String::new() }
}

/// Windows: never open a console window for spawned processes (game, tools).
#[cfg(windows)]
pub fn no_window(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    // CREATE_NO_WINDOW
    cmd.creation_flags(0x08000000);
}
#[cfg(not(windows))]
pub fn no_window(_cmd: &mut std::process::Command) {}

pub fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b { s += &format!("{:02x}", x); }
    s
}

pub fn random_hex(n: usize) -> String {
    // simple non-crypto randomness is enough for an access token placeholder
    let mut s = String::new();
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(12345)
        ^ (std::process::id() as u64) << 17;
    while s.len() < n {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        s += &format!("{:08x}", (seed >> 16) as u32);
    }
    s.truncate(n);
    s
}

/// Java's UUID.nameUUIDFromBytes (MD5, version 3) — offline player UUID
pub fn offline_uuid(name: &str) -> String {
    use md5::{Md5, Digest as _};
    let seed = format!("OfflinePlayer:{}", name);
    let mut d = Md5::new();
    d.update(seed.as_bytes());
    let mut h = d.finalize();
    h[6] = (h[6] & 0x0f) | 0x30;
    h[8] = (h[8] & 0x3f) | 0x80;
    let hx = hex(&h);
    format!("{}-{}-{}-{}-{}", &hx[0..8], &hx[8..12], &hx[12..16], &hx[16..20], &hx[20..32])
}

/// Base64 decode (standard alphabet, padding optional) — used by the embedded
/// HorizonCore jar module and ely.by texture payloads.
pub fn b64_decode(s: &str) -> Vec<u8> {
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

pub fn str_trim(s: &str) -> String { s.trim().to_string() }
pub fn str_lower(s: &str) -> String { s.to_lowercase() }
pub fn str_starts(s: &str, p: &str) -> bool { s.starts_with(p) }
pub fn str_ends(s: &str, p: &str) -> bool { s.ends_with(p) }
pub fn str_replace_all(s: &str, from: &str, to: &str) -> String { s.replace(from, to) }
pub fn str_split(s: &str, sep: char) -> Vec<String> { s.split(sep).map(|x| x.to_string()).collect() }

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out += &format!("%{:02X}", b),
        }
    }
    out
}

pub fn sanitize_filename(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == ' ' || c == '-' || c == '_' || c == '.' { out.push(c); }
    }
    str_trim(&out)
}

pub fn fmt_downloads(n: u64) -> String {
    if n >= 1_000_000 { format!("{:.1}M", n as f64 / 1_000_000.0) }
    else if n >= 1_000 { format!("{:.1}K", n as f64 / 1_000.0) }
    else { format!("{}", n) }
}

pub fn exe_suffix() -> &'static str { if cfg!(windows) { ".exe" } else { "" } }

pub fn os_name() -> &'static str { if cfg!(windows) { "windows" } else { "linux" } }

pub fn open_in_browser_or_folder(p: &str) {
    #[cfg(windows)]
    { let _ = std::process::Command::new("explorer").arg(p).spawn(); }
    #[cfg(not(windows))]
    {
        let ok = std::process::Command::new("xdg-open").arg(p).spawn().is_ok();
        if !ok { let _ = std::process::Command::new("open").arg(p).spawn(); }
    }
}

/// v5.3.2: detect the skin model ("slim"/"standard") from the png pixels.
/// The engine renders arms from the profile's `metadata.model`, never from the
/// png shape — a slim-format png applied as a local skin without a matching
/// metadata model shows Steve arms. Heuristic (the same one ely.by and most
/// launchers use): in a 64x64 skin the top-left corner pixel of the arm tower
/// at (54,20) is OPAQUE on slim skins and transparent on classic ones.
/// Legacy 64x32 skins are always "standard"; HD skins scale the probe point.
pub fn skin_model_detect(png_bytes: &[u8]) -> Option<&'static str> {
    let img = image::load_from_memory(png_bytes).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 64 && h == 32 { return Some("standard"); } // legacy layout
    if h != w || (w != 64 && w != 128) { return None; } // unknown layout
    let s = (w / 64) as u32; // 1 for 64x64, 2 for 128x128
    let px = rgba.get_pixel(54 * s, 20 * s);
    Some(if px.0[3] > 0 { "slim" } else { "standard" })
}

// -------------------------------------------------------------- tests (v5.3.2)
#[cfg(test)]
mod skin_model_tests {
    use super::*;

    fn png_of(w: u32, h: u32, opaque_at: Option<(u32, u32)>) -> Vec<u8> {
        let mut img = image::RgbaImage::new(w, h);
        if let Some((x, y)) = opaque_at {
            img.put_pixel(x, y, image::Rgba([255, 120, 40, 255]));
        }
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    #[test]
    fn slim_detected_from_opaque_arm_pixel() {
        // 64x64 with an opaque pixel at the slim probe point (54,20)
        let b = png_of(64, 64, Some((54, 20)));
        assert_eq!(skin_model_detect(&b), Some("slim"));
    }

    #[test]
    fn standard_when_arm_pixel_transparent() {
        let b = png_of(64, 64, None);
        assert_eq!(skin_model_detect(&b), Some("standard"));
    }

    #[test]
    fn legacy_64x32_is_always_standard() {
        let b = png_of(64, 32, Some((54, 20)));
        assert_eq!(skin_model_detect(&b), Some("standard"));
    }

    #[test]
    fn hd_128_skin_scales_the_probe_point() {
        let b = png_of(128, 128, Some((108, 40)));
        assert_eq!(skin_model_detect(&b), Some("slim"));
        let b = png_of(128, 128, None);
        assert_eq!(skin_model_detect(&b), Some("standard"));
    }

    #[test]
    fn unknown_layout_returns_none() {
        let b = png_of(32, 32, None);
        assert_eq!(skin_model_detect(&b), None);
    }

    #[test]
    fn garbage_is_not_a_skin() {
        assert_eq!(skin_model_detect(b"not a png at all"), None);
        assert_eq!(skin_model_detect(&[]), None);
    }
}
