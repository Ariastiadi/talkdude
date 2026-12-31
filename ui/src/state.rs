//! App state and the actions that change it.

use std::collections::{HashMap, HashSet};

use leptos::prelude::*;
use wasm_bindgen::JsCast;
use leptos::task::spawn_local;

use talkdude_core::characters::{Character, Persona};
use talkdude_core::device::DEVICE_PROVIDER_ID;
use talkdude_core::web::Source;
use talkdude_core::protocol::{gemini_levels, gemini_runs_code, gemini_thinks};
use talkdude_core::{
    make_model_id, split_model_id, title_from, AnswerOptions, Conversation, FileText, Image, Message, Provider, ProviderKind, Role,
    StreamEvent,
};

use crate::bridge::{self, DeviceModelInfo, Settings, SttModelInfo};
use crate::voice::Phase;

/// The answer being written right now.
#[derive(Clone, Default, PartialEq)]
pub struct Live {
    pub conversation_id: String,
    pub run: u64,
    pub text: String,
    pub thinking: String,
    pub status: Option<String>,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub sources: Vec<Source>,
    pub images: Vec<Image>,
}

/// Something attached to the message being written.
#[derive(Clone, PartialEq)]
pub enum Attachment {
    Reading(String),
    /// A big file on its way to Gemini: tag, name, percent.
    Uploading(String, String, u8),
    Picture(String, Image),
    File(FileText),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SettingsTab {
    Providers,
    Device,
    Persona,
    Memory,
    Voice,
    Appearance,
    Data,
}

#[derive(Clone, Copy)]
pub struct Ctx {
    pub providers: RwSignal<Vec<Provider>>,
    pub device: RwSignal<Vec<DeviceModelInfo>>,
    pub settings: RwSignal<Settings>,
    pub persona: RwSignal<Persona>,
    pub characters: RwSignal<Vec<Character>>,
    pub conversations: RwSignal<Vec<Conversation>>,
    pub search: RwSignal<String>,
    pub current: RwSignal<Option<String>>,
    pub messages: RwSignal<Vec<Message>>,
    pub live: RwSignal<Option<Live>>,
    pub attachments: RwSignal<Vec<Attachment>>,
    pub downloads: RwSignal<HashMap<String, f64>>,
    pub settings_open: RwSignal<bool>,
    pub settings_tab: RwSignal<SettingsTab>,
    pub characters_open: RwSignal<bool>,
    pub sidebar_open: RwSignal<bool>,
    pub toast: RwSignal<Option<String>>,
    pub loaded: RwSignal<bool>,
    pub speaking: RwSignal<Option<String>>,
    pub editing: RwSignal<Option<String>>,
    /// The answer being written again (hidden while the new version streams).
    pub replacing: RwSignal<Option<String>>,
    pub stt: RwSignal<Vec<SttModelInfo>>,
    /// Dictation: 0 idle, 1 recording, 2 turning speech into text.
    pub dictation: RwSignal<u8>,
    pub voice_open: RwSignal<bool>,
    pub voice_run: RwSignal<u64>,
    pub voice_phase: RwSignal<Phase>,
    pub voice_level: RwSignal<f32>,
    pub voice_tap: RwSignal<bool>,
    pub voice_heard: RwSignal<String>,
    /// Picking several chats in the sidebar.
    pub selecting: RwSignal<bool>,
    pub selected: RwSignal<HashSet<String>>,
    /// An answer being edited.
    pub editing_reply: RwSignal<Option<String>>,
    /// Text to put back in the message box (sending failed).
    pub retry_text: RwSignal<Option<String>>,
    /// The app could not start (shown instead of everything else).
    pub fatal: RwSignal<Option<String>>,
    /// A character page or the character editor is open.
    pub sheet_open: RwSignal<bool>,
    pub tools_open: RwSignal<bool>,
    /// The open chat's pinned memories panel.
    pub pins_open: RwSignal<bool>,
    run_counter: RwSignal<u64>,
    /// Memos, so the buttons under every message aren't checked again with each new word.
    is_busy: Memo<bool>,
    is_busy_here: Memo<bool>,
}

/// "1 chat", "3 chats".
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

pub fn ctx() -> Ctx {
    expect_context::<Ctx>()
}

fn now_text() -> String {
    let d = js_sys::Date::new_0();
    d.to_locale_string("en-GB", &js_sys::Object::new()).as_string().unwrap_or_default()
}

impl Ctx {
    pub fn new() -> Ctx {
        let live: RwSignal<Option<Live>> = RwSignal::new(None);
        let current: RwSignal<Option<String>> = RwSignal::new(None);
        Ctx {
            is_busy: Memo::new(move |_| live.with(|l| l.is_some())),
            is_busy_here: Memo::new(move |_| {
                let cur = current.get();
                live.with(|l| l.as_ref().map(|l| l.conversation_id.is_empty() || Some(&l.conversation_id) == cur.as_ref()).unwrap_or(false))
            }),
            providers: RwSignal::new(vec![]),
            device: RwSignal::new(vec![]),
            settings: RwSignal::new(Settings::default()),
            persona: RwSignal::new(Persona::default()),
            characters: RwSignal::new(vec![]),
            conversations: RwSignal::new(vec![]),
            search: RwSignal::new(String::new()),
            current,
            messages: RwSignal::new(vec![]),
            live,
            attachments: RwSignal::new(vec![]),
            downloads: RwSignal::new(HashMap::new()),
            settings_open: RwSignal::new(false),
            settings_tab: RwSignal::new(SettingsTab::Providers),
            characters_open: RwSignal::new(false),
            sidebar_open: RwSignal::new(false),
            toast: RwSignal::new(None),
            loaded: RwSignal::new(false),
            speaking: RwSignal::new(None),
            editing: RwSignal::new(None),
            replacing: RwSignal::new(None),
            stt: RwSignal::new(vec![]),
            dictation: RwSignal::new(0),
            voice_open: RwSignal::new(false),
            voice_run: RwSignal::new(0),
            voice_phase: RwSignal::new(Phase::Listening),
            voice_level: RwSignal::new(0.0),
            voice_tap: RwSignal::new(false),
            voice_heard: RwSignal::new(String::new()),
            selecting: RwSignal::new(false),
            selected: RwSignal::new(HashSet::new()),
            editing_reply: RwSignal::new(None),
            retry_text: RwSignal::new(None),
            fatal: RwSignal::new(None),
            sheet_open: RwSignal::new(false),
            tools_open: RwSignal::new(false),
            pins_open: RwSignal::new(false),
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
            std::time::Duration::from_millis(4500),
        );
    }

