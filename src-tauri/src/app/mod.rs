//! Commands for talkdude 2. The screen asks; this side holds the keys, talks
//! to the AI providers, runs on-device models and keeps the data.

pub mod answer;
pub mod extract;
pub mod learn;
pub mod migrate;
pub mod secrets;
pub mod store;
pub mod stt;
pub mod transfer;

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};
use tokio::sync::watch;

use talkdude_core::characters::{self, Character, Persona};
use talkdude_core::device::{DEVICE_MODELS, DEVICE_PROVIDER_ID};
use talkdude_core::memory::Note;
use talkdude_core::net::{self, Endpoint};
use talkdude_core::{Conversation, FileText, Message, Provider, ProviderKind, Role};

use secrets::Secrets;
use store::{new_id, now_ms, Store};

pub struct AppState {
    store: Mutex<Store>,
    secrets: Secrets,
    client: reqwest::Client,
    /// Answers being written, by conversation id. Sending `true` stops one.
    running: Mutex<HashMap<String, (u64, watch::Sender<bool>)>>,
}

pub fn init(app: &AppHandle) -> Result<(), String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let store = Store::open(&dir.join("talkdude.db")).map_err(|e| e.to_string())?;
    app.manage(AppState {
        store: Mutex::new(store),
        secrets: Secrets::new(dir),
        client: net::client(),
        running: Mutex::new(HashMap::new()),
    });
    Ok(())
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn with_store<T>(state: &AppState, f: impl FnOnce(&Store) -> rusqlite::Result<T>) -> Result<T, String> {
    let s = state.store.lock().map_err(|_| "The database is busy. Try again.".to_string())?;
    f(&s).map_err(err)
}

/// http:// is only allowed for this device and the home network (e.g. Ollama);
/// everything on the internet must use https:// so keys are never sent in the clear.
pub fn check_base_url(raw: &str) -> Result<String, String> {
    let u = url::Url::parse(raw.trim()).map_err(|_| "The Base URL is not a valid address.".to_string())?;
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    if host.is_empty() {
        return Err("The Base URL has no host.".into());
    }
    match u.scheme() {
        "https" => {}
        "http" => {
            let local = host == "localhost"
                || host.ends_with(".local")
                || host.ends_with(".localhost")
                || match host.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
                    Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
                    Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback(),
                    Err(_) => false,
                };
            if !local {
                return Err("Use https:// for servers on the internet (http:// only works for this device or your home network).".into());
            }
        }
        _ => return Err("The Base URL must start with https://".into()),
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("Put the key in the API key field, not in the Base URL.".into());
    }
    Ok(raw.trim().trim_end_matches('/').to_string())
}

fn needs_key(p: &Provider) -> bool {
    !(p.kind == ProviderKind::Openai && check_base_url(&p.base_url).map(|u| u.starts_with("http://")).unwrap_or(false))
}

// === Providers ===

#[tauri::command]
pub fn td_providers(state: State<'_, AppState>) -> Result<Vec<Provider>, String> {
    let mut list = with_store(&state, |s| s.providers())?;
    for p in &mut list {
        p.has_key = state.secrets.has(&p.id);
    }
    Ok(list)
}

/// Saves a provider. `api_key`: None keeps the saved key, "" removes it.
#[tauri::command]
pub fn td_provider_save(state: State<'_, AppState>, mut provider: Provider, api_key: Option<String>) -> Result<Provider, String> {
    provider.base_url = check_base_url(&provider.base_url)?;
    provider.name = provider.name.trim().chars().take(60).collect();
    if provider.name.is_empty() {
        return Err("Give the provider a name.".into());
    }
    if provider.id.trim().is_empty() {
        provider.id = store::new_id();
    }
    if provider.id.contains(talkdude_core::MODEL_SEP) || provider.id == DEVICE_PROVIDER_ID {
        return Err("Invalid provider id.".into());
    }
    let mut seen = std::collections::HashSet::new();
    provider.models = provider
        .models
        .iter()
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty() && seen.insert(m.clone()))
        .collect();
    with_store(&state, |s| s.save_provider(&provider))?;
    if let Some(k) = api_key {
        state.secrets.set(&provider.id, k.trim())?;
    }
    provider.has_key = state.secrets.has(&provider.id);
    Ok(provider)
}

