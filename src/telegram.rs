//! Telegram Bot API long polling: receive voice messages, download audio bytes.

use serde::Deserialize;
use std::time::Duration;

#[derive(Debug, Deserialize)]
struct TgResponse<T> {
    ok: bool,
    #[serde(default)]
    description: String,
    result: Option<T>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct TgUser {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub first_name: String,
    #[serde(default)]
    pub username: String,
}

#[derive(Debug, Deserialize)]
pub struct TgVoice {
    pub file_id: String,
    #[serde(default)]
    pub duration: u32,
}

#[derive(Debug, Deserialize, Clone)]
pub struct TgChat {
    pub id: i64,
}

#[derive(Debug, Deserialize)]
pub struct TgMessage {
    pub message_id: i64,
    #[serde(default)]
    pub voice: Option<TgVoice>,
    #[serde(default)]
    pub audio: Option<TgVoice>,
    #[serde(default)]
    pub from: Option<TgUser>,
    #[serde(default)]
    pub chat: Option<TgChat>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub date: i64,
}

#[derive(Debug, Deserialize)]
pub struct TgCallbackQuery {
    pub id: String,
    #[serde(default)]
    pub data: Option<String>,
    #[serde(default)]
    pub message: Option<TgMessage>,
}

#[derive(Debug, Deserialize)]
pub struct TgUpdate {
    pub update_id: i64,
    #[serde(default)]
    pub message: Option<TgMessage>,
    #[serde(default)]
    pub callback_query: Option<TgCallbackQuery>,
}

#[derive(Debug, Deserialize)]
struct TgFile {
    file_path: Option<String>,
}

pub struct TelegramBot {
    token: String,
    agent: ureq::Agent,
    offset: i64,
}

pub enum BotEvent {
    Voice { bytes: Vec<u8>, duration: u32, ts: i64, from: String, chat_id: i64, user_id: i64 },
    Text { text: String, ts: i64 },
    /// инлайн-кнопка «в заметки Илону» нажата
    Callback { cb_id: String, note_id: u64 },
    Error(String),
    Connected,
}

impl TelegramBot {
    pub fn new(token: &str) -> Self {
        // ureq никогда не подхватывает native-tls автоматически — коннектор надо передать явно.
        // native-tls на Windows использует schannel и не требует C-компилятора (в отличие от ring/rustls).
        let connector = native_tls::TlsConnector::new().expect("schannel TLS init");
        let agent = ureq::AgentBuilder::new()
            .timeout_read(Duration::from_secs(40))
            .timeout_connect(Duration::from_secs(10))
            .tls_connector(std::sync::Arc::new(connector))
            .build();
        TelegramBot { token: token.to_string(), agent, offset: 0 }
    }

    fn api(&self, method: &str) -> String {
        format!("https://api.telegram.org/bot{}/{}", self.token, method)
    }

    pub fn delete_webhook(&self) {
        let _ = self.agent.post(&self.api("deleteWebhook")).call();
    }

    /// One long-poll round; returns parsed updates. Timeout errors yield an empty vec.
    pub fn poll(&mut self) -> Result<Vec<TgUpdate>, String> {
        let url = format!("https://api.telegram.org/bot{}/getUpdates?offset={}&timeout=30&allowed_updates=%5B%22message%22%2C%22callback_query%22%5D", self.token, self.offset);
        let resp = match self.agent.get(&url).call() {
            Ok(r) => r,
            Err(ureq::Error::Transport(t)) => {
                // long poll timeouts are normal network noise; retry silently
                if t.kind() == ureq::ErrorKind::Io {
                    return Ok(vec![]);
                }
                return Err(format!("transport: {t}"));
            }
            Err(e) => return Err(format!("http: {e}")),
        };
        let text = resp.into_string().map_err(|e| format!("read: {e}"))?;
        let parsed: TgResponse<Vec<TgUpdate>> =
            serde_json::from_str(&text).map_err(|e| format!("json: {e} — body: {}", text.chars().take(200).collect::<String>()))?;
        if !parsed.ok {
            return Err(format!("api error: {}", parsed.description));
        }
        let updates = parsed.result.unwrap_or_default();
        if let Some(last) = updates.last() {
            self.offset = last.update_id + 1;
        }
        Ok(updates)
    }

    /// Resolve file_id to a download path and fetch the bytes.
    pub fn download_file(&self, file_id: &str) -> Result<Vec<u8>, String> {
        let url = self.api("getFile");
        let resp = self
            .agent
            .post(&url)
            .send_json(ureq::json!({ "file_id": file_id }))
            .map_err(|e| format!("getFile: {e}"))?;
        let text = resp.into_string().map_err(|e| format!("read: {e}"))?;
        let parsed: TgResponse<TgFile> =
            serde_json::from_str(&text).map_err(|e| format!("json: {e}"))?;
        let file = parsed.result.ok_or("empty result")?;
        let path = file.file_path.ok_or("no file_path")?;
        let dl = format!("https://api.telegram.org/file/bot{}/{}", self.token, path);
        let resp = self.agent.get(&dl).call().map_err(|e| format!("download: {e}"))?;
        let mut bytes = Vec::new();
        resp.into_reader()
            .take(20 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("read bytes: {e}"))?;
        Ok(bytes)
    }

