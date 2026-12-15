// ui.rs — launcher21 GUI v5.1.1: English UI, headings only, creeper logo,
// 7 sidebar pages (Home / Play / Mods / Resource Packs / Maps / Shaders / Settings),
// redesigned sign-in gate, stable keyboard focus, medium player avatar.
// UI reads a snapshot of state each frame and queues actions; actions run without holding locks.
use crate::core::*;
use crate::net::Net;
use crate::core::SharedCore;
use egui::{Color32, RichText, Vec2};

const MC_FONT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/assets/minecraft_rus.ttf"));
const ICON_PLAY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/assets/block_play.png"));
const ICON_PACKS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/assets/block_packs.png"));
const ICON_MAPS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/assets/block_maps.png"));
const ICON_SETTINGS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/assets/block_settings.png"));
const ICON_HOME: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/assets/block_home.png"));
const ICON_FOLDER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/assets/block_folder.png"));
const ICON_MODS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/assets/block_mods.png"));
const ICON_SHADERS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/assets/block_shaders.png"));
const ICON_CREEPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/assets/creeper.png"));
const BANNER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/assets/banner.png"));

const COL_BG: Color32 = Color32::from_rgb(24, 26, 30);
const COL_PANEL: Color32 = Color32::from_rgb(31, 34, 40);
const COL_CARD: Color32 = Color32::from_rgb(40, 44, 52);
const COL_ACCENT: Color32 = Color32::from_rgb(76, 175, 80);
const COL_ACCENT_DARK: Color32 = Color32::from_rgb(60, 133, 39);
const COL_TEXT_DIM: Color32 = Color32::from_rgb(160, 166, 175);
const COL_ERR: Color32 = Color32::from_rgb(230, 120, 110);

// Category chips (extended search) — v5.3.7: REAL slugs from the live APIs.
// Maps: the 7 top-level CurseForge classId-17 categories (the old list
// invented slugs CurseForge never had — most chips matched nothing).
// Packs/Shaders: Modrinth /v2/tag/category, project_type resourcepack/shader.
// Mods: the entry types the playhorizon.dev page prints.
const CATS_MAPS: &[&str] = &["adventure", "creation", "game-map", "parkour",
    "puzzle", "survival", "modded-world"];
const CATS_PACKS: &[&str] = &["8x-", "16x", "32x", "48x", "64x", "128x", "256x", "512x+",
    "audio", "blocks", "combat", "core-shaders", "cursed", "decoration", "entities",
    "environment", "equipment", "fonts", "gui", "items", "locale", "modded",
    "models", "realistic", "simplistic", "themed", "tweaks", "utility", "vanilla-like"];
const CATS_SHADERS: &[&str] = &["atmosphere", "bloom", "cartoon", "colored-lighting",
    "cursed", "fantasy", "foliage", "high", "low", "medium", "path-tracing", "pbr",
    "potato", "realistic", "reflections", "screenshot", "semi-realistic", "shadows",
    "vanilla-like"];
const CATS_MODS: &[&str] = &["Mod", "Native mod"];

// ---------------------------------------------------------------- snapshot
pub struct Snap {
    pub progress: Option<(f32, String)>,
    pub busy: bool, pub game_running: bool, pub game_exit: String,
    pub cfg: crate::config::Config,
    pub log_tail: Vec<String>,
    pub skin: Option<(Vec<u8>, usize, usize)>,
    pub skin_full: Option<(Vec<u8>, usize, usize)>, // v5.3.2: whole skin for the preview
    pub skin_for: String,
    pub pages: [CatalogPage; 4],
    pub icon_pixels: std::collections::HashMap<String, (Vec<u8>, [usize; 2])>,
    pub icon_failed: std::collections::HashSet<String>,
    pub data_dir: std::path::PathBuf,
    pub session: Option<AppSession>,
    pub login_status: String,
    pub login_busy: bool,
    pub engine_files_ok: bool,
    pub local_skin: bool,
    pub detail: Option<(CatalogKind, CatalogItem, crate::core::DetailState)>, // v5.3.7
}

pub fn snapshot(core: &SharedCore) -> Snap {
    let c = core.lock().unwrap();
    Snap {
        progress: c.progress.clone(),
        busy: c.busy, game_running: c.game_running, game_exit: c.game_exit.clone(),
        cfg: c.cfg.clone(),
        log_tail: c.log_tail(200),
        skin: c.skin_rgba.clone(), skin_full: c.skin_full_rgba.clone(), skin_for: c.skin_for.clone(),
        pages: [c.pages[0].clone(), c.pages[1].clone(), c.pages[2].clone(), c.pages[3].clone()],
        icon_pixels: c.icon_pixels.clone(), icon_failed: c.icon_failed.clone(),
        data_dir: c.paths.data.clone(),
        session: c.session.clone(),
        login_status: c.login_status.clone(),
        login_busy: c.login_busy,
        engine_files_ok: c.paths.client_bin.is_file() && c.paths.prepare_bin.is_file(),
        local_skin: c.local_skin.is_file(),
        detail: c.detail.clone(),
    }
}

#[derive(Clone)]
enum SkinSource { Url(String), Path(String), ElyNick(String) }

/// v5.3.2: FilePicker kind sentinel for the skin Browse button (catalog tabs
/// use 0..3; picking a png for the skin must NOT trigger InstallLocal).
const SKIN_PICK: usize = 7;

#[derive(Clone)]
enum Action {
    Play { force: bool },
    KillGame,
    Search { kind: CatalogKind, query: String, sort: String, cats: Vec<String>, reset_page: bool },
    PageSearch { kind: CatalogKind },
    ToggleCat { kind: CatalogKind, cat: String, query: String, sort: String },
    Install { kind: CatalogKind, item: CatalogItem },
    InstallLocal(std::path::PathBuf),
    PickFile { kind: usize },
    SetPage(usize),
    SetWindow { w: u32, h: u32, fs: bool, mem: u32 },
    SetJavaHome(String),
    SetJavaClient(bool),
    OpenPath(std::path::PathBuf),
    OpenUrl(String),
    LoginNick(String),
    LoginPw(String, String),
    Logout,
    ApplySkin(SkinSource),
    ClearSkin,
    SkinCheck,
    SetSkinModel(String), // v5.3.2: "" = auto-detect from the png, "standard", "slim"
    Reinstall,
    Probe,
    Dice(CatalogKind),      // 🎲 dice — random item from the section (v5.1.8)
    ClearDice(CatalogKind), // hide the dice banner
    // v5.3.7: Modrinth-style detail pages + infinite scroll
    OpenDetail { kind: CatalogKind, item: CatalogItem },
    CloseDetail,
    LoadMore(CatalogKind),
    InstallVersion { kind: CatalogKind, version: crate::catalog::DetailVersion, title: String },
}

// ---------------------------------------------------------------- app
/// Built-in file picker (zero native dependencies, works on Windows and Linux).
struct FilePicker {
    kind: usize,          // catalog tab index the pick is for
    dir: std::path::PathBuf,
    entries: Vec<(String, bool)>, // (name, is_dir)
    filter: &'static [&'static str],
    selected: Option<std::path::PathBuf>,
}

impl FilePicker {
    const FILTER_ALL: &[&str] = &["zip", "hmod", "hshader", "jar"];
    const FILTER_PNG: &[&str] = &["png"]; // v5.3.2: skin picker

    fn new(kind: usize) -> Self {
        let dir = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| std::path::PathBuf::from("/"));
        // kind 7 = the Skin panel's "Browse..." — only png files make sense there
        let filter = if kind == SKIN_PICK { FilePicker::FILTER_PNG } else { FilePicker::FILTER_ALL };
        let mut p = FilePicker { kind, dir, entries: vec![], filter, selected: None };
        p.rescan();
        p
    }

    fn rescan(&mut self) {
        let mut dirs: Vec<String> = vec![];
        let mut files: Vec<String> = vec![];
        let rd = std::fs::read_dir(&self.dir);
        if let Ok(rd) = rd {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') { continue; }
                let is_dir = e.path().is_dir();
                if is_dir { dirs.push(name); }
                else {
                    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
                    if self.filter.is_empty() || self.filter.contains(&ext.as_str()) { files.push(name); }
                }
            }
        }
        dirs.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
        files.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
        self.entries = dirs.into_iter().map(|d| (d, true)).collect();
        self.entries.extend(files.into_iter().map(|f| (f, false)));
    }

    /// root entries when the current dir is not listable (e.g. Windows drives)
    fn is_root_like(&self) -> bool { std::fs::read_dir(&self.dir).is_err() }
}

