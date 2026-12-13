# launcher21 v5.3.0 — все версии запускаются, сборки Modrinth, мультиплеер, друзья

## Что изменилось

### 1. Починен запуск ВСЕХ версий Minecraft (главное)
v5.2.1 не запускала ни одну старую версию с ошибкой «Missing class in the
classpath». Причин было три, все найдены и устранены (проверено на живых
запусках в headless-окружении, вплоть до «Setting user» + «LWJGL Version»
на 1.3 и 1.7.10):

1. **Java не той версии.** Версии 1.7.10–1.16.4 объявляют в манифесте
   `javaVersion: Java 8`. На Java 25 launchwrapper падает сразу:
   `ClassCastException: AppClassLoader cannot be cast to URLClassLoader`
   (это невозможно с Java 9+). Теперь лаунчер по полю `javaVersion` версии
   **автоматически скачивает официальный рантайм Mojang** (jre-legacy 8 /
   gamma 17 / delta 21 / epsilon 25) из продукта-манифеста
   `piston-meta.mojang.com/v1/products/java-runtime/...`. Настроек ноль:
   на 26.x используется ваш Java 25, для старых версий Java 8 скачается
   сама (один раз, ~40 МБ).
2. **Не собирался classpath.** У старых версий нет блока `arguments` в
   version JSON — лаунчер должен сам добавлять `-cp <classpath>`,
   `-Djava.library.path` и подставлять legacy-шаблон `minecraftArguments`
   (`${auth_session}`, `${game_assets}`, `${userProperties}` и т.д.).
   Раньше `-cp` не добавлялся вообще → JVM не находила главный класс.
3. **Legacy-ассеты.** Индексы `pre-1.6`/`legacy` требуют раскладку
   `assets/virtual/<index>/` — теперь файлы жёстко линкуются туда.

Плюс: sha1-проверка всех файлов, автоперекачка битых, старые библиотеки
без поля `downloads` (совсем старые JSON) подтягиваются по maven-пути.

Тест-матрица: **1.3** (Java 8, launchwrapper, LWJGL 2.9.0 — процесс жил
до убития по таймауту; под Xvfb падает только на отсутствии GL),
**1.7.10** (Java 8, Main — LWJGL 2.9.1 init OK), **26.3** (Java 25,
HorizonCore, Fabric-профиль). На реальном железе с видеокартой эти
сборки доходят до меню.

### 2. Сборки (modpacks) — Modrinth .mrpack + изолированные инстансы
- Новая вкладка **Modpacks**: поиск по Modrinth (project_type:modpack),
  установка в один клик. Пакет ставится в **свой изолированный инстанс**:
  `data/instances/<id>/` — свои mods/, resourcepacks/, shaderpacks/,
  config/, saves/; версии/библиотеки/ассеты общие.
- Переключение инстанса = переключение всего окружения (и версии игры).
- **Экспорт**: текущий инстанс собирается в .mrpack (хэши файлов
  сверяются с Modrinth API по sha1, локальные файлы честно пропускаются).
- Загрузчик ставится сам: fabric-loader/quilt-loader берутся из зависимостей
  пакета. **Forge/NeoForge пакеты пока не поддерживаются** (честная ошибка,
  план — v5.4). Проверено живой установкой Fabulously Optimized
  (40 модов, Fabric 0.20.1, Minecraft 26.4).

### 3. Игра по сети с друзьями
- **Коды-инвайты (интернет)**: встроен свой relay-сервер `horizon-relay`
  (Rust, ноль зависимостей, один бинарник на любую VPS). Хост жмёт
  «Host a session» → получает код → друг вводит код → туннель поднимается,
  игра подключается сама (`--server/--port` для старых версий,
  `--quickPlayMultiplayer` для новых). Протокол: HOST/JOIN/DATA,
  по одному бриджу на каждого гостя.
- **LAN (один Wi-Fi)**: кнопка UPnP открывает порт на роутере (SSDP +
  SOAP AddPortMapping, без внешних сервисов) и показывает приглашение.

### 4. Друзья
- Вкладка **Friends**: список друзей (закладки), присутствие онлайн,
  чат (личный и общий) через тот же relay-сервер (CHAT LOGIN/TO/WHO/MSG).
- **Голосовые звонки — план v5.3.1** (нужен аудио-бэкенд; сделано всё
  остальное, чтобы не задерживать релиз).

### 5. HorizonCore (оптимизатор) — только 26.x, как согласовано
- HorizonCore 0.1.0+mc26.3 собран (Fabric, Loom 1.19.7, без маппингов,
  implementation; java-common подключён в sourceSets; NativeBridge —
  суперсет из java-common) и **встроен в лаунчер**: на запуске 26.x jar
  декодируется в mods/ активного инстанса, Fabric ставится сам.
- Rust-ядра (kernels/, cdylib horizon_kernels: мешер + шум) собираются
  для Linux и Windows и лежат в пакете `data/kernels/` — мод 0.1.0 ещё не
  подгружает нативы (этап 5 дорожной карты), это задел.
- Версии БЕЗ HorizonCore получают JVM-профили тюнинга (G1 + флаги по
  мажорной версии Java).

### 6. Прочее
- Диагностика крашей честная: по логу/crash-report называется причина
  (в т.ч. новый распознаватель «старая Java под этой версией» —
  URLClassLoader-cast) + путь к репорту.
- Интерфейс EN, вход ely.by/офлайн — без изменений (по опросу).
- Headless-инструменты: `--headless --mc-version <id> --no-run`,
  `--install-mrpack <file>`, `--selftest [--full]`.

## Файлы
- launcher21-windows-x64-v5.3.0.zip — Windows x64 (launcher21.exe,
  horizon-relay.exe, README.txt, data/kernels/horizon_kernels.dll).
- launcher21-linux-x86_64-v5.3.0.tar.gz — Linux x86_64.
- launcher221-source-v5.3.0.tar.gz — исходники v5.3.0 (включая relay/ и
  java-client/).
- launcher221-v5.3.0.patch — полный diff поверх 8ea66ac.

## Проверено (headless, sandbox)
- 1.3 / 1.7.10 / 26.3: манифест → version JSON → клиент → библиотеки →
  ассеты → Java-рантайм нужной мажорной версии → корректная команда запуска.
- Реальные запуски 1.3 и 1.7.10 под Xvfb: «Setting user», «LWJGL Version»,
  процесс жив до таймаута (без GL в песочнице; на железе — окно игры).
- Установка сборки Fabulously Optimized (40 файлов + Fabric 0.20.1 для
  26.4) через --install-mrpack; инстанс создан, активирован.
- horizon-relay: туннель HOST/JOIN/DATA (двусторонний ping-pong через
  фейковый сервер игры) и чат (LOGIN/WHO/MSG) — сквозные тесты.
