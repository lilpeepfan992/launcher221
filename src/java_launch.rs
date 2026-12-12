// java_launch.rs — Java-клиент: ванильный MC 26.3 + Fabric Loader + HorizonCore.
// Этап 1 миграции на Java (docs/ROADMAP_java_client.md): тот же launcher21, но вместо
// Rust-движка Horizon запускается настоящий Minecraft через KnotClient.
// Скины/аутентификация ely.by — через authlib-injector (javaagent, редирект Yggdrasil).
use crate::core::*;
use crate::core::SharedCore;
use crate::net::Net;
use crate::util::*;
use serde_json::Value;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const AUTHLIB_META: &str = "https://authlib-injector.yushi.moe/artifact/latest.json";

/// Fabric Loader установлен? Возвращает сохранённую версию или None.
pub fn fabric_installed(core: &SharedCore) -> Option<String> {
    let dir = { let c = core.lock().unwrap(); c.paths.loaders_dir.join("fabric") };
    if let Some(b) = read_text(&dir.join("installed.json")) {
        if let Ok(j) = serde_json::from_str::<Value>(&b) {
            let v = j.get("version").and_then(|v| v.as_str()).unwrap_or("").to_string();
            return Some(if v.is_empty() { "?".into() } else { v });
        }
    }
    if dir.join("profile.json").is_file() { return Some("profile.json".into()); }
    None
}

/// Распаковать вшитый HorizonCore jar в game/mods (обновляет при смене версии,
/// подчищает старые версии мода). Возвращает путь к jar.
pub fn ensure_horizoncore(core: &SharedCore) -> Result<PathBuf, String> {
    let mods_dir = { let c = core.lock().unwrap(); c.paths.mods_dir.clone() };
    mkdir_p(&mods_dir);
    let current = format!("horizoncore-{}.jar", crate::horizoncore_jar::HC_VERSION);
    for n in list_dir(&mods_dir) {
        if n.starts_with("horizoncore-") && n.ends_with(".jar") && n != current {
            remove_file(&mods_dir.join(&n));
            say(core, &format!("Removed old HorizonCore: {}", n));
        }
    }
    let dest = mods_dir.join(&current);
    if dest.is_file() && sha256_of_file(&dest) == crate::horizoncore_jar::HC_SHA256 {
        return Ok(dest);
    }
    let data = crate::util::b64_decode(crate::horizoncore_jar::HC_JAR_B64);
    if data.is_empty() { return Err("embedded HorizonCore jar is empty".into()); }
    let got = sha256_bytes(&data);
    if got != crate::horizoncore_jar::HC_SHA256 {
        return Err(format!("embedded HorizonCore checksum mismatch ({} != {})",
            &got[..16.min(got.len())], &crate::horizoncore_jar::HC_SHA256[..16]));
    }
    if !write_file(&dest, &data) { return Err(format!("cannot write {}", dest.display())); }
    say(core, &format!("HorizonCore {} installed to game/mods", crate::horizoncore_jar::HC_VERSION));
    Ok(dest)
}

