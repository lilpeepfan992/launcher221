// engine_patch.rs — local binary patcher for the Horizon engine client.
//
// The launcher downloads the official Horizon nightly archive
// (dl.playhorizon.dev/nightly, hash-verified) and applies the same
// deterministic patches that launcher21 applies offline:
//
//   A2 auth::has_joined        -> RESTORE the original prologue (v5.3.6).
//                                 Patch A (zeroed Result) made the host give
//                                 every guest the same all-zero uuid: the 2nd
//                                 guest was kicked with "You logged in from
//                                 another location" and other players' skins
//                                 broke. The local session service answers
//                                 hasJoined with real unique identities now.
//   U1 lan::Shared::try_admit  -> count := 0, max := 100 (up to 100 players,
//                                 was 2 — a third join kicked someone;
//                                 v5.1.4 raises the cap 20 -> 100 per request)
//   U2 friends::host::carry    -> unlimited guest sessions
//   U3 friends::host::share    -> unlimited relay joins
//   D1 discovery endpoint      -> local launcher skin service (ely.by skins)
//   D2 mojang profile endpoint -> local launcher skin service
//   D3 texture template https   -> local texture proxy (ely.by skins in game)
//   D4 texture template http    -> local texture proxy
//   E  realms host             -> local service (Realms screen opens with an
//                                 empty list instead of hanging on the paid
//                                 Microsoft endpoint)
//   F  frame::contents cap     -> clientbound frame cap 8 MB -> 32 MB (v5.1.9).
//                                 The engine shares a world's join payload as
//                                 ONE frame (SharedFrames::contents, built
//                                 once into a OnceLock<Result<..>>). Vanilla's
//                                 clientbound cap is 2^23-1 = 8 MB; once a
//                                 world's registered content grows past it,
//                                 the build fails with "Packet too big" and
//                                 the ERROR IS CACHED FOREVER — every later
//                                 join dies in microseconds and the client
//                                 loops "disconnected: End of stream" (the
//                                 engine maps a connection closed without a
//                                 disconnect packet to disconnect.endOfStream).
//                                 Raising the Horizon-native cap to 32 MB lets
//                                 the shared payload build again. The
//                                 serverbound cap (0x1fffff, vanilla's 2^21-1)
//                                 is kept for vanilla-server compatibility.
//   G  ChatSessionUpdate key cap -> 512 -> 4096 (v5.3.1). The nightly's client
//                                 signs chat with an RSA-4096 key whose DER
//                                 encoding is 550 bytes (0x30 0x82 0x02 0x22 …)
//                                 but the receiving side still caps the key at
//                                 512 elements, so the host rejects the packet:
//                                 "[lan] <player> left: Invalid packet 10: 550
//                                 elements is more than allowed 512" and the
//                                 joining client sees "disconnected: End of
//                                 stream". The signature cap in the same read
//                                 function is already 0x1000 — the key cap is
//                                 raised to match it (same-size imm32 rewrite).
//
//   RETIRED in v5.1.9 (both were on this chain since v5.1.3-v5.1.6):
//   B  OnlineMode::lan je->jmp — the unconditional jump enters the Arc-clone
//      branch even when auth::CURRENT is not initialized (no session yet):
//      the Server thread dereferences a NULL Arc at world open and the game
//      dies with SIGSEGV in <OnlineMode>::lan (reproduced under gdb). The
//      launcher always passes a session, and ely.by/offline sessions already
//      take the clone branch through the ORIGINAL check, so B bought nothing
//      and was a crash waiting for a session-less launch.
//   U4 "server settings default" 2 -> 100 — on the Nov-22 nightly the pattern
//      has NO settings-constructor match; its single hit is the state
//      constructor of the BEE pollination goal (mobs::bee::Pollinate), and
//      writing 100 there corrupts mob state: the Server thread segfaults in
//      save::Level::read_world_spawn on every world open (reproduced), and on
//      real machines the integrated server's connection dies instead —
//      the client loops "disconnected: End of stream" six times. This was the
//      root cause of the v5.1.8 "End of stream" bug. With U1 (the actual
//      admit gate) and U3 (unlimited relay joins) still applied, removing U4
//      costs nothing but the cosmetic settings panel value.
//
// Every patch is same-size, idempotent and verified. If a pattern is not
// found (engine updated), the patcher returns which steps failed and the
// caller can fall back to the unpatched binary.
// v5.3.1: apply_all is FULLY idempotent — every step recognizes its own
// already-applied bytes, so it can be re-run on an installed client to add
// steps introduced by a newer launcher (the cheap upgrade path: no re-download).

pub struct PatchReport {
    pub a: bool,
    pub u1: bool,
    pub u2: bool,
    pub u3: bool,
    pub d1: bool,
    pub d2: bool,
    pub d3: bool,
    pub d4: bool,
    pub e: bool,
    pub f: bool,
    pub g: bool,
}

impl PatchReport {
    pub fn all_ok(&self) -> bool { self.a && self.u1 && self.u2 && self.u3 && self.d1 && self.d2 && self.d3 && self.d4 && self.e && self.f && self.g }
    pub fn failed(&self) -> String {
        let mut f = vec![];
        if !self.a { f.push("license"); }
        if !self.u1 { f.push("player-limit"); }
        if !self.u2 { f.push("relay-carry"); }
        if !self.u3 { f.push("relay-share"); }
        if !self.d1 { f.push("skin-discovery"); }
        if !self.d2 { f.push("skin-profile"); }
        if !self.d3 || !self.d4 { f.push("skin-textures"); }
        if !self.e { f.push("realms-host"); }
        if !self.f { f.push("frame-cap"); }
        if !self.g { f.push("chat-key-cap"); }
        f.join(", ")
    }
}