pub struct App {
    pub core: SharedCore,
    pub net: Net,
    pub echo: bool,
    pub page: usize, // 0 home, 1 play, 2 mods, 3 packs, 4 maps, 5 shaders, 6 settings
    pub centered: bool,
    pub center_tries: u32,
    pub tex: std::collections::HashMap<&'static str, egui::TextureHandle>,
    pub auth_login: String,
    pub auth_password: String,
    pub skin_url_field: String,
    pub skin_path_field: String,
    pub skin_nick_field: String,
    // content tabs: catalog mode (false = manual file install, the default)
    pub cat_mode: [bool; 4],
    pub local_path: [String; 4],
    pub picker: Option<FilePicker>,
    // v5.3.7: the tab currently showing a detail page (None = the list)
    pub detail_open: Option<CatalogKind>,
}

/// start_page: for tests and power users (launcher21 --page 3)
pub fn page_from_args(args: &[String]) -> Option<usize> {
    args.iter().position(|a| a == "--page")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse::<usize>().ok())
}

fn load_tex(ctx: &egui::Context, name: &'static str, bytes: &[u8],
            map: &mut std::collections::HashMap<&'static str, egui::TextureHandle>) {
    if let Ok(img) = image::load_from_memory(bytes) {
        let rgba = img.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        let tex = ctx.load_texture(name,
            egui::ColorImage::from_rgba_unmultiplied(size, &rgba),
            egui::TextureOptions::NEAREST);
        map.insert(name, tex);
    }
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, core: SharedCore, net: Net, echo: bool) -> Self {
        let start_page = page_from_args(&std::env::args().collect::<Vec<String>>()).unwrap_or(0);
        let ctx = &cc.egui_ctx;
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("minecraft".into(),
            egui::FontData::from_static(MC_FONT).into());
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            if let Some(list) = fonts.families.get_mut(&family) {
                list.insert(0, "minecraft".into());
            }
        }
        ctx.set_fonts(fonts);
        ctx.style_mut(|st| {
            st.visuals = egui::Visuals::dark();
            st.visuals.dark_mode = true;
            st.visuals.panel_fill = COL_PANEL;
            st.visuals.window_fill = COL_BG;
            st.visuals.extreme_bg_color = COL_BG;
            st.visuals.faint_bg_color = COL_CARD;
            st.visuals.widgets.noninteractive.bg_fill = COL_CARD;
            st.visuals.widgets.inactive.bg_fill = COL_CARD;
            st.visuals.widgets.hovered.bg_fill = Color32::from_rgb(52, 58, 68);
            st.visuals.widgets.active.bg_fill = COL_ACCENT_DARK;
            st.visuals.selection.bg_fill = COL_ACCENT_DARK;
            st.visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, Color32::from_rgb(230, 233, 238));
            st.visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, Color32::from_rgb(230, 233, 238));
            st.spacing.item_spacing = Vec2::new(8.0_f32, 6.0_f32);
            st.spacing.button_padding = Vec2::new(10.0_f32, 5.0_f32);
            st.text_styles = [
                (egui::TextStyle::Heading, egui::FontId::proportional(22.0_f32)),
                (egui::TextStyle::Body, egui::FontId::proportional(16.0_f32)),
                (egui::TextStyle::Button, egui::FontId::proportional(16.0_f32)),
                (egui::TextStyle::Small, egui::FontId::proportional(13.0_f32)),
                (egui::TextStyle::Monospace, egui::FontId::monospace(14.0_f32)),
            ].into_iter().collect();
        });
        {
            let c = core.lock().unwrap();
            c.paths.create_dirs();
        }
        let mut tex = std::collections::HashMap::new();
        load_tex(ctx, "play", ICON_PLAY, &mut tex);
        load_tex(ctx, "packs", ICON_PACKS, &mut tex);
        load_tex(ctx, "maps", ICON_MAPS, &mut tex);
        load_tex(ctx, "settings", ICON_SETTINGS, &mut tex);
        load_tex(ctx, "home", ICON_HOME, &mut tex);
        load_tex(ctx, "folder", ICON_FOLDER, &mut tex);
        load_tex(ctx, "mods", ICON_MODS, &mut tex);
        load_tex(ctx, "shaders", ICON_SHADERS, &mut tex);
        load_tex(ctx, "creeper", ICON_CREEPER, &mut tex);
        load_tex(ctx, "banner", BANNER, &mut tex);
        {
            let c = core.lock().unwrap();
            if c.session.is_some() {
                drop(c);
                run_job(core.clone(), net.clone(), echo, Job::Probe);
                run_job(core.clone(), net.clone(), echo, Job::RefreshSkin);
            }
        }
        App { core, net, echo, page: start_page, centered: false, center_tries: 0, tex,
            auth_login: String::new(), auth_password: String::new(),
            skin_url_field: String::new(), skin_path_field: String::new(), skin_nick_field: String::new(),
            cat_mode: [false; 4], local_path: [String::new(), String::new(), String::new(), String::new()],
            picker: None, detail_open: None }
    }

    fn ensure_centered(&mut self, ctx: &egui::Context) {
        if self.centered { return; }
        if let Some(cmd) = egui::ViewportCommand::center_on_screen(ctx) {
            ctx.send_viewport_cmd(cmd);
            self.centered = true;
        } else if self.center_tries < 60 {
            self.center_tries += 1; // wait until monitor info arrives
        } else {
            self.centered = true;
        }
    }

    /// v5.3.2: the whole active skin, pixel-perfect upscaled, in the Skin panel.
    /// Keeps the texture aspect (64x64 -> 96x96, 64x32 -> 96x48). Same texture
    /// upload pattern as draw_avatar (per-frame load_texture; egui dedupes).
    fn draw_skin_preview(&mut self, ui: &mut egui::Ui, s: &Snap, height: f32) {
        if let Some((rgba, w, h)) = &s.skin_full {
            if *w > 0 && *h > 0 {
                let tex = ui.ctx().load_texture("skin_preview",
                    egui::ColorImage::from_rgba_unmultiplied([*w, *h], rgba),
                    egui::TextureOptions::NEAREST);
                let scale = height / *h as f32;
                let size = Vec2::new((*w as f32 * scale).max(1.0), height);
                ui.add(egui::Image::new(&tex).fit_to_exact_size(size));
                return;
            }
        }
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(height), egui::Sense::hover());
        ui.painter().rect_filled(rect, 4.0_f32, COL_CARD);
        if let Some(t) = self.tex.get("creeper") {
            ui.painter().image(t.id(), rect,
                egui::Rect::from_min_max(egui::pos2(0.0_f32, 0.0_f32), egui::pos2(1.0_f32, 1.0_f32)),
                COL_TEXT_DIM.linear_multiply(0.8_f32));
        }
    }

    fn draw_avatar(&mut self, ui: &mut egui::Ui, s: &Snap, px: f32) {
        if let Some((rgba, w, h)) = &s.skin {
            if *w > 0 && *h > 0 {
                let tex = ui.ctx().load_texture("skin_avatar",
                    egui::ColorImage::from_rgba_unmultiplied([*w, *h], rgba),
                    egui::TextureOptions::NEAREST);
                // fit_to_exact_size (not max_size): the 8x8 head crop must be
                // UPSCALED to the requested size, otherwise it stays tiny
                ui.add(egui::Image::new(&tex).fit_to_exact_size(Vec2::splat(px)));
                return;
            }
        }
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(px), egui::Sense::hover());
        ui.painter().rect_filled(rect, 4.0_f32, COL_CARD);
        if let Some(t) = self.tex.get("creeper") {
            ui.painter().image(t.id(), rect,
                egui::Rect::from_min_max(egui::pos2(0.0_f32, 0.0_f32), egui::pos2(1.0_f32, 1.0_f32)),
                COL_TEXT_DIM.linear_multiply(0.8_f32));
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ensure_centered(ctx);
        let s = snapshot(&self.core);
        let mut actions: Vec<Action> = Vec::new();

        if s.session.is_none() {
            // ---------------- sign-in gate
            egui::CentralPanel::default().frame(egui::Frame::default().fill(COL_BG)).show(ctx, |ui| {
                self.ui_auth(ui, &s, &mut actions);
            });
            for a in actions { self.run_action(a); }
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            return;
        }

        // ---------------- top bar: logo, name, version, PLAY
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(4.0_f32);
            ui.horizontal(|ui| {
                ui.add_space(6.0_f32);
                if let Some(t) = self.tex.get("creeper") {
                    ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(28.0_f32)));
                }
                ui.heading(RichText::new("Launcher21").color(COL_ACCENT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new("26.3").small().color(COL_TEXT_DIM));
                    if s.game_running {
                        if ui.add(egui::Button::new(RichText::new("STOP").strong().size(15.0_f32))
                            .fill(Color32::from_rgb(150, 60, 60))
                            .min_size(Vec2::new(84.0_f32, 34.0_f32))).clicked() {
                            actions.push(Action::KillGame);
                        }
                    } else if ui.add_enabled(!s.busy, egui::Button::new(RichText::new("PLAY").strong().size(17.0_f32))
                        .fill(COL_ACCENT_DARK).min_size(Vec2::new(110.0_f32, 34.0_f32))).clicked() {
                        actions.push(Action::Play { force: false });
                    }
                });
            });
            ui.add_space(4.0_f32);
        });

        if let Some((p, label)) = &s.progress {
            egui::TopBottomPanel::top("progress").show(ctx, |ui| {
                ui.add_space(4.0_f32);
                ui.add(egui::ProgressBar::new(p.clamp(0.0_f32, 1.0_f32)).text(label.clone()));
                ui.add_space(4.0_f32);
            });
        }

        // ---------------- sidebar
        let nav: [(usize, &str, &str); 7] = [
            (0, "home", "Home"),
            (1, "play", "Play"),
            (2, "mods", "Mods"),
            (3, "packs", "Resource Packs"),
            (4, "maps", "Maps"),
            (5, "shaders", "Shaders"),
            (6, "settings", "Settings"),
        ];
        egui::SidePanel::left("nav").exact_width(210.0_f32).show(ctx, |ui| {
            ui.add_space(12.0_f32);
            for (idx, icon, label) in nav {
                let sel = self.page == idx;
                let txt = RichText::new(label).size(16.0_f32).strong();
                let icon_img = self.tex.get(icon).map(|t| egui::Image::new(t).max_size(Vec2::splat(24.0_f32)));
                let resp = ui.add_sized([ui.available_width() - 16.0_f32, 34.0_f32],
                    |ui: &mut egui::Ui| {
                        ui.horizontal(|ui| {
                            if let Some(img) = icon_img { ui.add(img.clone()); }
                            ui.add_space(2.0_f32);
                            ui.selectable_label(sel, txt.clone())
                        }).inner
                    });
                if resp.clicked() { self.page = idx; }
            }
            // player card pinned to the bottom: big avatar + nickname + switch
            let rest = ui.available_rect_before_wrap();
            let card_rect = egui::Rect::from_min_max(
                egui::pos2(rest.left() + 8.0_f32, rest.bottom() - 164.0_f32),
                egui::pos2(rest.right() - 8.0_f32, rest.bottom() - 52.0_f32));
            let mut card_ui = ui.new_child(egui::UiBuilder::new()
                .max_rect(card_rect)
                .layout(egui::Layout::top_down(egui::Align::LEFT)));
            card_ui.horizontal(|ui| {
                self.draw_avatar(ui, &s, 48.0_f32);
                ui.vertical(|ui| {
                    ui.add_space(6.0_f32);
                    ui.label(RichText::new(&s.cfg.nickname).strong().size(16.0_f32));
                });
            });
            card_ui.add_space(6.0_f32);
            if card_ui.add_sized([card_ui.available_width(), 24.0_f32],
                egui::Button::new(RichText::new("Switch account").size(12.0_f32))).clicked() {
                actions.push(Action::Logout);
            }
        });

        // ---------------- central page
        egui::CentralPanel::default().frame(egui::Frame::default().fill(COL_BG)).show(ctx, |ui| {
            match self.page {
                0 => self.ui_home(ui, &s, &mut actions),
                1 => self.ui_play(ui, &s, &mut actions),
                2 => self.ui_catalog(ui, &s, &mut actions, CatalogKind::Mods),
                3 => self.ui_catalog(ui, &s, &mut actions, CatalogKind::Packs),
                4 => self.ui_catalog(ui, &s, &mut actions, CatalogKind::Maps),
                5 => self.ui_catalog(ui, &s, &mut actions, CatalogKind::Shaders),
                _ => self.ui_settings(ui, &s, &mut actions),
            }
        });

        // ---------------- file picker window (built-in, zero native deps)
        let mut picked: Option<(usize, std::path::PathBuf)> = None;
        if self.picker.is_some() {
            self.ui_file_picker(ctx, &mut picked);
        }
        if let Some((kind, path)) = picked {
            if kind == SKIN_PICK {
                // v5.3.2: a png chosen for the skin — apply it, don't install
                self.skin_path_field = path.to_string_lossy().into_owned();
                actions.push(Action::ApplySkin(SkinSource::Path(self.skin_path_field.clone())));
            } else {
                self.local_path[kind] = path.to_string_lossy().into_owned();
                actions.push(Action::InstallLocal(path));
            }
        }

        // ---------------- run queued actions (no locks held here)
        for a in actions { self.run_action(a); }

        if s.busy || s.game_running {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(400));
        }
    }
}