/// authlib-injector: свежая версия по latest.json, sha256-проверка, кэш в data/cache.
fn ensure_authlib(core: &SharedCore, net: &Net) -> Result<PathBuf, String> {
    let dir = { let c = core.lock().unwrap(); c.paths.cache.join("authlib-injector") };
    mkdir_p(&dir);
    let meta = net.http_get(AUTHLIB_META).map_err(|e| format!("latest.json: {}", e))?;
    let j: Value = serde_json::from_slice(&meta).map_err(|e| format!("latest.json parse: {}", e))?;
    let url = j.get("download_url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let sha = j.pointer("/checksums/sha256").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if url.is_empty() { return Err("no download_url".into()); }
    let fname = url.rsplit('/').next().unwrap_or("authlib-injector.jar").to_string();
    let dest = dir.join(&fname);
    if !dest.is_file() || (!sha.is_empty() && sha256_of_file(&dest) != sha) {
        net.http_download(&url, &dest, "authlib-injector", &|_,_|{})
            .map_err(|e| format!("download: {}", e))?;
        if !sha.is_empty() && sha256_of_file(&dest) != sha {
            remove_file(&dest);
            return Err("authlib-injector sha256 mismatch".into());
        }
    }
    Ok(dest)
}

/// Распаковать .so/.dll/.dylib из natives-jar в каталог (flatten, для java.library.path).
fn extract_natives(jar: &Path, outdir: &Path) -> Result<usize, String> {
    use std::io::Read;
    let f = std::fs::File::open(jar).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let mut n = 0usize;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| e.to_string())?;
        let name = e.name().to_string();
        if name.ends_with('/') { continue; }
        let fname = name.rsplit('/').next().unwrap_or(&name).to_string();
        if !(fname.ends_with(".so") || fname.ends_with(".dll") || fname.ends_with(".dylib")) { continue; }
        let mut buf = Vec::new();
        e.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        if write_file(&outdir.join(&fname), &buf) { n += 1; }
    }
    Ok(n)
}

fn sub(s: &str, m: &[(&str, String)]) -> String {
    let mut out = s.to_string();
    for (k, v) in m {
        let tk = format!("${{{}}}", k);
        if out.contains(&tk) { out = out.replace(&tk, v); }
    }
    out
}

fn push_value(args: &mut Vec<String>, v: &Value, m: &[(&str, String)]) {
    match v {
        Value::String(s) => args.push(sub(s, m)),
        Value::Array(a) => {
            for x in a {
                if let Some(s) = x.as_str() { args.push(sub(s, m)); }
            }
        }
        _ => {}
    }
}

pub struct JavaPlan {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub logp: PathBuf,
    pub version_name: String,
    pub main_class: String,
}

