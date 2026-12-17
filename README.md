# launcher21

A zero-dependency game launcher for **Rust Minecraft** (Horizon engine — Minecraft Java Edition 26.3 re-implemented in Rust with wgpu, no Java VM in the game loop).

## Features

- **No crash on startup** — v5.1.7: the engine's profile key pair fetch (`/player/certificates`, `/publickeys`) used to 404 and the engine crashed right after "live features ready"; the local service now serves a real RSA-4096 key pair (Mojang wire format, RSASSA-PSS(SHA256) V2 signature closed against the served `/publickeys`), so chat is signed locally and nothing is unwrapped into a panic.
- **"End of stream" fixed** — v5.1.9: the old "server settings max_players = 100" patch hit the BEE pollination goal's state constructor in the Nov-22 nightly and corrupted mob state; the integrated server died at every world open, which the client reported as the "disconnected: End of stream" loop (×6 auto-reconnects). The patch is retired (verified by patch-by-patch bisection with gdb), the frame cap was raised 8 MB → 32 MB so oversized join payloads can't poison the shared-frames cache, the engine log is now written in full to client.log, and telemetry pings go to the local service instead of the network.
- **ely.by authorization** — sign in with a nickname only, or with an e-mail/nickname + password. Registration opens ely.by in the browser. Passwords are never stored (session token only).
- **Skins** — your skin and the skins of ALL other players load from ely.by in game (built-in local skin/discovery service, profiles.getTexture validUri + local texture proxy). Change your skin in the launcher without leaving it (URL, file or ely.by nickname). v5.3.8 unified the guest-skin identities (hasJoined answers with the IN-GAME offline uuid while carrying the real ely.by skin); v5.3.9 found and fixed THE actual root cause with a two-client rig repro: the engine accepts another player's textures property ONLY when it carries a signature field — the local service now ships one on every textures property it serves (hasJoined, getProfileById, by-name, own profile), so the downloaded texture finally binds to the entity (before: silently dropped, the per-uuid default skin — Makena/Alex/Steve by uuid hash — rendered instead). v5.3.10 removed the SECOND, engine-side gate: the joiner used to drop every already-present player's texture url because the engine validates it against ITS OWN template port (`bcmp(url, template, 39..40)`) while the property carried the HOST's port — all texture-facing urls and the engine templates are now pinned to the fixed texture port 26230 (sibling-probe + cache broadcast between launcher copies, per-instance fallback when 26230 is held by a foreign process), so both join directions see real skins.
- **Up to 100 players** — invite-code multiplayer admits up to **100 players** (the stock engine capped at 2; v5.1.3 raised it to 20, v5.1.4+ to 100 — the `try_admit` gate, plus unlimited relay carry/share). The Mojang license check is disabled: offline ("pirate") sessions can host, create invite codes and join, no license required.
- **Play with friends over the internet — no port forwarding (v5.3.11)** — press Esc → "Open to LAN" in game and the launcher detects the game's listening port automatically, builds the invite and shows it in the new "Play with friends" panel (Play page, one-click Copy). Friends join with Multiplayer → Direct Connection — no mods, no router setup on their side. Same Wi-Fi friends use the LAN address; internet friends connect through your own **horizon-relay** tunnel (self-hosted, one zero-dependency binary on any VPS — sources in `relay/`) so nobody has to touch UPnP, port forwarding or a VPN. The host keeps the tunnel alive with a 20 s keepalive, and the invite is also written to `<game>/horizonlink/invite.json` for HorizonCore 26.x to post into the Minecraft chat.
- **Java-edition mods (v5.3.12)** — the new "Java Mods" page installs real Fabric/Forge mod jars from Modrinth straight into `game/mods` (the folder the Java client's Fabric Loader scans): the search facet follows the active loader (Forge when installed, Fabric otherwise — auto-installed for MC 26.3), downloads are sha1-verified, and version picking prefers an exact build for the selected MC version with a loader-latest fallback. Installed jars can be disabled (moved to `game/mods-disabled`), deleted (HorizonCore is protected — re-extracted on every launch), and whole Modrinth modpacks import from a `.mrpack` file: index files land in their game folders, `overrides/` is unpacked, the `fabric-loader`/`forge` dependency auto-installs, and headless `launcher21 --mrpack pack.mrpack` does the same without a GUI.
- **Multiplayer / Realms buttons are unlocked** — the local service answers the engine's account-status check (player attributes: privileges.multiplayerServer/enabled, multiplayerRealms, friends.acceptInvites, empty banStatus) so both buttons are always clickable.
- **Shaders land in game/shaderpacks/** — Modrinth shader packs and local .hshader/.zip packs are installed into the folder the engine actually reads (v5.1.5b fix; they used to go to horizon-mods where the game never saw them).
- **Maps & Resource Packs from Modrinth** — extended search with category filters, sorting and pagination for Minecraft 26.3; downloads show MB/s progress, fail fast (35 s timeouts) and name the host in errors.
- **Modrinth-style catalog pages** (v5.3.7) — click any map/resource pack/shader/mod to open a full project page: complete description, counters, dates, license, side support, source links, gallery and the version list with per-version install. Infinite scroll in every catalog (no more page-hopping), and every tab now has REAL category chips straight from the live APIs — Modrinth packs (29 categories) and shaders (19), CurseForge maps (the actual 7), Horizon mods (types). v5.3.8: every catalog fetch runs under a 20 s watchdog (a stuck DNS or dead source surfaces as an error instead of an eternal spinner — ureq's timeout does not cover DNS), the spinner shows elapsed seconds, an all-duplicates scroll page can no longer re-fire LoadMore forever, and the project page scrolls as ONE surface (the old two inner ScrollAreas both consumed the same wheel tick).
- **Fast launch** — v5.1.5b: verified-engine stamp (no 173 MB re-hash every start), prepare-check cached between launches, single client read at launch (was two).
- **Engine auto-download + local patching** — on first run the launcher downloads the official Horizon nightly archive (SHA-256 verified — a corrupted engine is re-downloaded automatically), applies its own patches locally and verifies the result.
- **No terminal window** on Windows (`windows_subsystem = "windows"`), window centered, Minecraft-style pixel font, creeper logo.
- Everything lives in one `data/` folder next to the launcher.

## The engine patches (src/engine_patch.rs)

The launcher downloads the **official Horizon nightly** (`https://dl.playhorizon.dev/nightly/...`, hash-pinned) and patches the engine binary locally — every patch is same-size, idempotent and verified by sha256 of the result:

| Patch | Effect |
| --- | --- |
| `auth::has_joined` prologue restored (A2, v5.3.6) | the local session service answers with REAL unique identities — no zero-uuid duplicate_login kicks, guest profiles carry textures |
| `lan::Shared::try_admit` count=0, max=100 | up to 100 players (was 2 — a third join kicked someone) |
| `friends::host::carry/share` unlimited | no relay session cap |
| `frame::contents` clientbound cap 8 MB → 32 MB (v5.1.9) | a big world's join payload can no longer poison the shared-frames cache |
| discovery + profile endpoints → 127.0.0.1 skin service | all players' ely.by skins render in game |
| texture templates → local proxy `/t/{id}` | ely.by skins download even though the engine only fetches textures.minecraft.net |
| ~~OnlineMode::lan je→jmp~~ (retired v5.1.9) | was a NULL-Arc crash on session-less launches |
| ~~server settings max_players = 100~~ (retired v5.1.9) | its pattern hit the bee AI in the Nov-22 nightly — the "End of stream" root cause |

If the engine upstream changes and a pattern is not found, the affected patch is skipped with a note and the vanilla binary still runs.

## Repository layout

```
src/                  launcher source (Rust, eframe/egui 0.31)
src/assets_b64.rs     binary assets (font, icons) embedded as base64 — the repo stays text-only
build.rs              decodes the base64 assets into OUT_DIR at compile time
relay/                horizon-relay — self-hosted multiplayer tunnel server (zero deps, Rust)
engine/               official Horizon nightly archives (downloaded by the launcher, SHA-256 verified)
```

## Build

```
cargo build --release                                    # Linux
cargo build --release --target x86_64-pc-windows-gnullvm # Windows (llvm-mingw)
```

## Credits

- Horizon (Rust Minecraft): https://github.com/horizon-rust/horizon — LGPL-3.0, unofficial, not affiliated with Mojang or Microsoft.
- ely.by — skins and accounts.
- Modrinth — maps, datapacks and resource packs catalogs.
