// github.rs — engine provider: download the official Horizon nightly archive,
// verify its sha256, extract the engine files and apply launcher21's local
// patches (100-player limit, offline invite-code sessions, ely.by skin service).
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
/// accepted patched client hashes. v5.3.6 chain = A2, U1, U2, U3, D1-D4, E, F, G.
/// B and U4 are RETIRED (see engine_patch.rs): U4's pattern hit the bee
/// pollination goal's state constructor on the Nov-22 nightly and corrupted
/// mob state — the integrated server died at every world open, which clients
/// saw as the "disconnected: End of stream" loop (the v5.1.8 bug).
/// v5.3.1: the v5.1.9 hashes are NO LONGER accepted — an installed client on
/// the old chain misses patch G (the ChatSessionUpdate RSA-4096 key cap, the
/// v5.3.0 "Invalid packet 10 / End of stream" join bug). engine_ok therefore
/// fails for it and ensure_engine re-patches LOCALLY (no re-download) via
/// local_repatch().
/// v5.3.6: the v5.3.1 hashes are NO LONGER accepted either — those binaries
/// still carry the patch-A zero-uuid has_joined stub (guest #2 kicks guest #1
/// with "You logged in from another location", skins broken); local_repatch
/// heals them in place via patch A2.
/// NOTE: a client repointed to a non-default skinsrv port (launch-time port
/// fix) has a different hash — engine_ok also accepts it via the structural
/// check below.
const PATCHED_LINUX: &[&str] = &[
    // v5.3.6 chain (A2 restored has_joined). The v5.3.1 hashes are NOT accepted:
    // those binaries still carry the zero-uuid has_joined stub (guest #2 kicks
    // guest #1, skins broken) and are healed in place by local_repatch.
    "777a0289997821f4776cb9da8eb6887483d2e64aefc46f2ce6509d2b386a8f57",
];
const PATCHED_WIN: &[&str] = &[
    // v5.3.6 chain (A2 restored has_joined) — see PATCHED_LINUX above.
    "927328fadcd45541b6a3a7aa2fa7b9b9a55421df4e7d0f9a6c9ae8d7b1145584",
];
const PATCH_PORT: u16 = 26230; // skinsrv preferred port; the launch passes the real one via env

struct EngineSpec {
    archive_url: &'static str,
    archive_sha: &'static str,
    prefix: &'static str, // top-level folder inside the archive
    client_member: &'static str,
    vanilla_client_sha: &'static str,
    patched: &'static [&'static str],
}

fn spec() -> EngineSpec {
    if cfg!(windows) {
        EngineSpec {
            archive_url: "horizon-windows-x64.zip",
            archive_sha: WIN_ARCHIVE_SHA,
            prefix: "horizon-windows-x64/",
            client_member: "horizon-windows-x64/horizon-client.exe",
            vanilla_client_sha: WIN_VANILLA_CLIENT_SHA,
            patched: PATCHED_WIN,
        }
    } else {
        EngineSpec {
            archive_url: "horizon-linux-x86_64.tar.gz",
            archive_sha: LINUX_ARCHIVE_SHA,
            prefix: "horizon-linux-x86_64/",
            client_member: "horizon-linux-x86_64/horizon-client",
            vanilla_client_sha: LINUX_VANILLA_CLIENT_SHA,
            patched: PATCHED_LINUX,
        }
    }
}

pub fn accepted_patched_hashes() -> Vec<&'static str> {
    let s = spec();
    let mut v: Vec<&'static str> = s.patched.to_vec();
    v.push(s.vanilla_client_sha);
    v
}

/// Files that must exist in engine/ after extraction, relative to engine/.
/// v5.1.2: horizon-prepare expects the full official release layout beside
/// itself: every run hashes mods/horizon/.../VanillaHeightmapOracle.java into
/// the resources manifest, validates the shipped exporters/ bundle against
/// those sources, and reads crates/.../exporters.rs for the bundle key.
/// A bare client+prepare install (v5.1.1) dies at prepare start with
/// "os error 3" (path not found) on that .java file.
const ENGINE_REQUIRED: &[&str] = &[
    "research-lock.json",
    "horizon-wasm-std.wasm",
    "mods/horizon/src/test/java/dev/horizonlab/parity/VanillaHeightmapOracle.java",
    "exporters/manifest.json",
];

