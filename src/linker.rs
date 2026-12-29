//! Лексический связыватель записей журнала — без внешних моделей, чистый Rust.
//!
//! Почему лексический, а не только эмбеддинги: многоязычная эмбеддинг-модель
//! (MiniLM/e5) даже в int8 весит ~118 МБ из-за матрицы токенов XLM-R на 250k слов.
//! Для коротких голосовых заметок гибрид char-n-грамм + токенов даёт хорошие связи
//! при нулевом весе: n-граммы ловят словоформы русского/украинского (молоко/молока),
//! токены — точные совпадения. Позже сюда можно подмешать эмбеддинги как опцию.

use std::collections::HashMap;

/// Стоп-слова не несут связующего смысла.
const STOPWORDS: &[&str] = &[
    "the", "a", "an", "and", "or", "to", "of", "in", "on", "for", "is", "it",
    "что", "как", "это", "вот", "для", "или", "его", "уже", "все", "так",
    "она", "они", "мы", "вы", "ты", "он", "но", "не", "и", "в", "на", "с",
    "у", "о", "за", "по", "из", "до", "же", "бы", "то",
];

fn normalize(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_alphanumeric() { c.to_lowercase().next().unwrap_or(c) } else { ' ' })
        .collect()
}

/// Токены длиной от 3 символов без стоп-слов.
fn tokens(text: &str) -> Vec<String> {
    let norm = normalize(text);
    norm.split_whitespace()
        .filter(|w| w.chars().count() >= 3 && !STOPWORDS.contains(w))
        .map(|w| w.to_string())
        .collect()
}

/// Символьные триграммы по нормализованному тексту слов (без пробелов внутри слов,
/// но слова обрамляем, чтобы не склеивать их границы).
fn trigrams(text: &str) -> HashMap<String, u32> {
    let mut map = HashMap::new();
    let norm = normalize(text);
    for word in norm.split_whitespace() {
        if word.chars().count() < 3 {
            continue;
        }
        let padded = format!("~{word}~");
        let chars: Vec<char> = padded.chars().collect();
        for w in chars.windows(3) {
            let tri: String = w.iter().collect();
            *map.entry(tri).or_insert(0) += 1;
        }
    }
    map
}

fn jaccard(a: &[String], b: &[String]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    use std::collections::HashSet;
    let sa: HashSet<&String> = a.iter().collect();
    let sb: HashSet<&String> = b.iter().collect();
    let inter = sa.intersection(&sb).count() as f32;
    let union = sa.union(&sb).count() as f32;
    if union == 0.0 { 0.0 } else { inter / union }
}

fn cosine_counts(a: &HashMap<String, u32>, b: &HashMap<String, u32>) -> f32 {
    let mut dot = 0f32;
    let mut na = 0f32;
    let mut nb = 0f32;
    for v in a.values() {
        na += (*v as f32) * (*v as f32);
    }
    for v in b.values() {
        nb += (*v as f32) * (*v as f32);
    }
    let (small, big) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    for (k, v) in small {
        if let Some(w) = big.get(k) {
            dot += (*v as f32) * (*w as f32);
        }
    }
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    dot / (na.sqrt() * nb.sqrt())
}

/// Похожесть двух текстов в диапазоне 0..1.
pub fn similarity(a: &str, b: &str) -> f32 {
    let ta = tokens(a);
    let tb = tokens(b);
    let tok = jaccard(&ta, &tb);
    let ga = trigrams(a);
    let gb = trigrams(b);
    let tri = cosine_counts(&ga, &gb);
    // триграммы сильнее ловят морфологию, токены — точный предмет разговора
    0.55 * tri + 0.45 * tok
}

/// Пары (id_a, id_b, score) для всех записей выше порога; у каждой записи не больше max_per связей.
pub fn compute_links(
    entries: &[(u64, String)], // (id, text)
    threshold: f32,
    max_per: usize,
) -> Vec<(u64, u64, f32)> {
    let n = entries.len();
    let mut per: HashMap<u64, Vec<(u64, f32)>> = HashMap::new();
    for i in 0..n {
        for j in (i + 1)..n {
            let score = similarity(&entries[i].1, &entries[j].1);
            if score >= threshold {
                per.entry(entries[i].0).or_default().push((entries[j].0, score));
                per.entry(entries[j].0).or_default().push((entries[i].0, score));
            }
        }
    }
    let mut out: Vec<(u64, u64, f32)> = Vec::new();
    for (id, mut list) in per {
        list.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        list.truncate(max_per);
        for (other, score) in list {
            out.push((id.min(other), id.max(other), score));
        }
    }
    // дедупликация пар после усечения с обеих сторон
    out.sort_by(|x, y| (x.0, x.1).cmp(&(y.0, y.1)));
    out.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    out
}

/// Список связей конкретной записи: (другой id, score), по убыванию силы.
pub fn links_of(links: &[(u64, u64, f32)], id: u64) -> Vec<(u64, f32)> {
    let mut out: Vec<(u64, f32)> = links
        .iter()
        .filter_map(|&(a, b, s)| {
            if a == id {
                Some((b, s))
            } else if b == id {
                Some((a, s))
            } else {
                None
            }
        })
        .collect();
    out.sort_by(|x, y| y.1.partial_cmp(&x.1).unwrap_or(std::cmp::Ordering::Equal));
    out
}
