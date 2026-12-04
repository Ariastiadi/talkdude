//! talkdude for Microsoft Edge: the app backend, running in a worker next to
//! the screen. It answers the same commands as the Tauri app, using SQLite in
//! the browser's private storage (OPFS) and fetching from the internet itself.

mod bpe;
mod host;
mod llm;
mod opfs;

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use serde::Serialize;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use talkdude_app::store::Store;
use talkdude_app::stt::{self, STT_MODELS};
use talkdude_app::{App, Settings};
use talkdude_core::StreamEvent;

use host::WebHost;

type WebApp = Arc<App<WebHost>>;

thread_local! {
    static APP: RefCell<Option<WebApp>> = const { RefCell::new(None) };
    static FAILED: RefCell<Option<String>> = const { RefCell::new(None) };
    static CANCELLED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static STT: RefCell<Option<(&'static str, stt::Loaded)>> = const { RefCell::new(None) };
    static STT_EPOCH: RefCell<u64> = const { RefCell::new(0) };
}

fn scope() -> web_sys::DedicatedWorkerGlobalScope {
    js_sys::global().unchecked_into()
}

/// Sends a message to the screen.
pub fn post(v: &JsValue) {
    let _ = scope().post_message(v);
}

fn to_js<T: Serialize + ?Sized>(v: &T) -> JsValue {
    v.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).unwrap_or(JsValue::NULL)
}

fn obj(pairs: &[(&str, JsValue)]) -> JsValue {
    let o = js_sys::Object::new();
    for (k, v) in pairs {
        let _ = js_sys::Reflect::set(&o, &(*k).into(), v);
    }
    o.into()
}

fn post_channel(id: f64, data: JsValue) {
    post(&obj(&[("channel", JsValue::from_f64(id)), ("data", data)]));
}

async fn start() -> Result<(), String> {
    sqlite_wasm_vfs::sahpool::install::<sqlite_wasm_rs::WasmOsCallback>(&sqlite_wasm_vfs::sahpool::OpfsSAHPoolCfg::default(), true)
        .await
        .map_err(|e| format!("The browser's storage could not be opened. If talkdude is already open in another window or tab, close it and try again. ({e:?})"))?;
    let store = Store::open(std::path::Path::new("talkdude.db")).map_err(|e| e.to_string())?;
    let keys = rusqlite::Connection::open("keys.db").map_err(|e| e.to_string())?;
    opfs::scan().await;
    let app = Arc::new(App::new(store, WebHost::new(keys)?));
    APP.with(|a| *a.borrow_mut() = Some(app));
    Ok(())
}

async fn app() -> Result<WebApp, String> {
    loop {
        if let Some(a) = APP.with(|a| a.borrow().clone()) {
            return Ok(a);
        }
        if let Some(e) = FAILED.with(|f| f.borrow().clone()) {
            return Err(e);
        }
        gloo_timers::future::TimeoutFuture::new(10).await;
    }
}

fn arg<T: DeserializeOwned>(args: &JsValue, key: &str) -> Result<T, String> {
    let v = js_sys::Reflect::get(args, &key.into()).unwrap_or(JsValue::UNDEFINED);
    serde_wasm_bindgen::from_value(v).map_err(|e| format!("{key}: {e}"))
}

fn channel_of(args: &JsValue, key: &str) -> Option<f64> {
    let v = js_sys::Reflect::get(args, &key.into()).ok()?;
    js_sys::Reflect::get(&v, &"__channel".into()).ok()?.as_f64()
}

fn ok<T: Serialize>(r: Result<T, String>) -> Result<JsValue, String> {
    r.map(|v| to_js(&v))
}

