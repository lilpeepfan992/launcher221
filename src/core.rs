// core.rs — shared state, worker jobs, orchestration
use crate::config::Config;
use crate::paths::AppPaths;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const MC_VERSION: &str = "26.3";
pub const JAVA_MAJOR: u32 = 25;
pub const CLIENT_SHA1: &str = "e877b6a07acd633fb3bb475002175cec036e7b87";
pub const SERVER_SHA1: &str = "33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c";
pub const VERSION_JSON_SHA1: &str = "11f1aefe473eefba0af62e3286c33b692807b2eb";
pub const LAUNCHER_NAME: &str = "launcher21";
pub const LAUNCHER_VERSION: &str = "5.3.7";

/// Выбранная версия Minecraft (config.mc_version; пусто/26.3 = дефолт HorizonCore).
pub fn selected_version(core: &SharedCore) -> String {
    let v = { let c = core.lock().unwrap(); c.cfg.mc_version.trim().to_string() };
    if v.is_empty() { MC_VERSION.to_string() } else { v }
}

pub type SharedCore = Arc<Mutex<Core>>;

/// Saved login session (data/session.json). The password itself is never stored.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct AppSession {
    #[serde(default)] pub mode: String,           // ely | ely_pw | offline
    #[serde(default)] pub name: String,
    #[serde(default)] pub uuid: String,
    #[serde(default)] pub access_token: String,
    #[serde(default)] pub skin_url: String,
    #[serde(default)] pub skin_model: String,
    #[serde(default)] pub logged: bool,
}
impl AppSession {
    pub fn on_ely(&self) -> bool { self.mode == "ely" || self.mode == "ely_pw" }
    pub fn mode_label(&self) -> &'static str {
        match self.mode.as_str() {
            "ely" => "ely.by",
            "ely_pw" => "ely.by",
            _ => "offline",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum CatalogKind { Packs, Maps, Mods, Shaders }
impl CatalogKind {
    pub fn idx(&self) -> usize {
        match self { CatalogKind::Packs => 0, CatalogKind::Maps => 1,
                     CatalogKind::Mods => 2, CatalogKind::Shaders => 3 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct CatalogItem {
    pub id: String, pub slug: String, pub title: String, pub author: String,
    pub desc: String, pub icon_url: String, pub source: String, // modrinth
    pub downloads: u64,
    pub loaders: Vec<String>,
    pub categories: Vec<String>,
    pub install_state: u8,        // 0 idle, 1 downloading, 2 done, 3 error
    pub install_progress: f32,
    pub install_msg: String,
}

#[derive(Clone, Debug)]
pub struct CatalogPage {
    pub kind: CatalogKind,
    pub title: String,
    pub query: String,
    pub sort: String,             // relevance | downloads | newest | updated
    pub categories: Vec<String>,  // extended search: category filters
    pub results: Vec<CatalogItem>,
    pub total: u64,
    pub offset: usize,
    pub page_num: usize,
    pub pages: usize,
    pub loading: bool,
    pub error: String,
    pub request_id: u64,
    pub searched_once: bool,
    // v5.1.8: the 🎲 dice pick — shown in a banner above the results until
    // the user installs it, hides it or runs a new search
    pub random_pick: Option<CatalogItem>,
    // v5.3.7: infinite scroll bookkeeping. Maps fetch RAW pages (CurseForge
    // has no category facet — chips filter client-side), so the NEXT fetch
    // must advance from the raw fetch position, not from the filtered count.
    pub raw_offset: usize,
}
impl CatalogPage {
    pub fn new(kind: CatalogKind, title: &str) -> Self {
        CatalogPage { kind, title: title.into(), query: String::new(),
            sort: "relevance".into(), categories: vec![], results: vec![], total: 0, offset: 0,
            page_num: 1, pages: 1, loading: false, error: String::new(),
            request_id: 0, searched_once: false, random_pick: None, raw_offset: 0 }
    }
    /// v5.3.7: can the infinite scroll fetch another page?
    /// The scroll ends when the RAW fetch position reaches the total — even
    /// when chips filtered some of the rows (the CF client-side filter).
    pub fn has_more(&self) -> bool {
        self.total > 0 && (self.results.len() as u64) < self.total
            && (self.raw_offset as u64) < self.total
    }
}

#[derive(Clone, Debug, Default)]
pub struct SessionInfo { pub name: String, pub uuid: String, pub token: String, pub on_ely: bool }

pub struct Core {
    pub paths: AppPaths,
    pub cfg: Config,
    pub status: String,
    pub phase: String,
    pub progress: Option<(f32, String)>,
    pub busy: bool,
    pub log: VecDeque<String>,
    pub horizon_build: String,
    pub mc_build: String,
    pub asset_index_id: String,
    pub game_child: Option<std::process::Child>,
    pub game_exit: String,
    pub game_running: bool,
    pub stop_flag: Arc<AtomicBool>,
    // login session (ely.by / offline)
    pub session: Option<AppSession>,
    pub login_status: String,     // last auth message for the UI
    pub login_busy: bool,
    // local skin override (data/skins/selected.png) served by skinsrv
    pub local_skin: std::path::PathBuf,
    pub skinsrv_port: u16,
    // skin avatar rgba (head crop) for the UI
    pub skin_rgba: Option<(Vec<u8>, usize, usize)>, // pixels, w, h
    pub skin_for: String,
    // v5.3.2: the WHOLE active skin decoded for the launcher preview
    pub skin_full_rgba: Option<(Vec<u8>, usize, usize)>,
    // icon pixels fetched by ui_icons
    pub icon_pixels: HashMap<String, (Vec<u8>, [usize; 2])>,
    pub icon_failed: HashSet<String>,
    // catalogs
    pub pages: [CatalogPage; 4],
    pub echo_stdout: bool,
    // v5.1.8 crash diagnosis: was the last exit a crash, where is the engine
    // crash report (if the log names one), what did the engine log say
    pub game_crashed: bool,
    pub crash_report: Option<std::path::PathBuf>,
    pub crash_tail: Vec<String>,
    // v5.2.0: пресеты загрузчиков снова в строю (Fabric нужен Java-клиенту)
    pub fabric: LoaderInfo,
    pub forge: LoaderInfo,
    pub optifine: LoaderInfo,
    // v5.3.7: the open detail page (catalog "Modrinth-style" view).
    // detail = the currently open project (kind, the list item it was opened
    // from, its fetch state); detail_cache avoids a re-fetch per click.
    pub detail: Option<(CatalogKind, CatalogItem, DetailState)>,
    pub detail_cache: HashMap<String, crate::catalog::CatalogDetail>,
}

/// v5.3.7: fetch state of an open detail page.
#[derive(Clone, Debug)]
pub enum DetailState {
    Loading,
    Loaded(Box<crate::catalog::CatalogDetail>),
    Failed(String),
}

/// Состояние пресета загрузчика (страница loaders.rs; fabric используется java_launch).
#[derive(Clone, Debug, Default)]
pub struct LoaderInfo {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub installed_ver: String,
    pub checked: bool,
    pub available: bool,
    pub latest: String,
    pub checking: bool,
    pub installing: bool,
    pub install_progress: f32,
    pub error: String,
    pub status_line: String,
}

impl Core {
    pub fn new(paths: AppPaths, echo_stdout: bool) -> Self {
        let cfg = Config::load(&paths.config_path);
        let session = AppSession::load(&paths.session_path)
            .filter(|s| s.logged && !s.name.is_empty());
        let local_skin = paths.skins.join("selected.png");
        let mut cfg2 = cfg.clone();
        if let Some(s) = &session {
            if !s.name.is_empty() && s.name != cfg2.nickname {
                cfg2.nickname = s.name.clone();
                cfg2.save(&paths.config_path);
            }
        }
        Core {
            paths, cfg: cfg2,
            status: "Ready".into(), phase: String::new(),
            progress: None, busy: false,
            log: VecDeque::new(),
            horizon_build: String::new(), mc_build: String::new(),
            game_crashed: false, crash_report: None, crash_tail: Vec::new(),
            fabric: LoaderInfo { id: "fabric".into(), name: "Fabric Loader".into(), ..Default::default() },
            forge: LoaderInfo { id: "forge".into(), name: "Forge Loader".into(), ..Default::default() },
            optifine: LoaderInfo { id: "optifine".into(), name: "OptiFine".into(), ..Default::default() },
            asset_index_id: String::new(),
            game_child: None, game_exit: String::new(), game_running: false,
            stop_flag: Arc::new(AtomicBool::new(false)),
            session, login_status: String::new(), login_busy: false,
            local_skin,
            skinsrv_port: 0,
            skin_rgba: None, skin_for: String::new(), skin_full_rgba: None,
            icon_pixels: HashMap::new(), icon_failed: HashSet::new(),
            detail: None, detail_cache: HashMap::new(),
            pages: [
                CatalogPage::new(CatalogKind::Packs, "Resource Packs"),
                CatalogPage::new(CatalogKind::Maps, "Maps"),
                CatalogPage::new(CatalogKind::Mods, "Mods"),
                CatalogPage::new(CatalogKind::Shaders, "Shaders"),
            ],
            echo_stdout,
        }
    }

    pub fn save_session(&self) {
        if let Some(s) = &self.session {
            let _ = s.save(&self.paths.session_path);
        } else {
            let _ = std::fs::remove_file(&self.paths.session_path);
        }
    }

    /// Head avatar of the active skin (local override, ely.by url or none).
    /// v5.3.2: also decodes the whole skin for the launcher preview, describes
    /// the active source, and re-fetches the avatar cache when stale so a skin
    /// changed on ely.by actually reaches the launcher.
    pub fn refresh_skin(&mut self) {
        self.skin_rgba = None;
        self.skin_full_rgba = None;
        self.skin_for.clear();
        // resolve the source png: local override > ely.by url (cached)
        let (src, what) = if self.local_skin.is_file() {
            (Some(self.local_skin.clone()), "custom skin file (applied in the launcher)".to_string())
        } else {
            let url = self.session.as_ref().map(|s| s.skin_url.clone()).unwrap_or_default();
            if url.is_empty() {
                // no ely.by skin on the session: try the public skinsystem by
                // nickname (same fallback the skin service uses in game)
                let nick = self.cfg.nickname.clone();
                if nick.is_empty() { (None, String::new()) }
                else {
                    let u = format!("https://skinsystem.ely.by/skins/{}", crate::util::url_encode(&nick));
                    let cache = self.paths.skins.join("player.png");
                    if crate::paths::file_stale(&cache, 600) {
                        let net = crate::net::Net::new();
                        if let Ok(b) = net.http_get(&u) {
                            if b.starts_with(&[0x89, b'P', b'N', b'G']) { let _ = crate::util::write_file(&cache, &b); }
                        }
                    }
                    if cache.is_file() { (Some(cache), format!("ely.by skin of '{}'", nick)) } else { (None, String::new()) }
                }
            } else {
                let cache = self.paths.skins.join("player.png");
                // v5.3.2: re-fetch the profile skin when the cache copy is older
                // than 10 minutes (previously cached forever — a skin changed on
                // ely.by never reached the launcher until the cache was wiped)
                if crate::paths::file_stale(&cache, 600) {
                    let net = crate::net::Net::new();
                    if let Ok(b) = net.http_get(&url) {
                        if b.starts_with(&[0x89, b'P', b'N', b'G']) { let _ = crate::util::write_file(&cache, &b); }
                    }
                }
                if cache.is_file() { (Some(cache), "ely.by profile skin".to_string()) } else { (None, String::new()) }
            }
        };
        let Some(p) = src else { return };
        if let Some(img) = image::ImageReader::open(&p).ok()
            .and_then(|r| r.decode().ok()) {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            if w >= 16 && h >= 16 {
                let mut head = Vec::with_capacity(8 * 8 * 4);
                for y in 8..16 { for x in 8..16 { head.extend_from_slice(rgba.get_pixel(x, y).0.as_slice()); } }
                self.skin_rgba = Some((head, 8, 8));
                self.skin_full_rgba = Some((rgba.into_raw(), w as usize, h as usize));
                self.skin_for = if what.is_empty() { format!("skin ({}x{})", w, h) } else { format!("{} — {}x{}", what, w, h) };
            }
        }
    }

    pub fn say(&mut self, s: &str) {
        if self.echo_stdout { println!("{}", s); }
        self.log.push_back(s.to_string());
        while self.log.len() > 400 { self.log.pop_front(); }
        self.status = s.to_string();
    }

    pub fn log_tail(&self, n: usize) -> Vec<String> {
        let sz = self.log.len();
        let start = sz.saturating_sub(n);
        self.log.iter().skip(start).cloned().collect()
    }

    pub fn save_cfg(&self) { self.cfg.save(&self.paths.config_path); }
}

impl AppSession {
    pub fn load(p: &std::path::Path) -> Option<AppSession> {
        let s = std::fs::read_to_string(p).ok()?;
        serde_json::from_str(&s).ok()
    }
    pub fn save(&self, p: &std::path::Path) {
        if let Some(par) = p.parent() { crate::util::mkdir_p(par); }
        if let Ok(s) = serde_json::to_string_pretty(self) { let _ = std::fs::write(p, s); }
    }
}

// ---------------------------------------------------------------- helpers on lock
pub fn say(core: &SharedCore, s: &str) {
    if let Ok(mut c) = core.lock() { c.say(s); }
}
pub fn set_progress(core: &SharedCore, p: Option<(f32, String)>) {
    if let Ok(mut c) = core.lock() { c.progress = p; }
}

pub fn busy_try_start(core: &SharedCore, phase: &str) -> bool {
    if let Ok(mut c) = core.lock() {
        if c.busy { return false; }
        c.busy = true; c.phase = phase.to_string();
        return true;
    }
    false
}
pub fn busy_end(core: &SharedCore, err: bool) {
    if let Ok(mut c) = core.lock() {
        c.busy = false;
        c.phase = if err { "Error".into() } else { String::new() };
        if err { c.status = "Error — see the log".into(); }
    }
}

pub fn set_item_state(core: &SharedCore, kind: &CatalogKind, key: &str, st: u8, pr: f32, msg: &str) {
    if let Ok(mut c) = core.lock() {
        let pg = &mut c.pages[kind.idx()];
        for it in pg.results.iter_mut() {
            if format!("{}:{}", it.source, it.id) == key {
                it.install_state = st; it.install_progress = pr; it.install_msg = msg.to_string();
            }
        }
    }
}

// ---------------------------------------------------------------- job runner
pub fn run_job(core: SharedCore, net: crate::net::Net, echo: bool, job: Job) {
    std::thread::spawn(move || {
        match job {
            Job::Probe => probe(&core, &net),
            Job::Search(kind) => job_search(&core, &net, kind),
            Job::FetchIcon(url) => crate::ui_icons::fetch_icon(&core, &net, &url),
            Job::Install(kind, item) => job_install(&core, &net, kind, item),
            Job::InstallLocal(path) => job_install_local(&core, &net, path),
            Job::Play { force_prepare, no_run, name, server } =>
                job_play(&core, &net, force_prepare, no_run, name, server),
            Job::Reinstall => job_reinstall(&core, &net),
            Job::Login { login, password, by_password } => job_login(&core, &net, login, password, by_password),
            Job::RefreshSkin => job_refresh_skin(&core, &net),
            Job::SkinCheck => job_skin_check(&core, &net),
            Job::ApplySkin { mode, value } => job_apply_skin(&core, &net, mode, &value),
            Job::RandomPick(kind) => job_random_pick(&core, &net, kind),
            Job::Detail(kind, item) => job_detail(&core, &net, kind, item),
            Job::LoadMore(kind) => job_search_more(&core, &net, kind),
            Job::InstallVersion { kind, version, title } =>
                job_install_version(&core, &net, kind, version, title),
        }
    });
}

#[derive(Clone)]
pub enum Job {
    Probe,
    Search(CatalogKind),
    FetchIcon(String),
    Install(CatalogKind, CatalogItem),
    InstallLocal(std::path::PathBuf), // manual file install (drag&drop / picker)
    Play { force_prepare: bool, no_run: bool, name: String, server: String },
    Reinstall,
    Login { login: String, password: String, by_password: bool },
    RefreshSkin,
    SkinCheck,
    ApplySkin { mode: u8, value: String }, // 0=url, 1=file path, 2=ely.by nickname
    RandomPick(CatalogKind), // 🎲 dice — random item from the section (v5.1.8)
    // v5.3.7: the Modrinth-style detail page + infinite scroll + one-file install
    Detail(CatalogKind, CatalogItem),
    LoadMore(CatalogKind),
    InstallVersion { kind: CatalogKind, version: crate::catalog::DetailVersion, title: String },
}

// ---------------------------------------------------------------- probe
pub fn probe(core: &SharedCore, net: &crate::net::Net) {
    if !crate::github::ensure_engine(core, net) { say(core, "Engine download failed"); return; }
    let (client_bin, base) = {
        let c = core.lock().unwrap();
        (c.paths.client_bin.clone(), c.paths.base.clone())
    };
    crate::util::make_executable(&client_bin);
    let mut api = std::process::Command::new(&client_bin);
    api.arg("--launch-api").current_dir(&base);
    crate::util::no_window(&mut api);
    match api.output()
    {
        Ok(out) => {
            if out.status.success() {
                if let Ok(j) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                    let b = j.get("horizon").and_then(|v| v.as_str()).unwrap_or("?").to_string();
                    let m = j.get("minecraft").and_then(|v| v.as_str()).unwrap_or(MC_VERSION).to_string();
                    if let Ok(mut c) = core.lock() { c.horizon_build = b.clone(); c.mc_build = m.clone(); }
                    say(core, &format!("Engine ready: {} (Minecraft {})", b, m));
                }
            } else {
                say(core, "Engine did not answer (--launch-api). See README (system requirements).");
            }
        }
        Err(e) => say(core, &format!("Failed to run the engine: {}", e)),
    }
}

// ---------------------------------------------------------------- reinstall core
fn job_reinstall(core: &SharedCore, net: &crate::net::Net) {
    if !busy_try_start(core, "Reinstall") { return; }
    let ok = (|| -> bool {
        if !crate::github::ensure_engine_force(core, net) { return false; }
        if !crate::mojang::download_game_files(core, net) { return false; }
        let jh = match crate::java::ensure_java(core, net) {
            Ok(j) => j, Err(e) => { say(core, &format!("Java: {}", e)); return false; }
        };
        let vjp = crate::mojang::version_json_path(core);
        crate::engine::run_prepare(core, net, &vjp, &jh)
    })();
    busy_end(core, !ok);
}

// ---------------------------------------------------------------- login
pub fn job_login(core: &SharedCore, net: &crate::net::Net, login: String, password: String, by_password: bool) {
    {
        let mut c = core.lock().unwrap();
        c.login_busy = true; c.login_status.clear();
    }
    let set = |core: &SharedCore, msg: &str, err: bool| {
        if let Ok(mut c) = core.lock() {
            c.login_busy = false; c.login_status = msg.to_string();
            if err { c.status = "Login failed".into(); } else { c.status = "Ready".into(); }
        }
    };
    let name = login.trim().to_string();
    if name.is_empty() || (by_password && password.is_empty()) {
        set(core, "Enter a name (and password if signing in by password)", true); return;
    }
    let acc = if by_password {
        say(core, &format!("Signing in to ely.by as '{}'...", name));
        match crate::ely::login_by_password(net, &name, &password) {
            Ok(a) => a,
            Err(e) => { set(core, &format!("Sign in failed: {}", e), true); return; }
        }
    } else {
        say(core, &format!("Looking up '{}' on ely.by...", name));
        match crate::ely::profile_by_name(net, &name) {
            Ok(a) => a,
            Err(e) => {
                say(core, &format!("{} — continuing with an offline UUID", e));
                crate::ely::offline_account(&name)
            }
        }
    };
    {
        let mut c = core.lock().unwrap();
        c.cfg.nickname = acc.name.clone();
        c.save_cfg();
        let sess = AppSession {
            mode: acc.mode.clone(), name: acc.name.clone(), uuid: acc.uuid.clone(),
            access_token: acc.access_token.clone(), skin_url: acc.skin_url.clone(),
            skin_model: acc.skin_model.clone(), logged: true,
        };
        c.session = Some(sess);
        c.save_session();
        c.login_status.clear(); c.login_busy = false;
        c.status = "Ready".into();
    }
    let (_mode, nm, _uuid) = {
        let c = core.lock().unwrap();
        let s = c.session.clone().unwrap_or_default();
        (s.mode, s.name, s.uuid)
    };
    say(core, &format!("Logged in as {}", nm));
    job_refresh_skin(core, net);
}

fn job_refresh_skin(core: &SharedCore, _net: &crate::net::Net) {
    let mut c = core.lock().unwrap();
    c.refresh_skin();
}

/// v5.1.4: one-click diagnostics for the whole skin pipeline — visible reasons
/// instead of "default skins and no idea why". Covers the local skin service,
/// the own profile, the engine patch state and ely.by reachability.
fn job_skin_check(core: &SharedCore, _net: &crate::net::Net) {
    if !busy_try_start(core, "Skin check") { return; }
    let _ = busy_end_result(core, || {
        say(core, "Skin check: running diagnostics...");
        let port = { core.lock().unwrap().skinsrv_port };
        if port == 0 {
            say(core, "FAIL: the local skin service is not running — restart the launcher.");
            return false;
        }
        let net = crate::net::Net::skin();
        let base = format!("http://127.0.0.1:{}", port);
        // 1) service reachable + discovery shape
        let mut ok_all = true;
        match net.http_get(&format!("{}/minecraft/client", base)) {
            Ok(b) => {
                let res = serde_json::from_slice::<serde_json::Value>(&b).ok();
                let ok = res.as_ref()
                    .map(|j| j.pointer("/discovery/session/endpoints/getByName/uri").is_some())
                    .unwrap_or(false);
                // v5.1.5: the profiles group is what makes the engine accept
                // our texture URLs and resolve other players
                let prof_ok = res.as_ref()
                    .map(|j| {
                        j.pointer("/discovery/profiles/endpoints/getByName/uri").is_some()
                        && j.pointer("/discovery/profiles/endpoints/getTexture/uri").is_some()
                        && j.pointer("/discovery/profiles/endpoints/getTexture/validUri").and_then(|v| v.as_bool()) == Some(true)
                    }).unwrap_or(false);
                if ok && prof_ok { say(core, "OK: skin service is up, discovery exposes session + profiles (getTexture validUri)"); }
                else if ok { say(core, "FAIL: discovery misses the profiles group (getTexture/validUri) — the engine will reject all skins"); ok_all = false; }
                else { say(core, "FAIL: skin service answered, but the discovery document is wrong"); ok_all = false; }
            }
            Err(e) => { say(core, &format!("FAIL: skin service unreachable on port {}: {}", port, e)); return false; }
        }
        // 2) own profile carries a skin? (+ privileges unlock)
        match net.http_get(&format!("{}/minecraft/profile", base)) {
            Ok(b) => {
                if crate::skinsrv::profile_has_skin(&b) {
                    say(core, "OK: your own profile resolves to a skin (ely.by or custom)");
                } else {
                    say(core, "WARN: your own profile has NO skin — the game will show the default Steve/Alex. Apply a skin on ely.by or in the launcher (Play page), then re-check.");
                    ok_all = false;
                }
                let priv_ok = serde_json::from_slice::<serde_json::Value>(&b).ok()
                    .map(|j| j.pointer("/privileges/multiplayerServer/enabled").and_then(|v| v.as_bool()) == Some(true))
                    .unwrap_or(false);
                if priv_ok {
                    say(core, "OK: profile grants multiplayer + realms (buttons will be enabled)");
                } else {
                    say(core, "FAIL: profile does not grant multiplayer privileges");
                    ok_all = false;
                }
            }
            Err(e) => { say(core, &format!("FAIL: /minecraft/profile: {}", e)); ok_all = false; }
        }
        // 2b) v5.3.2: local skin override — validate the png + report the model
        let (lskin, cfg_model) = { let c = core.lock().unwrap();
            (c.local_skin.clone(), c.cfg.skin_model.clone()) };
        if lskin.is_file() {
            match std::fs::read(&lskin) {
                Ok(b) => {
                    let (model, dim) = (
                        crate::util::skin_model_detect(&b),
                        image::ImageReader::new(std::io::Cursor::new(&b))
                            .with_guessed_format().ok()
                            .and_then(|r| r.decode().ok())
                            .map(|i| { let d = i.to_rgba8().dimensions(); format!("{}x{}", d.0, d.1) }),
                    );
                    match model {
                        Some(m) => say(core, &format!("OK: local skin override active ({} png, {} arms{})",
                            dim.as_deref().unwrap_or("?"), m,
                            if cfg_model.is_empty() { String::new() } else { format!(", forced by the Model selector to {}", cfg_model) })),
                        None => say(core, "WARN: local skin override is active, but the png layout is unusual — the arms model cannot be detected, profile will say 'standard'"),
                    }
                }
                Err(e) => { say(core, &format!("FAIL: local skin override is set but unreadable: {}", e)); ok_all = false; }
            }
        }
        // 3) engine client patch state + port
        let client_bin = { core.lock().unwrap().paths.client_bin.clone() };
        match std::fs::read(&client_bin) {
            Ok(d) => {
                let patched = crate::github::client_patched_bytes(&d);
                let emb = crate::engine_patch::current_embedded_port(&d);
                if patched {
                    say(core, &format!("OK: engine client is patched (embedded skin port {}, live {})",
                        emb.map(|p| p.to_string()).unwrap_or_else(|| "?".into()), port));
                    if emb != Some(port) {
                        say(core, "NOTE: the embedded port differs from the live one — it is rewritten automatically at launch.");
                    }
                } else {
                    say(core, "FAIL: the engine client is NOT patched — skins and the 100-player limit are inactive. The launcher repairs it on the next launch (or use Re-download).");
                    ok_all = false;
                }
            }
            Err(e) => { say(core, &format!("FAIL: cannot read the engine client: {}", e)); ok_all = false; }
        }
        // 4) ely.by reachable?
        match net.http_get("https://skinsystem.ely.by/skins/Steve") {
            Ok(b) if b.starts_with(&[0x89, b'P', b'N', b'G']) => {
                say(core, "OK: skinsystem.ely.by is reachable (skin fallback active)");
            }
            _ => {
                say(core, "WARN: skinsystem.ely.by is unreachable — skins will only work from cache until it is back");
                ok_all = false;
            }
        }
        say(core, if ok_all { "Skin check: everything is set. If skins still look default in game, restart the game so it re-fetches the profile." }
                        else { "Skin check: problems found — see the lines above." });
        ok_all
    });
}

fn busy_end_result(core: &SharedCore, f: impl FnOnce() -> bool) -> bool {
    let ok = f();
    busy_end(core, !ok);
    ok
}

/// Apply a skin without leaving the launcher: url / file / ely.by nickname.
/// The chosen PNG becomes data/skins/selected.png and is served to the game
/// through the local skin service, so it appears in game immediately.
fn job_apply_skin(core: &SharedCore, net: &crate::net::Net, mode: u8, value: &str) {
    let (dest, skins_dir) = {
        let c = core.lock().unwrap();
        (c.local_skin.clone(), c.paths.skins.clone())
    };
    crate::util::mkdir_p(&skins_dir);
    let mut bytes: Option<Vec<u8>> = None;
    let mut note = String::new();
    match mode {
        0 => match net.http_get(value) {
            Ok(b) => { bytes = Some(b); note = "from URL".into(); }
            Err(e) => say(core, &format!("Failed to download the skin: {}", e)),
        },
        1 => match std::fs::read(value) {
            Ok(b) => { bytes = Some(b); note = "from file".into(); }
            Err(e) => say(core, &format!("Failed to read the skin file: {}", e)),
        },
        _ => {
            say(core, &format!("Looking up the skin of '{}' on ely.by...", value));
            match crate::ely::profile_by_name(net, value) {
                Ok(acc) if !acc.skin_url.is_empty() => match net.http_get(&acc.skin_url) {
                    Ok(b) => { bytes = Some(b); note = format!("from ely.by ({})", value); }
                    Err(e) => say(core, &format!("Failed to download the skin from ely.by: {}", e)),
                },
                Ok(_) => say(core, &format!("Player '{}' has no skin on ely.by", value)),
                Err(e) => say(core, &format!("Player not found on ely.by: {}", e)),
            }
        }
    }
    let Some(raw) = bytes else { return };
    // validate as image (png or jpeg), convert to a proper 64x64 png layout stays as-is
    let img = match image::load_from_memory(&raw) {
        Ok(i) => i,
        Err(_) => { say(core, "The file is not a skin image (png/jpg)"); return; }
    };
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if !((w == 64 && (h == 64 || h == 32)) || (w == 128 && h == 128)) {
        say(core, &format!("Unusual skin size {}x{} — applied, but it may look different", w, h));
    }
    let png = image::DynamicImage::ImageRgba8(rgba);
    let mut out = std::io::Cursor::new(Vec::new());
    if png.write_to(&mut out, image::ImageFormat::Png).is_err() {
        say(core, "Failed to save the skin"); return;
    }
    if crate::util::write_file(&dest, out.get_ref()) {
        // v5.3.2: the engine takes the arm model from the profile metadata, so
        // the auto-detected model is what makes the applied png render right
        let model = crate::util::skin_model_detect(out.get_ref()).unwrap_or("standard");
        say(core, &format!("Skin applied {} ({} arms model) — it activates on the next game launch", note, model));
        let mut c = core.lock().unwrap();
        c.refresh_skin();
    }
}

// ---------------------------------------------------------------- 🎲 dice
/// v5.1.8: the dice button — one random item from the section, shown in a
/// banner at the top of the results with its own Install button.
fn job_random_pick(core: &SharedCore, net: &crate::net::Net, kind: CatalogKind) {
    {
        let c = core.lock().unwrap();
        if c.pages[kind.idx()].loading { return; } // a search is running
    }
    {
        let mut c = core.lock().unwrap();
        let pg = &mut c.pages[kind.idx()];
        pg.loading = true; pg.error.clear();
    }
    let res = crate::catalog::random_item(net, &kind);
    let label = match kind {
        CatalogKind::Packs => "resource pack", CatalogKind::Maps => "map",
        CatalogKind::Mods => "mod", CatalogKind::Shaders => "shader pack",
    };
    match res {
        Ok(item) => {
            let title = item.title.clone();
            {
                let mut c = core.lock().unwrap();
                let pg = &mut c.pages[kind.idx()];
                pg.loading = false;
                pg.random_pick = Some(item);
            }
            say(core, &format!("🎲 Random {}: '{}'", label, title));
        }
        Err(e) => {
            let mut c = core.lock().unwrap();
            let pg = &mut c.pages[kind.idx()];
            pg.loading = false;
            pg.error = e;
        }
    }
}

// ---------------------------------------------------------------- search
fn job_search(core: &SharedCore, net: &crate::net::Net, kind: CatalogKind) {
    let (req, req_id) = {
        let mut c = core.lock().unwrap();
        let pg = &mut c.pages[kind.idx()];
        pg.loading = true; pg.error.clear();
        pg.request_id += 1;
        pg.raw_offset = pg.offset; // v5.3.7: the raw fetch position for scroll
        (pg.clone(), pg.request_id)
    };
    let res = crate::catalog::search(net, &req);
    let mut c = core.lock().unwrap();
    let pg = &mut c.pages[kind.idx()];
    if pg.request_id != req_id { return; } // stale
    pg.loading = false;
    match res {
        Ok(mut p) => {
            pg.results = std::mem::take(&mut p.results);
            pg.total = p.total; pg.page_num = p.page_num; pg.pages = p.pages;
            pg.raw_offset = p.raw_offset; // v5.3.7: where the next scroll page starts
            pg.error.clear(); pg.searched_once = true;
            // queue icon fetches
            let urls: Vec<String> = pg.results.iter().filter(|i| !i.icon_url.is_empty())
                .map(|i| i.icon_url.clone()).collect();
            for u in urls {
                let cc = core.clone(); let nn = net.clone(); let uu = u.clone();
                std::thread::spawn(move || crate::ui_icons::fetch_icon(&cc, &nn, &uu));
            }
        }
        Err(e) => { pg.error = e; }
    }
}

// ---------------------------------------------------------------- detail page
/// v5.3.7: the Modrinth-style detail page — full project info fetched in a
/// job thread; cached so reopening the same project is instant.
fn job_detail(core: &SharedCore, net: &crate::net::Net, kind: CatalogKind, item: CatalogItem) {
    let key = format!("{}:{}", item.source, item.id);
    {
        let mut c = core.lock().unwrap();
        if let Some(d) = c.detail_cache.get(&key) {
            c.detail = Some((kind, item, DetailState::Loaded(Box::new(d.clone()))));
            return;
        }
        c.detail = Some((kind.clone(), item.clone(), DetailState::Loading));
    }
    match crate::catalog::project_detail(net, &kind, &item) {
        Ok(d) => {
            // queue icon + gallery fetches (shared ui_icons cache)
            let mut urls: Vec<String> = Vec::new();
            if !d.icon_url.is_empty() { urls.push(d.icon_url.clone()); }
            urls.extend(d.gallery.iter().take(8).cloned());
            let ok = d.clone();
            let mut c = core.lock().unwrap();
            c.detail_cache.insert(key, ok);
            if let Some((k, it, _)) = c.detail.as_mut() {
                if *k == kind && it.id == item.id {
                    c.detail = Some((kind, item, DetailState::Loaded(Box::new(d))));
                }
            }
            drop(c);
            for u in urls {
                let cc = core.clone(); let nn = net.clone(); let uu = u.clone();
                std::thread::spawn(move || crate::ui_icons::fetch_icon(&cc, &nn, &uu));
            }
        }
        Err(e) => {
            let mut c = core.lock().unwrap();
            if let Some((k, it, _)) = c.detail.as_ref() {
                if *k == kind && it.id == item.id {
                    c.detail = Some((kind, item, DetailState::Failed(e)));
                }
            }
        }
    }
}

/// v5.3.7: infinite scroll — fetch the NEXT page and APPEND. The fetch
/// position is raw_offset (raw rows fetched so far), because CurseForge map
/// pages are filtered client-side when chips are active. Results are
/// de-duplicated (live catalogs shift between requests).
fn job_search_more(core: &SharedCore, net: &crate::net::Net, kind: CatalogKind) {
    let (mut req, req_id, already) = {
        let mut c = core.lock().unwrap();
        let pg = &mut c.pages[kind.idx()];
        if pg.loading || !pg.searched_once { return; }
        if !pg.has_more() { return; }
        pg.loading = true;
        pg.request_id += 1;
        (pg.clone(), pg.request_id, pg.results.len())
    };
    req.offset = req.raw_offset;
    let res = crate::catalog::search(net, &req);
    let mut c = core.lock().unwrap();
    let pg = &mut c.pages[kind.idx()];
    if pg.request_id != req_id { return; } // a newer search/load started
    pg.loading = false;
    match res {
        Ok(mut p) => {
            let fresh = std::mem::take(&mut p.results);
            let fetched = fresh.len();
            let fetched_raw = if fetched == 0 && p.raw_offset > req.raw_offset {
                p.raw_offset - req.raw_offset
            } else { fetched };
            let mut added = 0usize;
            for it in fresh {
                let key = format!("{}:{}", it.source, it.id);
                if pg.results.iter().any(|x| format!("{}:{}", x.source, x.id) == key) { continue; }
                pg.results.push(it);
                added += 1;
            }
            pg.total = p.total;
            pg.pages = p.pages;
            pg.page_num = p.page_num;
            pg.raw_offset = req.raw_offset + fetched_raw.max(fetched);
            if added > 0 {
                pg.error.clear();
                let urls: Vec<String> = pg.results[already..].iter()
                    .filter(|i| !i.icon_url.is_empty()).map(|i| i.icon_url.clone()).collect();
                drop(c);
                for u in urls {
                    let cc = core.clone(); let nn = net.clone(); let uu = u.clone();
                    std::thread::spawn(move || crate::ui_icons::fetch_icon(&cc, &nn, &uu));
                }
            } else {
                // nothing new came back — stop re-triggering on the same scroll
                pg.raw_offset = pg.total as usize;
            }
        }
        Err(e) => { pg.error = e; pg.raw_offset = req.raw_offset + 20; }
    }
}

/// v5.3.7: install one specific release file from the detail page.
fn job_install_version(core: &SharedCore, net: &crate::net::Net, kind: CatalogKind,
                       version: crate::catalog::DetailVersion, title: String) {
    set_progress(core, Some((0.0_f32, format!("downloading {}", version.filename))));
    // the progress closure must be 'static — carry an owned Arc into it
    let core2 = core.clone();
    let prog = move |p: f64, label: &str| {
        set_progress(&core2, Some((p as f32, format!("downloading {}", label))));
    };
    let err = crate::catalog::install_file(core, net, &kind, &version, &title, &prog);
    set_progress(core, None);
    if !err.is_empty() { say(core, &format!("Install failed: {}", err)); }
}

// ---------------------------------------------------------------- install
fn job_install(core: &SharedCore, net: &crate::net::Net, kind: CatalogKind, item: CatalogItem) {
    let key = format!("{}:{}", item.source, item.id);
    {
        let c = core.lock().unwrap();
        let pg = &c.pages[kind.idx()];
        if pg.results.iter().any(|i| i.source == item.source && i.id == item.id && i.install_state == 1) { return; }
    }
    set_item_state(core, &kind, &key, 1, 0.0, "looking up versions");
    let core2 = core.clone(); let kind2 = kind.clone(); let key2 = key.clone();
    let prog = move |p: f64, label: &str| {
        set_item_state(&core2, &kind2, &key2, 1, p as f32, &format!("downloading {}", label));
    };
    let err = crate::catalog::do_install(core, net, kind.clone(), &item, &prog);
    if err.is_empty() {
        // v5.1.5: mark the item DONE — previously the row kept showing
        // "downloading …" forever even after a successful install.
        set_item_state(core, &kind, &key, 2, 1.0, "installed");
        return;
    }
    set_item_state(core, &kind, &key, 3, 0.0, &err);
    say(core, &format!("Install failed: {}", err));
}

/// Manual content install from a local file (Mods / Maps / Resource packs /
/// Shaders tabs — drag&drop or the built-in file picker).
fn job_install_local(core: &SharedCore, net: &crate::net::Net, path: std::path::PathBuf) {
    say(core, &format!("Installing {}...", path.display()));
    let prog = |_p: f64, _l: &str| {};
    match crate::catalog::install_local(core, net, &path, &prog) {
        Ok(msg) => say(core, &msg),
        Err(e) => say(core, &format!("Install failed: {}", e)),
    }
}

// ---------------------------------------------------------------- play
pub fn job_play(core: &SharedCore, net: &crate::net::Net,
                force_prepare: bool, no_run: bool, name: String, server: String) {
    if !busy_try_start(core, "Prepare") { return; }
    let ok = (|| -> bool {
        {
            let mut c = core.lock().unwrap();
            if !name.trim().is_empty() { c.cfg.nickname = name.trim().to_string(); }
            if !server.trim().is_empty() { c.cfg.server = server.trim().to_string(); }
            c.save_cfg();
        }
        // v5.2.0 (этап 1 миграции на Java): Java-клиент MC 26.3 + Fabric Loader + HorizonCore.
        // Обходят весь путь Rust-движка (engine download/prepare) — файлы игры те же.
        // v5.3.0: старые версии (≠ 26.3) всегда через Java-путь — движок поддерживает только 26.3.
        let ver_now = selected_version(core);
        let java_mode = { core.lock().unwrap().cfg.java_client } || ver_now != MC_VERSION;
        if java_mode {
            return crate::java_launch::play_java(core, net, no_run);
        }
        // engine binaries: download from GitHub when missing/corrupted
        if !crate::github::ensure_engine(core, net) { return false; }
        {
            let mut c = core.lock().unwrap();
            let pb = c.paths.prepare_bin.clone();
            if !pb.is_file() { c.say("Missing engine file: engine/prepare"); return false; }
        }
        {
            let c = core.lock().unwrap();
            crate::util::make_executable(&c.paths.client_bin);
            crate::util::make_executable(&c.paths.prepare_bin);
        }
        let prepared = {
            let c = core.lock().unwrap();
            (c.paths.prepared.clone(), c.paths.base.clone())
        };
        let ready = crate::engine::resources_ready(core, &prepared.0, &prepared.1);
        if !force_prepare && ready {
            say(core, "Game files are already in place.");
        } else {
            if !crate::mojang::download_game_files(core, net) { return false; }
            let jh = match crate::java::ensure_java(core, net) {
                Ok(j) => j, Err(e) => { say(core, &format!("Java: {}", e)); return false; }
            };
            say(core, &format!("Java {}: {}", JAVA_MAJOR, jh.display()));
            let vjp = crate::mojang::version_json_path(core);
            if !crate::engine::run_prepare(core, net, &vjp, &jh) { return false; }
        }
        if no_run {
            say(core, "Preparation finished; the game was not started (--no-run).");
            return true;
        }
        let sess = crate::session::build_session(core, net);
        set_progress(core, None);
        say(core, "Launching the game...");
        crate::engine::launch_horizon_client(core, &sess)
    })();
    busy_end(core, !ok);
}

// quick self-test (headless)
pub fn selftest(core: &SharedCore, net: &crate::net::Net, full: bool) -> i32 {
    {
        let mut c = core.lock().unwrap();
        c.say("launcher21 selftest");
        let dd = c.paths.data.display().to_string();
        c.say(&format!("data: {}", dd));
    }
    // engine
    {
        if !crate::github::ensure_engine(core, net) { say(core, "FAIL: engine download"); return 1; }
        let mut c = core.lock().unwrap();
        if !c.paths.client_bin.is_file() { c.say("FAIL: engine/client not found"); return 1; }
        if !c.paths.prepare_bin.is_file() { c.say("FAIL: engine/prepare not found"); return 1; }
        let parity = c.paths.bin_dir.join("mods/horizon/src/test/java/dev/horizonlab/parity/VanillaHeightmapOracle.java");
        if !parity.is_file() { c.say("FAIL: engine/mods parity sources missing"); return 1; }
        if !c.paths.bin_dir.join("exporters/manifest.json").is_file() { c.say("FAIL: engine/exporters bundle missing"); return 1; }
        c.say("OK: engine layout complete (client, prepare, mods/, exporters/)");
    }
    // net
    match net.http_get("https://api.modrinth.com/v2/tag/category") {
        Ok(_) => say(core, "OK: network (api.modrinth.com)"),
        Err(e) => say(core, &format!("FAIL: network: {}", e)),
    }
    match crate::catalog::horizon_catalog(net) {
        Ok(list) => say(core, &format!("OK: playhorizon.dev/mods catalog ({} entries)", list.len())),
        Err(e) => say(core, &format!("WARN: playhorizon.dev catalog: {}", e)),
    }
    // ely.by profile lookup (nickname auth path)
    match crate::ely::profile_by_name(net, "Steve") {
        Ok(acc) => say(core, &format!("OK: ely.by profile '{}', uuid {}", acc.name, acc.uuid)),
        Err(e) => say(core, &format!("WARN: ely.by lookup: {}", e)),
    }
    // ely.by session (from saved login or offline fallback)
    let sess = crate::session::build_session(core, net);
    say(core, &format!("OK: session {} ({})", sess.name, if sess.on_ely { "ely.by" } else { "offline" }));
    if full {
        if !busy_try_start(core, "selftest") { return 1; }
        let ok = (|| -> bool {
            if !crate::mojang::download_game_files(core, net) { return false; }
            let jh = match crate::java::ensure_java(core, net) {
                Ok(j) => j, Err(e) => { say(core, &format!("Java: {}", e)); return false; }
            };
            let vjp = crate::mojang::version_json_path(core);
            if !crate::engine::run_prepare(core, net, &vjp, &jh) { return false; }
            true
        })();
        busy_end(core, !ok);
        if !ok { return 1; }
        let (prepared, base) = {
            let c = core.lock().unwrap();
            (c.paths.prepared.clone(), c.paths.base.clone())
        };
        let r = crate::engine::resources_ready(core, &prepared, &base);
        say(core, if r { "OK: prepare --check passed" } else { "FAIL: prepare --check" });
        if !r { return 1; }
    }
    say(core, "SELFTEST PASSED");
    0
}