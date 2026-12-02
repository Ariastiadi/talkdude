//! App state and the actions that change it.

use leptos::prelude::*;
use leptos::task::spawn_local;

use talkdude_core::{
    make_model_id, split_model_id, title_from, ChatRequest, Conversation, Message, Provider, Role, StreamEvent, Turn,
};

use crate::bridge::{self, Settings};

/// The answer being written right now.
#[derive(Clone, Default, PartialEq)]
pub struct Live {
    pub conversation_id: String,
    pub run: u64,
    pub text: String,
    pub thinking: String,
    pub notice: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Copy)]
pub struct Ctx {
    pub providers: RwSignal<Vec<Provider>>,
    pub settings: RwSignal<Settings>,
    pub conversations: RwSignal<Vec<Conversation>>,
    pub current: RwSignal<Option<String>>,
    pub messages: RwSignal<Vec<Message>>,
    pub live: RwSignal<Option<Live>>,
    pub settings_open: RwSignal<bool>,
    pub sidebar_open: RwSignal<bool>,
    pub toast: RwSignal<Option<String>>,
    pub loaded: RwSignal<bool>,
    run_counter: RwSignal<u64>,
}

pub fn ctx() -> Ctx {
    expect_context::<Ctx>()
}

impl Ctx {
    pub fn new() -> Ctx {
        Ctx {
            providers: RwSignal::new(vec![]),
            settings: RwSignal::new(Settings { theme: "system".into(), ..Default::default() }),
            conversations: RwSignal::new(vec![]),
            current: RwSignal::new(None),
            messages: RwSignal::new(vec![]),
            live: RwSignal::new(None),
            settings_open: RwSignal::new(false),
            sidebar_open: RwSignal::new(false),
            toast: RwSignal::new(None),
            loaded: RwSignal::new(false),
            run_counter: RwSignal::new(0),
        }
    }

    pub fn notify(&self, msg: impl Into<String>) {
        let msg = msg.into();
        self.toast.set(Some(msg.clone()));
        let toast = self.toast;
        set_timeout(
            move || {
                if toast.get_untracked().as_deref() == Some(msg.as_str()) {
                    toast.set(None);
                }
            },
            std::time::Duration::from_millis(4000),
        );
    }

    pub fn load(self) {
        spawn_local(async move {
            match bridge::settings().await {
                Ok(s) => self.settings.set(s),
                Err(e) => self.notify(e),
            }
            if let Ok(p) = bridge::providers().await {
                self.providers.set(p);
            }
            if let Ok(c) = bridge::conversations().await {
                self.conversations.set(c);
            }
            self.loaded.set(true);
            self.fix_selected_model();
            bridge::show_window().await;
        });
    }

    pub fn reload_providers(self) {
        spawn_local(async move {
            if let Ok(p) = bridge::providers().await {
                self.providers.set(p);
                self.fix_selected_model();
            }
        });
    }

    /// Every model the user can pick: (composite id, label, provider name).
    pub fn model_choices(&self) -> Vec<(String, String, String)> {
        self.providers.with(|ps| {
            ps.iter()
                .flat_map(|p| p.models.iter().map(move |m| (make_model_id(&p.id, m), m.clone(), p.name.clone())))
                .collect()
        })
    }

    pub fn model_exists(&self, id: &str) -> bool {
        self.model_choices().iter().any(|(m, _, _)| m == id)
    }

    /// If the saved model no longer exists, fall back to the first one available.
    fn fix_selected_model(&self) {
        let sel = self.settings.with_untracked(|s| s.selected_model.clone());
        if !self.model_exists(&sel) {
            if let Some((first, _, _)) = self.model_choices().into_iter().next() {
                self.set_model(first);
            }
        }
    }

    pub fn save_settings(self) {
        let s = self.settings.get_untracked();
        spawn_local(async move {
            if let Err(e) = bridge::settings_save(&s).await {
                self.notify(e);
            }
        });
    }