impl App {
    fn run_action(&mut self, a: Action) {
        match a {
            Action::Play { force } => run_job(self.core.clone(), self.net.clone(), self.echo,
                    Job::Play { force_prepare: force, no_run: false, name: String::new(), server: String::new() }),
            Action::KillGame => {
                if let Ok(mut c) = self.core.lock() {
                    if let Some(ch) = c.game_child.as_mut() { let _ = ch.kill(); }
                }
            }
            Action::Search { kind, query, sort, cats, reset_page } => {
                if let Ok(mut c) = self.core.lock() {
                    let pg = &mut c.pages[kind.idx()];
                    pg.query = query; pg.sort = sort; pg.categories = cats;
                    if reset_page { pg.offset = 0; }
                    pg.request_id = 0;
                    pg.searched_once = false;
                    pg.random_pick = None;
                    pg.results.clear();
                    pg.error.clear();
                }
                run_job(self.core.clone(), self.net.clone(), self.echo, Job::Search(kind));
            }
            Action::PageSearch { kind } => run_job(self.core.clone(), self.net.clone(), self.echo, Job::Search(kind)),
            Action::ToggleCat { kind, cat, query, sort } => {
                if let Ok(mut c) = self.core.lock() {
                    let pg = &mut c.pages[kind.idx()];
                    pg.query = query; pg.sort = sort;
                    if let Some(pos) = pg.categories.iter().position(|x| x == &cat) {
                        pg.categories.remove(pos);
                    } else {
                        pg.categories.push(cat);
                    }
                    pg.offset = 0; pg.request_id = 0;
                    pg.searched_once = false;
                    pg.results.clear();
                    pg.error.clear();
                }
                run_job(self.core.clone(), self.net.clone(), self.echo, Job::Search(kind));
            }
            Action::Install { kind, item } => run_job(self.core.clone(), self.net.clone(), self.echo, Job::Install(kind, item)),
            Action::InstallLocal(p) => run_job(self.core.clone(), self.net.clone(), self.echo, Job::InstallLocal(p)),
            Action::PickFile { kind } => self.picker = Some(FilePicker::new(kind)),
            Action::SetPage(p) => self.page = p,
            Action::SetWindow { w, h, fs, mem } => {
                if let Ok(mut c) = self.core.lock() {
                    c.cfg.width = w; c.cfg.height = h; c.cfg.fullscreen = fs; c.cfg.memory_mb = mem; c.save_cfg();
                }
            }
            Action::SetJavaHome(v) => { if let Ok(mut c) = self.core.lock() { c.cfg.java_home_override = v; c.save_cfg(); } }
            Action::SetJavaClient(v) => { if let Ok(mut c) = self.core.lock() { c.cfg.java_client = v; c.save_cfg(); } }
            Action::OpenPath(p) => {
                crate::util::mkdir_p(&p);
                crate::util::open_in_browser_or_folder(&p.to_string_lossy());
            }
            Action::OpenUrl(u) => crate::util::open_in_browser_or_folder(&u),
            Action::LoginNick(l) => run_job(self.core.clone(), self.net.clone(), self.echo,
                Job::Login { login: l, password: String::new(), by_password: false }),
            Action::LoginPw(l, p) => run_job(self.core.clone(), self.net.clone(), self.echo,
                Job::Login { login: l, password: p, by_password: true }),
            Action::Logout => {
                if let Ok(mut c) = self.core.lock() {
                    c.session = None;
                    c.save_session();
                    c.skin_rgba = None;
                    c.status = "Ready".into();
                    let _ = std::fs::remove_file(&c.paths.skins.join("player.png"));
                }
                self.page = 0;
            }
            Action::ApplySkin(src) => {
                let (mode, v) = match src {
                    SkinSource::Url(u) => (0u8, u),
                    SkinSource::Path(p) => (1u8, p),
                    SkinSource::ElyNick(n) => (2u8, n),
                };
                run_job(self.core.clone(), self.net.clone(), self.echo, Job::ApplySkin { mode, value: v });
            }
            Action::ClearSkin => {
                if let Ok(mut c) = self.core.lock() {
                    let _ = std::fs::remove_file(&c.local_skin);
                    c.refresh_skin();
                }
            }
            Action::SkinCheck => run_job(self.core.clone(), self.net.clone(), self.echo, Job::SkinCheck),
            Action::SetSkinModel(v) => {
                if let Ok(mut c) = self.core.lock() {
                    c.cfg.skin_model = v.clone(); c.save_cfg();
                    let msg = if v.is_empty() { "Skin arms model: auto-detect from the png (next game launch)".to_string() }
                              else { format!("Skin arms model: {} (next game launch)", v) };
                    c.say(&msg);
                }
            }
            Action::Dice(kind) => run_job(self.core.clone(), self.net.clone(), self.echo, Job::RandomPick(kind)),
            Action::ClearDice(kind) => { if let Ok(mut c) = self.core.lock() { c.pages[kind.idx()].random_pick = None; } }
            Action::OpenDetail { kind, item } => {
                self.detail_open = Some(kind.clone());
                if let Ok(mut c) = self.core.lock() {
                    c.detail = Some((kind.clone(), item.clone(), crate::core::DetailState::Loading));
                }
                run_job(self.core.clone(), self.net.clone(), self.echo, Job::Detail(kind, item));
            }
            Action::CloseDetail => {
                self.detail_open = None;
                if let Ok(mut c) = self.core.lock() { c.detail = None; }
            }
            Action::LoadMore(kind) => {
                // set loading synchronously: the UI may push several sentinel
                // hits before the background thread even starts
                let mut skip = false;
                if let Ok(mut c) = self.core.lock() {
                    let pg = &mut c.pages[kind.idx()];
                    if pg.loading || !pg.searched_once || !pg.has_more() { skip = true; }
                    else { pg.loading = true; }
                }
                if !skip {
                    run_job(self.core.clone(), self.net.clone(), self.echo, Job::LoadMore(kind));
                }
            }
            Action::InstallVersion { kind, version, title } =>
                run_job(self.core.clone(), self.net.clone(), self.echo,
                        Job::InstallVersion { kind, version, title }),
            Action::Reinstall => run_job(self.core.clone(), self.net.clone(), self.echo, Job::Reinstall),
            Action::Probe => run_job(self.core.clone(), self.net.clone(), self.echo, Job::Probe),
        }
    }