async fn handle(cmd: &str, a: &JsValue) -> Result<JsValue, String> {
    let app = app().await?;
    match cmd {
        "td_providers" => ok(app.providers()),
        "td_provider_save" => ok(app.provider_save(arg(a, "provider")?, arg(a, "apiKey")?)),
        "td_provider_delete" => ok(app.provider_delete(&arg::<String>(a, "id")?)),
        "td_provider_models" => ok(app.provider_models(&arg::<String>(a, "id")?, arg(a, "freeOnly")?).await),
        "td_settings" => ok(app.settings()),
        "td_settings_save" => ok(app.settings_save(arg::<Settings>(a, "settings")?)),
        "td_persona" => ok(app.persona()),
        "td_persona_save" => ok(app.persona_save(arg(a, "persona")?)),
        "td_conversations" => ok(app.conversations(arg(a, "query")?)),
        "td_messages" => ok(app.messages(&arg::<String>(a, "conversationId")?)),
        "td_conversation_create" => ok(app.conversation_create(arg(a, "title")?, arg(a, "model")?, arg(a, "characterId")?)),
        "td_conversation_rename" => ok(app.conversation_rename(&arg::<String>(a, "id")?, &arg::<String>(a, "title")?)),
        "td_conversation_model" => ok(app.conversation_model(&arg::<String>(a, "id")?, &arg::<String>(a, "model")?)),
        "td_conversation_pin" => ok(app.conversation_pin(&arg::<String>(a, "id")?, arg(a, "pinned")?)),
        "td_conversation_delete" => ok(app.conversation_delete(&arg::<String>(a, "id")?)),
        "td_conversations_delete_all" => ok(app.conversations_delete_all()),
        "td_message_add" => ok(app.message_add(arg(a, "message")?)),
        "td_message_edit" => ok(app.message_edit(&arg::<String>(a, "conversationId")?, &arg::<String>(a, "messageId")?, &arg::<String>(a, "text")?)),
        "td_message_branch" => ok(app.message_branch(&arg::<String>(a, "conversationId")?, &arg::<String>(a, "messageId")?, arg(a, "index")?)),
        "td_conversation_branch" => ok(app.conversation_branch(&arg::<String>(a, "conversationId")?, &arg::<String>(a, "messageId")?)),
        "td_conversation_title" => ok(app.conversation_title(&arg::<String>(a, "conversationId")?, &arg::<String>(a, "model")?).await),
        "td_conversations_archive" => ok(app.conversations_archive(&arg::<Vec<String>>(a, "ids")?, arg(a, "archived")?)),
        "td_conversation_tools" => ok(app.conversation_tools(&arg::<String>(a, "id")?, arg(a, "tools")?)),
        "td_gemini_upload_start" => ok(app.gemini_upload_start(&arg::<String>(a, "providerId")?, &arg::<String>(a, "name")?, &arg::<String>(a, "mime")?, arg(a, "size")?).await),
        "td_gemini_upload_chunk" => ok(app.gemini_upload_chunk(&arg::<String>(a, "uploadId")?, arg(a, "offset")?, &arg::<String>(a, "data")?, arg(a, "last")?).await),
        "td_gemini_upload_cancel" => ok(Ok::<(), String>(app.gemini_upload_cancel(&arg::<String>(a, "uploadId")?))),
        "td_chat_memory_add" => ok(app.chat_memory_add(&arg::<String>(a, "conversationId")?, &arg::<String>(a, "text")?)),
        "td_chat_memory_remove" => ok(app.chat_memory_remove(&arg::<String>(a, "conversationId")?, &arg::<String>(a, "id")?)),
        "td_messages_truncate" => ok(app.messages_truncate(&arg::<String>(a, "conversationId")?, &arg::<String>(a, "messageId")?)),
        "td_message_set_text" => ok(app.message_set_text(&arg::<String>(a, "messageId")?, &arg::<String>(a, "text")?)),
        "td_message_variant" => ok(app.message_variant(&arg::<String>(a, "messageId")?, arg(a, "index")?)),
        "td_run_code" => ok(app.run_code(&arg::<String>(a, "language")?, arg(a, "code")?).await),
        "td_chat_stop" => {
            app.stop(&arg::<String>(a, "conversationId")?);
            Ok(JsValue::NULL)
        }
        "td_chat" => {
            let ch = channel_of(a, "onEvent");
            let sink: talkdude_app::Sink = Rc::new(move |ev: StreamEvent| {
                if let Some(id) = ch {
                    post_channel(id, to_js(&ev));
                }
            });
            ok(app.chat(arg(a, "conversationId")?, arg(a, "options")?, arg(a, "now")?, sink).await)
        }
        "td_extract" => ok(app.extract(arg(a, "name")?, &arg::<String>(a, "data")?).await),
        "td_notes" => ok(app.notes()),
        "td_note_add" => ok(app.note_add(&arg::<String>(a, "text")?)),
        "td_note_update" => ok(app.note_update(&arg::<String>(a, "id")?, &arg::<String>(a, "text")?)),
        "td_note_delete" => ok(app.note_delete(&arg::<String>(a, "id")?)),
        "td_notes_clear" => ok(app.notes_clear()),
        "td_characters" => ok(app.characters()),
        "td_character_save" => ok(app.character_save(arg(a, "character")?)),
        "td_character_delete" => ok(app.character_delete(&arg::<String>(a, "id")?)),
        "td_character_import" => ok(app.character_import(&arg::<String>(a, "name")?, &arg::<String>(a, "data")?, arg(a, "avatar")?)),
        "td_character_export" => ok(app.character_export(&arg::<String>(a, "id")?).await),
        "td_export_chat" => ok(app.export_chat(&arg::<String>(a, "conversationId")?).await),
        "td_save_file" => ok(app.save_file(&arg::<String>(a, "name")?, &arg::<String>(a, "data")?, &arg::<String>(a, "mime")?).await),
        "td_backup" => ok(app.backup().await),
        "td_restore" => ok(app.restore(&arg::<String>(a, "data")?)),
        "td_device_models" => ok(Ok(app.device_models())),
        "td_import_v1" => ok(app.import_v1(arg(a, "data")?)),
        "td_stt_models" => ok(Ok(app.stt_models())),
        "td_transcribe" => ok(transcribe(&arg::<String>(a, "audio")?, &arg::<String>(a, "model")?, &arg::<String>(a, "language")?).await),
        "td_transcribe_stop" => {
            STT_EPOCH.with(|e| *e.borrow_mut() += 1);
            Ok(JsValue::NULL)
        }
        "td_stt_unload" => {
            STT.with(|s| *s.borrow_mut() = None);
            Ok(JsValue::NULL)
        }
        "llm_download" => {
            let ch = channel_of(a, "onProgress");
            ok(download(&app, &arg::<String>(a, "url")?, &arg::<String>(a, "file")?, ch).await)
        }
        "llm_cancel_download" => {
            if let Some(f) = arg::<Option<String>>(a, "file")? {
                CANCELLED.with(|c| c.borrow_mut().insert(f));
            }
            Ok(JsValue::NULL)
        }
        "llm_delete" => {
            let file: String = arg(a, "file")?;
            // A download of this file stops first (it holds the file open).
            CANCELLED.with(|c| c.borrow_mut().insert(file.clone()));
            app.host.unload(&file).await;
            if STT_MODELS.iter().any(|m| m.file == file) {
                STT.with(|s| *s.borrow_mut() = None);
            }
            ok(opfs::delete(&file).await)
        }
        other => Err(format!("Unknown command {other}")),
    }
}