fn required_engine_files(exe: &str) -> Vec<&'static str> {
    // the archive's platform decides the binary suffix (tests may extract a
    // windows archive on linux and vice versa)
    let mut v: Vec<&'static str> = vec![if exe.is_empty() { "prepare" } else { "prepare.exe" }];
    if !exe.is_empty() { v.push("dxcompiler.dll"); }
    v.extend_from_slice(ENGINE_REQUIRED);
    v
}

fn spec_exe(s: &EngineSpec) -> &'static str {
    if s.client_member.ends_with(".exe") { ".exe" } else { "" }
}

/// Linux engines expected the wasm under both names; keep the alias everywhere.
fn wasm_alias(bin_dir: &std::path::Path) {
    let src = bin_dir.join("horizon-wasm-std.wasm");
    let dst = bin_dir.join("wasm-std.wasm");
    if src.is_file() && !dst.is_file() {
        let _ = std::fs::copy(&src, &dst);
    }
}

/// Fast path check: engine files present, official layout complete and the
/// client matches a known hash (or is a launch-time port-repointed variant
/// of the known patch chain — its hash differs, but the patch markers are
/// still in place).
pub fn engine_ok(core: &SharedCore) -> bool {
    let (bin_dir, client_bin, prepare_bin) = {
        let c = core.lock().unwrap();
        (c.paths.bin_dir.clone(), c.paths.client_bin.clone(), c.paths.prepare_bin.clone())
    };
    if !client_bin.is_file() || !prepare_bin.is_file() { return false; }
    // v5.1.2: also require the official engine layout (prepare reads mods/ and
    // exporters/ beside itself); older bare installs self-repair on next run.
    let exe = if cfg!(windows) { ".exe" } else { "" };
    for r in required_engine_files(exe) {
        if !bin_dir.join(r).is_file() { return false; }
    }
    // v5.1.5b fast path: size+mtime match the verified stamp => skip hashing
    if client_matches_stamp(&client_bin, &bin_dir) { return true; }
    let sha = crate::util::sha256_of_file(&client_bin);
    if accepted_patched_hashes().iter().any(|h| *h == sha) {
        // cache the verified state so the next launch skips the 173 MB hash
        refresh_client_stamp(&bin_dir, &client_bin, None);
        return true;
    }
    // structural acceptance: the binary was repointed to the live skinsrv
    // port at launch, so its hash is not in the pinned list — verify the
    // patch markers directly instead of re-downloading every run.
    structurally_patched(&client_bin)
}

/// Marker-based check that a client binary carries the launcher21 patch
/// chain (100-player admit gate, original has_joined — no zero-Result stub,
/// local skin service URLs, 32 MB frame cap, 4096 chat key cap).
fn structurally_patched(client: &std::path::Path) -> bool {
    match std::fs::read(client) { Ok(d) => client_patched_bytes(&d), Err(_) => false }
}

/// v5.1.5b: stamp file caching the last verified client hash
/// (engine/.l21-client-stamp: size, mtime secs, sha). Hashing the ~173 MB
/// client on EVERY launch added seconds to startup; with a valid stamp the
/// launch skips the hash completely (and a changed/corrupt file fails the
/// size+mtime match and is re-hashed anyway).
fn stamp_path(bin_dir: &std::path::Path) -> std::path::PathBuf {
    // v5.1.9: the file name carries the patch-chain version. Bumping it
    // invalidates every older stamp so an upgraded launcher re-verifies (and,
    // when the structural check fails — an old chain without patch F —
    // re-downloads and re-patches the engine).
    // v5.3.1: bumped to -3 for the chat-key-cap chain (patch G).
    // v5.3.6: bumped to -4 for the has_joined restore (patch A2). An installed
    // client carrying the v5.3.1 chain (or older) is re-patched LOCALLY —
    // see local_repatch (the zero-uuid stub must not survive the upgrade).
    bin_dir.join(".l21-client-stamp-4")
}