    /// Отправить расшифровку в чат с инлайн-кнопкой «в заметки Илону».
    pub fn send_note_reply(&self, chat_id: i64, text: &str, note_id: u64) -> Result<(), String> {
        let body = ureq::json!({
            "chat_id": chat_id,
            "text": text,
            "reply_markup": {
                "inline_keyboard": [[{
                    "text": crate::i18n::t("📮 В заметки Илону"),
                    "callback_data": format!("note{note_id}")
                }]]
            }
        });
        self.agent
            .post(&self.api("sendMessage"))
            .send_json(body)
            .map_err(|e| format!("sendMessage: {e}"))?;
        Ok(())
    }

    pub fn send_message(&self, chat_id: i64, text: &str) -> Result<(), String> {
        self.agent
            .post(&self.api("sendMessage"))
            .send_json(ureq::json!({ "chat_id": chat_id, "text": text }))
            .map_err(|e| format!("sendMessage: {e}"))?;
        Ok(())
    }

    pub fn answer_callback(&self, cb_id: &str, text: &str) {
        let _ = self
            .agent
            .post(&self.api("answerCallbackQuery"))
            .send_json(ureq::json!({ "callback_query_id": cb_id, "text": text }));
    }
}

use std::io::Read;

/// Токен никогда не должен попадать в UI или логи — вырезаем его из текстов ошибок
/// (ureq включает полный URL с токеном в сообщения об ошибках транспорта/HTTP).
pub fn scrub_token(token: &str, msg: &str) -> String {
    if token.len() < 8 {
        return msg.to_string();
    }
    msg.replace(token, "•••")
}

/// Background worker: polls telegram, sends events to the app through a channel.
pub fn run_worker(
    token: String,
    tx: std::sync::mpsc::Sender<BotEvent>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::atomic::Ordering;
    let mut bot = TelegramBot::new(&token);
    bot.delete_webhook();
    let mut backoff = 0u64;
    let mut announced = false;
    while !stop.load(Ordering::Relaxed) {
        match bot.poll() {
            Ok(updates) => {
                backoff = 0;
                if !announced {
                    let _ = tx.send(BotEvent::Connected);
                    announced = true;
                }
                for upd in updates {
                    if let Some(cb) = upd.callback_query {
                        if let (Some(data),) = (cb.data.clone(),) {
                            if let Some(id) = data.strip_prefix("note").and_then(|s| s.parse::<u64>().ok()) {
                                let _ = tx.send(BotEvent::Callback { cb_id: cb.id.clone(), note_id: id });
                            } else {
                                bot.answer_callback(&cb.id, crate::i18n::t("неизвестная кнопка"));
                            }
                        }
                        continue;
                    }
                    if let Some(msg) = upd.message {
                        let from = msg
                            .from
                            .as_ref()
                            .map(|u| {
                                if !u.username.is_empty() {
                                    format!("@{}", u.username)
                                } else {
                                    u.first_name.clone()
                                }
                            })
                            .unwrap_or_else(|| "?".into());
                        let chat_id = msg.chat.as_ref().map(|c| c.id).unwrap_or(0);
                        if let Some(v) = msg.voice.or(msg.audio) {
                            match bot.download_file(&v.file_id) {
                                Ok(bytes) => {
                                    let user_id = msg.from.as_ref().map(|u| u.id).unwrap_or(0);
                                    let _ = tx.send(BotEvent::Voice { bytes, duration: v.duration, ts: msg.date, from, chat_id, user_id });
                                }
                                Err(e) => {
                                    let _ = tx.send(BotEvent::Error(scrub_token(&token, &crate::i18n::fmt(crate::i18n::t("скачивание: {e}"), &[&e]))));
                                }
                            }
                        } else if let Some(t) = msg.text {
                            let _ = tx.send(BotEvent::Text { text: t, ts: msg.date });
                        }
                    }
                }
            }
            Err(e) => {
                backoff = (backoff + 1).min(6);
                if backoff >= 2 {
                    let _ = tx.send(BotEvent::Error(scrub_token(&token, &format!("polling: {e}"))));
                }
                std::thread::sleep(Duration::from_secs(2u64.pow(backoff.min(5) as u32)));
            }
        }
    }
}

/// Проверка токена из настроек: getMe → имя бота или понятная ошибка.
pub fn check_token(token: &str) -> Result<String, String> {
    let bot = TelegramBot::new(token);
    let resp = bot
        .agent
        .get(&bot.api("getMe"))
        .call()
        .map_err(|e| scrub_token(token, &crate::i18n::fmt(crate::i18n::t("нет связи с telegram: {e}"), &[&e])))?;
    let json: serde_json::Value = resp
        .into_json()
        .map_err(|e| crate::i18n::fmt(crate::i18n::t("ответ не json: {e}"), &[&e]))?;
    if json["ok"].as_bool() == Some(true) {
        let username = json["result"]["username"].as_str().unwrap_or("?");
        Ok(format!("@{username}"))
    } else {
        Err(crate::i18n::t("токен неверный — проверьте что скопировали целиком").into())
    }
}