    pub fn open_settings(&self, tab: SettingsTab) {
        self.settings_tab.set(tab);
        self.settings_open.set(true);
        self.sidebar_open.set(false);
    }

    pub fn load(self) {
        spawn_local(async move {
            match bridge::settings().await {
                Ok(s) => self.settings.set(s),
                Err(e) => {
                    // In the browser version this means the app's storage couldn't start.
                    if cfg!(feature = "web") {
                        self.fatal.set(Some(e));
                        return;
                    }
                    self.notify(e)
                }
            }
            // Show the window as soon as the theme is known (the rest loads behind it).
            bridge::show_window().await;
            if !self.settings.with_untracked(|s| s.imported_v1) {
                crate::migrate::run(self).await;
            } else if !self.settings.with_untracked(|s| s.imported_v1_extras && s.imported_v1_tools) {
                crate::migrate::run_extras(self).await;
            }
            if let Ok(p) = bridge::providers().await {
                self.providers.set(p);
            }
            if let Ok(d) = bridge::device_models().await {
                self.device.set(d);
            }
            if let Ok(m) = bridge::stt_models().await {
                self.stt.set(m);
            }
            if let Ok(p) = bridge::persona().await {
                self.persona.set(p);
            }
            if let Ok(c) = bridge::characters().await {
                self.characters.set(c);
            }
            self.reload_conversations();
            self.loaded.set(true);
            self.fix_selected_model();
        });
    }

    pub fn reload_conversations(self) {
        let q = self.search.get_untracked();
        spawn_local(async move {
            let q = if q.trim().is_empty() { None } else { Some(q) };
            if let Ok(c) = bridge::conversations(q).await {
                self.conversations.set(c);
            }
        });
    }

