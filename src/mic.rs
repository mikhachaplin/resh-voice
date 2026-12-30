//! Захват микрофона через cpal (WASAPI) + ресемпл в 16 кГц моно f32 для tinyasr.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{Arc, Mutex};

pub struct CaptureSession {
    stream: cpal::Stream,
    buf: Arc<Mutex<Vec<f32>>>,
    sample_rate: u32,
    channels: usize,
}

/// Список входных устройств (имена) для настроек.
pub fn input_devices() -> Vec<String> {
    let host = cpal::default_host();
    let mut out = Vec::new();
    if let Ok(devs) = host.input_devices() {
        for d in devs {
            if let Ok(name) = d.name() {
                out.push(name);
            }
        }
    }
    if out.is_empty() {
        if let Some(d) = host.default_input_device() {
            if let Ok(name) = d.name() {
                out.push(name);
            }
        }
    }
    out
}

impl CaptureSession {
    /// RMS последних ~0.1 сек захваченного звука — для индикации в оверлее.
    pub fn recent_rms(&self) -> f32 {
        if let Ok(buf) = self.buf.lock() {
            let n = buf.len().min(1600);
            if n == 0 {
                return 0.0;
            }
            let tail = &buf[buf.len() - n..];
            (tail.iter().map(|x| x * x).sum::<f32>() / n as f32).sqrt()
        } else {
            0.0
        }
    }
}

/// Начать запись. device_name пустое — устройство по умолчанию.
pub fn start_capture(device_name: &str) -> Result<CaptureSession, String> {
    let host = cpal::default_host();
    let device = if device_name.trim().is_empty() {
        host.default_input_device()
    } else if let Ok(mut devs) = host.input_devices() {
        devs.find(|d| d.name().map(|n| n == device_name).unwrap_or(false))
    } else {
        None
    }
    .or_else(|| host.default_input_device());
    let device = device.ok_or(crate::i18n::t("нет входного устройства"))?;
    let real_name = device.name().unwrap_or_else(|_| "?".into());
    crate::log_line(&crate::i18n::fmt(crate::i18n::t("mic: захват с «{real_name}»"), &[&real_name]));

    let default = device.default_input_config().map_err(|e| format!("config: {e}"))?;
    let sample_rate = default.sample_rate().0;
    let channels = default.channels() as usize;
    crate::log_line(&crate::i18n::fmt(crate::i18n::t("mic: {sample_rate} Гц, {channels} каналов"), &[&sample_rate, &channels]));

    let buf = Arc::new(Mutex::new(Vec::<f32>::new()));
    let buf2 = buf.clone();
    let config: cpal::StreamConfig = default.clone().into();
    let err_fn = |e| crate::log_line(&format!("mic stream: {e}"));

    // пишем моно-усреднение каналов в f32 независимо от формата устройства
    macro_rules! build {
        ($fmt:ty, $conv:expr) => {{
            let stream = device
                .build_input_stream(
                    &config,
                    move |data: &[$fmt], _| {
                        let conv = $conv;
                        if let Ok(mut b) = buf2.lock() {
                            for frame in data.chunks(channels) {
                                let mut acc = 0f32;
                                for s in frame {
                                    acc += conv(*s);
                                }
                                b.push(acc / frame.len() as f32);
                            }
                        }
                    },
                    err_fn,
                    None,
                )
                .map_err(|e| format!("stream: {e}"))?;
            stream
        }};
    }

    let stream = match default.sample_format() {
        cpal::SampleFormat::F32 => build!(f32, |s: f32| s),
        cpal::SampleFormat::I16 => build!(i16, |s: i16| s as f32 / 32768.0),
        cpal::SampleFormat::U16 => build!(u16, |s: u16| (s as f32 - 32768.0) / 32768.0),
        f => return Err(format!("неподдерживаемый формат {f:?}")),
    };
    stream.play().map_err(|e| format!("play: {e}"))?;
    Ok(CaptureSession { stream, buf, sample_rate, channels: 1 })
}

impl CaptureSession {
    /// Остановить запись и вернуть моно-сэмплы f32 в 16 кГц (ресемпл через rubato sinc).
    pub fn stop_and_samples(self) -> Result<Vec<f32>, String> {
        drop(self.stream);
        let raw = {
            let b = self.buf.lock().map_err(|_| "lock")?;
            b.clone()
        };
        if raw.len() < self.sample_rate as usize / 4 {
            return Err(crate::i18n::t("запись слишком короткая").into());
        }
        resample_to_16k(&raw, self.sample_rate)
    }
}

pub fn resample_to_16k(input: &[f32], src_rate: u32) -> Result<Vec<f32>, String> {
    use rubato::{FftFixedIn, Resampler};
    if src_rate == 16000 {
        return Ok(input.to_vec());
    }
    let chunk = 1024;
    let mut resampler = FftFixedIn::<f32>::new(src_rate as usize, 16000, chunk, 2, 1)
        .map_err(|e| format!("resampler: {e}"))?;
    let mut out = Vec::new();
    let mut pos = 0;
    while pos + chunk <= input.len() {
        let block = &input[pos..pos + chunk];
        let res = resampler.process(&[block], None).map_err(|e| format!("resample: {e}"))?;
        if let Some(ch) = res.into_iter().next() {
            out.extend(ch);
        }
        pos += chunk;
    }
    // хвост добиваем линейной интерполяцией — он короче 64 мс, качество не страдает заметно
    if pos < input.len() {
        let ratio = src_rate as f64 / 16000.0;
        let tail = &input[pos..];
        let out_len = (tail.len() as f64 / ratio) as usize;
        for i in 0..out_len {
            let idx = i as f64 * ratio;
            let i0 = idx.floor() as usize;
            let frac = (idx - i0 as f64) as f32;
            let a = tail.get(i0).copied().unwrap_or(0.0);
            let b = tail.get(i0 + 1).copied().unwrap_or(a);
            out.push(a + (b - a) * frac);
        }
    }
    Ok(out)
}