/// Model files may only come from these sites.
fn allowed_download(url: &str) -> bool {
    url.starts_with("https://huggingface.co/")
}

/// Downloads a model file into OPFS, continuing a cut-off download.
async fn download(app: &WebApp, url: &str, file: &str, ch: Option<f64>) -> Result<(), String> {
    if !allowed_download(url) || !opfs::valid_name(file) {
        return Err("This download is not allowed.".into());
    }
    CANCELLED.with(|c| c.borrow_mut().remove(file));
    let h = opfs::sync_handle(file, true).await?;
    let result = async {
        let mut have = h.get_size().map_err(|_| "storage error".to_string())? as u64;
        let mut req = app.client.get(url);
        if have > 0 {
            req = req.header("Range", format!("bytes={have}-"));
        }
        let resp = req.send().await.map_err(|_| "Could not connect to Hugging Face. Check your internet connection.".to_string())?;
        let status = resp.status().as_u16();
        if status == 416 {
            // "bytes */N": the whole file is N bytes long.
            let total = resp
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.rsplit('/').next())
                .and_then(|n| n.trim().parse::<u64>().ok());
            if total == Some(have) {
                return Ok(have); // already complete
            }
            // The stored part is no use (larger than the file, or the file changed): start over.
            h.truncate_with_f64(0.0).map_err(|_| "storage error".to_string())?;
            return Err("The download had to start over. Tap Download again.".into());
        }
        if !(200..300).contains(&status) {
            return Err(format!("Download failed (HTTP {status})."));
        }
        if status == 200 && have > 0 {
            h.truncate_with_f64(0.0).map_err(|_| "storage error".to_string())?;
            have = 0;
        }
        let mut stream = resp.bytes_stream();
        let mut last_report = 0u64;
        while let Some(chunk) = stream.next().await {
            if CANCELLED.with(|c| c.borrow().contains(file)) {
                return Err("Download cancelled.".into());
            }
            let chunk = chunk.map_err(|_| "The download was cut off. Try again to continue.".to_string())?;
            opfs::write_at(&h, have, &chunk)?;
            have += chunk.len() as u64;
            if have - last_report > 1_000_000 {
                last_report = have;
                opfs::set_size(file, have);
                if let Some(id) = ch {
                    post_channel(id, JsValue::from_f64(have as f64));
                }
            }
        }
        Ok(have)
    }
    .await;
    let _ = h.flush();
    h.close();
    let have = result?;
    opfs::set_size(file, have);
    if let Some(id) = ch {
        post_channel(id, JsValue::from_f64(have as f64));
    }
    Ok(())
}