    pub fn reload_providers(self) {
        spawn_local(async move {
            if let Ok(p) = bridge::providers().await {
                self.providers.set(p);
            }
            if let Ok(d) = bridge::device_models().await {
                self.device.set(d);
            }
            if let Ok(m) = bridge::stt_models().await {
                self.stt.set(m);
            }
            self.fix_selected_model();
        });
    }

    pub fn reload_characters(self) {
        spawn_local(async move {
            if let Ok(c) = bridge::characters().await {
                self.characters.set(c);
            }
        });
    }

    /// Every model the user can pick: (composite id, label, group).
    pub fn model_choices(&self) -> Vec<(String, String, String)> {
        let mut out: Vec<(String, String, String)> = self.device.with(|d| {
            d.iter()
                .filter(|m| m.downloaded)
                .map(|m| (make_model_id(DEVICE_PROVIDER_ID, &m.key), m.name.clone(), "On this device".to_string()))
                .collect()
        });
        out.extend(self.providers.with(|ps| {
            ps.iter()
                .flat_map(|p| p.models.iter().map(move |m| (make_model_id(&p.id, m), m.clone(), p.name.clone())))
                .collect::<Vec<_>>()
        }));
        out
    }

    pub fn model_exists(&self, id: &str) -> bool {
        self.model_choices().iter().any(|(m, _, _)| m == id)
    }

    /// True when the chosen model is an on-device model that thinks first.
    pub fn model_thinks(&self) -> bool {
        let sel = self.settings.with(|s| s.selected_model.clone());
        match split_model_id(&sel) {
            Some((DEVICE_PROVIDER_ID, key)) => self.device.with(|d| d.iter().any(|m| m.key == key && m.thinks)),
            _ => self.gemini_model().map(|m| gemini_thinks(&m)).unwrap_or(false),
        }
    }

    /// The selected model's name when it is a Gemini model.
    /// The Gemini provider of the chosen model (None for other AIs).
    pub fn gemini_provider(&self) -> Option<String> {
        self.gemini_model()?;
        let sel = self.settings.with_untracked(|s| s.selected_model.clone());
        sel.split_once("::").map(|(p, _)| p.to_string())
    }

    pub fn gemini_model(&self) -> Option<String> {
        let sel = self.settings.with(|s| s.selected_model.clone());
        let (pid, model) = split_model_id(&sel)?;
        let kind = self.providers.with(|ps| ps.iter().find(|p| p.id == pid).map(|p| p.kind))?;
        (kind == ProviderKind::Gemini).then(|| model.to_string())
    }

    /// Thinking levels the selected model offers (Gemini 3).
    pub fn thinking_levels(&self) -> &'static [&'static str] {
        self.gemini_model().map(|m| gemini_levels(&m)).unwrap_or(&[])
    }

    /// The selected model can run code itself (Gemini).
    pub fn model_runs_code(&self) -> bool {
        self.gemini_model().map(|m| gemini_runs_code(&m)).unwrap_or(false)
    }

    /// Changes the text of an answer.
    pub fn edit_reply(self, id: String, text: String) {
        spawn_local(async move {
            match bridge::message_set_text(&id, &text).await {
                Ok(m) => {
                    self.messages.update(|ms| {
                        if let Some(x) = ms.iter_mut().find(|x| x.id == m.id) {
                            *x = m;
                        }
                    });
                    self.editing_reply.set(None);
                }
                Err(e) => self.notify(e),
            }
        });
    }

    /// Deletes the picked chats.
    pub fn delete_selected(self) {
        let ids: Vec<String> = self.selected.get_untracked().into_iter().collect();
        spawn_local(async move {
            let mut done = 0;
            let mut error = None;
            for id in &ids {
                match bridge::conversation_delete(id).await {
                    Ok(()) => done += 1,
                    Err(e) => error = Some(e),
                }
            }
            if self.current.get_untracked().map(|c| ids.contains(&c)).unwrap_or(false) {
                self.new_chat();
            }
            self.selected.set(HashSet::new());
            self.selecting.set(false);
            self.reload_conversations();
            match error {
                Some(e) => self.notify(format!("Deleted {done} of {}. {e}", ids.len())),
                None => self.notify(format!("Deleted {done} chat{}", if done == 1 { "" } else { "s" })),
            }
        });
    }