/// v5.3.6: patch-chain identity. Bump whenever the chain changes; the launcher
/// stamps the installed engine with it and re-patches (locally, no re-download)
/// when the stamp does not match.
pub const CHAIN_ID: &str = "5.3.6-a2";

// ---------------------------------------------------------------- mappings
struct ElfMap { segs: Vec<(u64, u64, u64)> } // (off, va, size)

impl ElfMap {
    fn parse(d: &[u8]) -> Option<Self> {
        if d.len() < 64 || &d[0..4] != b"\x7fELF" { return None; }
        let e_phoff = u64::from_le_bytes(d[0x20..0x28].try_into().ok()?);
        let e_phentsize = u16::from_le_bytes(d[0x36..0x38].try_into().ok()?) as usize;
        let e_phnum = u16::from_le_bytes(d[0x38..0x3A].try_into().ok()?) as usize;
        let mut segs = vec![];
        for i in 0..e_phnum {
            let o = e_phoff as usize + i * e_phentsize;
            if o + 56 > d.len() { break; }
            let typ = u32::from_le_bytes(d[o..o + 4].try_into().ok()?);
            if typ != 1 { continue; } // PT_LOAD
            let po = u64::from_le_bytes(d[o + 8..o + 16].try_into().ok()?);
            let pv = u64::from_le_bytes(d[o + 16..o + 24].try_into().ok()?);
            let psz = u64::from_le_bytes(d[o + 32..o + 40].try_into().ok()?);
            segs.push((po, pv, psz));
        }
        Some(ElfMap { segs })
    }
    fn off2va(&self, off: u64) -> Option<u64> {
        for &(po, pv, psz) in &self.segs {
            if off >= po && off < po + psz { return Some(pv + (off - po)); }
        }
        None
    }
    fn va2off(&self, va: u64) -> Option<u64> {
        for &(po, pv, psz) in &self.segs {
            if va >= pv && va < pv + psz { return Some(po + (va - pv)); }
        }
        None
    }
}

struct PeMap { secs: Vec<(u32, u32, u32, u32)> } // (va, vsize, raw, rsize)

impl PeMap {
    fn parse(d: &[u8]) -> Option<Self> {
        if d.len() < 0x40 || &d[0..2] != b"MZ" { return None; }
        let pe = u32::from_le_bytes(d[0x3C..0x40].try_into().ok()?) as usize;
        if pe + 24 > d.len() { return None; }
        let nsec = u16::from_le_bytes(d[pe + 6..pe + 8].try_into().ok()?) as usize;
        let opt = u16::from_le_bytes(d[pe + 20..pe + 22].try_into().ok()?) as usize;
        let so = pe + 24 + opt;
        let mut secs = vec![];
        for i in 0..nsec {
            let e = so + i * 40;
            if e + 40 > d.len() { break; }
            let vs = u32::from_le_bytes(d[e + 8..e + 12].try_into().ok()?);
            let va = u32::from_le_bytes(d[e + 12..e + 16].try_into().ok()?);
            let rs = u32::from_le_bytes(d[e + 16..e + 20].try_into().ok()?);
            let ra = u32::from_le_bytes(d[e + 20..e + 24].try_into().ok()?);
            if rs > 0 { secs.push((va, vs, ra, rs)); }
        }
        Some(PeMap { secs })
    }
    fn off2va(&self, off: u64) -> Option<u64> {
        for &(va, _vs, ra, rs) in &self.secs {
            if off >= ra as u64 && off < (ra + rs) as u64 {
                return Some(va as u64 + (off - ra as u64));
            }
        }
        None
    }
    fn va2off(&self, va: u64) -> Option<u64> {
        for &(va0, vs, ra, _rs) in &self.secs {
            if va >= va0 as u64 && va < (va0 + vs) as u64 {
                return Some(ra as u64 + (va - va0 as u64));
            }
        }
        None
    }
}

// ---------------------------------------------------------------- helpers
pub(crate) fn find_all(hay: &[u8], pat: &[u8]) -> Vec<usize> {
    let mut out = vec![];
    if pat.is_empty() || hay.len() < pat.len() { return out; }
    let mut st = 0;
    while let Some(pos) = find_from(hay, pat, st) {
        out.push(pos);
        st = pos + 1;
    }
    out
}

fn find_from(hay: &[u8], pat: &[u8], from: usize) -> Option<usize> {
    if pat.is_empty() || hay.len() < pat.len() || from >= hay.len() { return None; }
    hay[from..].windows(pat.len()).position(|w| w == pat).map(|p| p + from)
}

/// wildcard scan: b'?' matches any single byte
fn find_all_wc(hay: &[u8], pat: &[u8]) -> Vec<usize> {
    let mut out = vec![];
    if pat.is_empty() || hay.len() < pat.len() { return out; }
    'outer: for i in 0..=hay.len() - pat.len() {
        for j in 0..pat.len() {
            if pat[j] != b'?' && hay[i + j] != pat[j] { continue 'outer; }
        }
        out.push(i);
    }
    out
}


