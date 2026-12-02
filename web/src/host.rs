//! The browser as a platform for the app backend: keys in their own private
//! database, model files in OPFS, files saved through the page's Downloads.

use std::future::Future;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};
use tokio::sync::watch;
use wasm_bindgen::JsValue;

use talkdude_app::run::RunResult;
use talkdude_app::{DeviceJob, Emit, Host};
use talkdude_core::device::{DeviceModel, DEVICE_MODELS};
use talkdude_core::{FileText, StreamEvent};

use crate::llm::{self, Llm, WEB_MODELS};
use crate::{opfs, post};

pub struct WebHost {
    keys: Mutex<Connection>,
    llm: futures_util::lock::Mutex<Option<Llm>>,
}

impl WebHost {
    pub fn new(keys: Connection) -> Result<Self, String> {
        keys.execute_batch("CREATE TABLE IF NOT EXISTS keys (provider TEXT PRIMARY KEY, key TEXT NOT NULL);")
            .map_err(|e| e.to_string())?;
        Ok(WebHost { keys: Mutex::new(keys), llm: futures_util::lock::Mutex::new(None) })
    }

    /// Frees the on-device model (before its file is deleted).
    pub async fn unload(&self, file: &str) {
        let mut g = self.llm.lock().await;
        if g.as_ref().map(|l| l.file == file).unwrap_or(false) {
            *g = None;
        }
    }
}

impl Host for WebHost {
    fn secret(&self, provider_id: &str) -> Option<String> {
        let c = self.keys.lock().ok()?;
        c.query_row("SELECT key FROM keys WHERE provider = ?1", params![provider_id], |r| r.get::<_, String>(0))
            .optional()
            .ok()
            .flatten()
    }

    fn set_secret(&self, provider_id: &str, key: &str) -> Result<(), String> {
        let c = self.keys.lock().map_err(|_| "busy".to_string())?;
        if key.is_empty() {
            c.execute("DELETE FROM keys WHERE provider = ?1", params![provider_id])
        } else {
            c.execute("INSERT OR REPLACE INTO keys (provider, key) VALUES (?1, ?2)", params![provider_id, key])
        }
        .map(|_| ())
        .map_err(|e| format!("Could not save the key: {e}"))
    }

    fn model_size(&self, file: &str) -> u64 {
        opfs::size(file)
    }

    fn device_models(&self) -> Vec<&'static DeviceModel> {
        DEVICE_MODELS.iter().filter(|m| WEB_MODELS.contains(&m.key)).collect()
    }

    fn spawn(&self, work: impl Future<Output = ()> + 'static) {
        wasm_bindgen_futures::spawn_local(work);
    }

    async fn save_file(&self, name: String, bytes: Vec<u8>, mime: String) -> Result<String, String> {
        let msg = js_sys::Object::new();
        let save = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&save, &"name".into(), &JsValue::from_str(&name));
        let _ = js_sys::Reflect::set(&save, &"mime".into(), &JsValue::from_str(&mime));
        let _ = js_sys::Reflect::set(&save, &"bytes".into(), &js_sys::Uint8Array::from(bytes.as_slice()));
        let _ = js_sys::Reflect::set(&msg, &"save".into(), &save);
        post(&msg);
        Ok(format!("Downloads/{name}"))
    }

    async fn run_device(&self, job: DeviceJob, cancel: watch::Receiver<bool>, mut emit: Emit) {
        let m = job.model;
        let mut g = self.llm.lock().await;
        if *cancel.borrow() {
            return;
        }
        if g.as_ref().map(|l| l.file != m.file()).unwrap_or(true) {
            *g = None;
            emit(StreamEvent::Status(format!("Loading {}… (first time can take a moment)", m.name)));
            llm::yield_now().await;
            match llm::load(m).await {
                Ok(l) => *g = Some(l),
                Err(e) => {
                    emit(StreamEvent::Error(format!("{} couldn't start: {e}", m.name)));
                    return;
                }
            }
        }
        let has_pictures = job.messages.iter().rev().find(|x| x.role == talkdude_core::Role::User).map(|x| !x.images.is_empty()).unwrap_or(false);
        if has_pictures {
            emit(StreamEvent::Notice("This model can't see pictures, so they were left out.".into()));
        }
        let Some(l) = g.as_mut() else { return };
        match l.generate(&job, &cancel, &mut emit).await {
            Ok(true) => {}
            Ok(false) if *cancel.borrow() => {}
            Ok(false) => emit(StreamEvent::Error(format!("{} sent back an empty answer. Try again.", m.name))),
            Err(e) => emit(StreamEvent::Error(format!("{}: {e}", m.name))),
        }
    }

    async fn run_js(&self, code: String) -> RunResult {
        talkdude_app::run::run_js(&code)
    }

    async fn extract(&self, name: String, bytes: Vec<u8>) -> Result<FileText, String> {
        talkdude_app::extract::extract(&name, &bytes)
    }
}