#[tauri::command]
pub fn td_provider_delete(state: State<'_, AppState>, id: String) -> Result<(), String> {
    with_store(&state, |s| s.delete_provider(&id))?;
    state.secrets.set(&id, "")
}

/// Fetches the provider's model list (also tests the key).
#[tauri::command]
pub async fn td_provider_models(state: State<'_, AppState>, id: String, free_only: bool) -> Result<Vec<String>, String> {
    let p = with_store(&state, |s| s.provider(&id))?.ok_or("Provider not found.")?;
    let key = state.secrets.get(&p.id).unwrap_or_default();
    if key.is_empty() && needs_key(&p) {
        return Err(format!("{}: add an API key first.", p.name));
    }
    let ep = Endpoint { kind: p.kind, name: &p.name, base_url: &p.base_url, api_key: &key };
    net::list_models(&state.client, &ep, free_only).await
}

// === Settings ===

fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.0
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Custom instructions; empty means talkdude's own.
    pub system_prompt: String,
    /// "system" | "dark" | "light"
    pub theme: String,
    pub selected_model: String,
    /// Learn facts about the user from chats and use saved notes.
    #[serde(default = "yes")]
    pub learning: bool,
    /// Web search switch in the message box.
    pub web: bool,
    /// On-device thinking models think first.
    pub think: bool,
    /// Read every answer aloud.
    pub auto_read: bool,
    #[serde(default = "one")]
    pub speech_rate: f32,
    /// Data from talkdude 1.x has been moved over.
    pub imported_v1: bool,
    /// Speech model: "tiny" | "base".
    pub stt_model: String,
    /// Speech language: "auto" (Indonesian or English) | "id" | "en" | "any".
    pub stt_language: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            system_prompt: String::new(),
            theme: "system".into(),
            selected_model: String::new(),
            learning: true,
            web: false,
            think: false,
            auto_read: false,
            speech_rate: 1.0,
            imported_v1: false,
            stt_model: "tiny".into(),
            stt_language: "auto".into(),
        }
    }
}

pub fn load_settings(s: &Store) -> Settings {
    let mut st: Settings = s
        .setting("settings")
        .ok()
        .flatten()
        .and_then(|r| serde_json::from_str(&r).ok())
        .unwrap_or_default();
    if st.theme.is_empty() {
        st.theme = "system".into();
    }
    if st.stt_model.is_empty() {
        st.stt_model = "tiny".into();
    }
    if st.stt_language.is_empty() {
        st.stt_language = "auto".into();
    }
    st
}

#[tauri::command]
pub fn td_settings(state: State<'_, AppState>) -> Result<Settings, String> {
    with_store(&state, |s| Ok(load_settings(s)))
}

#[tauri::command]
pub fn td_settings_save(state: State<'_, AppState>, settings: Settings) -> Result<(), String> {
    let mut settings = settings;
    settings.system_prompt = settings.system_prompt.chars().take(20_000).collect();
    settings.speech_rate = settings.speech_rate.clamp(0.5, 2.0);
    let json = serde_json::to_string(&settings).map_err(err)?;
    with_store(&state, |s| s.set_setting("settings", &json))
}

#[tauri::command]
pub fn td_persona(state: State<'_, AppState>) -> Result<Persona, String> {
    with_store(&state, |s| Ok(s.setting("persona")?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()))
}

#[tauri::command]
pub fn td_persona_save(state: State<'_, AppState>, persona: Persona) -> Result<(), String> {
    let p = Persona {
        name: persona.name.trim().chars().take(60).collect(),
        description: persona.description.trim().chars().take(4000).collect(),
    };
    let json = serde_json::to_string(&p).map_err(err)?;
    with_store(&state, |s| s.set_setting("persona", &json))
}

// === Conversations ===