fn rd_u16(d: &[u8], off: usize) -> Option<u16> {
    if off + 2 > d.len() { return None; }
    Some(u16::from_le_bytes([d[off], d[off + 1]]))
}
fn rd_u32(d: &[u8], off: usize) -> Option<u32> {
    if off + 4 > d.len() { return None; }
    Some(u32::from_le_bytes([d[off], d[off+1], d[off+2], d[off+3]]))
}
fn rd_u64(d: &[u8], off: usize) -> Option<u64> {
    if off + 8 > d.len() { return None; }
    let mut a = [0u8; 8];
    a.copy_from_slice(&d[off..off + 8]);
    Some(u64::from_le_bytes(a))
}

fn replace_at(d: &mut [u8], off: usize, new: &[u8]) {
    d[off..off + new.len()].copy_from_slice(new);
}

// ---------------------------------------------------------------- stubs
// The zero-Result stubs patch A used to write into auth::has_joined. Kept as
// DETECTORS: a binary carrying these bytes is a pre-v5.3.6 install whose host
// assigns every guest the same all-zero uuid (duplicate_login kick at guest
// #2 + broken skins) — patch A2 restores the original prologue below.
const STUB_LINUX: &[u8] = &[
    0x31, 0xC0,                             // xor eax,eax
    0x48, 0x89, 0x07,                       // mov [rdi],rax
    0x48, 0x89, 0x47, 0x08,
    0x48, 0x89, 0x47, 0x10,
    0x48, 0x89, 0x47, 0x18,
    0x48, 0x89, 0x47, 0x20,
    0x48, 0x89, 0x47, 0x28,
    0xC3,                                   // ret
];
const STUB_WINDOWS: &[u8] = &[
    0x31, 0xC0,                             // xor eax,eax
    0x48, 0x89, 0x01,                       // mov [rcx],rax
    0x48, 0x89, 0x41, 0x08,
    0x48, 0x89, 0x41, 0x10,
    0x48, 0x89, 0x41, 0x18,
    0x48, 0x89, 0x41, 0x20,
    0x48, 0x89, 0x41, 0x28,
    0xC3,                                   // ret
];
const HAS_JOINED_SYM: &[u8] = b"_RNvNtCs2UPPtQsOIB0_21horizon_client_render4auth10has_joined";
/// v5.3.6: the ORIGINAL first 26 bytes of auth::has_joined (extracted from the
/// pinned vanilla nightlies). Patch A used to overwrite this prologue with the
/// zero-Result stub — which made the host assign EVERY joining guest the same
/// all-zero uuid: the second guest was disconnected with
/// "You logged in from another location" (duplicate_login), and zeroed
/// profiles broke other players' skins. A2 restores the original code so the
/// engine's real has_joined flow runs against the LOCAL session service
/// (discovery session.verify -> our /session/hasJoined), which answers a REAL
/// profile with a unique offline uuid per joining name.
const ORIG_LINUX_HAS_JOINED: &[u8] = &[
    0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x53,
    0x48, 0x81, 0xec, 0xc8, 0x02, 0x00, 0x00,
    0x4d, 0x89, 0xce, 0x4d, 0x89, 0xc4, 0x49, 0x89, 0xcd,
];
const ORIG_WINDOWS_HAS_JOINED: &[u8] = &[
    0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x53,
    0x48, 0x81, 0xec, 0x10, 0x03, 0x00, 0x00,
    0x48, 0x8d, 0xac, 0x24, 0x80, 0x00, 0x00, 0x00, 0x48,
];
/// True when the installed binary still carries patch A's zero-Result stub
/// (a pre-v5.3.6 chain) — used by the structural chain check so such installs
/// are re-patched in place.
pub fn hasjoined_stubbed(d: &[u8], is_elf: bool) -> bool {
    let map_e = if is_elf { ElfMap::parse(d) } else { None };
    let map_p = if is_elf { None } else { PeMap::parse(d) };
    match has_joined_offset(d, is_elf, &map_e, &map_p) {
        Some(fo) => {
            let stub = if is_elf { STUB_LINUX } else { STUB_WINDOWS };
            fo + stub.len() <= d.len() && &d[fo..fo + stub.len()] == stub
        }
        None => false,
    }
}