/// Собрать полную команду запуска: classpath (ванильные библиотеки + fabric),
/// jvm-аргументы из version json (правила по ОС/архитектуре), KnotClient,
/// authlib-injector для ely.by, игровые аргументы с подстановками.
pub fn build_plan(core: &SharedCore, net: &Net, sess: &SessionInfo,
                  java_home: &Path) -> Result<JavaPlan, String> {
    let (versions_dir, libs_dir, assets_dir, game_dir, logs_dir, loaders_dir,
         mem, w, h, fullscreen, server) = {
        let c = core.lock().unwrap();
        (c.paths.versions.clone(), c.paths.libs.clone(), c.paths.assets.clone(),
         c.paths.game_dir.clone(), c.paths.logs_dir.clone(), c.paths.loaders_dir.clone(),
         c.cfg.memory_mb, c.cfg.width, c.cfg.height, c.cfg.fullscreen,
         c.cfg.server.trim().to_string())
    };
    let vjson = crate::mojang::version_json_path(core);
    let bytes = read_file(&vjson).ok_or("version json unreadable")?;
    let vj: Value = serde_json::from_slice(&bytes).map_err(|e| format!("version json: {}", e))?;
    let fp: Option<Value> = read_text(&loaders_dir.join("fabric/profile.json"))
        .and_then(|s| serde_json::from_str(&s).ok());
    if fp.is_none() {
        return Err("профиль Fabric не найден (loaders/fabric/profile.json) — переустановите Fabric".into());
    }
    let os = os_name();
    let windows = cfg!(windows);
    let sep = if windows { ";" } else { ":" };

    let main_class = fp.as_ref()
        .and_then(|f| f.get("mainClass").and_then(|v| v.as_str()))
        .or_else(|| vj.get("mainClass").and_then(|v| v.as_str()))
        .unwrap_or("net.minecraft.client.main.Main").to_string();
    let version_name = fp.as_ref()
        .and_then(|f| f.get("id").and_then(|v| v.as_str()))
        .map(|s| s.to_string())
        .unwrap_or_else(|| MC_VERSION.to_string());

    // --- natives dir (+ подкаталоги из jvm-аргументов json)
    let natives_dir = versions_dir.join(format!("{}/natives", MC_VERSION));
    for d in ["", "java", "lwjgl", "jna", "netty"] {
        let p = if d.is_empty() { natives_dir.clone() } else { natives_dir.join(d) };
        mkdir_p(&p);
    }

    // --- classpath: клиент + ванильные библиотеки (по правилам ОС) + fabric-библиотеки
    let client_jar = versions_dir.join(format!("{}/{}.jar", MC_VERSION, MC_VERSION));
    if !client_jar.is_file() { return Err("клиентский jar 26.3 не найден".into()); }
    let mut cp: Vec<PathBuf> = vec![client_jar];
    let mut natives_jars: Vec<PathBuf> = vec![];
    let mut missing: Vec<String> = vec![];
    if let Some(libs) = vj.get("libraries").and_then(|v| v.as_array()) {
        for l in libs {
            let Some(name) = l.get("name").and_then(|v| v.as_str()) else { continue };
            if !crate::mojang::rule_allows_feat(l.get("rules"), os, None) { continue; }
            let Some(art) = l.pointer("/downloads/artifact") else { continue };
            let path = art.get("path").and_then(|v| v.as_str()).unwrap_or("");
            if path.is_empty() { continue; }
            let dest = libs_dir.join(path);
            if name.ends_with(&format!(":natives-{}", os)) { natives_jars.push(dest.clone()); }
            if !dest.is_file() { missing.push(path.to_string()); }
            cp.push(dest);
        }
    }
    if let Some(f) = &fp {
        if let Some(libs) = f.get("libraries").and_then(|v| v.as_array()) {
            for l in libs {
                let Some(name) = l.get("name").and_then(|v| v.as_str()) else { continue };
                let rel = crate::loaders::maven_rel_path(name);
                if rel.is_empty() { continue; }
                let dest = libs_dir.join(&rel);
                if !dest.is_file() { missing.push(rel.clone()); }
                cp.push(dest);
            }
        }
    }
    if !missing.is_empty() {
        missing.truncate(5);
        return Err(format!("не хватает библиотек ({}): {} — переустановите Fabric / подготовку",
            missing.len(), missing.join(", ")));
    }
    // нативы из natives-*.jar → natives/java (java.library.path)
    let mut nextracted = 0usize;
    for j in &natives_jars {
        match extract_natives(j, &natives_dir.join("java")) {
            Ok(n) => nextracted += n,
            Err(e) => say(core, &format!("Warning: natives {}: {}", j.display(), e)),
        }
    }
    if nextracted > 0 { say(core, &format!("Natives: {} файлов распаковано в versions/{}/natives", nextracted, MC_VERSION)); }

    let cp_str = cp.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>().join(sep);
    let asset_index = vj.get("assetIndex").and_then(|a| a.get("id"))
        .and_then(|v| v.as_str()).unwrap_or("").to_string();
    let version_type = vj.get("type").and_then(|v| v.as_str()).unwrap_or("release").to_string();

    let jm: Vec<(&str, String)> = vec![
        ("natives_directory", natives_dir.to_string_lossy().to_string()),
        ("launcher_name", LAUNCHER_NAME.to_string()),
        ("launcher_version", LAUNCHER_VERSION.to_string()),
        ("classpath", cp_str),
    ];
    let gm: Vec<(&str, String)> = vec![
        ("auth_player_name", sess.name.clone()),
        ("version_name", version_name.clone()),
        ("game_directory", game_dir.to_string_lossy().to_string()),
        ("assets_root", assets_dir.to_string_lossy().to_string()),
        ("assets_index_name", asset_index),
        ("auth_uuid", sess.uuid.clone()),
        ("auth_access_token", sess.token.clone()),
        ("clientid", LAUNCHER_NAME.to_string()),
        ("auth_xuid", "0".to_string()),
        ("version_type", version_type),
        ("resolution_width", w.to_string()),
        ("resolution_height", h.to_string()),
    ];

    // --- jvm-аргументы (до главного класса) и игровые (после) — строго раздельные векторы
    let mut jvm: Vec<String> = vec![format!("-Xmx{}M", mem)];
    if let Some(jvms) = vj.pointer("/arguments/jvm").and_then(|v| v.as_array()) {
        for a in jvms {
            match a {
                Value::Object(_) => {
                    if crate::mojang::rule_allows_feat(a.get("rules"), os, None) {
                        push_value(&mut jvm, a.get("value").unwrap_or(&Value::Null), &jm);
                    }
                }
                _ => push_value(&mut jvm, a, &jm),
            }
        }
    }
    if let Some(f) = &fp {
        if let Some(jvms) = f.pointer("/arguments/jvm").and_then(|v| v.as_array()) {
            for a in jvms { push_value(&mut jvm, a, &jm); }
        }
    }
    if sess.on_ely {
        match ensure_authlib(core, net) {
            Ok(p) => jvm.push(format!("-javaagent:{}={}", p.to_string_lossy(), crate::ely::AUTH_ROOT)),
            Err(e) => say(core, &format!("Warning: authlib-injector недоступен ({}), скины ely.by могут не загрузиться", e)),
        }
    }

    // --- игровые аргументы (идут ПОСЛЕ главного класса)
    let mut game: Vec<String> = vec![];
    let mut feats = serde_json::Map::new();
    feats.insert("has_custom_resolution".into(), Value::Bool(true));
    if !server.is_empty() { feats.insert("has_quick_plays_support".into(), Value::Bool(true)); }
    if let Some(games) = vj.pointer("/arguments/game").and_then(|v| v.as_array()) {
        for a in games {
            match a {
                Value::Object(_) => {
                    if crate::mojang::rule_allows_feat(a.get("rules"), os, Some(&feats)) {
                        push_value(&mut game, a.get("value").unwrap_or(&Value::Null), &gm);
                    }
                }
                _ => push_value(&mut game, a, &gm),
            }
        }
    }
    if !server.is_empty() { game.push(format!("--quickPlayMultiplayer={}", server)); }
    if fullscreen { game.push("--fullscreen".into()); }

    let java_bin = java_home.join(if windows { "bin/java.exe" } else { "bin/java" });
    if !java_bin.is_file() { return Err(format!("java не найден: {}", java_bin.display())); }
    let mut argv = vec![java_bin.to_string_lossy().to_string()];
    argv.extend(jvm);
    argv.push(main_class.clone());
    argv.extend(game);

    mkdir_p(&game_dir);
    mkdir_p(&logs_dir);
    let logp = logs_dir.join("minecraft-java.log");
    Ok(JavaPlan { argv, cwd: game_dir, logp, version_name, main_class })
}

