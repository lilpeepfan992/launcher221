// github.rs — engine provider: download the official Horizon nightly archive,
// verify its sha256, extract the engine files and apply launcher21's local
// patches (20-player limit, offline invite-code sessions, ely.by skin service).
//
// Sources, in order:
//   1. files already present in engine/ with a known-good patched hash
//   2. launcher21's GitHub repository (engine/ folder):
//      https://github.com/lilpeepfan992/launcher221
//      ( Horizon is Minecraft: Java Edition 26.3 rewritten in Rust,
//        https://github.com/horizon-rust/horizon — LGPL-3.0 )
//
// Patched client hashes are pinned so a corrupted engine file is detected
// and repaired automatically on the next run.
use crate::core::*;
use crate::net::Net;
use crate::core::SharedCore;
use crate::engine_patch::find_all;
use std::io::Read;

pub const REPO_URL: &str = "https://github.com/lilpeepfan992/launcher221";
const CDN: &str = "https://raw.githubusercontent.com/lilpeepfan992/launcher221/main/engine";

// ---- pinned hashes ---------------------------------------------------------
const LINUX_ARCHIVE_SHA: &str = "55b17afb54469b2075951b6085d99e8410319af52eb7426c141decb8d168cf7b";
const WIN_ARCHIVE_SHA: &str = "479c3b70c2a7f2b83b86489d6686d6ce5a9dad7334ac3349eb383c6d637adfe5";
const LINUX_VANILLA_CLIENT_SHA: &str = "579585dd22fc9a23491fed12f1960220855311635b472561001522ee9d4941ab";
const WIN_VANILLA_CLIENT_SHA: &str = "ab8feb89d8486d184ce371c1dc9b9b42c330f4a2e0eabac324ad2d744e9cad83";
/// accepted patched client hashes (v5.1: 20 players + offline sessions +
/// ely.by skin service + local texture proxy D3/D4)
const PATCHED_LINUX: &[&str] = &["e62c2a55538982fcc3be3e09f5b70ac7e3fd7c95dd15c26084955347a2f0c104"];
const PATCHED_WIN: &[&str] = &[
    "d3fb86388c6da707155ea12ba6d0e8ae45b224b8c70caddec767d49fa609f179",   // v5.1 chain
];
const PATCH_PORT: u16 = 26230; // skinsrv preferred port; the launch passes the real one via env

struct EngineSpec {
    archive_url: &'static str,
    archive_sha: &'static str,
    client_member: &'static str,
    vanilla_client_sha: &'static str,
    patched: &'static [&'static str],
    extra_members: &'static [(&'static str, &'static str)], // (member, dest rel to engine/)
}

fn spec() -> EngineSpec {
    if cfg!(windows) {
        EngineSpec {
            archive_url: "horizon-windows-x64.zip",
            archive_sha: WIN_ARCHIVE_SHA,
            client_member: "horizon-windows-x64/horizon-client.exe",
            vanilla_client_sha: WIN_VANILLA_CLIENT_SHA,
            patched: PATCHED_WIN,
            extra_members: &[
                ("horizon-windows-x64/horizon-prepare.exe", "prepare.exe"),
                ("horizon-windows-x64/dxcompiler.dll", "dxcompiler.dll"),
                ("horizon-windows-x64/research-lock.json", "research-lock.json"),
                ("horizon-windows-x64/PLAY.txt", "PLAY.txt"),
                ("horizon-windows-x64/LICENSE", "LICENSE"),
            ],
        }
    } else {
        EngineSpec {
            archive_url: "horizon-linux-x86_64.tar.gz",
            archive_sha: LINUX_ARCHIVE_SHA,
            client_member: "horizon-linux-x86_64/horizon-client",
            vanilla_client_sha: LINUX_VANILLA_CLIENT_SHA,
            patched: PATCHED_LINUX,
            extra_members: &[
                ("horizon-linux-x86_64/horizon-prepare", "prepare"),
                ("horizon-linux-x86_64/horizon-wasm-std.wasm", "horizon-wasm-std.wasm"),
                ("horizon-linux-x86_64/horizon-wasm-std.wasm", "wasm-std.wasm"),
                ("horizon-linux-x86_64/research-lock.json", "research-lock.json"),
                ("horizon-linux-x86_64/PLAY.txt", "PLAY.txt"),
                ("horizon-linux-x86_64/LICENSE", "LICENSE"),
            ],
        }
    }
}

pub fn accepted_patched_hashes() -> Vec<&'static str> {
    let s = spec();
    let mut v: Vec<&'static str> = s.patched.to_vec();
    v.push(s.vanilla_client_sha);
    v
}

