#![cfg_attr(feature = "web", allow(dead_code))]
//! First start of talkdude 2: move chats and settings from talkdude 1.x, which
//! kept them in this web view's IndexedDB ("LumiAI"). Keys are then removed
//! from the old storage, so they only live in the app's key store.

use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

use crate::bridge;
use crate::state::Ctx;

const DB: &str = "LumiAI";
const STORES: &[&str] = &["settings", "conversations", "messages", "characters", "customInstructions", "messageBranches"];

/// Waits for an IndexedDB request.
async fn done(req: &web_sys::IdbRequest) -> Result<JsValue, JsValue> {
    let p = js_sys::Promise::new(&mut |resolve, reject| {
        let r2 = req.clone();
        let ok = Closure::once_into_js(move |_e: JsValue| {
            let _ = resolve.call1(&JsValue::NULL, &r2.result().unwrap_or(JsValue::UNDEFINED));
        });
        let fail = Closure::once_into_js(move |e: JsValue| {
            let _ = reject.call1(&JsValue::NULL, &e);
        });
        req.set_onsuccess(Some(ok.unchecked_ref()));
        req.set_onerror(Some(fail.unchecked_ref()));
    });
    JsFuture::from(p).await
}

async fn old_db_exists(factory: &web_sys::IdbFactory) -> bool {
    // databases() lists existing databases without creating one.
    let Ok(f) = js_sys::Reflect::get(factory, &"databases".into()) else { return true };
    let Ok(f) = f.dyn_into::<js_sys::Function>() else { return true };
    let Ok(p) = f.call0(factory) else { return true };
    let Ok(p) = p.dyn_into::<js_sys::Promise>() else { return true };
    match JsFuture::from(p).await {
        Ok(list) => js_sys::Array::from(&list)
            .iter()
            .any(|d| js_sys::Reflect::get(&d, &"name".into()).ok().and_then(|n| n.as_string()).as_deref() == Some(DB)),
        Err(_) => true,
    }
}

async fn open() -> Option<web_sys::IdbDatabase> {
    let factory = web_sys::window()?.indexed_db().ok()??;
    if !old_db_exists(&factory).await {
        return None;
    }
    let req = factory.open(DB).ok()?;
    // If the database did not exist, don't leave an empty one behind.
    let fresh = Closure::once_into_js(move |e: web_sys::IdbVersionChangeEvent| {
        if let Some(t) = e.target().and_then(|t| t.dyn_into::<web_sys::IdbOpenDbRequest>().ok()) {
            if let Some(tx) = t.transaction() {
                let _ = tx.abort();
            }
        }
    });
    req.set_onupgradeneeded(Some(fresh.unchecked_ref()));
    let db = done(&req).await.ok()?;
    db.dyn_into::<web_sys::IdbDatabase>().ok()
}

async fn read_all(db: &web_sys::IdbDatabase) -> Result<serde_json::Value, JsValue> {
    let names = db.object_store_names();
    let mut out = serde_json::Map::new();
    for &store in STORES {
        if !names.contains(store) {
            continue;
        }
        let tx = db.transaction_with_str(store)?;
        let req = tx.object_store(store)?.get_all()?;
        let v = done(&req).await?;
        let json: serde_json::Value = serde_wasm_bindgen::from_value(v).unwrap_or(serde_json::Value::Null);
        out.insert(store.to_string(), json);
    }
    Ok(serde_json::Value::Object(out))
}

/// Removes API keys from the old storage (they are now in the key store).
async fn forget_old_keys(db: &web_sys::IdbDatabase, data: &serde_json::Value) {
    let Ok(tx) = db.transaction_with_str_and_mode("settings", web_sys::IdbTransactionMode::Readwrite) else { return };
    let Ok(store) = tx.object_store("settings") else { return };
    if let Ok(r) = store.delete(&"gemini_api_key".into()) {
        let _ = done(&r).await;
    }
    let providers = data["settings"]
        .as_array()
        .and_then(|a| a.iter().find(|s| s["key"] == "talkdude_providers"))
        .cloned();
    if let Some(mut p) = providers {
        if let Some(list) = p["value"].as_array_mut() {
            for item in list.iter_mut() {
                item["apiKey"] = serde_json::Value::String(String::new());
            }
        }
        let ser = serde_wasm_bindgen::Serializer::json_compatible();
        if let Ok(v) = serde::Serialize::serialize(&p, &ser) {
            if let Ok(r) = store.put(&v) {
                let _ = done(&r).await;
            }
        }
    }
}

