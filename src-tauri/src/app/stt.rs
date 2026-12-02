//! Voice input: Whisper speech recognition on the device (see stt_core.rs).

use std::sync::Mutex;

use serde::Serialize;
use tauri::AppHandle;

use crate::stt_core;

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
        config: include_str!("../../assets/whisper/config-tiny.json"),
        note: "Small and fast (42 MB). Good for clear speech.",
    },
    SttModel {
        key: "base",
        name: "Whisper base",
        url: "https://huggingface.co/openai/whisper-base/resolve/main/model.safetensors",
        file: "whisper-base.safetensors",
        size: 290_403_936,
        config: include_str!("../../assets/whisper/config-base.json"),
        note: "Understands Indonesian better (290 MB), a bit slower.",
    },
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SttModelInfo {
    key: &'static str,
    name: &'static str,
    url: &'static str,
    file: &'static str,
    size: u64,
    note: &'static str,
    downloaded: bool,
}

fn path_of(app: &AppHandle, m: &SttModel) -> Option<std::path::PathBuf> {
    crate::llm::model_path(app, m.file).ok()
}

fn downloaded(app: &AppHandle, m: &SttModel) -> bool {
    path_of(app, m).and_then(|p| std::fs::metadata(p).ok()).map(|x| x.len() == m.size).unwrap_or(false)
}

#[tauri::command]
pub fn td_stt_models(app: AppHandle) -> Vec<SttModelInfo> {
    STT_MODELS
        .iter()
        .map(|m| SttModelInfo {
            key: m.key,
            name: m.name,
            url: m.url,
            file: m.file,
            size: m.size,
            note: m.note,
            downloaded: downloaded(&app, m),
        })
        .collect()
}

static LOADED: Mutex<Option<(&'static str, stt_core::Loaded)>> = Mutex::new(None);
static EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Turns 16 kHz mono audio (base64 of little-endian f32) into text.
#[tauri::command]
pub async fn td_transcribe(app: AppHandle, audio: String, model: String, language: String) -> Result<String, String> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.decode(audio.as_bytes()).map_err(|_| "Bad audio.".to_string())?;
    let pcm: Vec<f32> = bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    if pcm.len() > 16_000 * 300 {
        return Err("That recording is too long (over 5 minutes).".into());
    }
    if stt_core::rms(&pcm) < 0.002 {
        return Ok(String::new()); // silence
    }
    let m = STT_MODELS
        .iter()
        .find(|m| m.key == model)
        .or_else(|| STT_MODELS.iter().find(|m| downloaded(&app, m)))
        .ok_or("Download a speech model in Settings → Voice first.")?;
    if !downloaded(&app, m) {
        return Err(format!("{} isn't downloaded yet. Get it in Settings → Voice.", m.name));
    }
    let path = path_of(&app, m).ok_or("Model folder not found.")?;
    let language = if ["auto", "any", "id", "en"].contains(&language.as_str()) { language } else { "auto".into() };
    let epoch = EPOCH.load(std::sync::atomic::Ordering::SeqCst);
    tauri::async_runtime::spawn_blocking(move || {
        let mut g = LOADED.lock().map_err(|_| "Voice input is busy.".to_string())?;
        if g.as_ref().map(|(k, _)| *k != m.key).unwrap_or(true) {
            *g = None;
            *g = Some((m.key, stt_core::load(&path, m.config)?));
        }
        let (_, l) = g.as_mut().ok_or("Voice model not loaded.")?;
        let cancelled = || EPOCH.load(std::sync::atomic::Ordering::SeqCst) != epoch;
        stt_core::transcribe(l, &pcm, &language, &cancelled)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Stops a running transcription.
#[tauri::command]
pub fn td_transcribe_stop() {
    EPOCH.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// Frees the voice model's memory (when it is removed).
#[tauri::command]
pub fn td_stt_unload() {
    if let Ok(mut g) = LOADED.lock() {
        *g = None;
    }
}
