//! Опциональная семантическая модель эмбеддингов для связи синонимов и перефразов.
//!
//! Модель paraphrase-multilingual-MiniLM-L12-v2 (quantized ONNX, ~118 МБ) НЕ входит
//! в дистрибутив — скачивается по кнопке в настройках при первом включении.
//! Скачивание собственное (ureq), а не через hf-hub: так нет тяжёлой aws-lc в зависимостях
//! и есть честный прогресс в процентах. Лексический движок (linker.rs) остаётся базовым
//! уровнем и работает всегда; семантика лишь добавляет связи, которые лексика не ловит.

use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use fastembed::{
    InitOptionsUserDefined, Pooling, QuantizationMode, TextEmbedding, TokenizerFiles,
    UserDefinedEmbeddingModel,
};

pub const SEM_THRESHOLD: f32 = 0.55;

pub type SharedModel = Arc<Mutex<Option<TextEmbedding>>>;
pub type Embeddings = HashMap<u64, Vec<f32>>;

const HF_BASE: &str = "https://huggingface.co/Qdrant/paraphrase-multilingual-MiniLM-L12-v2-onnx-Q/resolve/main";
const MODEL_FILE: &str = "model_optimized.onnx";
const TOKENIZER_FILES: &[&str] = &[
    "tokenizer.json",
    "config.json",
    "special_tokens_map.json",
    "tokenizer_config.json",
];

// ONNX Runtime под Windows собран только MSVC-тулчейном, поэтому линкуемся динамически:
// DLL (~25 МБ, MIT-лицензия Microsoft) лежит на нашем сервере и грузится в рантайме.
// Официальные пакеты (nuget/github) весят 80-160 МБ из-за всех платформ разом —
// мы отдаём только нужный файл. Версия 1.31.1 совместима с ort api-24.
const ORT_DLL_URL: &str = "https://resh-team.ru/uploads/models/onnxruntime.dll";

/// Состояние семантической модели в UI.
#[derive(Debug, Clone, PartialEq)]
pub enum SemState {
    Off,
    /// скачивание/загрузка; опционально процент 0..100
    Loading(Option<u32>),
    Ready,
    Failed(String),
}

pub enum SemMsg {
    Progress(u32),
    Ready(SharedModel),
    Failed(String),
}

fn cache_path() -> PathBuf {
    exe_dir().join("dictaphone-embeddings.bin")
}

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn model_cache_dir() -> PathBuf {
    exe_dir().join("models").join("semantic")
}

/// Скачать файл в dir с прогрессом; вернуть путь. Пишет через .part и переименовывает.
fn download_file(url: &str, dest: &PathBuf, weight: (u32, u32), tx: &Sender<SemMsg>) -> Result<(), String> {
    if dest.exists() && dest.metadata().map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(()); // уже скачан
    }
    let part = dest.with_extension("part");
    // ureq::get без rustls не умеет https — собираем агент с Windows SChannel (native-tls)
    let connector = ureq::native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
    let agent = ureq::AgentBuilder::new()
        .tls_connector(std::sync::Arc::new(connector))
        .build();
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    let total: u64 = resp
        .header("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut reader = resp.into_reader();
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 65536];
    let mut done: u64 = 0;
    let mut last_pct = 0u32;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        use std::io::Write;
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if total > 0 {
            let frac = done as f32 / total as f32;
            let pct = weight.0 + (frac * (weight.1 - weight.0) as f32) as u32;
            if pct != last_pct {
                last_pct = pct;
                let _ = tx.send(SemMsg::Progress(pct));
            }
        }
    }
    drop(file);
    std::fs::rename(&part, dest).map_err(|e| e.to_string())?;
    Ok(())
}

/// Скачивание модели + запуск в фоне; шлёт SemMsg::Progress/Ready/Failed.
pub fn spawn_model_loader(tx: Sender<SemMsg>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let result = load_model_blocking(&tx);
        let msg = match result {
            Ok(model) => SemMsg::Ready(Arc::new(Mutex::new(Some(model)))),
            Err(e) => SemMsg::Failed(e),
        };
        let _ = tx.send(msg);
        ctx.request_repaint();
    });
}