/// Locate auth::has_joined (ELF: symtab symbol; PE: the caller anchor's
/// direct call). Returns the file offset of the function start.
fn has_joined_offset(d: &[u8], is_elf: bool, map_e: &Option<ElfMap>, map_p: &Option<PeMap>) -> Option<usize> {
    if is_elf {
        let map = map_e.as_ref()?;
        // locate .symtab / .strtab via section headers
        let e_shoff = rd_u64(d, 0x28)?;
        let e_shentsize = rd_u16(d, 0x3A)? as usize;
        let e_shnum = rd_u16(d, 0x3C)? as usize;
        let sh = |i: usize| -> Option<(u32, u32, u64, u64, u32, u64)> {
            let o = e_shoff as usize + i * e_shentsize;
            if o + 64 > d.len() { return None; }
            Some((
                rd_u32(d, o)?,
                rd_u32(d, o + 4)?,
                rd_u64(d, o + 0x18)?,
                rd_u64(d, o + 0x20)?,
                rd_u32(d, o + 0x28)?,
                rd_u64(d, o + 0x38)?,
            ))
        };
        let mut symtab: Option<(u64, u64, u64)> = None;
        let mut strtab_off: u64 = 0;
        for i in 0..e_shnum {
            let (_nm_i, typ, off, size, lnk, entsz) = match sh(i) { Some(x) => x, None => continue };
            if typ == 2 && entsz > 0 && (lnk as usize) < e_shnum { // SHT_SYMTAB
                symtab = Some((off, size, entsz));
                if let Some((_, _, so, _ss, _, _)) = sh(lnk as usize) { strtab_off = so; }
                break;
            }
        }
        let (soff, ssize, sentsz) = symtab?;
        let mut target_va: Option<u64> = None;
        let mut off = soff as usize;
        let end = soff as usize + ssize as usize;
        while off + sentsz as usize <= end && off + sentsz as usize <= d.len() {
            let name_idx = rd_u32(d, off)? as usize;
            let value = rd_u64(d, off + 8)?;
            let sstart = strtab_off as usize + name_idx;
            if sstart < d.len() {
                if let Some(slen) = d[sstart..].iter().position(|&b| b == 0) {
                    if &d[sstart..sstart + slen] == HAS_JOINED_SYM { target_va = Some(value); break; }
                }
            }
            off += sentsz as usize;
        }
        let va = target_va?;
        map.va2off(va).map(|o| o as usize)
    } else {
        let map = map_p.as_ref()?;
        // anchor: cmp rax,-1 / je rel32 / cmp [rbp+d],-2 / jne rel32
        let pat = [0x48u8, 0x83, 0xF8, 0xFF, 0x0F, 0x84, b'?', b'?', b'?', b'?',
                   0x48, 0x83, 0xBD, b'?', b'?', b'?', b'?', 0xFE, 0x0F, 0x85];
        let hits = find_all_wc(d, &pat);
        if hits.len() != 1 { return None; }
        let site = hits[0];
        // direct call (e8 rel32) to has_joined within [site-24, site-8]
        let mut call_off: Option<usize> = None;
        let lo = site.saturating_sub(24);
        let mut p = site.saturating_sub(8);
        while p > lo && p > 0 {
            if d[p] == 0xE8 { call_off = Some(p); break; }
            p -= 1;
        }
        let co = call_off?;
        let rel = if co + 5 <= d.len() {
            i32::from_le_bytes([d[co+1], d[co+2], d[co+3], d[co+4]])
        } else { return None };
        let next_va = map.off2va((co + 5) as u64)?;
        let fn_va = (next_va as i64 + rel as i64) as u64;
        map.va2off(fn_va).map(|o| o as usize)
    }
}

// ---------------------------------------------------------------- patch A2 (undo license stub)
/// v5.3.6 REPLACES patch A. Patch A zeroed auth::has_joined so offline
/// invite-code sessions pass verification — but the zeroed Result made the
/// host treat EVERY guest as the same all-zero-uuid player: guest #2 was
/// kicked with "You logged in from another location" and zeroed profiles
/// broke other players' skins. The session service (v5.1.6+) answers
/// /session/hasJoined locally with a REAL profile (unique offline uuid per
/// name), so the original engine code now succeeds without any stub. A2
/// restores the original 26-byte prologue on binaries patched by older
/// launchers; on vanilla bytes it is a no-op.
fn patch_a2(d: &mut [u8], is_elf: bool, map_e: &Option<ElfMap>, map_p: &Option<PeMap>) -> bool {
    let Some(fo) = has_joined_offset(d, is_elf, map_e, map_p) else { return false };
    let (stub, orig) = if is_elf { (STUB_LINUX, ORIG_LINUX_HAS_JOINED) }
                        else { (STUB_WINDOWS, ORIG_WINDOWS_HAS_JOINED) };
    if fo + stub.len() > d.len() { return false; }
    if &d[fo..fo + stub.len()] == stub {
        replace_at(d, fo, orig);
        return true;
    }
    // already restored (vanilla or a previous A2 run) — prologue must match
    &d[fo..fo + orig.len()] == orig
}