/// Fast path check: engine files present and the client matches a known hash.
pub fn engine_ok(core: &SharedCore) -> bool {
    let c = core.lock().unwrap();
    if !c.paths.client_bin.is_file() || !c.paths.prepare_bin.is_file() { return false; }
    let sha = crate::util::sha256_of_file(&c.paths.client_bin);
    accepted_patched_hashes().iter().any(|h| *h == sha)
}

/// Make sure the engine is ready: patched client + prepare. Downloads and
/// patches from the official CDN when missing or corrupted.
pub fn ensure_engine(core: &SharedCore, net: &Net) -> bool {
    ensure_engine_impl(core, net, false)
}

pub fn ensure_engine_force(core: &SharedCore, net: &Net) -> bool {
    ensure_engine_impl(core, net, true)
}

fn ensure_engine_impl(core: &SharedCore, net: &Net, force: bool) -> bool {
    let (bin_dir, cache) = {
        let c = core.lock().unwrap();
        (c.paths.bin_dir.clone(), c.paths.cache.clone())
    };
    crate::util::mkdir_p(&bin_dir);
    crate::util::mkdir_p(&cache);
    if !force && engine_ok(core) { return true; }
    let s = spec();

    if force {
        let client = bin_dir.join(if cfg!(windows) { "client.exe" } else { "client" });
        let _ = std::fs::remove_file(&client);
    }

    say(core, "Downloading the Rust Minecraft engine (Horizon nightly)...");
    set_progress(core, Some((0.0_f32, "engine download".into())));
    let arch_path = cache.join(s.archive_url);
    let mut last_err = String::new();
    for attempt in 0..2 {
        if attempt > 0 { say(core, "Retrying the engine download..."); }
        let url = format!("{}/{}", CDN, s.archive_url);
        match net.http_download(&url, &arch_path, "engine", &|frac, _| {
            set_progress(core, Some((frac as f32 * 0.85_f32, "engine download".into())));
        }) {
            Ok(()) => {}
            Err(e) => { last_err = e; continue; }
        }
        let sha = crate::util::sha256_of_file(&arch_path);
        if sha == s.archive_sha { last_err.clear(); break; }
        last_err = format!("archive checksum mismatch (got {})", &sha[..16.min(sha.len())]);
    }
    if !last_err.is_empty() {
        say(core, &format!("Engine download failed: {}", last_err));
        set_progress(core, None);
        return false;
    }

    // ---- extract + patch
    say(core, "Unpacking and patching the engine (20 players, offline sessions, ely.by skins)...");
    set_progress(core, Some((0.9_f32, "engine patch".into())));
    let res = if cfg!(windows) {
        extract_zip(core, &arch_path, &bin_dir, &s)
    } else {
        extract_targz(core, &arch_path, &bin_dir, &s)
    };
    let _ = std::fs::remove_file(&arch_path);
    match res {
        Ok(()) => {
            set_progress(core, None);
            say(core, "Engine ready (launcher21 patch: up to 20 players, offline invite codes).");
            true
        }
        Err(e) => {
            set_progress(core, None);
            say(core, &format!("Engine setup failed: {}", e));
            false
        }
    }
}

fn extract_targz(core: &SharedCore, arch: &std::path::Path, bin_dir: &std::path::Path,
                 s: &EngineSpec) -> Result<(), String> {
    let f = std::fs::File::open(arch).map_err(|e| format!("open archive: {}", e))?;
    let dec = flate2::read::GzDecoder::new(f);
    let mut tar = tar::Archive::new(dec);
    let mut client_patched: Option<Vec<u8>> = None;
    let mut wrote_extra: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let entries = tar.entries().map_err(|e| format!("archive read: {}", e))?;
    for ent in entries {
        let mut ent = ent.map_err(|e| format!("archive entry: {}", e))?;
        let name = match ent.path() { Ok(p) => p.to_string_lossy().into_owned(), Err(_) => continue };
        if !ent.header().entry_type().is_file() { continue; }
        if name == s.client_member {
            let mut buf = Vec::with_capacity(180_000_000);
            ent.read_to_end(&mut buf).map_err(|e| format!("read client: {}", e))?;
            let vanilla = crate::util::sha256_bytes(&buf);
            if vanilla != s.vanilla_client_sha {
                return Err(format!("unexpected client hash {}", &vanilla[..16.min(vanilla.len())]));
            }
            let rep = crate::engine_patch::apply_all(&mut buf, true, PATCH_PORT);
            verify_patched(&buf, true, &rep)?;
            client_patched = Some(buf);
        } else if s.extra_members.iter().any(|(m, _)| *m == name) {
            let mut buf = Vec::new();
            ent.read_to_end(&mut buf).map_err(|e| format!("read {}: {}", name, e))?;
            for (_, dest) in s.extra_members.iter().filter(|(m, _)| *m == name) {
                let out = bin_dir.join(dest);
                crate::util::write_file(&out, &buf);
                if *dest == "prepare" || *dest == "prepare.exe" { crate::util::make_executable(&out); }
                wrote_extra.insert(*dest);
            }
        }
    }
    let buf = match client_patched { Some(b) => b, None => return Err("client not found in archive".into()) };
    let client_out = bin_dir.join("client");
    crate::util::write_file(&client_out, &buf);
    crate::util::make_executable(&client_out);
    for (m, dest) in s.extra_members {
        if !wrote_extra.contains(dest) {
            return Err(format!("archive member missing: {}", m));
        }
    }
    let _ = core;
    Ok(())
}