    pub fn set_model(self, id: String) {
        self.settings.update(|s| s.selected_model = id.clone());
        self.save_settings();
        if let Some(cid) = self.current.get_untracked() {
            self.conversations.update(|cs| {
                if let Some(c) = cs.iter_mut().find(|c| c.id == cid) {
                    c.model = id.clone();
                }
            });
            spawn_local(async move {
                let _ = bridge::conversation_model(&cid, &id).await;
            });
        }
    }

    pub fn new_chat(self) {
        self.current.set(None);
        self.messages.set(vec![]);
        self.sidebar_open.set(false);
    }

    pub fn open(self, id: String) {
        self.sidebar_open.set(false);
        if self.current.get_untracked().as_deref() == Some(id.as_str()) {
            return;
        }
        self.current.set(Some(id.clone()));
        self.messages.set(vec![]);
        if let Some(model) =
            self.conversations.with_untracked(|cs| cs.iter().find(|c| c.id == id).map(|c| c.model.clone()))
        {
            if self.model_exists(&model) {
                self.settings.update(|s| s.selected_model = model);
            }
        }
        spawn_local(async move {
            match bridge::messages(&id).await {
                Ok(m) if self.current.get_untracked().as_deref() == Some(id.as_str()) => self.messages.set(m),
                Ok(_) => {}
                Err(e) => self.notify(e),
            }
        });
    }

    pub fn delete(self, id: String) {
        spawn_local(async move {
            match bridge::conversation_delete(&id).await {
                Ok(()) => {
                    self.conversations.update(|cs| cs.retain(|c| c.id != id));
                    if self.current.get_untracked().as_deref() == Some(id.as_str()) {
                        self.new_chat();
                    }
                    if self.live.with_untracked(|l| l.as_ref().map(|l| l.conversation_id == id).unwrap_or(false)) {
                        self.live.set(None);
                    }
                }
                Err(e) => self.notify(e),
            }
        });
    }

    pub fn busy(&self) -> bool {
        self.live.with(|l| l.is_some())
    }

    /// Sends a message in the current conversation (creating one if needed).
    pub fn send(self, text: String) {
        let text = text.trim().to_string();
        if text.is_empty() || self.busy() {
            return;
        }
        let model = self.settings.with_untracked(|s| s.selected_model.clone());
        if !self.model_exists(&model) {
            self.notify("Add an AI provider and pick a model first.");
            self.settings_open.set(true);
            return;
        }
        // Mark busy straight away so a double tap can't send twice.
        let run = self.next_run();
        self.live.set(Some(Live { run, ..Default::default() }));
        spawn_local(async move {
            let cid = match self.current.get_untracked() {
                Some(c) => c,
                None => match bridge::conversation_create(&title_from(&text), &model).await {
                    Ok(c) => {
                        let id = c.id.clone();
                        self.conversations.update(|cs| cs.insert(0, c));
                        self.current.set(Some(id.clone()));
                        self.messages.set(vec![]);
                        id
                    }
                    Err(e) => {
                        self.live.set(None);
                        self.notify(e);
                        return;
                    }
                },
            };
            let first = self.messages.with_untracked(|m| m.is_empty());
            let user = Message {
                id: String::new(),
                conversation_id: cid.clone(),
                role: Role::User,
                text: text.clone(),
                thinking: String::new(),
                images: vec![],
                error: None,
                created: 0,
            };
            match bridge::message_add(&user).await {
                Ok(m) => self.messages.update(|ms| ms.push(m)),
                Err(e) => {
                    self.live.set(None);
                    self.notify(e);
                    return;
                }
            }
            if first {
                let title = title_from(&text);
                let needs = self.conversations.with_untracked(|cs| {
                    cs.iter().any(|c| c.id == cid && (c.title == "New chat" || c.title.is_empty()))
                });
                if needs {
                    let _ = bridge::conversation_rename(&cid, &title).await;
                    self.conversations.update(|cs| {
                        if let Some(c) = cs.iter_mut().find(|c| c.id == cid) {
                            c.title = title.clone();
                        }
                    });
                }
            }
            self.bump(&cid);
            self.answer(cid, model, run).await;
        });
    }