#[tauri::command]
pub fn td_conversations(state: State<'_, AppState>, query: Option<String>) -> Result<Vec<Conversation>, String> {
    match query.map(|q| q.trim().to_string()).filter(|q| !q.is_empty()) {
        Some(q) => with_store(&state, |s| s.search(&q)),
        None => with_store(&state, |s| s.conversations()),
    }
}

#[tauri::command]
pub fn td_messages(state: State<'_, AppState>, conversation_id: String) -> Result<Vec<Message>, String> {
    with_store(&state, |s| s.messages(&conversation_id))
}

/// Starts a chat. With a character, its greeting is the first message.
#[tauri::command]
pub fn td_conversation_create(
    state: State<'_, AppState>,
    title: String,
    model: String,
    character_id: Option<String>,
) -> Result<Conversation, String> {
    with_store(&state, |s| {
        let character = match character_id.as_deref() {
            Some(id) => all_characters(s)?.into_iter().find(|c| c.id == id),
            None => None,
        };
        let title = match &character {
            Some(c) => c.name.clone(),
            None => title,
        };
        let conv = s.create_conversation(&title, &model, character.as_ref().map(|c| c.id.as_str()))?;
        if let Some(c) = character.filter(|c| !c.greeting.trim().is_empty()) {
            let persona: Persona = s.setting("persona")?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
            s.add_message(Message {
                id: String::new(),
                conversation_id: conv.id.clone(),
                role: Role::Model,
                text: characters::fill_names(&c.greeting, &c.name, &persona.name),
                thinking: String::new(),
                images: vec![],
                error: None,
                created: 0,
                files: vec![],
                sources: vec![],
                variants: vec![],
                variant: 0,
            })?;
        }
        Ok(conv)
    })
}

#[tauri::command]
pub fn td_conversation_rename(state: State<'_, AppState>, id: String, title: String) -> Result<(), String> {
    let t: String = title.trim().chars().take(120).collect();
    with_store(&state, |s| s.rename_conversation(&id, if t.is_empty() { "New chat" } else { &t }))
}

#[tauri::command]
pub fn td_conversation_model(state: State<'_, AppState>, id: String, model: String) -> Result<(), String> {
    with_store(&state, |s| s.set_conversation_model(&id, &model))
}

#[tauri::command]
pub fn td_conversation_pin(state: State<'_, AppState>, id: String, pinned: bool) -> Result<(), String> {
    with_store(&state, |s| s.set_pinned(&id, pinned))
}

fn stop_conversation(state: &AppState, id: &str) {
    if let Ok(r) = state.running.lock() {
        if let Some((_, tx)) = r.get(id) {
            let _ = tx.send(true);
        }
    }
}

#[tauri::command]
pub fn td_conversation_delete(state: State<'_, AppState>, id: String) -> Result<(), String> {
    stop_conversation(&state, &id);
    with_store(&state, |s| s.delete_conversation(&id))
}

#[tauri::command]
pub fn td_conversations_delete_all(state: State<'_, AppState>) -> Result<(), String> {
    if let Ok(r) = state.running.lock() {
        for (_, tx) in r.values() {
            let _ = tx.send(true);
        }
    }
    with_store(&state, |s| s.delete_all_conversations())
}

#[tauri::command]
pub fn td_message_add(state: State<'_, AppState>, message: Message) -> Result<Message, String> {
    let mut m = message;
    m.text = m.text.chars().take(200_000).collect();
    if m.images.len() > 6 {
        return Err("Up to 6 pictures per message.".into());
    }
    with_store(&state, |s| s.add_message(m))
}

/// Edits a sent message and removes everything after it (the answer is written again).
#[tauri::command]
pub fn td_message_edit(state: State<'_, AppState>, conversation_id: String, message_id: String, text: String) -> Result<(), String> {
    with_store(&state, |s| {
        s.set_message_text(&message_id, &text)?;
        s.truncate_after(&conversation_id, &message_id)
    })
}

