# SYNC-INSTRUCTIONS-v5.3.0 — как синхронизировать GitHub с исходниками v5.3.0

## Что где
- `launcher221-source-v5.3.0.tar.gz` — ПОЛНОЕ дерево v5.3.0 (все 92 файла).
- `launcher221-v5.3.0.patch` — полный diff поверх `8ea66ac` (текущий main).

## Вариант 1 (рекомендуется): локальный git apply
```
git clone https://github.com/lilpeepfan992/launcher221.git
cd launcher221
git apply --stat ../launcher221-v5.3.0.patch      # превью
git apply ../launcher221-v5.3.0.patch             # применить
git add -A
git commit -m "v5.3.0: fix launch of ALL versions (auto-JRE 8/17/21/25, legacy
classpath/args/assets), Modrinth modpacks + isolated instances, multiplayer
relay + LAN UPnP, friends chat, HorizonCore 0.1.0 embedded"
git push origin main
```
Если `git apply` ругается на пробелы: `git apply --3way ../launcher221-v5.3.0.patch`.

## Вариант 2: поверх распакованного дерева
```
tar xzf launcher221-source-v5.3.0.tar.gz
cp -r launcher221/.  <ваш локальный клон>/
cd <клон> && git add -A && git commit -m "v5.3.0" && git push origin main
```

## Что вошло (92 файла, +9944/−749)
- src/ — java_runtime.rs (авто-JRE), mojang.rs (legacy-библиотеки +
  virtual-ассеты), java_launch.rs (-cp/java.library.path/legacy-шаблон,
  JVM-профили, HorizonCore), instances.rs/modpacks.rs/mp.rs (новые),
  core.rs/config.rs/paths.rs/ui.rs/main.rs/catalog.rs/loaders.rs —
  инстансы, вкладки Modpacks/Multiplayer/Friends, job-каналы.
- horizoncore_jar.rs — встроенный jar HorizonCore 0.1.0+mc26.3 (b64),
  java-client/ — исходники мода (build.gradle: java-common в sourceSets,
  NativeBridge.java перенесён в java-common), java-common/, java-server/.
- relay/ — horizon-relay (Cargo.toml, src/main.rs, README.md).
- scripts/ — генераторы встроенных ресурсов, docs/ — ROADMAP (статус v5.3.0),
  RELEASE_NOTES-v5.2.0/5.2.1/5.3.0, .github/workflows.

## Сборка пакетов из исходников
```
cargo build --release                                   # linux launcher
cargo zigbuild --release --target x86_64-pc-windows-gnu # windows launcher
cd kernels && cargo build --release && cargo zigbuild --release \
  --target x86_64-pc-windows-gnu                        # Rust-ядра (cdylib)
cd java-client && gradle build -x test                  # HorizonCore jar
python3 scripts/gen_horizoncore_module.py java-client/build/libs/horizoncore-0.1.0+mc26.3.jar
cd relay && cargo build --release                       # horizon-relay
```
Windows-сборка требует zig (cargo-zigbuild) — mingw не нужен.
