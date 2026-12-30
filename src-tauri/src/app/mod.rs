//! Tauri commands for talkdude 2. The work itself is done by the shared app
//! backend (crates/app); this file connects it to Tauri: the data folder, the
//! key store, llama.cpp, saving files, and the commands the screen calls.

pub mod device;
pub mod secrets;
pub mod stt;
pub mod transfer;

use std::future::Future;
use std::sync::Arc;

use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};
use tokio::sync::watch;

use talkdude_app::store::Store;
use talkdude_app::{App, DeviceJob, DeviceModelInfo, Emit, Host, ImportSummary, RestoreSummary, Settings};
use talkdude_core::characters::{Character, Persona};
use talkdude_core::memory::Note;
use talkdude_core::{AnswerOptions, ChatTools, Conversation, FileText, Image, Message, PinnedMemory, Provider, StreamEvent};

use secrets::Secrets;

pub struct TauriHost {
    app: AppHandle,
    secrets: Secrets,
}

pub type AppState = Arc<App<TauriHost>>;

pub fn init(app: &AppHandle) -> Result<(), String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let store = Store::open(&dir.join("talkdude.db")).map_err(|e| e.to_string())?;
    let host = TauriHost { app: app.clone(), secrets: Secrets::new(dir) };
    app.manage::<AppState>(Arc::new(App::new(store, host)));
    Ok(())
}

impl Host for TauriHost {
    fn secret(&self, provider_id: &str) -> Option<String> {
        self.secrets.get(provider_id)
    }

    fn set_secret(&self, provider_id: &str, key: &str) -> Result<(), String> {
        self.secrets.set(provider_id, key)
    }

    fn model_size(&self, file: &str) -> u64 {
        crate::llm::model_path(&self.app, file).ok().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0)
    }

    fn is_phone(&self) -> bool {
        cfg!(any(target_os = "android", target_os = "ios"))
    }

    fn spawn(&self, work: impl Future<Output = ()> + talkdude_app::MaybeSend + 'static) {
        tauri::async_runtime::spawn(work);
    }

    async fn save_file(&self, name: String, bytes: Vec<u8>, mime: String) -> Result<String, String> {
        transfer::save_file(&self.app, &name, bytes, &mime).await
    }

    async fn run_device(&self, job: DeviceJob, cancel: watch::Receiver<bool>, emit: Emit) {
        device::run(&self.app, self.is_phone(), job, cancel, emit).await
    }

    /// The app runs "Run" code on the screen (a Web Worker), not here.
    async fn run_js(&self, _code: String) -> talkdude_app::run::RunResult {
        talkdude_app::run::RunResult { output: String::new(), error: Some("Run happens on the screen in this version.".into()) }
    }

    async fn extract(&self, name: String, bytes: Vec<u8>) -> Result<FileText, String> {
        tauri::async_runtime::spawn_blocking(move || talkdude_app::extract::extract(&name, &bytes))
            .await
            .map_err(|e| e.to_string())?
    }
}

// === Providers ===

#[tauri::command(async)]
pub fn td_providers(state: State<'_, AppState>) -> Result<Vec<Provider>, String> {
    state.providers()
}

/// Saves a provider. `api_key`: None keeps the saved key, "" removes it.
#[tauri::command(async)]
pub fn td_provider_save(state: State<'_, AppState>, provider: Provider, api_key: Option<String>) -> Result<Provider, String> {
    state.provider_save(provider, api_key)
}

#[tauri::command(async)]
pub fn td_provider_delete(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.provider_delete(&id)
}

#[tauri::command]
pub async fn td_provider_models(state: State<'_, AppState>, id: String, free_only: bool) -> Result<Vec<String>, String> {
    state.provider_models(&id, free_only).await
}

// === Settings ===

#[tauri::command]
pub fn td_settings(state: State<'_, AppState>) -> Result<Settings, String> {
    state.settings()
}

#[tauri::command]
pub fn td_settings_save(state: State<'_, AppState>, settings: Settings) -> Result<(), String> {
    state.settings_save(settings)
}

#[tauri::command]
pub fn td_persona(state: State<'_, AppState>) -> Result<Persona, String> {
    state.persona()
}

#[tauri::command]
pub fn td_persona_save(state: State<'_, AppState>, persona: Persona) -> Result<(), String> {
    state.persona_save(persona)
}

// === Conversations ===

#[tauri::command(async)]
pub fn td_conversations(state: State<'_, AppState>, query: Option<String>) -> Result<Vec<Conversation>, String> {
    state.conversations(query)
}