fn stat_client(p: &std::path::Path) -> Option<(u64, i64)> {
    let md = std::fs::metadata(p).ok()?;
    let mt = md.modified().ok()?
        .duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    Some((md.len(), mt))
}

fn read_stamp(p: &std::path::Path) -> Option<(u64, i64, String)> {
    let t = std::fs::read_to_string(p).ok()?;
    let mut it = t.trim().split_whitespace();
    let size = it.next()?.parse::<u64>().ok()?;
    let mtime = it.next()?.parse::<i64>().ok()?;
    let sha = it.next()?.to_string();
    Some((size, mtime, sha))
}

fn write_stamp(p: &std::path::Path, size: u64, mtime: i64, sha: &str) {
    let _ = std::fs::write(p, format!("{} {} {}", size, mtime, sha));
}

/// True when the client binary matches the last verified stamp (size+mtime).
/// Safe: the stamp is written ONLY right after this launcher has verified the
/// binary itself (fresh patch chain, or the launch-time port repoint of an
/// already verified client). A corrupt/edited file fails the size+mtime match
/// and falls through to the full hash + structural check.
fn client_matches_stamp(client_bin: &std::path::Path, bin_dir: &std::path::Path) -> bool {
    let Some((size, mtime)) = stat_client(client_bin) else { return false };
    let Some((ssize, smtime, _)) = read_stamp(&stamp_path(bin_dir)) else { return false };
    size == ssize && mtime == smtime
}

/// Refresh the verified-client stamp (after patching or a port repoint).
pub fn refresh_client_stamp(bin_dir: &std::path::Path, client: &std::path::Path,
                            data: Option<&[u8]>) {
    let Some((size, mtime)) = stat_client(client) else { return };
    let sha = match data {
        Some(d) => crate::util::sha256_bytes(d),
        None => crate::util::sha256_of_file(client),
    };
    write_stamp(&stamp_path(bin_dir), size, mtime, &sha);
}

/// Byte-level patch-chain check (also used at launch for diagnostics).
/// v5.1.6: ALSO requires the realms-host marker (patch E) — an old
/// v5.1.3/v5.1.4/v5.1.5 chain fails this check and the engine is
/// re-downloaded/re-patched automatically (forced upgrade to the current
/// 100-player + realms + skins chain).
/// v5.3.1: `require_g` adds the ChatSessionUpdate RSA-4096 key-cap marker.
pub fn client_patched_bytes(d: &[u8]) -> bool { client_patched_bytes_ex(d, true) }

/// Chain check WITHOUT the v5.3.1 chat-key-cap marker: an installed client
/// that passes everything else is upgraded in place (no re-download).
pub fn client_patched_bytes_pre_g(d: &[u8]) -> bool { client_patched_bytes_ex(d, false) }