/// Запуск процесса + мониторинг (тот же контракт, что у Rust-движка: game_child,
/// game_running, crash-состояние для панели UI).
pub fn launch(core: &SharedCore, plan: JavaPlan) -> bool {
    {
        let mut c = core.lock().unwrap();
        c.game_exit.clear();
        c.game_crashed = false;
        c.crash_report = None;
        c.crash_tail.clear();
    }
    let mut cmd = Command::new(&plan.argv[0]);
    cmd.args(&plan.argv[1..]);
    crate::util::no_window(&mut cmd);
    cmd.current_dir(&plan.cwd);
    if let Ok(f) = std::fs::File::create(&plan.logp) {
        let f2 = f.try_clone().ok();
        cmd.stdout(Stdio::from(f));
        match f2 {
            Some(f2) => { cmd.stderr(Stdio::from(f2)); }
            None => { cmd.stderr(Stdio::null()); }
        }
    } else {
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
    }
    say(core, "Запуск Minecraft (Java)...");
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => { say(core, &format!("Не удалось запустить java: {}", e)); return false; }
    };
    {
        let mut c = core.lock().unwrap();
        c.game_running = true;
        c.game_exit.clear();
        c.status = "Игра запущена — лаунчер можно свернуть".into();
        c.phase.clear();
        c.game_child = Some(child);
    }
    let mut code = 0i32;
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let exited;
        {
            let mut c = core.lock().unwrap();
            match c.game_child.as_mut() {
                Some(ch) => match ch.try_wait() {
                    Ok(Some(st)) => { code = st.code().unwrap_or(-1); exited = true; }
                    Ok(None) => { exited = false; }
                    Err(_) => { code = -1; exited = true; }
                },
                None => { code = -1; exited = true; }
            }
        }
        if exited {
            let mut c = core.lock().unwrap();
            c.game_child = None;
            c.game_running = false;
            if code == 0 {
                c.game_exit = "Игра завершилась".into();
                say(core, "Minecraft завершился штатно");
            } else {
                c.game_crashed = true;
                c.game_exit = format!("код {}", code);
                c.crash_tail = log_tail(&plan.logp, 25);
                say(core, &format!("Minecraft завершился с ошибкой (код {}). Лог: {}", code, plan.logp.display()));
            }
            break;
        }
    }
    true
}

