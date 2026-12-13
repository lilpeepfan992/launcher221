// main.rs — launcher21 entry: GUI (default), --selftest, --headless
// No terminal window on Windows release builds (pure GUI app).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets_b64;
mod catalog;
mod config;
mod core;
mod ely;
mod engine;
mod engine_patch;
mod github;
mod horizoncore_jar;
mod java;
mod java_launch;
mod loaders;
mod mojang;
mod msakeys;
mod net;
mod netplay;
mod paths;
mod session;
mod skinsrv;

#[cfg(test)]
mod skin_live_test; // live ely.by skin regression (lilpeepfan-, pink hair)

mod ui;
mod ui_icons;
mod util;

use std::sync::{Arc, Mutex};

fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.iter().position(|a| a == key).and_then(|i| args.get(i + 1).cloned())
}

fn load_window_icon() -> Option<egui::IconData> {
    let png = include_bytes!(concat!(env!("OUT_DIR"), "/assets/launcher21_icon.png"));
    let img = image::load_from_memory(png).ok()?;
    let rgba = img.to_rgba8();
    Some(egui::IconData { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let is_cli = args.iter().any(|a| a == "--selftest" || a == "--headless");
    let echo_stdout = is_cli || args.iter().any(|a| a == "--echo");

    let p = paths::AppPaths::init();
    p.create_dirs();
    let core: Arc<Mutex<core::Core>> = Arc::new(Mutex::new(core::Core::new(p, echo_stdout)));
    let net = net::Net::new();

    // v5.3.0: версия игры и адрес своего relay-сервера можно задать флагами
    if let Some(v) = arg_value(&args, "--mc-version") {
        if let Ok(mut c) = core.lock() { c.cfg.mc_version = v.trim().to_string(); c.save_cfg(); }
    }
    if let Some(v) = arg_value(&args, "--relay") {
        if let Ok(mut c) = core.lock() { c.cfg.relay_addr = v.trim().to_string(); c.save_cfg(); }
    }

    if let Some(i) = args.iter().position(|a| a == "--selftest") {
        let _ = i;
        let full = args.iter().any(|a| a == "--full");
        std::process::exit(core::selftest(&core, &net, full));
    }

    if args.iter().any(|a| a == "--headless") {
        let name = arg_value(&args, "--name").unwrap_or_default();
        let server = arg_value(&args, "--server").unwrap_or_default();
        let no_run = args.iter().any(|a| a == "--no-run");
        let force = args.iter().any(|a| a == "--force-prepare");
        // v5.2.0: --java-client / --rust-engine — выбрать клиент для headless-прогона
        if let Ok(mut c) = core.lock() {
            if args.iter().any(|a| a == "--java-client") { c.cfg.java_client = true; }
            if args.iter().any(|a| a == "--rust-engine") { c.cfg.java_client = false; }
            c.save_cfg();
        }
        if !name.is_empty() && !args.iter().any(|a| a == "--no-login") {
            // login by nickname (ely.by if found, offline otherwise) and save the session
            core::job_login(&core, &net, name.clone(), String::new(), false);
        }
        core::job_play(&core, &net, force, no_run, name, server);
        let failed = core.lock().map(|c| c.status.contains("Error")).unwrap_or(true);
        std::process::exit(if failed { 1 } else { 0 });
    }

    // local skin/discovery service (skins of all players come from ely.by)
    if let Some(srv) = skinsrv::start(core.clone()) {
        let port = srv.port;
        if let Ok(mut c) = core.lock() {
            c.skinsrv_port = port;
            c.refresh_skin();
        }
    }

    // ---------------- GUI
    let mut vp = egui::ViewportBuilder::default()
        .with_title("Launcher21")
        .with_inner_size([1000.0, 640.0])   // small elongated window, not fullscreen
        .with_min_inner_size([820.0, 560.0])
        .with_resizable(true);              // draggable via native title bar
    if let Some(icon) = load_window_icon() {
        vp = vp.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions { viewport: vp, ..Default::default() };
    let core_gui = core.clone();
    eframe::run_native("launcher21", options, Box::new(move |cc| {
        Ok(Box::new(ui::App::new(cc, core_gui, net, false)))
    }))
    .map_err(|e| {
        eprintln!("Failed to open window: {}", e);
        eprintln!("A graphical session (X11/Wayland) is required on Linux. For headless use: launcher21 --headless --no-run");
    })
    .ok();
}
