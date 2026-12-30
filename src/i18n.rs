//! Локализация интерфейса: русский и английский.
//! Ключ перевода — русский оригинал строки; если перевода нет или язык русский,
//! возвращается сам ключ. Язык интерфейса: auto (по системе: ru/uk/be → русский,
//! иначе английский), ru, en.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Ru,
    En,
}

static LANG: AtomicU8 = AtomicU8::new(0); // 0 = Ru, 1 = En

pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == 1 {
        Lang::En
    } else {
        Lang::Ru
    }
}

pub fn set_lang(l: Lang) {
    LANG.store(
        match l {
            Lang::Ru => 0,
            Lang::En => 1,
        },
        Ordering::Relaxed,
    );
}

/// Определить язык системы: русский/украинский/белорусский → Ru, остальные → En.
pub fn detect_system() -> Lang {
    #[cfg(windows)]
    unsafe {
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        let primary = GetUserDefaultUILanguage() & 0xFF;
        // 0x19 = русский, 0x22 = украинский, 0x23 = белорусский
        if matches!(primary, 0x19 | 0x22 | 0x23) {
            return Lang::Ru;
        }
    }
    Lang::En
}

/// Применить настройку из конфига ("auto" / "ru" / "en").
pub fn apply(setting: &str) {
    set_lang(match setting {
        "ru" => Lang::Ru,
        "en" => Lang::En,
        _ => detect_system(),
    });
}

