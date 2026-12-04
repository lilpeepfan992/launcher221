# launcher21

A zero-dependency game launcher for **Rust Minecraft** (Horizon engine — Minecraft Java 26.3 re-implemented in Rust with wgpu, no Java VM in the game loop).

## Features

- **ely.by authorization** — sign in with a nickname only, or with an e-mail/nickname + password. Registration opens ely.by in the browser. Passwords are never stored (session token only).
- **Skins** — your skin and the skins of ALL other players load from ely.by in game (built-in local skin/discovery service). Change your skin in the launcher without leaving it (URL, file or ely.by nickname).
- **Unlimited friends** — invite-code multiplayer admits up to **20 players** (engine patch; the stock engine kicked everyone after 2). The Mojang license check is disabled: offline sessions can host and join by invite code.
- **Maps & Resource Packs from Modrinth** — extended search with category filters, sorting and pagination for Minecraft 26.3.
- **Engine auto-download** — the launcher downloads the Rust Minecraft engine binaries from this repository (`engine/manifest.json`), verifies sha256 and repairs broken files automatically.
- **Small window, centered; Minecraft-style font; creeper logo; no terminal window** on Windows.
- Everything lives in one `data/` folder next to the launcher.

## Repository layout

```
src/                  launcher source (Rust, eframe/egui)
engine/manifest.json  per-platform engine files: size, sha256, chunk list
engine/chunks/        gzip chunks of the engine binaries (client, prepare, dxcompiler)
```

## Build

```
cargo build --release                            # Linux
cargo build --release --target x86_64-pc-windows-gnu   # Windows (mingw-w64)
```

## How the engine download works

On first run (or when files are missing/corrupted) the launcher reads `engine/manifest.json`, downloads the gzip chunks from `raw.githubusercontent.com/lilpeepfan992/launcher221/main/engine/chunks/...`, reassembles, gunzips and verifies sha256 before use.
