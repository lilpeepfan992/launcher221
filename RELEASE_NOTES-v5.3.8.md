# launcher21 v5.3.8 — скин друга рендерится; каталог не виснет; скролл деталей починен

Дата: 2026-12-15
Ветка: поверх v5.3.7 (59 тестов → **60 зелёных**, ожидания identity-тестов
перенацелены на внутрииерновой UUID)

## Что просил пользователь

1. «у меня до сих пор не грузит … ко мне зашел друг его скин не видно а мой
   видно» + лог skinsrv v5.3.7 (hasJoined?username=Fomma → 200, GET
   /t/zzzz…1f8bcc… png=1503 src=cache — и скин всё равно дефолтный).
2. «ты должен исправить бесконечную прогрузку в разделах, там только loading
   и все».
3. «баг на details: если двигаю колесико мыши, то двигается всё».

## Диагностика скина — найден настоящий корень

Факты из лога v5.3.7: hasJoined отдал движку настоящий профиль (skin=yes,
model=slim), движок СКАЧАЛ правильный png (ключ 1f8bcc…04023 = sha256 URL
скина Fomma на ely.by, 1503 байта, 64x64) — и всё равно рендерил дефолт.
Дальше — вскрытие бинаря движка (horizon-client nightly 2026-11-22,
символы auth::has_joined, lan::conn::serve_login, api_profile_properties,
lan::hub::listed_properties, remote::apply_packet → skins::unpack +
texture_uris + tab_list::TabPlayer, native_profile_skin.rs):

- путь скина ДРУГИХ игроков: wire-GameProfile (классическое свойство
  properties[textures]) и профиль в tab list; unpack читает
  textures{SKIN{url,metadata{model}}} — БЕЗ проверки подписи/profileId
  (строк "signature"/"timestamp"/"isPublic" в скиновом модуле нет);
- URL валидируется против патченного шаблона
  http://127.0.0.1:<port>/t/ + 15 z (patch D3/D4), скачивание идёт как
  BINARY_TEMPLATE + id — ровно тот GET /t/zzz…1f8bcc…, что виден в логе;
- ground truth v5.3.6 (наблюдение живых запросов): мир хоста назначает
  КАЖДОМУ игроку внутрииерновой identity = offline_uuid(имя), и движок
  резолвит других игроков getProfileById ровно с этим id.

**Корень**: hasJoined отвечал ELY-uuid аккаунта (bdb508b9… для Fomma), а мир
назначает offline-uuid (acb6ed04…). Профиль в tab list / wire нёс одну
личность, сущность в мире — другую: скачанная текстура привязывалась к
личности, которую никто не рендерил. Свой скин работает потому, что он
идёт через HTTP-профиль самого игрока и не зависит от этой привязки.

## Исправления skinsrv (v5.3.8)

1. **hasJoined отвечает внутрииерновой личностью**: id = offline_uuid(имя)
   для всех чужих имён (своё имя — как раньше, сессионный uuid), текстуры —
   настоящие ely.by с переписанными URL. profileId внутри b64-payload
   следует за ответом.
2. **Кеш профилей согласован по личностям**: каждая копия (ely-uuid и
   offline-uuid) несёт id ТОЙ личности, под которой закеширована
   (patch_profile_identity переписывает и top-level id, и payload).
   Раньше getProfileById(offline) возвращал тело с ely uuid — потребители,
   сверяющие uuid, отбрасывали профиль.
3. **profile_by_id(offline) для своего имени** теперь отвечает телом с
   offline-uuid (было: телом с сессионным uuid).
4. **Диагностика**: строка лога теперь
   `INFO has-joined name=… uuid=<внутрииерновой> ely=<аккаунт ely>`.
5. offline_hasjoined тоже подписывает payload личностью (profileId +
   profileName).

## Каталог (net.rs / catalog.rs / core.rs / ui.rs)

1. **Watchdog 20 с на каждый запрос каталога** (Modrinth, CurseForge,
   playhorizon.dev, детальные страницы, списки версий): зависший DNS или
   мёртвый источник больше не держит вкладку на «Loading» минутами — запрос
   бросается с понятной ошибкой. Спиннер показывает прошедшие секунды.
2. **Бесконечный скролл**: страница без НОВЫХ элементов (все дубликаты)
   раньше оставляла raw_offset на месте → has_more() вечно true → sentinel
   перезапускал LoadMore каждый кадр («Loading more…» без конца). Позиция
   теперь всегда продвигается минимум на страницу.

## Детали (ui.rs)

Страница проекта теперь листается КАК ОДНА поверхность (шапка, галерея,
описание и версии вместе) — раньше внутри стояли ДВА ScrollArea плюс
многострочный TextEdit, и egui отдавал одно и то же колесо всем сразу:
«двигается всё».

## Тесты (60 зелёных)

- `ely_name_resolves_to_the_in_game_identity_with_real_skin` — hasJoined
  для известного ely-имени обязан нести offline-uuid + настоящий скин с
  прокси-URL + совпадающий profileId payload;
- `offline_identity_resolves_to_the_real_profile` — обе копии кеша: ely-копия
  с ely-uuid, offline-копия с offline-uuid (и в payload);
- `own_profile_recorded_under_both_identities` — getProfileById по каждой
  личности возвращает тело с id этой личности;
- живой прогон (`cargo test --release live_fomma_probe -- --ignored
  --nocapture`): hasJoined(Fomma) → id=acb6ed042e59… (= offline_uuid("Fomma")),
  skins[] с ключом 1f8bcc…04023 (тот же, что в логе пользователя), строка
  `uuid=acb6ed04… ely=bdb508b9…`.

## Что практически меняется

- Скин друга рендерится: профиль в мире, tab list и payload несут ОДНУ
  личность (offline-uuid имени), текстура привязывается к сущности.
- Каталог никогда не виснет: максимум 20 секунд на запрос, дальше понятная
  ошибка; в спиннере видно время.
- Детальная страница листается одним скроллом, колесо больше не «двигает всё».

## Сборка

Linux: `cargo build --release`. Windows: `cargo build --release --target
x86_64-pc-windows-gnullvm` (llvm-mingw; цепочка патчей не менялась —
золотые хэши A2+U1+U2+U3+D1-D4+E+F+G на месте, CHAIN_ID остался 5.3.6-a2,
перекачка движка не требуется).