pub fn client_patched_bytes_ex(d: &[u8], require_g: bool) -> bool {
    let mov100 = b"\x48\xc7\xc2\x64\x00\x00\x00";
    // v5.1.9 patch F marker: the raised clientbound frame cap inside
    // horizon_protocol::frame::contents (mov ecx,0x1fffff; mov eax,0x2000000;
    // cmovz rax,rcx). An older chain (8 MB cap) fails this check and the
    // engine is re-patched. NOTE: the old u4_100 marker is GONE — U4 is
    // retired (its pattern hit the bee goal and corrupted mob state; it was
    // the "End of stream" root cause).
    let f_32mb = b"\xb9\xff\xff\x1f\x00\xb8\x00\x00\x00\x02\x48\x0f\x44\xc1";
    let expect_mov100 = if cfg!(windows) { 2 } else { 1 };
    // current_embedded_port matches only "127.0.0.1:<5 digits>/minecraft/client",
    // which does not exist in a vanilla binary — a strong patch marker.
    let Some(port) = crate::engine_patch::current_embedded_port(d) else { return false };
    let realms = format!("127.0.0.1:{}/realms", port);
    let mut ok = crate::engine_patch::find_all(d, mov100).len() >= expect_mov100
        && crate::engine_patch::find_all(d, realms.as_bytes()).len() >= 1
        && crate::engine_patch::find_all(d, f_32mb).len() >= 1;
    // v5.3.1 patch G marker: the ChatSessionUpdate key cap raised to 0x1000.
    // ELF: the patched key site shares its instruction shape with the signature
    // read (vanilla already has ONE 0x1000 site, the patched binary TWO).
    // PE: two compiled instances — shape1 contributes 2 (key+signature of the
    // compact instance) and shape2 1 in the patched binary; vanilla sums to 1.
    if ok && require_g {
        let g_ok = if d.starts_with(b"\x7fELF") {
            crate::engine_patch::find_all(d, b"\x48\x8d\x7c\x24\x10\xba\x00\x10\x00\x00").len() >= 2
        } else {
            crate::engine_patch::find_all(d, b"\x48\x8d\x4d\xc0\x41\xb8\x00\x10\x00\x00\x48\x89\xfa").len()
                + crate::engine_patch::find_all(d, b"\xc6\x85\x9f\x02\x00\x00\x01\x41\xb8\x00\x10\x00\x00").len()
                >= 3
        };
        ok = g_ok;
        // v5.3.6: the patch-A zero-Result stub must be GONE (restored by A2).
        // A pre-5.3.6 binary still carries it — such a host gives every joining
        // guest the same all-zero uuid: guest #2 kicks guest #1 with
        // "You logged in from another location" and other players' skins break.
        // NOTE: checked ONLY in the require_g branch — the pre-G check used as
        // the local_repatch precondition must still accept such binaries so
        // apply_all can restore the prologue in place (no re-download).
        if ok {
            let is_elf = d.starts_with(b"\x7fELF");
            ok = !crate::engine_patch::hasjoined_stubbed(d, is_elf);
        }
    }
    ok
}

/// Make sure the engine is ready: patched client + prepare. Downloads and
/// patches from the official CDN when missing or corrupted.
pub fn ensure_engine(core: &SharedCore, net: &Net) -> bool {
    ensure_engine_impl(core, net, false)
}

pub fn ensure_engine_force(core: &SharedCore, net: &Net) -> bool {
    ensure_engine_impl(core, net, true)
}

/// In-place patch-chain upgrade for an already installed engine.
/// Runs when the installed client passes the pre-G chain check but misses
/// newer steps (patch G; v5.3.6: the patch-A zero-uuid stub that made the
/// second guest kick the first with "You logged in from another location").
/// The patcher is idempotent, so re-running it applies ONLY the missing
/// steps; the result is verified and stamped.
fn local_repatch(core: &SharedCore) -> bool {
    let bin_dir = { let c = core.lock().unwrap(); c.paths.bin_dir.clone() };
    let client = bin_dir.join(if cfg!(windows) { "client.exe" } else { "client" });
    let Ok(mut data) = std::fs::read(&client) else { return false };
    if data.is_empty() || !client_patched_bytes_pre_g(&data) { return false; }
    let is_elf = data.starts_with(b"\x7fELF");
    say(core, "Updating the engine patch chain (unique guest identities + chat key cap)...");
    let rep = crate::engine_patch::apply_all(&mut data, is_elf, PATCH_PORT);
    if !rep.all_ok() {
        say(core, &format!("Engine re-patch incomplete: {}", rep.failed()));
        return false;
    }
    crate::util::write_file(&client, &data);
    refresh_client_stamp(&bin_dir, &client, Some(&data));
    // keep the dedicated server binary on the same protocol fixes (best effort)
    let srv = bin_dir.join(if cfg!(windows) { "horizon-server.exe" } else { "horizon-server" });
    if let Ok(mut sd) = std::fs::read(&srv) {
        let f = crate::engine_patch::patch_f(&mut sd);
        let g = crate::engine_patch::patch_g(&mut sd);
        if f || g {
            crate::util::write_file(&srv, &sd);
        }
    }
    say(core, "Engine patch chain updated (has_joined restored — no more \"You logged in from another location\" at the second guest; chat key cap 512 -> 4096). Friends can join again.");
    true
}

