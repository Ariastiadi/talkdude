//! Talking to the Rust side of the app (Tauri commands).
//!
//! The screen never sees API keys and never talks to AI providers itself: it
//! asks the backend, which streams answers back through a channel.

use serde::de::DeserializeOwned;
use serde::Serialize;
use wasm_bindgen::prelude::*;

use talkdude_core::characters::{Character, Persona};
use talkdude_core::memory::Note;
use talkdude_core::{AnswerOptions, ChatTools, Conversation, FileText, Image, Message, PinnedMemory, Provider, StreamEvent};

#[cfg(not(feature = "web"))]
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

// The Edge version: the same commands, answered by the worker (web/).
#[cfg(feature = "web")]
async fn tauri_invoke(cmd: &str, args: JsValue) -> Result<JsValue, JsValue> {
    crate::web::invoke(cmd, args).await
}
#[cfg(feature = "web")]
type TauriChannel = crate::web::Channel;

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
    if cfg!(feature = "web") {
        return true;
    }
    let w = web_sys::window().unwrap();
    js_sys::Reflect::get(&w, &"__TAURI__".into()).map(|v| !v.is_undefined()).unwrap_or(false)
}

pub const NOT_IN_APP: &str = "This screen only works inside the talkdude app.";

async fn call<T: DeserializeOwned>(cmd: &str, args: JsValue) -> Result<T, String> {
    if !in_app() {
        return Err(NOT_IN_APP.into());
    }
    let v = tauri_invoke(cmd, args).await.map_err(js_error)?;
    serde_wasm_bindgen::from_value(v).map_err(|e| e.to_string())
}

async fn call0(cmd: &str, args: JsValue) -> Result<(), String> {
    if !in_app() {
        return Err(NOT_IN_APP.into());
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

fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.0
}
fn high() -> String {
    "high".into()
}

/// One of the user's own instructions (used when switched on).
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Default, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Instruction {
    pub id: String,
    pub text: String,
    pub on: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub system_prompt: String,
    pub theme: String,
    pub selected_model: String,
    #[serde(default = "yes")]
    pub learning: bool,
    pub web: bool,
    pub think: bool,
    pub auto_read: bool,
    #[serde(default = "one")]
    pub speech_rate: f32,
    pub imported_v1: bool,
    pub imported_v1_extras: bool,
    pub imported_v1_tools: bool,
    pub stt_model: String,
    pub stt_language: String,
    #[serde(default = "high")]
    pub thinking_level: String,
    pub code_execution: bool,
    pub safety_off: bool,
    #[serde(default = "yes")]
    pub fallback: bool,
    pub instructions: Vec<Instruction>,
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
            imported_v1_extras: false,
            imported_v1_tools: false,
            stt_model: "tiny".into(),
            stt_language: "auto".into(),
            thinking_level: "high".into(),
            code_execution: false,
            safety_off: false,
            fallback: true,
            instructions: vec![],
        }
    }
}

#[derive(serde::Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SttModelInfo {
    pub key: String,
    pub name: String,
    pub url: String,
    pub file: String,
    pub size: u64,
    pub note: String,
    pub downloaded: bool,
}

#[derive(serde::Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct RunOutput {
    pub output: String,
    pub error: Option<String>,
}

#[derive(serde::Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct RestoreSummary {
    pub conversations: usize,
    pub notes: usize,
    pub characters: usize,
}

pub async fn message_variant(message_id: &str, index: usize) -> Result<Message, String> {
    call("td_message_variant", args! { "messageId": message_id, "index": index }).await
}
pub async fn message_set_text(message_id: &str, text: &str) -> Result<Message, String> {
    call("td_message_set_text", args! { "messageId": message_id, "text": text }).await
}
/// Runs JavaScript from an answer: in a Web Worker in the app, in the backend (Boa) in the Edge version.
pub async fn run_code(language: &str, code: &str) -> Result<RunOutput, String> {
    if cfg!(feature = "web") {
        return call("td_run_code", args! { "language": language, "code": code }).await;
    }
    if !talkdude_core::markdown::runnable(language) {
        return Err("Only JavaScript can be run in talkdude 2.".into());
    }
    crate::runner::run_js(code).await
}
pub async fn export_chat(conversation_id: &str) -> Result<String, String> {
    call("td_export_chat", args! { "conversationId": conversation_id }).await
}
pub async fn save_file(name: &str, data_b64: &str, mime: &str) -> Result<String, String> {
    call("td_save_file", args! { "name": name, "data": data_b64, "mime": mime }).await
}
pub async fn backup() -> Result<String, String> {
    call("td_backup", args! {}).await
}
pub async fn restore(data: &str) -> Result<RestoreSummary, String> {
    call("td_restore", args! { "data": data }).await
}
pub async fn character_import(name: &str, data_b64: &str, avatar: Option<String>) -> Result<Character, String> {
    call("td_character_import", args! { "name": name, "data": data_b64, "avatar": avatar }).await
}
pub async fn character_export(id: &str) -> Result<String, String> {
    call("td_character_export", args! { "id": id }).await
}

