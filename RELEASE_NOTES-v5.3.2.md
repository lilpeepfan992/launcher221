# launcher21 v5.3.2 — Skins: live updates + slim arms

Дата: 2026-12-13
Ветка: поверх v5.3.1 (патч-цепочка G не менялась, золотые хэши те же)

## Что сделано

### 1. Скины обновляются «живьём» (TTL кэша текстур)
Проблема: текстура скина (свой и чужие, ely.by) скачивалась один раз и
раздавалась из `data/skins/cache` бесконечно — смена скина на сайте ely.by
никогда не доезжала до игры, пока не сотрёшь кэш руками.

Решение (`src/skinsrv.rs`):
- хиты кэша живут 6 часов (`TEXTURE_TTL = 6*3600`); устаревший png
  перезапрашивается best-effort: если ely.by недоступен — остаётся прежняя
  копия (offline-безопасность сохранена);
- превью скина в лаунчере перезапрашивает профиль раз в 10 минут
  (`src/core.rs::refresh_skin`, `paths::file_stale`);
- хелпер `paths::file_stale(path, secs)` + тестовый `paths::file_backdate`.

### 2. Slim-руки (Alex) для локальных скинов
Проблема: движок берёт модель рук ИЗ МЕТАДАННЫХ профиля (`metadata.model`),
а не из формы png. Локальный slim-пнг рисовался руками Стива.

Решение:
- `util::skin_model_detect(png)` — авто-детект по прозрачности пикселя
  (54,20) (для HD 128x128 — (108,40)); 64x32 всегда standard;
- разрешение модели в `skinsrv.rs::textures_value`: локальный скин ->
  явный override из конфига -> авто-детект -> standard; ely.by-скин ->
  метаданные ely.by -> override -> standard;
- `cfg.skin_model` (""=auto / "standard" / "slim") + селектор модели в
  панели Skin (ui.rs, `Action::SetSkinModel`);
- применение скина теперь пишет в лог определённую модель.

### 3. Превью всего скина + «что реально активно»
Панель Skin показывает целую текстуру (пиксель-в-пиксель, NEAREST) и строку
`Active: ...` — какой источник сейчас активен (свой файл / ely.by-скин
ника) и разрешение.

### 4. Фикс редкого «Invalid profile public key signature» (msakeys)
Тело /player/certificates вычисляло подпись V2 и поле expiresAt двумя
отдельными вызовами времени: при пересечении границы секунды они расходились
на 1с и движок отвергал свежевыданный ключ. Теперь expires_seconds() берётся
ОДИН раз и идёт и в подпись, и в поле тела (в т.ч. это убрало флейк теста
v2_signature_*). Добавлены тесты: certificates_body_expires_match_the_v2_signature,
round-trip iso_to_unix_seconds.

### 5. «Browse...» в панели Skin
Выбор png файловым диалогом (kind=7 SKIN_PICK, фильтр *.png) вместо ручного
ввода пути; битые/нестандартные файлы диагностирует Skin check
(`job_skin_check`, раздел 2b) вместо молчаливого фейла.

## Тесты
- 12 новых юнит-тестов (вкл. msakeys): `util::skin_model_tests` (6), `skinsrv::texture_ttl_tests` (4)
  — slim/standard/64x32/HD128/garbage; fresh-кэш не ходит в сеть; stale+хост
  недоступен -> копия сохранена; stale+живой хост -> перезапрос; miss-маркер.
- `cargo test`: 36 passed (25 старых + 11 новых).
- selftest (Linux release): PASSED.

## Сборка
- Linux: `cargo build --release` -> launcher21 (12.3 MB)
- Windows: `cargo build --release --target x86_64-pc-windows-gnullvm`
  (llvm-mingw 20240917) -> launcher21.exe (9.0 MB)
- Пакеты: `launcher21-windows-x64-v5.3.2.zip` (launcher21.exe +
  horizon-relay.exe + README.txt + data/kernels/horizon_kernels.dll),
  `launcher21-linux-x86_64-v5.3.2.tar.gz` (launcher21 + horizon-relay +
  README.txt). horizon-relay и kernels.dll не менялись — взяты из v5.3.1.

## Изменённые файлы
- `Cargo.toml` — версия 5.3.2
- `src/core.rs` — LAUNCHER_VERSION, skin_full_rgba, refresh_skin (re-fetch 10 мин),
  job_skin_check 2b (валидация локального скина), apply-skin пишет модель
- `src/skinsrv.rs` — TEXTURE_TTL + revalidation, model resolution, тесты
- `src/ui.rs` — skin preview, Model selector, Browse (SKIN_PICK), SetSkinModel
- `src/paths.rs` — file_stale / file_backdate
- `src/util.rs` — skin_model_detect
- `src/config.rs` — cfg.skin_model
- `src/msakeys.rs` — единый expires_seconds() для подписи V2 и expiresAt тела
- `pkg/README.txt` — секция 5.3.2
- этот файл
