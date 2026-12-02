//! Commands for the Rust UI (talkdude 2). The screen asks; this side holds the
//! keys, talks to the AI providers and keeps the data.

pub mod secrets;
pub mod store;

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};
use tokio::sync::watch;

use talkdude_core::net::{self, Endpoint};
use talkdude_core::{ChatRequest, Conversation, Message, Provider, ProviderKind, Role, StreamEvent};

use secrets::Secrets;
use store::Store;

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
    if provider.id.contains(talkdude_core::MODEL_SEP) {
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

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub system_prompt: String,
    /// "system" | "dark" | "light"
    pub theme: String,
    pub selected_model: String,
}

#[tauri::command]
pub fn td_settings(state: State<'_, AppState>) -> Result<Settings, String> {
    let raw = with_store(&state, |s| s.setting("settings"))?;
    let mut st: Settings = raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default();
    if st.theme.is_empty() {
        st.theme = "system".into();
    }
    Ok(st)
}

#[tauri::command]
pub fn td_settings_save(state: State<'_, AppState>, settings: Settings) -> Result<(), String> {
    let json = serde_json::to_string(&settings).map_err(err)?;
    with_store(&state, |s| s.set_setting("settings", &json))
}

// === Conversations ===

#[tauri::command]
pub fn td_conversations(state: State<'_, AppState>) -> Result<Vec<Conversation>, String> {
    with_store(&state, |s| s.conversations())
}

#[tauri::command]
pub fn td_messages(state: State<'_, AppState>, conversation_id: String) -> Result<Vec<Message>, String> {
    with_store(&state, |s| s.messages(&conversation_id))
}

#[tauri::command]
pub fn td_conversation_create(state: State<'_, AppState>, title: String, model: String) -> Result<Conversation, String> {
    with_store(&state, |s| s.create_conversation(&title, &model))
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
pub fn td_conversation_delete(state: State<'_, AppState>, id: String) -> Result<(), String> {
    if let Ok(r) = state.running.lock() {
        if let Some((_, tx)) = r.get(&id) {
            let _ = tx.send(true);
        }
    }
    with_store(&state, |s| s.delete_conversation(&id))
}

#[tauri::command]
pub fn td_message_add(state: State<'_, AppState>, message: Message) -> Result<Message, String> {
    with_store(&state, |s| s.add_message(message))
}

/// Removes a message and everything after it.
#[tauri::command]
pub fn td_messages_truncate(state: State<'_, AppState>, conversation_id: String, message_id: String) -> Result<(), String> {
    with_store(&state, |s| s.truncate_from(&conversation_id, &message_id))
}

// === Chat ===

/// Streams an answer into `on_event`, then saves it to the conversation and returns it.
/// Returns None when it was stopped before any text arrived.
#[tauri::command]
pub async fn td_chat(
    state: State<'_, AppState>,
    conversation_id: String,
    request: ChatRequest,
    on_event: Channel<StreamEvent>,
) -> Result<Option<Message>, String> {
    let fail = |msg: String| -> Result<Option<Message>, String> {
        let _ = on_event.send(StreamEvent::Error(msg.clone()));
        let _ = on_event.send(StreamEvent::Done);
        Err(msg)
    };
    let Some(p) = with_store(&state, |s| s.provider(&request.provider_id))? else {
        return fail("This model's provider was removed. Pick another model.".into());
    };
    let key = state.secrets.get(&p.id).unwrap_or_default();
    if key.is_empty() && needs_key(&p) {
        return fail(format!("{}: add an API key in Settings first.", p.name));
    }

    static RUN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let run_id = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (tx, rx) = watch::channel(false);
    {
        let mut r = state.running.lock().map_err(err)?;
        if let Some((_, old)) = r.insert(conversation_id.clone(), (run_id, tx)) {
            let _ = old.send(true);
        }
    }

    let mut text = String::new();
    let mut thinking = String::new();
    let mut error: Option<String> = None;
    let ep = Endpoint { kind: p.kind, name: &p.name, base_url: &p.base_url, api_key: &key };
    net::stream_chat(&state.client, &ep, &request.model, &request.system, &request.turns, request.max_tokens, rx.clone(), |ev| {
        match &ev {
            StreamEvent::Text(t) => text.push_str(t),
            StreamEvent::Thinking(t) => thinking.push_str(t),
            StreamEvent::Error(e) => error = Some(e.clone()),
            _ => {}
        }
        let _ = on_event.send(ev);
    })
    .await;
    let stopped = *rx.borrow();
    if let Ok(mut r) = state.running.lock() {
        // Only remove our own entry (a newer answer may have replaced it).
        if r.get(&conversation_id).map(|(id, _)| *id == run_id).unwrap_or(false) {
            r.remove(&conversation_id);
        }
    }
    if text.is_empty() && error.is_none() && stopped {
        return Ok(None);
    }
    if with_store(&state, |s| s.conversation(&conversation_id))?.is_none() {
        return Ok(None); // deleted while answering
    }
    let m = Message {
        id: String::new(),
        conversation_id,
        role: Role::Model,
        text,
        thinking,
        images: vec![],
        error,
        created: 0,
    };
    with_store(&state, |s| s.add_message(m)).map(Some)
}

#[tauri::command]
pub fn td_chat_stop(state: State<'_, AppState>, conversation_id: String) {
    if let Ok(r) = state.running.lock() {
        if let Some((_, tx)) = r.get(&conversation_id) {
            let _ = tx.send(true);
        }
    }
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
}
