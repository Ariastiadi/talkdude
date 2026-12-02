//! Talking to the Rust side of the app (Tauri commands).
//!
//! The screen never sees API keys and never talks to AI providers itself: it
//! asks the backend, which streams answers back through a channel.

use serde::de::DeserializeOwned;
use serde::Serialize;
use wasm_bindgen::prelude::*;

use talkdude_core::{ChatRequest, Conversation, Message, Provider, StreamEvent};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke, catch)]
    async fn tauri_invoke(cmd: &str, args: JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = Channel)]
    type TauriChannel;

    #[wasm_bindgen(constructor, js_namespace = ["window", "__TAURI__", "core"], js_class = Channel)]
    fn new() -> TauriChannel;

    #[wasm_bindgen(method, setter, js_name = onmessage)]
    fn set_onmessage(this: &TauriChannel, f: &js_sys::Function);
}

fn to_js<T: Serialize + ?Sized>(v: &T) -> JsValue {
    v.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).unwrap_or(JsValue::NULL)
}

fn js_error(e: JsValue) -> String {
    e.as_string()
        .or_else(|| js_sys::JSON::stringify(&e).ok().and_then(|s| s.as_string()))
        .unwrap_or_else(|| "Something went wrong.".into())
}

/// True inside the app (the Tauri bridge is present).
pub fn in_app() -> bool {
    let w = web_sys::window().unwrap();
    js_sys::Reflect::get(&w, &"__TAURI__".into()).map(|v| !v.is_undefined()).unwrap_or(false)
}

async fn call<T: DeserializeOwned>(cmd: &str, args: JsValue) -> Result<T, String> {
    if !in_app() {
        return Err("This screen only works inside the talkdude app.".into());
    }
    let v = tauri_invoke(cmd, args).await.map_err(js_error)?;
    serde_wasm_bindgen::from_value(v).map_err(|e| e.to_string())
}

async fn call0(cmd: &str, args: JsValue) -> Result<(), String> {
    if !in_app() {
        return Err("This screen only works inside the talkdude app.".into());
    }
    tauri_invoke(cmd, args).await.map(|_| ()).map_err(js_error)
}

macro_rules! args {
    ($($k:literal : $v:expr),* $(,)?) => {{
        let o = js_sys::Object::new();
        $( let _ = js_sys::Reflect::set(&o, &$k.into(), &to_js(&$v)); )*
        JsValue::from(o)
    }};
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub system_prompt: String,
    pub theme: String,
    pub selected_model: String,
}

pub async fn providers() -> Result<Vec<Provider>, String> {
    call("td_providers", args! {}).await
}

pub async fn provider_save(p: &Provider, api_key: Option<String>) -> Result<Provider, String> {
    call("td_provider_save", args! { "provider": p, "apiKey": api_key }).await
}

pub async fn provider_delete(id: &str) -> Result<(), String> {
    call0("td_provider_delete", args! { "id": id }).await
}

pub async fn provider_models(id: &str, free_only: bool) -> Result<Vec<String>, String> {
    call("td_provider_models", args! { "id": id, "freeOnly": free_only }).await
}

pub async fn settings() -> Result<Settings, String> {
    call("td_settings", args! {}).await
}

pub async fn settings_save(s: &Settings) -> Result<(), String> {
    call0("td_settings_save", args! { "settings": s }).await
}

pub async fn conversations() -> Result<Vec<Conversation>, String> {
    call("td_conversations", args! {}).await
}

pub async fn messages(conversation_id: &str) -> Result<Vec<Message>, String> {
    call("td_messages", args! { "conversationId": conversation_id }).await
}

pub async fn conversation_create(title: &str, model: &str) -> Result<Conversation, String> {
    call("td_conversation_create", args! { "title": title, "model": model }).await
}

pub async fn conversation_rename(id: &str, title: &str) -> Result<(), String> {
    call0("td_conversation_rename", args! { "id": id, "title": title }).await
}

pub async fn conversation_model(id: &str, model: &str) -> Result<(), String> {
    call0("td_conversation_model", args! { "id": id, "model": model }).await
}

pub async fn conversation_delete(id: &str) -> Result<(), String> {
    call0("td_conversation_delete", args! { "id": id }).await
}

pub async fn message_add(m: &Message) -> Result<Message, String> {
    call("td_message_add", args! { "message": m }).await
}

pub async fn messages_truncate(conversation_id: &str, message_id: &str) -> Result<(), String> {
    call0("td_messages_truncate", args! { "conversationId": conversation_id, "messageId": message_id }).await
}

pub async fn chat_stop(conversation_id: &str) -> Result<(), String> {
    call0("td_chat_stop", args! { "conversationId": conversation_id }).await
}

/// Streams an answer: `on_event` gets every piece; returns the saved reply.
pub async fn chat(
    conversation_id: &str,
    request: &ChatRequest,
    on_event: impl FnMut(StreamEvent) + 'static,
) -> Result<Option<Message>, String> {
    if !in_app() {
        return Err("This screen only works inside the talkdude app.".into());
    }
    let mut on_event = on_event;
    let cb = Closure::<dyn FnMut(JsValue)>::new(move |v: JsValue| {
        if let Ok(ev) = serde_wasm_bindgen::from_value::<StreamEvent>(v) {
            on_event(ev);
        }
    });
    let ch = TauriChannel::new();
    ch.set_onmessage(cb.as_ref().unchecked_ref());
    let a = args! { "conversationId": conversation_id, "request": request };
    let _ = js_sys::Reflect::set(&a, &"onEvent".into(), &ch);
    let r = tauri_invoke("td_chat", a).await;
    // The channel may still deliver a last event after the command returns, so the
    // callback must outlive this call (callers ignore events from finished answers).
    cb.forget();
    let v = r.map_err(js_error)?;
    serde_wasm_bindgen::from_value(v).map_err(|e| e.to_string())
}

/// Shows the main window (it starts hidden on desktop so there is no white flash).
pub async fn show_window() {
    if in_app() {
        let _ = tauri_invoke("plugin:window|show", args! { "label": "main" }).await;
    }
}

/// Opens a web link in the browser (never inside the app).
pub async fn open_url(url: &str) {
    if in_app() {
        let _ = tauri_invoke("plugin:opener|open_url", args! { "url": url }).await;
    } else if let Some(w) = web_sys::window() {
        let _ = w.open_with_url_and_target(url, "_blank");
    }
}