fn ensure_engine_impl(core: &SharedCore, net: &Net, force: bool) -> bool {
    let (bin_dir, cache) = {
        let c = core.lock().unwrap();
        (c.paths.bin_dir.clone(), c.paths.cache.clone())
    };
    crate::util::mkdir_p(&bin_dir);
    crate::util::mkdir_p(&cache);
    if !force && engine_ok(core) { return true; }
    // v5.3.1: cheap upgrade path — an installed client whose chain predates
    // THIS launcher (missing patch G) is re-patched in place from the already
    // downloaded binary instead of re-downloading the whole archive.
    if !force && local_repatch(core) { return true; }
    let s = spec();

    if force {
        let client = bin_dir.join(if cfg!(windows) { "client.exe" } else { "client" });
        let _ = std::fs::remove_file(&client);
    }

    say(core, "Downloading the Rust Minecraft engine (Horizon nightly)...");
    set_progress(core, Some((0.0_f32, "engine download".into())));
    let arch_path = cache.join(s.archive_url);
    let mut last_err = String::new();
    // v5.1.6: two mirrors + 4 attempts + a long-idle agent — the 77 MB engine
    // archive must survive a slow/flaky first-run connection (v5.1.5 broke
    // this with the 35 s catalog timeout: "Engine download failed").
    let mirrors = [CDN, "https://github.com/lilpeepfan992/launcher221/raw/main/engine"];
    'outer: for attempt in 0..4 {
        if attempt > 0 { say(core, "Retrying the engine download..."); }
        for mirror in mirrors {
            let url = format!("{}/{}", mirror, s.archive_url);
            match net.http_download_long(&url, &arch_path, "engine", &|frac, _| {
                set_progress(core, Some((frac as f32 * 0.85_f32, "engine download".into())));
            }) {
                Ok(()) => {}
                Err(e) => { last_err = e; continue; }
            }
            let sha = crate::util::sha256_of_file(&arch_path);
            if sha == s.archive_sha { last_err.clear(); break 'outer; }
            last_err = format!("archive checksum mismatch (got {})", &sha[..16.min(sha.len())]);
        }
    }
    if !last_err.is_empty() {
        say(core, &format!("Engine download failed: {}", last_err));
        set_progress(core, None);
        return false;
    }

    // ---- extract + patch
    say(core, "Unpacking and patching the engine (100 players, offline sessions, ely.by skins)...");
    set_progress(core, Some((0.9_f32, "engine patch".into())));
    let res = if cfg!(windows) {
        extract_zip(&arch_path, &bin_dir, &s)
    } else {
        extract_targz(&arch_path, &bin_dir, &s)
    };
    let _ = std::fs::remove_file(&arch_path);
    match res {
        Ok(()) => {
            // v5.1.5b: remember the verified client so the next launch skips
            // the full 173 MB hash (engine_ok fast path).
            refresh_client_stamp(&bin_dir, &bin_dir.join(if cfg!(windows) { "client.exe" } else { "client" }), None);
            set_progress(core, None);
            say(core, "Engine ready (launcher21 patch: up to 100 players, offline invite codes).");
            true
        }
        Err(e) => {
            set_progress(core, None);
            say(core, &format!("Engine setup failed: {}", e));
            false
        }
    }
}

/// The launcher's engine layout renames the prepare binary; everything else
/// keeps its official archive name.
fn rel_dest(rel: &str) -> String {
    match rel {
        "horizon-prepare" => "prepare".into(),
        "horizon-prepare.exe" => "prepare.exe".into(),
        r => r.into(),
    }
}

