launcher21 v5.3.2 — Java Minecraft launcher (Windows x64)
===========================================================

WHAT'S NEW IN 5.3.2 (skins)
---------------------------
1. Skins now update LIVE. Previously a skin (yours or a friend's from
   ely.by) was cached once and served forever — changing the skin on the
   ely.by website did nothing until you wiped data/skins/cache by hand.
   Now cached textures refresh after 6 hours (best-effort: if ely.by is
   unreachable, the last copy keeps working, so offline play is unaffected),
   and the launcher preview re-fetches your own skin every 10 minutes.
2. Slim (Alex) arms for local skins. The engine takes the arms model from
   the profile metadata, never from the png — a slim-format png applied as a
   custom skin used to render Steve arms. The launcher now auto-detects the
   model from the skin pixels (64x64 and HD 128x128 layouts supported, old
   64x32 skins are standard) and the Skin panel has a Model selector
   (Auto / Standard (Steve) / Slim (Alex)) for the rare exotic layouts.
3. The Skin panel shows the WHOLE active texture (pixel-perfect preview)
   and a line saying what is actually active right now: your custom file,
   or the ely.by skin of your nickname, with its resolution.
4. "Browse..." button in the Skin panel: pick your skin png from a file
   dialog instead of typing the path. Broken/odd files are reported in the
   self-test (launcher > Diagnostics) instead of failing silently.

WHAT WAS NEW IN 5.3.1
-------------------
1. FIXED "Connection Lost: End of stream" when a friend joins your LAN /
   invite-code world. The Horizon engine's chat-signing key (RSA-4096, its
   DER encoding is 550 bytes) is larger than the 512-element limit the
   receiving side still enforced, so every join was rejected with
   "Invalid packet 10: 550 elements is more than allowed 512" and the guest
   was kicked. The launcher now raises that cap to 4096 inside the engine
   (client + dedicated server binaries, both the fresh install and your
   already-installed engine — the fix is applied in place on the next Play,
   no re-download).
2. The launcher no longer fails silently. If the window cannot open (or the
   process crashes before it), you now get a native error message box and a
   log line in data/logs/launcher-gui.log — the "I double-click and nothing
   happens" case is now always diagnosable.
3. Engine patch chain upgrades are automatic and local: an engine installed
   by an older launcher is re-patched in place (only the missing fix), so
   engine fixes arrive without a 300 MB re-download.

WHAT WAS NEW IN 5.3.0 (unchanged since)
------------------------------------------
1. ALL VERSIONS NOW LAUNCH. v5.2.1 failed on every pre-1.17 version with
   "Missing class in the classpath". Three real causes, all fixed:
   - Old versions (1.7.10 ... 1.16.4) declare Java 8 in their manifest.
     The launcher now downloads the OFFICIAL Mojang Java runtime for every
     version automatically (Java 8 / 17 / 21 / 25 — nothing for you to
     configure). Old Minecraft physically cannot run on Java 25.
   - Old versions have no "arguments" block in their JSON: the launcher
     builds the full classpath (-cp), java.library.path and the legacy
     minecraftArguments template (auth_session, game_assets, userProperties)
     itself now.
   - Legacy assets (pre-1.6 "virtual" layout) are linked automatically.
2. Modpacks (Modrinth .mrpack): install any Fabric/vanilla pack into its own
   ISOLATED INSTANCE (own mods, resource packs, shaders, saves) with one
   click; create and export your own .mrpack from the current instance.
   Multiplayer tab > Modpacks. Forge/NeoForge packs are not supported yet.
3. Play with friends:
   - Internet: invite codes through the bundled horizon-relay server
     (self-hostable, one command on any VPS; see horizon-relay-README.txt).
     Host a session, share the code, your friend joins — the game connects
     automatically (no port forwarding).
   - Same Wi-Fi: UPnP port opening + local IP invite, direct connection.
4. Friends: friends list, online presence and chat through the same relay
   (Friends tab). Voice calls are planned for v5.4.
5. HorizonCore: the performance mod auto-installs for Minecraft 26.x
   (Fabric). Other versions get tuned JVM flags per Java version instead.
6. Crash diagnosis is honest: the reason is named (old Java, libraries,
   natives, memory, graphics) with the path to the crash report.

MULTIPLAYER SETUP (internet play)
---------------------------------
1. On any machine with a public IP (VPS, spare PC with port forwarding):
      horizon-relay.exe 25589        (Windows)
      ./horizon-relay 25589          (Linux)
2. Launcher > Multiplayer > Relay server:  yourhost:25589  > Save.
3. One of you presses "Host a session" (with the world open to LAN in game)
   and shares the code; friends enter the code > "Join friend" > PLAY.
The friends chat uses the same server.

LAUNCH
------
- Unpack anywhere, run launcher21.exe.
- First PLAY downloads: version JSON, client, libraries, assets and the
  matching official Java runtime (Java 8 for old versions, 17/21/25 for new).
- Login: ely.by nickname (free) or offline nickname — unchanged from 5.2.1.
- Everything lands in data/ next to the exe; instances in data/instances/.

KNOWN LIMITATIONS (honest)
--------------------------
- Forge / NeoForge modpacks: not yet (planned v5.4).
- Voice calls: planned v5.4.
- Very old versions (alpha/beta, older than 1.7.10) are not supported.

Files in this archive: launcher21.exe (launcher), horizon-relay.exe
(multiplayer relay server, for the VPS — not needed for LAN play),
README.txt (this file).
