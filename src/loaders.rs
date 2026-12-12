// loaders.rs — Fabric / Forge / OptiFine pre-install (independent page)
use crate::core::*;
use crate::net::Net;
use crate::util::*;
use crate::core::SharedCore;

fn loader_mut<'a>(c: &'a mut Core, id: &str) -> &'a mut LoaderInfo {
    match id { "fabric" => &mut c.fabric, "forge" => &mut c.forge, _ => &mut c.optifine }
}

pub fn scan_installed(core: &SharedCore) {
    let loaders_dir = core.lock().unwrap().paths.loaders_dir.clone();
    let mut fabric_installed = false; let mut fabric_ver = String::new();
    if let Some(b) = read_text(&loaders_dir.join("fabric/installed.json")) {
        if let Ok(j) = serde_json::from_str::<serde_json::Value>(&b) {
            fabric_installed = true;
            fabric_ver = j.get("version").and_then(|v| v.as_str()).unwrap_or("").to_string();
        }
    } else if loaders_dir.join("fabric/profile.json").is_file() {
        fabric_installed = true;
    }
    let mut forge_installed = false; let mut forge_ver = String::new();
    if let Some(b) = read_text(&loaders_dir.join("forge/installed.json")) {
        if let Ok(j) = serde_json::from_str::<serde_json::Value>(&b) {
            forge_installed = true;
            forge_ver = j.get("version").and_then(|v| v.as_str()).unwrap_or("").to_string();
        }
    }
    let mut c = core.lock().unwrap();
    if fabric_installed { c.fabric.installed = true; c.fabric.installed_ver = fabric_ver.clone();
        if c.fabric.status_line.is_empty() { c.fabric.status_line = format!("Установлен: fabric-loader {}", fabric_ver); } }
    if forge_installed { c.forge.installed = true; c.forge.installed_ver = forge_ver.clone();
        if c.forge.status_line.is_empty() { c.forge.status_line = format!("Установлен: forge {}", forge_ver); } }
}

pub fn job_check_loader(core: &SharedCore, net: &Net, id: &str) {
    {
        let mut c = core.lock().unwrap();
        loader_mut(&mut c, id).checking = true;
    }
    match id {
        "fabric" => {
            let mut done = false;
            if let Ok(body) = net.http_get(&format!("https://meta.fabricmc.net/v2/versions/loader/{}", MC_VERSION)) {
                if let Ok(j) = serde_json::from_slice::<serde_json::Value>(&body) {
                    if let Some(ver) = j.get(0).and_then(|v| v.pointer("/loader/version")).and_then(|v| v.as_str()) {
                        let mut c = core.lock().unwrap();
                        let li = loader_mut(&mut c, id);
                        li.checked = true; li.available = true; li.latest = ver.to_string();
                        li.status_line = format!("{} — доступен для {}", ver, MC_VERSION);
                        done = true;
                    }
                }
            }
            if !done { set_unavailable(core, id); }
        }
        "forge" => {
            let mut done = false;
            if let Ok(body) = net.http_get("https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml") {
                let text = String::from_utf8_lossy(&body).to_string();
                let mut best = String::new();
                let mut pos = 0usize;
                let want = format!("{}-", MC_VERSION);
                while let Some(p) = text[pos..].find("<version>") {
                    let abs = pos + p + "<version>".len();
                    let Some(e) = text[abs..].find("</version>") else { break };
                    let v = text[abs..abs + e].to_string();
                    if v.starts_with(&want) && !v.ends_with("-recommended") && !v.ends_with("-latest") { best = v; }
                    pos = abs + e;
                }
                if !best.is_empty() {
                    let mut c = core.lock().unwrap();
                    let li = loader_mut(&mut c, id);
                    li.checked = true; li.available = true; li.latest = best.clone();
                    li.status_line = format!("{} — доступен для {}", best, MC_VERSION);
                    done = true;
                }
            }
            if !done { set_unavailable(core, id); }
        }
        "optifine" => {
            let mut best = String::new();
            if let Ok(body) = net.http_get("https://optifine.net/downloads") {
                let text = String::from_utf8_lossy(&body).to_string();
                let want = format!("OptiFine_{}_ ", MC_VERSION);
                let alt = format!("OptiFine_{}_", MC_VERSION);
                for marker in [&want, &alt] {
                    if let Some(p) = text.find(marker) {
                        if let Some(e) = text[p..].find(".jar") {
                            best = text[p..p + e + 4].to_string();
                            break;
                        }
                    }
                }
            }
            let mut c = core.lock().unwrap();
            let li = loader_mut(&mut c, id);
            li.checked = true;
            if !best.is_empty() {
                li.available = true; li.latest = best.clone();
                li.status_line = format!("{} — доступен", best);
            } else {
                li.available = false;
                li.status_line = format!("Пока нет сборки для {} (OptiFine отстаёт от свежих версий)", MC_VERSION);
            }
        }
        _ => {}
    }
    {
        let mut c = core.lock().unwrap();
        loader_mut(&mut c, id).checking = false;
    }
    scan_installed(core);
}

