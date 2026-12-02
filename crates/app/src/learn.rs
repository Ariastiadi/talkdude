//! Learning about the user from normal chats: every few personal messages, the
//! current AI is asked to write down durable facts, which become memory notes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use tokio::sync::watch;

use talkdude_core::device::DEVICE_PROVIDER_ID;
use talkdude_core::memory;
use talkdude_core::net::{self, Endpoint};
use talkdude_core::{split_model_id, GenOptions, Role, StreamEvent, Turn};

use crate::answer::add_note;
use crate::host::{DeviceJob, Emit, Host};
use crate::App;

fn queues() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static Q: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new(HashMap::new()))
}

static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn put_back(conversation_id: &str, batch: Vec<String>) {
    if let Ok(mut q) = queues().lock() {
        let list = q.entry(conversation_id.to_string()).or_default();
        let mut merged = batch;
        merged.append(list);
        let keep = merged.len().saturating_sub(6);
        *list = merged.split_off(keep);
    }
}

impl<H: Host> App<H> {
    /// Remembers a message and, when enough are waiting (or it is clearly personal), learns from them.
    pub fn learn(self: &Arc<Self>, conversation_id: String, model: String, user_text: String) {
        let personal = memory::is_personal(&user_text);
        let batch = {
            let mut q = match queues().lock() {
                Ok(q) => q,
                Err(_) => return,
            };
            let list = q.entry(conversation_id.clone()).or_default();
            list.push(user_text.chars().take(600).collect());
            let keep = list.len().saturating_sub(6);
            list.drain(..keep);
            if list.len() < 3 && !personal {
                return;
            }
            std::mem::take(list)
        };
        let app = self.clone();
        self.host.spawn(async move {
            if BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
                put_back(&conversation_id, batch);
                return;
            }
            let ok = app.learn_now(&model, &batch).await;
            if !ok {
                put_back(&conversation_id, batch);
            }
            BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
        });
    }

    async fn learn_now(&self, model: &str, batch: &[String]) -> bool {
        let known = match self.store.lock() {
            Ok(s) => s.notes().unwrap_or_default(),
            Err(_) => return false,
        };
        let known_text = if known.is_empty() {
            "(nothing yet)".to_string()
        } else {
            known.iter().take(30).map(|n| format!("- {}", n.text)).collect::<Vec<_>>().join("\n")
        };
        let prompt = format!(
            "{}\n\nAlready known (don't repeat unless it changed):\n{known_text}\n\nUser messages:\n{}",
            memory::EXTRACT_PROMPT,
            batch.iter().map(|m| format!("\"\"\"{m}\"\"\"")).collect::<Vec<_>>().join("\n")
        );
        let Some((provider_id, model_name)) = split_model_id(model) else { return false };
        let turns = vec![Turn { role: Role::User, text: prompt, images: vec![] }];
        let reply = if provider_id == DEVICE_PROVIDER_ID {
            // Give the user a moment: a new message cancels this (the engine is busy then).
            net::sleep(std::time::Duration::from_secs(6)).await;
            let busy = self.running.lock().map(|r| !r.is_empty()).unwrap_or(true);
            if busy {
                return false;
            }
            let Some(m) = self.host.device_models().into_iter().find(|m| m.key == model_name) else { return false };
            let (_tx, rx) = watch::channel(false);
            let out = Arc::new(Mutex::new(String::new()));
            let o = out.clone();
            let emit: Emit = Box::new(move |ev| {
                if let StreamEvent::Text(t) = ev {
                    if let Ok(mut g) = o.lock() {
                        g.push_str(&t);
                    }
                }
            });
            let job = DeviceJob { model: m, system: "You write short factual notes.".into(), messages: vec![], turns, think: false };
            self.host.run_device(job, rx, emit).await;
            let s = out.lock().map(|g| g.clone()).unwrap_or_default();
            s
        } else {
            let p = match self.store.lock().ok().and_then(|s| s.provider(provider_id).ok().flatten()) {
                Some(p) => p,
                None => return false,
            };
            let key = self.host.secret(&p.id).unwrap_or_default();
            let ep = Endpoint { kind: p.kind, name: &p.name, base_url: &p.base_url, api_key: &key };
            let (_tx, rx) = watch::channel(false);
            let mut text = String::new();
            let mut failed = false;
            // Reasoning models count their thinking in the limit, so only Claude (which needs one) gets a small cap.
            let max = if p.kind == talkdude_core::ProviderKind::Anthropic { Some(600) } else { None };
            net::stream_chat(&self.client, &ep, model_name, "You write short factual notes.", &turns, max, &GenOptions { think: false, ..Default::default() }, rx, |ev| match ev {
                StreamEvent::Text(t) => text.push_str(&t),
                StreamEvent::Error(_) => failed = true,
                _ => {}
            })
            .await;
            if failed {
                return false;
            }
            text
        };
        let facts = memory::parse_extracted(&reply);
        if let Ok(s) = self.store.lock() {
            for f in facts {
                let _ = add_note(&s, &f);
            }
        }
        true
    }
}
