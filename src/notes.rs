//! Экспорт заметок Илону: markdown-файлы в workspace/notes + задача на разбор через веб-API агента.

use std::path::{Path, PathBuf};

pub struct NoteExport {
    pub note_names: Vec<String>,
    pub task_created: bool,
    pub message: String,
}

fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '.' { c } else { '_' })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.').trim_start();
    trimmed.chars().take(80).collect()
}

/// Пишет одну заметку в workspace/notes. Возвращает имя заметки (без .md).
pub fn write_note(workspace: &Path, title: &str, body: &str) -> Result<String, String> {
    let root = workspace.join("notes");
    std::fs::create_dir_all(&root).map_err(|e| format!("mkdir: {e}"))?;
    let name = safe_name(title);
    if name.is_empty() {
        return Err(crate::i18n::t("пустое имя").into());
    }
    let path: PathBuf = root.join(format!("{name}.md"));
    std::fs::write(&path, body).map_err(|e| format!("write: {e}"))?;
    Ok(name)
}

/// Спросить у агента, жив ли веб-API, и создать задачу на разбор заметок.
pub fn create_digest_task(notes: &[String], when_info: &str) -> Result<String, String> {
    let list = notes.iter().map(|n| format!("- [[{n}]]")).collect::<Vec<_>>().join("\n");
    let task = crate::i18n::fmt(crate::i18n::t("Пользователь отправил тебе пачку голосовых заметок на разбор ({when_info}).\n\
         Прочитай каждую из этих заметок:\n{list}\n\n\
         Что нужно сделать:\n\
         1. Обработай заметки по очереди: выдели задачи, идеи, факты и напоминания.\n\
         2. Свяжи их с уже существующими записями в базе заметок (ищи пересечения по темам, людям, проектам), проставь wiki-ссылки.\n\
         3. Если встретишь конкретные поручения тебе — выполни их или запланируй через планировщик.\n\
         4. В конце пришли краткий отчёт: что куда записал, какие связи нашёл, какие действия предпринял."), &[&when_info, &list]);
    let resp = ureq::post("http://127.0.0.1:8090/api/tasks")
        .send_json(ureq::json!({
            "mode": "once",
            "kind": "agent",
            "task": task,
            "delay_seconds": 1,
        }))
        .map_err(|e| crate::i18n::fmt(crate::i18n::t("агент недоступен: {e}"), &[&e]))?;
    let text = resp.into_string().map_err(|e| format!("read: {e}"))?;
    if text.contains("\"ok\":true") || text.contains("\"ok\": true") {
        Ok(crate::i18n::t("задача создана — Илон разберёт заметки и свяжет с другими записями").into())
    } else {
        Err(crate::i18n::fmt(crate::i18n::t("ответ агента: {}"), &[&(text.chars().take(150).collect::<String>())]))
    }
}