pub async fn stt_models() -> Result<Vec<SttModelInfo>, String> {
    call("td_stt_models", args! {}).await
}
pub async fn transcribe(audio_b64: &str, model: &str, language: &str) -> Result<String, String> {
    call("td_transcribe", args! { "audio": audio_b64, "model": model, "language": language }).await
}
pub async fn transcribe_stop() -> Result<(), String> {
    call0("td_transcribe_stop", args! {}).await
}
pub async fn stt_unload() -> Result<(), String> {
    call0("td_stt_unload", args! {}).await
}

#[derive(serde::Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DeviceModelInfo {
    pub key: String,
    pub name: String,
    pub url: String,
    pub size: u64,
    pub vision_url: Option<String>,
    pub vision_size: u64,
    pub thinks: bool,
    pub note: String,
    pub file: String,
    pub vision_file: Option<String>,
    pub downloaded: bool,
    pub vision_downloaded: bool,
}

#[derive(serde::Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    pub conversations: usize,
    pub messages: usize,
    pub providers: usize,
    pub notes: usize,
    pub characters: usize,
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
pub async fn persona() -> Result<Persona, String> {
    call("td_persona", args! {}).await
}
pub async fn persona_save(p: &Persona) -> Result<(), String> {
    call0("td_persona_save", args! { "persona": p }).await
}
pub async fn conversations(query: Option<String>) -> Result<Vec<Conversation>, String> {
    call("td_conversations", args! { "query": query }).await
}
pub async fn messages(conversation_id: &str) -> Result<Vec<Message>, String> {
    call("td_messages", args! { "conversationId": conversation_id }).await
}
pub async fn conversation_create(title: &str, model: &str, character_id: Option<String>) -> Result<Conversation, String> {
    call("td_conversation_create", args! { "title": title, "model": model, "characterId": character_id }).await
}
pub async fn conversation_rename(id: &str, title: &str) -> Result<(), String> {
    call0("td_conversation_rename", args! { "id": id, "title": title }).await
}
pub async fn conversation_model(id: &str, model: &str) -> Result<(), String> {
    call0("td_conversation_model", args! { "id": id, "model": model }).await
}
pub async fn conversation_pin(id: &str, pinned: bool) -> Result<(), String> {
    call0("td_conversation_pin", args! { "id": id, "pinned": pinned }).await
}
pub async fn conversation_delete(id: &str) -> Result<(), String> {
    call0("td_conversation_delete", args! { "id": id }).await
}
pub async fn conversations_delete_all() -> Result<(), String> {
    call0("td_conversations_delete_all", args! {}).await
}
pub async fn message_add(m: &Message) -> Result<Message, String> {
    call("td_message_add", args! { "message": m }).await
}
pub async fn message_edit(conversation_id: &str, message_id: &str, text: &str) -> Result<Message, String> {
    call("td_message_edit", args! { "conversationId": conversation_id, "messageId": message_id, "text": text }).await
}
pub async fn message_branch(conversation_id: &str, message_id: &str, index: usize) -> Result<Vec<Message>, String> {
    call("td_message_branch", args! { "conversationId": conversation_id, "messageId": message_id, "index": index }).await
}
pub async fn conversation_branch(conversation_id: &str, message_id: &str) -> Result<Conversation, String> {
    call("td_conversation_branch", args! { "conversationId": conversation_id, "messageId": message_id }).await
}
pub async fn conversation_title(conversation_id: &str, model: &str) -> Result<String, String> {
    call("td_conversation_title", args! { "conversationId": conversation_id, "model": model }).await
}
pub async fn conversations_archive(ids: &[String], archived: bool) -> Result<(), String> {
    call0("td_conversations_archive", args! { "ids": ids, "archived": archived }).await
}
pub async fn conversation_tools(id: &str, tools: &ChatTools) -> Result<(), String> {
    call0("td_conversation_tools", args! { "id": id, "tools": tools }).await
}
pub async fn gemini_upload_start(provider_id: &str, name: &str, mime: &str, size: u64) -> Result<String, String> {
    call("td_gemini_upload_start", args! { "providerId": provider_id, "name": name, "mime": mime, "size": size }).await
}
pub async fn gemini_upload_chunk(upload_id: &str, offset: u64, data: &str, last: bool) -> Result<Option<Image>, String> {
    call("td_gemini_upload_chunk", args! { "uploadId": upload_id, "offset": offset, "data": data, "last": last }).await
}
pub async fn gemini_upload_cancel(upload_id: &str) {
    let _ = call0("td_gemini_upload_cancel", args! { "uploadId": upload_id }).await;
}
pub async fn chat_memory_add(conversation_id: &str, text: &str) -> Result<Vec<PinnedMemory>, String> {
    call("td_chat_memory_add", args! { "conversationId": conversation_id, "text": text }).await
}
pub async fn chat_memory_remove(conversation_id: &str, id: &str) -> Result<Vec<PinnedMemory>, String> {
    call("td_chat_memory_remove", args! { "conversationId": conversation_id, "id": id }).await
}
pub async fn messages_truncate(conversation_id: &str, message_id: &str) -> Result<(), String> {
    call0("td_messages_truncate", args! { "conversationId": conversation_id, "messageId": message_id }).await
}
pub async fn chat_stop(conversation_id: &str) -> Result<(), String> {
    call0("td_chat_stop", args! { "conversationId": conversation_id }).await
}
pub async fn extract(name: &str, data_b64: &str) -> Result<FileText, String> {
    call("td_extract", args! { "name": name, "data": data_b64 }).await
}
pub async fn notes() -> Result<Vec<Note>, String> {
    call("td_notes", args! {}).await
}
pub async fn note_add(text: &str) -> Result<(), String> {
    call0("td_note_add", args! { "text": text }).await
}
pub async fn note_update(id: &str, text: &str) -> Result<(), String> {
    call0("td_note_update", args! { "id": id, "text": text }).await
}
pub async fn note_delete(id: &str) -> Result<(), String> {
    call0("td_note_delete", args! { "id": id }).await
}
pub async fn notes_clear() -> Result<(), String> {
    call0("td_notes_clear", args! {}).await
}
pub async fn characters() -> Result<Vec<Character>, String> {
    call("td_characters", args! {}).await
}
pub async fn character_save(c: &Character) -> Result<Character, String> {
    call("td_character_save", args! { "character": c }).await
}
pub async fn character_delete(id: &str) -> Result<(), String> {
    call0("td_character_delete", args! { "id": id }).await
}
pub async fn device_models() -> Result<Vec<DeviceModelInfo>, String> {
    call("td_device_models", args! {}).await
}
pub async fn device_delete(file: &str) -> Result<(), String> {
    call0("llm_delete", args! { "file": file }).await
}
pub async fn device_cancel(file: &str) -> Result<(), String> {
    call0("llm_cancel_download", args! { "file": file }).await
}
pub async fn import_v1(data: &serde_json::Value) -> Result<ImportSummary, String> {
    call("td_import_v1", args! { "data": data }).await
}
#[cfg_attr(feature = "web", allow(dead_code))]
pub async fn import_v1_extras(data: &serde_json::Value) -> Result<(), String> {
    call0("td_import_v1_extras", args! { "data": data }).await
}

