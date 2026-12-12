# java-client — HorizonCore (Fabric-мод, план B)

Перформанс-мод для Minecraft Java 26.3: свой рендерер мира, свой свет, свои тики, Rust-ядра через Panama FFM, скины ely.by. Дорожная карта: [docs/ROADMAP_java_client.md](../docs/ROADMAP_java_client.md).

## Структура

- `src/main/java/com/horizon/core/` — entry-класс (`HorizonCore`), мост к Rust-ядрам (`NativeBridge`, FFM)
- `src/main/java/com/horizon/core/mixin/` — миксины (этапы 2–4)
- `src/main/resources/` — `fabric.mod.json`, `horizoncore.mixins.json`
- `../kernels/` — Rust-крейт `horizon-kernels` (cdylib): мешер + шум

## Сборка

Пины первой сборки (2026-12-12): MC **26.3**, Loader **0.20.1**, Loom **1.19.7** (плагин `net.fabricmc.fabric-loom`).
MC 26.1+ распространяется без обфускации (`client_mappings` в version json нет) — Yarn-маппингов для 26.x не существует, remap-стадия не нужна: `implementation` вместо `modImplementation`. Loom 1.20.x требует заполненный конфиг `mappings` и для 26.x не подходит.

Требуется JDK 25 (минимум 22 — стабильный Panama FFM); сам MC 26.3 требует Java 25 (`java-runtime-epsilon`, major 25).

```
cd java-client && gradle build
```

Нативы `horizon_kernels.so/.dll` собираются из `kernels/` (`cargo build --release`) и раскладываются launcher21 в `natives/`.

### Инструменты песочницы (постоянные пути)

- Gradle 9.9.4 — `/home/z/my-project/tools/gradle-9.9.4/`
- JDK 25.0.5.1 (Temurin, полный JDK с `javac`) — `/home/z/my-project/tools/jdk-25.0.5.1+2/`
- Кэш зависимостей — `GRADLE_USER_HOME=/home/z/my-project/tools/gradle-home`
- Rust 1.100.1 — `RUSTUP_HOME=/home/z/my-project/tools/rustup`, `CARGO_HOME=/home/z/my-project/tools/cargo` (бинарник в `tools/cargo/bin`)