/// Removes a message and everything after it.
#[tauri::command]
pub fn td_messages_truncate(state: State<'_, AppState>, conversation_id: String, message_id: String) -> Result<(), String> {
    with_store(&state, |s| s.truncate_from(&conversation_id, &message_id))
}

#[derive(Serialize)]
pub struct RunOutput {
    output: String,
    error: Option<String>,
}

/// Runs JavaScript from an answer in a sandbox (no files, network or app access).
#[tauri::command]
pub async fn td_run_code(language: String, code: String) -> Result<RunOutput, String> {
    let lang = language.to_ascii_lowercase();
    if !["js", "javascript", "mjs", "node"].contains(&lang.as_str()) {
        return Err("Only JavaScript can be run in talkdude 2.".into());
    }
    if code.len() > 100_000 {
        return Err("This code is too long to run.".into());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let r = crate::run_core::run_js(&code);
            let _ = tx.send(r);
        })
        .map_err(err)?;
    let r = tauri::async_runtime::spawn_blocking(move || rx.recv_timeout(std::time::Duration::from_secs(8)))
        .await
        .map_err(err)?;
    match r {
        Ok(r) => Ok(RunOutput { output: r.output, error: r.error }),
        Err(_) => Ok(RunOutput { output: String::new(), error: Some("Stopped: the code ran for too long.".into()) }),
    }
}

/// Shows another version of an answer.
#[tauri::command]
pub fn td_message_variant(state: State<'_, AppState>, message_id: String, index: usize) -> Result<Message, String> {
    with_store(&state, |s| {
        let mut m = s.message(&message_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if index < m.variants.len() {
            let cur = m.as_variant();
            if let Some(slot) = m.variants.get_mut(m.variant) {
                *slot = cur;
            }
            m.show_variant(index);
            s.update_answer(&m)?;
        }
        Ok(m)
    })
}

#[tauri::command]
pub fn td_chat_stop(state: State<'_, AppState>, conversation_id: String) {
    stop_conversation(&state, &conversation_id);
}

// === Attachments ===

#[tauri::command]
pub async fn td_extract(name: String, data: String) -> Result<FileText, String> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.as_bytes()).map_err(|_| "The file couldn't be read.".to_string())?;
    if bytes.len() > 40 * 1024 * 1024 {
        return Err(format!("{name} is too big (over 40 MB)."));
    }
    tauri::async_runtime::spawn_blocking(move || extract::extract(&name, &bytes)).await.map_err(err)?
}

// === Memory ===

#[tauri::command]
pub fn td_notes(state: State<'_, AppState>) -> Result<Vec<Note>, String> {
    with_store(&state, |s| s.notes())
}

#[tauri::command]
pub fn td_note_add(state: State<'_, AppState>, text: String) -> Result<(), String> {
    with_store(&state, |s| answer::add_note(s, &text).map(|_| ()))
}

#[tauri::command]
pub fn td_note_update(state: State<'_, AppState>, id: String, text: String) -> Result<(), String> {
    let text = text.trim().to_string();
    with_store(&state, |s| {
        if text.is_empty() {
            return s.delete_note(&id);
        }
        let old = s.notes()?.into_iter().find(|n| n.id == id);
        let created = old.as_ref().map(|n| n.created).unwrap_or_else(now_ms);
        let uses = old.map(|n| n.uses).unwrap_or(0);
        s.put_note(&Note { id: id.clone(), text: text.clone(), created, updated: now_ms(), uses })
    })
}

#[tauri::command]
pub fn td_note_delete(state: State<'_, AppState>, id: String) -> Result<(), String> {
    with_store(&state, |s| s.delete_note(&id))
}

#[tauri::command]
pub fn td_notes_clear(state: State<'_, AppState>) -> Result<(), String> {
    with_store(&state, |s| s.clear_notes())
}

// === Characters ===

/// Built-ins (with the user's edits) and the user's own characters.
pub fn all_characters(s: &Store) -> rusqlite::Result<Vec<Character>> {
    let stored = s.stored_characters()?;
    let mut list: Vec<Character> = stored.iter().filter(|c| !c.id.starts_with("builtin-")).cloned().collect();
    for b in characters::built_in() {
        list.push(stored.iter().find(|c| c.id == b.id).cloned().unwrap_or(b));
    }
    Ok(list)
}

