//! Проверка и установка обновлений приложения.
//!
//! На сервере лежит version.json вида {"version":"0.3.0","notes":"...","url":".../resh-voice.exe"}
//! и сам exe. Клиент сравнивает версии, скачивает новый exe рядом с собой как
//! resh-voice.update.exe, а при перезапуске подменяет себя через bat-скрипт:
//! bat ждёт завершения процесса, переносит файл поверх и запускает новую версию.

use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::Sender;

pub const VERSION_URL: &str = "https://resh-team.ru/uploads/resh-voice/version.json";

pub enum UpdMsg {
    UpToDate,
    /// есть новая версия: номер, список изменений, адрес exe
    Available { version: String, notes: String, url: String },
    /// скачивание, процент 0..100
    Progress(u32),
    /// файл скачан и готов — можно ставить перезапуском
    Ready,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum UpdState {
    Unknown,
    Checking,
    UpToDate,
    Available { version: String, notes: String, url: String },
    Downloading(Option<u32>),
    Ready,
    Failed(String),
}

fn agent() -> Result<ureq::Agent, String> {
    let connector = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
    Ok(ureq::AgentBuilder::new()
        .timeout_read(std::time::Duration::from_secs(30))
        .timeout_connect(std::time::Duration::from_secs(10))
        .tls_connector(std::sync::Arc::new(connector))
        .build())
}

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn staged_path() -> PathBuf {
    exe_dir().join("resh-voice.update.exe")
}

/// Разобрать "0.3.1" в кортеж для сравнения.
fn parse_version(s: &str) -> (u32, u32, u32) {
    let mut parts = s.trim().trim_start_matches('v').split('.');
    let num = |p: Option<&str>| p.and_then(|x| x.trim().parse().ok()).unwrap_or(0);
    (num(parts.next()), num(parts.next()), num(parts.next()))
}

pub fn is_newer(remote: &str, local: &str) -> bool {
    parse_version(remote) > parse_version(local)
}

/// Фоновая проверка: шлёт UpToDate / Available / Failed.
pub fn spawn_check(tx: Sender<UpdMsg>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let msg = match check_blocking() {
            Ok(Some((version, notes, url))) => UpdMsg::Available { version, notes, url },
            Ok(None) => UpdMsg::UpToDate,
            Err(e) => UpdMsg::Failed(e),
        };
        let _ = tx.send(msg);
        ctx.request_repaint();
    });
}

fn check_blocking() -> Result<Option<(String, String, String)>, String> {
    let resp = agent()?.get(VERSION_URL).call().map_err(|e| crate::i18n::fmt(crate::i18n::t("нет связи: {e}"), &[&e]))?;
    let text = resp.into_string().map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| crate::i18n::fmt(crate::i18n::t("плохой ответ: {e}"), &[&e]))?;
    let version = v["version"].as_str().unwrap_or("").to_string();
    if version.is_empty() {
        return Err(crate::i18n::t("в ответе нет версии").into());
    }
    if !is_newer(&version, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let notes = v["notes"].as_str().unwrap_or("").to_string();
    let url = v["url"]
        .as_str()
        .unwrap_or("https://resh-team.ru/uploads/resh-voice/resh-voice.exe")
        .to_string();
    Ok(Some((version, notes, url)))
}

/// Фоновое скачивание нового exe с прогрессом; в конце шлёт Ready.
pub fn spawn_download(url: String, tx: Sender<UpdMsg>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let msg = match download_blocking(&url, &tx) {
            Ok(()) => UpdMsg::Ready,
            Err(e) => UpdMsg::Failed(e),
        };
        ctx.request_repaint();
        let _ = tx.send(msg);
        ctx.request_repaint();
    });
}

fn download_blocking(url: &str, tx: &Sender<UpdMsg>) -> Result<(), String> {
    let resp = agent()?.get(url).call().map_err(|e| format!("{e}"))?;
    let total: u64 = resp
        .header("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let staged = staged_path();
    let part = staged.with_extension("part");
    let mut reader = resp.into_reader();
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 65536];
    let mut done: u64 = 0;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        use std::io::Write;
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if total > 0 {
            let _ = tx.send(UpdMsg::Progress((done * 100 / total) as u32));
        }
    }
    drop(file);
    if done < 100_000 {
        let _ = std::fs::remove_file(&part);
        return Err(crate::i18n::t("файл слишком маленький — загрузка оборвалась").into());
    }
    std::fs::rename(&part, &staged).map_err(|e| e.to_string())?;
    Ok(())
}

/// Подменить себя скачанной версией и перезапуститься. Не возвращается при успехе.
pub fn install_and_restart() -> Result<(), String> {
    let staged = staged_path();
    if !staged.exists() {
        return Err(crate::i18n::t("обновление не скачано").into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let pid = std::process::id();
    let bat = std::env::temp_dir().join("resh-voice-update.bat");
    let script = format!(
        "@echo off\r\n\
         :wait\r\n\
         tasklist /FI \"PID eq {pid}\" | findstr \"{pid}\" >nul && (timeout /t 1 /nobreak >nul & goto wait)\r\n\
         move /y \"{staged}\" \"{exe}\" >nul\r\n\
         start \"\" \"{exe}\"\r\n\
         del \"%~f0\"\r\n",
        pid = pid,
        staged = staged.display(),
        exe = exe.display(),
    );
    std::fs::write(&bat, script).map_err(|e| e.to_string())?;
    // CREATE_NO_WINDOW — батник ждёт и подменяет exe незаметно, без мелькания консоли
    use std::os::windows::process::CommandExt;
    std::process::Command::new("cmd")
        .args(["/c", &bat.display().to_string()])
        .creation_flags(0x08000000)
        .spawn()
        .map_err(|e| e.to_string())?;
    std::process::exit(0);
}
