#![windows_subsystem = "windows"]
//! Resh Voice — локальный голосовой ввод для Windows.
//! Голосовые боту и диктовка с микрофона → tinyasr локально → автовставка в активное поле + журнал.

use eframe::egui;

mod appearance;
mod graph;
mod i18n;
mod audio;
mod crypto;
mod hotkey;
mod linker;
mod mic;
mod paste;
mod semantic;
mod updater;
mod telegram;
mod tray;

use serde::{Deserialize, Serialize};

/// Добавляет UTM-метки к ссылке на наш сайт — в аналитике видно,
/// что посетитель пришёл из приложения Resh Voice (и из какого места).
fn with_utm(url: &str, campaign: &str) -> String {
    if !url.contains("resh-team.ru") {
        return url.to_string();
    }
    let sep = if url.contains('?') { "&" } else { "?" };
    format!(
        "{url}{sep}utm_source=resh-voice&utm_medium=app&utm_campaign={campaign}"
    )
}

/// Открыть ссылку браузером по умолчанию через ShellExecute —
/// в отличие от `cmd /c start`, не мелькает консольное окно.
fn open_url(url: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let open: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let target: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let r = ShellExecuteW(
            std::ptr::null_mut(),
            open.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1, // SW_SHOWNORMAL
        );
        if r as isize <= 32 {
            log_line(&format!("open_url failed ({})", r as isize));
        }
    }
}

// id записи под курсором в этом кадре (0 — нет). Копирование по Ctrl+C.
thread_local! {
    static HOVER_ENTRY: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
fn set_hover_entry(id: u64) {
    HOVER_ENTRY.with(|c| c.set(id));
}
fn get_hover_entry() -> u64 {
    HOVER_ENTRY.with(|c| c.get())
}
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

// ---------- config ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Config {
    #[serde(default)]
    theme: appearance::Appearance,
    #[serde(default)]
    telegram_token: String,
    #[serde(default = "default_true")]
    autopaste: bool,
    #[serde(default = "default_lang")]
    lang: String,
    #[serde(default)]
    hotwords: String,
    #[serde(default)]
    pin_salt: String,
    #[serde(default)]
    pin_auth: String,
    #[serde(default = "default_hotkey")]
    hotkey: String,
    #[serde(default = "default_lock_hotkey")]
    lock_hotkey: String,
    /// основная область графа: "" = весь граф, "fav", "tag:<имя>"
    #[serde(default)]
    graph_home: String,
    #[serde(default = "default_hotkey_mode")]
    hotkey_mode: String,
    #[serde(default)]
    mic_device: String,

    /// telegram user id владельца; 0 — ещё не привязан, первый написавший станет владельцем
    #[serde(default)]
    allowed_user_id: i64,
    /// порог автоматического связывания: выше — меньше, но точнее связи
    #[serde(default = "default_link_threshold")]
    link_threshold: f32,
    /// пользователь отказался от кода защиты при первом запуске — больше не спрашивать
    #[serde(default)]
    pin_declined: bool,
    /// семантические связи: докачиваемая модель эмбеддингов для синонимов и перефразов
    #[serde(default)]
    semantic_links: bool,
    /// id новостей, которые пользователь уже видел (для счётчика непрочитанных)
    #[serde(default)]
    news_seen: Vec<String>,
    /// выбранные пользователем цвета меток: метка → индекс палитры
    #[serde(default)]
    tag_colors: std::collections::HashMap<String, u8>,
    /// язык интерфейса: "auto" (по системе), "ru", "en"
    #[serde(default)]
    ui_language: String,
}

fn default_true() -> bool {
    true
}
fn default_lang() -> String {
    "ru".to_string()
}
fn default_link_threshold() -> f32 {
    0.28
}

fn default_lock_hotkey() -> String {
    "Ctrl+Shift+L".to_string()
}
fn default_hotkey() -> String {
    "Ctrl+Shift+D".to_string()
}
fn default_hotkey_mode() -> String {
    "toggle".to_string()
}

fn config_path() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("dictaphone-config.json")
}

fn log_path() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("dictaphone.log")
}

fn log_line(msg: &str) {
    use std::io::Write;
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
    {
        let _ = writeln!(f, "[{ts}] {msg}");
    }
}

fn load_config() -> Config {
    let p = config_path();
    if let Ok(text) = std::fs::read_to_string(&p) {
        if let Ok(cfg) = serde_json::from_str(&text) {
            return cfg;
        }
    }
    Config {
        theme: Default::default(),
        telegram_token: String::new(),
        autopaste: true,
        lang: default_lang(),
        hotwords: String::new(),
        allowed_user_id: 0,
        link_threshold: default_link_threshold(),
        pin_salt: String::new(),
        pin_auth: String::new(),
        hotkey: default_hotkey(),
        lock_hotkey: default_lock_hotkey(),
        graph_home: String::new(),
        hotkey_mode: default_hotkey_mode(),
        mic_device: String::new(),
        pin_declined: false,
        semantic_links: false,
        news_seen: Vec::new(),
        tag_colors: Default::default(),
        ui_language: String::new(),
    }
}

fn save_config(cfg: &Config) {
    if let Ok(text) = serde_json::to_string_pretty(cfg) {
        let _ = std::fs::write(config_path(), text);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct LinksFile {
    /// связи, созданные пользователем вручную — не удаляются пересчётом никогда
    manual: Vec<(u64, u64)>,
    /// автоматические связи, которые пользователь удалил — не воскресают
    hidden: Vec<(u64, u64)>,
}

fn links_path() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("dictaphone-links.json")
}

fn load_links_file() -> LinksFile {
    std::fs::read(links_path())
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

fn save_links_file(lf: &LinksFile) {
    if let Ok(t) = serde_json::to_string_pretty(lf) {
        let _ = std::fs::write(links_path(), t);
    }
}

fn pair_key(a: u64, b: u64) -> (u64, u64) {
    (a.min(b), a.max(b))
}

fn journal_path() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("dictaphone-journal.bin")
}

/// Журнал шифруется ключом из PIN, если PIN установлен; без PIN — plaintext JSON.
fn save_journal(entries: &[Entry], key: Option<&[u8; 32]>, pin_set: bool) {
    let json = match serde_json::to_vec(entries) {
        Ok(j) => j,
        Err(_) => return,
    };
    let data = if pin_set {
        match key {
            Some(k) => match crypto::encrypt(k, &json) {
                Ok(enc) => enc,
                Err(_) => return,
            },
            // ключ ещё не выведен (приложение не разблокировали) — не пишем plaintext вместо шифра
            None => return,
        }
    } else {
        json
    };
    let _ = std::fs::write(journal_path(), data);
}

fn load_journal(key: Option<&[u8; 32]>, pin_set: bool) -> Vec<Entry> {
    let data = match std::fs::read(journal_path()) {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };
    let json = if pin_set {
        match key.and_then(|k| crypto::decrypt(k, &data).ok()) {
            Some(j) => j,
            None => return Vec::new(),
        }
    } else {
        data
    };
    let mut entries: Vec<Entry> = serde_json::from_slice(&json).unwrap_or_default();
    // миграция 0.8.0: у записи может быть только одна метка — лишние отбрасываем
    for e in &mut entries {
        e.tags.truncate(1);
    }
    entries
}

// ---------- journal entries ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    id: u64,
    ts: i64,
    text: String,
    from: String,
    duration: u32,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    fav: bool,
    #[serde(skip)]
    editing: bool,
}

fn norm_tag(s: &str) -> String {
    s.trim().to_lowercase()
}

/// Голосовая команда в начале диктовки: «метка футбол <текст>» — первые два слова
/// не входят в текст записи, а второе становится её меткой (новой или существующей).
/// Срабатывает только если «метка» — самое первое слово; в середине фразы — обычный текст.
fn extract_voice_tag(text: &str) -> (Option<String>, String) {
    let t = text.trim_start();
    // вычленяем первые два слова с их байтовыми позициями, остаток — как есть
    let mut pos = 0usize;
    let mut words: Vec<&str> = Vec::new();
    for _ in 0..2 {
        pos += t[pos..].chars().take_while(|c| c.is_whitespace()).map(char::len_utf8).sum::<usize>();
        let start = pos;
        pos += t[pos..].chars().take_while(|c| !c.is_whitespace()).map(char::len_utf8).sum::<usize>();
        if pos == start {
            return (None, text.to_string());
        }
        words.push(&t[start..pos]);
    }
    let clean = |w: &str| norm_tag(w.trim_matches(|c: char| !c.is_alphanumeric()));
    if clean(words[0]) != "метка" {
        return (None, text.to_string());
    }
    let tag = clean(words[1]);
    let rest = t[pos..].trim();
    // команда без текста записи или без слова-метки — не команда вовсе
    if tag.is_empty() || rest.is_empty() {
        return (None, text.to_string());
    }
    (Some(tag), rest.to_string())
}

/// Цвет метки: детерминированный оттенок из хэша строки, читаемый на обеих темах.
/// Предложенные цвета меток — оттенки, читаемые текстом на обеих темах.
const TAG_PALETTE_HUES: [f32; 8] = [0.58, 0.33, 0.13, 0.0, 0.72, 0.87, 0.47, 0.07];

fn palette_color(i: u8) -> egui::Color32 {
    let hue = TAG_PALETTE_HUES[(i as usize) % TAG_PALETTE_HUES.len()];
    egui::ecolor::Hsva::new(hue, 0.55, 0.74, 1.0).into()
}

/// Эмодзи на выбор для меток — одиночные кодпоинты без ZWJ-последовательностей.
const TAG_EMOJIS: &[&str] = &[
    "😀", "😊", "😎", "🤔", "👍", "❤", "⭐", "🔥", "💡", "🎯",
    "📝", "💼", "🏠", "🛒", "🎮", "🎵", "📚", "⚽", "🐱", "🌸",
];

fn is_emoji_char(c: char) -> bool {
    let u = c as u32;
    u >= 0x1F000 || (0x2600..=0x27BF).contains(&u) || u == 0xFE0F || u == 0x200D
}

/// Убирает ведущие эмодзи и пробелы после них — чтобы заменить эмодзи-префикс метки.
fn strip_leading_emoji(s: &str) -> &str {
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if is_emoji_char(c) {
            rest = &rest[c.len_utf8()..];
        } else {
            break;
        }
    }
    rest.trim_start()
}

/// Ставит эмодзи-префикс в начало строки (заменяя существующий); пустой эмодзи — снимает.
fn set_tag_emoji(text: &mut String, emoji: &str) {
    let body = strip_leading_emoji(text).to_string();
    *text = if emoji.is_empty() {
        body
    } else {
        format!("{emoji} {body}")
    };
}

/// Ведущий эмодзи-префикс строки (пусто, если его нет).
fn leading_emoji(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if is_emoji_char(c) {
            out.push(c);
        } else {
            break;
        }
    }
    out
}

/// Ряд выбора эмодзи: клик ставит эмодзи в начало текста, «×» убирает.
/// Текущий выбор подсвечен: выбранный эмодзи или ×, если эмодзи нет.
fn emoji_picker_row(ui: &mut egui::Ui, text: &mut String) {
    let current = leading_emoji(text);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
        ui.label(egui::RichText::new(i18n::t("эмодзи:")).small().weak());
        let hl = egui::Stroke::new(1.8, ui.visuals().hyperlink_color);
        let none_btn = egui::Button::new(egui::RichText::new("×")).corner_radius(5);
        let none_btn = if current.is_empty() { none_btn.stroke(hl) } else { none_btn };
        if ui.add(none_btn).on_hover_text(i18n::t("без эмодзи")).clicked() {
            set_tag_emoji(text, "");
        }
        for em in TAG_EMOJIS {
            let mut btn = egui::Button::new(egui::RichText::new(*em)).corner_radius(5);
            if current == *em {
                btn = btn.stroke(hl);
            }
            if ui.add(btn).clicked() {
                if current == *em {
                    set_tag_emoji(text, ""); // повторный клик снимает выбор
                } else {
                    set_tag_emoji(text, em);
                }
            }
        }
    });
}

/// Центрирует ряд кнопок в диалоге: измеряет текст и отступает слева.
fn centered_row(ui: &mut egui::Ui, texts: &[&str], add: impl FnOnce(&mut egui::Ui)) {
    let font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .cloned()
        .unwrap_or_default();
    let pad = ui.style().spacing.button_padding.x * 2.0;
    let gap = ui.spacing().item_spacing.x;
    let mut w = gap * texts.len().saturating_sub(1) as f32;
    for t in texts {
        let tw = ui.fonts(|f| {
            f.layout_no_wrap((*t).to_string(), font.clone(), egui::Color32::WHITE)
                .size()
                .x
        });
        w += tw + pad;
    }
    ui.horizontal(|ui| {
        ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
        add(ui);
    });
}

/// Контрастный цвет текста для чипа, залитого цветом метки.
fn chip_text_color(bg: egui::Color32) -> egui::Color32 {
    let lum = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
    if lum > 150.0 {
        egui::Color32::from_rgb(35, 35, 40)
    } else {
        egui::Color32::WHITE
    }
}

/// Чип метки: заливка цветом, контрастный текст — читается на любом фоне.
fn tag_chip(text: impl Into<String>, color: egui::Color32, size: f32) -> egui::Button<'static> {
    egui::Button::new(
        egui::RichText::new(text.into())
            .size(size)
            .color(chip_text_color(color)),
    )
    .fill(color)
    .corner_radius(9)
}

/// Плавный переход между двумя цветами по каналам RGB.
fn lerp_color(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    egui::Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Ломаная сектора круга: центр + точки дуги от start до end (радианы, по часовой от -Y).
fn pie_sector(center: egui::Pos2, r: f32, start: f32, end: f32) -> Vec<egui::Pos2> {
    let mut pts = vec![center];
    let steps = 8;
    for i in 0..=steps {
        let a = start + (end - start) * (i as f32 / steps as f32);
        pts.push(center + egui::vec2(a.sin() * r, -a.cos() * r));
    }
    pts
}

/// Градиентная линия от цвета ca к цвету cb, прозрачность alpha на всей длине.
fn gradient_line(
    painter: &egui::Painter,
    a: egui::Pos2,
    b: egui::Pos2,
    ca: egui::Color32,
    cb: egui::Color32,
    width: f32,
    alpha: u8,
) {
    const SEGS: usize = 12;
    for i in 0..SEGS {
        let t0 = i as f32 / SEGS as f32;
        let t1 = (i + 1) as f32 / SEGS as f32;
        let base = lerp_color(ca, cb, (t0 + t1) / 2.0);
        let col = egui::Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha);
        painter.line_segment(
            [a.lerp(b, t0), a.lerp(b, t1)],
            egui::Stroke::new(width, col),
        );
    }
}

/// Цвет метки: выбранный пользователем из палитры, иначе детерминированный оттенок из хэша строки.
fn tag_color(tag: &str, colors: &std::collections::HashMap<String, u8>) -> egui::Color32 {
    if let Some(&i) = colors.get(tag) {
        return palette_color(i);
    }
    let mut h: u32 = 5381;
    for b in tag.bytes() {
        h = h.wrapping_mul(33).wrapping_add(b as u32);
    }
    let hue = (h % 360) as f32 / 360.0;
    egui::ecolor::Hsva::new(hue, 0.52, 0.72, 1.0).into()
}

#[derive(Clone, PartialEq)]
enum TagFilter {
    All,
    Inbox,
    Fav,
    Tagged,
    Tag(String),
}

impl TagFilter {
    fn matches(&self, e: &Entry) -> bool {
        match self {
            TagFilter::All => true,
            TagFilter::Inbox => e.tags.is_empty() && !e.fav,
            TagFilter::Fav => e.fav,
            TagFilter::Tagged => !e.tags.is_empty() || e.fav,
            TagFilter::Tag(t) => e.tags.iter().any(|x| x == t),
        }
    }
    fn label(&self) -> String {
        match self {
            TagFilter::All => i18n::t("Все").into(),
            TagFilter::Inbox => i18n::t("Входящие").into(),
            TagFilter::Fav => i18n::t("★ Избранное").into(),
            TagFilter::Tagged => i18n::t("Размеченные").into(),
            TagFilter::Tag(t) => t.clone(),
        }
    }
}

/// Правая выезжающая панель связей: список связанных записей и просмотр записей внутри неё.
/// что сейчас записываем в диалоге захвата сочетания
#[derive(Clone, Copy, PartialEq)]
enum HkCapture {
    Mic,
    Lock,
}

struct LinkPanel {
    /// запись журнала, чьи связи показаны исходным списком
    root: u64,
    /// стек «проваливания»: последний id — открытая сейчас запись; пусто — режим списка
    history: Vec<u64>,
    search: String,
}

/// Усекает текст так, чтобы он занимал не больше `max_lines` строк при заданной
/// ширине — многоточие в конце. Раскладка галочек в egui кэшируется, так что
/// повторные прогоны бинарного поиска по кадрам почти бесплатны.
fn truncate_lines(ui: &egui::Ui, text: &str, size: f32, width: f32, max_lines: usize) -> String {
    let font = egui::FontId::proportional(size);
    let probe = |s: String| {
        ui.fonts(|f| f.layout(s, font.clone(), egui::Color32::WHITE, width))
            .rows
            .len()
    };
    if probe(text.to_string()) <= max_lines {
        return text.to_string();
    }
    let total = text.chars().count();
    let (mut lo, mut hi) = (0usize, total);
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let cand: String = text.chars().take(mid).collect();
        if probe(format!("{}…", cand.trim_end())) <= max_lines {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let cut: String = text.chars().take(lo).collect();
    format!("{}…", cut.trim_end())
}

/// Название месяца в именительном падеже для шапки календаря.
fn month_name(m: u32) -> &'static str {
    let ru = ["", "Январь", "Февраль", "Март", "Апрель", "Май", "Июнь", "Июль", "Август", "Сентябрь", "Октябрь", "Ноябрь", "Декабрь"];
    let en = ["", "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    match i18n::lang() {
        i18n::Lang::Ru => ru[m as usize],
        i18n::Lang::En => en[m as usize],
    }
}

/// Короткие подписи дней недели, начиная с понедельника.
fn weekdays_short() -> [&'static str; 7] {
    match i18n::lang() {
        i18n::Lang::Ru => ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"],
        i18n::Lang::En => ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"],
    }
}

/// Дата записи коротко для карточек и превью.
fn fmt_entry_date(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|d| d.with_timezone(&chrono::Local).format("%d.%m %H:%M").to_string())
        .unwrap_or_default()
}

type PanelInfo = std::collections::HashMap<u64, (i64, String, String, Vec<String>, u32)>;

/// Карточка связанной записи в правой панели: клик проваливается внутрь записи.
fn push_card(ui: &mut egui::Ui, info: &PanelInfo, base: u64, id: u64, score: f32, push: &mut Option<u64>) {
    let Some((ts, text, _, _, _)) = info.get(&id) else { return };
    let inner = egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(fmt_entry_date(*ts)).size(13.5).strong());
            ui.weak(format!("{:.0}%", score * 100.));
        });
        let mut chars = text.trim().chars();
        let mut snip: String = chars.by_ref().take(160).collect();
        if chars.next().is_some() {
            snip.push('…');
        }
        ui.add(egui::Label::new(egui::RichText::new(snip).size(14.5)).wrap());
    });
    let click = ui.interact(
        inner.response.rect,
        ui.id().with(("linkcard", base, id)),
        egui::Sense::click(),
    );
    if click.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        set_hover_entry(id);
    }
    if click.clicked() {
        *push = Some(id);
    }
    ui.add_space(4.0);
}

fn tag_counts(entries: &[Entry]) -> Vec<(String, usize)> {
    let mut m: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for e in entries {
        for t in &e.tags {
            *m.entry(t.clone()).or_insert(0) += 1;
        }
    }
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

fn recent_tags(entries: &[Entry], n: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut es: Vec<&Entry> = entries.iter().collect();
    es.sort_by_key(|e| -e.ts);
    for e in es {
        for t in &e.tags {
            if !out.contains(t) {
                out.push(t.clone());
                if out.len() >= n {
                    return out;
                }
            }
        }
    }
    out
}

// языки встроенной модели en-ru-uk.tzf
const LANGS: &[(&str, &str)] = &[
    ("ru", "Русский"),
    ("en", "English"),
    ("uk", "Українська"),
];

fn lang_name(code: &str) -> String {
    LANGS
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, n)| n.to_string())
        .unwrap_or_else(|| code.to_string())
}

/// Переносимый формат журнала: id не экспортируем — на разных машинах счётчики
/// независимы и совпадают, поэтому дедупликация только по содержимому (ts + текст).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ExportEntry {
    ts: i64,
    text: String,
    from: String,
    duration: u32,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    fav: bool,
}

fn export_journal(entries: &[Entry]) -> Result<PathBuf, String> {
    let path = rfd::FileDialog::new()
        .set_title(i18n::t("Сохранить журнал"))
        .set_file_name("resh-voice-journal.json")
        .add_filter(i18n::t("Журнал Resh Voice"), &["json"])
        .save_file()
        .ok_or("отменено")?;
    let rows: Vec<ExportEntry> = entries
        .iter()
        .map(|e| ExportEntry { ts: e.ts, text: e.text.clone(), from: e.from.clone(), duration: e.duration, tags: e.tags.clone(), fav: e.fav })
        .collect();
    let json = serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?;
    std::fs::write(&path, json).map_err(|e| i18n::fmt(i18n::t("запись: {e}"), &[&e]))?;
    Ok(path)
}

/// Возвращает (добавлено, дублей пропущено).
fn import_journal(entries: &mut Vec<Entry>, next_id: &mut u64) -> Result<(usize, usize), String> {
    let path = rfd::FileDialog::new()
        .set_title(i18n::t("Загрузить журнал"))
        .add_filter(i18n::t("Журнал Resh Voice"), &["json"])
        .pick_file()
        .ok_or("отменено")?;
    let data = std::fs::read(&path).map_err(|e| i18n::fmt(i18n::t("чтение: {e}"), &[&e]))?;
    let rows: Vec<ExportEntry> = serde_json::from_slice(&data)
        .map_err(|e| i18n::fmt(i18n::t("это не файл журнала Resh Voice: {e}"), &[&e]))?;
    let mut added = 0usize;
    let mut dupes = 0usize;
    for row in rows {
        let exists = entries.iter().any(|e| e.ts == row.ts && e.text == row.text);
        if exists {
            dupes += 1;
            continue;
        }
        entries.push(Entry {
            id: *next_id,
            ts: row.ts,
            text: row.text,
            from: row.from,
            duration: row.duration,
            tags: row.tags,
            fav: row.fav,
            editing: false,
        });
        *next_id += 1;
        added += 1;
    }
    entries.sort_by(|a, b| b.ts.cmp(&a.ts));
    Ok((added, dupes))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NewsItem {
    #[serde(default)]
    id: String,
    #[serde(default)]
    date: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    url: String,
}

const NEWS_URL: &str = "https://resh-team.ru/api/news.json";

fn fetch_news() -> Result<Vec<NewsItem>, String> {
    let connector = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
    let agent = ureq::AgentBuilder::new()
        .timeout_read(std::time::Duration::from_secs(10))
        .timeout_connect(std::time::Duration::from_secs(8))
        .tls_connector(std::sync::Arc::new(connector))
        .build();
    let resp = agent
        .get(NEWS_URL)
        .call()
        .map_err(|e| i18n::fmt(i18n::t("нет связи: {e}"), &[&e]))?;
    let text = resp.into_string().map_err(|e| e.to_string())?;
    // принимаем оба формата: {"news": [...]} и просто [...]
    let items: Vec<NewsItem> = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| {
            if let Some(arr) = v.get("news") {
                serde_json::from_value(arr.clone()).ok()
            } else {
                serde_json::from_value(v).ok()
            }
        })
        .ok_or(i18n::t("сервер вернул неожиданный формат"))?;
    Ok(items)
}