#[tauri::command]
pub fn td_characters(state: State<'_, AppState>) -> Result<Vec<Character>, String> {
    with_store(&state, all_characters)
}

#[tauri::command]
pub fn td_character_save(state: State<'_, AppState>, character: Character) -> Result<Character, String> {
    let mut c = character;
    c.name = c.name.trim().chars().take(60).collect();
    if c.name.is_empty() {
        return Err("Give the character a name.".into());
    }
    if c.avatar.len() > 400_000 {
        return Err("The picture is too big.".into());
    }
    if c.id.trim().is_empty() {
        c.id = new_id();
        c.built_in = false;
    }
    c.built_in = c.id.starts_with("builtin-");
    c.customized = c.built_in;
    c.updated = now_ms();
    with_store(&state, |s| s.put_character(&c))?;
    Ok(c)
}

/// Deletes the user's character, or resets an edited built-in.
#[tauri::command]
pub fn td_character_delete(state: State<'_, AppState>, id: String) -> Result<(), String> {
    with_store(&state, |s| s.delete_character(&id))
}

// === On-device models ===

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceModelInfo {
    #[serde(flatten)]
    model: talkdude_core::device::DeviceModel,
    file: String,
    vision_file: Option<String>,
    downloaded: bool,
    vision_downloaded: bool,
}

#[tauri::command]
pub fn td_device_models(app: AppHandle) -> Result<Vec<DeviceModelInfo>, String> {
    let dir = app.path().app_data_dir().map_err(err)?.join("models");
    let size_of = |f: &str| std::fs::metadata(dir.join(f)).map(|m| m.len()).unwrap_or(0);
    Ok(DEVICE_MODELS
        .iter()
        .map(|m| DeviceModelInfo {
            model: m.clone(),
            file: m.file().into(),
            vision_file: m.vision_file().map(String::from),
            downloaded: size_of(m.file()) == m.size,
            vision_downloaded: m.vision_file().map(|f| size_of(f) == m.vision_size).unwrap_or(false),
        })
        .collect())
}

// === Moving over from talkdude 1.x ===

#[tauri::command]
pub fn td_import_v1(state: State<'_, AppState>, data: serde_json::Value) -> Result<migrate::ImportSummary, String> {
    let imported = {
        let mut s = state.store.lock().map_err(|_| "The database is busy. Try again.".to_string())?;
        s.transaction(|s| migrate::import(s, &data)).map_err(err)?
    };
    for (id, key) in &imported.keys {
        state.secrets.set(id, key)?;
    }
    with_store(&state, |s| {
        let mut st = load_settings(s);
        st.imported_v1 = true;
        s.set_setting("settings", &serde_json::to_string(&st).unwrap_or_default())
    })?;
    Ok(imported.summary)
}

#[cfg(test)]
mod tests {
    use super::check_base_url;

    #[test]
    fn base_urls() {
        assert_eq!(check_base_url("https://api.groq.com/openai/v1/").unwrap(), "https://api.groq.com/openai/v1");
        assert!(check_base_url("http://localhost:11434/v1").is_ok());
        assert!(check_base_url("http://192.168.1.20:11434/v1").is_ok());
        assert!(check_base_url("http://mybox.local:11434/v1").is_ok());
        assert!(check_base_url("http://api.example.com/v1").is_err());
        assert!(check_base_url("ftp://x").is_err());
        assert!(check_base_url("https://user:pw@api.example.com").is_err());
        assert!(check_base_url("https://").is_err());
    }

    #[test]
    fn settings_defaults() {
        let s: super::Settings = serde_json::from_str("{}").unwrap();
        assert!(s.learning);
        assert_eq!(s.speech_rate, 1.0);
        let old: super::Settings = serde_json::from_str(r#"{"theme":"dark","selectedModel":"a::b"}"#).unwrap();
        assert!(old.learning && old.theme == "dark");
    }
}