/// Downloads a model file; `on_progress` gets the bytes written so far.
pub async fn device_download(url: &str, file: &str, on_progress: impl FnMut(u64) + 'static) -> Result<(), String> {
    if !in_app() {
        return Err(NOT_IN_APP.into());
    }
    let mut on_progress = on_progress;
    let cb = Closure::<dyn FnMut(JsValue)>::new(move |v: JsValue| {
        if let Some(n) = v.as_f64() {
            on_progress(n as u64);
        }
    });
    let ch = TauriChannel::new();
    ch.set_onmessage(cb.as_ref().unchecked_ref());
    let a = args! { "url": url, "file": file };
    let _ = js_sys::Reflect::set(&a, &"onProgress".into(), ch.as_ref());
    let r = tauri_invoke("llm_download", a).await;
    cb.forget();
    r.map(|_| ()).map_err(js_error)
}

/// Writes an answer: `on_event` gets every piece; returns the saved reply.
pub async fn chat(
    conversation_id: &str,
    options: &AnswerOptions,
    now: &str,
    on_event: impl FnMut(StreamEvent) + 'static,
) -> Result<Option<Message>, String> {
    if !in_app() {
        return Err(NOT_IN_APP.into());
    }
    let mut on_event = on_event;
    let cb = Closure::<dyn FnMut(JsValue)>::new(move |v: JsValue| {
        if let Ok(ev) = serde_wasm_bindgen::from_value::<StreamEvent>(v) {
            on_event(ev);
        }
    });
    let ch = TauriChannel::new();
    ch.set_onmessage(cb.as_ref().unchecked_ref());
    let a = args! { "conversationId": conversation_id, "options": options, "now": now };
    let _ = js_sys::Reflect::set(&a, &"onEvent".into(), ch.as_ref());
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