/// Скачать onnxruntime.dll в dir/ort (если ещё нет).
fn ensure_ort_runtime(dir: &PathBuf, tx: &Sender<SemMsg>) -> Result<PathBuf, String> {
    let ort_dir = dir.join("ort");
    let dll = ort_dir.join("onnxruntime.dll");
    if dll.exists() && dll.metadata().map(|m| m.len() > 1_000_000).unwrap_or(false) {
        return Ok(ort_dir);
    }
    std::fs::create_dir_all(&ort_dir).map_err(|e| e.to_string())?;
    download_file(ORT_DLL_URL, &dll, (0, 17), tx)?;
    // мелкая вспомогательная DLL провайдеров — нужна рантайму рядом с основной
    let shared = ort_dir.join("onnxruntime_providers_shared.dll");
    if !shared.exists() {
        download_file(
            "https://resh-team.ru/uploads/models/onnxruntime_providers_shared.dll",
            &shared,
            (17, 18),
            tx,
        )?;
    }
    Ok(ort_dir)
}

/// Инициализировать ort один раз за процесс, с DLL из ort_dir.
fn ort_environment(ort_dir: &PathBuf) -> Result<ort::environment::Environment, String> {
    static ENV: std::sync::OnceLock<Option<ort::environment::Environment>> = std::sync::OnceLock::new();
    if let Some(cached) = ENV.get() {
        return cached
            .clone()
            .ok_or_else(|| crate::i18n::t("onnxruntime не инициализирован — перезапустите приложение").to_string());
    }
    let result = ort::init_from(ort_dir.join("onnxruntime.dll"))
        .map_err(|e| crate::i18n::fmt(crate::i18n::t("загрузка onnxruntime.dll: {e}"), &[&e]))
        .and_then(|builder| builder.build().map_err(|e| crate::i18n::fmt(crate::i18n::t("запуск onnxruntime: {e}"), &[&e])));
    let _ = ENV.set(result.clone().ok());
    result
}

fn load_model_blocking(tx: &Sender<SemMsg>) -> Result<TextEmbedding, String> {
    let dir = model_cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    // рантайм onnxruntime ~32 МБ: прогресс 0..18
    let ort_dir = ensure_ort_runtime(&dir, tx)?;
    let environment = ort_environment(&ort_dir)?;

    // основной файл ~118 МБ: прогресс 18..95; токенизаторы мелкие: 95..99
    let model_path = dir.join(MODEL_FILE);
    download_file(&format!("{HF_BASE}/{MODEL_FILE}"), &model_path, (18, 95), tx)?;
    let mut tok = Vec::new();
    for (i, name) in TOKENIZER_FILES.iter().enumerate() {
        let dest = dir.join(name);
        let w = (95 + (i as u32), 95 + ((i + 1) as u32));
        download_file(&format!("{HF_BASE}/{name}"), &dest, w, tx)?;
        tok.push(dest);
    }
    let _ = tx.send(SemMsg::Progress(99));

    let read = |p: &PathBuf| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    let user_model = UserDefinedEmbeddingModel {
        onnx_file: read(&model_path)?,
        external_initializers: Vec::new(),
        tokenizer_files: TokenizerFiles {
            tokenizer_file: read(&tok[0])?,
            config_file: read(&tok[1])?,
            special_tokens_map_file: read(&tok[2])?,
            tokenizer_config_file: read(&tok[3])?,
        },
        pooling: Some(Pooling::Mean),
        quantization: QuantizationMode::Static,
        output_key: None,
    };
    let opts = InitOptionsUserDefined::default().with_environment(environment);
    TextEmbedding::try_new_from_user_defined(user_model, opts)
        .map_err(|e| crate::i18n::fmt(crate::i18n::t("запуск модели: {e}"), &[&e]))
}

/// Косинусная близость векторов.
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

/// Досчитать эмбеддинги для записей, которых нет в кэше; удалить сирот. true = кэш изменился.
pub fn update_embeddings(
    model: &SharedModel,
    entries: &[(u64, String)],
    cache: &mut Embeddings,
) -> bool {
    let mut changed = false;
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
