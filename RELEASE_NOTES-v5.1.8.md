# launcher21 v5.1.8 — Release Notes

## Второй краш найден и вылечен (главное)

* **Симптом из лога пользователя:** игра запускается, но в логе остаётся
  `Failed to retrieve profile key pair: Other("Malformed profile key pair response")`
  (появляется дважды — на старте и при входе в мир), и игра вылетает.
* **Причина.** v5.1.7 уже отвечал на эндпоинты ключей кодом 200, но телом
  в «плоской» форме настоящего `POST /player/certificates`
  (`publicKey` / `privateKey` / `refreshedAt` на верхнем уровне).
  Парсер движка — `horizon_client_render::auth::parse_certificates`
  (проверено по исходникам Horizon) — читает **вложенный** документ и
  падает на первом не найденном указателе:
  - `/keyPair/privateKey` и `/keyPair/publicKey` — ключи должны лежать
    внутри объекта `keyPair`;
  - `/refreshedAfter` — поле называется `refreshedAfter`, а не `refreshedAt`.
  Оба указателя в теле v5.1.7 отсутствовали → `parse_certificates`
  возвращал `None` → движок снова отвечал
  «Malformed profile key pair response».
* **Исправление (src/msakeys.rs):** тело `/player/certificates` и
  `/privacy/profile/keys` теперь содержит **обе формы сразу** — вложенную
  (`keyPair: { privateKey, publicKey }` + `refreshedAfter`) и плоскую
  (поля на верхнем уровне + `refreshedAt`) — плюс
  `publicKeySignatureV2`, `publicKeySignature`, `expiresAt` (+36 ч),
  `refreshedAfter` (+24 ч). Любой форк движка парсит такое тело, чат
  снова подписывается, вылета по этой причине больше нет.
* **Подпись V2 приведена к форме, которую движок реально проверяет.**
  В `secure_chat::ProfileKey::signed_by` подпись — это **SHA1withRSA**
  (PKCS#1 v1.5 над SHA-1) по `uuid ‖ expiresAt-millis ‖ SPKI-DER`,
  а не PSS-SHA256 по `uuid ‖ expiresAt`, как было в v5.1.7. Теперь
  `/publickeys` отдаёт тот же ключ, которым подписано — цепочка
  самосогласована: Horizon-хост, проверяющий ключ входящего игрока
  против своих сервисных ключей, принимает наш.
* **Зависимости:** `ring` заменён на `rsa = "0.9"` — ring 0.17 принципиально
  не умеет подписывать SHA-1, а `rsa` умеет (SHA1withRSA = `pkcs1v15`
  над `Sha1`; включён feature `oid` у `sha1`). Криптография осталась
  чистым Rust, никаких OpenSSL-зависимостей.
* `refreshedAfter` ставится на +24 ч (внутри 36-часового срока действия
  ключа): движок запрашивает обновление ключа на входе в мир, только
  когда срок подошёл, — не долбит запросами при каждом заходе.

## Проверено тестами

* В тестах появился **дословный порт парсера движка**
  (`parse_certificates` + его `parse_instant`) над реальным телом ответа:
  проверяются все указатели `/keyPair/*`, `/publicKeySignatureV2`,
  `/expiresAt`, `/refreshedAfter`, совпадение приватного и публичного
  ключа, длина подписи 512 байт (RSA-4096).
* Крипто-тесты: V1- и V2-подписи верифицируются `rsa`-верификатором
  SHA1withRSA против ключа из `/publickeys`.
* Схема тел: вложенная и плоская формы согласованы, `refreshedAfter` в
  будущем и внутри срока действия ключа.

## Всё из v5.1.7 и v5.1.6 — на месте

* Локальные ответы `session/join` и `session/hasJoined` (вход по коду без
  лицензии), `player/attributes` (кнопки Multiplayer/Realms активны),
  профили и текстуры ely.by, карта/каталог с поиском и кнопкой-кубиком.
* К Microsoft и Mojang лаунчер по-прежнему не обращается: всё отдаёт
  локальный сервис `127.0.0.1`.