fn log_tail(p: &Path, max: usize) -> Vec<String> {
    let Ok(f) = std::fs::File::open(p) else { return vec![] };
    let rd = std::io::BufReader::new(f);
    let mut lines: Vec<String> = vec![];
    for l in rd.lines().flatten() {
        lines.push(l);
        if lines.len() > 4096 { lines.remove(0); }
    }
    if lines.len() > max { lines.split_off(lines.len() - max) } else { lines }
}

/// Полный Java-режим: файлы игры → Java → Fabric (автоустановка) → HorizonCore →
/// сессия → план → запуск. Вызывается из job_play при cfg.java_client.
pub fn play_java(core: &SharedCore, net: &Net, no_run: bool) -> bool {
    say(core, "Java-клиент: проверка файлов MC 26.3...");
    if !crate::mojang::download_game_files_ex(core, net, false) { return false; }
    let jh = match crate::java::ensure_java(core, net) {
        Ok(j) => j,
        Err(e) => { say(core, &format!("Java: {}", e)); return false; }
    };
    say(core, &format!("Java {}: {}", JAVA_MAJOR, jh.display()));
    if fabric_installed(core).is_none() {
        say(core, "Fabric Loader не установлен — устанавливаю...");
        let (ok, err, _msg) = crate::loaders::install_fabric(core, net);
        if !ok { say(core, &format!("Ошибка установки Fabric: {}", err)); return false; }
        crate::loaders::scan_installed(core);
    }
    let fver = fabric_installed(core).unwrap_or_else(|| "?".into());
    if let Err(e) = ensure_horizoncore(core) { say(core, &format!("HorizonCore: {}", e)); return false; }
    let sess = crate::session::build_session(core, net);
    let plan = match build_plan(core, net, &sess, &jh) {
        Ok(p) => p,
        Err(e) => { say(core, &format!("Команда запуска: {}", e)); return false; }
    };
    set_progress(core, None);
    if no_run {
        say(core, &format!("Java-клиент готов (--no-run): Fabric {}, HorizonCore {}, главный класс {}",
            fver, crate::horizoncore_jar::HC_VERSION, plan.main_class));
        say(core, &format!("Файл версии: {} | лог: {}", plan.version_name, plan.logp.display()));
        for a in &plan.argv { say(core, &format!("  arg: {}", a)); }
        return true;
    }
    say(core, &format!("Запуск MC {} — Fabric {}, HorizonCore {}", MC_VERSION, fver, crate::horizoncore_jar::HC_VERSION));
    launch(core, plan)
}
