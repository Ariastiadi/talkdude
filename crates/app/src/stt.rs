//! Speech to text with OpenAI's Whisper, run on the device with candle (pure Rust).
//! Works the same in the app and in the browser version.

use serde::Serialize;

use candle_core::{Device, IndexOp, Tensor};
use candle_transformers::models::whisper::{self as w, Config};

const VOCAB: &[u8] = include_bytes!("../assets/whisper/vocab.bin");
const MEL_FILTERS: &[u8] = include_bytes!("../assets/whisper/melfilters.bytes");

// Special tokens of the multilingual Whisper models (tiny, base, small).
const EOT: u32 = 50257;
const SOT: u32 = 50258;
const FIRST_LANGUAGE: u32 = 50259;
const TRANSCRIBE: u32 = 50359;
const NO_TIMESTAMPS: u32 = 50363;
const FIRST_TIMESTAMP: u32 = 50364;
/// Language codes in token order (the first ones; "id" is token 50259 + 16).
const LANGUAGES: &[&str] = &[
    "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv", "it", "id", "hi", "fi",
    "vi", "he", "uk", "el", "ms", "cs", "ro", "da", "hu", "ta", "no", "th", "ur", "hr", "bg", "lt", "la", "mi", "ml",
    "cy", "sk", "te", "fa", "lv", "bn", "sr", "az", "sl", "kn", "et", "mk", "br", "eu", "is", "hy", "ne", "mn", "bs",
    "kk", "sq", "sw", "gl", "mr", "pa", "si", "km", "sn", "yo", "so", "af", "oc", "ka", "be", "tg", "sd", "gu", "am",
    "yi", "lo", "uz", "fo", "ht", "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "haw", "ln",
    "ha", "ba", "jw", "su",
];

pub fn language_token(code: &str) -> Option<u32> {
    LANGUAGES.iter().position(|l| *l == code).map(|i| FIRST_LANGUAGE + i as u32)
}

fn vocab() -> &'static Vec<Vec<u8>> {
    static V: std::sync::OnceLock<Vec<Vec<u8>>> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        let mut out = Vec::with_capacity(50257);
        let mut i = 0;
        while i < VOCAB.len() {
            let n = VOCAB[i] as usize;
            out.push(VOCAB[i + 1..i + 1 + n].to_vec());
            i += 1 + n;
        }
        out
    })
}

