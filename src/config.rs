// config.rs — launcher config (data/config.json)
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Config {
    #[serde(default)] pub nickname: String,
    #[serde(default)] pub server: String,
    #[serde(default = "d_w")] pub width: u32,
    #[serde(default = "d_h")] pub height: u32,
    #[serde(default)] pub fullscreen: bool,
    #[serde(default = "d_mem")] pub memory_mb: u32,
    #[serde(default)] pub java_home_override: String,
    // v5.2.0: Java-клиент (MC 26.3 + Fabric Loader + HorizonCore) вместо Rust-движка Horizon.
    // По умолчанию выключен — прежний путь (движок) не ломается у существующих пользователей.
    #[serde(default)] pub java_client: bool,
    // v5.3.0: выбранная версия Minecraft (piston-meta id, например "26.3", "1.7.10", "1.20.1").
    // Пусто/26.3 = дефолт Java-клиента HorizonCore. Старые версии всегда идут через Java-путь.
    #[serde(default = "d_mcver")] pub mc_version: String,
    // v5.3.0: адрес своего horizon-relay ("host:3567"). Пусто = туннель выключен,
    // инвайт строится по IP хоста (для интернета нужен проброс порта).
    #[serde(default)] pub relay_addr: String,
    // v5.3.0: авто-инвайт при «Открыть для сети» (детект порта, invite.json, строка в логе лаунчера).
    #[serde(default = "d_true")] pub lan_invite: bool,
    // v5.3.2: модель скина для локального скина ("" = авто-детект по png,
    // "standard" = Steve, "slim" = Alex). Движок читает модель из metadata
    // профиля, а не из png — без этого slim-пнг рисовался Сттивом.
    #[serde(default)] pub skin_model: String,
}
fn d_w() -> u32 { 1000 }
fn d_h() -> u32 { 640 }
fn d_mem() -> u32 { 4096 }
fn d_mcver() -> String { String::new() }
fn d_true() -> bool { true }

impl Default for Config {
    fn default() -> Self {
        Config {
            nickname: String::new(), server: String::new(),
            width: d_w(), height: d_h(), fullscreen: false,
            memory_mb: d_mem(), java_home_override: String::new(),
            java_client: false,
            mc_version: String::new(),
            relay_addr: String::new(),
            lan_invite: true,
            skin_model: String::new(),
        }
    }
}

impl Config {
    pub fn load(p: &Path) -> Config {
        match std::fs::read_to_string(p) {
            Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
            Err(_) => Config::default(),
        }
    }
    pub fn save(&self, p: &Path) {
        if let Some(par) = p.parent() { crate::util::mkdir_p(par); }
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(p, s);
        }
    }
}
