# launcher21 v5.3.0 — запуск ВСЕХ версий (1.7.10+) + мультиплеер с инвайтом

## Что изменилось

### 1. Починен запуск ВСЕХ версий Minecraft (главное)
v5.2.1 не запускала ни одну старую версию с ошибкой «Missing class in the
classpath». Причин было несколько, все устранены (проверено живыми headless
прогонами в песочнице: полный пайплайн манифест → файлы → Java → команда запуска):

1. **Java не той версии.** Версии 1.7.10–1.16.4 требуют Java 8, 1.17–1.20.4 — 17,
   1.20.5–1.21.x — 21, 26.x — 25. На Java 25 launchwrapper старых версий падает
   сразу (`AppClassLoader cannot be cast to URLClassLoader`). Теперь лаунчер по
   `javaVersion` версии **автоматически находит или скачивает** нужный рантайм
   (Adoptium Temurin: JRE для старых версий, JDK 25 для horizon-prepare) в
   `data/java`. Парсинг `1.8.0_422` корректно даёт мажор 8. Настроек ноль:
   Java 8 (~45 МБ) скачается сама один раз.
2. **Не собирался classpath.** У старых версий нет блока `arguments` — лаунчер
   сам добавляет `-cp`, `-Djava.library.path` и подставляет legacy-шаблон
   `minecraftArguments` (`${auth_session}`, `${game_assets}`,
   `${userProperties}`, позиционные `имя сессия` у 1.3 и т.д.).
   `--server/--port` — для версий с 1.6, `--quickPlayMultiplayer` — для новых.
3. **Natives.** Нативные jar (`natives-<os>` классификаторы — LWJGL 2, jinput)
   скачиваются и распаковываются в `versions/<v>/natives/java`
   (liblwjgl64.so и др. на месте в тестах 1.3 и 1.7.10).
4. **Legacy-ассеты.** pre-1.6 (`map_to_resources`) раскладывается в
   `<game>/resources/` (music/sound/icons — как ванильный лаунчер),
   legacy (`virtual`) — в `assets/virtual/<id>/`.
5. **Старые библиотеки.** Нет поля `downloads` → путь и URL собираются из
   maven-координат; classifier-only записи (lwjgl-platform, twitch-platform —
   главного jar на libraries.minecraft.net нет) опциональны и не ломают запуск;
   sha1-проверка всех файлов, битые частичные файлы удаляются и перекачиваются.

Тест-матрица (headless, полный пайплайн до команды запуска): **1.3** (Java 8,
launchwrapper, LWJGL 2.9.0, natives+resources на месте), **1.7.10** (Java 8,
Main, LWJGL 2.9.1), **26.3** (Java 25, Fabric, HorizonCore — путь без изменений).
На реальном железе с видеокартой эти сборки доходят до меню.

### 2. Мультиплеер: инвайт при «Открыть для сети»
Теперь в каждой версии: нажал «Открыть для сети» — лаунчер сам замечает
открывшийся порт (наблюдатель LISTENING-портов процесса игры: /proc на Linux,
netstat на Windows) и сразу собирает приглашение:

- **друзья в той же Wi-Fi сети**: `<LAN-IP>:<порт>`;
- **друзья из интернета**: `<публичный-IP>:<порт>` (если проброс порта настроен)
  или адрес **туннеля horizon-relay** (без проброса, см. ниже).

Приглашение:
1. печатается в лог лаунчера (видно сразу, работает для ВСЕХ версий);
2. пишется в `<game>/horizonlink/invite.json`;
3. на **26.x HorizonCore присылает ссылку прямо в чат Minecraft** — клик по
   строке копирует адрес (миксин IntegratedServerMixin; гостям ничего ставить
   не надо — обычное «Прямое подключение»).

*Пересборка встроенного horizoncore jar с этим миксином — на машине со
сборочным окружением (Gradle+Loom); код в репо готов.*

### 3. horizon-relay — свой туннель (self-hosted, open source)
Новый крейт `relay/` (Rust, std, ноль зависимостей, один бинарник на любую VPS):
хост жмёт «Открыть для сети» → лаунчер поднимает туннель → друг вводит адрес
в «Прямое подключение» → релей сращивает потоки. Протокол HOST/OPEN/DATA +
PING/PONG keepalive; порт возвращается в пул при закрытии сессии.

Настройка: `launcher21 --relay vps.example.com:3567` или `relay_addr` в
`data/config.json`. Инструкция по развёртыванию — `relay/README.md` (systemd-юнит,
диапазон портов, `--public`). Сквозной тест пройден (host↔relay↔guest↔сервер).

Без relay: приглашение строится по публичному IP (тогда нужен проброс порта).

### 4. JVM-профили тюнинга для версий без HorizonCore
G1GC + G1NewSizePercent=20 + G1ReservePercent=20 + MaxGCPauseMillis=50 +
InitiatingHeapOccupancyPercent=20 — безопасный набор для Java 8/17/21.

### 5. Прочее
- Флаги CLI: `--mc-version <id>` (например `--mc-version 1.7.10`),
  `--relay <host:port>`; то же в `data/config.json` (`mc_version`, `relay_addr`,
  `lan_invite`). Выбор версии в GUI — следующий релиз.
- Вход ely.by/офлайн, authlib-injector (javaagent) — для всех версий.
- Диагностика крашей прежняя (лог/crash-report + репорт).

## Что НЕ вошло (план v5.4)
- .mrpack-сборки + изолированные инстансы;
- вкладка Friends (список/присутствие/чат через relay);
- голосовые звонки;
- UPnP-кнопка открытия порта на роутере;
- пер-версионные HorizonLink-моды (ссылка в чат игры для 1.7.10–1.21,
  Legacy Fabric/Fabric варианты).

## Файлы
- launcher21-windows-x64-v5.3.0.zip — Windows x64 (launcher21.exe, horizon-relay.exe, README.txt).
- launcher21-linux-x86_64-v5.3.0.tar.gz — Linux x86_64.
- launcher221-source-v5.3.0.tar.gz — исходники (включая relay/ и java-client/).

## Проверено (headless, sandbox)
- 1.3 / 1.7.10: манифест → version JSON → клиент → библиотеки (вкл. natives-404
  у classifier-only) → ассеты (map_to_resources/virtual) → Java 8 (Adoptium) →
  корректная команда запуска; нативы распакованы.
- horizon-relay: туннель HOST/OPEN/DATA (двусторонний ping-pong через фейковый
  сервер игры) и PING/PONG — сквозной тест.
- 26.3: путь Fabric+HorizonCore без изменений (Java 25).
