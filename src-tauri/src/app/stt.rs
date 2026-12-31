//! Voice input: Whisper speech recognition on the device (the Whisper code is in crates/app).

use std::sync::Mutex;

use tauri::AppHandle;

use talkdude_app::stt::{self as stt_core, SttModel, SttModelInfo, STT_MODELS};

fn path_of(app: &AppHandle, m: &SttModel) -> Option<std::path::PathBuf> {
    crate::llm::model_path(app, m.file).ok()
}

fn downloaded(app: &AppHandle, m: &SttModel) -> bool {
    path_of(app, m).and_then(|p| std::fs::metadata(p).ok()).map(|x| x.len() == m.size).unwrap_or(false)
}

#[tauri::command]
pub fn td_stt_models(app: AppHandle) -> Vec<SttModelInfo> {
    stt_core::models_info(|f| crate::llm::model_path(&app, f).ok().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0))
}

static LOADED: Mutex<Option<(&'static str, stt_core::Loaded)>> = Mutex::new(None);
static EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Turns 16 kHz mono audio (base64 of little-endian f32) into text.
#[tauri::command]
pub async fn td_transcribe(app: AppHandle, audio: String, model: String, language: String) -> Result<String, String> {
    let pcm = stt_core::decode_audio(&audio)?;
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
        let text = stt_core::transcribe(l, &pcm, &language, &cancelled);
        drop(g);
        free_later();
        text
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Frees the voice model when it hasn't been used for a few minutes.
fn free_later() {
    use std::sync::atomic::{AtomicU64, Ordering};
    static USES: AtomicU64 = AtomicU64::new(0);
    let use_nr = USES.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(4 * 60));
        if USES.load(Ordering::SeqCst) == use_nr {
            td_stt_unload();
        }
    });
}

/// Stops a running transcription.
#[tauri::command]
pub fn td_transcribe_stop() {
    EPOCH.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// Frees the voice model's memory (when it is removed).
#[tauri::command(async)]
pub fn td_stt_unload() {
    if let Ok(mut g) = LOADED.lock() {
        *g = None;
    }
}