// ---------------------------------------------------------------- patch U1/U2/U3
fn patch_u(d: &mut [u8], is_elf: bool) -> (bool, bool, bool) {
    // U1: try_admit — count load + max load [+ test al,al] -> count=0, max=100
    // (v5.1.4: the imm32 of `mov rdx, N` is 0x64 = 100; was 0x14 = 20)
    let variants: [(&[u8], &[u8], usize); 3] = [
        // linux (Nov-22 nightly): mov rcx,[r14+0x38]; mov rdx,[r14+0x2d0]; test al,al
        (b"\x49\x8b\x4e\x38\x49\x8b\x96\xd0\x02\x00\x00\x84\xc0",
         b"\x31\xc9\x90\x90\x48\xc7\xc2\x64\x00\x00\x00\x84\xc0", 1),
        // windows Nov-30 build: mov rcx,[r13+0x208]; mov rdx,[r13+0x260]
        (b"\x49\x8b\x8d\x08\x02\x00\x00\x49\x8b\x95\x60\x02\x00\x00",
         b"\x31\xc9\x90\x90\x90\x90\x90\x48\xc7\xc2\x64\x00\x00\x00", 2),
        // windows Nov-22 build: mov rcx,[r13+0x38]; mov rdx,[r13+0x2d0]; test al,al
        (b"\x49\x8b\x4d\x38\x49\x8b\x95\xd0\x02\x00\x00\x84\xc0",
         b"\x31\xc9\x90\x90\x48\xc7\xc2\x64\x00\x00\x00\x84\xc0", 2),
    ];
    let mut u1 = false;
    for (pat, rep, expect) in variants {
        let hits = find_all(d, pat);
        if hits.len() == expect {
            for &h in &hits { replace_at(d, h, rep); }
            u1 = true;
            break;
        }
        // v5.3.1 idempotency: this variant's already-applied bytes present?
        if hits.is_empty() && find_all(d, rep).len() == expect { u1 = true; break; }
    }
    // U2: friends::host::carry — lock; cmp rax,7 / jbe -> cmp rax,rax / nop
    let mut u2 = false;
    let u2p: &[(&[u8], &[u8], usize)] = if is_elf {
        &[(b"\xf0\x48\x0f\xc1\x87\xf0\x01\x00\x00\x48\x83\xf8\x07",
           b"\xf0\x48\x0f\xc1\x87\xf0\x01\x00\x00\x48\x39\xc0\x90", 1)]
    } else {
        &[(b"\xf0\x48\x0f\xc1\x81\x00\x02\x00\x00\x48\x83\xf8\x07",
           b"\xf0\x48\x0f\xc1\x81\x00\x02\x00\x00\x48\x39\xc0\x90", 1)]
    };
    for (pat, rep, expect) in u2p {
        let hits = find_all(d, pat);
        if hits.len() == *expect { for &h in &hits { replace_at(d, h, rep); } u2 = true; break; }
        // v5.3.1 idempotency: the already-patched bytes (cmp rax,rax / nop)
        if hits.is_empty() && find_all(d, rep).len() == *expect { u2 = true; break; }
    }
    // U3: friends::host::share — cmp rax,7 / ja -> cmp rax,rax / nop
    let mut u3 = false;
    let u3p: &[(&[u8], &[u8], usize)] = if is_elf {
        &[(b"\x48\x8b\x80\xf0\x01\x00\x00\x48\x83\xf8\x07",
           b"\x48\x8b\x80\xf0\x01\x00\x00\x48\x39\xc0\x90", 1)]
    } else {
        &[(b"\x48\x8b\x86\x00\x02\x00\x00\x48\x83\xf8\x07\x0f\x87",
           b"\x48\x8b\x86\x00\x02\x00\x00\x48\x39\xc0\x90\x0f\x87", 1)]
    };
    for (pat, rep, expect) in u3p {
        let hits = find_all(d, pat);
        if hits.len() == *expect { for &h in &hits { replace_at(d, h, rep); } u3 = true; break; }
        // v5.3.1 idempotency: the already-patched bytes (cmp rax,rax / nop)
        if hits.is_empty() && find_all(d, rep).len() == *expect { u3 = true; break; }
    }
    (u1, u2, u3)
}

// ---------------------------------------------------------------- patch F (frame cap)
/// horizon_protocol::frame::contents enforces vanilla's packet caps:
///   flag == 0 -> serverbound 0x1fffff (2^21-1, kept — vanilla compat)
///   flag != 0 -> clientbound 0x800000 (2^23-1) — RAISED to 0x2000000 (32 MB).
/// The shared join payload (lan::conn::SharedFrames::contents) is built with
/// flag != 0 exactly once into a OnceLock<Result<Arc<str>, String>>; a payload
/// over 8 MB fails there, the error is cached FOREVER, and every later world
/// join dies in microseconds with "End of stream". Same-size imm32 rewrite,
/// one site per binary:
///   b9 ff ff 1f 00   mov ecx,0x1fffff   (kept)
///   b8 00 00 80 00   mov eax,0x800000   -> b8 00 00 00 02 (0x2000000)
///   48 0f 44 c1      cmovz rax,rcx
pub fn patch_f(d: &mut [u8]) -> bool {
    let pat: &[u8] = &[0xb9, 0xff, 0xff, 0x1f, 0x00, 0xb8, 0x00, 0x00, 0x80, 0x00, 0x48, 0x0f, 0x44, 0xc1];
    let hits = find_all(d, pat);
    if hits.len() == 1 {
        let h = hits[0] + 6; // the imm32 of `mov eax,0x800000`
        if d[h..h + 4] != [0x00, 0x00, 0x80, 0x00] { return false; }
        replace_at(d, h, &[0x00, 0x00, 0x00, 0x02]); // 0x2000000 = 32 MB
        return true;
    }
    // v5.3.1 idempotency: already 32 MB (mov eax,0x2000000)
    let done: &[u8] = &[0xb9, 0xff, 0xff, 0x1f, 0x00, 0xb8, 0x00, 0x00, 0x00, 0x02, 0x48, 0x0f, 0x44, 0xc1];
    find_all(d, done).len() == 1
}

