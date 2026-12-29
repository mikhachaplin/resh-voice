//! Опциональная семантическая модель эмбеддингов для связи синонимов и перефразов.
//!
//! Модель paraphrase-multilingual-MiniLM-L12-v2 (quantized ONNX, ~118 МБ) НЕ входит
//! в дистрибутив — скачивается по кнопке в настройках при первом включении.
//! Лексический движок (linker.rs) остаётся базовым уровнем и работает всегда;
//! семантика лишь добавляет связи, которые лексика не ловит.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use fastembed::{EmbeddingModel, InitOptions, TextEmbedding};

pub const SEM_THRESHOLD: f32 = 0.55;
pub const EMB_DIM: usize = 384;

pub type SharedModel = Arc<Mutex<Option<TextEmbedding>>>;
pub type Embeddings = HashMap<u64, Vec<f32>>;

/// Состояние семантической модели в UI.
#[derive(Debug, Clone, PartialEq)]
pub enum SemState {
    Off,
    Loading,
    Ready,
    Failed(String),
}

/// Сообщения от фонового загрузчика.
pub enum SemMsg {
    Ready(SharedModel),
    Failed(String),
}

fn cache_path() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("dictaphone-embeddings.bin")
}

pub fn model_cache_dir() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("models").join("semantic")
}

/// Загрузка модели в фоне; по готовности шлёт SemMsg.
pub fn spawn_model_loader(tx: Sender<SemMsg>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let dir = model_cache_dir();
        let _ = std::fs::create_dir_all(&dir);
        let result = TextEmbedding::try_new(
            InitOptions::new(EmbeddingModel::ParaphraseMLMiniLML12V2Q)
                .with_cache_dir(dir)
                .with_show_download_progress(false),
        );
        let msg = match result {
            Ok(model) => SemMsg::Ready(Arc::new(Mutex::new(Some(model)))),
            Err(e) => SemMsg::Failed(format!("{e}")),
        };
        let _ = tx.send(msg);
        ctx.request_repaint();
    });
}

/// Косинусная близость нормализованных векторов (fastembed нормализует, но перестрахуемся).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let mut dot = 0f32;
    let mut na = 0f32;
    let mut nb = 0f32;
    for i in 0..a.len().min(b.len()) {
        dot += a[i] * b[i];
        na += a[i] * a[i];
        nb += b[i] * b[i];
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

/// Досчитать эмбеддинги для записей, которых нет в кэше; удалить сирот. Возвращает true, если кэш изменился.
pub fn update_embeddings(
    model: &SharedModel,
    entries: &[(u64, String)],
    cache: &mut Embeddings,
) -> bool {
    let mut changed = false;
    // удалить эмбеддинги удалённых записей
    let ids: std::collections::HashSet<u64> = entries.iter().map(|e| e.0).collect();
    let stale: Vec<u64> = cache.keys().filter(|id| !ids.contains(id)).cloned().collect();
    for id in stale {
        cache.remove(&id);
        changed = true;
    }
    let missing: Vec<(u64, String)> = entries
        .iter()
        .filter(|(id, _)| !cache.contains_key(id))
        .map(|(id, text)| (*id, text.chars().take(2000).collect()))
        .collect();
    if missing.is_empty() {
        return changed;
    }
    let mut guard = match model.lock() {
        Ok(g) => g,
        Err(_) => return changed,
    };
    let Some(model) = guard.as_mut() else {
        return changed;
    };
    let texts: Vec<&String> = missing.iter().map(|(_, t)| t).collect();
    if let Ok(vectors) = model.embed(&texts, Some(8)) {
        for ((id, _), vec) in missing.iter().zip(vectors.into_iter()) {
            cache.insert(*id, vec);
            changed = true;
        }
    }
    changed
}

/// Семантические связи по эмбеддингам: пары с косинусной близостью >= threshold.
pub fn semantic_links(embeddings: &Embeddings, threshold: f32, max_per: usize) -> Vec<(u64, u64, f32)> {
    let items: Vec<(u64, &Vec<f32>)> = embeddings.iter().map(|(id, v)| (*id, v)).collect();
    let mut per: HashMap<u64, Vec<(u64, f32)>> = HashMap::new();
    for i in 0..items.len() {
        for j in (i + 1)..items.len() {
            let score = cosine(items[i].1, items[j].1);
            if score >= threshold {
                per.entry(items[i].0).or_default().push((items[j].0, score));
                per.entry(items[j].0).or_default().push((items[i].0, score));
            }
        }
    }
    let mut out = Vec::new();
    for (id, mut list) in per {
        list.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        list.truncate(max_per);
        for (other, score) in list {
            out.push((id.min(other), id.max(other), score));
        }
    }
    out.sort_by(|x, y| (x.0, x.1).cmp(&(y.0, y.1)));
    out.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    out
}

/// Сохранить кэш эмбеддингов: magic u32, count u32, затем id u64 + dim u16 + f32 LE.
pub fn save_embeddings(cache: &Embeddings) {
    let mut buf = Vec::new();
    buf.extend_from_slice(&0x454D4245u32.to_le_bytes()); // "EMBE"
    buf.extend_from_slice(&(cache.len() as u32).to_le_bytes());
    for (id, vec) in cache {
        buf.extend_from_slice(&id.to_le_bytes());
        buf.extend_from_slice(&(vec.len() as u16).to_le_bytes());
        for v in vec {
            buf.extend_from_slice(&v.to_le_bytes());
        }
    }
    let _ = std::fs::write(cache_path(), buf);
}

pub fn load_embeddings() -> Embeddings {
    let mut out = HashMap::new();
    let Ok(data) = std::fs::read(cache_path()) else {
        return out;
    };
    if data.len() < 8 || u32::from_le_bytes(data[0..4].try_into().unwrap()) != 0x454D4245 {
        return out;
    }
    let count = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
    let mut pos = 8usize;
    for _ in 0..count {
        if pos + 10 > data.len() {
            break;
        }
        let id = u64::from_le_bytes(data[pos..pos + 8].try_into().unwrap());
        let dim = u16::from_le_bytes(data[pos + 8..pos + 10].try_into().unwrap()) as usize;
        pos += 10;
        if pos + dim * 4 > data.len() {
            break;
        }
        let mut vec = Vec::with_capacity(dim);
        for k in 0..dim {
            vec.push(f32::from_le_bytes(
                data[pos + k * 4..pos + k * 4 + 4].try_into().unwrap(),
            ));
        }
        pos += dim * 4;
        out.insert(id, vec);
    }
    out
}