    /// Writes the answer again: drops the last reply and asks once more.
    pub fn regenerate(self) {
        if self.busy() {
            return;
        }
        let Some(cid) = self.current.get_untracked() else { return };
        let last = self.messages.with_untracked(|m| m.last().cloned());
        let Some(last) = last.filter(|m| m.role == Role::Model) else { return };
        let model = self.settings.with_untracked(|s| s.selected_model.clone());
        if !self.model_exists(&model) {
            self.settings_open.set(true);
            return;
        }
        let run = self.next_run();
        self.live.set(Some(Live { run, ..Default::default() }));
        spawn_local(async move {
            if let Err(e) = bridge::messages_truncate(&cid, &last.id).await {
                self.live.set(None);
                self.notify(e);
                return;
            }
            self.messages.update(|ms| ms.retain(|m| m.id != last.id));
            self.answer(cid, model, run).await;
        });
    }

    pub fn stop(self) {
        if let Some(l) = self.live.get_untracked() {
            spawn_local(async move {
                let _ = bridge::chat_stop(&l.conversation_id).await;
            });
        }
    }

    fn next_run(&self) -> u64 {
        self.run_counter.update(|r| *r += 1);
        self.run_counter.get_untracked()
    }

    fn bump(&self, cid: &str) {
        self.conversations.update(|cs| {
            if let Some(i) = cs.iter().position(|c| c.id == cid) {
                let mut c = cs.remove(i);
                c.updated = js_sys::Date::now() as i64;
                cs.insert(0, c);
            }
        });
    }

    async fn answer(self, cid: String, model: String, run: u64) {
        let (provider_id, model_name) = match split_model_id(&model) {
            Some((p, m)) => (p.to_string(), m.to_string()),
            None => {
                self.live.set(None);
                return;
            }
        };
        let turns: Vec<Turn> = self.messages.with_untracked(|ms| {
            ms.iter()
                .filter(|m| !m.text.is_empty() || !m.images.is_empty())
                .map(|m| Turn { role: m.role, text: m.text.clone(), images: m.images.clone() })
                .collect()
        });
        let request = ChatRequest {
            provider_id,
            model: model_name,
            system: self.settings.with_untracked(|s| s.system_prompt.clone()),
            turns,
            max_tokens: None,
        };
        self.live.set(Some(Live { conversation_id: cid.clone(), run, ..Default::default() }));
        let live = self.live;
        let result = bridge::chat(&cid, &request, move |ev| {
            live.update(|l| {
                let Some(l) = l.as_mut().filter(|l| l.run == run) else { return };
                match ev {
                    StreamEvent::Text(t) => l.text.push_str(&t),
                    StreamEvent::Thinking(t) => l.thinking.push_str(&t),
                    StreamEvent::Notice(n) => l.notice = Some(n),
                    StreamEvent::Error(e) => l.error = Some(e),
                    StreamEvent::Usage(_) | StreamEvent::Done => {}
                }
            });
        })
        .await;
        let still_here = self.current.get_untracked().as_deref() == Some(cid.as_str());
        match result {
            Ok(Some(m)) => {
                if still_here {
                    self.messages.update(|ms| ms.push(m));
                }
                self.bump(&cid);
            }
            Ok(None) => {}
            Err(e) => {
                // The backend could not even start (e.g. no key): show it on the screen.
                if still_here {
                    self.messages.update(|ms| {
                        ms.push(Message {
                            id: format!("local-{run}"),
                            conversation_id: cid.clone(),
                            role: Role::Model,
                            text: String::new(),
                            thinking: String::new(),
                            images: vec![],
                            error: Some(e),
                            created: 0,
                        })
                    });
                }
            }
        }
        if self.live.with_untracked(|l| l.as_ref().map(|l| l.run == run).unwrap_or(false)) {
            self.live.set(None);
        }
    }
}