#[tauri::command(async)]
pub fn td_messages(state: State<'_, AppState>, conversation_id: String) -> Result<Vec<Message>, String> {
    state.messages(&conversation_id)
}

#[tauri::command]
pub fn td_conversation_create(state: State<'_, AppState>, title: String, model: String, character_id: Option<String>) -> Result<Conversation, String> {
    state.conversation_create(title, model, character_id)
}

#[tauri::command]
pub fn td_conversation_rename(state: State<'_, AppState>, id: String, title: String) -> Result<(), String> {
    state.conversation_rename(&id, &title)
}

#[tauri::command]
pub fn td_conversation_model(state: State<'_, AppState>, id: String, model: String) -> Result<(), String> {
    state.conversation_model(&id, &model)
}

#[tauri::command]
pub fn td_conversation_pin(state: State<'_, AppState>, id: String, pinned: bool) -> Result<(), String> {
    state.conversation_pin(&id, pinned)
}

#[tauri::command]
pub fn td_conversation_delete(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.conversation_delete(&id)
}

#[tauri::command]
pub fn td_conversations_delete_all(state: State<'_, AppState>) -> Result<(), String> {
    state.conversations_delete_all()
}

#[tauri::command]
pub fn td_message_add(state: State<'_, AppState>, message: Message) -> Result<Message, String> {
    state.message_add(message)
}

#[tauri::command]
pub fn td_message_edit(state: State<'_, AppState>, conversation_id: String, message_id: String, text: String) -> Result<Message, String> {
    state.message_edit(&conversation_id, &message_id, &text)
}

#[tauri::command(async)]
pub fn td_message_branch(state: State<'_, AppState>, conversation_id: String, message_id: String, index: usize) -> Result<Vec<Message>, String> {
    state.message_branch(&conversation_id, &message_id, index)
}

#[tauri::command(async)]
pub fn td_conversation_branch(state: State<'_, AppState>, conversation_id: String, message_id: String) -> Result<Conversation, String> {
    state.conversation_branch(&conversation_id, &message_id)
}

#[tauri::command]
pub async fn td_conversation_title(state: State<'_, AppState>, conversation_id: String, model: String) -> Result<String, String> {
    state.conversation_title(&conversation_id, &model).await
}

#[tauri::command(async)]
pub fn td_conversations_archive(state: State<'_, AppState>, ids: Vec<String>, archived: bool) -> Result<(), String> {
    state.conversations_archive(&ids, archived)
}

#[tauri::command(async)]
pub fn td_conversation_tools(state: State<'_, AppState>, id: String, tools: ChatTools) -> Result<(), String> {
    state.conversation_tools(&id, tools)
}

#[tauri::command]
pub async fn td_gemini_upload_start(state: State<'_, AppState>, provider_id: String, name: String, mime: String, size: u64) -> Result<String, String> {
    state.gemini_upload_start(&provider_id, &name, &mime, size).await
}

#[tauri::command]
pub async fn td_gemini_upload_chunk(state: State<'_, AppState>, upload_id: String, offset: u64, data: String, last: bool) -> Result<Option<Image>, String> {
    state.gemini_upload_chunk(&upload_id, offset, &data, last).await
}

#[tauri::command]
pub fn td_gemini_upload_cancel(state: State<'_, AppState>, upload_id: String) {
    state.gemini_upload_cancel(&upload_id)
}

#[tauri::command(async)]
pub fn td_chat_memory_add(state: State<'_, AppState>, conversation_id: String, text: String) -> Result<Vec<PinnedMemory>, String> {
    state.chat_memory_add(&conversation_id, &text)
}

#[tauri::command(async)]
pub fn td_chat_memory_remove(state: State<'_, AppState>, conversation_id: String, id: String) -> Result<Vec<PinnedMemory>, String> {
    state.chat_memory_remove(&conversation_id, &id)
}

#[tauri::command]
pub fn td_messages_truncate(state: State<'_, AppState>, conversation_id: String, message_id: String) -> Result<(), String> {
    state.messages_truncate(&conversation_id, &message_id)
}

#[tauri::command]
pub fn td_message_set_text(state: State<'_, AppState>, message_id: String, text: String) -> Result<Message, String> {
    state.message_set_text(&message_id, &text)
}

#[tauri::command]
pub fn td_message_variant(state: State<'_, AppState>, message_id: String, index: usize) -> Result<Message, String> {
    state.message_variant(&message_id, index)
}


#[tauri::command]
pub fn td_chat_stop(state: State<'_, AppState>, conversation_id: String) {
    state.stop(&conversation_id)
}

