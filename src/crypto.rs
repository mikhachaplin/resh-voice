//! PIN-защита: хэш для проверки кода и шифрование журнала (AES-256-GCM).
//!
//! Ключ шифрования и хэш авторизации разведены по доменам: даже зная хэш из конфига,
//! нельзя ни восстановить PIN, ни расшифровать журнал. Хэш хранится в конфиге открыто —
//! это нормально, он не даёт ничего, кроме возможности офлайн-перебора короткого PIN
//! (неизбежно для любой PIN-схемы; защита здесь от случайного доступа, не от образа диска).

use aes_gcm::aead::{Aead, KeyInit, OsRng};
use aes_gcm::{Aes256Gcm, AeadCore};
use sha2::{Digest, Sha256};

pub fn gen_salt() -> String {
    use rand::Rng;
    let bytes: [u8; 16] = rand::thread_rng().gen();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Хэш для проверки PIN — хранится в конфиге. Домен "auth".
pub fn hash_pin_auth(salt: &str, pin: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"auth");
    h.update(salt.as_bytes());
    h.update(pin.as_bytes());
    hex(h.finalize().as_slice())
}

/// Ключ шифрования журнала. Домен "enc" — отличается от auth-хэша.
pub fn derive_key(salt: &str, pin: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"enc");
    h.update(salt.as_bytes());
    h.update(pin.as_bytes());
    let mut key = [0u8; 32];
    key.copy_from_slice(h.finalize().as_slice());
    key
}

/// nonce(12) || ciphertext+tag
pub fn encrypt(key: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?;
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let ct = cipher.encrypt(&nonce, plaintext).map_err(|e| e.to_string())?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&ct);
    Ok(out)
}

pub fn decrypt(key: &[u8; 32], data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 13 {
        return Err(crate::i18n::t("файл повреждён").into());
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?;
    let nonce = aes_gcm::Nonce::from_slice(&data[..12]);
    cipher.decrypt(nonce, &data[12..]).map_err(|_| crate::i18n::t("неверный код или файл повреждён").to_string())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