fn news_cache_path() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("resh-voice-news.json")
}

// ---------- shared pipeline messages ----------

enum PipeMsg {
    Transcribed {
        ts: i64,
        from: String,
        duration: u32,
        text: String,
        // окно, которое было активно в момент старта записи — восстанавливаем фокус перед вставкой
        hwnd: isize,
    },
    Recording(bool),
    Level(f32),
    Status(String),
    OwnerBound { user_id: i64, name: String },
}

// ---------- transcription worker state ----------

struct AsrEngine {
    models: tinyasr::Models,
}

/// Скачать .gz с сервера и распаковать в dest. Прогресс — в колбэк (0..100).
fn download_gz(url: &str, dest: &PathBuf, progress: &dyn Fn(u32)) -> Result<(), String> {
    use std::io::Read;
    let connector = ureq::native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
    let agent = ureq::AgentBuilder::new()
        .tls_connector(std::sync::Arc::new(connector))
        .build();
    let resp = agent.get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let total: u64 = resp
        .header("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut reader = resp.into_reader();
    let part = dest.with_extension("part");
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    {
        use std::io::Write;
        let mut gz = flate2::write::GzDecoder::new(&mut file);
        let mut buf = [0u8; 65536];
        let mut done: u64 = 0;
        let mut last_pct = 0u32;
        loop {
            let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            gz.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            done += n as u64;
            if total > 0 {
                let pct = (done * 100 / total).min(100) as u32;
                if pct != last_pct {
                    last_pct = pct;
                    progress(pct);
                }
            }
        }
        gz.finish().map_err(|e| e.to_string())?;
    }
    drop(file);
    std::fs::rename(&part, dest).map_err(|e| e.to_string())?;
    Ok(())
}

impl AsrEngine {
    /// Модели лежат рядом с exe в models/tinyasr — программа полностью portable.
    /// При первом запуске недостающие файлы скачиваются с сервера (~36 МБ в gzip).
    fn model_dir() -> PathBuf {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."))
            .join("models")
            .join("tinyasr")
    }

    fn load(progress: Option<&dyn Fn(u32)>) -> Result<Self, String> {
        let dir = Self::model_dir();
        let asr = dir.join("en-ru-uk.tzf");
        let vad = dir.join("silero_vad.onnx");
        let para = dir.join("tinypar.tpar");
        let missing: Vec<&str> = [
            ("en-ru-uk.tzf", &asr),
            ("silero_vad.onnx", &vad),
            ("tinypar.tpar", &para),
        ]
        .iter()
        .filter(|(_, p)| !p.exists())
        .map(|(n, _)| *n)
        .collect();
        if !missing.is_empty() {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let base = "https://resh-team.ru/uploads/models/tinyasr";
            for name in missing {
                let url = format!("{base}/{name}.gz");
                let dest = dir.join(name);
                let nop = |_| {};
                let cb = progress.unwrap_or(&nop);
                download_gz(&url, &dest, &cb)
                    .map_err(|e| i18n::fmt(i18n::t("не скачалась модель {name}: {e}"), &[&name, &e]))?;
            }
        }
        if !asr.exists() || !vad.exists() {
            return Err(i18n::fmt(i18n::t("нет файлов модели в {}"), &[&(dir.display())]));
        }
        let mut models = tinyasr::Models::load_file(&asr, &vad).map_err(|e| e.to_string())?;
        models.set_threads(4);
        let para = dir.join("tinypar.tpar");
        if para.exists() {
            if let Ok(bytes) = std::fs::read(&para) {
                let _ = models.set_para(Some(&bytes));
            }
        }
        Ok(AsrEngine { models })
    }

    fn transcribe(&self, pcm: &[f32], lang: &str, hotwords: &[&str]) -> Result<String, String> {
        let mut t = tinyasr::Transcription::new(&self.models, lang, tinyasr::DEFAULT_BEAM)?;
        if !hotwords.is_empty() {
            t.set_context_phrases(hotwords, 0.0);
        }
        t.push(pcm);
        t.finish();
        let mut out = String::new();
        for piece in t {
            for w in piece {
                if !out.is_empty() && !w.join {
                    out.push(' ');
                }
                out.push_str(w.text.trim());
            }
        }
        Ok(out.trim().to_string())
    }
}

// ---------- main app ----------

use tray::TrayCmd;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum SettingsPage {
    General,
    Dictation,
    Telegram,
    Journal,
    Security,
}

struct App {
    cfg: Config,
    entries: Vec<Entry>,
    next_id: u64,
    rx: Receiver<PipeMsg>,
    ctrl_tx: Sender<()>,
    status: String,
    bot_running: bool,
    stop_flag: Arc<AtomicBool>,
    paste_log: String,
    prev_status: String,
    prev_paste: String,
    status_at: f64,
    paste_at: f64,
    recording: bool,
    rec_level: f32,
    // защита и состояние интерфейса
    locked: bool,
    show_pin_setup: bool,
    pin_input: String,
    pin_error: String,
    enc_key: Option<[u8; 32]>,
    journal_dirty: bool,
    show_settings: bool,
    show_about: bool,
    show_news: bool,
    news: Vec<NewsItem>,
    news_rx: Option<Receiver<Result<Vec<NewsItem>, String>>>,
    news_msg: String,
    news_loaded_at: std::time::Instant,
    pin_new1: String,
    pin_new2: String,
    pin_remove: String,
    settings_msg: String,
    tray_rx: Receiver<TrayCmd>,
    tray_hwnd: Option<isize>,
    window: tray::Window,
    filter: String,
    confirm_delete: Option<u64>,
    /// полноэкранное чтение записи по клику на карточку
    reading_entry: Option<u64>,
    /// чтение только что открыто: первый кадр игнорируем закрытие,
    /// иначе модалка мгновенно схлопывается тем же кликом, что её открыл
    reading_just_opened: bool,
    expanded_links: std::collections::HashSet<u64>,
    tag_filter: TagFilter,
    graph_scope: TagFilter,
    graph_pos_cache: std::collections::HashMap<String, std::collections::HashMap<u64, egui::Pos2>>,
    tag_input_for: Option<u64>,
    tag_pick_for: Option<u64>,
    tag_input: String,
    tag_focus_pending: bool,
    tag_color_pick: u8,
    tag_delete_confirm: Option<String>,
    /// редактирование метки в настройках: исходное имя, черновик нового, выбранный цвет
    tag_edit: Option<String>,
    tag_edit_input: String,
    tag_edit_color: u8,
    link_panel: Option<LinkPanel>,
    // глобальный хоткей блокировки
    lock_rx: Option<Receiver<()>>,
    lock_stop: Option<Arc<AtomicBool>>,
    lock_hotkey_active: String,
    // захват сочетания «как в играх»
    capture: Option<HkCapture>,
    capture_armed: bool,
    /// фильтр журнала по дате (локальный день)
    /// фильтр журнала по датам: (с, по) включительно; один день — когда равны
    date_filter: Option<(chrono::NaiveDate, chrono::NaiveDate)>,
    /// открытый в календаре месяц (первое число)
    cal_month: Option<chrono::NaiveDate>,
    /// мастер подключения бота: номер шага 0..=4, None — закрыт
    bot_wizard: Option<usize>,
    /// текстуры скриншотов мастера (ленивая загрузка)
    bot_wizard_tex: Vec<egui::TextureHandle>,
    settings_page: SettingsPage,
    mic_list: Vec<String>,
    tg_check: Option<Receiver<Result<String, String>>>,
    tg_check_msg: String,
    lang_search: String,
    links: Vec<(u64, u64, f32)>,
    link_rx: Option<Receiver<Vec<(u64, u64, f32)>>>,
    links_dirty: bool,
    scroll_to: Option<u64>,
    view_graph: bool,
    graph_pos: std::collections::HashMap<u64, egui::Pos2>,
    graph_drag: Option<u64>,
    /// протягивание связи shift+drag: от какого узла тянем линию
    link_drag_from: Option<u64>,
    /// поиск второй записи для связи: исходный узел
    link_search_src: Option<u64>,
    link_search_q: String,
    graph_dirty: bool,
    graph_zoom: f32,
    graph_pan: egui::Vec2,
    /// базовый масштаб «вписать в экран»; 0.0 = пересчитать один раз
    graph_fit: f32,
    /// центр раскладки на момент расчёта fit — заморожен, чтобы не уплывал при drag
    graph_mid: egui::Pos2,
    manual_links: Vec<(u64, u64)>,
    hidden_links: Vec<(u64, u64)>,
    /// объединённые связи: (a, b, сила, ручная)
    merged_links: Vec<(u64, u64, f32, bool)>,
    graph_selected: Option<u64>,
    link_from: Option<u64>,
    sem_state: semantic::SemState,
    sem_model: Option<semantic::SharedModel>,
    sem_rx: Option<std::sync::mpsc::Receiver<semantic::SemMsg>>,
    embeddings_shared: std::sync::Arc<std::sync::Mutex<semantic::Embeddings>>,
    upd_state: updater::UpdState,
    upd_rx: Option<Receiver<updater::UpdMsg>>,
    /// показывать всплывающее уведомление о новой версии (только если обновление есть)
    upd_notify: bool,
}

pub fn beep(ok: bool) {
    // звуковая индикация старта/стопа записи — окно обычно скрыто в трее
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
        MessageBeep(if ok { 0x00000040 } else { 0x00000010 });
    }
}

fn pin_is_set(cfg: &Config) -> bool {
    !cfg.pin_auth.is_empty() && !cfg.pin_salt.is_empty()
}

/// Опрос клавиатуры для захвата сочетания: (ctrl, shift, alt, vk первой нажатой клавиши, esc).
/// Virtual-key коды позиционные и не зависят от раскладки — совпадают с тем, что ждёт RegisterHotKey.
fn hk_scan() -> (bool, bool, bool, Option<u32>, bool) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    unsafe {
        let down = |vk: u16| (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0;
        let ctrl = down(VK_CONTROL as u16);
        let shift = down(VK_SHIFT as u16);
        let alt = down(VK_MENU as u16);
        let esc = down(VK_ESCAPE as u16);
        let mut key = None;
        for vk in (0x30u16..=0x39).chain(0x41..=0x5A).chain(0x70..=0x7B).chain([0x20]) {
            if down(vk) {
                key = Some(vk as u32);
                break;
            }
        }
        (ctrl, shift, alt, key, esc)
    }
}

fn hk_vk_name(vk: u32) -> Option<String> {
    match vk {
        0x30..=0x39 | 0x41..=0x5A => Some((vk as u8 as char).to_string()),
        0x70..=0x7B => Some(format!("F{}", vk - 0x70 + 1)),
        0x20 => Some("Space".to_string()),
        _ => None,
    }
}

/// Расшифровка настройки основной области графа; отсутствующая метка → весь граф.
fn graph_home_filter(cfg: &Config, entries: &[Entry]) -> TagFilter {
    if cfg.graph_home == "fav" {
        TagFilter::Fav
    } else if let Some(t) = cfg.graph_home.strip_prefix("tag:") {
        if entries.iter().any(|e| e.tags.iter().any(|x| x == t)) {
            TagFilter::Tag(t.to_string())
        } else {
            TagFilter::All
        }
    } else {
        TagFilter::All
    }
}

fn hk_combo(ctrl: bool, shift: bool, alt: bool, vk: u32) -> Option<String> {
    let key = hk_vk_name(vk)?;
    let mut parts = Vec::new();
    if ctrl { parts.push("Ctrl".to_string()); }
    if shift { parts.push("Shift".to_string()); }
    if alt { parts.push("Alt".to_string()); }
    parts.push(key);
    Some(parts.join("+"))
}

/// Окно, активное прямо сейчас — захватываем в момент старта записи,
/// чтобы вернуть фокус перед вставкой текста.
fn foreground_hwnd() -> isize {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as isize }
}

/// Все клавиши хоткея всё ещё зажаты? (для режима «удерживать»)
fn hotkey_still_down(mods: u32, vk: u32) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    unsafe {
        let down = |k: i32| (GetAsyncKeyState(k) as u16) & 0x8000 != 0;
        if !down(vk as i32) {
            return false;
        }
        if mods & MOD_CONTROL != 0 && !down(VK_CONTROL as i32) {
            return false;
        }
        if mods & MOD_SHIFT != 0 && !down(VK_SHIFT as i32) {
            return false;
        }
        if mods & MOD_ALT != 0 && !down(VK_MENU as i32) {
            return false;
        }
        if mods & MOD_WIN != 0 && !down(VK_LWIN as i32) && !down(VK_RWIN as i32) {
            return false;
        }
        true
    }
}