#[tauri::command]
pub async fn td_chat(
    state: State<'_, AppState>,
    conversation_id: String,
    options: AnswerOptions,
    now: Option<String>,
    on_event: Channel<StreamEvent>,
) -> Result<Option<Message>, String> {
    let app: AppState = state.inner().clone();
    // Words are passed on in small bunches (every ~50 ms at most) instead of one
    // message per word: each message to the screen costs time, most on phones.
    let pending = std::sync::Mutex::new((String::new(), String::new(), std::time::Instant::now()));
    let sink: talkdude_app::Sink = Arc::new(move |ev| {
        let Ok(mut p) = pending.lock() else {
            let _ = on_event.send(ev);
            return;
        };
        let flush = |p: &mut (String, String, std::time::Instant)| {
            if !p.1.is_empty() {
                let _ = on_event.send(StreamEvent::Thinking(std::mem::take(&mut p.1)));
            }
            if !p.0.is_empty() {
                let _ = on_event.send(StreamEvent::Text(std::mem::take(&mut p.0)));
            }
            p.2 = std::time::Instant::now();
        };
        match ev {
            StreamEvent::Text(t) => {
                if !p.1.is_empty() {
                    flush(&mut *p);
                }
                p.0.push_str(&t);
            }
            StreamEvent::Thinking(t) => {
                if !p.0.is_empty() {
                    flush(&mut *p);
                }
                p.1.push_str(&t);
            }
            other => {
                flush(&mut *p);
                let _ = on_event.send(other);
                return;
            }
        }
        if p.2.elapsed() >= std::time::Duration::from_millis(50) {
            flush(&mut *p);
        }
    });
    app.chat(conversation_id, options, now, sink).await
}

// === Attachments ===

#[tauri::command]
pub async fn td_extract(state: State<'_, AppState>, name: String, data: String) -> Result<FileText, String> {
    state.extract(name, &data).await
}

// === Memory ===

#[tauri::command]
pub fn td_notes(state: State<'_, AppState>) -> Result<Vec<Note>, String> {
    state.notes()
}

#[tauri::command]
pub fn td_note_add(state: State<'_, AppState>, text: String) -> Result<(), String> {
    state.note_add(&text)
}

#[tauri::command]
pub fn td_note_update(state: State<'_, AppState>, id: String, text: String) -> Result<(), String> {
    state.note_update(&id, &text)
}

#[tauri::command]
pub fn td_note_delete(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.note_delete(&id)
}

#[tauri::command]
pub fn td_notes_clear(state: State<'_, AppState>) -> Result<(), String> {
    state.notes_clear()
}

// === Characters ===

#[tauri::command]
pub fn td_characters(state: State<'_, AppState>) -> Result<Vec<Character>, String> {
    state.characters()
}

#[tauri::command]
pub fn td_character_save(state: State<'_, AppState>, character: Character) -> Result<Character, String> {
    state.character_save(character)
}

#[tauri::command]
pub fn td_character_delete(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.character_delete(&id)
}

#[tauri::command(async)]
pub fn td_character_import(state: State<'_, AppState>, name: String, data: String, avatar: Option<String>) -> Result<Character, String> {
    state.character_import(&name, &data, avatar)
}

#[tauri::command]
pub async fn td_character_export(state: State<'_, AppState>, id: String) -> Result<String, String> {
    state.character_export(&id).await
}

// === Files ===

#[tauri::command]
pub async fn td_export_chat(state: State<'_, AppState>, conversation_id: String) -> Result<String, String> {
    state.export_chat(&conversation_id).await
}

#[tauri::command]
pub async fn td_save_file(state: State<'_, AppState>, name: String, data: String, mime: String) -> Result<String, String> {
    state.save_file(&name, &data, &mime).await
}

#[tauri::command]
pub async fn td_backup(state: State<'_, AppState>) -> Result<String, String> {
    state.backup().await
}

#[tauri::command(async)]
pub fn td_restore(state: State<'_, AppState>, data: String) -> Result<RestoreSummary, String> {
    state.restore(&data)
}

// === On-device models ===

#[tauri::command]
pub fn td_device_models(state: State<'_, AppState>) -> Vec<DeviceModelInfo> {
    state.device_models()
}

// === Moving over from talkdude 1.x ===

#[tauri::command(async)]
pub fn td_import_v1(state: State<'_, AppState>, data: serde_json::Value) -> Result<ImportSummary, String> {
    state.import_v1(data)
}

#[tauri::command(async)]
pub fn td_import_v1_extras(state: State<'_, AppState>, data: serde_json::Value) -> Result<(), String> {
    state.import_v1_extras(data)
}