// ---------------------------------------------------------------- patch G (chat key cap)
/// horizon_protocol::packets::play::ChatSessionUpdate<buf::Codec>::read caps the
/// RSA public key at 512 elements while the same function reads the signature
/// with a 4096 cap — and the nightly signs with RSA-4096, whose DER encoding is
/// 550 bytes. Every join is rejected by the receiving side:
///   "Invalid packet 10: 550 elements is more than allowed 512"
///   -> "[lan] <player> left: ..." -> client shows "End of stream".
/// Same-size imm32 rewrite, key cap 0x200 -> 0x1000 (matches the signature cap):
///
/// ELF, ONE site in both horizon-client and horizon-server:
///   48 8d 7c 24 10    lea rdi,[rsp+0x10]
///   ba 00 02 00 00    mov edx,0x200        -> ba 00 10 00 00
///   4c 89 e6 / fe     mov rsi,r12 / r14
///   ff 15 ..          call read_vec_limited
///
/// PE, TWO sites in each exe (the client links two copies of the generic read:
/// horizon_client_lib and horizon_client crates; the server carries the same
/// two shapes):
///   shape 1: 48 8d 4d c0 41 b8 00 02 00 00 48 89 fa
///            (lea rcx,[rbp-0x40]; mov r8d,0x200; mov rdx,rdi; call rel32)
///   shape 2: c6 85 9f 02 00 00 01 41 b8 00 02 00 00
///            (mov byte [rbp+0x29f],1; mov r8d,0x200; ...)
/// The 0x200 immediates are replaced with 0x1000 in every matched site.
pub fn patch_g(d: &mut [u8]) -> bool {
    const NEW: [u8; 4] = [0x00, 0x10, 0x00, 0x00]; // 0x1000 = 4096
    let is_elf = d.len() > 4 && d[0..4] == [0x7f, b'E', b'L', b'F'];
    if is_elf {
        let pat: &[u8] = &[0x48, 0x8d, 0x7c, 0x24, 0x10, 0xba, 0x00, 0x02, 0x00, 0x00];
        let hits = find_all(d, pat);
        if hits.len() == 1 {
            replace_at(d, hits[0] + 6, &NEW);
            return true;
        }
        if hits.is_empty() {
            // idempotent: the key cap is already 0x1000. NOTE the signature
            // read shares the same instruction shape, so a VANILLA binary
            // already contains ONE 0x1000 match — the patched state has TWO.
            let mut done = pat.to_vec();
            done[7] = 0x10;
            return find_all(d, &done).len() >= 2;
        }
        return false;
    }
    // PE: (pattern, imm32 offset inside the pattern, matches in a patched
    // binary). Shape 1 shares its shape with the compact instance's signature
    // read (1 match in vanilla, 2 after the key is patched); shape 2 is unique
    // to the big-frame instance (0 in vanilla, 1 after).
    let shapes: [(&[u8], usize, u32); 2] = [
        (&[0x48, 0x8d, 0x4d, 0xc0, 0x41, 0xb8, 0x00, 0x02, 0x00, 0x00, 0x48, 0x89, 0xfa], 6, 2),
        (&[0xc6, 0x85, 0x9f, 0x02, 0x00, 0x00, 0x01, 0x41, 0xb8, 0x00, 0x02, 0x00, 0x00], 9, 1),
    ];
    let mut ok = true;
    for (pat, imm, patched_count) in shapes {
        let hits = find_all(d, pat);
        if hits.len() == 1 {
            replace_at(d, hits[0] + imm, &NEW);
        } else if hits.is_empty() {
            let mut done = pat.to_vec();
            done[imm + 1] = 0x10; // imm32 0x200 -> 0x1000
            if find_all(d, &done).len() < patched_count as usize { ok = false; }
        } else {
            ok = false;
        }
    }
    ok
}

/// The port currently baked into the patched client (from the discovery URL
/// "http://127.0.0.1:<port>/minecraft/client").
pub fn current_embedded_port(d: &[u8]) -> Option<u16> {
    let pat = b"127.0.0.1:";
    let mut i = 0usize;
    while let Some(p) = find_from(d, pat, i) {
        let start = p + pat.len();
        let mut e = start;
        while e < d.len() && d[e].is_ascii_digit() && e - start < 5 { e += 1; }
        if e - start == 5 && d[e..].starts_with(b"/minecraft/client") {
            let s = std::str::from_utf8(&d[start..e]).ok()?;
            if let Ok(v) = s.parse::<u16>() { if v >= 10000 { return Some(v); } }
        }
        i = p + 1;
    }
    None
}

/// Rewrite the embedded skin-service port in an ALREADY patched client.
/// All URL/template sites share the "127.0.0.1:<port>/" prefix; both the
/// old and the new port are 5-digit, so the rewrite is strictly same-size.
/// Returns true when the binary now points at `port`.
pub fn repoint_port(d: &mut [u8], port: u16) -> bool {
    let Some(old) = current_embedded_port(d) else { return false };
    if old == port { return true; }
    let old_s = format!("127.0.0.1:{}/", old);
    let new_s = format!("127.0.0.1:{}/", port);
    let oldb = old_s.as_bytes();
    let newb = new_s.as_bytes();
    if oldb.len() != newb.len() { return false; }
    let mut n = 0usize;
    let mut i = 0usize;
    while let Some(p) = find_from(d, oldb, i) {
        replace_at(d, p, newb);
        n += 1;
        i = p + newb.len();
    }
    n >= 5 && current_embedded_port(d) == Some(port)
}