    /// Pins the picked chats (or unpins them when all are pinned).
    pub fn pin_selected(self) {
        let ids: Vec<String> = self.selected.get_untracked().into_iter().collect();
        let all_pinned = self.conversations.with_untracked(|cs| ids.iter().all(|id| cs.iter().any(|c| &c.id == id && c.pinned)));
        spawn_local(async move {
            for id in &ids {
                let _ = bridge::conversation_pin(id, !all_pinned).await;
            }
            self.selected.set(HashSet::new());
            self.selecting.set(false);
            self.reload_conversations();
        });
    }

    fn fix_selected_model(&self) {
        let sel = self.settings.with_untracked(|s| s.selected_model.clone());
        if !self.model_exists(&sel) {
            let choices = self.model_choices();
            // The same provider first (its old model may have been retired).
            let same = split_model_id(&sel).and_then(|(p, _)| choices.iter().find(|(id, _, _)| split_model_id(id).is_some_and(|(q, _)| q == p)));
            if let Some((id, _, _)) = same.or_else(|| choices.first()).cloned() {
                self.set_model(id);
            }
        }
    }

    /// The Tools as they are switched now.
    pub fn tools_now(&self) -> talkdude_core::ChatTools {
        self.settings.with_untracked(|s| talkdude_core::ChatTools {
            web: s.web,
            think: s.think,
            thinking_level: s.thinking_level.clone(),
            code_execution: s.code_execution,
        })
    }

    /// Saves the Tools: for the open chat, and as the start for new chats.
    pub fn save_tools(self) {
        self.save_settings();
        if let Some(cid) = self.current.get_untracked() {
            self.keep_tools(cid);
        }
    }

    /// Remembers the current Tools for this chat.
    pub fn keep_tools(self, cid: String) {
        let t = self.tools_now();
        self.conversations.update(|cs| {
            if let Some(c) = cs.iter_mut().find(|c| c.id == cid) {
                c.tools = Some(t.clone());
            }
        });
        spawn_local(async move {
            let _ = bridge::conversation_tools(&cid, &t).await;
        });
    }

