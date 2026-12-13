// paths.rs — single data folder layout
use std::path::{Path, PathBuf};

pub struct AppPaths {
    pub base: PathBuf,
    pub data: PathBuf,          // ALL user data lives here: base/data
    pub mc: PathBuf,            // data/minecraft
    pub libs: PathBuf,          // data/minecraft/libraries
    pub assets: PathBuf,        // data/minecraft/assets
    pub versions: PathBuf,      // data/minecraft/versions
    pub loaders_dir: PathBuf,   // data/loaders (fabric/forge/optifine profiles)
    pub prepared: PathBuf,      // data/prepared
    pub java_root: PathBuf,     // data/java
    pub natives_dir: PathBuf,   // data/java-natives
    pub skins: PathBuf,         // data/skins
    pub game_dir: PathBuf,      // data/game
    pub mods_dir: PathBuf,      // data/game/mods
    pub hmods_dir: PathBuf,     // data/game/horizon-mods (native .hmod)
    pub shaders_dir: PathBuf,   // data/game/shaderpacks (engine reads this folder)
    pub rp_dir: PathBuf,        // data/game/resourcepacks
    pub saves_dir: PathBuf,     // data/game/saves
    pub maps_dir: PathBuf,      // data/game/maps (installed maps landing)
    pub datapacks_dir: PathBuf, // data/game/datapacks
    pub cache: PathBuf,         // data/cache
    pub icons_cache: PathBuf,   // data/cache/icons
    pub logs_dir: PathBuf,      // data/logs
    pub bin_dir: PathBuf,       // base/engine
    pub client_bin: PathBuf,    // engine/client(.exe)
    pub prepare_bin: PathBuf,   // engine/prepare(.exe)
    pub config_path: PathBuf,   // data/config.json
    pub session_path: PathBuf,  // data/session.json (login state)
}

impl AppPaths {
    pub fn init() -> Self {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
        let base = exe.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
        Self::with_base(base)
    }

    pub fn with_base(base: PathBuf) -> Self {
        let data = base.join("data");
        let mc = data.join("minecraft");
        let game_dir = data.join("game");
        let bin_dir = base.join("engine");
        let suf = crate::util::exe_suffix();
        AppPaths {
            base,
            config_path: data.join("config.json"),
            session_path: data.join("session.json"),
            mc: mc.clone(),
            libs: mc.join("libraries"),
            assets: mc.join("assets"),
            versions: mc.join("versions"),
            loaders_dir: data.join("loaders"),
            prepared: data.join("prepared"),
            java_root: data.join("java"),
            natives_dir: data.join("java-natives"),
            skins: data.join("skins"),
            game_dir: game_dir.clone(),
            mods_dir: game_dir.join("mods"),
            hmods_dir: game_dir.join("horizon-mods"),
            shaders_dir: game_dir.join("shaderpacks"),
            rp_dir: game_dir.join("resourcepacks"),
            saves_dir: game_dir.join("saves"),
            maps_dir: game_dir.join("maps"),
            datapacks_dir: game_dir.join("datapacks"),
            cache: data.join("cache"),
            icons_cache: data.join("cache/icons"),
            logs_dir: data.join("logs"),
            client_bin: bin_dir.join(format!("client{}", suf)),
            prepare_bin: bin_dir.join(format!("prepare{}", suf)),
            bin_dir,
            data,
        }
    }

    pub fn create_dirs(&self) {
        for d in [&self.data, &self.mc, &self.libs, &self.assets, &self.versions,
                  &self.loaders_dir,
                  &self.prepared, &self.java_root, &self.natives_dir, &self.skins,
                  &self.game_dir, &self.mods_dir, &self.hmods_dir, &self.shaders_dir,
                  &self.rp_dir, &self.saves_dir, &self.maps_dir, &self.datapacks_dir,
                  &self.cache, &self.icons_cache, &self.logs_dir] {
            crate::util::mkdir_p(d);
        }
    }
}

pub fn path_join(a: &Path, b: &str) -> PathBuf { a.join(b) }

/// v5.3.2: is the file older than `secs` seconds? Missing file counts as
/// stale. Used by the skin caches (avatar + texture cache TTL) so a skin
/// changed upstream (ely.by) propagates instead of being cached forever.
pub fn file_stale(p: &Path, secs: u64) -> bool {
    match std::fs::metadata(p).and_then(|m| m.modified()) {
        Ok(t) => match t.elapsed() {
            Ok(age) => age.as_secs() >= secs,
            Err(_) => false, // clock skew — treat as fresh
        },
        Err(_) => true,
    }
}

/// v5.3.2: backdate a file's mtime by `secs` seconds (cache TTL tests).
#[cfg(test)]
pub fn file_backdate(p: &Path, secs: u64) -> bool {
    use std::fs::FileTimes;
    match std::fs::OpenOptions::new().write(true).open(p) {
        Ok(f) => {
            let past = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
            f.set_times(FileTimes::new().set_modified(past)).is_ok()
        }
        Err(_) => false,
    }
}