pub fn decode(tokens: &[u32]) -> String {
    let v = vocab();
    let mut bytes = Vec::new();
    for &t in tokens {
        if let Some(b) = v.get(t as usize) {
            bytes.extend_from_slice(b);
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
pub fn mel_filters_for_test() -> Vec<f32> {
    mel_filters()
}

fn mel_filters() -> Vec<f32> {
    MEL_FILTERS.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

pub enum Model {
    Normal(w::model::Whisper),
    Quantized(w::quantized_model::Whisper),
}

pub struct Loaded {
    pub model: Model,
    pub config: Config,
    pub device: Device,
}

macro_rules! with_model {
    ($m:expr, $x:ident => $body:expr) => {
        match $m {
            Model::Normal($x) => $body,
            Model::Quantized($x) => $body,
        }
    };
}

pub struct SttModel {
    pub key: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub file: &'static str,
    pub size: u64,
    pub config: &'static str,
    pub note: &'static str,
}

pub const STT_MODELS: &[SttModel] = &[
    SttModel {
        key: "tiny",
        name: "Whisper tiny",
        url: "https://huggingface.co/lmz/candle-whisper/resolve/main/model-tiny-q80.gguf",
        file: "whisper-tiny-q80.gguf",
        size: 41_841_632,
        config: include_str!("../assets/whisper/config-tiny.json"),
        note: "Small and fast (42 MB). Good for clear speech.",
    },
    SttModel {
        key: "base",
        name: "Whisper base",
        url: "https://huggingface.co/openai/whisper-base/resolve/main/model.safetensors",
        file: "whisper-base.safetensors",
        size: 290_403_936,
        config: include_str!("../assets/whisper/config-base.json"),
        note: "Understands Indonesian better (290 MB), a bit slower.",
    },
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SttModelInfo {
    pub key: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub file: &'static str,
    pub size: u64,
    pub note: &'static str,
    pub downloaded: bool,
}

/// The speech models, and which are downloaded (`size_of` gives a file's size).
pub fn models_info(size_of: impl Fn(&str) -> u64) -> Vec<SttModelInfo> {
    STT_MODELS
        .iter()
        .map(|m| SttModelInfo { key: m.key, name: m.name, url: m.url, file: m.file, size: m.size, note: m.note, downloaded: size_of(m.file) == m.size })
        .collect()
}

/// Decodes base64 little-endian f32 audio (16 kHz mono).
pub fn decode_audio(b64: &str) -> Result<Vec<f32>, String> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.as_bytes()).map_err(|_| "Bad audio.".to_string())?;
    let pcm: Vec<f32> = bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    if pcm.len() > 16_000 * 300 {
        return Err("That recording is too long (over 5 minutes).".into());
    }
    Ok(pcm)
}

/// Loads a model from memory: .gguf (quantized) or .safetensors.
pub fn load_bytes(bytes: Vec<u8>, gguf: bool, config_json: &str) -> Result<Loaded, String> {
    let config: Config = serde_json::from_str(config_json).map_err(|e| e.to_string())?;
    let device = Device::Cpu;
    let model = if gguf {
        let vb = candle_transformers::quantized_var_builder::VarBuilder::from_gguf_buffer(&bytes, &device).map_err(|e| e.to_string())?;
        Model::Quantized(w::quantized_model::Whisper::load(&vb, config.clone()).map_err(|e| e.to_string())?)
    } else {
        let vb = candle_nn::VarBuilder::from_buffered_safetensors(bytes, w::DTYPE, &device).map_err(|e| e.to_string())?;
        Model::Normal(w::model::Whisper::load(&vb, config.clone()).map_err(|e| e.to_string())?)
    };
    Ok(Loaded { model, config, device })
}

/// Loads a model file: .gguf (quantized) or .safetensors.
#[cfg(not(target_arch = "wasm32"))]
pub fn load(path: &std::path::Path, config_json: &str) -> Result<Loaded, String> {
    let config: Config = serde_json::from_str(config_json).map_err(|e| e.to_string())?;
    let device = Device::Cpu;
    let is_gguf = path.extension().map(|e| e == "gguf").unwrap_or(false);
    let model = if is_gguf {
        let vb = candle_transformers::quantized_var_builder::VarBuilder::from_gguf(path, &device).map_err(|e| e.to_string())?;
        Model::Quantized(w::quantized_model::Whisper::load(&vb, config.clone()).map_err(|e| e.to_string())?)
    } else {
        let vb = unsafe { candle_nn::VarBuilder::from_mmaped_safetensors(&[path], w::DTYPE, &device) }.map_err(|e| e.to_string())?;
        Model::Normal(w::model::Whisper::load(&vb, config.clone()).map_err(|e| e.to_string())?)
    };
    Ok(Loaded { model, config, device })
}

fn argmax(v: &[f32]) -> u32 {
    let mut best = 0;
    for (i, x) in v.iter().enumerate() {
        if *x > v[best] {
            best = i;
        }
    }
    best as u32
}

/// Language choice: a fixed code, or "auto" (Indonesian or English) / "any".
pub fn transcribe(l: &mut Loaded, pcm: &[f32], language: &str, cancelled: &dyn Fn() -> bool) -> Result<String, String> {
    let e = |e: candle_core::Error| e.to_string();
    if pcm.is_empty() {
        return Ok(String::new());
    }
    let filters = mel_filters();
    let suppress: Vec<u32> = l.config.suppress_tokens.clone();
    let mut text = String::new();
    // 30-second windows, each padded with silence like the original Whisper.
    for chunk in pcm.chunks(w::N_SAMPLES) {
        if cancelled() {
            break;
        }
        let mut samples = chunk.to_vec();
        samples.resize(w::N_SAMPLES, 0.0);
        let mel = crate::mel::pcm_to_mel(l.config.num_mel_bins, &samples, &filters);
        let n_mels = l.config.num_mel_bins;
        let frames = mel.len() / n_mels;
        let mel = Tensor::from_vec(mel, (1, n_mels, frames), &l.device).map_err(e)?;
        let mel = mel.narrow(2, 0, frames.min(w::N_FRAMES)).map_err(e)?;
        let features = with_model!(&mut l.model, m => m.encoder.forward(&mel, true)).map_err(e)?;

        // Which language.
        let lang = match language {
            "auto" | "any" => {
                let tokens = Tensor::new(&[[SOT]], &l.device).map_err(e)?;
                let ys = with_model!(&mut l.model, m => m.decoder.forward(&tokens, &features, true)).map_err(e)?;
                let logits = with_model!(&l.model, m => m.decoder.final_linear(&ys.i((..1, 0..1)).map_err(e)?)).map_err(e)?;
                let logits: Vec<f32> = logits.i((0, 0)).map_err(e)?.to_vec1().map_err(e)?;
                let allowed: Vec<&str> = if language == "auto" { vec!["id", "en"] } else { LANGUAGES.to_vec() };
                let mut best = ("en", f32::MIN);
                for code in allowed {
                    if let Some(t) = language_token(code) {
                        if logits[t as usize] > best.1 {
                            best = (code, logits[t as usize]);
                        }
                    }
                }
                language_token(best.0).unwrap_or(FIRST_LANGUAGE)
            }
            code => language_token(code).unwrap_or(FIRST_LANGUAGE),
        };

        let mut tokens: Vec<u32> = vec![SOT, lang, TRANSCRIBE, NO_TIMESTAMPS];
        let prompt_len = tokens.len();
        for step in 0..224 {
            if cancelled() {
                break;
            }
            let t = Tensor::new(tokens.as_slice(), &l.device).map_err(e)?.unsqueeze(0).map_err(e)?;
            let ys = with_model!(&mut l.model, m => m.decoder.forward(&t, &features, step == 0)).map_err(e)?;
            let (_, seq_len, _) = ys.dims3().map_err(e)?;
            let logits = with_model!(&l.model, m => m.decoder.final_linear(&ys.i((..1, seq_len - 1..)).map_err(e)?)).map_err(e)?;
            let mut logits: Vec<f32> = logits.i((0, 0)).map_err(e)?.to_vec1().map_err(e)?;
            for &s in &suppress {
                if let Some(x) = logits.get_mut(s as usize) {
                    *x = f32::NEG_INFINITY;
                }
            }
            for x in logits.iter_mut().skip(FIRST_TIMESTAMP as usize) {
                *x = f32::NEG_INFINITY;
            }
            for x in logits.iter_mut().take(EOT as usize + 100).skip(EOT as usize + 1) {
                *x = f32::NEG_INFINITY; // other special tokens
            }
            if step == 0 {
                // No empty start (space or end-of-text first).
                logits[220] = f32::NEG_INFINITY;
                logits[EOT as usize] = f32::NEG_INFINITY;
            }
            let next = argmax(&logits[..logits.len().min(EOT as usize + 1)]);
            if next == EOT {
                break;
            }
            tokens.push(next);
            // Stop endless repeats ("la la la la ...").
            let n = tokens.len() - prompt_len;
            if n >= 24 {
                let tail = &tokens[tokens.len() - 12..];
                let prev = &tokens[tokens.len() - 24..tokens.len() - 12];
                if tail == prev {
                    tokens.truncate(tokens.len() - 12);
                    break;
                }
            }
        }
        let piece = decode(&tokens[prompt_len..]);
        if !text.is_empty() && !piece.trim().is_empty() {
            text.push(' ');
        }
        text.push_str(piece.trim());
        with_model!(&mut l.model, m => m.reset_kv_cache());
    }
    Ok(clean(&text))
}

/// Drops Whisper's sound labels ("[Music]", "(laughs)") and stray spaces.
pub fn clean(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '[' | '(' if depth == 0 => depth = 1,
            ']' | ')' if depth > 0 => depth = 0,
            _ if depth > 0 => {}
            _ => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Root-mean-square loudness.
pub fn rms(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vocab_and_tokens() {
        assert_eq!(vocab().len(), 50257);
        assert_eq!(language_token("en"), Some(50259));
        assert_eq!(language_token("id"), Some(50275));
        assert_eq!(mel_filters().len(), 80 * 201);
    }

    #[test]
    fn cleaning() {
        assert_eq!(clean(" [Music] Halo  semua (tertawa) "), "Halo semua");
    }
}