fn spawn_pipeline(cfg: Config, tx: tray::UiSender<PipeMsg>, stop: Arc<AtomicBool>, ctrl_rx: Receiver<()>) {
    std::thread::spawn(move || {
        // telegram worker — только если есть токен; микрофон работает и без него
        let has_token = !cfg.telegram_token.trim().is_empty();
        let (btx, brx) = channel();
        let mut tg_handle = None;
        if has_token {
            let stop2 = stop.clone();
            let token = cfg.telegram_token.clone();
            tg_handle = Some(std::thread::spawn(move || telegram::run_worker(token, btx, stop2)));
        }

        let mut owner: i64 = cfg.allowed_user_id;
        let asr_dir = AsrEngine::model_dir();
        let need_download = !asr_dir.join("en-ru-uk.tzf").exists();
        let engine = match AsrEngine::load(Some(&|pct| {
            let _ = tx.send(PipeMsg::Status(i18n::fmt(i18n::t("скачиваю модель распознавания… {pct}%"), &[&pct])));
        })) {
            Ok(e) => Some(e),
            Err(e) => {
                let _ = tx.send(PipeMsg::Status(i18n::fmt(i18n::t("модель не загружена: {e}"), &[&e])));
                None
            }
        };
        if need_download && engine.is_some() {
            let _ = tx.send(PipeMsg::Status(i18n::t("модель скачана").into()));
        }
        let hotwords: Vec<String> = cfg
            .hotwords
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        // хоткey диктовки с микрофона: слушатель шлёт () при каждом нажатии
        let (hk_tx, hk_rx) = channel::<()>();
        let hk_parsed = hotkey::parse_hotkey(&cfg.hotkey);
        if let Some((mods, vk)) = hk_parsed {
            hotkey::spawn_hotkey_listener(mods, vk, hk_tx.clone(), stop.clone());
        } else {
            log_line(&i18n::fmt(i18n::t("hotkey «{}» не распознан — диктовка с микрофона выключена"), &[&(cfg.hotkey)]));
        }
        let hold_mode = cfg.hotkey_mode == "hold";
        let mut mic_session: Option<mic::CaptureSession> = None;
        let mut rec_hwnd: isize = 0;

        let sender = telegram::TelegramBot::new(&cfg.telegram_token);

        // WM_HOTKEY при удержании клавиши приходит ПОВТОРНО (автоповтор клавиатуры) —
        // поэтому после каждого принятого нажатия ждём полного отпускания комбинации,
        // иначе hold-режим превращается в мигалку старт/стоп. Кнопка «стоп» оверлея
        // не фильтруется — она не зависит от клавиш.
        let mut hk_armed = true;

        while !stop.load(Ordering::Relaxed) {
            // перевзводим затвор, как только комбинация полностью отпущена
            if !hk_armed {
                if let Some((m, v)) = hk_parsed {
                    if !hotkey_still_down(m, v) {
                        hk_armed = true;
                    }
                } else {
                    hk_armed = true;
                }
            }
            let mut toggle = false;
            while ctrl_rx.try_recv().is_ok() {
                toggle = true;
            }
            let mut hk_hit = false;
            while hk_rx.try_recv().is_ok() {
                hk_hit = true;
            }
            if hk_hit && hk_armed {
                toggle = true;
                hk_armed = false;
            }
            if toggle {
                if let Some(session) = mic_session.take() {
                    beep(false);
                    let _ = tx.send(PipeMsg::Recording(false));
                    let _ = tx.send(PipeMsg::Status(i18n::t("расшифровываю…").into()));
                    let result = session.stop_and_samples().and_then(|pcm| {
                        let dur = (pcm.len() / 16000) as u32;
                        let eng = engine
                            .as_ref()
                            .ok_or_else(|| i18n::t("модель не загружена").to_string())?;
                        let hw: Vec<&str> = hotwords.iter().map(|s| s.as_str()).collect();
                        eng.transcribe(&pcm, &cfg.lang, &hw).map(|t| (t, dur))
                    });
                    match result {
                        Ok((text, dur)) => {
                            if text.is_empty() {
                                let _ = tx.send(PipeMsg::Status(i18n::t("речь не распознана (пусто)").into()));
                            } else {
                                let ts = chrono::Utc::now().timestamp();
                                let _ = tx.send(PipeMsg::Transcribed {
                                    ts,
                                    from: "🎙 микрофон".into(),
                                    duration: dur,
                                    text,
                                    hwnd: rec_hwnd,
                                });
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(PipeMsg::Status(i18n::fmt(i18n::t("микрофон: {e}"), &[&e])));
                        }
                    }
                } else {
                    match mic::start_capture(&cfg.mic_device) {
                        Ok(sess) => {
                            mic_session = Some(sess);
                            rec_hwnd = foreground_hwnd();
                            beep(true);
                            let _ = tx.send(PipeMsg::Recording(true));
                            let _ = tx.send(PipeMsg::Status(i18n::t("🎙 идёт запись").into()));
                            // режим «удерживать»: сторожевой поток шлёт стоп при отпускании клавиш
                            if hold_mode {
                                if let Some((mods, vk)) = hk_parsed {
                                    let hk_tx2 = hk_tx.clone();
                                    std::thread::spawn(move || {
                                        // даём время на полное нажатие комбинации, затем ждём отпускания
                                        std::thread::sleep(std::time::Duration::from_millis(250));
                                        loop {
                                            std::thread::sleep(std::time::Duration::from_millis(40));
                                            if !hotkey_still_down(mods, vk) {
                                                let _ = hk_tx2.send(());
                                                break;
                                            }
                                        }
                                    });
                                }
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(PipeMsg::Status(i18n::fmt(i18n::t("микрофон не стартовал: {e}"), &[&e])));
                            log_line(&format!("mic start: {e}"));
                        }
                    }
                }
            }
            if let Some(sess) = &mic_session {
                let _ = tx.send(PipeMsg::Level(sess.recent_rms()));
            }
            match brx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(ev) => match ev {
                    telegram::BotEvent::Voice {
                        bytes,
                        duration,
                        ts,
                        from,
                        chat_id,
                        user_id,
                    } => {
                        // приватность: бот обслуживает только владельца
                        if owner != 0 && user_id != owner {
                            log_line(&i18n::fmt(i18n::t("игнорирую чужое голосовое от {from} (id {user_id})"), &[&from, &user_id]));
                            continue;
                        }
                        if owner == 0 {
                            // первый написавший становится владельцем
                            owner = user_id;
                            let _ = tx.send(PipeMsg::OwnerBound { user_id, name: from.clone() });
                            if chat_id != 0 {
                                let _ = sender.send_message(
                                    chat_id,
                                    i18n::t("Вы привязаны как владелец. Все остальные пользователи бот игнорирует."),
                                );
                            }
                        }
                        let _ = tx.send(PipeMsg::Status(i18n::fmt(i18n::t("расшифровываю {} c…"), &[&(duration)])));
                        let result = (|| {
                            let pcm = audio::decode_to_16k(&bytes)?;
                            let eng = engine.as_ref().ok_or(i18n::t("модель не загружена"))?;
                            let hw: Vec<&str> = hotwords.iter().map(|s| s.as_str()).collect();
                            eng.transcribe(&pcm, &cfg.lang, &hw)
                        })();
                        match result {
                            Ok(text) => {
                                if text.is_empty() {
                                    let _ = tx.send(PipeMsg::Status(i18n::t("речь не распознана (пусто)").into()));
                                } else {
                                    // дублируем расшифровку ответом в чат
                                    if chat_id != 0 {
                                        if let Err(e) = sender.send_message(chat_id, &text) {
                                            log_line(&format!("send_message: {e}"));
                                        }
                                    }
                                    let _ = tx.send(PipeMsg::Transcribed {
                                        ts,
                                        from,
                                        duration,
                                        text,
                                        hwnd: foreground_hwnd(),
                                    });
                                }
                            }
                            Err(e) => {
                                let _ = tx.send(PipeMsg::Status(i18n::fmt(i18n::t("ошибка распознавания: {e}"), &[&e])));
                            }
                        }
                    }
                    telegram::BotEvent::Error(e) => {
                        let _ = tx.send(PipeMsg::Status(e));
                    }
                    _ => {}
                },
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    if !has_token {
                        // telegram worker не запущен — brx висит на незаполненном канале,
                        // просто продолжаем цикл ради хоткея
                        continue;
                    }
                    break;
                }
            }
        }
        drop(brx);
        if let Some(h) = tg_handle {
            let _ = h.join();
        }
    });
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        let cfg = load_config();
        let window = tray::Window::new(cc);
        appearance::install(&cc.egui_ctx);
        cfg.theme.apply(&cc.egui_ctx);

        let lf = load_links_file();
        let (tray_tx, tray_rx) = window.channel();
        let tray_hwnd = tray::spawn_tray(tray_tx);

        // если PIN не установлен — журнал не зашифрован, грузим сразу;
        // если установлен — расшифровка только после ввода кода (разблокировка)
        let protected = pin_is_set(&cfg);
        let entries = if protected {
            Vec::new()
        } else {
            load_journal(None, false)
        };
        let next_id = entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;

        let mut app = App {
            bot_running: false,
            locked: protected,
            show_pin_setup: !protected && !cfg.pin_declined,
            pin_input: String::new(),
            pin_error: String::new(),
            enc_key: None,
            journal_dirty: false,
            show_settings: false,
            show_about: false,
            show_news: false,
            news: std::fs::read(news_cache_path())
                .ok()
                .and_then(|d| serde_json::from_slice(&d).ok())
                .unwrap_or_default(),
            news_rx: None,
            news_msg: String::new(),
            news_loaded_at: std::time::Instant::now() - std::time::Duration::from_secs(3600),
            pin_new1: String::new(),
            pin_new2: String::new(),
            pin_remove: String::new(),
            settings_msg: String::new(),
            tray_rx,
            tray_hwnd,
            window,
            filter: String::new(),
            confirm_delete: None,
            reading_entry: None,
            reading_just_opened: false,
            expanded_links: Default::default(),
            tag_filter: TagFilter::All,
            graph_scope: TagFilter::All,
            graph_pos_cache: Default::default(),
            tag_input_for: None,
            tag_pick_for: None,
            tag_input: String::new(),
            tag_focus_pending: false,
            tag_color_pick: 0,
            tag_delete_confirm: None,
            tag_edit: None,
            tag_edit_input: String::new(),
            tag_edit_color: 0,
            link_panel: None,
            lock_rx: None,
            lock_stop: None,
            lock_hotkey_active: String::new(),
            capture: None,
            capture_armed: false,
            date_filter: None,
            cal_month: None,
            bot_wizard: None,
            bot_wizard_tex: Vec::new(),
            settings_page: SettingsPage::General,
            mic_list: mic::input_devices(),
            tg_check: None,
            tg_check_msg: String::new(),
            lang_search: String::new(),
            links: Vec::new(),
            link_rx: None,
            links_dirty: true,
            scroll_to: None,
            view_graph: false,
            graph_pos: std::collections::HashMap::new(),
            graph_drag: None,
            link_drag_from: None,
            link_search_src: None,
            link_search_q: String::new(),
            graph_dirty: true,
            graph_zoom: 1.0,
            graph_pan: egui::Vec2::ZERO,
            graph_fit: 0.0,
            graph_mid: egui::Pos2::ZERO,
            manual_links: lf.manual,
            hidden_links: lf.hidden,
            merged_links: Vec::new(),
            graph_selected: None,
            link_from: None,
            sem_state: semantic::SemState::Off,
            sem_model: None,
            sem_rx: None,
            embeddings_shared: std::sync::Arc::new(std::sync::Mutex::new(semantic::load_embeddings())),
            upd_state: updater::UpdState::Unknown,
            upd_rx: None,
            upd_notify: false,
            recording: false,
            rec_level: 0.0,
            cfg,
            entries,
            next_id,
            rx: channel().1,
            ctrl_tx: channel().0,
            status: i18n::t("запуск…").into(),
            stop_flag: Arc::new(AtomicBool::new(false)),
            paste_log: String::new(),
            prev_status: String::new(),
            prev_paste: String::new(),
            status_at: 0.0,
            paste_at: 0.0,
        };
        if app.cfg.semantic_links {
            app.start_semantic(&cc.egui_ctx);
        }
        app.check_updates(&cc.egui_ctx);
        if std::env::var("RESH_OPEN_GRAPH").is_ok() {
            app.view_graph = true;
        }
        app.restart_pipeline();
        app
    }

    /// Перезапуск фонового пайплайна (telegram + хоткей + микрофон).
    /// Вызывается автоматически при изменении настроек — ручных кнопок нет.
    fn restart_pipeline(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let (tx, rx) = self.window.channel();
        self.rx = rx;
        let (ctrl_tx, ctrl_rx) = channel::<()>();
        self.ctrl_tx = ctrl_tx;
        self.stop_flag = Arc::new(AtomicBool::new(false));
        self.bot_running = !self.cfg.telegram_token.trim().is_empty();
        spawn_pipeline(self.cfg.clone(), tx, self.stop_flag.clone(), ctrl_rx);
    }

    /// Полноэкранное чтение записи: открывается кликом по карточке или кнопкой «Читать».
    /// Текст целиком с прокруткой, внизу — те же действия, что на карточке.
    fn read_modal(&mut self, ctx: &egui::Context) {
        let Some(id) = self.reading_entry else { return };
        let Some(idx) = self.entries.iter().position(|e| e.id == id) else {
            self.reading_entry = None;
            return;
        };
        let mut copy = false;
        let mut del = false;
        let mut toggle_edit = false;
        let mut close = false;
        let just_opened = self.reading_just_opened;
        self.reading_just_opened = false;
        let (time, from_mic, duration, tag) = {
            let e = &self.entries[idx];
            let time = chrono::DateTime::from_timestamp(e.ts, 0)
                .map(|d| d.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M").to_string())
                .unwrap_or_default();
            (time, e.from == "🎙 микрофон", e.duration, e.tags.first().cloned())
        };
        let tag_colors = self.cfg.tag_colors.clone();
        let entry = &mut self.entries[idx];
        let modal = egui::Modal::new("read_entry".into()).show(ctx, |ui| {
            let screen = ctx.screen_rect();
            ui.set_width((screen.width() * 0.82).min(780.0));
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&time).strong());
                ui.label(if from_mic { i18n::t("Микрофон") } else { "Telegram" });
                ui.label(i18n::fmt(i18n::t("{} с"), &[&(duration)]));
                if let Some(tag) = &tag {
                    let c = tag_color(tag, &tag_colors);
                    ui.add(tag_chip(tag.clone(), c, 12.5));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(egui::Button::new(egui::RichText::new("✕").size(15.)).frame(false))
                        .on_hover_text(i18n::t("Закрыть"))
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
            ui.add_space(4.0);
            if entry.editing {
                ui.add(
                    egui::TextEdit::multiline(&mut entry.text)
                        .desired_width(f32::INFINITY)
                        .desired_rows(10),
                );
            } else {
                egui::ScrollArea::vertical()
                    .max_height(screen.height() * 0.55)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(&entry.text).size(18.))
                                .wrap()
                                .selectable(true),
                        );
                    });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let action = |label| egui::Button::new(label).min_size(egui::vec2(96., 32.)).corner_radius(6);
                if ui.add(action(i18n::t("Копировать"))).clicked() {
                    copy = true;
                }
                let edit_label = if entry.editing { i18n::t("Готово") } else { i18n::t("Изменить") };
                if ui.add(action(edit_label)).clicked() {
                    toggle_edit = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(egui::RichText::new(i18n::t("Удалить")))
                        .min_size(egui::vec2(96., 32.)).corner_radius(6)).clicked() {
                        del = true;
                    }
                });
            });
        });
        if toggle_edit {
            let e = &mut self.entries[idx];
            e.editing = !e.editing;
            if !e.editing {
                self.links_dirty = true;
                self.journal_dirty = true;
                ctx.request_repaint();
            }
        }
        if copy {
            let text = self.entries[idx].text.clone();
            let _ = paste::copy_only(&text);
            self.paste_log = i18n::t("скопировано в буфер").into();
            self.paste_at = ctx.input(|i| i.time);
            self.prev_paste = self.paste_log.clone();
        }
        if del {
            self.confirm_delete = Some(id);
            self.reading_entry = None;
            return;
        }
        if close || (modal.should_close() && !just_opened) {
            self.reading_entry = None;
            ctx.request_repaint();
        }
    }

    fn delete_dialog(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_delete else { return };
        let Some(entry) = self.entries.iter().find(|e| e.id == id) else {
            self.confirm_delete = None;
            return;
        };
        let mut delete = false;
        let mut cancel = false;
        let modal = egui::Modal::new("delete_entry".into()).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(i18n::t("Удалить запись?"));
            ui.add(egui::Label::new(entry.text.chars().take(160).collect::<String>()).wrap());
            ui.separator();
            ui.label(i18n::t("Запись и все её связи исчезнут из журнала. Отменить удаление нельзя."));
            ui.add_space(6.0);
            centered_row(ui, &[i18n::t("Отмена"), i18n::t("Удалить навсегда")], |ui| {
                cancel = ui.button(i18n::t("Отмена")).clicked();
                delete = ui.add(egui::Button::new(
                    egui::RichText::new(i18n::t("Удалить навсегда")).color(egui::Color32::WHITE)
                ).fill(egui::Color32::from_rgb(183, 45, 53))).clicked();
            });
        });
        if delete {
            self.reading_entry = self.reading_entry.filter(|&x| x != id);
            self.entries.retain(|e| e.id != id);
            self.manual_links.retain(|&(a, b)| a != id && b != id);
            self.hidden_links.retain(|&(a, b)| a != id && b != id);
            self.links.retain(|&(a, b, _)| a != id && b != id);
            self.merged_links.retain(|&(a, b, _, _)| a != id && b != id);
            save_links_file(&LinksFile {
                manual: self.manual_links.clone(),
                hidden: self.hidden_links.clone(),
            });
            self.expanded_links.remove(&id);
            self.graph_selected = self.graph_selected.filter(|&x| x != id);
            self.link_from = self.link_from.filter(|&x| x != id);
            self.links_dirty = true;
            self.graph_dirty = true;
            self.journal_dirty = true;
            self.paste_log = i18n::t("запись удалена").into();
        }
        if delete || cancel || modal.should_close() {
            self.confirm_delete = None;
            ctx.request_repaint();
        }
    }

    /// Модальный диалог меток записи: создание новых, отвязка существующих.
    fn tag_dialog(&mut self, ctx: &egui::Context) {
        let Some(id) = self.tag_input_for else { return };
        if !self.entries.iter().any(|e| e.id == id) {
            self.tag_input_for = None;
            return;
        }
        let all_tags: Vec<String> =
            tag_counts(&self.entries).into_iter().map(|(t, _)| t).collect();
        let tag_colors = self.cfg.tag_colors.clone();
        let cur_tag: Option<String> = self
            .entries
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.tags.first().cloned());
        let mut close = false;
        let mut assign: Option<String> = None;
        let mut unassign = false;
        let modal = egui::Modal::new("tag_dialog".into()).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.vertical_centered(|ui| {
                ui.heading(i18n::t("Метка записи"));
            });
            let snippet: String = {
                let e = self.entries.iter().find(|e| e.id == id).unwrap();
                e.text.chars().take(110).collect()
            };
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new(snippet).small().weak());
            });
            ui.add_space(6.0);

            // у записи всегда не больше одной метки — показываем текущую, если есть
            if let Some(t) = &cur_tag {
                ui.vertical_centered(|ui| {
                    ui.horizontal(|ui| {
                        ui.weak(i18n::t("сейчас:"));
                        ui.add(tag_chip(t.clone(), tag_color(t, &tag_colors), 13.0));
                    });
                });
                ui.add_space(4.0);
            }
            ui.separator();
            ui.add_space(6.0);

            // ввод по центру: новая метка или имя существующей
            ui.vertical_centered(|ui| {
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.tag_input)
                        .desired_width(285.0)
                        .hint_text(i18n::t("новая или существующая метка…")),
                );
                if self.tag_focus_pending {
                    resp.request_focus();
                    self.tag_focus_pending = false;
                }
                let commit = resp.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if commit {
                    let t = norm_tag(&self.tag_input);
                    if !t.is_empty() {
                        assign = Some(t);
                    }
                }
            });
            ui.add_space(2.0);
            ui.vertical_centered(|ui| {
                emoji_picker_row(ui, &mut self.tag_input);
            });
            ui.vertical_centered(|ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(egui::RichText::new(i18n::t("цвет:")).small().weak());
                    for i in 0..TAG_PALETTE_HUES.len() as u8 {
                        let (rect, sw) = ui.allocate_exact_size(
                            egui::vec2(20.0, 20.0),
                            egui::Sense::click(),
                        );
                        ui.painter().circle_filled(rect.center(), 7.0, palette_color(i));
                        if self.tag_color_pick == i {
                            ui.painter().circle_stroke(
                                rect.center(),
                                9.0,
                                egui::Stroke::new(1.8, ui.visuals().text_color()),
                            );
                        }
                        if sw.clicked() {
                            self.tag_color_pick = i;
                            self.tag_focus_pending = true;
                        }
                        sw.on_hover_text(i18n::t("выбрать этот цвет для создаваемой метки"));
                    }
                });
            });
            ui.add_space(6.0);

            // существующие метки — клик сразу назначает её записи и закрывает диалог
            let q = norm_tag(&self.tag_input);
            let mut suggest: Vec<String> = Vec::new();
            for t in &all_tags {
                if !q.is_empty() && !t.contains(&q) {
                    continue;
                }
                if Some(t) != cur_tag.as_ref() && !suggest.contains(t) {
                    suggest.push(t.clone());
                }
                if suggest.len() >= 8 {
                    break;
                }
            }
            if !suggest.is_empty() {
                ui.weak(i18n::t("назначить существующую:"));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6., 4.);
                    for t in suggest {
                        let c = tag_color(&t, &tag_colors);
                        if ui.add(tag_chip(t.clone(), c, 13.0)).clicked() {
                            assign = Some(t);
                        }
                    }
                });
                ui.add_space(6.0);
            }

            // кнопки по центру: убрать / отмена / назначить
            let input_tag = norm_tag(&self.tag_input);
            let primary = if input_tag.is_empty() {
                None
            } else if all_tags.contains(&input_tag) {
                Some(i18n::fmt(i18n::t("Назначить «{input_tag}»"), &[&input_tag]))
            } else {
                Some(i18n::fmt(i18n::t("Создать «{input_tag}»"), &[&input_tag]))
            };
            let mut texts: Vec<&str> = Vec::new();
            if cur_tag.is_some() {
                texts.push(i18n::t("Убрать метку"));
            }
            texts.push(i18n::t("Отмена"));
            if let Some(pr) = &primary {
                texts.push(pr.as_str());
            }
            centered_row(ui, &texts, |ui| {
                if cur_tag.is_some() && ui.button(i18n::t("Убрать метку")).clicked() {
                    unassign = true;
                }
                if ui.button(i18n::t("Отмена")).clicked() {
                    close = true;
                }
                if let Some(pr) = &primary {
                    if ui.add(appearance::primary(pr)).clicked() {
                        assign = Some(input_tag.clone());
                    }
                }
            });
        });
        if let Some(t) = assign {
            // единственная метка записи: заменяем, а не добавляем
            let is_new = !all_tags.contains(&t);
            if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
                e.tags = vec![t.clone()];
                self.journal_dirty = true;
            }
            if is_new {
                self.cfg.tag_colors.insert(t, self.tag_color_pick);
                save_config(&self.cfg);
                self.tag_color_pick =
                    (self.tag_color_pick + 1) % TAG_PALETTE_HUES.len() as u8;
            }
            close = true;
        }
        if unassign {
            if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
                e.tags.clear();
                self.journal_dirty = true;
            }
            close = true;
        }
        if close || modal.should_close() {
            self.tag_input_for = None;
            self.tag_input.clear();
            ctx.request_repaint();
        }
    }

    /// Подтверждение удаления метки у всех записей (настройки).
    fn tag_delete_dialog(&mut self, ctx: &egui::Context) {
        let Some(tag) = self.tag_delete_confirm.clone() else { return };
        let n = self.entries.iter().filter(|e| e.tags.contains(&tag)).count();
        if n == 0 {
            self.tag_delete_confirm = None;
            return;
        }
        let mut yes = false;
        let mut no = false;
        let modal = egui::Modal::new("tag_delete".into()).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading(i18n::fmt(i18n::t("Удалить метку «{tag}»?"), &[&tag]));
            ui.label(i18n::fmt(
                i18n::t("С этой меткой {} {}. Метка будет снята со всех этих записей —\nсами записи останутся в журнале. Отменить действие нельзя."),
                &[&n, &i18n::entries_word(n)],
            ));
            ui.add_space(6.0);
            centered_row(ui, &[i18n::t("Отмена"), i18n::t("Удалить метку")], |ui| {
                no = ui.button(i18n::t("Отмена")).clicked();
                yes = ui.add(egui::Button::new(
                    egui::RichText::new(i18n::t("Удалить метку")).color(egui::Color32::WHITE)
                ).fill(egui::Color32::from_rgb(183, 45, 53))).clicked();
            });
        });
        if yes {
            for e in &mut self.entries {
                e.tags.retain(|t| t != &tag);
            }
            if self.cfg.tag_colors.remove(&tag).is_some() {
                save_config(&self.cfg);
            }
            if self.tag_filter == TagFilter::Tag(tag.clone()) {
                self.tag_filter = TagFilter::All;
            }
            if self.graph_scope == TagFilter::Tag(tag.clone()) {
                self.graph_scope = TagFilter::All;
                self.graph_pos_cache.remove(&TagFilter::Tag(tag).label());
            }
            self.journal_dirty = true;
        }
        if yes || no || modal.should_close() {
            self.tag_delete_confirm = None;
            ctx.request_repaint();
        }
    }


    /// Диалог редактирования метки из настроек: имя, эмодзи, цвет.
    fn tag_edit_dialog(&mut self, ctx: &egui::Context) {
        let Some(orig) = self.tag_edit.clone() else { return };
        if !tag_counts(&self.entries).iter().any(|(t, _)| t == &orig) {
            self.tag_edit = None;
            return;
        }
        let mut close = false;
        let mut save = false;
        let modal = egui::Modal::new("tag_edit".into()).show(ctx, |ui| {
            ui.set_width(430.0);
            ui.heading(i18n::t("Изменить метку"));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(i18n::t("название:"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.tag_edit_input).desired_width(230.0),
                );
            });
            ui.add_space(4.0);
            emoji_picker_row(ui, &mut self.tag_edit_input);
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(egui::RichText::new(i18n::t("цвет:")).small().weak());
                for i in 0..TAG_PALETTE_HUES.len() as u8 {
                    let (rect, sw) = ui.allocate_exact_size(
                        egui::vec2(20.0, 20.0),
                        egui::Sense::click(),
                    );
                    ui.painter().circle_filled(rect.center(), 7.0, palette_color(i));
                    if self.tag_edit_color == i {
                        ui.painter().circle_stroke(
                            rect.center(),
                            9.0,
                            egui::Stroke::new(1.8, ui.visuals().text_color()),
                        );
                    }
                    if sw.clicked() {
                        self.tag_edit_color = i;
                    }
                }
            });
            ui.add_space(6.0);
            let preview = norm_tag(&self.tag_edit_input);
            if !preview.is_empty() {
                ui.horizontal(|ui| {
                    ui.weak(i18n::t("так будет выглядеть:"));
                    ui.add(tag_chip(&preview, palette_color(self.tag_edit_color), 13.0));
                });
            }
            ui.add_space(8.0);
            centered_row(ui, &[i18n::t("Отмена"), i18n::t("Сохранить")], |ui| {
                close = ui.button(i18n::t("Отмена")).clicked();
                if ui.add(appearance::primary(i18n::t("Сохранить"))).clicked() {
                    save = true;
                }
            });
        });
        if save {
            let new = norm_tag(&self.tag_edit_input);
            if !new.is_empty() {
                for e in &mut self.entries {
                    if e.tags.contains(&orig) {
                        e.tags.retain(|t| t != &orig);
                        if !e.tags.contains(&new) {
                            e.tags.push(new.clone());
                        }
                        self.journal_dirty = true;
                    }
                }
                self.cfg.tag_colors.remove(&orig);
                self.cfg.tag_colors.insert(new.clone(), self.tag_edit_color);
                save_config(&self.cfg);
                if self.tag_filter == TagFilter::Tag(orig.clone()) {
                    self.tag_filter = TagFilter::Tag(new.clone());
                }
                if self.graph_scope == TagFilter::Tag(orig.clone()) {
                    self.graph_scope = TagFilter::Tag(new.clone());
                }
                if self.cfg.graph_home == format!("tag:{orig}") {
                    self.cfg.graph_home = format!("tag:{new}");
                    save_config(&self.cfg);
                }
                self.graph_pos_cache.remove(&TagFilter::Tag(orig.clone()).label());
                self.graph_pos_cache.remove(&TagFilter::Tag(new).label());
            }
            close = true;
        }
        if close || modal.should_close() {
            self.tag_edit = None;
            ctx.request_repaint();
        }
    }

    /// Плавающий тост со статусом вместо нижней панели: виден несколько секунд
    /// после смены текста, потом исчезает. Логи при этом всегда пишутся в файл.
    fn status_toast(&self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let show_status = !self.status.is_empty() && now - self.status_at < 4.0;
        let show_paste = !self.paste_log.is_empty() && now - self.paste_at < 4.0;
        if !show_status && !show_paste {
            return;
        }
        // без свежих событий не висим вечно: просим перерисовку, чтобы тост погас вовремя
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        let screen = ctx.screen_rect();
        egui::Area::new("status_toast".into())
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-12.0, -10.0))
            .show(ctx, |ui| {
                egui::Frame::window(&ui.style())
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_max_width(screen.width().min(520.0));
                        if show_status {
                            ui.label(egui::RichText::new(&self.status).size(13.0));
                        }
                        if show_paste {
                            ui.label(
                                egui::RichText::new(&self.paste_log).size(13.0).weak(),
                            );
                        }
                    });
            });
        let _ = screen;
    }

    /// Пошаговый мастер подключения Telegram-бота: слева скриншот шага,
    /// справа объяснение; на последнем шаге — поле для токена.
    fn bot_wizard_ui(&mut self, ctx: &egui::Context) {
        let Some(step) = self.bot_wizard else { return };
        const IMGS: [&[u8]; 5] = [
            include_bytes!("../assets/botwizard/step1.jpg"),
            include_bytes!("../assets/botwizard/step2.jpg"),
            include_bytes!("../assets/botwizard/step3.jpg"),
            include_bytes!("../assets/botwizard/step4.jpg"),
            include_bytes!("../assets/botwizard/step5.jpg"),
        ];
        if self.bot_wizard_tex.len() < 5 {
            self.bot_wizard_tex.clear();
            for (i, bytes) in IMGS.iter().enumerate() {
                if let Ok(img) = image::load_from_memory(bytes) {
                    let rgba = img.to_rgba8();
                    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
                    let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], rgba.as_raw());
                    self.bot_wizard_tex.push(ctx.load_texture(
                        format!("botwizard{}", i),
                        ci,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
        }
        let TITLES: [&str; 5] = [
            i18n::t("Открываем BotFather"),
            i18n::t("Кнопка Open"),
            i18n::t("Создаём бота"),
            i18n::t("Имя и адрес бота"),
            i18n::t("Токен — ключ к боту"),
        ];
        let mut open = true;
        let mut nav: i32 = 0; // -1 назад, +1 вперёд
        let mut finish = false;
        egui::Window::new(i18n::t("Подключение Telegram-бота"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // слева — вертикальный скриншот шага
                    if let Some(tex) = self.bot_wizard_tex.get(step) {
                        let h = 470.0_f32;
                        let w = h * tex.size()[0] as f32 / tex.size()[1] as f32;
                        ui.add(
                            egui::Image::new((tex.id(), egui::vec2(w, h)))
                                .corner_radius(8.0),
                        );
                    }
                    ui.add_space(14.0);
                    // справа — текст шага
                    ui.vertical(|ui| {
                        ui.set_width(370.0);
                        ui.set_min_height(470.0);
                        ui.label(
                            egui::RichText::new(i18n::fmt(i18n::t("Шаг {} из 5"), &[&(step + 1)]))
                                .small()
                                .weak(),
                        );
                        ui.heading(TITLES[step]);
                        ui.add_space(8.0);
                        match step {
                            0 => {
                                ui.label(
                                    i18n::t("В Telegram откройте @BotFather — официальный бот, который создаёт других ботов. Нажмите «Старт» внизу экрана."),
                                );
                                ui.add_space(8.0);
                                if ui
                                    .add(appearance::primary(i18n::t("Открыть @BotFather")))
                                    .clicked()
                                {
                                    open_url("https://t.me/botfather");
                                }
                            }
                            1 => {
                                ui.label(
                                    i18n::t("Внизу чата с BotFather нажмите синюю кнопку «Open» — откроется мини-приложение для управления ботами."),
                                );
                            }
                            2 => {
                                ui.label(
                                    i18n::t("В мини-приложении нажмите «Create a New Bot» — начнётся создание вашего личного бота."),
                                );
                            }
                            3 => {
                                ui.label(
                                    i18n::t("Придумайте имя бота — любое, например «мой секретарь»."),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    i18n::t("Адрес бота обязательно должен заканчиваться на «bot» — проще всего дописать «_bot», например: mysecretar_bot"),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    i18n::t("Если короткий адрес занят, добавьте пару букв или цифр. Затем нажмите «Create Bot»."),
                                );
                            }
                            _ => {
                                ui.label(
                                    i18n::t("Бот создан! Нажмите синюю кнопку «Copy» — токен скопируется в буфер обмена."),
                                );
                                ui.add_space(6.0);
                                ui.label(i18n::t("Вставьте токен сюда:"));
                                ui.add_space(4.0);
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut self.cfg.telegram_token)
                                        .desired_width(330.0)
                                        .password(true)
                                        .hint_text(i18n::t("токен вида 123456:ABC-DEF…")),
                                );
                                if resp.changed() {
                                    save_config(&self.cfg);
                                }
                                ui.add_space(8.0);
                                let token_ok = self.cfg.telegram_token.trim().len() > 20;
                                if token_ok {
                                    if ui.add(appearance::primary(i18n::t("Подключить бота"))).clicked() {
                                        finish = true;
                                    }
                                } else {
                                    ui.weak(i18n::t("поле станет активным, когда токен вставлен"));
                                }
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(
                                        i18n::t("После подключения напишите боту любое сообщение — он запомнит вас как владельца и будет слушать только вас."),
                                    )
                                    .small()
                                    .weak(),
                                );
                            }
                        }
                    });
                });
                ui.add_space(10.0);
                // навигация по шагам — по центру
                ui.vertical_centered(|ui| {
                    ui.horizontal(|ui| {
                        // центрируем вручную: жёсткий отступ — ряд примерно постоянной ширины
                        ui.add_space(150.0);
                        if ui
                            .add_enabled(step > 0, egui::Button::new(i18n::t("← Назад")))
                            .clicked()
                        {
                            nav = -1;
                        }
                        ui.add_space(10.0);
                        for i in 0..5 {
                            let active = i == step;
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(10.0, 10.0),
                                egui::Sense::click(),
                            );
                            let col = if active {
                                ui.visuals().hyperlink_color
                            } else {
                                ui.visuals().weak_text_color().gamma_multiply(0.5)
                            };
                            ui.painter().circle_filled(rect.center(), 4.0, col);
                            if resp.clicked() {
                                nav = i as i32 - step as i32;
                            }
                        }
                        ui.add_space(10.0);
                        if ui
                            .add_enabled(step < 4, egui::Button::new(i18n::t("Далее →")))
                            .clicked()
                        {
                            nav = 1;
                        }
                    });
                });
            });
        if nav != 0 {
            let next = (step as i32 + nav).clamp(0, 4) as usize;
            self.bot_wizard = Some(next);
        }
        if finish {
            save_config(&self.cfg);
            self.restart_pipeline();
            self.status = i18n::t("токен сохранён — бот подключается").into();
            self.bot_wizard = None;
        }
        if !open {
            if self.bot_wizard.is_some() {
                // закрытие крестиком — просто сохраняем введённый токен
                save_config(&self.cfg);
                self.restart_pipeline();
            }
            self.bot_wizard = None;
        }
    }

    /// Всплывающее уведомление о новой версии при запуске.
    /// Появляется только когда обновление реально есть; при отсутствии связи
    /// или если версия последняя — тишина.
    fn update_notify_ui(&mut self, ctx: &egui::Context) {
        if !self.upd_notify || self.locked || self.show_pin_setup {
            return;
        }
        let show = matches!(
            self.upd_state,
            updater::UpdState::Available { .. }
                | updater::UpdState::Downloading(_)
                | updater::UpdState::Ready
                | updater::UpdState::Failed(_)
        );
        if !show {
            return;
        }
        let mut open = true;
        egui::Window::new(i18n::t("Обновление Resh Voice"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(360.0);
                match &self.upd_state {
                    updater::UpdState::Available { version, notes, .. } => {
                        ui.label(
                            egui::RichText::new(i18n::fmt(i18n::t("Доступна версия {version}"), &[&version]))
                                .size(17.0)
                                .strong(),
                        );
                        if !notes.is_empty() {
                            ui.add_space(4.0);
                            ui.weak(notes);
                        }
                        ui.add_space(10.0);
                        ui.vertical_centered(|ui| {
                            ui.horizontal(|ui| {
                                let w = ui.spacing().interact_size.x;
                                let total = w * 2.0 + 8.0;
                                let pad = (ui.available_width() - total).max(0.0) / 2.0;
                                ui.add_space(pad);
                                if ui.button(i18n::t("Позже")).clicked() {
                                    self.upd_notify = false;
                                }
                                if ui.add(appearance::primary(i18n::t("Скачать обновление"))).clicked() {
                                    if let updater::UpdState::Available { url, .. } = &self.upd_state {
                                        let url = url.clone();
                                        self.upd_state = updater::UpdState::Downloading(None);
                                        let (tx, rx) = channel();
                                        self.upd_rx = Some(rx);
                                        updater::spawn_download(url, tx, ctx.clone());
                                    }
                                }
                            });
                        });
                    }
                    updater::UpdState::Downloading(pct) => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            let text = match pct {
                                Some(p) => i18n::fmt(i18n::t("Скачивание: {p}%"), &[&p]),
                                None => i18n::t("Скачивание…").to_string(),
                            };
                            ui.label(text);
                        });
                    }
                    updater::UpdState::Ready => {
                        ui.label(i18n::t("Обновление скачано и готово к установке."));
                        ui.add_space(10.0);
                        ui.vertical_centered(|ui| {
                            ui.horizontal(|ui| {
                                let w = ui.spacing().interact_size.x;
                                let total = w * 2.0 + 8.0;
                                let pad = (ui.available_width() - total).max(0.0) / 2.0;
                                ui.add_space(pad);
                                if ui.button(i18n::t("Позже")).clicked() {
                                    self.upd_notify = false;
                                }
                                if ui.add(appearance::primary(i18n::t("Перезапустить и обновить"))).clicked() {
                                    if let Err(e) = updater::install_and_restart() {
                                        self.upd_state = updater::UpdState::Failed(e);
                                    }
                                }
                            });
                        });
                    }
                    updater::UpdState::Failed(e) => {
                        ui.colored_label(
                            egui::Color32::from_rgb(230, 90, 90),
                            i18n::fmt(i18n::t("Не удалось скачать: {e}"), &[&e]),
                        );
                        ui.add_space(8.0);
                        ui.vertical_centered(|ui| {
                            if ui.button(i18n::t("Закрыть")).clicked() {
                                self.upd_notify = false;
                            }
                        });
                    }
                    _ => {}
                }
            });
        if !open {
            self.upd_notify = false;
        }
    }

    /// Переключение области графа с сохранением раскладки каждой области по отдельности.
    fn set_graph_scope(&mut self, f: TagFilter) {
        if f == self.graph_scope {
            return;
        }
        let old_key = self.graph_scope.label();
        self.graph_pos_cache.insert(old_key, self.graph_pos.clone());
        self.graph_scope = f;
        let key = self.graph_scope.label();
        self.graph_pos = self
            .graph_pos_cache
            .get(&key)
            .cloned()
            .unwrap_or_default();
        self.graph_dirty = true;
        self.graph_fit = 0.0;
    }

    /// Переход в граф — всегда открывается основная область из настроек.
    fn open_graph(&mut self) {
        let f = graph_home_filter(&self.cfg, &self.entries);
        self.set_graph_scope(f);
        self.view_graph = true;
    }

    /// Держит глобальный слушатель хоткея блокировки в соответствии с конфигом:
    /// работает только когда установлен PIN, перезапускается при смене сочетания.
    fn ensure_lock_listener(&mut self) {
        let want = if pin_is_set(&self.cfg) {
            self.cfg.lock_hotkey.clone()
        } else {
            String::new()
        };
        if want == self.lock_hotkey_active {
            return;
        }
        if let Some(stop) = self.lock_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.lock_rx = None;
        self.lock_hotkey_active = want.clone();
        if want.is_empty() {
            return;
        }
        if let Some((mods, vk)) = hotkey::parse_hotkey(&want) {
            let (tx, rx) = channel();
            let stop = Arc::new(AtomicBool::new(false));
            hotkey::spawn_hotkey_listener(mods, vk, tx, stop.clone());
            self.lock_rx = Some(rx);
            self.lock_stop = Some(stop);
        } else {
            log_line(&i18n::fmt(i18n::t("lock hotkey «{}» не распознан"), &[&(want)]));
        }
    }

    fn lock_now(&mut self, ctx: &egui::Context) {
        if self.locked || !pin_is_set(&self.cfg) {
            return;
        }
        self.locked = true;
        self.pin_input.clear();
        self.pin_error.clear();
        self.capture = None;
        // показываем окно с вводом кода — пользователь видит, что журнал заблокирован
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        log_line(i18n::t("журнал заблокирован"));
    }

    /// Модальный захват сочетания клавиш: ждём отпускания всех клавиш,
    /// затем первое нажатое сочетание становится новым хоткеем. Esc — отмена.
    fn capture_dialog(&mut self, ctx: &egui::Context) {
        let Some(target) = self.capture else { return };
        let (ctrl, shift, alt, key, esc) = hk_scan();
        if esc && self.capture_armed {
            self.capture = None;
            return;
        }
        let anything_down = ctrl || shift || alt || key.is_some();
        if !self.capture_armed {
            if !anything_down {
                self.capture_armed = true;
            }
        }
        let mut captured: Option<String> = None;
        if self.capture_armed {
            if let Some(vk) = key {
                captured = hk_combo(ctrl, shift, alt, vk);
            }
        }
        let title = match target {
            HkCapture::Mic => i18n::t("Клавиша диктовки"),
            HkCapture::Lock => i18n::t("Клавиша блокировки"),
        };
        let mut open = true;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(300.0);
                ui.label(i18n::t("Нажмите новое сочетание клавиш."));
                ui.add_space(6.0);
                // живой предпросмотр удерживаемых модификаторов
                let mut parts: Vec<String> = Vec::new();
                if ctrl { parts.push("Ctrl".into()); }
                if shift { parts.push("Shift".into()); }
                if alt { parts.push("Alt".into()); }
                if let Some(vk) = key {
                    if let Some(name) = hk_vk_name(vk) {
                        parts.push(name);
                    }
                }
                let preview = if parts.is_empty() {
                    "…".to_string()
                } else {
                    parts.join(" + ")
                };
                ui.vertical_centered(|ui| {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(preview).monospace().size(20.0));
                    ui.add_space(4.0);
                });
                if key.is_some() && !(ctrl || shift || alt) {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 90, 90),
                        i18n::t("нужен модификатор: Ctrl, Shift или Alt"),
                    );
                } else {
                    ui.weak(i18n::t("Esc — отмена"));
                }
                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    if ui.button(i18n::t("Отмена")).clicked() {
                        self.capture = None;
                    }
                });
            });
        if !open {
            self.capture = None;
        }
        if self.capture.is_none() {
            return;
        }
        ctx.request_repaint(); // опрос клавиатуры — нужен постоянный репAINT
        if let Some(combo) = captured {
            if !(ctrl || shift || alt) {
                return; // без модификатора не назначаем — съедало бы печать
            }
            match target {
                HkCapture::Mic => {
                    self.cfg.hotkey = combo.clone();
                    save_config(&self.cfg);
                    self.restart_pipeline();
                }
                HkCapture::Lock => {
                    self.cfg.lock_hotkey = combo.clone();
                    save_config(&self.cfg);
                    self.lock_hotkey_active.clear(); // форсируем перезапуск слушателя
                }
            }
            self.settings_msg = i18n::fmt(i18n::t("назначено: {combo}"), &[&combo]);
            self.capture = None;
            log_line(&i18n::fmt(i18n::t("hotkey назначен захватом: {combo}"), &[&combo]));
        }
    }

    /// Правая панель связей поверх журнала: список связанных записей с поиском,
    /// просмотр записей с «проваливанием» по цепочке связей.
    fn link_panel_ui(&mut self, ctx: &egui::Context) {
        if self.link_panel.is_none() {
            return;
        }
        let links: Vec<(u64, u64, f32)> = self
            .merged_links
            .iter()
            .map(|&(a, b, sc, _)| (a, b, sc))
            .collect();
        let (root, history) = {
            let p = self.link_panel.as_ref().unwrap();
            (p.root, p.history.clone())
        };
        // записи, которые понадобятся: исходная, стек просмотра и все их соседи
        let mut ids: std::collections::HashSet<u64> = std::iter::once(root)
            .chain(history.iter().copied())
            .collect();
        for base in std::iter::once(root).chain(history.iter().copied()) {
            for (id, _) in linker::links_of(&links, base) {
                ids.insert(id);
            }
        }
        // id → (ts, текст, источник, метки, длительность)
        let mut info: std::collections::HashMap<u64, (i64, String, String, Vec<String>, u32)> =
            std::collections::HashMap::new();
        for e in &self.entries {
            if ids.contains(&e.id) {
                info.insert(
                    e.id,
                    (e.ts, e.text.clone(), e.from.clone(), e.tags.clone(), e.duration),
                );
            }
        }
        if !info.contains_key(&root) {
            // запись удалили, пока панель была открыта
            self.link_panel = None;
            return;
        }
        let tag_colors = self.cfg.tag_colors.clone();

        let mut search = self.link_panel.as_ref().unwrap().search.clone();
        let mut push: Option<u64> = None;
        let mut pop = false;
        let mut close = false;

        let screen = ctx.screen_rect();
        let width = 400.0f32.min(screen.width() - 40.0);
        egui::Area::new("link_panel".into())
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(screen.max.x - width - 6.0, 6.0))
            .show(ctx, |ui| {
                egui::Frame::window(&ui.style()).show(ui, |ui| {
                    ui.set_width(width - 24.0);
                    ui.set_height((screen.height() - 30.0).max(200.0));
                    // шапка: назад / заголовок / закрыть
                    ui.horizontal(|ui| {
                        if !history.is_empty() && ui.small_button(i18n::t("← назад")).clicked() {
                            pop = true;
                        }
                        ui.heading(i18n::t("Связи записи"));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("×").on_hover_text(i18n::t("закрыть панель")).clicked() {
                                close = true;
                            }
                        });
                    });
                    ui.separator();

                    egui::ScrollArea::vertical().show(ui, |ui| {
                        if let Some(&cur) = history.last() {
                            // режим просмотра записи — Ctrl+C копирует её текст
                            set_hover_entry(cur);
                            if let Some((ts, text, from, tags, dur)) = info.get(&cur) {
                                ui.weak(i18n::fmt(i18n::t("{} · {} · {} с"), &[&(fmt_entry_date(*ts)), &(from), &(dur)]));
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(egui::RichText::new(text).size(16.)).wrap(),
                                );
                                if !tags.is_empty() {
                                    ui.add_space(6.0);
                                    ui.horizontal_wrapped(|ui| {
                                        for t in tags {
                                            ui.add(tag_chip(
                                                t.clone(),
                                                tag_color(t, &tag_colors),
                                                12.5,
                                            ));
                                        }
                                    });
                                }
                                let mut rel = linker::links_of(&links, cur);
                                rel.retain(|(id, _)| info.contains_key(id));
                                if !rel.is_empty() {
                                    ui.add_space(8.0);
                                    ui.separator();
                                    ui.weak(i18n::fmt(i18n::t("Связи · {}"), &[&(rel.len())]));
                                    ui.add_space(4.0);
                                    for (id, score) in rel {
                                        push_card(ui, &info, cur, id, score, &mut push);
                                    }
                                }
                            }
                        } else {
                            // режим списка связей исходной записи
                            ui.add(
                                egui::TextEdit::singleline(&mut search)
                                    .desired_width(ui.available_width())
                                    .hint_text(i18n::t("поиск по связанным записям…")),
                            );
                            ui.add_space(6.0);
                            let mut rel = linker::links_of(&links, root);
                            rel.retain(|(id, _)| info.contains_key(id));
                            let q = search.trim().to_lowercase();
                            let mut shown = 0;
                            for (id, score) in rel {
                                if !q.is_empty() {
                                    if let Some((_, text, _, _, _)) = info.get(&id) {
                                        if !text.to_lowercase().contains(&q) {
                                            continue;
                                        }
                                    }
                                }
                                push_card(ui, &info, root, id, score, &mut push);
                                shown += 1;
                            }
                            if shown == 0 {
                                let msg = if q.is_empty() {
                                    i18n::t("связей нет").to_string()
                                } else {
                                    i18n::fmt(i18n::t("по «{q}» ничего не найдено"), &[&q])
                                };
                                ui.weak(msg);
                            }
                        }
                    });
                });
            });

        // Esc закрывает панель целиком
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if let Some(p) = self.link_panel.as_mut() {
            p.search = search;
            if let Some(id) = push {
                p.history.push(id);
            }
            if pop {
                p.history.pop();
            }
        }
        if close {
            self.link_panel = None;
            ctx.request_repaint();
        }
    }

    fn render_graph(&mut self, ui: &mut egui::Ui) {
        const MAX_NODES: usize = 200;

        let scope = self.graph_scope.clone();
        let nodes: Vec<(u64, i64, String)> = self
            .entries
            .iter()
            .filter(|e| scope.matches(e))
            .take(MAX_NODES)
            .map(|e| (e.id, e.ts, e.text.chars().take(80).collect()))
            .collect();
        let visible: std::collections::HashSet<u64> = nodes.iter().map(|n| n.0).collect();
        // метки узла (до трёх — для секторной раскраски)
        let node_tags: std::collections::HashMap<u64, Vec<String>> = self
            .entries
            .iter()
            .filter_map(|e| {
                if e.tags.is_empty() {
                    None
                } else {
                    Some((e.id, e.tags.iter().take(3).cloned().collect()))
                }
            })
            .collect();
        let tag_colors = self.cfg.tag_colors.clone();
        let edges: Vec<(u64, u64, f32, bool)> = self
            .merged_links
            .iter()
            .copied()
            .filter(|(a, b, _, _)| visible.contains(a) && visible.contains(b))
            .collect();

        if self.confirm_delete.is_none() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.link_from.take().is_none() && self.graph_selected.take().is_none() {
                self.view_graph = false;
            }
        }
        egui::Area::new("graph_nav".into())
            .fixed_pos(ui.max_rect().min + egui::vec2(14., 14.))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button(i18n::t("← Журнал")).clicked() {
                            self.view_graph = false;
                            self.link_from = None;
                            self.graph_selected = None;
                        }
                        ui.separator();
                        if self.link_from.is_some() {
                            ui.strong(i18n::t("Выберите вторую запись"));
                            if ui.button(i18n::t("Отмена")).clicked() {
                                self.link_from = None;
                            }
                        } else {
                            ui.strong(i18n::t("Граф"));
                            ui.weak(i18n::fmt(i18n::t("{} записей · {} связей"), &[&(nodes.len()), &(edges.len())]));
                            let counts = tag_counts(&self.entries);
                            let cur = self.graph_scope.label();
                            let mut picked: Option<TagFilter> = None;
                            egui::ComboBox::from_id_salt("graph_scope")
                                .selected_text(cur)
                                .show_ui(ui, |ui| {
                                    for (f, l) in [
                                        (TagFilter::All, i18n::t("Весь граф")),
                                        (TagFilter::Tagged, i18n::t("Только размеченные")),
                                        (TagFilter::Inbox, i18n::t("Без меток")),
                                        (TagFilter::Fav, i18n::t("★ Избранное")),
                                    ] {
                                        if ui.selectable_label(self.graph_scope == f, l).clicked() {
                                            picked = Some(f);
                                        }
                                    }
                                    if !counts.is_empty() {
                                        ui.separator();
                                        for (t, _) in counts.iter().take(12) {
                                            if ui
                                                .selectable_label(
                                                    self.graph_scope == TagFilter::Tag(t.clone()),
                                                    t,
                                                )
                                                .clicked()
                                            {
                                                picked = Some(TagFilter::Tag(t.clone()));
                                            }
                                        }
                                    }
                                });
                            // раскладка хранится отдельно для каждой области:
                            // фильтрованный граф строится компактно, а полный
                            // не теряет ручную расстановку
                            if let Some(f) = picked {
                                self.set_graph_scope(f);
                            }
                        }
                    });
                });
            });
        if nodes.is_empty() {
            ui.centered_and_justified(|ui| ui.label(i18n::t("Нет записей")));
            return;
        }

        let index: std::collections::HashMap<_, _> = nodes.iter().enumerate()
            .map(|(i, n)| (n.0, i)).collect();
        let springs: Vec<_> = edges.iter().map(|&(a, b, score, _)| (index[&a], index[&b], score)).collect();
        let pin = self.graph_drag.and_then(|id| index.get(&id).copied());
        let warmup = self.graph_dirty || nodes.iter().any(|n| !self.graph_pos.contains_key(&n.0));
        self.graph_pos.retain(|id, _| visible.contains(id));
        let mut points: Vec<_> = nodes.iter().enumerate().map(|(i, n)| {
            self.graph_pos.get(&n.0).copied().unwrap_or_else(|| {
                let angle = i as f32 * 2.4;
                egui::pos2(angle.cos(), angle.sin()) * (70.0 * (i as f32).sqrt())
            })
        }).collect();
        let mut max_speed = 0.0;
        for _ in 0..if warmup && pin.is_none() { 120 } else { 2 } {
            max_speed = graph::step(&mut points, &springs, pin);
            if max_speed < 0.05 { break; }
        }
        for (n, point) in nodes.iter().zip(points) {
            self.graph_pos.insert(n.0, point);
        }
        if warmup && pin.is_none() {
            self.graph_dirty = false;
            self.graph_fit = 0.0;
        }

        // Камера зависит только от холста, не от размеров открытой заметки.
        let mut close_panel = false;
        let mut start_link = false;
        let mut delete_link: Option<(u64, u64, bool)> = None;

        {
            let (resp, painter) = ui.allocate_painter(
                ui.available_size(),
                egui::Sense::click_and_drag(),
            );
            let rect = resp.rect;
            if resp.dragged() {
                self.graph_pan += resp.drag_delta();
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            if resp.contains_pointer() && self.graph_drag.is_none() {
                let (wheel, pinch, cursor) = ui.input(|i| (
                    i.smooth_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()
                ));
                if let Some(cursor) = cursor {
                    let old = self.graph_zoom;
                    self.graph_zoom = (old * pinch * (wheel * 0.003).exp()).clamp(0.2, 8.);
                    let anchor = cursor - rect.center();
                    self.graph_pan = anchor + (self.graph_pan - anchor) * (self.graph_zoom / old);
                }
            }
            egui::Area::new("graph_zoom".into())
                .anchor(egui::Align2::LEFT_BOTTOM, [14., -14.])
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let old = self.graph_zoom;
                            if ui.add_sized([34., 32.], egui::Button::new("−")).clicked() {
                                self.graph_zoom = (old / 1.25).max(0.2);
                            }
                            ui.monospace(format!("{:3.0}%", old * 100.));
                            if ui.add_sized([34., 32.], egui::Button::new("+")).clicked() {
                                self.graph_zoom = (old * 1.25).min(8.);
                            }
                            self.graph_pan *= self.graph_zoom / old;
                            if ui.button(i18n::t("Вписать")).on_hover_text(i18n::t("Показать весь граф")).clicked() {
                                self.graph_zoom = 1.;
                                self.graph_pan = egui::Vec2::ZERO;
                                self.graph_fit = 0.0;
                            }
                        });
                    });
                });

            // fit раскладки в экран
            let mut min = egui::pos2(f32::MAX, f32::MAX);
            let mut max = egui::pos2(f32::MIN, f32::MIN);
            for (id, _, _) in &nodes {
                if let Some(p) = self.graph_pos.get(id) {
                    min.x = min.x.min(p.x);
                    min.y = min.y.min(p.y);
                    max.x = max.x.max(p.x);
                    max.y = max.y.max(p.y);
                }
            }
            let span_x = (max.x - min.x).max(100.0);
            let span_y = (max.y - min.y).max(100.0);
            let target_fit = ((rect.width() - 80.).max(1.) / span_x)
                .min((rect.height() - 164.).max(1.) / span_y)
                .clamp(0.01, 4.0);
            let target_mid = egui::pos2((min.x + max.x) / 2.0, (min.y + max.y) / 2.0);
            if self.graph_fit <= 0.0 {
                self.graph_fit = target_fit;
                self.graph_mid = target_mid;
            } else if self.graph_drag.is_none() {
                let diff = target_mid - self.graph_mid;
                let scale_diff = target_fit - self.graph_fit;
                if diff.length() * target_fit + scale_diff.abs() * span_x.max(span_y) > 0.5 {
                    self.graph_mid += diff * 0.12;
                    self.graph_fit += scale_diff * 0.12;
                    ui.ctx().request_repaint();
                }
            }
            let fit = self.graph_fit * self.graph_zoom;
            let mid = self.graph_mid;
            let center = rect.center() + self.graph_pan;
            let to_screen = |p: egui::Pos2| -> egui::Pos2 { center + (p - mid) * fit };

            let mut deg: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
            for &(a, b, _, _) in &edges {
                *deg.entry(a).or_insert(0) += 1;
                *deg.entry(b).or_insert(0) += 1;
            }

            // рёбра: градиент от цвета одного узла к цвету другого; ручные — толще
            let edge_color = ui.visuals().widgets.noninteractive.fg_stroke.color;
            let accent = ui.visuals().hyperlink_color;
            let isolate_col = edge_color.gamma_multiply(0.45);
            let base_node_color = |id: &u64| -> egui::Color32 {
                if let Some(tags) = node_tags.get(id) {
                    if let Some(t0) = tags.first() {
                        return tag_color(t0, &tag_colors);
                    }
                }
                if deg.get(id).copied().unwrap_or(0) == 0 {
                    isolate_col
                } else {
                    accent.gamma_multiply(0.75)
                }
            };
            for &(a, b, score, manual) in &edges {
                if let (Some(&pa), Some(&pb)) = (self.graph_pos.get(&a), self.graph_pos.get(&b)) {
                    let (alpha, w) = if manual {
                        (235u8, 2.6)
                    } else {
                        ((60.0 + score * 160.0).min(200.0) as u8, 0.8 + score * 2.2)
                    };
                    let (ca, cb) = (base_node_color(&a), base_node_color(&b));
                    gradient_line(
                        &painter,
                        to_screen(pa),
                        to_screen(pb),
                        ca,
                        cb,
                        w,
                        alpha,
                    );
                }
            }

            // узлы
            let selected = self.graph_selected;
            let linking = self.link_from;
            let mut clicked: Option<u64> = None;
            let mut dragged_now: Option<u64> = None;
            let mut menu_link_search: Option<u64> = None;
            let mut menu_delete: Option<u64> = None;
            let mut hover_tip: Option<(String, String)> = None;
            let shift_down = ui.input(|i| i.modifiers.shift);
            for (id, ts, snippet) in &nodes {
                let Some(&pos) = self.graph_pos.get(id) else { continue };
                let center_px = to_screen(pos);
                let d = deg.get(id).copied().unwrap_or(0);
                let radius = graph::radius(d, fit);
                let node_rect = egui::Rect::from_center_size(
                    center_px,
                    egui::vec2(radius * 2.0 + 6.0, radius * 2.0 + 6.0),
                );
                let node_resp = ui
                    .interact(
                        node_rect,
                        ui.id().with(("node", id)),
                        egui::Sense::click_and_drag(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if node_resp.dragged() {
                    if shift_down {
                        // shift+drag: протягиваем линию связи, узел не двигаем
                        self.link_drag_from = Some(*id);
                    } else {
                        // узел следует за указателем; физика тянет соседей за ним
                        dragged_now = Some(*id);
                        if let Some(ptr) = node_resp.interact_pointer_pos() {
                            let inset = (radius + 3.0).min(rect.width().min(rect.height()).max(0.0) * 0.45);
                            let ptr = rect.shrink(inset).clamp(ptr);
                            let world = mid + (ptr - center) / fit;
                            self.graph_pos.insert(*id, world);
                        }
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    }
                    ui.ctx().request_repaint();
                }
                node_resp.context_menu(|ui| {
                    if ui.button(i18n::t("Добавить связь…")).clicked() {
                        menu_link_search = Some(*id);
                        ui.close_menu();
                    }
                    if ui.button(i18n::t("Удалить запись")).clicked() {
                        menu_delete = Some(*id);
                        ui.close_menu();
                    }
                });
                if node_resp.clicked() {
                    clicked = Some(*id);
                }
                let hovered = node_resp.hovered();
                if hovered {
                    set_hover_entry(*id);
                }
                let is_sel = selected == Some(*id);
                let is_src = linking == Some(*id);
                let tags = node_tags.get(id);
                let color = if is_src {
                    egui::Color32::from_rgb(120, 220, 130)
                } else if is_sel || hovered {
                    accent
                } else if let Some(ts) = tags {
                    tag_color(&ts[0], &tag_colors)
                } else if d == 0 {
                    ui.visuals()
                        .widgets
                        .noninteractive
                        .fg_stroke
                        .color
                        .gamma_multiply(0.45)
                } else {
                    accent.gamma_multiply(0.75)
                };
                let plain_state = is_src || is_sel || hovered;
                if !plain_state && tags.map(|t| t.len()).unwrap_or(0) > 1 {
                    // узел с несколькими метками — сектора цветов каждой метки
                    let ts = tags.unwrap();
                    let n = ts.len();
                    let tau = std::f32::consts::TAU;
                    for (i, t) in ts.iter().enumerate() {
                        let start = i as f32 / n as f32 * tau;
                        let end = (i + 1) as f32 / n as f32 * tau;
                        painter.add(egui::Shape::convex_polygon(
                            pie_sector(center_px, radius, start, end),
                            tag_color(t, &tag_colors),
                            egui::Stroke::NONE,
                        ));
                    }
                } else {
                    painter.circle_filled(center_px, radius, color);
                }
                if is_sel || is_src {
                    painter.circle_stroke(center_px, radius + 3.0, egui::Stroke::new(2.0_f32, color));
                }
                // иконка метки внутри узла — эмодзи из начала имени метки
                if let Some(ts) = tags {
                    let icon = leading_emoji(&ts[0]);
                    if !icon.is_empty() {
                        painter.text(
                            center_px,
                            egui::Align2::CENTER_CENTER,
                            icon,
                            egui::FontId::proportional((radius * 1.1).max(9.0)),
                            chip_text_color(color),
                        );
                    }
                }
                if hovered {
                    painter.circle_stroke(
                        center_px,
                        radius + 2.0,
                        egui::Stroke::new(1.2_f32, accent),
                    );
                    let t = chrono::DateTime::from_timestamp(*ts, 0)
                        .map(|x| x.with_timezone(&chrono::Local).format("%d.%m %H:%M").to_string())
                        .unwrap_or_default();
                    hover_tip = Some((t, (*snippet).to_string()));
                }
            }

            // мгновенная подсказка у курсора — без штатной задержки тултипов egui
            if let Some((date, snip)) = &hover_tip {
                if let Some(ptr) = ui.input(|i| i.pointer.latest_pos()) {
                    egui::Area::new("graph_hover_tip".into())
                        .order(egui::Order::Foreground)
                        .fixed_pos(ptr + egui::vec2(16.0, 12.0))
                        .interactable(false)
                        .show(ui.ctx(), |ui| {
                            egui::Frame::popup(ui.style()).show(ui, |ui| {
                                ui.set_max_width(280.0);
                                ui.label(egui::RichText::new(date).strong());
                                ui.label(snip);
                                ui.label(
                                    egui::RichText::new(i18n::t("клик — открыть панель записи"))
                                        .small()
                                        .weak(),
                                );
                            });
                        });
                }
            }

            self.graph_drag = dragged_now;
            // продолжаем анимацию, пока узлы движутся или что-то тянут
            if max_speed > 0.12 || dragged_now.is_some() || self.link_drag_from.is_some() {
                ui.ctx().request_repaint();
            }

            // протягивание связи: линия от узла к курсору, отпускание над целью создаёт связь
            if let Some(src) = self.link_drag_from {
                let primary_down = ui.input(|i| i.pointer.primary_down());
                if let (true, Some(&ps)) = (primary_down, self.graph_pos.get(&src)) {
                    if let Some(ptr) = ui.input(|i| i.pointer.latest_pos()) {
                        painter.line_segment(
                            [to_screen(ps), ptr],
                            egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(120, 220, 130)),
                        );
                    }
                }
                if !primary_down {
                    self.link_drag_from = None;
                    if src != 0 {
                        // ищем узел под точкой отпускания
                        if let Some(ptr) = ui.input(|i| i.pointer.latest_pos()) {
                            let mut target: Option<u64> = None;
                            for (nid, _, _) in &nodes {
                                if *nid == src {
                                    continue;
                                }
                                if let Some(&pp) = self.graph_pos.get(nid) {
                                    let d = deg.get(nid).copied().unwrap_or(0);
                                    let radius = graph::radius(d, fit);
                                    if to_screen(pp).distance(ptr) <= radius + 10.0 {
                                        target = Some(*nid);
                                        break;
                                    }
                                }
                            }
                            if let Some(hit) = target {
                                let key = pair_key(src, hit);
                                if !self.manual_links.contains(&key) {
                                    self.manual_links.push(key);
                                }
                                self.hidden_links.retain(|&x| x != key);
                                self.graph_dirty = false;
                                save_links_file(&LinksFile {
                                    manual: self.manual_links.clone(),
                                    hidden: self.hidden_links.clone(),
                                });
                                self.paste_log = i18n::t("связь создана").into();
                            }
                        }
                    }
                }
            }

            if let Some(src) = menu_link_search {
                self.link_search_src = Some(src);
                self.link_search_q.clear();
            }
            if let Some(did) = menu_delete {
                self.confirm_delete = Some(did);
            }

            if let Some(hit) = clicked {
                if let Some(src) = self.link_from {
                    // завершаем ручное связывание
                    if src != hit {
                        let key = pair_key(src, hit);
                        if !self.manual_links.contains(&key) {
                            self.manual_links.push(key);
                        }
                        // если пара была скрыта — воскрешаем
                        self.hidden_links.retain(|&x| x != key);
                        self.graph_dirty = true;
                        save_links_file(&LinksFile {
                            manual: self.manual_links.clone(),
                            hidden: self.hidden_links.clone(),
                        });
                    }
                    self.link_from = None;
                } else {
                    self.graph_selected = Some(hit);
                }
            }

            // --- боковая панель записи ---
            if let Some(sel) = self.graph_selected {
                let entry = self.entries.iter().find(|e| e.id == sel).cloned();
                egui::Area::new("graph_note".into())
                    .anchor(egui::Align2::RIGHT_TOP, [-14., 72.])
                    .show(ui.ctx(), |ui| {
                    ui.set_width((rect.width() - 40.).min(350.));
                    if let Some(e) = entry {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let t = chrono::DateTime::from_timestamp(e.ts, 0)
                                    .map(|x| {
                                        x.with_timezone(&chrono::Local)
                                            .format("%d.%m.%Y %H:%M")
                                            .to_string()
                                    })
                                    .unwrap_or_default();
                                ui.label(egui::RichText::new(t).strong());
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button(i18n::t("Закрыть")).clicked() {
                                            close_panel = true;
                                        }
                                    },
                                );
                            });
                            egui::ScrollArea::vertical().id_salt(("note", sel))
                                .max_height((rect.height() * 0.38).max(70.))
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(egui::RichText::new(&e.text).size(15.0))
                                            .wrap()
                                            .selectable(true),
                                    );
                                });
                            ui.add_space(4.0);
                            if ui.button(i18n::t("Связать с другой записью")).clicked() {
                                start_link = true;
                            }
                            ui.add_space(4.0);
                            ui.separator();
                            ui.label(egui::RichText::new(i18n::t("Связи:")).small().weak());
                            let mine: Vec<(u64, u64, f32, bool)> = self
                                .merged_links
                                .iter()
                                .copied()
                                .filter(|&(a, b, _, _)| a == sel || b == sel)
                                .collect();
                            if mine.is_empty() {
                                ui.label(egui::RichText::new(i18n::t("нет")).small().weak());
                            }
                            egui::ScrollArea::vertical().id_salt(("edges", sel))
                                .max_height((rect.height() * 0.62 - 260.).max(48.))
                                .show(ui, |ui| {
                            for (a, b, score, manual) in mine {
                                let other = if a == sel { b } else { a };
                                let summary = self
                                    .entries
                                    .iter()
                                    .find(|x| x.id == other)
                                    .map(|x| {
                                        let t = chrono::DateTime::from_timestamp(x.ts, 0)
                                            .map(|d| {
                                                d.with_timezone(&chrono::Local)
                                                    .format("%d.%m %H:%M")
                                                    .to_string()
                                            })
                                            .unwrap_or_default();
                                        let w: String = x.text.chars().take(38).collect();
                                        format!("{t} — {w}")
                                    })
                                    .unwrap_or_else(|| i18n::t("запись удалена").into());
                                ui.horizontal(|ui| {
                                    let tag = if manual { i18n::t("Ручная") } else { i18n::t("Авто") };
                                    ui.label(egui::RichText::new(tag).small().weak());
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.small_button(i18n::t("Убрать")).clicked() {
                                                delete_link = Some((a, b, manual));
                                            }
                                            ui.add(egui::Label::new(egui::RichText::new(&summary).small())
                                                .truncate()).on_hover_text(summary);
                                        },
                                    );
                                });
                                let _ = score;
                            }
                            });
                        });
                    } else {
                        ui.label(i18n::t("Запись не найдена (вне журнала?)."));
                        if ui.small_button(i18n::t("закрыть")).clicked() {
                            close_panel = true;
                        }
                    }
                });
            }
        }

        // применяем действия вне заимствований
            // --- окно поиска второй записи для связи ---
            if let Some(src) = self.link_search_src {
                let mut close = false;
                let mut picked: Option<u64> = None;
                egui::Window::new(i18n::t("Новая связь"))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ui.ctx(), |ui| {
                        ui.set_width(340.0);
                        let src_text = self
                            .entries
                            .iter()
                            .find(|e| e.id == src)
                            .map(|e| e.text.chars().take(60).collect::<String>())
                            .unwrap_or_default();
                        ui.label(egui::RichText::new(i18n::fmt(i18n::t("От: {src_text}…"), &[&src_text])).small().weak());
                        let edit = egui::TextEdit::singleline(&mut self.link_search_q)
                            .hint_text(i18n::t("начните писать текст записи…"))
                            .desired_width(f32::INFINITY);
                        let r = ui.add(edit);
                        r.request_focus();
                        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            close = true;
                        }
                        ui.add_space(4.0);
                        let q = self.link_search_q.to_lowercase();
                        let mut shown = 0;
                        for e in self.entries.iter() {
                            if e.id == src || shown >= 8 {
                                continue;
                            }
                            if !q.is_empty() && !e.text.to_lowercase().contains(&q) {
                                continue;
                            }
                            let snippet: String = e.text.chars().take(80).collect();
                            if ui
                                .selectable_label(false, snippet)
                                .on_hover_text(i18n::t("связать с этой записью"))
                                .clicked()
                            {
                                picked = Some(e.id);
                            }
                            shown += 1;
                        }
                        if shown == 0 {
                            ui.weak(i18n::t("ничего не найдено"));
                        }
                    });
                if let Some(hit) = picked {
                    let key = pair_key(src, hit);
                    if !self.manual_links.contains(&key) {
                        self.manual_links.push(key);
                    }
                    self.hidden_links.retain(|&x| x != key);
                    save_links_file(&LinksFile {
                        manual: self.manual_links.clone(),
                        hidden: self.hidden_links.clone(),
                    });
                    self.paste_log = i18n::t("связь создана").into();
                    close = true;
                }
                if close {
                    self.link_search_src = None;
                    self.link_search_q.clear();
                }
            }

        if close_panel {
            self.graph_selected = None;
            self.link_from = None;
        }
        if start_link {
            self.link_from = self.graph_selected;
        }
        if let Some((a, b, manual)) = delete_link {
            let key = pair_key(a, b);
            if manual {
                self.manual_links.retain(|&x| x != key);
            } else if !self.hidden_links.contains(&key) {
                self.hidden_links.push(key);
            }
            save_links_file(&LinksFile {
                manual: self.manual_links.clone(),
                hidden: self.hidden_links.clone(),
            });
            self.graph_dirty = true;
        }
    }

    /// Запуск фоновой загрузки семантической модели (скачивает ~250 МБ при первом включении).
    /// Запуск фоновой проверки обновлений (раз за вызов, не чаще).
    fn check_updates(&mut self, ctx: &egui::Context) {
        if self.upd_rx.is_some() {
            return;
        }
        self.upd_state = updater::UpdState::Checking;
        let (tx, rx) = channel();
        self.upd_rx = Some(rx);
        updater::spawn_check(tx, ctx.clone());
    }

    /// Счётчик непрочитанных новостей для значка на вкладке.
    fn unread_news(&self) -> usize {
        self.news
            .iter()
            .filter(|n| !n.id.is_empty() && !self.cfg.news_seen.contains(&n.id))
            .count()
    }

    /// Пометить все загруженные новости прочитанными.
    fn mark_news_seen(&mut self) {
        let mut changed = false;
        for n in &self.news {
            if !n.id.is_empty() && !self.cfg.news_seen.contains(&n.id) {
                self.cfg.news_seen.push(n.id.clone());
                changed = true;
            }
        }
        if changed {
            save_config(&self.cfg);
        }
    }

    fn start_semantic(&mut self, ctx: &egui::Context) {
        if self.sem_rx.is_some() || self.sem_model.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.sem_rx = Some(rx);
        self.sem_state = semantic::SemState::Loading(None);
        semantic::spawn_model_loader(tx, ctx.clone());
    }

    /// Возврат в журнал: все прочие экраны закрываются.
    fn show_journal(&mut self) {
        self.view_graph = false;
        self.show_news = false;
        self.show_settings = false;
        self.show_about = false;
    }

    /// Фоновое обновление новостей, если кэш старше 10 минут и загрузка не идёт.
    fn refresh_news(&mut self, ctx: &egui::Context) {
        if self.news_loaded_at.elapsed().as_secs() <= 600 || self.news_rx.is_some() {
            return;
        }
        let (txn, rxn) = channel();
        self.news_rx = Some(rxn);
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let _ = txn.send(fetch_news());
            ctx2.request_repaint();
        });
    }

    fn save_journal_now(&mut self) {
        save_journal(&self.entries, self.enc_key.as_ref(), pin_is_set(&self.cfg));
        self.journal_dirty = false;
    }

    /// Разблокировка: сверяем хэш, выводим ключ, подгружаем зашифрованный журнал.
    fn try_unlock(&mut self) {
        let auth = crypto::hash_pin_auth(&self.cfg.pin_salt, &self.pin_input);
        if auth != self.cfg.pin_auth {
            self.pin_error = i18n::t("неверный код").into();
            self.pin_input.clear();
            return;
        }
        let key = crypto::derive_key(&self.cfg.pin_salt, &self.pin_input);
        self.pin_input.clear();
        self.pin_error.clear();
        let mut loaded = load_journal(Some(&key), true);
        if !loaded.is_empty() {
            // дедупликация: повторная разблокировка не должна клонировать записи —
            // файл уже содержит то, что есть в памяти (ключ совпадения: время+текст)
            let existing: std::collections::HashSet<(i64, String)> = self
                .entries
                .iter()
                .map(|e| (e.ts, e.text.clone()))
                .collect();
            loaded.retain(|e| !existing.contains(&(e.ts, e.text.clone())));
            let max_loaded = loaded.iter().map(|e| e.id).max().unwrap_or(0);
            for e in &mut self.entries {
                e.id += max_loaded;
            }
            self.entries.extend(loaded.drain(..));
            self.entries.sort_by(|a, b| b.ts.cmp(&a.ts));
        }
        self.next_id = self.entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        self.enc_key = Some(key);
        self.locked = false;
        self.links_dirty = true;
        self.journal_dirty = true;
    }

    /// Оверлей записи: маленькое always-on-top окно у нижнего края экрана.
    /// with_active(false) — не крадёт фокус у поля, куда пойдёт текст.
    fn show_recording_overlay(&mut self, ctx: &egui::Context) {
        let monitor = ctx.input(|i| i.viewport().monitor_size);
        let mut builder = egui::ViewportBuilder::default()
            .with_title(i18n::t("Resh Voice — запись"))
            .with_inner_size([216.0, 48.0])
            .with_resizable(false)
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_transparent(true)
            .with_active(false);
        if let Some(m) = monitor {
            builder = builder.with_position([(m.x - 216.0) / 2.0, m.y - 48.0 - 90.0]);
        }
        let ctrl = self.ctrl_tx.clone();
        let level = self.rec_level;
        ctx.show_viewport_deferred(
            egui::ViewportId::from_hash_of("rec_overlay"),
            builder,
            move |vctx, _class| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(egui::Color32::TRANSPARENT))
                    .show(vctx, |ui| {
                      egui::Frame::new()
                        .fill(vctx.style().visuals.window_fill)
                        .stroke(vctx.style().visuals.widgets.noninteractive.bg_stroke)
                        .corner_radius(10)
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .outer_margin(2)
                        .show(ui, |ui| {
                        ui.horizontal_centered(|ui| {
                            // зелёная точка, яркость и размер — от уровня микрофона
                            let gain = (level * 9.0).min(1.0);
                            let r = 4.5 + gain * 4.5;
                            let alpha = (110.0 + 145.0 * gain) as u8;
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(18.0, 18.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().circle_filled(
                                rect.center(),
                                r,
                                egui::Color32::from_rgba_unmultiplied(90, 225, 135, alpha),
                            );
                            ui.label(egui::RichText::new(i18n::t("Запись")).size(14.0));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button(i18n::t("■ Стоп")).clicked() {
                                    let _ = ctrl.send(());
                                }
                            });
                        });
                      });
                    });
                vctx.request_repaint_after(std::time::Duration::from_millis(60));
            },
        );
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // глобальный хоткей блокировки: слушатель живёт отдельно от пайплайна диктовки
        self.ensure_lock_listener();
        let mut lock_pressed = false;
        if let Some(rx) = &self.lock_rx {
            while rx.try_recv().is_ok() {
                lock_pressed = true;
            }
        }
        if lock_pressed {
            self.lock_now(ctx);
        }
        // крестик не завершает, а прячет в трей; настоящий выход — через меню трея
        if self.tray_hwnd.is_some() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        // команды из трея
        let mut quit = false;
        while let Ok(cmd) = self.tray_rx.try_recv() {
            match cmd {
                TrayCmd::Copy if !self.locked && !self.show_pin_setup => {
                    if let Some(entry) = self.entries.first() {
                        self.paste_log = paste::copy_only(&entry.text)
                            .map(|_| i18n::t("Скопировано").to_string())
                            .unwrap_or_else(|e| e);
                    }
                }
                TrayCmd::Open | TrayCmd::Copy => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx.request_repaint();
                }
                TrayCmd::Quit => quit = true,
            }
        }

        // Пока работает предыдущий расчёт, собираем изменения для одного нового снимка.
        if let Some(rx) = &self.link_rx {
            match rx.try_recv() {
                Ok(links) => {
                    self.link_rx = None;
                    if !self.links_dirty && self.links != links {
                        self.links = links;
                        self.graph_dirty = true;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.link_rx = None;
                    self.status = i18n::t("Не удалось обновить связи").into();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        // ответ загрузчика семантической модели
        if let Some(rx) = &self.upd_rx {
            if let Ok(msg) = rx.try_recv() {
                match msg {
                    updater::UpdMsg::UpToDate => {
                        self.upd_state = updater::UpdState::UpToDate;
                        self.upd_rx = None;
                    }
                    updater::UpdMsg::Available { version, notes, url } => {
                        self.upd_state = updater::UpdState::Available { version, notes, url };
                        self.upd_rx = None;
                        self.upd_notify = true;
                    }
                    updater::UpdMsg::Progress(p) => {
                        self.upd_state = updater::UpdState::Downloading(Some(p));
                    }
                    updater::UpdMsg::Ready => {
                        self.upd_state = updater::UpdState::Ready;
                        self.upd_rx = None;
                    }
                    updater::UpdMsg::Failed(e) => {
                        self.upd_state = updater::UpdState::Failed(e);
                        self.upd_rx = None;
                    }
                }
            }
        }

        if let Some(rx) = &self.sem_rx {
            if let Ok(msg) = rx.try_recv() {
                match msg {
                    semantic::SemMsg::Progress(pct) => {
                        self.sem_state = semantic::SemState::Loading(Some(pct));
                    }
                    semantic::SemMsg::Ready(model) => {
                        self.sem_model = Some(model);
                        self.sem_state = semantic::SemState::Ready;
                        self.links_dirty = true; // пересчитать связи уже с семантикой
                        self.sem_rx = None;
                    }
                    semantic::SemMsg::Failed(e) => {
                        self.sem_state = semantic::SemState::Failed(e);
                        self.sem_rx = None;
                    }
                }
            }
        }

        if self.links_dirty && self.link_rx.is_none() {
            self.links_dirty = false;
            let snap: Vec<_> = self.entries.iter().map(|e| (e.id, e.text.clone())).collect();
            let (tx, rx) = channel();
            self.link_rx = Some(rx);
            let threshold = self.cfg.link_threshold;
            let sem_model = self.sem_model.clone();
            let emb = self.embeddings_shared.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let mut links = linker::compute_links(&snap, threshold, 6);
                // семантический уровень: добавляет связи синонимов/перефразов поверх лексики
                if let Some(model) = sem_model {
                    let mut cache = emb.lock().unwrap();
                    if semantic::update_embeddings(&model, &snap, &mut cache) {
                        semantic::save_embeddings(&cache);
                    }
                    for (a, b, score) in semantic::semantic_links(&cache, semantic::SEM_THRESHOLD, 6) {
                        match links.iter_mut().find(|(x, y, _)| (*x, *y) == (a, b)) {
                            Some(existing) => {
                                if score > existing.2 {
                                    existing.2 = score;
                                }
                            }
                            None => links.push((a, b, score)),
                        }
                    }
                }
                let _ = tx.send(links);
                ctx.request_repaint();
            });
        }
        // объединяем автоматические связи с ручными; скрытые пользователем не показываем
        {
            let mut merged: Vec<(u64, u64, f32, bool)> = Vec::new();
            for &(a, b, sc) in &self.links {
                if self.hidden_links.contains(&pair_key(a, b)) {
                    continue;
                }
                merged.push((a, b, sc, false));
            }
            for &(a, b) in &self.manual_links {
                // ручная связь заменяет автоматическую, если пара уже есть
                merged.retain(|(x, y, _, m)| !(!m && pair_key(*x, *y) == pair_key(a, b)));
                merged.push((a, b, 1.0, true));
            }
            self.merged_links = merged;
        }

        // ответ загрузки новостей
        if self.show_news && !self.news.is_empty() && self.unread_news() > 0 {
            self.mark_news_seen();
        }
        if let Some(rx) = &self.news_rx {
            if let Ok(res) = rx.try_recv() {
                match res {
                    Ok(items) => {
                        self.news_loaded_at = std::time::Instant::now();
                        if let Ok(t) = serde_json::to_string(&items) {
                            let _ = std::fs::write(news_cache_path(), t);
                        }
                        self.news_msg.clear();
                        self.news = items;
                    }
                    Err(e) => {
                        if self.news.is_empty() {
                            self.news_msg = e;
                        }
                    }
                }
                self.news_rx = None;
            }
        }

        // результат проверки telegram-токена
        if let Some(rx) = &self.tg_check {
            if let Ok(res) = rx.try_recv() {
                self.tg_check_msg = match res {
                    Ok(name) => i18n::fmt(i18n::t("подключено: {name}"), &[&name]),
                    Err(e) => e,
                };
                self.tg_check = None;
            }
        }
        // drain pipeline messages
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                PipeMsg::Transcribed {
                    ts,
                    from,
                    duration,
                    text,
                    hwnd,
                } => {
                    log_line(&format!("transcribed {duration}s"));
                    // голосовая команда «метка <слово>» в начале — назначает метку записи
                    let (voice_tag, text) = match extract_voice_tag(&text) {
                        (Some(tag), clean) => (Some(tag), clean),
                        (None, _) => (None, text),
                    };
                    if self.cfg.autopaste {
                        match paste::paste_text_at(&text, hwnd) {
                            Ok(_) => {
                                self.paste_log = i18n::t("вставлено в активное поле").into();
                                log_line("paste: ok");
                            }
                            Err(e) => {
                                self.paste_log = i18n::fmt(i18n::t("не вставилось: {e}"), &[&e]);
                                log_line(&format!("paste error: {e}"));
                            }
                        }
                    } else {
                        let _ = paste::copy_only(&text);
                        self.paste_log = i18n::t("скопировано в буфер").into();
                    }
                    self.entries.insert(
                        0,
                        Entry {
                            id: self.next_id,
                            ts,
                            text,
                            from,
                            duration,
                            tags: voice_tag.into_iter().collect(),
                            fav: false,
                            editing: false,
                        },
                    );
                    self.next_id += 1;
                    self.links_dirty = true;
                    self.journal_dirty = true;
                    self.status = i18n::t("готов").into();
                }
                PipeMsg::Recording(on) => {
                    self.recording = on;
                    if !on {
                        self.rec_level = 0.0;
                    }
                }
                PipeMsg::Level(v) => {
                    // сглаживание, чтобы пульсация была живой, но не дёрганой
                    self.rec_level = self.rec_level * 0.55 + v * 0.45;
                }
                PipeMsg::Status(s) => {
                    // страховка: токен не должен попадать ни в UI, ни в лог
                    let s = telegram::scrub_token(&self.cfg.telegram_token, &s);
                    if !s.ends_with('%') {
                        log_line(&format!("status: {s}"));
                    }
                    self.status = s;
                }
                PipeMsg::OwnerBound { user_id, name } => {
                    self.cfg.allowed_user_id = user_id;
                    save_config(&self.cfg);
                    self.status = i18n::fmt(i18n::t("владелец привязан: {name} — чужие сообщения игнорируются"), &[&name]);
                    log_line(&format!("owner bound: {name} id={user_id}"));
                }
            }
        }
        if self.journal_dirty {
            self.save_journal_now();
        }
        if quit {
            self.stop_flag.store(true, Ordering::Relaxed);
            if let Some(hwnd) = self.tray_hwnd.take() {
                tray::shutdown(hwnd);
            }
            log_line(i18n::t("выход через трей"));
            std::process::exit(0);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));

        // Ctrl+C над карточкой записи — копирует весь её текст в буфер
        let hover_id = get_hover_entry();
        set_hover_entry(0);
        if hover_id != 0 && !ctx.wants_keyboard_input() {
            let copy = ctx.input(|i| {
                i.key_pressed(egui::Key::C) && i.modifiers.ctrl && !i.modifiers.shift && !i.modifiers.alt
            });
            if copy {
                if let Some(e) = self.entries.iter().find(|e| e.id == hover_id) {
                    let text = e.text.clone();
                    ctx.copy_text(text);
                    // тот же тост, что у кнопки «Копировать»; ставим время напрямую,
                    // чтобы повторное копирование подряд тоже показало уведомление
                    self.paste_log = i18n::t("скопировано в буфер").into();
                    self.paste_at = ctx.input(|i| i.time);
                    self.prev_paste = self.paste_log.clone();
                }
            }
        }
        // свежесть статуса/вставки для тоста
        let now = ctx.input(|i| i.time);
        if self.status != self.prev_status {
            self.status_at = now;
            self.prev_status = self.status.clone();
        }
        if self.paste_log != self.prev_paste {
            self.paste_at = now;
            self.prev_paste = self.paste_log.clone();
        }

        // оверлей записи живёт поверх всех экранов, даже заблокированных
        if self.recording {
            self.show_recording_overlay(ctx);
        }

        // ---------- экран создания PIN (первый запуск) ----------
        if self.show_pin_setup {
            appearance::access(ctx, 420., |ui| {
                ui.heading(i18n::t("Защитите журнал кодом"));
                ui.add_space(10.0);
                ui.label(i18n::t("Код шифрует журнал и защищает настройки. Если забудете его, восстановить записи не получится."));
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    appearance::field(ui, i18n::t("Новый код"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.pin_new1)
                            .password(true)
                            .desired_width(166.0),
                    );
                });
                ui.horizontal(|ui| {
                    appearance::field(ui, i18n::t("Повторите код"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.pin_new2)
                            .password(true)
                            .desired_width(166.0),
                    );
                });
                if !self.pin_error.is_empty() {
                    ui.colored_label(egui::Color32::from_rgb(230, 90, 90), &self.pin_error);
                }
                ui.add_space(10.0);
                if ui.add(appearance::primary(i18n::t("Установить код"))).clicked() {
                    if self.pin_new1.len() < 4 {
                        self.pin_error = i18n::t("минимум 4 символа").into();
                    } else if self.pin_new1 != self.pin_new2 {
                        self.pin_error = i18n::t("коды не совпадают").into();
                    } else {
                        let salt = crypto::gen_salt();
                        self.cfg.pin_auth = crypto::hash_pin_auth(&salt, &self.pin_new1);
                        self.enc_key = Some(crypto::derive_key(&salt, &self.pin_new1));
                        self.cfg.pin_salt = salt;
                        save_config(&self.cfg);
                        self.pin_new1.clear();
                        self.pin_new2.clear();
                        self.pin_error.clear();
                        self.show_pin_setup = false;
                        self.journal_dirty = true; // перезаписать журнал уже зашифрованным
                        log_line(i18n::t("pin установлен"));
                        if self.cfg.telegram_token.trim().is_empty() {
                            self.bot_wizard = Some(0);
                        }
                    }
                }
                ui.add_space(14.0);
                if ui
                    .small_button(i18n::t("пропустить — оставить без защиты"))
                    .clicked()
                {
                    self.cfg.pin_declined = true;
                    save_config(&self.cfg);
                    self.show_pin_setup = false;
                    log_line(i18n::t("pin пропущен пользователем"));
                    if self.cfg.telegram_token.trim().is_empty() {
                        self.bot_wizard = Some(0);
                    }
                }
            });
            return;
        }

        // ---------- экран блокировки ----------
        self.capture_dialog(ctx);
        self.update_notify_ui(ctx);
        self.bot_wizard_ui(ctx);
        self.status_toast(ctx);
        if self.locked {
            appearance::access(ctx, 330., |ui| {
                ui.heading(i18n::t("Журнал заблокирован"));
                ui.add_space(6.0);
                ui.label(i18n::t("Введите код, чтобы открыть записи и настройки."));
                ui.add_space(14.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.pin_input)
                        .password(true)
                        .desired_width(236.0)
                        .hint_text(i18n::t("Код доступа")),
                );
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if !self.pin_error.is_empty() {
                    ui.colored_label(egui::Color32::from_rgb(230, 90, 90), &self.pin_error);
                }
                ui.add_space(12.0);
                if ui.add(appearance::primary(i18n::t("Разблокировать"))).clicked() || enter {
                    self.try_unlock();
                }
            });
            return;
        }

        if self.view_graph {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(ctx.style().visuals.panel_fill))
                .show(ctx, |ui| self.render_graph(ui));
            self.read_modal(ctx);
            self.delete_dialog(ctx);
            self.tag_dialog(ctx);
            return;
        }
        // ---------- основной интерфейс ----------
        let bar = egui::Frame::new()
            .fill(ctx.style().visuals.window_fill)
            .inner_margin(egui::Margin::symmetric(20, 12));
        egui::TopBottomPanel::top("top").frame(bar).show(ctx, |ui| {
            ui.horizontal(|ui| {
                appearance::brand(ui);
                ui.separator();
                let (label, color) = if self.bot_running {
                    ("●  Telegram", ui.visuals().hyperlink_color)
                } else {
                    (i18n::t("Telegram не подключён"), ui.visuals().weak_text_color())
                };
                ui.colored_label(color, label);
                ui.separator();
                // единый ряд вкладок: журнал · граф · новости · настройки · о разработчике
                let journal_active =
                    !self.view_graph && !self.show_news && !self.show_settings && !self.show_about;
                if ui.selectable_label(journal_active, i18n::t("Журнал")).clicked() {
                    self.show_journal();
                }
                let unread = self.unread_news();
                let news_resp = ui.selectable_label(self.show_news, i18n::t("Новости"));
                if unread > 0 {
                    // заметный красный бейдж со счётчиком поверх правого края вкладки
                    let c = news_resp.rect.right_center() + egui::vec2(3.0, -7.0);
                    let txt = format!("{unread}");
                    let r = if unread > 9 { 10.0 } else { 8.0 };
                    ui.painter().circle_filled(c, r, egui::Color32::from_rgb(214, 48, 49));
                    ui.painter().text(
                        c,
                        egui::Align2::CENTER_CENTER,
                        txt,
                        egui::FontId::proportional(11.0),
                        egui::Color32::WHITE,
                    );
                }
                if news_resp.clicked() {
                    self.show_journal();
                    self.show_news = true;
                    self.refresh_news(ctx);
                    self.mark_news_seen();
                }
                if ui.selectable_label(self.show_settings, i18n::t("Настройки")).clicked() {
                    self.show_journal();
                    self.show_settings = true;
                }
                if ui.selectable_label(self.show_about, i18n::t("О разработчике")).clicked() {
                    self.show_journal();
                    self.show_about = true;
                }
                if pin_is_set(&self.cfg) {
                    ui.separator();
                    let lock_btn = egui::Button::new(egui::RichText::new("🔒").size(14.0))
                        .min_size(egui::vec2(26.0, 22.0));
                    if ui
                        .add(lock_btn)
                        .on_hover_text(i18n::fmt(i18n::t("заблокировать журнал ({})"), &[&(self.cfg.lock_hotkey)]))
                        .clicked()
                    {
                        self.locked = true;
                        self.pin_input.clear();
                        self.pin_error.clear();
                        self.show_journal();
                    }
                }
            });
        });

        if self.show_news {
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .inner_margin(20)
                        .fill(ctx.style().visuals.panel_fill),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading(i18n::t("Новости"));
                        ui.weak(i18n::t("— новости от разработчика"));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let refreshing = self.news_rx.is_some();
                            if ui
                                .add_enabled(!refreshing, egui::Button::new(i18n::t("Обновить")))
                                .clicked()
                            {
                                let (txn, rxn) = channel();
                                self.news_rx = Some(rxn);
                                let ctx2 = ctx.clone();
                                std::thread::spawn(move || {
                                    let _ = txn.send(fetch_news());
                                    ctx2.request_repaint();
                                });
                            }
                        });
                    });
                    ui.separator();
                    if self.news_rx.is_some() && self.news.is_empty() {
                        ui.add_space(30.0);
                        ui.vertical_centered(|ui| {
                            ui.label(i18n::t("Загружаю…"));
                        });
                    } else if self.news.is_empty() {
                        ui.add_space(30.0);
                        ui.vertical_centered(|ui| {
                            ui.label(egui::RichText::new(i18n::t("Новостей нет")).size(16.0).weak());
                            if !self.news_msg.is_empty() {
                                ui.label(
                                    egui::RichText::new(i18n::fmt(i18n::t("не удалось загрузить: {}"), &[&(self.news_msg)]))
                                        .small()
                                        .weak(),
                                );
                            }
                        });
                    } else {
                        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                            for item in &self.news {
                                appearance::card(ui).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(&item.title).strong().size(16.0));
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(egui::RichText::new(&item.date).small().weak());
                                            },
                                        );
                                    });
                                    if !item.text.is_empty() {
                                        ui.label(&item.text);
                                    }
                                    if !item.url.is_empty() && ui.link(i18n::t("Читать на сайте")).clicked() {
                                        open_url(&with_utm(&item.url, "news"));
                                    }
                                });
                                ui.add_space(4.0);
                            }
                        });
                    }
                });
            return;
        }

        // ---------- страница «О программе» ----------
        if self.show_about {
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .inner_margin(20)
                        .fill(ctx.style().visuals.panel_fill),
                )
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(26.0);
                            appearance::brand(ui);
                            ui.label(
                                egui::RichText::new(i18n::fmt(i18n::t("версия {}"), &[&(env!("CARGO_PKG_VERSION"))]))
                                    .small()
                                    .weak(),
                            );
                            if let updater::UpdState::Available { version, .. } = &self.upd_state {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(i18n::fmt(i18n::t("доступно обновление {version} — в настройках"), &[&version]))
                                        .small()
                                        .color(ui.visuals().hyperlink_color),
                                );
                            }
                            ui.add_space(16.0);

                            appearance::card(ui).inner_margin(14).show(ui, |ui| {
                                ui.set_width(460.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(egui::RichText::new(
                                        i18n::t("Локальный голосовой ввод для Windows")
                                    ).size(16.5).strong());
                                    ui.add_space(2.0);
                                });
                                ui.horizontal(|ui| {
                                    ui.add_space(10.0);
                                    ui.label(egui::RichText::new(
                                        i18n::t("•  диктовка с микрофона в любое поле ввода — по горячей клавише\n•  голосовые из Telegram превращаются в заметки на вашем ПК\n•  журнал с поиском, метками и графом связей между записями\n•  всё работает локально: без облаков, журнал под шифрованием")
                                    ).size(13.5));
                                });
                            });
                            ui.add_space(12.0);

                            appearance::card(ui).inner_margin(22).show(ui, |ui| {
                                ui.set_width(460.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        egui::RichText::new(
                                            i18n::t("Программа бесплатна и развивается на энтузиазме.\nЕсли она экономит ваше время — можете угостить автора кофе.")
                                        )
                                        .small()
                                        .weak(),
                                    );
                                    ui.add_space(10.0);
                                    // horizontal внутри vertical_centered растягивается на всю ширину,
                                    // поэтому центрируем ряд кнопок вручную: измеряем текст и добавляем отступ слева
                                    let font = egui::FontId::default();
                                    let measure = |txt: &str| {
                                        ui.fonts(|f| {
                                            f.layout_no_wrap(txt.to_string(), font.clone(), egui::Color32::WHITE)
                                                .size()
                                                .x
                                        })
                                    };
                                    let pad = ui.style().spacing.button_padding.x * 2.0;
                                    let gap = ui.spacing().item_spacing.x;
                                    let w = measure(i18n::t("☕ Угостить кофе — Boosty")) + pad
                                        + measure(i18n::t("Сайт — resh-team.ru")) + pad
                                        + gap;
                                    ui.horizontal(|ui| {
                                        ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                                        if ui.add(appearance::primary(i18n::t("☕ Угостить кофе — Boosty"))).clicked() {
                                            open_url("https://boosty.to/mikhachaplin");
                                        }
                                        if ui.button(i18n::t("Сайт — resh-team.ru")).clicked() {
                                            open_url(&with_utm("https://resh-team.ru", "about"));
                                        }
                                    });
                                });
                            });
                            ui.add_space(14.0);
                            ui.label(
                                egui::RichText::new(
                                    i18n::t("Распознавание речи — tinyasr, полностью на вашем компьютере.\nПереписка с ботом идёт через серверы Telegram — это транспорт,\nпрограмма сама ничего никуда не отправляет."),
                                )
                                .small()
                                .weak(),
                            );
                            ui.add_space(16.0);
                        });
                    });
                });
            return;
        }

        // ---------- настройки (автосохранение) ----------
        if self.show_settings {
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .inner_margin(20)
                        .fill(ctx.style().visuals.panel_fill),
                )
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.heading(i18n::t("Настройки"));
                        ui.weak(i18n::t("Изменения сохраняются автоматически"));
                    });
                    ui.horizontal_wrapped(|ui| {
                        for (page, label) in [
                            (SettingsPage::General, i18n::t("Общие")),
                            (SettingsPage::Dictation, i18n::t("Диктовка и язык")),
                            (SettingsPage::Telegram, "Telegram"),
                            (SettingsPage::Journal, i18n::t("Журнал и связи")),
                            (SettingsPage::Security, i18n::t("Защита")),
                        ] {
                            ui.selectable_value(&mut self.settings_page, page, label);
                        }
                    });
                    ui.separator();
                    egui::ScrollArea::vertical().id_salt(self.settings_page).show(ui, |ui| {
                        match self.settings_page {
                            SettingsPage::General => {
                                appearance::card(ui).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.heading(i18n::t("Оформление"));
                                    if self.cfg.theme.picker(ui) {
                                        save_config(&self.cfg);
                                    }
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        appearance::field(ui, i18n::t("Язык интерфейса"));
                                        let cur = match self.cfg.ui_language.as_str() {
                                            "ru" => "Русский",
                                            "en" => "English",
                                            _ => i18n::t("Автоматически"),
                                        };
                                        let mut picked: Option<&'static str> = None;
                                        egui::ComboBox::from_id_salt("ui_lang")
                                            .selected_text(cur)
                                            .width(170.0)
                                            .show_ui(ui, |ui| {
                                                for (val, label) in [
                                                    ("auto", i18n::t("Автоматически")),
                                                    ("ru", "Русский"),
                                                    ("en", "English"),
                                                ] {
                                                    if ui
                                                        .selectable_label(
                                                            self.cfg.ui_language == val
                                                                || (val == "auto"
                                                                    && self.cfg.ui_language.is_empty()),
                                                            label,
                                                        )
                                                        .clicked()
                                                    {
                                                        picked = Some(val);
                                                    }
                                                }
                                            });
                                        if let Some(val) = picked {
                                            self.cfg.ui_language = if val == "auto" {
                                                String::new()
                                            } else {
                                                val.to_string()
                                            };
                                            i18n::apply(&self.cfg.ui_language);
                                            save_config(&self.cfg);
                                        }
                                        ui.weak(i18n::t("язык меню трея применится после перезапуска"));
                                    });
                                });

                                appearance::card(ui).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.heading(i18n::t("Обновления"));
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new(i18n::fmt(i18n::t("текущая версия: {}"), &[&(env!("CARGO_PKG_VERSION"))]))
                                                .small()
                                                .weak(),
                                        );
                                        match &self.upd_state {
                                            updater::UpdState::Unknown | updater::UpdState::UpToDate => {
                                                if ui.button(i18n::t("Проверить обновления")).clicked() {
                                                    self.check_updates(ctx);
                                                }
                                                if self.upd_state == updater::UpdState::UpToDate {
                                                    ui.label(egui::RichText::new(i18n::t("у вас последняя версия")).small());
                                                }
                                            }
                                            updater::UpdState::Checking => {
                                                ui.spinner();
                                                ui.label(egui::RichText::new(i18n::t("проверяю…")).small().weak());
                                            }
                                            updater::UpdState::Available { version, .. } => {
                                                if ui
                                                    .add(appearance::primary(i18n::fmt(i18n::t("Скачать обновление {version}"), &[&version])))
                                                    .clicked()
                                                {
                                                    if let updater::UpdState::Available { url, .. } = &self.upd_state {
                                                        let url = url.clone();
                                                        self.upd_state = updater::UpdState::Downloading(None);
                                                        let (tx, rx) = channel();
                                                        self.upd_rx = Some(rx);
                                                        updater::spawn_download(url, tx, ctx.clone());
                                                    }
                                                }
                                            }
                                            updater::UpdState::Downloading(pct) => {
                                                ui.spinner();
                                                let text = match pct {
                                                    Some(p) => i18n::fmt(i18n::t("скачивание: {p}%"), &[&p]),
                                                    None => i18n::t("скачивание…").to_string(),
                                                };
                                                ui.label(egui::RichText::new(text).small().weak());
                                            }
                                            updater::UpdState::Ready => {
                                                if ui
                                                    .add(appearance::primary(i18n::t("Перезапустить и обновить")))
                                                    .clicked()
                                                {
                                                    if let Err(e) = updater::install_and_restart() {
                                                        self.upd_state = updater::UpdState::Failed(e);
                                                    }
                                                }
                                                ui.label(egui::RichText::new(i18n::t("готово к установке")).small());
                                            }
                                            updater::UpdState::Failed(e) => {
                                                ui.label(egui::RichText::new(i18n::fmt(i18n::t("ошибка: {e}"), &[&e])).small().weak());
                                                if ui.button(i18n::t("Ещё раз")).clicked() {
                                                    self.check_updates(ctx);
                                                }
                                            }
                                        }
                                    });
                                    if let updater::UpdState::Available { version, notes, .. } = &self.upd_state {
                                        ui.label(
                                            egui::RichText::new(i18n::fmt(i18n::t("доступна версия {version}"), &[&version]))
                                                .small()
                                                .strong(),
                                        );
                                        if !notes.is_empty() {
                                            ui.label(egui::RichText::new(notes).small().weak());
                                        }
                                    }
                                });
                            }
                            SettingsPage::Dictation => {
                                appearance::card(ui).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.heading(i18n::t("Распознавание речи"));
                                    ui.horizontal(|ui| {
                                        appearance::field(ui, i18n::t("Язык распознавания"));
                                        let cur = lang_name(&self.cfg.lang);
                                        let mut picked: Option<String> = None;
                                        egui::ComboBox::from_id_salt("lang_pick")
                                            .selected_text(cur)
                                            .width(170.0)
                                            .show_ui(ui, |ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut self.lang_search)
                                                        .desired_width(160.0)
                                                        .hint_text(i18n::t("поиск…")),
                                                );
                                                ui.separator();
                                                let q = self.lang_search.trim().to_lowercase();
                                                for (code, name) in LANGS {
                                                    if !q.is_empty()
                                                        && !name.to_lowercase().contains(&q)
                                                        && !code.contains(&q)
                                                    {
                                                        continue;
                                                    }
                                                    if ui
                                                        .selectable_label(self.cfg.lang == *code, *name)
                                                        .clicked()
                                                    {
                                                        picked = Some(code.to_string());
                                                        ui.close_menu();
                                                    }
                                                }
                                            });
                                        if let Some(code) = picked {
                                            self.cfg.lang = code;
                                            self.lang_search.clear();
                                            save_config(&self.cfg);
                                            self.restart_pipeline();
                                        }
                                    });
                                });

                                appearance::card(ui).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.heading(i18n::t("Диктовка с микрофона"));
                                    ui.horizontal(|ui| {
                                        appearance::field(ui, i18n::t("Автовставка"));
                                        if ui
                                            .checkbox(&mut self.cfg.autopaste, i18n::t("вставлять текст в активное поле"))
                                            .changed()
                                        {
                                            save_config(&self.cfg);
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        appearance::field(ui, i18n::t("Режим записи"));
                                        let mut mode_changed = false;
                                        mode_changed |= ui
                                            .selectable_value(
                                                &mut self.cfg.hotkey_mode,
                                                "toggle".to_string(),
                                                i18n::t("Нажал — старт, ещё раз — стоп"),
                                            )
                                            .changed();
                                        mode_changed |= ui
                                            .selectable_value(
                                                &mut self.cfg.hotkey_mode,
                                                "hold".to_string(),
                                                i18n::t("Удерживать пока говоришь"),
                                            )
                                            .changed();
                                        if mode_changed {
                                            save_config(&self.cfg);
                                            self.restart_pipeline();
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        appearance::field(ui, i18n::t("Горячая клавиша"));
                                        ui.label(egui::RichText::new(&self.cfg.hotkey).monospace());
                                        if ui.button(i18n::t("Изменить")).clicked() {
                                            self.capture = Some(HkCapture::Mic);
                                            self.capture_armed = false;
                                        }
                                        if self.cfg.hotkey == self.cfg.lock_hotkey {
                                            ui.colored_label(
                                                egui::Color32::from_rgb(230, 90, 90),
                                                i18n::t("совпадает с клавишей блокировки"),
                                            );
                                        } else {
                                            ui.weak(i18n::t("нажмите «Изменить» и затем само сочетание"));
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        appearance::field(ui, i18n::t("Копирование"));
                                        ui.weak(i18n::t("Ctrl+C над карточкой записи — копирует весь её текст в буфер (в журнале, в панели связей и в графе)"));
                                    });
                                    ui.horizontal(|ui| {
                                        appearance::field(ui, i18n::t("Микрофон"));
                                        let current = if self.cfg.mic_device.is_empty() {
                                            i18n::t("по умолчанию").to_string()
                                        } else {
                                            self.cfg.mic_device.clone()
                                        };
                                        let mut mic_changed = false;
                                        egui::ComboBox::from_id_salt("mic_sel")
                                            .selected_text(current)
                                            .width(280.0)
                                            .show_ui(ui, |ui| {
                                                if ui
                                                    .selectable_label(
                                                        self.cfg.mic_device.is_empty(),
                                                        i18n::t("по умолчанию"),
                                                    )
                                                    .clicked()
                                                {
                                                    self.cfg.mic_device.clear();
                                                    mic_changed = true;
                                                }
                                                for d in self.mic_list.clone() {
                                                    let sel = self.cfg.mic_device == d;
                                                    if ui.selectable_label(sel, &d).clicked() {
                                                        self.cfg.mic_device = d.clone();
                                                        mic_changed = true;
                                                    }
                                                }
                                            });
                                        if mic_changed {
                                            save_config(&self.cfg);
                                            self.restart_pipeline();
                                        }
                                        if ui.small_button(i18n::t("обновить")).clicked() {
                                            self.mic_list = mic::input_devices();
                                        }
                                    });
                                });
                            }
                            SettingsPage::Telegram => {
                                appearance::card(ui).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.heading(i18n::t("Telegram-бот"));
                                    ui.label(egui::RichText::new(
                                        i18n::t("Telegram необязателен: диктовка с микрофона работает и без него.\nСвой бот нужен, чтобы превращать в текст голосовые сообщения —\nон привязан только к вашей программе, данные идут напрямую.")
                                    ).small().weak());
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add(appearance::primary(i18n::t("Подключить бота — мастер с картинками")))
                                            .on_hover_text(i18n::t("пошаговая инструкция со скриншотами"))
                                            .clicked()
                                        {
                                            self.bot_wizard = Some(0);
                                        }
                                        ui.weak(i18n::t("5 шагов, две минуты"));
                                    });
                                    ui.horizontal(|ui| {
                                        appearance::field(ui, i18n::t("Токен бота"));
                                        let resp = ui.add(
                                            egui::TextEdit::singleline(&mut self.cfg.telegram_token)
                                                .desired_width(340.0)
                                                .password(true),
                                        );
                                        if resp.changed() {
                                            save_config(&self.cfg);
                                        }
                                        if resp.lost_focus() {
                                            self.restart_pipeline();
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        appearance::field(ui, "");
                                        if ui.button(i18n::t("Проверить подключение")).clicked() && self.tg_check.is_none() {
                                            let token = self.cfg.telegram_token.trim().to_string();
                                            let (tx, rx) = channel();
                                            self.tg_check = Some(rx);
                                            self.tg_check_msg = i18n::t("проверяю…").into();
                                            std::thread::spawn(move || {
                                                let res = if token.is_empty() {
                                                    Err(i18n::t("сначала вставьте токен").to_string())
                                                } else {
                                                    telegram::check_token(&token)
                                                };
                                                let _ = tx.send(res);
                                            });
                                        }
                                        if !self.tg_check_msg.is_empty() {
                                            ui.label(&self.tg_check_msg);
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        appearance::field(ui, i18n::t("Владелец"));
                                        if self.cfg.allowed_user_id != 0 {
                                            ui.label(i18n::fmt(i18n::t("привязан, id {}"), &[&(self.cfg.allowed_user_id)]));
                                            if ui.button(i18n::t("Сбросить")).clicked() {
                                                self.cfg.allowed_user_id = 0;
                                                save_config(&self.cfg);
                                                self.restart_pipeline();
                                                self.status = i18n::t("владелец сброшен — напишите боту заново").into();
                                            }
                                        } else {
                                            ui.label(egui::RichText::new(
                                                i18n::t("не привязан — напишите боту любое сообщение, и он запомнит вас")
                                            ).small().weak());
                                        }
                                    });
                                });
                            }
                            SettingsPage::Journal => {
                                appearance::card(ui).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.heading(i18n::t("Граф"));
                                    ui.horizontal(|ui| {
                                        appearance::field(ui, i18n::t("Основная метка"));
                                        let counts = tag_counts(&self.entries);
                                        let cur = if self.cfg.graph_home.is_empty() {
                                            i18n::t("Весь граф").to_string()
                                        } else if self.cfg.graph_home == "fav" {
                                            i18n::t("★ Избранное").to_string()
                                        } else {
                                            self.cfg.graph_home
                                                .strip_prefix("tag:")
                                                .unwrap_or("")
                                                .to_string()
                                        };
                                        let mut home: Option<String> = None;
                                        egui::ComboBox::from_id_salt("graph_home")
                                            .selected_text(cur)
                                            .width(200.0)
                                            .show_ui(ui, |ui| {
                                                if ui
                                                    .selectable_label(
                                                        self.cfg.graph_home.is_empty(),
                                                        i18n::t("Весь граф"),
                                                    )
                                                    .clicked()
                                                {
                                                    home = Some(String::new());
                                                }
                                                if ui
                                                    .selectable_label(
                                                        self.cfg.graph_home == "fav",
                                                        i18n::t("★ Избранное"),
                                                    )
                                                    .clicked()
                                                {
                                                    home = Some("fav".to_string());
                                                }
                                                if !counts.is_empty() {
                                                    ui.separator();
                                                    for (t, _) in counts.iter().take(20) {
                                                        let key = format!("tag:{t}");
                                                        if ui
                                                            .selectable_label(
                                                                self.cfg.graph_home == key,
                                                                t,
                                                            )
                                                            .clicked()
                                                        {
                                                            home = Some(key);
                                                        }
                                                    }
                                                }
                                            });
                                        if let Some(h) = home {
                                            self.cfg.graph_home = h;
                                            save_config(&self.cfg);
                                        }
                                    });
                                    ui.label(egui::RichText::new(
                                        i18n::t("Граф будет открываться сразу в этой области — не придётся переключать каждый раз.")
                                    ).small().weak());
                                });

                                appearance::card(ui).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.heading(i18n::t("Связи между записями"));
                                    ui.horizontal(|ui| {
                                        appearance::field(ui, i18n::t("Автосвязывание"));
                                        let before = self.cfg.link_threshold;
                                        ui.add(
                                            egui::Slider::new(&mut self.cfg.link_threshold, 0.15..=0.60)
                                                .custom_formatter(|v, _| {
                                                    if v < 0.25 { i18n::t("максимум связей").into() }
                                                    else if v < 0.35 { i18n::t("сбалансированно").into() }
                                                    else if v < 0.48 { i18n::t("строго").into() }
                                                    else { i18n::t("минимум связей").into() }
                                                })

                                        );
                                        if (self.cfg.link_threshold - before).abs() > 0.001 {
                                            save_config(&self.cfg);
                                            self.links_dirty = true;
                                        }
                                    });
                                    ui.label(egui::RichText::new(
                                        i18n::t("Насколько похожими должны быть записи, чтобы связаться автоматически.\nРучные связи этой настройкой не затрагиваются и не удаляются никогда.")
                                    ).small().weak());
                                    ui.add_space(8.0);
                                    ui.separator();
                                    // семантическая модель: опциональная докачка для связи синонимов
                                    let sem_before = self.cfg.semantic_links;
                                    ui.horizontal(|ui| {
                                        if ui
                                            .checkbox(&mut self.cfg.semantic_links, i18n::t("Семантические связи"))
                                            .changed()
                                        {
                                            save_config(&self.cfg);
                                        }
                                        match &self.sem_state {
                                            semantic::SemState::Loading(pct) => {
                                                ui.spinner();
                                                let text = match pct {
                                                    Some(p) => i18n::fmt(i18n::t("скачивание модели: {p}%"), &[&p]),
                                                    None => i18n::t("подготовка модели…").to_string(),
                                                };
                                                ui.label(egui::RichText::new(text).small().weak());
                                            }
                                            semantic::SemState::Ready => {
                                                ui.label(egui::RichText::new(i18n::t("модель готова")).small());
                                            }
                                            semantic::SemState::Failed(e) => {
                                                ui.label(egui::RichText::new(i18n::fmt(i18n::t("ошибка: {e}"), &[&e])).small().weak());
                                            }
                                            semantic::SemState::Off => {
                                                if self.cfg.semantic_links {
                                                    ui.label(egui::RichText::new(i18n::t("включится при следующем запуске")).small().weak());
                                                }
                                            }
                                        }
                                    });
                                    if self.cfg.semantic_links && !sem_before {
                                        self.start_semantic(ctx);
                                    }
                                    ui.label(egui::RichText::new(
                                        i18n::t("Нейросетевая модель эмбеддингов связывает записи по смыслу,\nдаже если слова разные (синонимы, перефразирование).\nСкачивается один раз (~250 МБ) и работает полностью локально.")
                                    ).small().weak());
                                });

                                appearance::card(ui).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.heading(i18n::t("Метки"));
                                    let tag_colors = self.cfg.tag_colors.clone();
                                    let counts = tag_counts(&self.entries);
                                    if counts.is_empty() {
                                        ui.label(egui::RichText::new(
                                            i18n::t("Меток пока нет — создавайте их в журнале кнопкой «+ метка» у записи.")
                                        ).small().weak());
                                    } else {
                                        for (t, n) in counts {
                                            ui.horizontal(|ui| {
                                                let c = tag_color(&t, &tag_colors);
                                                ui.add(tag_chip(&t, c, 12.5));
                                                ui.weak(i18n::fmt(i18n::t("— {} {}"), &[&n, &i18n::entries_word(n)]));
                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                    if ui.small_button(i18n::t("Удалить")).clicked() {
                                                        self.tag_delete_confirm = Some(t.clone());
                                                    }
                                                    if ui.small_button(i18n::t("Изменить")).clicked() {
                                                        self.tag_edit_input = t.clone();
                                                        self.tag_edit_color = self.cfg.tag_colors.get(&t).copied().unwrap_or(0);
                                                        self.tag_edit = Some(t.clone());
                                                    }
                                                });
                                            });
                                        }
                                    }
                                });

                                appearance::card(ui).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.heading(i18n::t("Перенос журнала"));
                                    ui.label(egui::RichText::new(
                                        i18n::t("Экспорт сохраняет записи в файл JSON открытым текстом —\nхраните его как личный документ и удаляйте после переноса.")
                                    ).small().weak());
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        if ui.button(i18n::t("Экспорт…")).clicked() {
                                            match export_journal(&self.entries) {
                                                Ok(path) => self.status = i18n::fmt(i18n::t("журнал сохранён: {}"), &[&(path.display())]),
                                                Err(e) if e != "отменено" => self.status = i18n::fmt(i18n::t("экспорт: {e}"), &[&e]),
                                                _ => {}
                                            }
                                        }
                                        if ui.button(i18n::t("Импорт…")).clicked() {
                                            match import_journal(&mut self.entries, &mut self.next_id) {
                                                Ok((added, dupes)) => {
                                                    self.links_dirty |= added > 0;
                                                    self.save_journal_now();
                                                    self.status = i18n::fmt(i18n::t("импорт: добавлено {added}, дублей пропущено {dupes}"), &[&added, &dupes]);
                                                }
                                                Err(e) if e != "отменено" => self.status = i18n::fmt(i18n::t("импорт: {e}"), &[&e]),
                                                _ => {}
                                            }
                                        }
                                        ui.label(egui::RichText::new(
                                            i18n::t("при импорте совпадающие записи не дублируются")
                                        ).small().weak());
                                    });
                                });
                            }
                            SettingsPage::Security => {
                                appearance::card(ui).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.heading(i18n::t("Код доступа"));
                                    if pin_is_set(&self.cfg) {
                                        ui.label(i18n::t("код установлен — журнал зашифрован"));
                                    } else {
                                        ui.label(i18n::t("Код не установлен. Журнал хранится открытым текстом."));
                                    }
                                    ui.horizontal(|ui| {
                                        ui.label(i18n::t("Новый код:"));
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.pin_new1)
                                                .password(true)
                                                .desired_width(120.0),
                                        );
                                        ui.label(i18n::t("ещё раз:"));
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.pin_new2)
                                                .password(true)
                                                .desired_width(120.0),
                                        );
                                        if ui
                                            .button(if pin_is_set(&self.cfg) { i18n::t("Сменить") } else { i18n::t("Установить") })
                                            .clicked()
                                        {
                                            if self.pin_new1.len() < 4 {
                                                self.settings_msg = i18n::t("минимум 4 символа").into();
                                            } else if self.pin_new1 != self.pin_new2 {
                                                self.settings_msg = i18n::t("коды не совпадают").into();
                                            } else {
                                                let salt = crypto::gen_salt();
                                                self.cfg.pin_auth = crypto::hash_pin_auth(&salt, &self.pin_new1);
                                                self.enc_key = Some(crypto::derive_key(&salt, &self.pin_new1));
                                                self.cfg.pin_salt = salt;
                                                save_config(&self.cfg);
                                                self.pin_new1.clear();
                                                self.pin_new2.clear();
                                                self.settings_msg = i18n::t("код обновлён, журнал перешифрован").into();
                                                self.journal_dirty = true;
                                            }
                                        }
                                    });
                                    // снятие защиты — только после подтверждения текущим кодом
                                    if pin_is_set(&self.cfg) {
                                        ui.horizontal(|ui| {
                                            ui.label(i18n::t("Текущий код:"));
                                            ui.add(
                                                egui::TextEdit::singleline(&mut self.pin_remove)
                                                    .password(true)
                                                    .desired_width(120.0),
                                            );
                                            if ui.button(i18n::t("Убрать защиту")).clicked() {
                                                let auth =
                                                    crypto::hash_pin_auth(&self.cfg.pin_salt, &self.pin_remove);
                                                if auth != self.cfg.pin_auth {
                                                    self.settings_msg = i18n::t("неверный код — защита оставлена").into();
                                                } else {
                                                    self.cfg.pin_auth.clear();
                                                    self.cfg.pin_salt.clear();
                                                    self.enc_key = None;
                                                    save_config(&self.cfg);
                                                    self.pin_remove.clear();
                                                    self.journal_dirty = true; // перезапишется открытым
                                                    self.settings_msg =
                                                        i18n::t("защита снята, журнал расшифрован").into();
                                                    log_line(i18n::t("pin снят пользователем"));
                                                }
                                            }
                                        });
                                    }
                                    if pin_is_set(&self.cfg) {
                                        ui.add_space(6.0);
                                        ui.horizontal(|ui| {
                                            appearance::field(ui, i18n::t("Клавиша блокировки"));
                                            ui.label(
                                                egui::RichText::new(&self.cfg.lock_hotkey).monospace(),
                                            );
                                            if ui.button(i18n::t("Изменить")).clicked() {
                                                self.capture = Some(HkCapture::Lock);
                                                self.capture_armed = false;
                                            }
                                            if self.cfg.lock_hotkey == self.cfg.hotkey {
                                                ui.colored_label(
                                                    egui::Color32::from_rgb(230, 90, 90),
                                                    i18n::t("совпадает с клавишей диктовки"),
                                                );
                                            } else {
                                                ui.weak(i18n::t("мгновенно запирает журнал из любого окна"));
                                            }
                                        });
                                    }
                                    if !self.settings_msg.is_empty() {
                                        ui.label(&self.settings_msg);
                                    }
                                });
                            }
                        }
                    });
                });
            self.tag_delete_dialog(ctx);
            self.tag_edit_dialog(ctx);
            return;
        }

        // ---------- журнал ----------
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .inner_margin(20)
                    .fill(ctx.style().visuals.panel_fill),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.heading(i18n::t("Журнал"));
                    ui.label(i18n::fmt(i18n::t("Записей: {}"), &[&(self.entries.len())]));
                    ui.separator();
                    // кнопка диктовки прямо из интерфейса — то же самое, что горячая клавиша
                    let rec_label = if self.recording { i18n::t("■ Стоп") } else { i18n::t("● Записать") };
                    let rec_btn = if self.recording {
                        egui::Button::new(egui::RichText::new(rec_label).color(egui::Color32::WHITE))
                            .fill(egui::Color32::from_rgb(200, 60, 60))
                    } else {
                        egui::Button::new(rec_label)
                    };
                    if ui.add(rec_btn).on_hover_text(i18n::fmt(i18n::t("то же, что клавиша {}"), &[&(self.cfg.hotkey)])).clicked() {
                        let _ = self.ctrl_tx.send(());
                    }
                    ui.separator();
                    if ui.button(i18n::t("Граф")).clicked() {
                        self.open_graph();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if (!self.filter.is_empty() || self.date_filter.is_some())
                            && ui.button(i18n::t("Сбросить")).clicked()
                        {
                            self.filter.clear();
                            self.date_filter = None;
                        }
                        ui.add(
                            egui::TextEdit::singleline(&mut self.filter)
                                .desired_width(160.0)
                                .hint_text(i18n::t("поиск по записям…")),
                        );
                        // фильтр по дате: список дней с количеством заметок
                        let today = chrono::Local::now().date_naive();
                        let yesterday = today.pred_opt().unwrap_or(today);
                        let day_label = |d: chrono::NaiveDate| {
                            if d == today {
                                i18n::t("сегодня").to_string()
                            } else if d == yesterday {
                                i18n::t("вчера").to_string()
                            } else {
                                d.format("%d.%m.%Y").to_string()
                            }
                        };
                        let sel_text = match self.date_filter {
                            None => i18n::t("все даты").to_string(),
                            Some((f, t)) if f == t => day_label(f),
                            Some((f, t)) => format!(
                                "{} – {}",
                                f.format("%d.%m"),
                                t.format("%d.%m")
                            ),
                        };
                        // дни, в которые есть записи — помечаем жирным в календаре
                        let mut dates: Vec<(chrono::NaiveDate, usize)> = Vec::new();
                        for e in &self.entries {
                            if let Some(d) = chrono::DateTime::from_timestamp(e.ts, 0)
                                .map(|t| t.with_timezone(&chrono::Local).date_naive())
                            {
                                if let Some(x) = dates.iter_mut().find(|(dd, _)| *dd == d) {
                                    x.1 += 1;
                                } else {
                                    dates.push((d, 1));
                                }
                            }
                        }
                        let mut picked_day: Option<chrono::NaiveDate> = None;
                        let mut clear_dates = false;
                        let mut month = self.cal_month.unwrap_or_else(|| {
                            self.date_filter
                                .map(|(f, _)| f)
                                .unwrap_or_else(|| chrono::Local::now().date_naive())
                        });
                        use chrono::Datelike;
                        month = month.with_day(1).unwrap_or(month);

                        let cal_btn = ui.add(egui::Button::new(sel_text).min_size(egui::vec2(150.0, 22.0)));
                        let cal_id = ui.id().with("date_cal_popup");
                        if cal_btn.clicked() {
                            ui.memory_mut(|mem| mem.toggle_popup(cal_id));
                        }
                        egui::popup::popup_below_widget(
                            ui,
                            cal_id,
                            &cal_btn,
                            egui::popup::PopupCloseBehavior::CloseOnClickOutside,
                            |ui| {
                                ui.set_width(238.0);
                                // навигация по месяцам
                                ui.horizontal(|ui| {
                                    if ui.small_button("‹").clicked() {
                                        month = month.checked_sub_months(chrono::Months::new(1)).unwrap_or(month);
                                    }
                                    let cap = format!("{} {}", month_name(month.month()), month.year());
                                    ui.with_layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                                        ui.label(egui::RichText::new(cap).strong());
                                    });
                                    if ui.small_button("›").clicked() {
                                        month = month.checked_add_months(chrono::Months::new(1)).unwrap_or(month);
                                    }
                                });
                                ui.add_space(2.0);
                                // дни недели
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    for wd in weekdays_short() {
                                        ui.add_sized([32.0, 16.0], egui::Label::new(egui::RichText::new(wd).size(11.0).weak()));
                                    }
                                });
                                // сетка дней
                                let first_wd = month.weekday().num_days_from_monday();
                                let next = month.checked_add_months(chrono::Months::new(1)).unwrap_or(month);
                                let dim = (next - month).num_days() as u32;
                                let total = first_wd + dim;
                                let rows = (total + 6) / 7;
                                let today = chrono::Local::now().date_naive();
                                for row in 0..rows {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 2.0;
                                        for col in 0..7 {
                                            let idx = row * 7 + col;
                                            if idx < first_wd || idx >= first_wd + dim {
                                                ui.add_sized([32.0, 24.0], egui::Label::new(""));
                                                continue;
                                            }
                                            let day = month + chrono::Duration::days((idx - first_wd) as i64);
                                            let in_range = self.date_filter
                                                .map(|(f, t)| day >= f && day <= t)
                                                .unwrap_or(false);
                                            let has_entries = dates.iter().any(|(d, _)| *d == day);
                                            let mut txt = egui::RichText::new(format!("{}", day.day())).size(12.5);
                                            if has_entries {
                                                txt = txt.strong();
                                            } else {
                                                txt = txt.weak();
                                            }
                                            if day == today {
                                                txt = txt.color(ui.visuals().hyperlink_color);
                                            }
                                            let cell = ui.add_sized(
                                                [32.0, 24.0],
                                                egui::SelectableLabel::new(in_range, txt),
                                            );
                                            if cell.clicked() {
                                                picked_day = Some(day);
                                            }
                                        }
                                    });
                                }
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    if ui.small_button(i18n::t("все даты")).clicked() {
                                        clear_dates = true;
                                    }
                                });
                                ui.label(
                                    egui::RichText::new(i18n::t("первый клик — день, второй — конец диапазона"))
                                        .size(10.5)
                                        .weak(),
                                );
                            },
                        );
                        if clear_dates {
                            self.date_filter = None;
                            ui.memory_mut(|mem| mem.close_popup());
                        }
                        if let Some(day) = picked_day {
                            // первый клик — одиночный день; второй клик при одиночном дне расширяет до диапазона
                            self.date_filter = match self.date_filter {
                                Some((f, t)) if f == t => {
                                    if day == f {
                                        Some((f, f))
                                    } else if day > f {
                                        Some((f, day))
                                    } else {
                                        Some((day, f))
                                    }
                                }
                                _ => Some((day, day)),
                            };
                            self.cal_month = Some(day.with_day(1).unwrap_or(day));
                        }
                        if Some(month) != self.cal_month {
                            self.cal_month = Some(month);
                        }
                    });
                });
                ui.separator();

                if self.entries.is_empty() {
                    ui.add_space(60.0);
                    ui.vertical_centered(|ui| {
                        ui.heading(i18n::t("Здесь появятся расшифровки"));
                        if self.bot_running {
                            ui.label(i18n::fmt(i18n::t("Отправьте голосовое боту или нажмите {} для записи."), &[&(self.cfg.hotkey)]));
                        } else {
                            ui.label(i18n::fmt(i18n::t("Диктуйте с микрофона клавишей {} — прямо сейчас,\nили подключите Telegram-бота в настройках для голосовых сообщений."), &[&(self.cfg.hotkey)]));
                            ui.add_space(8.0);
                            if ui.button(i18n::t("Открыть настройки")).clicked() {
                                self.show_settings = true;
                            }
                        }
                    });
                    return;
                }
                let filter = self.filter.trim().to_lowercase();
                let today = chrono::Local::now().date_naive();
                let mut copy_req: Option<String> = None;
                let mut edit_done = false;
                let mut preview = None;
                let mut confirm_id: Option<u64> = None;
                let mut shown = 0usize;
                let mut last_day: Option<chrono::NaiveDate> = None;

                // ряд фильтров по меткам
                {
                    let counts = tag_counts(&self.entries);
                    let fav_n = self.entries.iter().filter(|e| e.fav).count();
                    let active = self.tag_filter.clone();
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6., 4.);
                        let mut chip = |ui: &mut egui::Ui, f: TagFilter, n: Option<usize>| {
                            let mut text = f.label();
                            if let Some(n) = n {
                                text = format!("{text} {n}");
                            }
                            let on = active == f;
                            let mut btn = if let TagFilter::Tag(t) = &f {
                                // метки всегда залиты своим цветом; активная — с контрастной обводкой
                                tag_chip(text, tag_color(t, &self.cfg.tag_colors), 13.5).corner_radius(10)
                            } else {
                                let mut rt = egui::RichText::new(text).size(13.5);
                                if on {
                                    rt = rt.color(egui::Color32::WHITE);
                                }
                                let mut b = egui::Button::new(rt).corner_radius(10);
                                if on {
                                    b = b.fill(egui::Color32::from_rgb(0, 112, 98));
                                }
                                b
                            };
                            if on {
                                btn = btn.stroke(egui::Stroke::new(1.8, ui.visuals().text_color()));
                            }
                            if ui.add(btn).clicked() {
                                self.tag_filter =
                                    if on { TagFilter::All } else { f };
                            }
                        };
                        chip(ui, TagFilter::All, None);
                        chip(ui, TagFilter::Fav, Some(fav_n));
                        for (t, n) in counts.iter().take(10) {
                            chip(ui, TagFilter::Tag(t.clone()), Some(*n));
                        }
                    });
                    ui.add_space(4.0);
                }

                let links: Vec<(u64, u64, f32)> = self
                    .merged_links
                    .iter()
                    .map(|&(a, b, sc, _)| (a, b, sc))
                    .collect();
                let summaries: std::collections::HashMap<_, _> = self
                    .entries
                    .iter()
                    .map(|e| {
                        let t = chrono::DateTime::from_timestamp(e.ts, 0)
                            .map(|d| d.with_timezone(&chrono::Local).format("%d.%m %H:%M").to_string())
                            .unwrap_or_default();
                        let mut chars = e.text.trim().chars();
                        let mut title: String = chars.by_ref().take(22).collect();
                        if chars.next().is_some() { title.push('…'); }
                        (e.id, (t, title.split_whitespace().collect::<Vec<_>>().join(" ")))
                    })
                    .collect();
                let scroll_target = self.scroll_to;
                let mut jump_to: Option<u64> = None;
                let mut panel_open: Option<(u64, Option<u64>)> = None;
                let mut scrolled = false;
                let tag_filter = self.tag_filter.clone();
                let all_tags: Vec<String> =
                    tag_counts(&self.entries).into_iter().map(|(t, _)| t).collect();
                let quick_tags = recent_tags(&self.entries, 3);
                let tag_colors = self.cfg.tag_colors.clone();
                let now_ts = chrono::Local::now().timestamp();
                let mut create_open: Option<u64> = None;
                let mut fav_toggles: Vec<u64> = Vec::new();
                let mut tag_adds: Vec<(u64, String)> = Vec::new();
                let mut tag_removes: Vec<(u64, String)> = Vec::new();
                let mut tag_filter_jump: Option<TagFilter> = None;
                let mut read_open: Option<u64> = None;
                let reading_active = self.reading_entry.is_some();
                let date_f = self.date_filter;

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for e in &mut self.entries {
                            if !filter.is_empty() && !e.text.to_lowercase().contains(&filter) {
                                continue;
                            }
                            if !tag_filter.matches(e) {
                                continue;
                            }
                            let dt_local = chrono::DateTime::from_timestamp(e.ts, 0)
                                .map(|t| t.with_timezone(&chrono::Local));
                            let day = dt_local.map(|d| d.date_naive());
                            if let Some((df, dt)) = date_f {
                                let in_range = day.map(|d| d >= df && d <= dt).unwrap_or(false);
                                if !in_range {
                                    continue;
                                }
                            }
                            shown += 1;
                            if day != last_day {
                                last_day = day;
                                let label = match day {
                                    Some(d) if d == today => i18n::t("Сегодня").to_string(),
                                    Some(d) if d == today.pred_opt().unwrap_or(today) => {
                                        i18n::t("Вчера").to_string()
                                    }
                                    Some(d) => d.format("%d.%m.%Y").to_string(),
                                    None => "?".into(),
                                };
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(label)
                                        .strong()
                                        .size(17.0)
                                        .color(ui.visuals().hyperlink_color),
                                );
                            }
                            let time = dt_local
                                .map(|d| d.format("%H:%M").to_string())
                                .unwrap_or_else(|| "?".into());

                            ui.push_id(e.id, |ui| {
                                // вертикальные полосы рядов с кнопками/ссылками: клик по карточке
                                // открывает чтение, но клики по ним не должны срабатывать
                                let mut rows_y: Vec<(f32, f32)> = Vec::new();
                                let card_frame = appearance::card(ui).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    let hr = ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(&time).strong());
                                        ui.label(if e.from == "🎙 микрофон" {
                                            i18n::t("Микрофон")
                                        } else {
                                            "Telegram"
                                        });
                                        ui.label(i18n::fmt(i18n::t("{} с"), &[&(e.duration)]));
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let (star, col) = if e.fav {
                                                    ("★", egui::Color32::from_rgb(230, 175, 45))
                                                } else {
                                                    ("☆", ui.visuals().weak_text_color())
                                                };
                                                // звезда без рамки в покое, но с реакцией на наведение:
                                                // мягкий фон и более яркий значок
                                                let (star_rect, star_resp) = ui.allocate_exact_size(
                                                    egui::vec2(26.0, 24.0),
                                                    egui::Sense::click(),
                                                );
                                                let star_hov = star_resp.hovered();
                                                if star_hov {
                                                    ui.painter().rect_filled(
                                                        star_rect,
                                                        6.0,
                                                        ui.visuals().widgets.hovered.bg_fill,
                                                    );
                                                }
                                                let star_col = if star_hov {
                                                    if e.fav {
                                                        egui::Color32::from_rgb(240, 200, 90)
                                                    } else {
                                                        ui.visuals().strong_text_color()
                                                    }
                                                } else {
                                                    col
                                                };
                                                ui.painter().text(
                                                    star_rect.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    star,
                                                    egui::FontId::proportional(17.0),
                                                    star_col,
                                                );
                                                let star_clicked = star_resp.clicked();
                                                star_resp.on_hover_text(i18n::t("избранное"));
                                                if star_clicked {
                                                    fav_toggles.push(e.id);
                                                }
                                                // метка записи — в правом верхнем углу перед звездой;
                                                // без метки здесь же кнопка «+ метка» той же высоты
                                                if !e.editing {
                                                    if let Some(tag) = e.tags.first() {
                                                        let c = tag_color(tag, &tag_colors);
                                                        if ui
                                                            .add(tag_chip(tag.clone(), c, 12.5))
                                                            .on_hover_text(i18n::t("изменить метку"))
                                                            .clicked()
                                                        {
                                                            create_open = Some(e.id);
                                                        }
                                                    } else {
                                                        let plus = ui.add(
                                                            egui::Button::new(
                                                                egui::RichText::new(i18n::t("+ метка")).size(12.5).weak(),
                                                            )
                                                            .corner_radius(9),
                                                        );
                                                        if plus.clicked() {
                                                            create_open = Some(e.id);
                                                        }
                                                    }
                                                }
                                            },
                                        );
                                    });
                                    rows_y.push((hr.response.rect.top() - 2., hr.response.rect.bottom() + 2.));
                                    if e.editing {
                                        ui.add(
                                            egui::TextEdit::multiline(&mut e.text)
                                                .desired_width(f32::INFINITY)
                                                .desired_rows(3),
                                        );
                                    } else {
                                        // карточка — всегда не больше трёх строк с многоточием;
                                        // полный текст открывается кликом по карточке
                                        let shown_text = truncate_lines(ui, &e.text, 18., ui.available_width(), 3);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(shown_text).size(18.),
                                            )
                                            .wrap()
                                            .selectable(false),
                                        );
                                    }
                                    let mut related = linker::links_of(&links, e.id);
                                    related.retain(|(id, _)| summaries.contains_key(id));
                                    if !related.is_empty() && !e.editing {
                                        let lr = ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing = egui::vec2(12., 3.);
                                            ui.spacing_mut().interact_size.y = 20.;
                                            ui.weak(i18n::fmt(i18n::t("Связи · {}"), &[&(related.len())]));
                                            for &(other, score) in related.iter().take(2) {
                                                let (date, title) = &summaries[&other];
                                                let label = if title.is_empty() { date } else { title };
                                                let link = ui.link(egui::RichText::new(label).size(14.));
                                                if link.clicked() { panel_open = Some((e.id, Some(other))); }
                                                if link.hovered() { preview = Some((other, score)); set_hover_entry(other); }
                                            }
                                            if related.len() > 2 {
                                                if ui.link(i18n::fmt(i18n::t("Ещё {}"), &[&(related.len() - 2)])).clicked() {
                                                    panel_open = Some((e.id, None));
                                                }
                                            }
                                        });
                                        rows_y.push((lr.response.rect.top() - 2., lr.response.rect.bottom() + 2.));
                                    }
                                    ui.add_space(2.);
                                    let br = ui.horizontal(|ui| {
                                        let action = |label| egui::Button::new(label).min_size(egui::vec2(96., 32.)).corner_radius(6);
                                        if ui.add(action(i18n::t("Читать"))).clicked() {
                                            read_open = Some(e.id);
                                        }
                                        if ui.add(action(i18n::t("Копировать"))).clicked() {
                                            copy_req = Some(e.text.clone());
                                        }
                                        let edit_label = if e.editing {
                                            i18n::t("Готово")
                                        } else {
                                            i18n::t("Изменить")
                                        };
                                        if ui.add(action(edit_label)).clicked() {
                                            e.editing = !e.editing;
                                            if !e.editing {
                                                edit_done = true;
                                            }
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui.add(egui::Button::new(egui::RichText::new(i18n::t("Удалить")))
                                                    .min_size(egui::vec2(96., 32.)).corner_radius(6)).clicked() {
                                                    confirm_id = Some(e.id);
                                                }
                                            },
                                        );
                                    });
                                    rows_y.push((br.response.rect.top() - 2., br.response.rect.bottom() + 2.));
                                });
                                let card_rect = card_frame.response.rect;
                                if ui.rect_contains_pointer(card_rect) {
                                    set_hover_entry(e.id);
                                    // подсветка карточки под курсором: лёгкий фон + контур акцентом
                                    let acc = ui.visuals().hyperlink_color;
                                    // только тонкий контур: заливка даже с малой альфой на тёмной
                                    // теме даёт заметный зелёный перелив и спорит с карточкой
                                    ui.painter().rect_stroke(
                                        card_rect,
                                        12.0,
                                        egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(acc.r(), acc.g(), acc.b(), 110)),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                // клик по карточке (вне рядов с кнопками и ссылками) — чтение целиком;
                                // когда модалка уже открыта, пропускаем: геометрический детект
                                // иначе пробивает сквозь неё и открывает карточку под ней
                                if !e.editing && !reading_active {
                                    let click_pos = ui.input(|i| {
                                        // latest_pos, а не interact_pos: клик по неинтерактивному
                                        // тексту тоже должен открывать чтение
                                        if i.pointer.primary_clicked() { i.pointer.latest_pos() } else { None }
                                    });
                                    if let Some(pos) = click_pos {
                                        let in_row = rows_y.iter().any(|&(t, b)| pos.y >= t && pos.y <= b);
                                        // клик, попавший во всплывающий слой (календарь, меню),
                                        // не должен пробивать сквозь него до карточки под ним
                                        let covered = ui.ctx().layer_id_at(pos)
                                            .map(|top| top != ui.layer_id())
                                            .unwrap_or(false);
                                        if card_rect.contains(pos) && !in_row && !covered {
                                            read_open = Some(e.id);
                                        }
                                    }
                                }
                                if scroll_target == Some(e.id) {
                                    ui.scroll_to_cursor(Some(egui::Align::Center));
                                    scrolled = true;
                                }
                            });
                            ui.add_space(2.0);
                        }
                        if shown == 0 && (!filter.is_empty() || tag_filter != TagFilter::All || date_f.is_some()) {
                            ui.add_space(30.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    egui::RichText::new(i18n::t("ничего не найдено"))
                                    .color(egui::Color32::GRAY),
                                );
                            });
                        }
                    });

                if scrolled {
                    self.scroll_to = None;
                }
                if let Some(target) = jump_to {
                    self.scroll_to = Some(target);
                    self.filter.clear();
                }
                if let Some(id) = read_open {
                    self.reading_entry = Some(id);
                    self.reading_just_opened = true;
                }
                if let Some((root, drill)) = panel_open {
                    self.link_panel = Some(LinkPanel {
                        root,
                        history: drill.into_iter().collect(),
                        search: String::new(),
                    });
                }
                if let Some(text) = copy_req {
                    let _ = paste::copy_only(&text);
                    self.paste_log = i18n::t("скопировано в буфер").into();
                    self.paste_at = ui.ctx().input(|i| i.time);
                    self.prev_paste = self.paste_log.clone();
                }
                if edit_done {
                    self.links_dirty = true;
                    ctx.request_repaint();
                    self.journal_dirty = true;
                }
                let mut tags_changed = false;
                for id in fav_toggles {
                    if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
                        e.fav = !e.fav;
                        tags_changed = true;
                    }
                }
                for (id, t) in tag_adds {
                    if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
                        if !e.tags.contains(&t) {
                            e.tags.push(t);
                            tags_changed = true;
                        }
                    }
                }
                for (id, t) in tag_removes {
                    if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
                        e.tags.retain(|x| x != &t);
                        tags_changed = true;
                    }
                }
                if tags_changed {
                    self.journal_dirty = true;
                    ctx.request_repaint();
                }
                if let Some(id) = create_open {
                    self.tag_input_for = Some(id);
                    self.tag_input.clear();
                    self.tag_focus_pending = true;
                }
                if let Some(f) = tag_filter_jump {
                    self.tag_filter = f;
                }
                // мгновенное превью связанной записи — без задержки, как в графе
                if let Some((id, score)) = preview {
                    if let Some(note) = self.entries.iter().find(|e| e.id == id) {
                        if let Some(ptr) = ui.input(|i| i.pointer.latest_pos()) {
                            let head = format!("{}  ·  {:.0}%", summaries[&id].0, score * 100.);
                            let mut chars = note.text.chars();
                            let mut text: String = chars.by_ref().take(600).collect();
                            if chars.next().is_some() { text.push('…'); }
                            egui::Area::new("link_hover_tip".into())
                                .order(egui::Order::Foreground)
                                .fixed_pos(ptr + egui::vec2(14.0, 14.0))
                                .interactable(false)
                                .show(ui.ctx(), |ui| {
                                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                                        ui.set_max_width(440.);
                                        ui.weak(head);
                                        ui.add(egui::Label::new(egui::RichText::new(text).size(17.)).wrap());
                                    });
                                });
                        }
                    }
                }
                if confirm_id.is_some() { self.confirm_delete = confirm_id; }
            });
        self.read_modal(ctx);
        self.delete_dialog(ctx);
        self.tag_dialog(ctx);
        self.tag_delete_dialog(ctx);
        self.tag_edit_dialog(ctx);
        self.link_panel_ui(ctx);
    }
}