fn extract_targz(arch: &std::path::Path, bin_dir: &std::path::Path,
                 s: &EngineSpec) -> Result<(), String> {
    let f = std::fs::File::open(arch).map_err(|e| format!("open archive: {}", e))?;
    let dec = flate2::read::GzDecoder::new(f);
    let mut tar = tar::Archive::new(dec);
    let mut client_patched: Option<Vec<u8>> = None;
    let entries = tar.entries().map_err(|e| format!("archive read: {}", e))?;
    for ent in entries {
        let mut ent = ent.map_err(|e| format!("archive entry: {}", e))?;
        let raw = match ent.path() { Ok(p) => p.to_string_lossy().into_owned(), Err(_) => continue };
        let name = raw.trim_start_matches("./");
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
            continue;
        }
        // v5.1.2: unpack the whole official engine layout (mods/, exporters/,
        // crates/, tools/, wasm, licenses...) — horizon-prepare needs it.
        let rel = rel_dest(match name.strip_prefix(s.prefix) { Some(r) if !r.is_empty() => r, _ => continue });
        if !ent.header().entry_type().is_file() {
            if ent.header().entry_type().is_dir() { crate::util::mkdir_p(&bin_dir.join(&rel)); }
            continue;
        }
        let mut buf = Vec::new();
        ent.read_to_end(&mut buf).map_err(|e| format!("read {}: {}", rel, e))?;
        // v5.3.1: the dedicated server binary gets the ChatSessionUpdate key-cap
        // fix too (best effort — a pattern miss keeps the official bytes).
        // v5.3.6: also the raised clientbound frame cap (patch F) — the server
        // shares a world's join payload as ONE frame; past the vanilla 8 MB
        // cap every later join died with "End of stream" (the same bug the
        // client had). The probe on the pinned Nov-22 nightly confirmed the
        // server binary carries the F site (1 hit) — same-size imm32 rewrite.
        if rel == "horizon-server" {
            let _ = crate::engine_patch::patch_f(&mut buf);
            let _ = crate::engine_patch::patch_g(&mut buf);
        }
        let out = bin_dir.join(&rel);
        crate::util::write_file(&out, &buf);
        if rel == "prepare" || rel == "horizon-server" || rel == "horizon-ctl" {
            crate::util::make_executable(&out);
        }
    }
    let buf = match client_patched { Some(b) => b, None => return Err("client not found in archive".into()) };
    let client_out = bin_dir.join("client");
    crate::util::write_file(&client_out, &buf);
    crate::util::make_executable(&client_out);
    wasm_alias(bin_dir);
    for r in required_engine_files(spec_exe(s)) {
        if !bin_dir.join(r).is_file() {
            return Err(format!("engine file missing after extraction: {}", r));
        }
    }
    Ok(())
}

