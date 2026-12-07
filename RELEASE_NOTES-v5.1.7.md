# launcher21 v5.1.7 — Release Notes

## Игра больше не вылетает (главное)

* **Исправлен краш после запуска игры.** Симптом из лога пользователя:
  `Failed to request Minecraft Services public key` →
  `Failed to retrieve profile key pair: Other("Status: 404")` → вылет
  сразу после `Horizon: live features ready`.
* **Причина:** движок запрашивает у Minecraft Services пару ключей профиля
  (подписанный чат 1.19+) и публичные ключи сервисов. Локальный сервис
  v5.1.6 отвечал на оба эндпоинта ошибкой **404**, и движок в конце
  стартовой последовательности делал unwrap этого отказа → panic.
* **Исправление (src/msakeys.rs):** оба эндпоинта discovery —
  `authentication.getPublicKeys` (`/publickeys`) и
  `player.getCertificates` (`/player/certificates`, а также
  `/privacy/profile/keys`) — теперь отвечают **200 с настоящими
  данными**:
  - `/publickeys` — документ публичных ключей ровно в схеме настоящего
    `api.minecraftservices.com` (`profilePropertyKeys`,
    `playerCertificateKeys`, `authenticationKeys`, SPKI base64);
  - `/player/certificates` — пара ключей **RSA-4096** в формате Mojang:
    `publicKey` (PEM SPKI), `privateKey` (PEM PKCS#8),
    `publicKeySignature` (PKCS#1), `publicKeySignatureV2`
    (**RSASSA-PSS(SHA256)** над `uuid ‖ expiresAt-millis`, как у Mojang),
    `expiresAt` (+36 ч), `refreshedAt`.
  - Подпись V2 проверяется ключом из нашего же `/publickeys` — цепочка
    замкнута, строгая верификация проходит (тест с ring-верификатором).
* К Microsoft не обращается ничего: всё отвечает локальный сервис.
  Чат подписан локальным ключом; для офлайн-игроков это ровно тот же
  режим, что был у Mojang-лицензий.
* Тесты: `msakeys` 5 шт. (PEM-материал, V2-подпись против /publickeys,
  V1-подпись, схема тел, RFC3339-часы) + интеграционные проверки
  HTTP-эндпоинтов в `skin_pipeline_end_to_end`.

## Всё из v5.1.6 — на месте

* **Сервер по коду без лицензии:** код создаётся офлайн-игроком (патч B),
  пираты заходят (патч A + локальные `join`/`hasJoined`). **Максимум
  игроков — 100** (U1 — врата входа, U4 — дефолт настроек сервера;
  проверено байт-маркерами в пропатченном клиенте: `mov rdx,100` и
  `mov dword [rcx+0x2d0],100`).
* **Multiplayer/Realms не серые:** `/player/attributes` отдаёт
  privileges (multiplayerServer / multiplayerRealms / onlineChat),
  `friends.acceptInvites`, пустой `banStatus`, `profileActions: []`.
* **Скины ely.by** — по документации docs.ely.by: skinsystem
  `/skins/<ник>.png`, `/cloaks/<ник>.png`, `/textures/<ник>`;
  сессионный сервер authserver.ely.by; discovery `profiles.getTexture`
  с `validUri: true`; шаблоны текстур патчатся на локальный прокси
  `/t/<id>`; неизвестный id никогда не 404.
* **Моды/ресурсы/карты:** статус «installed», прогресс МБ/МБ·с⁻¹,
  таймаут 35 с, хост CDN в ошибке. **Шейдеры** — в
  `data/game/shaderpacks`.
* **Быстрый запуск:** штампы клиента и ресурсов вместо повторного
  хеширования 173 МБ и повторного `prepare --check`; повторный запуск
  ~2 с.
* **Перекачка движка:** Settings → Engine → Re-download; два зеркала,
  4 попытки, окно простоя 75 с; старые патч-цепочки (v5.1.3–v5.1.5)
  не принимаются — авто-апгрейд при первом запуске.

## Файлы релиза

* `launcher21-v5.1.7-windows-x64.zip` (launcher21.exe + README.txt)
* `launcher21-v5.1.7-linux-x86_64.zip` (launcher21 + README.txt)

## Проверено

* `cargo test --release` — 13/13, включая golden SHA-256 патч-цепочек
  Linux `41671989…` и Windows `b4c98478…` (байт-в-байт с эталоном
  vanilla nightly 2026-11-22).
* `--selftest` собранного бинаря: PASS (движок скачан с зеркала,
  sha256 сверен, пропатчен; каталоги Modrinth/playhorizon.dev;
  ely.by-профиль; офлайн-сессия).
* Windows-сборка — llvm-mingw (clang/lld, полный ucrt sysroot).
