launcher21 v5.3.12 — JAVA MODS: real Fabric/Forge jars from Modrinth + .mrpack import
===================================================================================

WHAT'S NEW IN 5.3.12 (JAVA-EDITION MODS)
---------------------------
1. NEW "JAVA MODS" PAGE. Search Modrinth mods and install the jar straight
   into game/mods (the folder the Java client's Fabric Loader scans on the
   next launch). The search facet follows the active loader: Forge when its
   profile is installed, Fabric otherwise (the launcher auto-installs Fabric
   for MC 26.3 on every Java launch). Downloads are sha1-verified, progress
   is shown on the Play page; the chosen version prefers an exact build for
   the selected MC version and falls back to the loader's latest.
2. MANAGE INSTALLED JARS: Disable moves a jar into game/mods-disabled (it
   stops loading), Enable brings it back, Delete removes it. horizoncore-*.jar
   is protected — the launcher re-extracts it on every launch.
3. MODPACK IMPORT (.mrpack). "Import .mrpack" on the Java Mods page installs
   a whole Modrinth modpack: every index file lands in its game folder
   (mods/, shaderpacks/, config/...), sha1-checked, server-only files are
   skipped, overrides/ is unpacked, and the fabric-loader/forge dependency is
   installed automatically. Already-downloaded files with a matching sha1 are
   kept, so a repeated import only fetches what failed.
4. HEADLESS RIG MODE: launcher21 --mrpack pack.mrpack imports a modpack with
   no GUI (exit 0 = success) — verified end-to-end against the real
   cdn.modrinth.com with sha1 check and overrides.

WHAT'S NEW IN 5.3.11 (MULTIPLAYER / NETPLAY)
---------------------------
1. THE "Connection Lost" PROBLEM IS SOLVED. Press Esc → "Open to LAN" in game:
   the launcher detects the game's listening port automatically, builds the
   invite and shows it in the new "Play with friends" panel (Play page) and in
   the log. Friends join with Multiplayer → Direct Connection — no mods, no
   router setup on their side. Same Wi-Fi: the LAN address. Internet friends:
   a horizon-relay tunnel address (nothing to forward) or your public IP.
2. HORIZON-RELAY TUNNEL ACTUALLY WORKS NOW. The previous build had a protocol
   mismatch: the client sent a bare "DATA" while the relay expected
   "DATA <room token>" and answered "ERR no room" — no guest ever made it
   through. Fixed; the whole chain (HOST/OK/OPEN/DATA token/READY/TCP splice)
   is verified by an end-to-end rig: relay + launcher host + two guests, both
   guests reached the host world, control channel stayed alive 45 s.
3. NAT KEEPALIVE. The host pings the relay every 20 s (PING → PONG) so the
   room never dies mid-game even when friends join later.
4. NEW "PLAY WITH FRIENDS" PANEL (Play page):
   - checkbox "Detect Open to LAN and show invites";
   - relay server field (host:port) + Save — stored in config.json;
   - "Rebuild invite" button (when the relay was down at the moment of
     opening the world to LAN);
   - "Invite: host:port" line with a one-click Copy button.
5. horizon-relay 0.4.0 (self-hosted relay, one binary, zero dependencies):
   single-port --ports accepted, 16-guest queue cap, empty-token DATA
   rejected, informative room logs. Run on any VPS:
   horizon-relay --listen 3567 --ports 20000-21000 --public vps.example.com
   then put "vps.example.com:3567" into the relay field in the launcher.
   The invite.json is also written to <game>/horizonlink/ — HorizonCore 26.x
   posts the invite link into the Minecraft chat itself.

WHAT'S NEW IN 5.3.10 (SKIN TEMPLATE/PORT GATE, FIX-B)
---------------------------
1. ONE PLAYER SEES ALL SKINS, OTHERS DON'T — GATE #2 FIXED. The engine
   validates every profile-textures URL against a template baked into the
   binary (port included). Host and joiner now run the SAME template port
   (26230) via engine_patch::patch_port() — no byte-patching of stripped
   binaries, works on Linux and Windows alike. Skins are consistent for
   everyone in the world.
2. FIXED PORT POLICY. The first skinsrv on the machine owns 26230 and stays
   alive while any local copy plays; sibling launchers claim it automatically
   within ~5 s; cache broadcast keeps skins of all instances in sync.
3. Engine chain unchanged (CHAIN_ID 5.3.10-h1): only the launcher binary
   updates, the engine is NOT re-downloaded.

WHAT'S NEW IN 5.3.9 (SKIN SIGNATURE GATE, FIX-A)
---------------------------
1. GATE #1 FIXED: the engine drops Minecraft profile property signatures whose
   structure differs from the vanilla one. The skinsrv now mirrors the exact
   binary layout (PROPERTY_SIGNATURE / textures_property), so signatures
   validate and skins render for every player in the world.
2. Foreign-process fallback: when 26230 is held by a non-launcher process,
   each instance falls back to its own port with repointed templates.

SETUP IN 30 SECONDS (HOST A GAME FOR FRIENDS)
---------------------------
1. (Internet play, recommended) Rent any cheap VPS, run there:
      ./horizon-relay --listen 3567 --ports 20000-21000 --public <VPS-IP>
   and open ports 3567 + 20000-21000 in its firewall.
2. In the launcher: Play → "Play with friends" → relay field:
      <VPS-IP>:3567 → Save relay.
3. Start the game, Esc → "Open to LAN".
4. Send the Invite (Copy button) to your friends.
5. Friends: Multiplayer → Direct Connection → paste → Join.
   Same Wi-Fi friends can just use the LAN address from the log — no VPS.

FILES IN THIS PACKAGE
---------------------------
launcher21(.exe)      — the launcher (GUI, --headless, --selftest, --mrpack, --lan-rig)
horizon-relay(.exe)   — the self-hosted relay server (run it on a VPS)
README.txt            — this file
Full Russian release notes: RELEASE_NOTES-v5.3.12.md in the repo
(lilpeepfan992/launcher221), relay sources and docs in relay/.