fn cli_test(path: &str) -> i32 {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("read: {e}");
            return 1;
        }
    };
    let pcm = match audio::decode_to_16k(&bytes) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("decode: {e}");
            return 1;
        }
    };
    eprintln!(
        "decoded {} samples ({:.1}s)",
        pcm.len(),
        pcm.len() as f32 / 16000.0
    );
    let engine = match AsrEngine::load(None) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("model: {e}");
            return 1;
        }
    };
    let t0 = std::time::Instant::now();
    match engine.transcribe(&pcm, "ru", &[]) {
        Ok(text) => {
            eprintln!("time: {:.2}s", t0.elapsed().as_secs_f32());
            println!("{text}");
            0
        }
        Err(e) => {
            eprintln!("asr: {e}");
            1
        }
    }
}

fn cli_test_bot() -> i32 {
    let cfg = load_config();
    if cfg.telegram_token.trim().is_empty() {
        eprintln!("токен пуст в конфиге");
        return 1;
    }
    let mut bot = telegram::TelegramBot::new(&cfg.telegram_token);
    eprintln!("delete_webhook…");
    bot.delete_webhook();
    eprintln!("poll (до 30 сек ожидания)…");
    let t0 = std::time::Instant::now();
    match bot.poll() {
        Ok(updates) => {
            eprintln!(
                "OK за {:.1}s: {} обновлений",
                t0.elapsed().as_secs_f32(),
                updates.len()
            );
            0
        }
        Err(e) => {
            eprintln!("ОШИБКА за {:.1}s: {e}", t0.elapsed().as_secs_f32());
            1
        }
    }
}