/// The Edge version: talkdude 1's data was handed over by the helper.
#[cfg(feature = "web")]
pub async fn run(c: Ctx) {
    let Some(data) = crate::web::take_v1_data().await else {
        c.settings.update(|s| s.imported_v1 = true);
        let s = c.settings.get_untracked();
        let _ = bridge::settings_save(&s).await;
        return;
    };
    match bridge::import_v1(&data).await {
        Ok(sum) => {
            crate::web::drop_v1_data().await;
            if let Ok(s) = bridge::settings().await {
                c.settings.set(s);
            }
            if sum.conversations + sum.providers + sum.notes + sum.characters > 0 {
                use crate::state::count;
                c.notify(format!(
                    "Moved from talkdude 1: {}, {}, {}, {}.",
                    count(sum.conversations, "chat", "chats"),
                    count(sum.providers, "AI provider", "AI providers"),
                    count(sum.notes, "memory", "memories"),
                    count(sum.characters, "character", "characters")
                ));
            }
        }
        Err(e) => c.notify(format!("Moving your talkdude 1 chats failed: {e}")),
    }
}

#[cfg(not(feature = "web"))]
pub async fn run(c: Ctx) {
    if !bridge::in_app() {
        return;
    }
    let Some(db) = open().await else {
        // Nothing to move: remember that, so this is not checked again.
        c.settings.update(|s| s.imported_v1 = true);
        let s = c.settings.get_untracked();
        let _ = bridge::settings_save(&s).await;
        return;
    };
    let data = match read_all(&db).await {
        Ok(d) => d,
        Err(_) => {
            c.notify("Your talkdude 1 chats couldn't be read.");
            return;
        }
    };
    match bridge::import_v1(&data).await {
        Ok(sum) => {
            forget_old_keys(&db, &data).await;
            if let Ok(s) = bridge::settings().await {
                c.settings.set(s);
            }
            if sum.conversations + sum.providers + sum.notes + sum.characters > 0 {
                use crate::state::count;
                c.notify(format!(
                    "Moved from talkdude 1: {}, {}, {}, {}.",
                    count(sum.conversations, "chat", "chats"),
                    count(sum.providers, "AI provider", "AI providers"),
                    count(sum.notes, "memory", "memories"),
                    count(sum.characters, "character", "characters")
                ));
            }
        }
        Err(e) => c.notify(format!("Moving your talkdude 1 chats failed: {e}")),
    }
    db.close();
}

async fn extras_done(c: Ctx) {
    c.settings.update(|s| s.imported_v1_extras = true);
    let s = c.settings.get_untracked();
    let _ = bridge::settings_save(&s).await;
}

/// Chats moved by talkdude 2.0.0–2.0.4 lost their pinned memories, archive,
/// earlier answers and versions after edits: add those once (nothing removed comes back).
#[cfg(feature = "web")]
pub async fn run_extras(c: Ctx) {
    extras_done(c).await; // the Edge version's old data is gone after the move
}

#[cfg(not(feature = "web"))]
pub async fn run_extras(c: Ctx) {
    if !bridge::in_app() {
        return;
    }
    let Some(db) = open().await else {
        extras_done(c).await;
        return;
    };
    if let Ok(data) = read_all(&db).await {
        match bridge::import_v1_extras(&data).await {
            Ok(()) => c.settings.update(|s| s.imported_v1_extras = true),
            Err(e) => c.notify(format!("Some talkdude 1 details couldn't be added: {e}")),
        }
    }
    db.close();
}