fn extract_zip(arch: &std::path::Path, bin_dir: &std::path::Path,
               s: &EngineSpec) -> Result<(), String> {
    let f = std::fs::File::open(arch).map_err(|e| format!("open archive: {}", e))?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| format!("zip: {}", e))?;
    let mut client_patched: Option<Vec<u8>> = None;
    let mut client_idx: Option<usize> = None;
    for i in 0..z.len() {
        if let Ok(e) = z.by_index(i) {
            if e.name() == s.client_member { client_idx = Some(i); break; }
        }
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
    // v5.1.2: unpack the whole official engine layout (mods/, exporters/,
    // crates/, tools/, wasm, licenses...) — horizon-prepare needs it.
    for i in 0..z.len() {
        let Ok(mut e) = z.by_index(i) else { continue };
        if e.name() == s.client_member { continue; }
        let Some(safe) = e.enclosed_name() else { continue }; // zip-slip guard
        let name = safe.to_string_lossy().into_owned();
        let rel = rel_dest(match name.strip_prefix(s.prefix) { Some(r) if !r.is_empty() => r, _ => continue });
        if e.is_dir() { crate::util::mkdir_p(&bin_dir.join(&rel)); continue; }
        let mut buf = Vec::new();
        e.read_to_end(&mut buf).map_err(|e| format!("read {}: {}", rel, e))?;
        // v5.3.1: the dedicated server binary gets the ChatSessionUpdate key-cap
        // fix too (best effort — a pattern miss keeps the official bytes).
        // v5.3.6: also the raised clientbound frame cap (patch F), same as the
        // tar path — see the comment there.
        if rel == "horizon-server.exe" {
            let _ = crate::engine_patch::patch_f(&mut buf);
            let _ = crate::engine_patch::patch_g(&mut buf);
        }
        crate::util::write_file(&bin_dir.join(&rel), &buf);
    }
    let buf = match client_patched { Some(b) => b, None => return Err("client not found in archive".into()) };
    let client_out = bin_dir.join("client.exe");
    crate::util::write_file(&client_out, &buf);
    wasm_alias(bin_dir);
    for r in required_engine_files(spec_exe(s)) {
        if !bin_dir.join(r).is_file() {
            return Err(format!("engine file missing after extraction: {}", r));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Integration check for the Windows code path: point L21_TEST_WINZIP at
    /// a downloaded horizon-windows-x64.zip (sha-verified) and make sure the
    /// extraction produces the full official layout horizon-prepare needs.
    #[test]
    fn zip_extraction_covers_prepare_layout() {
        let p = std::env::var("L21_TEST_WINZIP").unwrap_or_default();
        if p.is_empty() { eprintln!("skip: L21_TEST_WINZIP not set"); return; }
        let s = EngineSpec {
            archive_url: "horizon-windows-x64.zip",
            archive_sha: WIN_ARCHIVE_SHA,
            prefix: "horizon-windows-x64/",
            client_member: "horizon-windows-x64/horizon-client.exe",
            vanilla_client_sha: WIN_VANILLA_CLIENT_SHA,
            patched: PATCHED_WIN,
        };
        let dir = std::env::temp_dir().join(format!("l21-zip-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let res = extract_zip(std::path::Path::new(&p), &dir, &s);
        if let Err(e) = &res { panic!("extract_zip failed: {e}"); }
        for r in ["client.exe", "prepare.exe", "dxcompiler.dll", "research-lock.json",
                  "horizon-wasm-std.wasm", "wasm-std.wasm",
                  "mods/horizon/src/test/java/dev/horizonlab/parity/VanillaHeightmapOracle.java",
                  "exporters/manifest.json",
                  "exporters/client/dev/horizonlab/parity/PrepareWorker.class",
                  "crates/horizon-prepare/src/exporters.rs"] {
            assert!(dir.join(r).is_file(), "missing after extraction: {r}");
        }
        let n = std::fs::read_dir(dir.join("mods")).unwrap().count();
        assert!(n > 0, "mods/ empty");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
/// Post-patch verification: the patched binary must contain the 100-player
/// limit and the local skin service URLs; failed steps are fatal except the
/// optional ones (a missing pattern means the engine changed — vanilla still runs).
fn verify_patched(buf: &[u8], is_elf: bool, rep: &crate::engine_patch::PatchReport) -> Result<(), String> {
    let mov100 = b"\x48\xc7\xc2\x64\x00\x00\x00";
    // v5.1.9: patch F — the raised clientbound frame cap (join-payload fix).
    // The old u4_100 marker is gone: U4 is retired (it corrupted mob state).
    let f_32mb = b"\xb9\xff\xff\x1f\x00\xb8\x00\x00\x00\x02\x48\x0f\x44\xc1";
    let expect_mov100 = if is_elf { 1 } else { 2 };
    let disc = format!("http://127.0.0.1:{}/minecraft/client", crate::engine_patch::patch_port());
    let prof = format!("http://127.0.0.1:{}/minecraft/profile", crate::engine_patch::patch_port());
    let realms = format!("http://127.0.0.1:{}/realms", crate::engine_patch::patch_port());
    let n100 = find_all(buf, mov100).len();
    let nf = find_all(buf, f_32mb).len();
    let nd = find_all(buf, disc.as_bytes()).len();
    let np = find_all(buf, prof.as_bytes()).len();
    let nr = find_all(buf, realms.as_bytes()).len();
    if n100 < expect_mov100 || nf < 1 || nd < 2 || np < 1 || nr < 1 {
        return Err(format!("patch verification failed (mov100 {}/{}, frame-cap {}, disc {}, prof {}, realms {})",
                           n100, expect_mov100, nf, nd, np, nr));
    }
    if !rep.all_ok() {
        // non-fatal: engine updated upstream, patched subset still applied
        eprintln!("engine patch incomplete: {}", rep.failed());
    }
    Ok(())
}
