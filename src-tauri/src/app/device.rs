//! The on-device engine (llama.cpp) for answers: loads the model, writes the
//! chat with its template and splits <think> blocks.

use std::sync::{Arc, Mutex};

use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::AppHandle;
use tokio::sync::watch;

use talkdude_app::answer::device_messages;
use talkdude_app::store::now_ms;
use talkdude_app::{DeviceJob, Emit};
use talkdude_core::device::{Piece, ThinkSplitter};
use talkdude_core::{Role, StreamEvent};

/// Model file on this device, when it is completely downloaded.
fn device_file(app: &AppHandle, file: &str, size: u64) -> Option<String> {
    let path = crate::llm::model_path(app, file).ok()?;
    let len = std::fs::metadata(path).ok()?.len();
    (len == size).then(|| file.to_string())
}

/// Runs the on-device engine with the chat, splitting <think> blocks.
pub async fn run(app: &AppHandle, phone: bool, job: DeviceJob, mut cancel: watch::Receiver<bool>, emit: Emit) {
    let DeviceJob { model: m, system, messages, turns, think } = job;
    let emit = Arc::new(Mutex::new(emit));
    let push = |ev: StreamEvent| {
        if let Ok(mut e) = emit.lock() {
            (e)(ev);
        }
    };
    // Pictures in the newest user message, when this model can see.
    let newest_images: Vec<String> = messages
        .iter()
        .rev()
        .find(|x| x.role == Role::User)
        .map(|x| x.images.iter().filter(|i| i.mime.starts_with("image/")).take(3).map(|i| i.data.clone()).collect())
        .unwrap_or_default();
    let eyes = if newest_images.is_empty() {
        None
    } else {
        m.vision_file().and_then(|f| device_file(app, f, m.vision_size))
    };
    if !newest_images.is_empty() && eyes.is_none() {
        push(StreamEvent::Notice(if m.vision_url.is_some() {
            "Download this model's picture support in Settings to let it see pictures.".into()
        } else {
            "This model can't see pictures, so they were left out.".into()
        }));
    }
    let n_ctx = if phone { m.ctx.min(4096) } else { m.ctx.min(8192) };
    let max_out: u32 = if phone { 768 } else { 1024 };

    // Load (or switch) the model.
    let info = crate::llm::llm_info();
    let loaded = info["loaded"].as_str().map(String::from);
    let has_eyes = info["vision"].as_bool().unwrap_or(false);
    let want_eyes = eyes.is_some();
    // A model that can see stays loaded for text too (it's the same model); it is only
    // loaded again for a different model, or when a picture needs eyes it doesn't have yet.
    let eyes_failed = EYES_FAILED.lock().map(|f| f.contains(m.file())).unwrap_or(false);
    let need_eyes = want_eyes && !has_eyes && !eyes_failed;
    if loaded.as_deref() != Some(m.file()) || need_eyes {
        push(StreamEvent::Status(format!("Loading {}… (first time can take a moment)", m.name)));
        match crate::llm::llm_load(app.clone(), m.file().to_string(), Some(n_ctx), eyes.clone()).await {
            Ok(seeing) => {
                if want_eyes && !seeing {
                    // Don't try (and reload the whole model) again for every picture.
                    if let Ok(mut f) = EYES_FAILED.lock() {
                        f.insert(m.file().to_string());
                    }
                    push(StreamEvent::Notice("Picture support couldn't be loaded on this device, so pictures are left out.".into()));
                }
            }
            Err(e) => {
                push(StreamEvent::Error(format!("{} couldn't start: {e}", m.name)));
                return;
            }
        }
    }
    if *cancel.borrow() {
        return;
    }
    // Pictures only go to a model that has its eyes loaded right now.
    let seeing = crate::llm::llm_info()["vision"].as_bool().unwrap_or(false);
    if want_eyes && !seeing && eyes_failed {
        push(StreamEvent::Notice("Picture support couldn't be loaded on this device, so pictures are left out.".into()));
    }
    let want_eyes = want_eyes && seeing;
    let msgs: Vec<crate::llm_core::ChatMessage> = device_messages(&system, &turns, n_ctx, max_out, want_eyes)
        .into_iter()
        .map(|x| crate::llm_core::ChatMessage { role: x.role, content: x.content })
        .collect();
    let params = crate::llm_core::GenParams {
        max_tokens: Some(max_out),
        temperature: Some(0.7),
        top_p: Some(0.9),
        top_k: Some(40),
        repeat_penalty: Some(1.1),
        no_think: if m.thinks { Some(!think) } else { None },
        // Without a chat this is a job on the side (learning facts).
        aside: messages.is_empty(),
    };
    let splitter = Arc::new(Mutex::new(ThinkSplitter::new()));
    let got_text = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ch = {
        let splitter = splitter.clone();
        let emit = emit.clone();
        let got_text = got_text.clone();
        Channel::<String>::new(move |body: InvokeResponseBody| {
            let token = match body {
                InvokeResponseBody::Json(j) => serde_json::from_str::<String>(&j).unwrap_or_default(),
                InvokeResponseBody::Raw(b) => String::from_utf8_lossy(&b).into_owned(),
            };
            if token.is_empty() {
                return Ok(());
            }
            let pieces = splitter.lock().map(|mut s| s.push(&token)).unwrap_or_default();
            if let Ok(mut e) = emit.lock() {
                for p in pieces {
                    match p {
                        Piece::Text(t) => {
                            got_text.store(true, std::sync::atomic::Ordering::Relaxed);
                            (e)(StreamEvent::Text(t))
                        }
                        Piece::Thinking(t) => (e)(StreamEvent::Thinking(t)),
                    }
                }
            }
            Ok(())
        })
    };
    let req_id = now_ms() as u64 * 1000 + (rand_small() % 1000);
    let images = if want_eyes { Some(newest_images) } else { None };
    let job = crate::llm::llm_chat(msgs, params, images, Some(req_id), ch);
    let result = tokio::select! {
        r = job => Some(r),
        _ = cancel.wait_for(|c| *c) => {
            crate::llm::llm_stop(Some(req_id));
            None
        }
    };
    let rest = splitter.lock().map(|mut s| s.finish()).unwrap_or_default();
    for p in rest {
        if let Piece::Text(t) = p {
            got_text.store(true, std::sync::atomic::Ordering::Relaxed);
            push(StreamEvent::Text(t));
        }
    }
    match result {
        Some(Err(e)) => push(StreamEvent::Error(format!("{}: {e}", m.name))),
        Some(Ok(())) if !got_text.load(std::sync::atomic::Ordering::Relaxed) => {
            push(StreamEvent::Error(format!("{} sent back an empty answer. Try again.", m.name)))
        }
        _ => {}
    }
}

fn rand_small() -> u64 {
    uuid::Uuid::new_v4().as_u128() as u64
}

/// Models whose picture support failed to load on this device (this session).
static EYES_FAILED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashSet::new()));