/// Перевод строки интерфейса. Для русского языка и неизвестных строк — как есть.
pub fn t(s: &'static str) -> &'static str {
    if lang() == Lang::Ru {
        return s;
    }
    en(s).unwrap_or(s)
}

/// Подстановка аргументов вместо плейсхолдеров вида {} и {имя} — по порядку,
/// имена не имеют значения (это даёт свободу в переводе). {{ и }} — экранирование.
pub fn fmt(tmpl: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::with_capacity(tmpl.len() + 24);
    let mut rest = tmpl;
    let mut ai = 0;
    loop {
        let Some(pos) = rest.find('{') else {
            break;
        };
        if rest[pos..].starts_with("{{") {
            out.push_str(&rest[..pos + 1]);
            rest = &rest[pos + 2..];
            continue;
        }
        out.push_str(&rest[..pos]);
        match rest[pos..].find('}') {
            Some(end) => {
                if let Some(a) = args.get(ai) {
                    out.push_str(&a.to_string());
                }
                ai += 1;
                rest = &rest[pos + end + 1..];
            }
            None => {
                out.push_str(&rest[pos..]);
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Склонение «записей» с учётом языка: n entries / n записей.
pub fn entries_word(n: usize) -> &'static str {
    if lang() == Lang::En {
        return if n == 1 { "entry" } else { "entries" };
    }
    let n = n as i64;
    let n10 = n % 10;
    let n100 = n % 100;
    if n10 == 1 && n100 != 11 {
        "запись"
    } else if (2..=4).contains(&n10) && !(12..=14).contains(&n100) {
        "записи"
    } else {
        "записей"
    }
}

/// Английские переводы по русскому ключу.
fn en(s: &'static str) -> Option<&'static str> {
    Some(match s {
        // ---- общие кнопки и действия ----
        "Отмена" => "Cancel",
        "Удалить" => "Delete",
        "Изменить" => "Edit",
        "Сохранить" => "Save",
        "Закрыть" => "Close",
        "закрыть" => "close",
        "Позже" => "Later",
        "Готово" => "Done",
        "Копировать" => "Copy",
        "Скопировано" => "Copied",
        "скопировано в буфер" => "copied to clipboard",
        "Граф" => "Graph",
        "Журнал" => "Journal",
        "Новости" => "News",
        "Настройки" => "Settings",
        "О разработчике" => "About",
        "Все" => "All",
        "Входящие" => "Inbox",
        "★ Избранное" => "★ Favorites",
        "Размеченные" => "Tagged",
        "Микрофон" => "Microphone",
        "нет" => "none",
        "Сегодня" => "Today",
        "Вчера" => "Yesterday",
        "сегодня" => "today",
        "вчера" => "yesterday",
        "все даты" => "all dates",
        "первый клик — день, второй — конец диапазона" => "first click: day, second: range end",
        "Загружаю…" => "Loading…",
        "обновить" => "refresh",
        "по умолчанию" => "default",
        "Ещё раз" => "Retry",
        "Сбросить" => "Reset",

        // ---- диалог удаления записи ----
        "Удалить запись?" => "Delete entry?",
        "Запись и все её связи исчезнут из журнала. Отменить удаление нельзя." => {
            "The entry and all its links will disappear from the journal. This cannot be undone."
        }
        "Удалить навсегда" => "Delete forever",
        "запись удалена" => "entry deleted",

        // ---- метка записи ----
        "Метка записи" => "Entry tag",
        "сейчас:" => "current:",
        "новая или существующая метка…" => "new or existing tag…",
        "цвет:" => "color:",
        "выбрать этот цвет для создаваемой метки" => "pick this color for the new tag",
        "назначить существующую:" => "assign existing:",
        "Убрать метку" => "Remove tag",
        "без эмодзи" => "no emoji",

        // ---- диалог удаления/изменения метки ----
        "Изменить метку" => "Edit tag",
        "название:" => "name:",
        "так будет выглядеть:" => "preview:",

        // ---- мастер подключения бота ----
        "Открываем BotFather" => "Opening BotFather",
        "Кнопка Open" => "The Open button",
        "Создаём бота" => "Creating the bot",
        "Имя и адрес бота" => "Bot name and address",
        "Токен — ключ к боту" => "Token — the bot key",
        "Подключение Telegram-бота" => "Connecting a Telegram bot",
        "Шаг {} из 5" => "Step {} of 5",
        "Открыть @BotFather" => "Open @BotFather",
        "Внизу чата с BotFather нажмите синюю кнопку «Open» — откроется мини-приложение для управления ботами." => {
            "At the bottom of the BotFather chat, press the blue «Open» button — the bot management mini-app will open."
        }
        "В мини-приложении нажмите «Create a New Bot» — начнётся создание вашего личного бота." => {
            "In the mini-app, press «Create a New Bot» — your personal bot creation will begin."
        }
        "Придумайте имя бота — любое, например «мой секретарь»." => {
            "Choose a bot name — anything, e.g. «my secretary»."
        }
        "Если короткий адрес занят, добавьте пару букв или цифр. Затем нажмите «Create Bot»." => {
            "If the short address is taken, add a couple of letters or digits. Then press «Create Bot»."
        }
        "Бот создан! Нажмите синюю кнопку «Copy» — токен скопируется в буфер обмена." => {
            "Bot created! Press the blue «Copy» button — the token will be copied to the clipboard."
        }
        "Вставьте токен сюда:" => "Paste the token here:",
        "токен вида 123456:ABC-DEF…" => "token like 123456:ABC-DEF…",
        "Подключить бота" => "Connect bot",
        "поле станет активным, когда токен вставлен" => "the field activates once the token is pasted",
        "После подключения напишите боту любое сообщение — он запомнит вас как владельца и будет слушать только вас." => {
            "After connecting, send the bot any message — it will remember you as the owner and will only listen to you."
        }
        "← Назад" => "← Back",
        "Далее →" => "Next →",
        "токен сохранён — бот подключается" => "token saved — connecting the bot",

        // ---- окно обновления ----
        "Обновление Resh Voice" => "Resh Voice update",
        "Доступна версия {version}" => "Version {version} is available",
        "Скачать обновление" => "Download update",
        "Скачивание: {p}%" => "Downloading: {p}%",
        "Скачивание…" => "Downloading…",
        "Обновление скачано и готово к установке." => "Update downloaded and ready to install.",
        "Перезапустить и обновить" => "Restart and update",
        "Не удалось скачать: {e}" => "Download failed: {e}",

        // ---- захват горячей клавиши ----
        "Клавиша диктовки" => "Dictation hotkey",
        "Клавиша блокировки" => "Lock hotkey",
        "Нажмите новое сочетание клавиш." => "Press the new key combination.",
        "нужен модификатор: Ctrl, Shift или Alt" => "a modifier is required: Ctrl, Shift or Alt",
        "Esc — отмена" => "Esc — cancel",
        "назначено: {combo}" => "assigned: {combo}",

        // ---- панель связей ----
        "Связи записи" => "Entry links",
        "закрыть панель" => "close panel",
        "Связи · {}" => "Links · {}",
        "поиск по связанным записям…" => "search linked entries…",
        "связей нет" => "no links",
        "по «{q}» ничего не найдено" => "nothing found for «{q}»",

        // ---- граф ----
        "← Журнал" => "← Journal",
        "Выберите вторую запись" => "Pick the second entry",
        "{} записей · {} связей" => "{} entries · {} links",
        "Весь граф" => "Whole graph",
        "Только размеченные" => "Tagged only",
        "Без меток" => "Untagged",
        "Нет записей" => "No entries",
        "Вписать" => "Fit",
        "Показать весь граф" => "Show the whole graph",
        "Удалить запись" => "Delete entry",
        "клик — открыть панель записи" => "click — open entry panel",
        "связь создана" => "link created",
        "Связать с другой записью" => "Link to another entry",
        "Связи:" => "Links:",
        "Ручная" => "Manual",
        "Авто" => "Auto",
        "Убрать" => "Remove",
        "Запись не найдена (вне журнала?)." => "Entry not found (outside the journal?).",
        "Новая связь" => "New link",
        "От: {src_text}…" => "From: {src_text}…",
        "начните писать текст записи…" => "start typing entry text…",
        "связать с этой записью" => "link to this entry",
        "ничего не найдено" => "nothing found",

        // ---- PIN / блокировка ----
        "неверный код" => "wrong code",
        "Защитите журнал кодом" => "Protect your journal with a code",
        "Код шифрует журнал и защищает настройки. Если забудете его, восстановить записи не получится." => {
            "The code encrypts the journal and protects settings. If you forget it, entries cannot be recovered."
        }
        "Новый код" => "New code",
        "Повторите код" => "Repeat code",
        "Установить код" => "Set code",
        "минимум 4 символа" => "at least 4 characters",
        "коды не совпадают" => "codes do not match",
        "пропустить — оставить без защиты" => "skip — leave unprotected",
        "Журнал заблокирован" => "Journal locked",
        "Введите код, чтобы открыть записи и настройки." => {
            "Enter the code to open entries and settings."
        }
        "Код доступа" => "Access code",
        "Разблокировать" => "Unlock",

        // ---- боковое меню ----
        "Telegram не подключён" => "Telegram not connected",
        "заблокировать журнал ({})" => "lock journal ({})",
        "доступно обновление {version} — в настройках" => {
            "update {version} available — see settings"
        }

        // ---- новости ----
        "— новости от разработчика" => "— news from the developer",
        "Обновить" => "Refresh",
        "Новостей нет" => "No news",
        "не удалось загрузить: {}" => "failed to load: {}",
        "Читать на сайте" => "Read on the site",

        // ---- о разработчике ----
        "Локальный голосовой ввод для Windows" => "Local voice typing for Windows",
        "☕ Угостить кофе — Boosty" => "☕ Buy a coffee — Boosty",
        "Сайт — resh-team.ru" => "Website — resh-team.ru",

        // ---- настройки: общее ----
        "Изменения сохраняются автоматически" => "Changes are saved automatically",
        "Общие" => "General",
        "Диктовка и язык" => "Dictation & language",
        "Журнал и связи" => "Journal & links",
        "Защита" => "Security",
        "Оформление" => "Appearance",
        "Язык интерфейса" => "Interface language",
        "Автоматически" => "Automatic",
        "язык меню трея применится после перезапуска" => {
            "the tray menu language applies after restart"
        }
        "Тема" => "Theme",
        "Как в Windows" => "As in Windows",
        "Светлая" => "Light",
        "Тёмная" => "Dark",
        "Обновления" => "Updates",
        "текущая версия: {}" => "current version: {}",
        "Проверить обновления" => "Check for updates",
        "у вас последняя версия" => "you have the latest version",
        "проверяю…" => "checking…",
        "Скачать обновление {version}" => "Download update {version}",
        "скачивание: {p}%" => "downloading: {p}%",
        "скачивание…" => "downloading…",
        "готово к установке" => "ready to install",
        "ошибка: {e}" => "error: {e}",
        "доступна версия {version}" => "version {version} available",

        // ---- настройки: диктовка ----
        "Распознавание речи" => "Speech recognition",
        "Язык распознавания" => "Recognition language",
        "поиск…" => "search…",
        "Диктовка с микрофона" => "Microphone dictation",
        "Автовставка" => "Auto-paste",
        "вставлять текст в активное поле" => "paste text into the active field",
        "Режим записи" => "Recording mode",
        "Нажал — старт, ещё раз — стоп" => "Press — start, press again — stop",
        "Удерживать пока говоришь" => "Hold while speaking",
        "Горячая клавиша" => "Hotkey",
        "совпадает с клавишей блокировки" => "conflicts with the lock hotkey",
        "нажмите «Изменить» и затем само сочетание" => "press «Edit» and then the combination itself",
        "Копирование" => "Copying",

        // ---- настройки: telegram ----
        "Telegram-бот" => "Telegram bot",
        "Подключить бота — мастер с картинками" => "Connect bot — wizard with pictures",
        "пошаговая инструкция со скриншотами" => "step-by-step guide with screenshots",
        "5 шагов, две минуты" => "5 steps, two minutes",
        "Токен бота" => "Bot token",
        "Проверить подключение" => "Test connection",
        "сначала вставьте токен" => "paste the token first",
        "Владелец" => "Owner",
        "привязан, id {}" => "linked, id {}",
        "не привязан — напишите боту любое сообщение, и он запомнит вас" => {
            "not linked — send the bot any message and it will remember you"
        }
        "владелец сброшен — напишите боту заново" => "owner reset — message the bot again",
        "подключено: {name}" => "connected: {name}",

        // ---- настройки: граф и связи ----
        "Основная метка" => "Home tag",
        "Граф будет открываться сразу в этой области — не придётся переключать каждый раз." => {
            "The graph will open directly in this area — no need to switch every time."
        }
        "Связи между записями" => "Links between entries",
        "Автосвязывание" => "Auto-linking",
        "максимум связей" => "most links",
        "сбалансированно" => "balanced",
        "строго" => "strict",
        "минимум связей" => "fewest links",
        "скачивание модели: {p}%" => "downloading model: {p}%",
        "подготовка модели…" => "preparing model…",
        "модель готова" => "model ready",
        "включится при следующем запуске" => "applies on next launch",

        // ---- настройки: метки и перенос ----
        "Метки" => "Tags",
        "Меток пока нет — создавайте их в журнале кнопкой «+ метка» у записи." => {
            "No tags yet — create them in the journal with the «+ tag» button on an entry."
        }
        "Перенос журнала" => "Journal transfer",
        "Экспорт…" => "Export…",
        "Импорт…" => "Import…",
        "журнал сохранён: {}" => "journal saved: {}",
        "экспорт: {e}" => "export: {e}",
        "импорт: добавлено {added}, дублей пропущено {dupes}" => {
            "import: added {added}, duplicates skipped {dupes}"
        }
        "импорт: {e}" => "import: {e}",
        "при импорте совпадающие записи не дублируются" => {
            "matching entries are not duplicated on import"
        }
        "Сохранить журнал" => "Save journal",
        "Загрузить журнал" => "Load journal",
        "Журнал Resh Voice" => "Resh Voice journal",

        // ---- настройки: защита ----
        "код установлен — журнал зашифрован" => "code set — journal encrypted",
        "Код не установлен. Журнал хранится открытым текстом." => {
            "No code set. The journal is stored in plain text."
        }
        "Новый код:" => "New code:",
        "ещё раз:" => "again:",
        "Сменить" => "Change",
        "Установить" => "Set",
        "код обновлён, журнал перешифрован" => "code updated, journal re-encrypted",
        "Текущий код:" => "Current code:",
        "Убрать защиту" => "Remove protection",
        "неверный код — защита оставлена" => "wrong code — protection kept",
        "защита снята, журнал расшифрован" => "protection removed, journal decrypted",
        "мгновенно запирает журнал из любого окна" => "instantly locks the journal from any window",
        "совпадает с клавишей диктовки" => "conflicts with the dictation hotkey",

        // ---- журнал ----
        "Записей: {}" => "Entries: {}",
        "■ Стоп" => "■ Stop",
        "● Записать" => "● Record",
        "то же, что клавиша {}" => "same as the {} key",
        "Здесь появятся расшифровки" => "Transcriptions will appear here",
        "Отправьте голосовое боту или нажмите {} для записи." => {
            "Send a voice message to the bot or press {} to record."
        }
        "Открыть настройки" => "Open settings",
        "избранное" => "favorite",
        "изменить метку" => "edit tag",
        "+ метка" => "+ tag",
        "Ещё {}" => "{} more",
        "вставлено в активное поле" => "pasted into the active field",
        "не вставилось: {e}" => "paste failed: {e}",
        "текст записи скопирован" => "entry text copied",

        // ---- статусы пайплайна ----
        "запуск…" => "starting…",
        "готов" => "ready",
        "скачиваю модель распознавания… {pct}%" => "downloading recognition model… {pct}%",
        "модель не загружена: {e}" => "model not loaded: {e}",
        "модель скачана" => "model downloaded",
        "речь не распознана (пусто)" => "speech not recognized (empty)",
        "🎙 идёт запись" => "🎙 recording",
        "микрофон: {e}" => "microphone: {e}",
        "микрофон не стартовал: {e}" => "microphone failed to start: {e}",
        "расшифровываю {} c…" => "transcribing {}s…",
        "ошибка распознавания: {e}" => "recognition error: {e}",
        "Не удалось обновить связи" => "Failed to update links",
        "владелец привязан: {name} — чужие сообщения игнорируются" => {
            "owner linked: {name} — other people's messages are ignored"
        }

        // ---- трей ----
        "Открыть" => "Open",
        "Копировать последнюю" => "Copy latest",
        "Выход" => "Quit",
        "Resh Voice — голосовой ввод" => "Resh Voice — voice typing",
        "Resh Voice уже запущен — ищите иконку в трее." => {
            "Resh Voice is already running — look for the tray icon."
        }

        // ---- telegram-бот ----
        "📮 В заметки Илону" => "📮 To Ilon's notes",
        "неизвестная кнопка" => "unknown button",
        "токен неверный — проверьте что скопировали целиком" => {
            "invalid token — check that you copied it in full"
        }

        // ---- заметки агента ----
        "задача создана — Илон разберёт заметки и свяжет с другими записями" => {
            "task created — Ilon will process the notes and link them to other entries"
        }

        // ---- сверка 0.9.2: недостающие ключи ----
        "Ctrl+C над карточкой записи — копирует весь её текст в буфер (в журнале, в панели связей и в графе)" => {
            "Ctrl+C over an entry card — copies its full text to the clipboard (in the journal, links panel and graph)"
        }
        "Resh Voice — запись" => "Resh Voice — recording",
        "Telegram необязателен: диктовка с микрофона работает и без него.\nСвой бот нужен, чтобы превращать в текст голосовые сообщения —\nон привязан только к вашей программе, данные идут напрямую." => {
            "Telegram is optional: microphone dictation works without it.\nYour own bot is needed to transcribe voice messages —\nit is bound only to your program, data goes directly."
        }
        "hotkey «{}» не распознан — диктовка с микрофона выключена" => {
            "hotkey «{}» not recognized — microphone dictation disabled"
        }
        "hotkey назначен захватом: {combo}" => "hotkey assigned by capture: {combo}",
        "lock hotkey «{}» не распознан" => "lock hotkey «{}» not recognized",
        "mic: {sample_rate} Гц, {channels} каналов" => "mic: {sample_rate} Hz, {channels} channels",
        "mic: захват с «{real_name}»" => "mic: capturing from «{real_name}»",
        "onnxruntime не инициализирован — перезапустите приложение" => {
            "onnxruntime not initialized — restart the application"
        }
        "pin пропущен пользователем" => "pin skipped by user",
        "pin снят пользователем" => "pin removed by user",
        "pin установлен" => "pin set",
        "tray: двойной клик" => "tray: double click",
        "tray: иконка в трее" => "tray: icon in tray",
        "tray: иконка не загружена" => "tray: icon not loaded",
        "tray: команда Выход" => "tray: Quit command",
        "tray: команда Копировать" => "tray: Copy command",
        "tray: команда Открыть" => "tray: Open command",
        "{} · {} · {} с" => "{} · {} · {}s",
        "{} с" => "{}s",
        "Адрес бота обязательно должен заканчиваться на «bot» — проще всего дописать «_bot», например: mysecretar_bot" => {
            "The bot address must end with «bot» — easiest is to append «_bot», e.g.: mysecretar_bot"
        }
        "В Telegram откройте @BotFather — официальный бот, который создаёт других ботов. Нажмите «Старт» внизу экрана." => {
            "In Telegram, open @BotFather — the official bot that creates other bots. Press «Start» at the bottom of the screen."
        }
        "Вы привязаны как владелец. Все остальные пользователи бот игнорирует." => {
            "You are linked as the owner. The bot ignores everyone else."
        }
        "Диктуйте с микрофона клавишей {} — прямо сейчас,\nили подключите Telegram-бота в настройках для голосовых сообщений." => {
            "Dictate from the microphone with {} — right now,\nor connect a Telegram bot in settings for voice messages."
        }
        "Добавить связь…" => "Add link…",
        "Запись" => "Entry",
        "Назначить «{input_tag}»" => "Assign «{input_tag}»",
        "Насколько похожими должны быть записи, чтобы связаться автоматически.\nРучные связи этой настройкой не затрагиваются и не удаляются никогда." => {
            "How similar entries must be to link automatically.\nManual links are never affected or removed by this setting."
        }
        "Нейросетевая модель эмбеддингов связывает записи по смыслу,\nдаже если слова разные (синонимы, перефразирование).\nСкачивается один раз (~250 МБ) и работает полностью локально." => {
            "A neural embedding model links entries by meaning,\neven when the words differ (synonyms, rephrasing).\nDownloaded once (~250 MB) and works fully locally."
        }
        "Программа бесплатна и развивается на энтузиазме.\nЕсли она экономит ваше время — можете угостить автора кофе." => {
            "The program is free and built on enthusiasm.\nIf it saves you time, you can buy the author a coffee."
        }
        "Распознавание речи — tinyasr, полностью на вашем компьютере.\nПереписка с ботом идёт через серверы Telegram — это транспорт,\nпрограмма сама ничего никуда не отправляет." => {
            "Speech recognition — tinyasr, entirely on your computer.\nBot messaging goes through Telegram servers — that's transport,\nthe program itself sends nothing anywhere."
        }
        "С этой меткой {} {}. Метка будет снята со всех этих записей —\nсами записи останутся в журнале. Отменить действие нельзя." => {
            "This tag is on {} {}. The tag will be removed from all of them —\nthe entries themselves stay in the journal. This cannot be undone."
        }
        "Семантические связи" => "Semantic links",
        "Создать «{input_tag}»" => "Create «{input_tag}»",
        "Удалить метку" => "Delete tag",
        "Удалить метку «{tag}»?" => "Delete tag «{tag}»?",
        "Экспорт сохраняет записи в файл JSON открытым текстом —\nхраните его как личный документ и удаляйте после переноса." => {
            "Export saves entries to a plain-text JSON file —\nkeep it as a personal document and delete after transfer."
        }
        "агент недоступен: {e}" => "agent unavailable: {e}",
        "в ответе нет версии" => "no version in response",
        "версия {}" => "version {}",
        "выход через трей" => "quit via tray",
        "журнал заблокирован" => "journal locked",
        "загрузка onnxruntime.dll: {e}" => "loading onnxruntime.dll: {e}",
        "запись слишком короткая" => "recording too short",
        "запись: {e}" => "write: {e}",
        "запуск onnxruntime: {e}" => "starting onnxruntime: {e}",
        "запуск модели: {e}" => "model start: {e}",
        "запуск приложения" => "application start",
        "игнорирую чужое голосовое от {from} (id {user_id})" => {
            "ignoring voice message from stranger {from} (id {user_id})"
        }
        "модель не загружена" => "model not loaded",
        "не скачалась модель {name}: {e}" => "model {name} failed to download: {e}",
        "неверный код или файл повреждён" => "wrong code or corrupted file",
        "нет входного устройства" => "no input device",
        "нет связи с telegram: {e}" => "no connection to telegram: {e}",
        "нет связи: {e}" => "no connection: {e}",
        "нет файлов модели в {}" => "no model files in {}",
        "обновление не скачано" => "update not downloaded",
        "ответ агента: {}" => "agent response: {}",
        "ответ не json: {e}" => "response is not json: {e}",
        "плохой ответ: {e}" => "bad response: {e}",
        "пустое аудио после декодирования" => "empty audio after decoding",
        "пустое имя" => "empty name",
        "расшифровываю…" => "transcribing…",
        "сервер вернул неожиданный формат" => "server returned unexpected format",
        "скачивание: {e}" => "download: {e}",
        "файл повреждён" => "file corrupted",
        "файл слишком маленький — загрузка оборвалась" => "file too small — download interrupted",
        "чтение: {e}" => "read: {e}",
        "эмодзи:" => "emoji:",
        "это не файл журнала Resh Voice: {e}" => "this is not a Resh Voice journal file: {e}",
        "— {} {}" => "— {} {}",
        "•  диктовка с микрофона в любое поле ввода — по горячей клавише\n•  голосовые из Telegram превращаются в заметки на вашем ПК\n•  журнал с поиском, метками и графом связей между записями\n•  всё работает локально: без облаков, журнал под шифрованием" => {
            "•  microphone dictation into any input field — via hotkey\n•  Telegram voice messages become notes on your PC\n•  journal with search, tags and a link graph between entries\n•  everything runs locally: no clouds, journal encrypted"
        }
        "← назад" => "← back",
        "Читать" => "Read",
        "поиск по записям…" => "search entries…",
        "показать целиком" => "show in full",
        "свернуть" => "collapse",

        _ => return None,
    })
}