/// Единственный экземпляр: именованный мьютекс.
#[cfg(windows)]
fn single_instance_guard() -> bool {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::Threading::CreateMutexExW;
    let name: Vec<u16> = "Local\\ReshVoiceSingleInstance"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let h = unsafe { CreateMutexExW(std::ptr::null(), name.as_ptr(), 0, 0) };
    if h.is_null() {
        return true; // не смогли проверить — не блокируем
    }
    // ERROR_ALREADY_EXISTS = 183
    unsafe { GetLastError() != 183 }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    // CLI-режимы: цепляемся к родительской консоли (при windows subsystem её нет)
    let is_cli = args.len() >= 2 && (args[1] == "--test" || args[1] == "--test-bot");
    if is_cli {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Console::AttachConsole;
            AttachConsole(0xFFFFFFFF); // ATTACH_PARENT_PROCESS
        }
    }
    if args.len() >= 3 && args[1] == "--test" {
        std::process::exit(cli_test(&args[2]));
    }
    if args.len() >= 2 && args[1] == "--test-bot" {
        std::process::exit(cli_test_bot());
    }
    // язык интерфейса — до первой видимой строки
    i18n::apply(&load_config().ui_language);
    if !single_instance_guard() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION};
        let text: Vec<u16> = i18n::t("Resh Voice уже запущен — ищите иконку в трее.")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let title: Vec<u16> = "Resh Voice"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_ICONINFORMATION,
            );
        }
        std::process::exit(0);
    }
    // паники в фоновых потоках иначе умирают молча — пишем в лог
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log_line(&format!("PANIC: {info}"));
        default_hook(info);
    }));
    log_line(i18n::t("запуск приложения"));
    let icon_data = image::load_from_memory(include_bytes!("../assets/icon64.png"))
        .ok()
        .map(|im| {
            let rgba = im.to_rgba8();
            egui::IconData {
                rgba: rgba.as_raw().clone(),
                width: rgba.width(),
                height: rgba.height(),
            }
        });
    let mut vp = egui::ViewportBuilder::default()
        .with_title(i18n::t("Resh Voice — голосовой ввод"))
        .with_min_inner_size([740.0, 500.0])
        .with_inner_size([920.0, 720.0]);
    if let Some(ic) = icon_data {
        vp = vp.with_icon(std::sync::Arc::new(ic));
    }
    let options = eframe::NativeOptions {
        viewport: vp,
        ..Default::default()
    };
    eframe::run_native("resh-voice", options, Box::new(|cc| {
        Ok(Box::new(App::new(cc)))
    }))
}
