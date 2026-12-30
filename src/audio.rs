//! OGG/Opus decode to 16 kHz mono f32 — чистый Rust (opus-pure), без внешнего ffmpeg.
//! Это ключ к компактному дистрибутиву: раньше рядом с exe лежал статический
//! ffmpeg.exe на 110 МБ только ради декодирования голосовых Telegram.

use opus_pure::{OggOpusReader, OpusDecoder};

/// Decode compressed audio bytes (ogg/opus from Telegram voice) to mono f32 at 16 kHz.
pub fn decode_to_16k(data: &[u8]) -> Result<Vec<f32>, String> {
    let cursor = std::io::Cursor::new(data);
    let mut reader = OggOpusReader::new(cursor).map_err(|e| format!("ogg: {e}"))?;
    let channels = (reader.head().channel_count as usize).max(1);
    let pre_skip = reader.head().pre_skip as usize;

    // opus всегда декодируется на внутренней частоте 48 кГц
    let mut decoder = OpusDecoder::new(48_000, channels).map_err(|e| format!("opus: {e}"))?;
    // максимальная длина opus-фрейма — 120 мс = 5760 сэмплов на канал
    let frame_size = 5760usize;
    let mut frame = vec![0f32; frame_size * channels];
    let mut interleaved: Vec<f32> = Vec::new();

    loop {
        match reader.read_packet() {
            Ok(Some(packet)) => {
                match decoder.decode(&packet.data, frame_size, &mut frame) {
                    Ok(n) => {
                        interleaved.extend_from_slice(&frame[..n * channels]);
                    }
                    Err(e) => {
                        // битый пакет не должен убивать всю расшифровку — пропускаем
                        crate::log_line(&format!("opus packet skip: {e}"));
                    }
                }
            }
            Ok(None) => break,
            Err(e) => {
                if interleaved.is_empty() {
                    return Err(format!("ogg read: {e}"));
                }
                break; // частично прочитали — работаем с тем что есть
            }
        }
    }

    if interleaved.len() < channels * 100 {
        return Err(crate::i18n::t("пустое аудио после декодирования").into());
    }

    // сводим в моно, отбрасывая pre_skip сэмплов с начала (требование RFC 7845)
    let skip_frames = pre_skip.min(interleaved.len() / channels / 2);
    let mut mono = Vec::with_capacity(interleaved.len() / channels);
    for fr in interleaved.chunks_exact(channels).skip(skip_frames) {
        mono.push(fr.iter().sum::<f32>() / channels as f32);
    }

    crate::mic::resample_to_16k(&mono, 48_000)
}
