launcher21 v5.1.6 — исходный код (Rust)

Сборка Linux:
  cargo build --release           (получите target/release/launcher21)

Сборка Windows (кросс-сборка из Linux):
  rustup target add x86_64-pc-windows-gnu
  apt install gcc-mingw-w64-x86-64-win32 binutils-mingw-w64-x86-64 mingw-w64-x86-64-dev mingw-w64-x86-64-common gcc-mingw-w64-base
  (.cargo/config.toml уже задаёт линкер; поправьте путь при необходимости)
  cargo build --release --target x86_64-pc-windows-gnu

Кратко о модулях (src/):
  main.rs         точка входа: GUI / --selftest / --headless
  ui.rs           интерфейс (eframe/egui), окно 1000x640 по центру, шрифт Minecraft Rus
  core.rs         состояние и потоки задач
  mojang.rs       загрузка файлов игры (клиент/сервер/ассеты/библиотеки, SHA-1)
  java.rs         JDK 25 (Adoptium) — скачивание и распаковка
  engine.rs       horizon-prepare (--check/--prepare) и запуск клиента (--session-stdin), Java-режим
  engine_patch.rs патчи движка Horizon: лимит 100 игроков, офлайн-сессии по коду,
                  скины ely.by (GOLD-хеши пропатченного клиента)
  github.rs       провайдер движка: скачивание архивов из engine/ этого репозитория,
                  проверка sha256, автопочинка повреждённых файлов
  skinsrv.rs      локальный HTTP-прокси скинов/плащей (ely.by + textures.minecraft.net),
                  /texture/<id> и /profile/<name>, лимит 100 игроков, офлайн-сессии
  session.rs      вход ely.by без пароля + offline UUID (MD5)
  catalog.rs      каталоги контента: моды/шейдеры .hmod (playhorizon.dev),
                  карты (CurseForge), ресурспаки (Modrinth); только Java 26.3
  loaders.rs      предустановка Fabric / Forge / OptiFine
  net.rs          HTTP (ureq + rustls, корневые сертификаты вшиты)

Ассеты (шрифт, иконки, баннер) вшиты в src/assets_b64.rs (base64);
build.rs декодирует их в OUT_DIR/assets при сборке — репозиторий text-only.

Движок Horizon (engine/) коммитится в этот репозиторий автоматически
воркфлоу .github/workflows/sync-engine.yml (скачивает nightly-архивы
с dl.playhorizon.dev, проверяет sha256 и делает коммит).