// ---------------------------------------------------------------- patches D1/D2
fn patch_skins(d: &mut [u8], port: u16) -> (bool, bool) {
    const DISC: &[u8] = b"https://discovery.minecraftservices.com/minecraft/client";
    const PROF: &[u8] = b"https://api.minecraftservices.com/minecraft/profile";
    let local = format!("http://127.0.0.1:{}/minecraft/client", port);
    let local_prof = format!("http://127.0.0.1:{}/minecraft/profile", port);
    let ld = local.as_bytes();
    let lp = local_prof.as_bytes();
    if ld.len() > DISC.len() || lp.len() > PROF.len() { return (false, false); }
    let mut repl = ld.to_vec();
    repl.resize(DISC.len(), b'a');
    let mut replp = lp.to_vec();
    replp.resize(PROF.len(), b'a');
    let h1 = find_all(d, DISC);
    let h2 = find_all(d, PROF);
    let mut d1 = h1.len() == 2;
    let mut d2 = h2.len() == 1;
    for &h in &h1 { replace_at(d, h, &repl); }
    for &h in &h2 { replace_at(d, h, &replp); }
    // v5.3.1 idempotency: the binary may already point at `port` or at the
    // port baked into it by an earlier run (launch-time repoint). Accept both.
    let emb = current_embedded_port(d);
    let ports: [Option<u16>; 2] = [Some(port), emb];
    for p in ports.into_iter().flatten() {
        let l1 = format!("http://127.0.0.1:{}/minecraft/client", p);
        let l2 = format!("http://127.0.0.1:{}/minecraft/profile", p);
        if find_all(d, l1.as_bytes()).len() >= 2 { d1 = true; }
        if find_all(d, l2.as_bytes()).len() >= 1 { d2 = true; }
    }
    (d1, d2)
}

// ---------------------------------------------------------------- patches D3/D4
/// The engine downloads player textures ONLY from textures.minecraft.net
/// templates. Patch both templates so every texture request lands on the
/// local skin service (which proxies ely.by skins and Mojang textures).
/// Same-size in-place replacement; the engine's {textureId} placeholder
/// stays intact, the padding ('z', never a hex digit) is stripped server-side.
fn patch_textures(d: &mut [u8]) -> (bool, bool) {
    const HTTPS: &[u8] = b"https://textures.minecraft.net/texture/"; // 40
    const HTTP: &[u8] = b"http://textures.minecraft.net/texture/";  // 39
    let mk = |total: usize| -> Vec<u8> {
        let mut v = b"http://127.0.0.1:26230/t/".to_vec(); // 25
        while v.len() < total { v.push(b'z'); }
        v
    };
    let mut d3 = false;
    let h1 = find_all(d, HTTPS);
    if h1.is_empty() { d3 = true; }               // already patched
    else if h1.len() == 1 { replace_at(d, h1[0], &mk(HTTPS.len())); d3 = true; }
    let mut d4 = false;
    let h2 = find_all(d, HTTP);
    if h2.is_empty() { d4 = true; }               // already patched
    else if h2.len() == 1 { replace_at(d, h2[0], &mk(HTTP.len())); d4 = true; }
    (d3, d4)
}

// ---------------------------------------------------------------- patch E (realms host)
/// The Realms screen contacts pc.realms.minecraft.net — a paid Microsoft
/// service this launcher can never reach. Patch the host to the local skin
/// service (same-size rewrite, padding 'A'), which answers /worlds with an
/// empty list and 204/{} for everything else: the Realms screen opens
/// instantly with an empty world list instead of hanging on a dead endpoint.
fn patch_e(d: &mut [u8], port: u16) -> bool {
    const HOST: &[u8] = b"https://pc.realms.minecraft.net"; // 31
    let local = format!("http://127.0.0.1:{}/realmsAA", port); // 31
    let repl = local.as_bytes();
    if repl.len() != HOST.len() { return false; }
    let hits = find_all(d, HOST);
    if hits.is_empty() { return true; } // already patched
    if hits.len() != 1 { return false; }
    replace_at(d, hits[0], repl);
    true
}

/// The port written into the patched binary (skinsrv binds it first; the
/// launch also passes the live port via HORIZON_API_DISCOVERY).
pub fn patch_port() -> u16 { 26230 }

// ---------------------------------------------------------------- entry
/// Apply all patches to the client binary. `port` is the local skin service port.
pub fn apply_all(data: &mut Vec<u8>, is_elf: bool, port: u16) -> PatchReport {
    let map_e = if is_elf { ElfMap::parse(data) } else { None };
    let map_p = if is_elf { None } else { PeMap::parse(data) };
    let a = patch_a2(data, is_elf, &map_e, &map_p);
    // v5.1.9: patch B retired — see the header comment (NULL Arc deref when
    // auth::CURRENT is not initialized); patch U4 retired — its pattern hits
    // the bee pollination goal's state constructor on the Nov-22 nightly and
    // corrupts mob state (the "End of stream" server death bug).
    let (u1, u2, u3) = patch_u(data, is_elf);
    let (d1, d2) = patch_skins(data, port);
    let (d3, d4) = patch_textures(data);
    let e = patch_e(data, port);
    let f = patch_f(data);
    let g = patch_g(data);
    PatchReport { a, u1, u2, u3, d1, d2, d3, d4, e, f, g }
}

// ---------------------------------------------------------------- tests
#[cfg(test)]
mod tests {
    use super::*;