async fn transcribe(audio: &str, model: &str, language: &str) -> Result<String, String> {
    let pcm = stt::decode_audio(audio)?;
    if stt::rms(&pcm) < 0.002 {
        return Ok(String::new()); // silence
    }
    let ready = |m: &stt::SttModel| opfs::size(m.file) == m.size;
    let m = STT_MODELS
        .iter()
        .find(|m| m.key == model)
        .or_else(|| STT_MODELS.iter().find(|m| ready(m)))
        .ok_or("Download a speech model in Settings → Voice first.")?;
    if !ready(m) {
        return Err(format!("{} isn't downloaded yet. Get it in Settings → Voice.", m.name));
    }
    let language = if ["auto", "any", "id", "en"].contains(&language) { language } else { "auto" };
    let loaded = STT.with(|s| s.borrow().as_ref().map(|(k, _)| *k == m.key).unwrap_or(false));
    if !loaded {
        STT.with(|s| *s.borrow_mut() = None);
        let bytes = opfs::read_all(m.file).await?;
        let l = stt::load_bytes(bytes, m.file.ends_with(".gguf"), m.config)?;
        STT.with(|s| *s.borrow_mut() = Some((m.key, l)));
    }
    let epoch = STT_EPOCH.with(|e| *e.borrow());
    let cancelled = || STT_EPOCH.with(|e| *e.borrow()) != epoch;
    // One 30-second piece at a time, letting other messages (like Stop) through in between.
    let mut parts: Vec<String> = Vec::new();
    for piece in pcm.chunks(30 * 16_000) {
        if cancelled() {
            return Ok(String::new());
        }
        let text = STT.with(|s| {
            let mut g = s.borrow_mut();
            let (_, l) = g.as_mut().ok_or("Voice model not loaded.".to_string())?;
            stt::transcribe(l, piece, language, &cancelled)
        })?;
        if !text.trim().is_empty() {
            parts.push(text.trim().to_string());
        }
        talkdude_core::net::sleep(std::time::Duration::from_millis(0)).await;
    }
    Ok(parts.join(" "))
}

fn on_message(e: web_sys::MessageEvent) {
    let data = e.data();
    let id = js_sys::Reflect::get(&data, &"id".into()).ok().and_then(|v| v.as_f64());
    let cmd = js_sys::Reflect::get(&data, &"cmd".into()).ok().and_then(|v| v.as_string());
    let args = js_sys::Reflect::get(&data, &"args".into()).unwrap_or(JsValue::UNDEFINED);
    let (Some(id), Some(cmd)) = (id, cmd) else { return };
    wasm_bindgen_futures::spawn_local(async move {
        let reply = match handle(&cmd, &args).await {
            Ok(v) => obj(&[("id", JsValue::from_f64(id)), ("ok", JsValue::TRUE), ("value", v)]),
            Err(e) => obj(&[("id", JsValue::from_f64(id)), ("ok", JsValue::FALSE), ("error", JsValue::from_str(&e))]),
        };
        post(&reply);
    });
}

fn main() {
    console_error_panic_hook::set_once();
    let cb = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(on_message);
    scope().set_onmessage(Some(cb.as_ref().unchecked_ref()));
    cb.forget();
    // Messages sent before this point were lost: the screen waits for this.
    post(&obj(&[("booted", JsValue::TRUE)]));
    wasm_bindgen_futures::spawn_local(async {
        match start().await {
            Ok(()) => post(&obj(&[("ready", JsValue::TRUE)])),
            Err(e) => {
                FAILED.with(|f| *f.borrow_mut() = Some(e.clone()));
                post(&obj(&[("fatal", JsValue::from_str(&e))]));
            }
        }
    });
}