    // ------------------------------------------------------------- sign-in gate
    fn ui_auth(&mut self, ui: &mut egui::Ui, s: &Snap, actions: &mut Vec<Action>) {
        let h = ui.available_height();
        ui.add_space((h * 0.10_f32).max(36.0_f32));
        ui.vertical_centered(|ui| {
            if let Some(t) = self.tex.get("creeper") {
                ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(88.0_f32)));
            }
            ui.add_space(6.0_f32);
            ui.heading(RichText::new("Launcher21").color(COL_ACCENT).size(32.0_f32));
            ui.add_space(16.0_f32);
        });
        // centered card
        let card_w = 380.0_f32;
        ui.vertical_centered(|ui| {
            ui.allocate_ui(Vec2::new(card_w, 240.0_f32), |ui| {
            egui::Frame::default().fill(COL_PANEL)
                .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(60, 64, 72)))
                .inner_margin(egui::Margin::symmetric(24, 20))
                .show(ui, |ui| {
                    ui.set_width(card_w - 48.0_f32);
                    ui.add_space(4.0_f32);
                    ui.label(RichText::new("SIGN IN").strong().size(18.0_f32).color(COL_TEXT_DIM));
                    ui.add_space(10.0_f32);
                    let mut login = self.auth_login.clone();
                    let mut pass = self.auth_password.clone();
                    egui::Grid::new("auth_fields").num_columns(2).spacing([12.0_f32, 10.0_f32]).show(ui, |ui| {
                        ui.label(RichText::new("Username or E-mail").size(15.0_f32));
                        let r1 = ui.add(egui::TextEdit::singleline(&mut login)
                            .id(egui::Id::new("auth_login"))
                            .hint_text("Steve")
                            .desired_width(210.0_f32));
                        ui.end_row();
                        ui.label(RichText::new("Password").size(15.0_f32));
                        let r2 = ui.add(egui::TextEdit::singleline(&mut pass)
                            .id(egui::Id::new("auth_pass"))
                            .password(true)
                            .hint_text("optional")
                            .desired_width(210.0_f32));
                        ui.end_row();
                        let _ = (r1, r2);
                    });
                    self.auth_login = login;
                    self.auth_password = pass;
                    ui.add_space(12.0_f32);
                    let btn = egui::Button::new(RichText::new("SIGN IN").strong().size(18.0_f32))
                        .fill(COL_ACCENT_DARK).min_size(Vec2::new(card_w - 48.0_f32, 42.0_f32));
                    if ui.add_enabled(!s.login_busy, btn).clicked() {
                        if self.auth_password.is_empty() {
                            actions.push(Action::LoginNick(self.auth_login.clone()));
                        } else {
                            actions.push(Action::LoginPw(self.auth_login.clone(), self.auth_password.clone()));
                        }
                    }
                    ui.add_space(10.0_f32);
                    ui.horizontal(|ui| {
                        if ui.small_button("Nickname only").clicked() {
                            actions.push(Action::LoginNick(self.auth_login.clone()));
                        }
                        if ui.small_button("Register on ely.by").clicked() {
                            actions.push(Action::OpenUrl(crate::ely::REGISTER_URL.to_string()));
                        }
                        if ui.small_button("Play offline").clicked() {
                            let n = if self.auth_login.trim().is_empty() { "Player".to_string() }
                                    else { self.auth_login.trim().to_string() };
                            actions.push(Action::LoginNick(n));
                        }
                    });
                    if s.login_busy { ui.add(egui::Spinner::new()); }
                    if !s.login_status.is_empty() {
                        ui.label(RichText::new(&s.login_status).color(COL_ERR).size(14.0_f32));
                    }
                });
            });
        });
    }

    // ------------------------------------------------------------- home
    fn ui_home(&mut self, ui: &mut egui::Ui, _s: &Snap, actions: &mut Vec<Action>) {
        ui.add_space(8.0_f32);
        if let Some(t) = self.tex.get("banner") {
            ui.add(egui::Image::new(t).max_width(ui.available_width()));
        }
        ui.add_space(6.0_f32);
        ui.horizontal_wrapped(|ui| {
            let w = ((ui.available_width() - 56.0_f32) / 3.0_f32).min(250.0_f32).max(170.0_f32);
            let mut card = |ui: &mut egui::Ui, title: &str, icon: &'static str, target: usize| {
                egui::Frame::default().fill(COL_CARD).inner_margin(14.0_f32)
                    .show(ui, |ui| {
                        ui.set_width(w - 28.0_f32); ui.set_min_height(96.0_f32);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                if let Some(t) = self.tex.get(icon) {
                                    ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(30.0_f32)));
                                }
                                ui.label(RichText::new(title).strong().size(19.0_f32));
                            });
                            ui.add_space(8.0_f32);
                            if ui.add_sized([w - 28.0_f32, 28.0_f32], egui::Button::new("Open")).clicked() {
                                actions.push(Action::SetPage(target));
                            }
                        });
                    });
            };
            card(ui, "Play", "play", 1);
            card(ui, "Mods", "mods", 2);
            card(ui, "Maps", "maps", 4);
            card(ui, "Resource Packs", "packs", 3);
            card(ui, "Shaders", "shaders", 5);
        });
    }

    // ------------------------------------------------------------- play
    fn ui_play(&mut self, ui: &mut egui::Ui, s: &Snap, actions: &mut Vec<Action>) {
        ui.add_space(8.0_f32);
        ui.horizontal(|ui| {
            if let Some(t) = self.tex.get("play") {
                ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(26.0_f32)));
            }
            ui.heading("Play");
        });
        ui.separator();
        // account
        ui.horizontal(|ui| {
            self.draw_avatar(ui, &s, 72.0_f32);
            ui.vertical(|ui| {
                ui.add_space(10.0_f32);
                ui.label(RichText::new(&s.cfg.nickname).strong().size(20.0_f32));
            });
        });
        ui.add_space(6.0_f32);
        // stable play row (button never moves)
        ui.horizontal(|ui| {
            if ui.add_enabled(!s.busy, egui::Button::new(RichText::new("PLAY").size(20.0_f32).strong())
                .fill(COL_ACCENT_DARK).min_size(Vec2::new(240.0_f32, 46.0_f32))).clicked() {
                actions.push(Action::Play { force: false });
            }
            if ui.add_enabled(!s.busy, egui::Button::new("Re-download")).clicked() {
                actions.push(Action::Play { force: true });
            }
            if s.game_running && ui.add(egui::Button::new("Stop game")
                .fill(Color32::from_rgb(150, 60, 60))).clicked() {
                actions.push(Action::KillGame);
            }
            if s.busy { ui.add(egui::Spinner::new().size(20.0_f32)); }
        });
        if !s.game_exit.is_empty() {
            ui.label(RichText::new(s.game_exit.clone()).small().color(COL_TEXT_DIM));
        }
        ui.add_space(4.0_f32);
        ui.separator();
        // skin
        ui.label(RichText::new("Skin").strong());
        // v5.3.2: live preview of the whole active skin + what is actually active
        ui.horizontal(|ui| {
            self.draw_skin_preview(ui, s, 96.0_f32);
            ui.vertical(|ui| {
                if !s.skin_for.is_empty() {
                    ui.label(RichText::new(format!("Active: {}", s.skin_for)).small().color(COL_ACCENT));
                } else {
                    ui.label(RichText::new("No skin yet — apply one below (it shows in game after the next launch)").small().color(COL_TEXT_DIM));
                }
                // arms model: the engine reads it from the profile metadata, so
                // a slim png needs a matching model, not just the right png
                let cur = s.cfg.skin_model.clone();
                let mut auto_v = cur.clone();
                let label = match cur.as_str() {
                    "slim" => "Model: Slim (Alex)",
                    "standard" => "Model: Standard (Steve)",
                    _ => "Model: Auto (from the png)",
                };
                egui::ComboBox::from_id_salt("skin_model_sel")
                    .selected_text(label).width(190.0_f32)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut auto_v, String::new(), "Auto (from the png)");
                        ui.selectable_value(&mut auto_v, "standard".to_string(), "Standard (Steve)");
                        ui.selectable_value(&mut auto_v, "slim".to_string(), "Slim (Alex)");
                    });
                if auto_v != cur { actions.push(Action::SetSkinModel(auto_v)); }
                ui.label(RichText::new("Auto detects slim arms from the skin pixels (opaque probe point). Restart the game to see the change.").small().color(COL_TEXT_DIM));
            });
        });
        ui.horizontal(|ui| {
            let mut url = self.skin_url_field.clone();
            let r = ui.add(egui::TextEdit::singleline(&mut url)
                .id(egui::Id::new("skin_url"))
                .hint_text("skin URL (png)").desired_width(240.0_f32));
            self.skin_url_field = url;
            let apply = (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Apply URL").clicked();
            if apply {
                let u = self.skin_url_field.trim().to_string();
                if !u.is_empty() { actions.push(Action::ApplySkin(SkinSource::Url(u))); }
            }
            let mut nick = self.skin_nick_field.clone();
            let r2 = ui.add(egui::TextEdit::singleline(&mut nick)
                .id(egui::Id::new("skin_nick"))
                .hint_text("ely.by nickname").desired_width(150.0_f32));
            self.skin_nick_field = nick;
            let apply2 = (r2.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Apply nickname").clicked();
            if apply2 {
                let n = self.skin_nick_field.trim().to_string();
                if !n.is_empty() { actions.push(Action::ApplySkin(SkinSource::ElyNick(n))); }
            }
        });
        ui.horizontal(|ui| {
            let mut path = self.skin_path_field.clone();
            let r3 = ui.add(egui::TextEdit::singleline(&mut path)
                .id(egui::Id::new("skin_path"))
                .hint_text("skin PNG file path").desired_width(400.0_f32));
            self.skin_path_field = path;
            let apply3 = (r3.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Apply file").clicked();
            if apply3 {
                let p = self.skin_path_field.trim().to_string();
                if !p.is_empty() { actions.push(Action::ApplySkin(SkinSource::Path(p))); }
            }
            if s.local_skin && ui.small_button("Reset to ely.by skin").clicked() {
                actions.push(Action::ClearSkin);
            }
            // v5.3.2: png file picker instead of typing the path by hand
            if ui.small_button("Browse...").clicked() {
                actions.push(Action::PickFile { kind: SKIN_PICK });
            }
            if ui.small_button("ely.by skins").clicked() {
                actions.push(Action::OpenUrl(crate::ely::SKIN_PAGE_URL.to_string()));
            }
            if ui.small_button("Check skins").clicked() {
                actions.push(Action::SkinCheck);
            }
        });
        ui.label(RichText::new("Check skins: verifies the skin service, your profile, the engine patch and ely.by — results appear in the log below.").small().color(COL_TEXT_DIM));
        // log
        ui.add_space(6.0_f32);
        ui.separator();
        ui.label(RichText::new("Log").strong());
        let n = s.log_tail.len();
        egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true)
            .show_rows(ui, 17.0_f32, n.max(1), |ui, range| {
            for i in range {
                if let Some(line) = s.log_tail.get(i) {
                    ui.label(RichText::new(line).size(13.0_f32).monospace().color(Color32::from_rgb(200, 205, 212)));
                }
            }
        });
    }

    // ------------------------------------------------------------- catalogs
    fn ui_catalog(&mut self, ui: &mut egui::Ui, s: &Snap, actions: &mut Vec<Action>, kind: CatalogKind) {
        let idx = kind.idx();
        ui.add_space(8.0_f32);
        let heading_icon = match kind {
            CatalogKind::Packs => "packs", CatalogKind::Maps => "maps",
            CatalogKind::Mods => "mods", CatalogKind::Shaders => "shaders",
        };
        ui.horizontal(|ui| {
            if let Some(t) = self.tex.get(heading_icon) {
                ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(26.0_f32)));
            }
            ui.heading(pg_title(&kind));
        });
        ui.separator();

        // ---------------- mode switch: manual (default) / catalog download
        let download_label = match kind {
            CatalogKind::Mods => "Download mods",
            CatalogKind::Packs => "Download resource packs",
            CatalogKind::Maps => "Download maps",
            CatalogKind::Shaders => "Download shaders",
        };
        ui.horizontal(|ui| {
            if ui.selectable_label(!self.cat_mode[idx], RichText::new("Load your own file").strong())
                .clicked() { self.cat_mode[idx] = false; }
            if ui.selectable_label(self.cat_mode[idx], RichText::new(download_label).strong())
                .clicked() { self.cat_mode[idx] = true; }
        });
        ui.separator();

        if !self.cat_mode[idx] {
            self.ui_manual_install(ui, s, actions, kind);
            return;
        }

        // ---------------- v5.3.7: the detail page replaces the list when open
        if self.detail_open.as_ref() == Some(&kind)
            && s.detail.as_ref().map(|(k, _, _)| k == &kind).unwrap_or(false) {
            self.ui_detail(ui, s, actions, kind);
            return;
        }

        // ---------------- catalog download mode (search UI as before)
        let pg = &s.pages[idx];
        // auto-search on first open
        if !pg.searched_once && !pg.loading && pg.request_id == 0 && pg.results.is_empty() {
            actions.push(Action::PageSearch { kind: kind.clone() });
        }

        // search row — stable layout, explicit widget ids (keyboard focus never jumps)
        let mut q = pg.query.clone();
        ui.horizontal(|ui| {
            let resp = ui.add(egui::TextEdit::singleline(&mut q)
                .id(egui::Id::new(format!("search_{}", kind.idx())))
                .hint_text(match kind {
                    CatalogKind::Maps => "Search maps and datapacks...",
                    CatalogKind::Packs => "Search resource packs...",
                    CatalogKind::Mods => "Search Horizon mods...",
                    CatalogKind::Shaders => "Search Horizon shaders...",
                })
                .desired_width(ui.available_width() - 320.0_f32));
            // persist keystrokes back into core: the UI state (Snap) is rebuilt from
            // core every frame, so a local-only buffer is re-initialized from the old
            // query each frame and every typed character visually disappears.
            if resp.changed() {
                if let Ok(mut c) = self.core.lock() {
                    c.pages[kind.idx()].query = q.clone();
                }
            }
            let search_now = (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                || ui.add(egui::Button::new(RichText::new("Search").strong())).clicked();
            if search_now {
                actions.push(Action::Search { kind: kind.clone(), query: q.clone(),
                    sort: pg.sort.clone(), cats: pg.categories.clone(), reset_page: true });
            }
            // v5.1.8: 🎲 dice — a random item from this section, every tab
            if ui.button("🎲").clicked() {
                actions.push(Action::Dice(kind.clone()));
            }
            egui::ComboBox::from_id_salt(format!("sort-{}", kind.idx()))
                .selected_text(match pg.sort.as_str() {
                    "downloads" => "Downloads",
                    "newest" => "Newest",
                    "updated" => "Updated",
                    _ => "Relevance" })
                .width(150.0_f32).show_ui(ui, |ui| {
                    for (id, lbl) in [("relevance", "Relevance"), ("downloads", "Downloads"),
                                      ("newest", "Newest"), ("updated", "Updated")] {
                        if ui.add(egui::RadioButton::new(pg.sort == id, lbl)).clicked() {
                            actions.push(Action::Search { kind: kind.clone(), query: q.clone(),
                                sort: id.to_string(), cats: pg.categories.clone(), reset_page: true });
                        }
                    }
                });
        });
        // category chips (extended search) — ALL catalog pages have real
        // categories now (v5.3.7): Modrinth packs + shaders (live slugs),
        // CurseForge maps (real classId-17 categories), Horizon mods (types)
        let cats: &[&str] = match kind {
            CatalogKind::Maps => CATS_MAPS, CatalogKind::Packs => CATS_PACKS,
            CatalogKind::Shaders => CATS_SHADERS, CatalogKind::Mods => CATS_MODS,
        };
        if !cats.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for c in cats {
                    let active = pg.categories.iter().any(|x| x == c);
                    if ui.add(egui::Button::new(RichText::new(*c).size(12.0_f32))
                        .fill(if active { COL_ACCENT_DARK } else { COL_CARD })).clicked() {
                        actions.push(Action::ToggleCat { kind: kind.clone(), cat: c.to_string(),
                            query: pg.query.clone(), sort: pg.sort.clone() });
                    }
                }
            });
        }

        if pg.loading { ui.add(egui::Spinner::new()); }
        if !pg.error.is_empty() { ui.label(RichText::new(pg.error.clone()).color(COL_ERR)); }

        // v5.1.8: 🎲 dice banner — the random pick of this section
        if let Some(pick) = &pg.random_pick {
            egui::Frame::default().fill(COL_ACCENT_DARK).inner_margin(8.0_f32)
                .outer_margin(egui::Margin::symmetric(0, 4)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("🎲").size(22.0_f32));
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&pick.title).strong().size(17.0_f32));
                        if !pick.author.is_empty() {
                            ui.label(RichText::new(format!("by {} · {} downloads", pick.author,
                                crate::util::fmt_downloads(pick.downloads))).small());
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(egui::Button::new(RichText::new("Install").strong())).clicked() {
                            actions.push(Action::Install { kind: kind.clone(), item: pick.clone() });
                        }
                        // v5.3.7: the dice pick gets the same detail page
                        if ui.button("Details").clicked() {
                            actions.push(Action::OpenDetail { kind: kind.clone(), item: pick.clone() });
                        }
                        if ui.small_button("Hide").clicked() {
                            actions.push(Action::ClearDice(kind.clone()));
                        }
                    });
                });
            });
        }

        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for it in &pg.results {
                egui::Frame::default().fill(COL_CARD).inner_margin(8.0_f32).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        // icon
                        if it.icon_url.is_empty() || s.icon_failed.contains(&it.icon_url) {
                            let (rect, _) = ui.allocate_exact_size(Vec2::splat(44.0_f32), egui::Sense::hover());
                            ui.painter().rect_filled(rect, 4.0_f32, COL_PANEL);
                        } else if let Some((rgba, size)) = s.icon_pixels.get(&it.icon_url) {
                            if size[0] > 0 && size[1] > 0 {
                                let tex = ui.ctx().load_texture(&it.icon_url,
                                    egui::ColorImage::from_rgba_unmultiplied(*size, rgba),
                                    egui::TextureOptions::default());
                                ui.add(egui::Image::new(&tex).max_size(Vec2::splat(44.0_f32)));
                            }
                        } else {
                            let (rect, _) = ui.allocate_exact_size(Vec2::splat(44.0_f32), egui::Sense::hover());
                            ui.painter().rect_filled(rect, 4.0_f32, COL_PANEL);
                        }
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                // v5.3.7: the title opens the Modrinth-style
                                // detail page — "подробная инфа при нажатии"
                                let r = ui.add(egui::Label::new(
                                    RichText::new(&it.title).strong().size(17.0_f32))
                                    .sense(egui::Sense::click()));
                                if r.clicked() {
                                    actions.push(Action::OpenDetail { kind: kind.clone(), item: it.clone() });
                                }
                                if r.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if !it.author.is_empty() {
                                    ui.label(RichText::new(it.author.clone()).small().color(COL_TEXT_DIM));
                                }
                                ui.label(RichText::new(crate::util::fmt_downloads(it.downloads)).small().color(COL_TEXT_DIM));
                            });
                            ui.label(RichText::new(first_line(&it.desc)).small().color(COL_TEXT_DIM));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            match it.install_state {
                                1 => { ui.add(egui::ProgressBar::new(it.install_progress.clamp(0.0_f32, 1.0_f32)).text(it.install_msg.clone()).desired_width(150.0_f32)); }
                                2 => { ui.label(RichText::new(it.install_msg.clone()).color(COL_ACCENT)); }
                                3 => { ui.label(RichText::new(it.install_msg.clone()).color(COL_ERR)); }
                                _ => {
                                    if ui.button("Install").clicked() {
                                        actions.push(Action::Install { kind: kind.clone(), item: it.clone() });
                                    }
                                }
                            }
                            if ui.small_button("Details").clicked() {
                                actions.push(Action::OpenDetail { kind: kind.clone(), item: it.clone() });
                            }
                        });
                    });
                });
            }
            // v5.3.7: infinite scroll — when the sentinel row at the end of
            // the list becomes visible, the next page is fetched and APPENDED
            // (maps, resource packs, shaders — and mods, same machinery)
            if pg.has_more() && pg.error.is_empty() {
                let (rect, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 2.0_f32), egui::Sense::hover());
                let near = ui.clip_rect().intersects(
                    rect.expand2(Vec2::new(0.0_f32, 140.0_f32)));
                if near && !pg.loading {
                    actions.push(Action::LoadMore(kind.clone()));
                }
            }
            if pg.loading {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.label(RichText::new("Loading more...").color(COL_TEXT_DIM));
                });
            } else if !pg.has_more() && pg.total > 20 {
                ui.label(RichText::new(format!("End of the list — all {} results shown", pg.total))
                    .small().color(COL_TEXT_DIM));
            }
        });

        // pagination
        ui.horizontal(|ui| {
            let can_prev = pg.page_num > 1;
            let can_next = pg.page_num < pg.pages;
            if ui.add_enabled(can_prev, egui::Button::new("<")).clicked() {
                if let Ok(mut c) = self.core.lock() {
                    let p = &mut c.pages[kind.idx()];
                    p.offset = p.offset.saturating_sub(20);
                    p.request_id = 0;
                }
                actions.push(Action::PageSearch { kind: kind.clone() });
            }
            ui.label(format!("{} / {}", pg.page_num, pg.pages));
            if ui.add_enabled(can_next, egui::Button::new(">")).clicked() {
                if let Ok(mut c) = self.core.lock() {
                    let p = &mut c.pages[kind.idx()];
                    p.offset += 20;
                    p.request_id = 0;
                }
                actions.push(Action::PageSearch { kind: kind.clone() });
            }
        });
    }

    // --------------------------------------------------------- detail page
    /// v5.3.7: the Modrinth-style project page — everything about the project
    /// in one place: full description, counters, dates, license, links,
    /// gallery, categories and the version list with per-version install.
    fn ui_detail(&mut self, ui: &mut egui::Ui, s: &Snap, actions: &mut Vec<Action>, kind: CatalogKind) {
        let Some((dk, item, state)) = &s.detail else {
            self.detail_open = None;
            return;
        };
        if dk != &kind { self.detail_open = None; return; }
        let item = item.clone();
        let mut go_back = false;
        ui.horizontal(|ui| {
            if ui.button(RichText::new("← Back").strong()).clicked() {
                go_back = true;
            }
            ui.heading(pg_title(&kind));
        });
        if go_back {
            actions.push(Action::CloseDetail);
            return;
        }
        ui.separator();
        match state {
            crate::core::DetailState::Loading => {
                ui.horizontal(|ui| { ui.add(egui::Spinner::new()); ui.label("Loading the project page..."); });
                return;
            }
            crate::core::DetailState::Failed(e) => {
                ui.label(RichText::new(format!("Failed to load the project page: {}", e)).color(COL_ERR));
                return;
            }
            crate::core::DetailState::Loaded(d) => {
                let d: &crate::catalog::CatalogDetail = d;
                // ---- header: icon + title + counters
                ui.horizontal(|ui| {
                    if !d.icon_url.is_empty() {
                        if let Some((rgba, size)) = s.icon_pixels.get(&d.icon_url) {
                            if size[0] > 0 && size[1] > 0 {
                                let tex = ui.ctx().load_texture(&d.icon_url,
                                    egui::ColorImage::from_rgba_unmultiplied(*size, rgba),
                                    egui::TextureOptions::default());
                                ui.add(egui::Image::new(&tex).max_size(Vec2::splat(72.0_f32)));
                            }
                        }
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&d.title).strong().size(24.0_f32));
                        let mut meta = String::new();
                        if !d.author.is_empty() { meta = format!("by {}", d.author); }
                        meta = format!("{} · {} downloads", meta, crate::util::fmt_downloads(d.downloads));
                        if d.follows > 0 { meta = format!("{} · {} followers", meta, crate::util::fmt_downloads(d.follows)); }
                        ui.label(RichText::new(meta).color(COL_TEXT_DIM));
                        let mut extra = String::new();
                        if !d.license.is_empty() { extra = format!("License: {}", d.license); }
                        if !d.published.is_empty() { extra = format!("{} · published {}", extra, d.published); }
                        else if !d.updated.is_empty() { extra = format!("{} · updated {}", extra, d.updated); }
                        if !d.updated.is_empty() && !extra.contains("updated") {
                            extra = format!("{} · updated {}", extra, d.updated);
                        }
                        if !extra.trim().is_empty() { ui.label(RichText::new(extra).small().color(COL_TEXT_DIM)); }
                        // Modrinth: which sides the pack supports
                        if !d.client_side.is_empty() || !d.server_side.is_empty() {
                            ui.label(RichText::new(format!("client: {} · server: {}",
                                if d.client_side.is_empty() { "?" } else { &d.client_side },
                                if d.server_side.is_empty() { "?" } else { &d.server_side }))
                                .small().color(COL_TEXT_DIM));
                        }
                    });
                });
                ui.add_space(4.0_f32);
                // ---- action row
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("Install latest").strong())).clicked() {
                        actions.push(Action::Install { kind: kind.clone(), item: item.clone() });
                    }
                    if !d.page_url.is_empty() && ui.button("Open page in browser").clicked() {
                        actions.push(Action::OpenUrl(d.page_url.clone()));
                    }
                    if !d.source_url.is_empty() && ui.button("Source").clicked() {
                        actions.push(Action::OpenUrl(d.source_url.clone()));
                    }
                });
                // ---- categories
                if !d.categories.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for c in &d.categories {
                            if c.is_empty() { continue; }
                            ui.add(egui::Button::new(RichText::new(c).size(12.0_f32)).fill(COL_PANEL)
                                .small());
                        }
                    });
                }
                // ---- gallery (thumbnails share the icon cache)
                let thumbs: Vec<&String> = d.gallery.iter().take(6).collect();
                if !thumbs.is_empty() {
                    ui.add_space(2.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        for g in thumbs {
                            if s.icon_failed.contains(g) { continue; }
                            if let Some((rgba, size)) = s.icon_pixels.get(g) {
                                if size[0] > 0 && size[1] > 0 {
                                    let tex = ui.ctx().load_texture(g.as_str(),
                                        egui::ColorImage::from_rgba_unmultiplied(*size, rgba),
                                        egui::TextureOptions::default());
                                    let r = ui.add(egui::Image::new(&tex)
                                        .max_size(Vec2::new(132.0_f32, 84.0_f32)));
                                    if r.clicked() { actions.push(Action::OpenUrl(g.clone())); }
                                }
                            } else {
                                let (rect, _) = ui.allocate_exact_size(
                                    Vec2::new(132.0_f32, 84.0_f32), egui::Sense::hover());
                                ui.painter().rect_filled(rect, 4.0_f32, COL_PANEL);
                            }
                        }
                    });
                }
                ui.add_space(6.0_f32);
                ui.separator();
                // ---- description (full body)
                ui.label(RichText::new("ABOUT").strong().color(COL_TEXT_DIM).size(13.0_f32));
                egui::ScrollArea::vertical().auto_shrink(false)
                    .max_height((ui.available_height() * 0.42_f32).max(140.0_f32))
                    .show(ui, |ui| {
                        let mut body = if d.body.is_empty() { d.desc.clone() } else { d.body.clone() };
                        if body.is_empty() {
                            ui.label(RichText::new("(no description)").color(COL_TEXT_DIM));
                        } else {
                            ui.add(egui::TextEdit::multiline(&mut body)
                                .desired_rows(6)
                                .desired_width(ui.available_width())
                                .interactive(false)
                                .frame(false));
                        }
                    });
                ui.separator();
                // ---- versions
                ui.label(RichText::new("VERSIONS").strong().color(COL_TEXT_DIM).size(13.0_f32));
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    for v in &d.versions {
                        egui::Frame::default().fill(COL_CARD).inner_margin(6.0_f32).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(&v.name).strong());
                                        if !v.date.is_empty() {
                                            ui.label(RichText::new(v.date.clone()).small().color(COL_TEXT_DIM));
                                        }
                                    });
                                    let mut row = String::new();
                                    if v.size > 0 { row = format!("{} · {}", row, crate::util::fmt_downloads(v.size)); }
                                    if !v.filename.is_empty() { row = format!("{} · {}", row, v.filename); }
                                    if !v.game_versions.is_empty() {
                                        row = format!("{} · {}", row, v.game_versions.join(", "));
                                    }
                                    if !v.loaders.is_empty() {
                                        row = format!("{} · {}", row, v.loaders.join(", "));
                                    }
                                    if row.starts_with(" · ") { row = row[3..].to_string(); }
                                    if !row.is_empty() {
                                        ui.label(RichText::new(row).small().color(COL_TEXT_DIM));
                                    }
                                });
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("Install").clicked() {
                                        actions.push(Action::InstallVersion {
                                            kind: kind.clone(), version: v.clone(),
                                            title: d.title.clone(),
                                        });
                                    }
                                    if !v.url.is_empty() && ui.small_button("Download").clicked() {
                                        actions.push(Action::OpenUrl(v.url.clone()));
                                    }
                                });
                            });
                        });
                    }
                    if d.versions.is_empty() {
                        ui.label(RichText::new("(no releases listed)").color(COL_TEXT_DIM));
                    }
                });
            }
        }
    }

    // ------------------------------------------------- manual content install
    fn ui_manual_install(&mut self, ui: &mut egui::Ui, s: &Snap, actions: &mut Vec<Action>, kind: CatalogKind) {
        let idx = kind.idx();
        let hint = match kind {
            CatalogKind::Mods => "Drop or pick a mod file: .hmod, .hshader, .jar, or a zip — it lands in game/horizon-mods/",
            CatalogKind::Packs => "Drop or pick a resource pack .zip (with pack.mcmeta) — it lands in game/resourcepacks/",
            CatalogKind::Maps => "Drop or pick a world .zip (with level.dat) — it is unpacked into game/saves/",
            CatalogKind::Shaders => "Drop or pick a shader pack: .hshader, .zip (with shaders/) — it lands in game/horizon-mods/",
        };
        // drag & drop zone (egui receives dropped files on all desktops)
        let (hovered, dropped) = ui.ctx().input(|i|
            (i.raw.hovered_files.clone(), i.raw.dropped_files.clone()));
        let zone_h = 96.0_f32;
        let zone_w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(zone_w, zone_h), egui::Sense::hover());
        let hovered_here = !hovered.is_empty();
        let fill = if hovered_here { Color32::from_rgb(46, 66, 46) } else { COL_CARD };
        let stroke = egui::Stroke::new(if hovered_here { 2.0_f32 } else { 1.0_f32 },
            if hovered_here { COL_ACCENT } else { Color32::from_rgb(70, 75, 84) });
        ui.painter().rect(rect, 8.0_f32, fill, stroke, egui::StrokeKind::Inside);
        if hovered_here {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
        }
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER,
            if hovered_here { "Drop to install!" }
                else { "Drag & drop a file here (or use the buttons below)" },
            egui::TextStyle::Body.resolve(ui.style()), 
            if hovered_here { COL_ACCENT } else { COL_TEXT_DIM });
        let _ = resp;
        for f in &dropped {
            if let Some(p) = &f.path { actions.push(Action::InstallLocal(p.clone())); }
        }
        ui.add_space(4.0_f32);
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new(RichText::new("Open file...").strong())).clicked() {
                actions.push(Action::PickFile { kind: idx });
            }
            let mut path = self.local_path[idx].clone();
            let r = ui.add(egui::TextEdit::singleline(&mut path)
                .id(egui::Id::new(format!("local_path_{}", idx)))
                .hint_text("full path to the file (.zip / .hmod / .hshader / .jar)")
                .desired_width(ui.available_width() - 90.0_f32));
            self.local_path[idx] = path;
            let install_now = (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                || ui.add(egui::Button::new(RichText::new("Install").strong())
                    .fill(COL_ACCENT_DARK)).clicked();
            if install_now {
                let p = self.local_path[idx].trim().to_string();
                if !p.is_empty() { actions.push(Action::InstallLocal(std::path::PathBuf::from(p))); }
            }
        });
        ui.label(RichText::new(hint).small().color(COL_TEXT_DIM));
        ui.label(RichText::new("Installed files go into the game folder automatically — the log on the Play page shows the result.")
            .small().color(COL_TEXT_DIM));
        let _ = s;
    }

    // ------------------------------------------------------------- file picker
    fn ui_file_picker(&mut self, ctx: &egui::Context, picked: &mut Option<(usize, std::path::PathBuf)>) {
        let Some(pk) = self.picker.as_mut() else { return };
        let mut open = true;
        let mut go_up = false;
        let mut enter: Option<String> = None;
        let mut close_now = false;
        let kind = pk.kind;
        egui::Window::new(RichText::new("Open file").strong())
            .open(&mut open)
            .default_width(560.0_f32)
            .default_height(420.0_f32)
            .show(ctx, |ui| {
                // current dir + quick roots
                ui.horizontal(|ui| {
                    if ui.small_button("Up").clicked() { go_up = true; }
                    if ui.small_button("Home").clicked() {
                        if let Some(h) = std::env::var("USERPROFILE").ok()
                            .or_else(|| std::env::var("HOME").ok()) {
                            enter = Some(h);
                        }
                    }
                    if ui.small_button("Drives").clicked() { enter = Some("/".into()); }
                    ui.label(RichText::new(pk.dir.display().to_string())
                        .small().monospace().color(COL_TEXT_DIM));
                });
                ui.separator();
                // list
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    if pk.is_root_like() {
                        // list drives on Windows / root on linux
                        for d in candidate_roots() {
                            if ui.add_sized([ui.available_width(), 22.0_f32],
                                egui::Label::new(RichText::new(d.clone()).strong()).sense(egui::Sense::click())).clicked() {
                                enter = Some(d);
                            }
                        }
                        return;
                    }
                    let entries = pk.entries.clone();
                    for (name, is_dir) in entries {
                        let label = if is_dir { RichText::new(format!("{}/", name)).strong() }
                                    else { RichText::new(name.clone()) };
                        if ui.add_sized([ui.available_width(), 22.0_f32],
                            egui::Label::new(label).sense(egui::Sense::click())).clicked() {
                            if is_dir { enter = Some(name); }
                            else { pk.selected = Some(pk.dir.join(&name)); }
                        }
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let sel_txt = pk.selected.as_ref()
                        .map(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default())
                        .unwrap_or_default();
                    ui.label(RichText::new(if sel_txt.is_empty() { "nothing selected" } else { &sel_txt })
                        .small().color(if sel_txt.is_empty() { COL_TEXT_DIM } else { COL_ACCENT }));
                    if ui.add_enabled(pk.selected.is_some(),
                        egui::Button::new(RichText::new("Open").strong().color(Color32::WHITE))
                            .fill(COL_ACCENT_DARK)).clicked() {
                        if let Some(p) = pk.selected.clone() {
                            *picked = Some((kind, p));
                        }
                        close_now = true;
                    }
                });
            });
        // handle navigation outside the window closure (no double borrow)
        if let Some(pk) = self.picker.as_mut() {
            if go_up {
                if let Some(par) = pk.dir.parent() {
                    if !par.as_os_str().is_empty() { pk.dir = par.to_path_buf(); pk.selected = None; pk.rescan(); }
                }
            } else if let Some(name) = enter.take() {
                if name == "/" || name.ends_with(':') || name.len() == 3 && name.ends_with(":\\") {
                    pk.dir = std::path::PathBuf::from(&name);
                } else {
                    let candidate = pk.dir.join(&name);
                    if candidate.is_dir() { pk.dir = candidate; }
                    else if std::path::Path::new(&name).is_dir() { pk.dir = std::path::PathBuf::from(&name); }
                    pk.selected = None;
                }
                pk.rescan();
            }
        }
        if !open || close_now { self.picker = None; }
    }

    // ------------------------------------------------------------- settings
    fn ui_settings(&mut self, ui: &mut egui::Ui, s: &Snap, actions: &mut Vec<Action>) {
        ui.add_space(8.0_f32);
        ui.horizontal(|ui| {
            if let Some(t) = self.tex.get("settings") {
                ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(26.0_f32)));
            }
            ui.heading("Settings");
        });
        ui.separator();
        let (mut w, mut h, mut fs, mut mem) = (s.cfg.width, s.cfg.height, s.cfg.fullscreen, s.cfg.memory_mb);
        let mut dirty = false;
        egui::Grid::new("sett").num_columns(2).spacing([12.0_f32, 8.0_f32]).show(ui, |ui| {
            ui.label("Window width");
            if ui.add(egui::DragValue::new(&mut w).range(320..=3840)).changed() { dirty = true; }
            ui.end_row();
            ui.label("Window height");
            if ui.add(egui::DragValue::new(&mut h).range(240..=2160)).changed() { dirty = true; }
            ui.end_row();
            ui.label("Fullscreen");
            if ui.checkbox(&mut fs, "").changed() { dirty = true; }
            ui.end_row();
            ui.label("Memory (MB)");
            if ui.add(egui::Slider::new(&mut mem, 1024..=16384)).changed() { dirty = true; }
            ui.end_row();
            ui.label("Java home");
            {
                let mut jh = s.cfg.java_home_override.clone();
                let resp = ui.add(egui::TextEdit::singleline(&mut jh)
                    .id(egui::Id::new("java_home"))
                    .hint_text("empty = automatic (data/java)").desired_width(300.0_f32));
                if resp.changed() { actions.push(Action::SetJavaHome(jh)); }
            }
            ui.end_row();
            ui.label("Java client (Fabric + HorizonCore)");
            {
                let mut jc = s.cfg.java_client;
                if ui.checkbox(&mut jc, "").changed() { actions.push(Action::SetJavaClient(jc)); }
            }
            ui.end_row();
        });
        if dirty { actions.push(Action::SetWindow { w, h, fs, mem }); }
        ui.add_space(8.0_f32);
        ui.label(RichText::new("Account").strong());
        ui.horizontal(|ui| {
            ui.label(RichText::new(&s.cfg.nickname).color(COL_ACCENT));
            if ui.small_button("Open ely.by").clicked() {
                actions.push(Action::OpenUrl("https://ely.by".into()));
            }
            if ui.small_button("Log out").clicked() {
                actions.push(Action::Logout);
            }
        });
        ui.add_space(8.0_f32);
        ui.label(RichText::new("Engine").strong());
        ui.horizontal(|ui| {
            if ui.small_button("Verify").clicked() {
                actions.push(Action::Probe);
            }
            if ui.add_enabled(!s.busy, egui::Button::new("Re-download").small()).clicked() {
                actions.push(Action::Reinstall);
            }
        });
        ui.add_space(8.0_f32);
        ui.label(RichText::new("Folders").strong());
        ui.horizontal(|ui| {
            if let Some(t) = self.tex.get("folder") {
                ui.add(egui::Image::new(t).max_size(Vec2::splat(20.0_f32)));
            }
            if ui.button("Open data folder").clicked() {
                actions.push(Action::OpenPath(s.data_dir.clone()));
            }
        });
    }
}

fn first_line(s: &str) -> String {
    let mut out = s.lines().next().unwrap_or("").to_string();
    if out.chars().count() > 110 { out = out.chars().take(110).collect::<String>() + "..."; }
    out
}

fn pg_title(kind: &CatalogKind) -> &'static str {
    match kind {
        CatalogKind::Packs => "Resource Packs",
        CatalogKind::Maps => "Maps",
        CatalogKind::Mods => "Mods",
        CatalogKind::Shaders => "Shaders",
    }
}

/// Drives to show in the picker's "Drives" view: A..Z existing roots on
/// Windows, "/" plus the data drive on linux.
fn candidate_roots() -> Vec<String> {
    let mut out = vec![];
    if cfg!(windows) {
        for c in b'A'..=b'Z' {
            let root = format!("{}:\\", c as char);
            let p = std::path::PathBuf::from(&root);
            if p.is_dir() { out.push(root); }
        }
    } else {
        out.push("/".to_string());
    }
    out
}