    /// Switches the Tools to the ones this chat had.
    fn apply_tools(&self, id: &str) {
        if let Some(t) = self.conversations.with_untracked(|cs| cs.iter().find(|c| c.id == id).and_then(|c| c.tools.clone())) {
            self.settings.update(|s| {
                s.web = t.web;
                s.think = t.think;
                if !t.thinking_level.is_empty() {
                    s.thinking_level = t.thinking_level.clone();
                }
                s.code_execution = t.code_execution;
            });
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

    pub fn current_conversation(&self) -> Option<Conversation> {
        let id = self.current.get()?;
        self.conversations.with(|cs| cs.iter().find(|c| c.id == id).cloned())
    }

    pub fn character_of(&self, id: &str) -> Option<Character> {
        self.characters.with(|cs| cs.iter().find(|c| c.id == id).cloned())
    }

    pub fn new_chat(self) {
        self.current.set(None);
        self.messages.set(vec![]);
        self.editing.set(None);
        self.sidebar_open.set(false);
        self.characters_open.set(false);
    }

    pub fn open(self, id: String) {
        self.sidebar_open.set(false);
        self.characters_open.set(false);
        self.editing.set(None);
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
        self.apply_tools(&id);
        self.reload_messages(id);
    }

    fn reload_messages(self, id: String) {
        spawn_local(async move {
            match bridge::messages(&id).await {
                Ok(m) if self.current.get_untracked().as_deref() == Some(id.as_str()) => self.messages.set(m),
                Ok(_) => {}
                Err(e) => self.notify(e),
            }
        });
    }

    /// Starts a chat with a character (its greeting comes first).
    pub fn start_character(self, character_id: String) {
        let model = self.settings.with_untracked(|s| s.selected_model.clone());
        spawn_local(async move {
            match bridge::conversation_create("", &model, Some(character_id)).await {
                Ok(c) => {
                    let id = c.id.clone();
                    self.conversations.update(|cs| cs.insert(0, c));
                    self.current.set(None);
                    self.keep_tools(id.clone());
                    self.open(id);
                }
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

    pub fn toggle_pin(self, id: String) {
        let pinned = self.conversations.with_untracked(|cs| cs.iter().find(|c| c.id == id).map(|c| c.pinned).unwrap_or(false));
        spawn_local(async move {
            match bridge::conversation_pin(&id, !pinned).await {
                Ok(()) => self.reload_conversations(),
                Err(e) => self.notify(e),
            }
        });
    }

    /// Archives a chat (or brings it back).
    pub fn toggle_archive(self, id: String) {
        let archived = self.conversations.with_untracked(|cs| cs.iter().find(|c| c.id == id).map(|c| c.archived).unwrap_or(false));
        spawn_local(async move {
            match bridge::conversations_archive(&[id], !archived).await {
                Ok(()) => {
                    self.notify(if archived { "Chat brought back" } else { "Chat archived" });
                    self.reload_conversations()
                }
                Err(e) => self.notify(e),
            }
        });
    }

    pub fn archive_selected(self) {
        let ids: Vec<String> = self.selected.get_untracked().into_iter().collect();
        let all_archived = self.conversations.with_untracked(|cs| ids.iter().all(|id| cs.iter().any(|c| &c.id == id && c.archived)));
        spawn_local(async move {
            if let Err(e) = bridge::conversations_archive(&ids, !all_archived).await {
                self.notify(e);
            }
            self.selected.set(HashSet::new());
            self.selecting.set(false);
            self.reload_conversations();
        });
    }

    /// Pins a fact to the open chat (always sent to the AI in this chat).
    pub fn pin_to_chat(self, text: String) {
        let Some(cid) = self.current.get_untracked() else { return };
        let t: String = text.trim().chars().take(600).collect();
        if t.is_empty() {
            return;
        }
        spawn_local(async move {
            match bridge::chat_memory_add(&cid, &t).await {
                Ok(list) => {
                    self.set_memories(&cid, list);
                    self.notify("Pinned to this chat's memory");
                }
                Err(e) => self.notify(e),
            }
        });
    }

    pub fn unpin_from_chat(self, id: String) {
        let Some(cid) = self.current.get_untracked() else { return };
        spawn_local(async move {
            match bridge::chat_memory_remove(&cid, &id).await {
                Ok(list) => self.set_memories(&cid, list),
                Err(e) => self.notify(e),
            }
        });
    }

    fn set_memories(&self, cid: &str, list: Vec<talkdude_core::PinnedMemory>) {
        self.conversations.update(|cs| {
            if let Some(c) = cs.iter_mut().find(|c| c.id == cid) {
                c.memories = list;
            }
        });
    }

    /// Facts pinned to the open chat.
    pub fn chat_memories(&self) -> Vec<talkdude_core::PinnedMemory> {
        let cur = self.current.get();
        self.conversations.with(|cs| cur.and_then(|id| cs.iter().find(|c| c.id == id).map(|c| c.memories.clone())).unwrap_or_default())
    }

    /// Continues the chat up to this message in a new chat.
    pub fn branch_to_new_chat(self, message_id: String) {
        let Some(cid) = self.current.get_untracked() else { return };
        if self.busy() {
            return;
        }
        spawn_local(async move {
            match bridge::conversation_branch(&cid, &message_id).await {
                Ok(c) => {
                    let id = c.id.clone();
                    self.conversations.update(|cs| cs.insert(0, c));
                    self.open(id);
                    self.notify("Continued in a new chat");
                }
                Err(e) => self.notify(e),
            }
        });
    }

    /// Shows another version of the chat after an edited message.
    pub fn show_branch(self, message_id: String, index: usize) {
        let Some(cid) = self.current.get_untracked() else { return };
        if self.busy() {
            return;
        }
        spawn_local(async move {
            match bridge::message_branch(&cid, &message_id, index).await {
                Ok(ms) => {
                    if self.current.get_untracked().as_deref() == Some(cid.as_str()) {
                        self.messages.set(ms);
                    }
                }
                Err(e) => self.notify(e),
            }
        });
    }

    pub fn rename(self, id: String, title: String) {
        spawn_local(async move {
            match bridge::conversation_rename(&id, &title).await {
                Ok(()) => self.reload_conversations(),
                Err(e) => self.notify(e),
            }
        });
    }

    /// Some answer is being written (in any chat).
    pub fn busy(&self) -> bool {
        self.is_busy.get()
    }

    /// An answer is being written in the chat on screen.
    pub fn busy_here(&self) -> bool {
        self.is_busy_here.get()
    }

    fn ready_model(&self) -> Option<String> {
        let model = self.settings.with_untracked(|s| s.selected_model.clone());
        if self.model_exists(&model) {
            Some(model)
        } else {
            self.notify("Add an AI provider or download an on-device model first.");
            self.open_settings(SettingsTab::Providers);
            None
        }
    }

    /// Sends a message in the current conversation (creating one if needed).
    /// False when nothing was sent.
    pub fn send(self, text: String) -> bool {
        let text = text.trim().to_string();
        let atts = self.attachments.get_untracked();
        if atts.iter().any(|a| matches!(a, Attachment::Uploading(..))) {
            self.notify("Still sending the file to Gemini…");
            return false;
        }
        if atts.iter().any(|a| matches!(a, Attachment::Reading(_))) {
            self.notify("Still reading the attached file…");
            return false;
        }
        if text.is_empty() && atts.is_empty() {
            return false;
        }
        if self.busy() {
            if !self.busy_here() {
                self.notify("Still answering in another chat. Wait a moment or stop it there.");
            }
            return false;
        }
        let Some(model) = self.ready_model() else { return false };
        let restore_atts = atts.clone();
        let restore_text = text.clone();
        let put_back = move || {
            self.attachments.set(restore_atts.clone());
            self.retry_text.set(Some(restore_text.clone()));
        };
        let images: Vec<Image> = atts.iter().filter_map(|a| if let Attachment::Picture(_, i) = a { Some(i.clone()) } else { None }).collect();
        let files: Vec<FileText> = atts.iter().filter_map(|a| if let Attachment::File(f) = a { Some(f.clone()) } else { None }).collect();
        self.attachments.set(vec![]);
        let run = self.next_run();
        self.live.set(Some(Live { run, ..Default::default() }));
        spawn_local(async move {
            let title_src = if text.is_empty() { files.first().map(|f| f.name.clone()).unwrap_or_else(|| "Picture".into()) } else { text.clone() };
            let cid = match self.current.get_untracked() {
                Some(c) => c,
                None => match bridge::conversation_create(&title_from(&title_src), &model, None).await {
                    Ok(c) => {
                        let id = c.id.clone();
                        self.conversations.update(|cs| cs.insert(0, c));
                        self.current.set(Some(id.clone()));
                        self.messages.set(vec![]);
                        self.keep_tools(id.clone());
                        id
                    }
                    Err(e) => {
                        self.live.set(None);
                        put_back();
                        self.notify(e);
                        return;
                    }
                },
            };
            let first_user = self.messages.with_untracked(|m| !m.iter().any(|x| x.role == Role::User));
            let user = Message {
                id: String::new(),
                conversation_id: cid.clone(),
                role: Role::User,
                text: text.clone(),
                thinking: String::new(),
                images,
                error: None,
                created: 0,
                files,
                sources: vec![],
                variants: vec![],
                variant: 0,
                branch: String::new(),
                branch_index: 0,
                branch_count: 0,
            };
            match bridge::message_add(&user).await {
                Ok(m) => self.messages.update(|ms| ms.push(m)),
                Err(e) => {
                    self.live.set(None);
                    put_back();
                    self.notify(e);
                    return;
                }
            }
            if first_user {
                let needs = self.conversations.with_untracked(|cs| {
                    cs.iter().any(|c| c.id == cid && c.character_id.is_none() && (c.title == "New chat" || c.title.is_empty()))
                });
                if needs {
                    let title = title_from(&title_src);
                    let _ = bridge::conversation_rename(&cid, &title).await;
                    self.conversations.update(|cs| {
                        if let Some(c) = cs.iter_mut().find(|c| c.id == cid) {
                            c.title = title.clone();
                        }
                    });
                }
            }
            self.bump(&cid);
            let model_for_title = model.clone();
            self.answer(cid.clone(), model, run, None).await;
            // A cloud AI names a new chat (on-device models keep the first words).
            if first_user && !model_for_title.starts_with("device::") {
                let auto = title_from(&title_src);
                let still_auto = self.conversations.with_untracked(|cs| {
                    cs.iter().any(|c| c.id == cid && c.character_id.is_none() && c.title == auto)
                });
                if still_auto {
                    if let Ok(t) = bridge::conversation_title(&cid, &model_for_title).await {
                        self.conversations.update(|cs| {
                            if let Some(c) = cs.iter_mut().find(|c| c.id == cid) {
                                c.title = t.clone();
                            }
                        });
                    }
                }
            }
        });
        true
    }

    /// Writes the last answer again. The old answer is kept as another version (‹ 1/2 ›).
    pub fn regenerate(self) {
        if self.busy() {
            return;
        }
        let Some(cid) = self.current.get_untracked() else { return };
        let last = self.messages.with_untracked(|m| m.last().cloned());
        let Some(last) = last.filter(|m| m.role == Role::Model) else { return };
        let Some(model) = self.ready_model() else { return };
        let run = self.next_run();
        self.live.set(Some(Live { run, ..Default::default() }));
        spawn_local(async move {
            if last.id.starts_with("local-") {
                // Only on the screen (it failed before saving): just ask again.
                self.messages.update(|ms| ms.retain(|m| m.id != last.id));
                self.answer(cid, model, run, None).await;
            } else {
                self.replacing.set(Some(last.id.clone()));
                self.answer(cid, model, run, Some(last.id)).await;
                self.replacing.set(None);
            }
        });
    }

    /// Shows another version of an answer.
    pub fn show_variant(self, message_id: String, index: usize) {
        spawn_local(async move {
            match bridge::message_variant(&message_id, index).await {
                Ok(m) => self.messages.update(|ms| {
                    if let Some(x) = ms.iter_mut().find(|x| x.id == m.id) {
                        *x = m;
                    }
                }),
                Err(e) => self.notify(e),
            }
        });
    }

    /// Changes a sent message; the answer is written again. The chat as it was
    /// stays as an earlier version.
    pub fn edit(self, message_id: String, text: String) {
        let text = text.trim().to_string();
        self.editing.set(None);
        if text.is_empty() || self.busy() {
            return;
        }
        let Some(cid) = self.current.get_untracked() else { return };
        let Some(model) = self.ready_model() else { return };
        let run = self.next_run();
        self.live.set(Some(Live { run, ..Default::default() }));
        spawn_local(async move {
            let edited = match bridge::message_edit(&cid, &message_id, &text).await {
                Ok(m) => m,
                Err(e) => {
                    self.live.set(None);
                    self.notify(e);
                    return;
                }
            };
            // The earlier version is kept (‹ 1/2 › on the message).
            self.messages.update(|ms| {
                if let Some(i) = ms.iter().position(|m| m.id == message_id) {
                    ms.truncate(i);
                    ms.push(edited);
                }
            });
            self.answer(cid, model, run, None).await;
        });
    }

    pub fn stop(self) {
        if let Some(l) = self.live.get_untracked() {
            if l.conversation_id.is_empty() {
                return;
            }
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
                let at = if c.pinned { 0 } else { cs.iter().position(|x| !x.pinned).unwrap_or(cs.len()) };
                cs.insert(at, c);
            }
        });
    }

    async fn answer(self, cid: String, model: String, run: u64, replace: Option<String>) {
        let options = AnswerOptions {
            model,
            web: self.settings.with_untracked(|s| s.web),
            think: self.settings.with_untracked(|s| s.think),
            replace: replace.clone(),
        };
        self.live.set(Some(Live { conversation_id: cid.clone(), run, ..Default::default() }));
        let live = self.live;
        let me = self;
        // Tokens arrive one by one; the screen is redrawn a few times a second at most,
        // so slow phones keep up with fast models.
        let pending: std::rc::Rc<std::cell::RefCell<Vec<StreamEvent>>> = Default::default();
        let scheduled = std::rc::Rc::new(std::cell::Cell::new(false));
        let flush = {
            let pending = pending.clone();
            let scheduled = scheduled.clone();
            move || {
                scheduled.set(false);
                let evs: Vec<StreamEvent> = pending.borrow_mut().drain(..).collect();
                if evs.is_empty() {
                    return;
                }
                live.update(|l| {
                    let Some(l) = l.as_mut().filter(|l| l.run == run) else { return };
                    for ev in evs {
                        match ev {
                            StreamEvent::Text(t) => {
                                l.status = None;
                                l.text.push_str(&t)
                            }
                            StreamEvent::Thinking(t) => {
                                l.status = None;
                                l.thinking.push_str(&t)
                            }
                            StreamEvent::Status(s) => l.status = Some(s),
                            StreamEvent::Notice(n) => l.notice = Some(n),
                            StreamEvent::Error(e) => l.error = Some(e),
                            StreamEvent::Sources(s) => l.sources = s,
                            StreamEvent::Image(i) => {
                                l.status = None;
                                l.images.push(i)
                            }
                            StreamEvent::Memory(_) | StreamEvent::Usage(_) | StreamEvent::Done => {}
                        }
                    }
                });
            }
        };
        // Another model stepped in: the provider's list of models may have changed.
        let switched = std::rc::Rc::new(std::cell::Cell::new(false));
        let switched_after = switched.clone();
        let on_event = {
            let pending = pending.clone();
            let flush = flush.clone();
            move |ev: StreamEvent| {
                if let StreamEvent::Memory(m) = &ev {
                    me.notify(m.clone());
                }
                if matches!(ev, StreamEvent::Notice(_)) {
                    switched.set(true);
                }
                let first_text = matches!(ev, StreamEvent::Text(_) | StreamEvent::Thinking(_)) && live.with_untracked(|l| l.as_ref().map(|l| l.text.is_empty() && l.thinking.is_empty()).unwrap_or(false)) && pending.borrow().is_empty();
                pending.borrow_mut().push(ev);
                if first_text {
                    flush(); // the first words show at once
                } else if !scheduled.get() {
                    scheduled.set(true);
                    let f = flush.clone();
                    let cb = wasm_bindgen::closure::Closure::once_into_js(f);
                    if let Some(w) = web_sys::window() {
                        let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(cb.unchecked_ref(), 90);
                    }
                }
            }
        };
        let result = bridge::chat(&cid, &options, &now_text(), on_event).await;
        flush();
        if switched_after.get() {
            self.reload_providers();
        }
        let still_here = self.current.get_untracked().as_deref() == Some(cid.as_str());
        match result {
            Ok(Some(m)) => {
                let auto = self.settings.with_untracked(|s| s.auto_read) && m.error.is_none() && !m.text.is_empty();
                if still_here {
                    self.messages.update(|ms| match ms.iter_mut().find(|x| x.id == m.id) {
                        Some(x) => *x = m.clone(),
                        None => ms.push(m.clone()),
                    });
                    if auto {
                        crate::speech::speak(self, m.id.clone(), &m.text);
                    }
                }
                self.bump(&cid);
            }
            Ok(None) => {}
            Err(e) => {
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
                            files: vec![],
                            sources: vec![],
                            variants: vec![],
                            variant: 0,
                            branch: String::new(),
                            branch_index: 0,
                            branch_count: 0,
                        })
                    });
                }
            }
        }
        if self.live.with_untracked(|l| l.as_ref().map(|l| l.run == run).unwrap_or(false)) {
            self.live.set(None);
        }
    }

    /// Downloads an on-device model (and its picture support when asked).
    pub fn download(self, file: String, url: String, size: u64) {
        if self.downloads.with_untracked(|d| d.contains_key(&file)) {
            return;
        }
        self.downloads.update(|d| {
            d.insert(file.clone(), 0.0);
        });
        let downloads = self.downloads;
        let f2 = file.clone();
        spawn_local(async move {
            let r = bridge::device_download(&url, &file, move |n| {
                downloads.update(|d| {
                    if let Some(p) = d.get_mut(&f2) {
                        *p = (n as f64 / size.max(1) as f64).min(1.0);
                    }
                });
            })
            .await;
            self.downloads.update(|d| {
                d.remove(&file);
            });
            match r {
                Ok(()) => self.notify("Download finished."),
                Err(e) if e.to_lowercase().contains("cancel") => {}
                Err(e) => self.notify(format!("Download failed: {e}")),
            }
            self.reload_providers();
        });
    }
}
