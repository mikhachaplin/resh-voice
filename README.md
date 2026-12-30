# Resh Voice

**Local voice typing for Windows.** Speak — and the text appears in whatever input field is active in any application. Recognition runs entirely on your machine: no audio ever leaves for the cloud.

[Русская версия ниже / Russian version below](#-русская-версия)

## What it solves

Voice typing on Windows without cloud services:

- **Microphone dictation** into any field of any application — one hotkey (`Ctrl+Shift+D` by default), text is inserted automatically.
- **Telegram bot voice messages** — dictate from your phone; transcriptions land in the same journal.
- **A journal of all transcriptions** — a personal database of voice notes with search, editing, linking and an Obsidian-style link graph.
- **Privacy by default** — audio never leaves the computer, and the journal can be encrypted with a passcode (AES-256-GCM).

Cloud speech services (Google, Yandex) send your voice to third parties and charge subscriptions; the built-in Windows voice typing is limited and keeps no history. Resh Voice is a fully local alternative with no subscriptions.

## Key features

### Input

- **Hotkey, two modes**: toggle (press — recording, press again — stop) and hold (records while held). Configurable combination.
- **Auto-paste** into the active field via emulated Ctrl+V with focus returned to the original window (can be disabled — text then only goes to the journal).
- **Floating recording overlay** above all windows: live voice-level indicator, stop button.
- **Telegram bot as a second microphone**: voice messages sent to the bot are transcribed on the computer and added to the journal. Owner binding: the first person to message the bot becomes the owner, everyone else is ignored.

### Journal

- Search, edit, delete, copy entries.
- **Tags and voice commands**: entries can be tagged and filtered by tag. Dictate starting with the word «метка» (Russian for "tag") — e.g. «метка футбол купил билеты на матч»: the first two words are a command, they never end up in the entry text, and the entry is automatically tagged «футбол» — existing or newly created. Works only when «метка» is the very first word; the same word in the middle of a phrase is just text.
- **Calendar date filter**: pick a single day or a from–to range right in the journal toolbar — first click selects a day, second click extends it to a range; days that have entries are shown in bold.
- **Compact cards**: entries always collapse to three lines with an ellipsis; clicking a card (or the Read button) opens a full-screen reading view with copy/edit/delete and selectable text.
- **JSON export/import** — migration between machines with content-based deduplication.
- **Automatic links between entries** — a pure-Rust lexical engine (character trigrams + token overlap): catches Russian/Ukrainian morphology with zero neural networks, zero weight, instant results. Linking threshold is adjustable.
- **Optional semantic model** — downloadable neural embeddings (~250 MB, fp16 multilingual MiniLM + ONNX Runtime) that also link synonyms and rephrasing; enabled in settings.
- **Obsidian-style link graph**: force-directed layout, wheel/`+`/`−` zoom, map panning, entry card floating over the graph. Manual links are created by clicks and are never removed by recomputation; automatic ones can be hidden permanently.

### Other

- **In-app product news** — a feed from resh-team.ru with a disk cache (works offline).
- **Self-updates** — checks resh-team.ru for new versions at startup and from settings; one-click download and restart-to-install.
- **Support the author** — a Boosty donation link on the About screen.
- **Journal encryption**: AES-256-GCM, key derived from the passcode; lock button, unlock by entering the code.
- **System tray**: minimize to tray, single instance.
- Themes, microphone selection, recognition language (Russian/English/Ukrainian).

## Technologies

| Component | Technology |
|---|---|
| Language | **Rust** (stable, GNU toolchain build on Windows) |
| UI | **egui / eframe** — native immediate-mode GUI, deferred viewport for the overlay |
| Speech recognition | **tinyasr** (Telegram TinyASR) — local ASR, ~45x realtime on CPU, no GPU |
| VAD | **silero-vad** (ONNX) |
| Audio capture | **cpal** / WASAPI, resampling with **rubato** |
| Opus decoding | **opus-pure** (pure Rust) — no external dependencies, ffmpeg fully eliminated |
| Semantic links (optional) | quantized multilingual embedding model downloaded on demand |
| Telegram API | long polling, outbound-only — no open ports required |
| Auto-paste | **enigo** + Win32 (AttachThreadInput/SetForegroundWindow) |
| Hotkey | Win32 RegisterHotKey on a dedicated thread |
| Encryption | AES-256-GCM, keys derived via SHA-256 with domain separation |
| News backend | Node.js/Express + SQLite at resh-team.ru |

The whole distribution is **a single exe** — speech models (~36 MB) download automatically on first launch; no external dependencies to install.

## Portable by design

Resh Voice is fully portable. All data — settings, journal, links, downloaded models — lives in the exe's own folder. Nothing is written to the registry, AppData or anywhere else. This means you can copy the folder to a USB flash drive, plug it into any Windows PC at work or at a friend's, and continue exactly where you left off: your journal, your tags, your settings travel with you. An installer is also available for those who prefer shortcuts in the Start menu — but even the installed copy keeps everything in its own folder.

## Interface language

The interface is bilingual: Russian and English. On startup the app follows the system language — Russian for Russian/Ukrainian/Belarusian Windows, English otherwise. You can override it any time in Settings → General → Interface language.

## Quick copying

**Ctrl+C while hovering any entry card** copies its full text — no need to open the entry or select anything. Works in the journal, in the links side panel and on graph nodes.

## Build

Requires Rust with the `stable-x86_64-pc-windows-gnu` toolchain:

```bash
rustup run stable-x86_64-pc-windows-gnu cargo build --release
```

Speech models (`models/tinyasr/` next to the exe) download automatically on first launch — about 36 MB compressed. To run fully offline or from a flash drive without re-downloading, copy the `models` folder along with the exe.

## Usage

1. Run `resh-voice.exe`. On first launch it offers to protect the journal with a passcode (you can skip — it won't ask again; can be enabled later in settings).
2. Right after the passcode step a **connection wizard** opens: five illustrated steps that walk you through creating a Telegram bot in @BotFather and pasting the token — takes about two minutes.
3. Microphone dictation works immediately: `Ctrl+Shift+D` — start/stop.
4. Top tabs: **Journal · News · Settings · About**; the graph opens from the journal.

## Code structure

```
src/
  main.rs       — application, all screens, journal, graph, settings
  appearance.rs — themes
  audio.rs      — audio pipeline
  mic.rs        — microphone capture, resampling, signal level
  telegram.rs   — Telegram bot (long polling)
  hotkey.rs     — Win32 global hotkey
  paste.rs      — auto-paste into the active field
  linker.rs     — entry linking engine
  crypto.rs     — passcode/journal encryption
  tray.rs       — system tray
```

Data lives next to the exe: `dictaphone-config.json` (settings), `dictaphone-journal.bin` (journal, optionally encrypted), `dictaphone-links.json` (manual links), `resh-voice-news.json` (news cache).

---

# 🇷🇺 Русская версия

**Локальный голосовой ввод текста для Windows.** Диктуете голосом — текст появляется в любом активном поле ввода любого приложения. Распознавание работает полностью на вашем компьютере: никакие записи не уходят в облако.

## Какую задачу решает

Набор текста голосом в Windows без облачных сервисов:

- **Диктовка с микрофона** в любое поле любого приложения — одна горячая клавиша (по умолчанию `Ctrl+Shift+D`), текст вставляется автоматически.
- **Голосовые сообщения Telegram-боту** — удобно диктовать с телефона, когда вы не у компьютера или наоборот за ним; расшифровки складываются в тот же журнал.
- **Журнал всех расшифровок** — личная база голосовых заметок с поиском, редактированием, связыванием и графом связей в стиле Obsidian.
- **Приватность по умолчанию** — аудио не покидает компьютер, журнал можно зашифровать кодом (AES-256-GCM).

Облачные сервисы распознавания (Google, Yandex) передают голос третьим лицам и требуют подписки; встроенный голосовой ввод Windows работает ограниченно и не ведёт журнал. Resh Voice — полностью локальная альтернатива без подписок.

## Основные возможности

### Ввод

- **Горячая клавиша, два режима**: toggle (нажал — пишет, нажал — стоп) и hold (пишет, пока держишь). Настраиваемая комбинация.
- **Автовставка** текста в активное поле через эмуляцию Ctrl+V с возвратом фокуса в исходное окно (можно отключить — тогда просто в журнал).
- **Плавающий оверлей записи** поверх всех окон: индикатор уровня голоса в реальном времени (реагирует на громкость), кнопка стоп.
- **Telegram-бот как второй микрофон**: голосовые, присланные боту с телефона, расшифровываются на компьютере и попадают в журнал. Привязка по владельцу: первый написавший боту становится хозяином, чужие сообщения игнорируются.

### Журнал

- Поиск по расшифровкам, редактирование, удаление, копирование.
- **Метки и голосовые команды**: записям можно назначать метки и фильтровать по ним. Продиктуйте, начиная со слова «метка» — например, «метка футбол купил билеты на матч»: первые два слова — команда, в текст записи они не попадают, а запись автоматически получает метку «футбол» — существующую или новую. Работает, только если «метка» — самое первое слово; в середине фразы это обычный текст.
- **Календарный фильтр по датам**: выбор конкретного дня или диапазона «с … по …» прямо в панели журнала — первый клик выбирает день, второй расширяет до диапазона; дни, в которые есть записи, выделены жирным.
- **Компактные карточки**: записи всегда сворачиваются до трёх строк с многоточием; клик по карточке (или кнопка «Читать») открывает полноэкранное чтение с копированием, правкой и удалением, текст можно выделять.
- **Экспорт/импорт** в JSON — перенос между компьютерами с дедупликацией по содержимому.
- **Автоматические связи между записями** — лексический движок на чистом Rust (символьные триграммы + токенное пересечение): ловит русскую/украинскую морфологию («молоко/молока/молоком») без нейросетей, весит ноль и работает мгновенно. Порог связывания настраивается ползунком.
- **Опциональная семантическая модель** — докачиваемые нейросетевые эмбеддинги (~250 МБ: fp16 multilingual MiniLM + ONNX Runtime), связывающие ещё и синонимы и перефразирования; включается галочкой в настройках, работает полностью локально.
- **Граф связей в стиле Obsidian**: физическая раскладка (force-directed), масштабирование колесом/`+`/`−`, перетаскивание карты, всплывающая карточка записи поверх графа. Ручные связи создаются кликами и не удаляются пересчётом никогда; автоматические можно скрывать — они не воскресают.

### Прочее

- **Новости продукта** внутри приложения — лента с сайта resh-team.ru с дисковым кэшем (работает офлайн).
- **Самообновление** — проверка новых версий на resh-team.ru при запуске и из настроек; скачивание и установка перезапуском в один клик.
- **Поддержка автора** — кнопка доната Boosty («угостить кофе») на экране «О разработчике».
- **Шифрование журнала кодом**: AES-256-GCM, ключ выводится из кода; блокировка по кнопке, разблокировка вводом кода.
- **Системный трей**: сворачивание в трей, один экземпляр приложения (мьютекс).
- Темы оформления, выбор микрофона, язык распознавания (русский/английский/украинский).

## Технологии

| Компонент | Технология |
|---|---|
| Язык | **Rust** (стабильный тулчейн, сборка GNU-профилем на Windows) |
| Интерфейс | **egui / eframe** — нативный immediate-mode GUI, плюс deferred viewport для оверлея |
| Распознавание речи | **tinyasr** (Telegram TinyASR) — локальная ASR-модель, ~45x realtime на CPU, без GPU |
| VAD | **silero-vad** (ONNX) — выделение речи, языко-независимый |
| Захват звука | **cpal** / WASAPI, ресемплинг в 16 кГц через **rubato** |
| Декодирование opus | **opus-pure** (чистый Rust) — голосовые Telegram приходят в ogg/opus; внешние зависимости (ffmpeg) исключены полностью |
| Telegram API | long polling, исходящие соединения только наружу — открытых портов не требуется |
| Автовставка | **enigo** + Win32 (AttachThreadInput/SetForegroundWindow) |
| Хоткей | Win32 RegisterHotKey в отдельном потоке с качалкой сообщений |
| Шифрование | AES-256-GCM, ключи из кода через SHA-256 с доменным разделением |
| Серверная часть новостей | Node.js/Express + SQLite на resh-team.ru, публикация через админку сайта |

Весь дистрибутив — **один exe** — модели распознавания (~36 МБ) скачиваются автоматически при первом запуске; внешних зависимостей устанавливать не нужно.

## Portable по устройству

Resh Voice полностью portable. Все данные — настройки, журнал, связи, скачанные модели — лежат в папке самой программы. Ничего не пишется в реестр, AppData или другие системные места. Это значит, что папку можно скопировать на флешку, воткнуть в любой Windows-компьютер на работе или у друзей — и продолжить ровно с того места, где остановились: журнал, метки и настройки путешествуют вместе с вами. Для тех, кто привык к ярлыкам в меню «Пуск», есть установщик — но даже установленная копия хранит всё в своей папке.

## Язык интерфейса

Интерфейс двуязычный: русский и английский. При запуске программа следует языку системы — русский для русской/украинской/белорусской Windows, иначе английский. Всегда можно переключить вручную: Настройки → Общие → Язык интерфейса.

## Быстрое копирование

**Ctrl+C над любой карточкой записи** копирует весь её текст — не нужно ни открывать запись, ни выделять. Работает в журнале, в боковой панели связей и на узлах графа.

## Сборка

Требования: Rust (тулчейн `stable-x86_64-pc-windows-gnu`).

```bash
rustup run stable-x86_64-pc-windows-gnu cargo build --release
```

> На машине разработчика нет MSVC-линкера, поэтому сборка ведётся GNU-тулчейном.
> Внимание: в Git Bash `/usr/bin/link` (coreutils) маскируется под MSVC link.exe —
> при ошибках линковки собирайте через PowerShell/cmd или уберите Git из PATH.

Модели распознавания (`models/tinyasr/` рядом с exe) скачиваются автоматически при первом запуске — около 36 МБ в сжатом виде. Для работы офлайн или с флешки без повторного скачивания скопируйте папку `models` вместе с exe.

## Использование

1. Запустите `resh-voice.exe`. При первом запуске предложит защитить журнал кодом (можно пропустить — больше не спросит; включить можно позже в настройках).
2. Сразу после шага с кодом открывается **мастер подключения**: пять шагов с картинками — от создания бота в @BotFather до вставки токена. Две минуты — и бот подключён.
3. Диктовка с микрофона работает сразу: `Ctrl+Shift+D` — старт/стоп.
4. Вкладки сверху: **Журнал · Новости · Настройки · О разработчике**; граф открывается из журнала.

## Структура кода

```
src/
  main.rs       — приложение, UI всех экранов, журнал, граф, настройки
  appearance.rs — темы оформления
  audio.rs      — аудиопайплайн
  mic.rs        — захват микрофона, ресемплинг, уровень сигнала
  telegram.rs   — Telegram-бот (long polling)
  hotkey.rs     — глобальный хоткей Win32
  paste.rs      — автовставка в активное поле
  linker.rs     — движок связей между записями
  crypto.rs     — PIN/шифрование журнала
  tray.rs       — системный трей
```

Данные хранятся рядом с exe: `dictaphone-config.json` (настройки), `dictaphone-journal.bin` (журнал, опционально зашифрован), `dictaphone-links.json` (ручные связи), `resh-voice-news.json` (кэш новостей).

## Лицензия / License

**Apache License 2.0** — свободное использование, включая коммерческое, с сохранением уведомления об авторстве. Полный текст в файле [LICENSE](LICENSE).

## Связанные проекты

- [resh-team.ru](https://resh-team.ru) — сайт разработчика, раздел новостей поставляет ленту в приложение.