fn set_unavailable(core: &SharedCore, id: &str) {
    let mut c = core.lock().unwrap();
    let li = loader_mut(&mut c, id);
    li.checked = true; li.available = false;
    li.status_line = "Сервер метаданных недоступен".into();
}

pub fn job_install_loader(core: &SharedCore, net: &Net, id: &str, echo: bool) {
    {
        let mut c = core.lock().unwrap();
        let li = loader_mut(&mut c, id);
        if li.installing { return; }
        li.installing = true; li.install_progress = 0.0; li.error.clear();
    }
    let (ok, err, okmsg) = match id {
        "fabric" => install_fabric(core, net),
        "forge" => install_forge(core, net),
        _ => install_optifine(core, net),
    };
    let loader_name = { let mut c = core.lock().unwrap(); loader_mut(&mut c, id).name.clone() };
    let mut c = core.lock().unwrap();
    {
        let li = loader_mut(&mut c, id);
        li.installing = false;
        if ok {
            li.installed = true; li.install_progress = 1.0;
            li.status_line = okmsg.clone();
        } else {
            li.error = err.clone();
        }
    }
    if ok {
        if echo { println!("{}", okmsg); }
        c.say(&okmsg);
    } else {
        c.say(&format!("Ошибка установки {}: {}", loader_name, err));
    }
}

pub(crate) fn maven_rel_path(name: &str) -> String {
    let parts: Vec<&str> = name.split(':').collect();
    if parts.len() < 3 { return String::new(); }
    let g = parts[0].replace('.', "/");
    let mut file = format!("{}-{}", parts[1], parts[2]);
    if parts.len() >= 4 { file += &format!("-{}", parts[3]); }
    file += ".jar";
    format!("{}/{}/{}/{}", g, parts[1], parts[2], file)
}
fn maven_url_for(base: &str, name: &str) -> String {
    let mut b = if base.is_empty() { "https://repo1.maven.org/maven2/".into() } else { base.to_string() };
    if !b.ends_with('/') { b.push('/'); }
    format!("{}{}", b, maven_rel_path(name))
}

pub(crate) fn install_fabric(core: &SharedCore, net: &Net) -> (bool, String, String) {
    let ver = core.lock().unwrap().fabric.latest.clone();
    let mut ver = ver;
    if ver.is_empty() {
        if let Ok(body) = net.http_get(&format!("https://meta.fabricmc.net/v2/versions/loader/{}", MC_VERSION)) {
            if let Ok(j) = serde_json::from_slice::<serde_json::Value>(&body) {
                if let Some(v) = j.get(0).and_then(|x| x.pointer("/loader/version")).and_then(|v| v.as_str()) {
                    ver = v.to_string();
                }
            }
        }
    }
    if ver.is_empty() { return (false, "нет версии Fabric".into(), String::new()); }
    let purl = format!("https://meta.fabricmc.net/v2/versions/loader/{}/{}/profile/json", MC_VERSION, ver);
    let body = match net.http_get(&purl) { Ok(b) => b, Err(e) => return (false, format!("не удалось получить профиль: {}", e), String::new()) };
    let prof: serde_json::Value = match serde_json::from_slice(&body) { Ok(v) => v, Err(_) => return (false, "битый профиль".into(), String::new()) };
    let (loaders_dir, libs_dir) = { let c = core.lock().unwrap(); (c.paths.loaders_dir.clone(), c.paths.libs.clone()) };
    let fdir = loaders_dir.join("fabric");
    mkdir_p(&fdir);
    let _ = write_file(&fdir.join("profile.json"), &body);
    let libs = prof.get("libraries").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let total = libs.len().max(1);
    for (done, l) in libs.iter().enumerate() {
        let name = l.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let base = l.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let rel = maven_rel_path(&name);
        if rel.is_empty() { continue; }
        let dest = libs_dir.join(&rel);
        if !dest.is_file() {
            let url = maven_url_for(&base, &name);
            if let Err(e) = net.http_download(&url, &dest, &name, &|_,_|{}) {
                return (false, format!("не скачалась библиотека {}: {}", name, e), String::new());
            }
        }
        let mut c = core.lock().unwrap();
        c.fabric.install_progress = (done + 1) as f32 / total as f32;
    }
    let mut mj = serde_json::json!({"version": ver.clone(), "profile": "profile.json"});
    let _ = &mut mj;
    let _ = write_text(&fdir.join("installed.json"), &mj.to_string());
    (true, String::new(), format!("Fabric {} установлен — выберите Fabric в списке версий", ver))
}