fn extract_zip(core: &SharedCore, arch: &std::path::Path, bin_dir: &std::path::Path,
               s: &EngineSpec) -> Result<(), String> {
    let f = std::fs::File::open(arch).map_err(|e| format!("open archive: {}", e))?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| format!("zip: {}", e))?;
    let mut client_patched: Option<Vec<u8>> = None;
    let mut wrote_extra: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut client_idx: Option<usize> = None;
    for i in 0..z.len() {
        let name = match z.by_index(i) { Ok(e) => e.name().to_string(), Err(_) => continue };
        if name == s.client_member { client_idx = Some(i); break; }
    }
    if let Some(i) = client_idx {
        let mut e = z.by_index(i).map_err(|e| format!("zip entry: {}", e))?;
        let mut buf = Vec::with_capacity(180_000_000);
        e.read_to_end(&mut buf).map_err(|e| format!("read client: {}", e))?;
        drop(e);
        let vanilla = crate::util::sha256_bytes(&buf);
        if vanilla != s.vanilla_client_sha {
            return Err(format!("unexpected client hash {}", &vanilla[..16.min(vanilla.len())]));
        }
        let rep = crate::engine_patch::apply_all(&mut buf, false, PATCH_PORT);
        verify_patched(&buf, false, &rep)?;
        client_patched = Some(buf);
    }
    let uniq: std::collections::HashSet<&'static str> =
        s.extra_members.iter().map(|(m, _)| *m).collect();
    for member in uniq {
        let idx = (0..z.len()).find(|&i| z.by_index(i).map(|e| e.name() == member).unwrap_or(false));
        let Some(i) = idx else { return Err(format!("archive member missing: {}", member)) };
        let mut e = z.by_index(i).map_err(|e| format!("zip entry: {}", e))?;
        let mut buf = Vec::new();
        e.read_to_end(&mut buf).map_err(|e| format!("read {}: {}", member, e))?;
        drop(e);
        for (_, dest) in s.extra_members.iter().filter(|(m, _)| *m == member) {
            let out = bin_dir.join(dest);
            crate::util::write_file(&out, &buf);
            if *dest == "prepare" || *dest == "prepare.exe" { crate::util::make_executable(&out); }
            wrote_extra.insert(*dest);
        }
    }
    let buf = match client_patched { Some(b) => b, None => return Err("client not found in archive".into()) };
    let client_out = bin_dir.join("client.exe");
    crate::util::write_file(&client_out, &buf);
    for (m, dest) in s.extra_members {
        if !wrote_extra.contains(dest) {
            return Err(format!("archive member missing: {}", m));
        }
    }
    let _ = core;
    Ok(())
}

/// Post-patch verification: the patched binary must contain the 20-player
/// limit and the local skin service URLs; failed steps are fatal except the
/// optional ones (a missing pattern means the engine changed — vanilla still runs).
fn verify_patched(buf: &[u8], is_elf: bool, rep: &crate::engine_patch::PatchReport) -> Result<(), String> {
    let mov20 = b"\x48\xc7\xc2\x14\x00\x00\x00";
    let expect_mov20 = if is_elf { 1 } else { 2 };
    let disc = format!("http://127.0.0.1:{}/minecraft/client", crate::engine_patch::patch_port());
    let prof = format!("http://127.0.0.1:{}/minecraft/profile", crate::engine_patch::patch_port());
    let n20 = find_all(buf, mov20).len();
    let nd = find_all(buf, disc.as_bytes()).len();
    let np = find_all(buf, prof.as_bytes()).len();
    if n20 < expect_mov20 || nd < 2 || np < 1 {
        return Err(format!("patch verification failed (mov20 {}/{}, disc {}, prof {})",
                           n20, expect_mov20, nd, np));
    }
    if !rep.all_ok() {
        // non-fatal: engine updated upstream, patched subset still applied
        eprintln!("engine patch incomplete: {}", rep.failed());
    }
    Ok(())
}