    // gold hashes are produced by patching the exact vanilla nightly client
    // with apply_all(.., patch_port()); update after an engine upgrade
    // v5.3.6 chain = A2 (original has_joined prologue restored), U1, U2, U3,
    // D1-D4, E, F, G (B and U4 retired). On vanilla bytes A2 is a no-op, so
    // the v5.3.6 golds differ from the v5.3.1 golds ONLY by the absent A stub.
    const LINUX_EXPECTED: &str = "777a0289997821f4776cb9da8eb6887483d2e64aefc46f2ce6509d2b386a8f57";
    const WIN_EXPECTED: &str = "927328fadcd45541b6a3a7aa2fa7b9b9a55421df4e7d0f9a6c9ae8d7b1145584";
    // the previous chain golds — patch G must be the ONLY delta within a chain
    const LINUX_PRE_G: &str = "bc725621461f5dc23a1eebb8663ab90d07edad2edcfa13b903a4c4ef1d58bd29";
    const WIN_PRE_G: &str = "780a06c45d99fe02bd45caf2c2276f78fb5429455740652b3c4cb79345e23379";

    fn run(path: &str, is_elf: bool, expected: &str, pre_g: &str) {
        let data = match std::fs::read(path) {
            Ok(d) => d,
            Err(_) => { eprintln!("fixture absent, skip: {}", path); return; }
        };
        let mut buf = data;
        let rep = apply_all(&mut buf, is_elf, patch_port());
        assert!(rep.all_ok(), "patch steps incomplete: {}", rep.failed());
        let got_hex = crate::util::sha256_bytes(&buf);
        if got_hex != expected {
            // print the new gold so it can be pinned in engine_patch.rs / github.rs
            eprintln!("NEW GOLD for {} (is_elf={}): {}", path, is_elf, got_hex);
        }
        assert_eq!(got_hex, expected, "patched hash mismatch for {}", path);
        // v5.3.1: the chain must be IDEMPOTENT — a second apply on the already
        // patched binary (the local upgrade path) is a no-op byte-for-byte.
        let mut buf2 = buf.clone();
        let rep2 = apply_all(&mut buf2, is_elf, patch_port());
        assert!(rep2.all_ok(), "re-apply steps incomplete: {}", rep2.failed());
        assert_eq!(buf2, buf, "apply_all must be idempotent");
        // v5.3.1: reverting ONLY the chat-key-cap imm32 back to 0x200 must
        // reproduce the previous chain's gold — proving G is the sole delta.
        let mut buf3 = buf.clone();
        revert_g(&mut buf3, is_elf);
        let got_pre = crate::util::sha256_bytes(&buf3);
        if got_pre != pre_g {
            eprintln!("NEW PRE-G GOLD for {} (is_elf={}): {}", path, is_elf, got_pre);
        }
        assert_eq!(got_pre, pre_g, "reverted chain must match the pre-G gold");
        // port repoint sanity: the patched binary exposes its port and can be
        // repointed to any other 5-digit port and back
        let p0 = current_embedded_port(&buf).expect("embedded port readable");
        assert_eq!(p0, patch_port());
        let mut buf4 = buf.clone();
        assert!(repoint_port(&mut buf4, 26233), "repoint to 26233");
        assert_eq!(current_embedded_port(&buf4), Some(26233));
        assert!(repoint_port(&mut buf4, patch_port()), "repoint back");
        assert_eq!(buf4, buf, "repoint roundtrip must be byte-identical");
    }

    /// Turn the patched ChatSessionUpdate key cap (0x1000) back into 0x200 —
    /// the exact inverse of patch G. Identifies the patched KEY site (not the
    /// signature read, which shares the instruction shape) by its unique
    /// preceding context:
    ///   ELF: the key read is reached via `jmp +0x4f` (eb 4f) before the lea;
    ///   PE shape 1: the compact instance's KEY site is the FIRST match of the
    ///     done-pattern (its signature read follows in the same function);
    ///   PE shape 2: unique to the big-frame instance (1 match).
    fn revert_g(d: &mut [u8], is_elf: bool) {
        const OLD: [u8; 4] = [0x00, 0x02, 0x00, 0x00];
        if is_elf {
            let pat: &[u8] = &[0xeb, 0x4f, 0x48, 0x8d, 0x7c, 0x24, 0x10, 0xba, 0x00, 0x10, 0x00, 0x00];
            let hits = find_all(d, pat);
            assert_eq!(hits.len(), 1, "ELF patched key site not found");
            replace_at(d, hits[0] + 8, &OLD);
            return;
        }
        let pat1: &[u8] = &[0x48, 0x8d, 0x4d, 0xc0, 0x41, 0xb8, 0x00, 0x10, 0x00, 0x00, 0x48, 0x89, 0xfa];
        let hits1 = find_all(d, pat1);
        assert_eq!(hits1.len(), 2, "PE shape1 done sites");
        replace_at(d, hits1[0] + 6, &OLD); // first = the key read
        let pat2: &[u8] = &[0xc6, 0x85, 0x9f, 0x02, 0x00, 0x00, 0x01, 0x41, 0xb8, 0x00, 0x10, 0x00, 0x00];
        let hits2 = find_all(d, pat2);
        assert_eq!(hits2.len(), 1, "PE shape2 done site");
        replace_at(d, hits2[0] + 9, &OLD);
    }

    #[test]
    fn linux_chain_matches_gold() { run("/tmp/l21-fixtures/linux-client-vanilla", true, LINUX_EXPECTED, LINUX_PRE_G); }

    #[test]
    fn windows_chain_matches_gold() { run("/tmp/l21-fixtures/win-client-vanilla.exe", false, WIN_EXPECTED, WIN_PRE_G); }
}
