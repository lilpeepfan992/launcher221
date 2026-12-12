# java-client — HorizonCore (Fabric-мод, план B)

Перформанс-мод для Minecraft Java 26.3: свой рендерер мира, свой свет, свои тики, Rust-ядра через Panama FFM, скины ely.by. Дорожная карта: [docs/ROADMAP_java_client.md](../docs/ROADMAP_java_client.md).

## Структура

- `src/main/java/com/horizon/core/` — entry-класс (`HorizonCore`), мост к Rust-ядрам (`NativeBridge`, FFM)
- `src/main/java/com/horizon/core/mixin/` — миксины (этапы 2–4)
- `src/main/resources/` — `fabric.mod.json`, `horizoncore.mixins.json`
- `../kernels/` — Rust-крейт `horizon-kernels` (cdylib): мешер + шум

## Сборка

Требуется JDK 25 (минимум 22 — стабильный Panama FFM).

```
cd java-client && gradle build
```

Версии Loom/Yarn/Loader помечены `PIN` в `gradle.properties` — пинуются при первой сборке под 26.3. Нативы `horizon_kernels.dll/.so` собираются из `kernels/` (`cargo build --release`) и раскладываются launcher21 в `natives/`.