fn install_forge(core: &SharedCore, net: &Net) -> (bool, String, String) {
    let ver = core.lock().unwrap().forge.latest.clone();
    if ver.is_empty() { return (false, "нет версии Forge".into(), String::new()); }
    let jh = match crate::java::ensure_java(core, net) {
        Ok(j) => j, Err(e) => return (false, format!("нужна Java {}: {}", JAVA_MAJOR, e), String::new()),
    };
    let (loaders_dir, mc_dir, versions_dir) = {
        let c = core.lock().unwrap();
        (c.paths.loaders_dir.clone(), c.paths.mc.clone(), c.paths.versions.clone())
    };
    mkdir_p(&loaders_dir.join("forge"));
    let inst = loaders_dir.join("forge/forge-installer.jar");
    let url = format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{}/forge-{}-installer.jar", ver, ver);
    let core2 = core.clone();
    let prog = move |p: f64, _l: &str| {
        if let Ok(mut c) = core2.lock() {
            c.forge.install_progress = (p as f32) * 0.4;
            c.forge.status_line = "скачивание инсталлятора".into();
        }
    };
    if let Err(e) = net.http_download(&url, &inst, "forge installer", &prog) {
        return (false, format!("инсталлятор не скачался: {}", e), String::new());
    }
    if !versions_dir.join(format!("{}/{}.json", MC_VERSION, MC_VERSION)).is_file() {
        if !crate::mojang::fetch_version_json(core, net) { return (false, "нет JSON версии".into(), String::new()); }
    }
    {
        let mut c = core.lock().unwrap();
        c.forge.install_progress = 0.45;
        c.forge.status_line = "установка (скачиваются библиотеки Forge)".into();
    }
    let java_bin = jh.join(if cfg!(windows) { "bin/java.exe" } else { "bin/java" });
    let out = std::process::Command::new(&java_bin)
        .args(["-jar", inst.to_string_lossy().as_ref(), "--installClient"])
        .arg(&mc_dir)
        .output();
    let out = match out { Ok(o) => o, Err(e) => return (false, format!("не удалось запустить инсталлятор: {}", e), String::new()) };
    if !out.status.success() {
        return (false, format!("инсталлятор завершился с кодом {} {}",
            out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).chars().take(200).collect::<String>()), String::new());
    }
    let fdir = versions_dir.join(format!("forge-{}", ver));
    let mut fjson = fdir.join(format!("forge-{}.json", ver));
    if !fjson.is_file() {
        let mut found = false;
        for n in list_dir(&fdir) {
            if n.ends_with(".json") { fjson = fdir.join(n); found = true; }
        }
        if !found { return (false, "профиль установки не найден".into(), String::new()); }
    }
    let mj = serde_json::json!({"version": ver.clone(), "json_path": fjson.to_string_lossy()});
    let _ = write_text(&loaders_dir.join("forge/installed.json"), &mj.to_string());
    (true, String::new(), format!("Forge {} установлен — выберите Forge в списке версий", ver))
}

fn install_optifine(core: &SharedCore, net: &Net) -> (bool, String, String) {
    let name = core.lock().unwrap().optifine.latest.clone();
    if name.is_empty() {
        return (false, format!("Нет сборки для {}", MC_VERSION), String::new());
    }
    let page = match net.http_get(&format!("https://optifine.net/adloadx?f={}", url_encode(&name))) {
        Ok(p) => p, Err(_) => return (false, "optifine.net недоступен".into(), String::new()),
    };
    let text = String::from_utf8_lossy(&page).to_string();
    let Some(pos) = text.find("downloadx?f=") else {
        return (false, "не удалось найти ссылку скачивания".into(), String::new());
    };
    let Some(end) = text[pos..].find('"') else {
        return (false, "не удалось найти ссылку скачивания".into(), String::new());
    };
    let link = format!("https://optifine.net/{}", &text[pos..pos + end]);
    let mods_dir = core.lock().unwrap().paths.mods_dir.clone();
    mkdir_p(&mods_dir);
    let dest = mods_dir.join(&name);
    match net.http_download(&link, &dest, &name, &|_,_|{}) {
        Ok(()) => (true, String::new(), "OptiFine jar в game/mods — работает в Java-режиме".into()),
        Err(e) => (false, format!("ошибка скачивания: {}", e), String::new()),
    }
}

pub fn job_remove_loader(core: &SharedCore, id: &str) {
    let loaders_dir = core.lock().unwrap().paths.loaders_dir.clone();
    match id {
        "fabric" => {
            remove_file(&loaders_dir.join("fabric/installed.json"));
            remove_file(&loaders_dir.join("fabric/profile.json"));
            let mut c = core.lock().unwrap();
            c.fabric.installed = false; c.fabric.installed_ver.clear(); c.fabric.status_line.clear();
        }
        "forge" => {
            remove_file(&loaders_dir.join("forge/installed.json"));
            let mut c = core.lock().unwrap();
            c.forge.installed = false; c.forge.installed_ver.clear(); c.forge.status_line.clear();
        }
        _ => {}
    }
}
