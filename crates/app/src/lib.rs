//! The app backend of talkdude 2: the screen asks, this side keeps the data,
//! holds the API keys, talks to the AI providers and writes the answers.
//!
//! The same code runs in the Tauri app (Windows, macOS, Linux, Android) and in
//! the browser version (Edge); each platform supplies a [`Host`].

pub mod answer;
pub mod backup;
pub mod extract;
pub mod host;
pub mod learn;
mod mel;
pub mod migrate;
pub mod run;
pub mod settings;
pub mod store;
pub mod stt;

use std::collections::HashMap;
use std::sync::Mutex;

use serde::Serialize;
use tokio::sync::watch;

use talkdude_core::cards;
use talkdude_core::characters::{self, Character, Persona};
use talkdude_core::device::DEVICE_PROVIDER_ID;
use talkdude_core::memory::Note;
use talkdude_core::net::{self, Endpoint};
use talkdude_core::{Conversation, FileText, Message, PinnedMemory, Provider, Role, MAX_PINNED};

pub use answer::Sink;
pub use backup::RestoreSummary;
pub use host::{DeviceJob, Emit, Host, MaybeSend, MaybeSync};
pub use migrate::ImportSummary;
pub use settings::{check_base_url, load_settings, Instruction, Settings};
use store::{new_id, now_ms, Store};

pub struct App<H: Host> {
    pub store: Mutex<Store>,
    pub host: H,
    pub client: reqwest::Client,
    /// Answers being written, by conversation id. Sending `true` stops one.
    running: Mutex<HashMap<String, (u64, watch::Sender<bool>)>>,
    /// Big files on their way to Gemini, by upload id.
    uploads: Mutex<HashMap<String, Upload>>,
    /// Models that hit their limit, and until when they are left alone: (provider, model), ms.
    /// An empty model stands for all of the provider's.
    resting: Mutex<HashMap<(String, String), i64>>,
}

struct Upload {
    url: String,
    provider: String,
    name: String,
    mime: String,
    size: u64,
    /// Gone when the upload is stopped, which ends the piece being sent.
    alive: watch::Sender<()>,
}

/// Biggest file Gemini keeps (Files API).
pub const MAX_GEMINI_FILE: u64 = 2 * 1024 * 1024 * 1024;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Serialize)]
pub struct RunOutput {
    pub output: String,
    pub error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceModelInfo {
    #[serde(flatten)]
    pub model: talkdude_core::device::DeviceModel,
    pub file: String,
    pub vision_file: Option<String>,
    pub downloaded: bool,
    pub vision_downloaded: bool,
}

impl<H: Host> App<H> {
    pub fn new(store: Store, host: H) -> Self {
        App { store: Mutex::new(store), host, client: net::client(), running: Mutex::new(HashMap::new()), uploads: Mutex::new(HashMap::new()), resting: Mutex::new(HashMap::new()) }
    }

    pub fn with_store<T>(&self, f: impl FnOnce(&Store) -> rusqlite::Result<T>) -> Result<T, String> {
        let s = self.store.lock().map_err(|_| "The database is busy. Try again.".to_string())?;
        f(&s).map_err(err)
    }

    fn with_store_mut<T>(&self, f: impl FnOnce(&mut Store) -> rusqlite::Result<T>) -> Result<T, String> {
        let mut s = self.store.lock().map_err(|_| "The database is busy. Try again.".to_string())?;
        f(&mut s).map_err(err)
    }

    /// True while an answer is being written.
    pub fn busy(&self) -> bool {
        self.running.lock().map(|r| !r.is_empty()).unwrap_or(false)
    }

    // === Providers ===

    pub fn providers(&self) -> Result<Vec<Provider>, String> {
        let mut list = self.with_store(|s| s.providers())?;
        for p in &mut list {
            p.has_key = self.host.has_secret(&p.id);
        }
        Ok(list)
    }

    /// Saves a provider. `api_key`: None keeps the saved key, "" removes it.
    pub fn provider_save(&self, mut provider: Provider, api_key: Option<String>) -> Result<Provider, String> {
        provider.base_url = check_base_url(&provider.base_url)?;
        provider.name = provider.name.trim().chars().take(60).collect();
        if provider.name.is_empty() {
            return Err("Give the provider a name.".into());
        }
        if provider.id.trim().is_empty() {
            provider.id = new_id();
        }
        if provider.id.contains(talkdude_core::MODEL_SEP) || provider.id == DEVICE_PROVIDER_ID {
            return Err("Invalid provider id.".into());
        }
        let mut seen = std::collections::HashSet::new();
        provider.models = provider
            .models
            .iter()
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty() && seen.insert(m.clone()))
            .collect();
        self.with_store(|s| s.save_provider(&provider))?;
        if let Some(k) = api_key {
            self.host.set_secret(&provider.id, k.trim())?;
        }
        provider.has_key = self.host.has_secret(&provider.id);
        Ok(provider)
    }

    pub fn provider_delete(&self, id: &str) -> Result<(), String> {
        self.with_store(|s| s.delete_provider(id))?;
        self.host.set_secret(id, "")
    }

    /// Fetches the provider's model list (also tests the key).
    pub async fn provider_models(&self, id: &str, free_only: bool) -> Result<Vec<String>, String> {
        let p = self.with_store(|s| s.provider(id))?.ok_or("Provider not found.")?;
        let key = self.host.secret(&p.id).unwrap_or_default();
        if key.is_empty() && settings::needs_key(&p) {
            return Err(format!("{}: add an API key first.", p.name));
        }
        let ep = Endpoint { kind: p.kind, name: &p.name, base_url: &p.base_url, api_key: &key };
        // Without a key Kilo only answers with its free models.
        let free_only = free_only || (key.is_empty() && p.base_url.contains("kilo.ai"));
        net::list_models(&self.client, &ep, free_only).await
    }

    /// Asks the provider for its models and replaces the saved ones it no longer has.
    /// None when the list couldn't be read.
    pub async fn provider_refresh(&self, id: &str) -> Option<Vec<String>> {
        let mut p = self.with_store(|s| s.provider(id)).ok()??;
        // Only free models saved: only free ones take their place.
        let free_only = (!p.models.is_empty() || p.base_url.contains("openrouter.ai")) && p.models.iter().all(|m| talkdude_core::models::is_free_id(m));
        let list = net::timeout(std::time::Duration::from_secs(15), self.provider_models(id, free_only)).await.ok()?.ok()?;
        let models = talkdude_core::models::refreshed(&p.models, &list);
        if models != p.models {
            p.models = models.clone();
            self.with_store(|s| s.save_provider(&p)).ok()?;
        }
        Some(models)
    }

    // === Settings ===

    pub fn settings(&self) -> Result<Settings, String> {
        self.with_store(|s| Ok(load_settings(s)))
    }

    pub fn settings_save(&self, mut settings: Settings) -> Result<(), String> {
        settings.system_prompt = settings.system_prompt.chars().take(20_000).collect();
        settings.speech_rate = settings.speech_rate.clamp(0.5, 2.0);
        settings.instructions.retain(|i| !i.text.trim().is_empty());
        settings.instructions.truncate(30);
        for i in &mut settings.instructions {
            i.text = i.text.trim().chars().take(2000).collect();
            if i.id.is_empty() {
                i.id = new_id();
            }
        }
        self.with_store(|s| settings::save_settings(s, &settings))
    }

    pub fn persona(&self) -> Result<Persona, String> {
        self.with_store(|s| Ok(s.setting("persona")?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()))
    }

    pub fn persona_save(&self, persona: Persona) -> Result<(), String> {
        let p = Persona {
            name: persona.name.trim().chars().take(60).collect(),
            description: persona.description.trim().chars().take(4000).collect(),
        };
        let json = serde_json::to_string(&p).map_err(err)?;
        self.with_store(|s| s.set_setting("persona", &json))
    }

    // === Conversations ===

    pub fn conversations(&self, query: Option<String>) -> Result<Vec<Conversation>, String> {
        match query.map(|q| q.trim().to_string()).filter(|q| !q.is_empty()) {
            Some(q) => self.with_store(|s| s.search(&q)),
            None => self.with_store(|s| s.conversations()),
        }
    }

    pub fn messages(&self, conversation_id: &str) -> Result<Vec<Message>, String> {
        self.with_store(|s| s.messages(conversation_id))
    }

    /// Starts a chat. With a character, its greeting is the first message.
    pub fn conversation_create(&self, title: String, model: String, character_id: Option<String>) -> Result<Conversation, String> {
        self.with_store(|s| {
            let character = match character_id.as_deref() {
                Some(id) => settings::all_characters(s)?.into_iter().find(|c| c.id == id),
                None => None,
            };
            let title = match &character {
                Some(c) => c.name.clone(),
                None => title,
            };
            let conv = s.create_conversation(&title, &model, character.as_ref().map(|c| c.id.as_str()))?;
            if let Some(c) = character.filter(|c| !c.greeting.trim().is_empty()) {
                let persona: Persona = s.setting("persona")?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
                s.add_message(Message {
                    id: String::new(),
                    conversation_id: conv.id.clone(),
                    role: Role::Model,
                    text: characters::fill_names(&c.greeting, &c.name, &persona.name),
                    thinking: String::new(),
                    images: vec![],
                    error: None,
                    created: 0,
                    files: vec![],
                    sources: vec![],
                    variants: vec![],
                    variant: 0,
                    branch: String::new(),
                    branch_index: 0,
                    branch_count: 0,
                })?;
            }
            Ok(conv)
        })
    }

    pub fn conversation_rename(&self, id: &str, title: &str) -> Result<(), String> {
        let t: String = title.trim().chars().take(120).collect();
        self.with_store(|s| s.rename_conversation(id, if t.is_empty() { "New chat" } else { &t }))
    }

    pub fn conversation_model(&self, id: &str, model: &str) -> Result<(), String> {
        self.with_store(|s| s.set_conversation_model(id, model))
    }

    pub fn conversation_pin(&self, id: &str, pinned: bool) -> Result<(), String> {
        self.with_store(|s| s.set_pinned(id, pinned))
    }

    /// Archives or brings back chats (archiving also unpins them).
    pub fn conversations_archive(&self, ids: &[String], archived: bool) -> Result<(), String> {
        self.with_store(|s| {
            for id in ids {
                s.set_archived(id, archived)?;
            }
            Ok(())
        })
    }

    /// Pins a fact to this chat: it is always sent to the AI here.
    pub fn chat_memory_add(&self, conversation_id: &str, text: &str) -> Result<Vec<PinnedMemory>, String> {
        let t: String = text.trim().chars().take(600).collect();
        if t.chars().count() < 2 {
            return Err("Write something to pin.".into());
        }
        let conv = self.with_store(|s| s.conversation(conversation_id))?.ok_or("This chat was deleted.")?;
        let mut list = conv.memories;
        if list.iter().any(|m| m.text == t) {
            return Ok(list);
        }
        if list.len() >= MAX_PINNED {
            return Err(format!("Memory is full (max {MAX_PINNED}). Unpin something first."));
        }
        list.push(PinnedMemory { id: new_id(), text: t, created: now_ms() });
        self.with_store(|s| s.set_memories(conversation_id, &list))?;
        Ok(list)
    }

    pub fn chat_memory_remove(&self, conversation_id: &str, id: &str) -> Result<Vec<PinnedMemory>, String> {
        let conv = self.with_store(|s| s.conversation(conversation_id))?.ok_or("This chat was deleted.")?;
        let list: Vec<PinnedMemory> = conv.memories.into_iter().filter(|m| m.id != id).collect();
        self.with_store(|s| s.set_memories(conversation_id, &list))?;
        Ok(list)
    }

    /// Copies the chat up to this message into a new chat.
    pub fn conversation_branch(&self, conversation_id: &str, message_id: &str) -> Result<Conversation, String> {
        self.with_store_mut(|s| s.transaction(|s| s.copy_to_new_chat(conversation_id, message_id)))
    }

    /// A short title for a new chat, written by its AI (cloud models only).
    pub async fn conversation_title(&self, conversation_id: &str, model: &str) -> Result<String, String> {
        let (provider_id, model_name) = talkdude_core::split_model_id(model).ok_or("No model.")?;
        if provider_id == DEVICE_PROVIDER_ID {
            return Err("On-device models keep the first words as the title.".into());
        }
        let p = self.with_store(|s| s.provider(provider_id))?.ok_or("Provider not found.")?;
        if talkdude_core::models::is_free_id(model_name) || settings::keyless(&p) {
            return Err("A title isn't worth one of the few free messages.".into());
        }
        let key = self.host.secret(&p.id).unwrap_or_default();
        if key.is_empty() && settings::needs_key(&p) {
            return Err("No key.".into());
        }
        let msgs = self.messages(conversation_id)?;
        let user = msgs.iter().find(|m| m.role == Role::User).map(|m| m.text.clone()).unwrap_or_default();
        let reply = msgs.iter().find(|m| m.role == Role::Model && m.error.is_none()).map(|m| m.text.clone()).unwrap_or_default();
        if user.trim().is_empty() || reply.trim().is_empty() {
            return Err("Nothing to name yet.".into());
        }
        let prompt = format!(
            "Generate a very short title (max 6 words) for this conversation, in the language of the conversation. Reply with ONLY the title, nothing else.\n\nUser: {}\nAssistant: {}",
            answer::short(&user, 500),
            answer::short(&reply, 500)
        );
        let turns = vec![talkdude_core::Turn { role: Role::User, text: prompt, images: vec![] }];
        let ep = Endpoint { kind: p.kind, name: &p.name, base_url: &p.base_url, api_key: &key };
        let (_tx, rx) = watch::channel(false);
        let mut text = String::new();
        let mut failed = false;
        let max = if p.kind == talkdude_core::ProviderKind::Anthropic { Some(60) } else { None };
        net::stream_chat(&self.client, &ep, model_name, "You name conversations.", &turns, max, &talkdude_core::GenOptions { think: false, ..Default::default() }, rx, |ev| match ev {
            talkdude_core::StreamEvent::Text(t) => text.push_str(&t),
            talkdude_core::StreamEvent::Error(_) => failed = true,
            _ => {}
        })
        .await;
        let title = talkdude_core::memory::clean_title(&text);
        if failed || title.is_empty() {
            return Err("No title.".into());
        }
        // The user may have renamed it meanwhile.
        self.with_store(|s| s.rename_conversation(conversation_id, &title))?;
        Ok(title)
    }

    pub fn stop(&self, conversation_id: &str) {
        if let Ok(r) = self.running.lock() {
            if let Some((_, tx)) = r.get(conversation_id) {
                let _ = tx.send(true);
            }
        }
    }

    pub fn conversation_delete(&self, id: &str) -> Result<(), String> {
        self.stop(id);
        self.with_store(|s| s.delete_conversation(id))
    }

    pub fn conversations_delete_all(&self) -> Result<(), String> {
        if let Ok(r) = self.running.lock() {
            for (_, tx) in r.values() {
                let _ = tx.send(true);
            }
        }
        self.with_store(|s| s.delete_all_conversations())
    }

    pub fn message_add(&self, mut m: Message) -> Result<Message, String> {
        m.text = m.text.chars().take(200_000).collect();
        if m.images.len() > 6 {
            return Err("Up to 6 pictures per message.".into());
        }
        self.with_store(|s| s.add_message(m))
    }

    /// Edits a sent message. The chat from there on is kept as a version
    /// ("‹ 1/2 ›") and a new version starts with the edited message; its answer
    /// is written next. Returns the new message.
    pub fn message_edit(&self, conversation_id: &str, message_id: &str, text: &str) -> Result<Message, String> {
        let text: String = text.trim().chars().take(200_000).collect();
        if text.is_empty() {
            return Err("Write something first.".into());
        }
        self.with_store_mut(|s| s.transaction(|s| s.edit_message(conversation_id, message_id, text)))
    }

    /// Shows another version of the chat after an edited message. Returns all messages.
    pub fn message_branch(&self, conversation_id: &str, message_id: &str, index: usize) -> Result<Vec<Message>, String> {
        self.with_store_mut(|s| s.transaction(|s| s.show_branch(conversation_id, message_id, index)))
    }

    /// Changes the text of an answer (the version being shown).
    pub fn message_set_text(&self, message_id: &str, text: &str) -> Result<Message, String> {
        let text: String = text.chars().take(200_000).collect();
        self.with_store(|s| {
            let mut m = s.message(message_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            m.text = text;
            if let Some(v) = m.variants.get_mut(m.variant) {
                v.text = m.text.clone();
            }
            s.update_answer(&m)?;
            Ok(m)
        })
    }

    /// Shows another version of an answer.
    pub fn message_variant(&self, message_id: &str, index: usize) -> Result<Message, String> {
        self.with_store(|s| {
            let mut m = s.message(message_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            if index < m.variants.len() {
                // Answers saved before versions kept their pictures: leave those where they are.
                let legacy = m.variants.iter().all(|v| v.images.is_empty());
                let pictures = m.images.clone();
                let mut cur = m.as_variant();
                if legacy {
                    cur.images.clear();
                }
                if let Some(slot) = m.variants.get_mut(m.variant) {
                    *slot = cur;
                }
                m.show_variant(index);
                if legacy {
                    m.images = pictures;
                }
                s.update_answer(&m)?;
            }
            Ok(m)
        })
    }

    /// Runs JavaScript from an answer in a sandbox (no files, network or app access).
    pub async fn run_code(&self, language: &str, code: String) -> Result<RunOutput, String> {
        let lang = language.to_ascii_lowercase();
        if !talkdude_core::markdown::runnable(&lang) {
            return Err("Only JavaScript can be run in talkdude 2.".into());
        }
        if code.len() > 100_000 {
            return Err("This code is too long to run.".into());
        }
        let r = self.host.run_js(code).await;
        Ok(RunOutput { output: r.output, error: r.error })
    }

    // === Attachments ===

    pub async fn extract(&self, name: String, data_b64: &str) -> Result<FileText, String> {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data_b64.as_bytes())
            .map_err(|_| "The file couldn't be read.".to_string())?;
        if bytes.len() > 40 * 1024 * 1024 {
            return Err(format!("{name} is too big (over 40 MB)."));
        }
        self.host.extract(name, bytes).await
    }

    /// Starts sending a big file to a Gemini provider (kept there 48 hours). Returns an upload id.
    pub async fn gemini_upload_start(&self, provider_id: &str, name: &str, mime: &str, size: u64) -> Result<String, String> {
        if size == 0 || size > MAX_GEMINI_FILE {
            return Err(format!("{name}: Gemini takes files up to 2 GB."));
        }
        let p = self.with_store(|s| s.provider(provider_id))?.ok_or("Provider not found.")?;
        if p.kind != talkdude_core::ProviderKind::Gemini {
            return Err("Big files can be sent to Gemini models only.".into());
        }
        let key = self.host.secret(&p.id).unwrap_or_default();
        if key.is_empty() {
            return Err(format!("{}: add an API key in Settings first.", p.name));
        }
        let url = net::upload_start(&self.client, &p.base_url, &key, name, mime, size).await?;
        let id = new_id();
        let up = Upload { url, provider: p.id.clone(), name: name.chars().take(200).collect(), mime: mime.to_string(), size, alive: watch::channel(()).0 };
        self.uploads.lock().map_err(err)?.insert(id.clone(), up);
        Ok(id)
    }

    /// Sends one piece (base64). The last piece returns the file, ready to attach.
    pub async fn gemini_upload_chunk(&self, upload_id: &str, offset: u64, data_b64: &str, last: bool) -> Result<Option<talkdude_core::Image>, String> {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data_b64.as_bytes())
            .map_err(|_| "The file couldn't be read.".to_string())?;
        let (url, provider, name, mime, size, mut alive) = {
            let ups = self.uploads.lock().map_err(err)?;
            let u = ups.get(upload_id).ok_or("This upload was stopped. Attach the file again.")?;
            (u.url.clone(), u.provider.clone(), u.name.clone(), u.mime.clone(), u.size, u.alive.subscribe())
        };
        let send = async {
            let Some(file) = net::upload_chunk(&self.client, &url, offset, bytes, last).await? else { return Ok(None) };
            let p = self.with_store(|s| s.provider(&provider))?.ok_or("Provider not found.")?;
            let key = self.host.secret(&p.id).unwrap_or_default();
            net::wait_for_file(&self.client, &p.base_url, &key, file).await.map(Some)
        };
        let result: Result<Option<serde_json::Value>, String> = tokio::select! {
            r = send => r,
            _ = alive.changed() => return Err("This upload was stopped.".into()),
        };
        if !matches!(result, Ok(None)) {
            self.gemini_upload_cancel(upload_id);
        }
        let Some(file) = result? else { return Ok(None) };
        let uri = file["uri"].as_str().unwrap_or("").to_string();
        if uri.is_empty() {
            return Err("Gemini didn't keep the file. Try again.".into());
        }
        Ok(Some(talkdude_core::Image {
            mime: file["mimeType"].as_str().filter(|m| !m.is_empty()).unwrap_or(&mime).to_string(),
            data: String::new(),
            name,
            // Gemini keeps files 48 hours; count a little less to be safe.
            file: Some(talkdude_core::RemoteFile { uri, provider, expires: now_ms() + 47 * 3600 * 1000, size }),
        }))
    }

    /// Forgets an upload; a piece on its way is cut off.
    pub fn gemini_upload_cancel(&self, upload_id: &str) {
        if let Ok(mut ups) = self.uploads.lock() {
            ups.remove(upload_id);
        }
    }

    // === Memory ===

    pub fn notes(&self) -> Result<Vec<Note>, String> {
        self.with_store(|s| s.notes())
    }

    pub fn note_add(&self, text: &str) -> Result<(), String> {
        self.with_store(|s| answer::add_note(s, text).map(|_| ()))
    }

    pub fn note_update(&self, id: &str, text: &str) -> Result<(), String> {
        let text = text.trim().to_string();
        self.with_store(|s| {
            if text.is_empty() {
                return s.delete_note(id);
            }
            let old = s.notes()?.into_iter().find(|n| n.id == id);
            let created = old.as_ref().map(|n| n.created).unwrap_or_else(now_ms);
            let uses = old.map(|n| n.uses).unwrap_or(0);
            s.put_note(&Note { id: id.to_string(), text: text.clone(), created, updated: now_ms(), uses })
        })
    }

    pub fn note_delete(&self, id: &str) -> Result<(), String> {
        self.with_store(|s| s.delete_note(id))
    }

    pub fn notes_clear(&self) -> Result<(), String> {
        self.with_store(|s| s.clear_notes())
    }

    // === Characters ===

    pub fn characters(&self) -> Result<Vec<Character>, String> {
        self.with_store(settings::all_characters)
    }

    pub fn character_save(&self, mut c: Character) -> Result<Character, String> {
        c.name = c.name.trim().chars().take(60).collect();
        if c.name.is_empty() {
            return Err("Give the character a name.".into());
        }
        if c.avatar.len() > 400_000 {
            return Err("The picture is too big.".into());
        }
        if c.id.trim().is_empty() {
            c.id = new_id();
        }
        c.built_in = c.id.starts_with("builtin-");
        c.customized = c.built_in;
        c.updated = now_ms();
        self.with_store(|s| s.put_character(&c))?;
        Ok(c)
    }

    /// Deletes the user's character, or resets an edited built-in.
    pub fn character_delete(&self, id: &str) -> Result<(), String> {
        self.with_store(|s| s.delete_character(id))
    }

    /// Adds a character from a Character Card file (JSON or PNG, base64).
    pub fn character_import(&self, name: &str, data_b64: &str, avatar: Option<String>) -> Result<Character, String> {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data_b64.as_bytes())
            .map_err(|_| "The file couldn't be read.".to_string())?;
        let mut c = cards::import_card(name, &bytes, avatar)?;
        if c.avatar.len() > 400_000 {
            c.avatar = "🙂".into();
        }
        c.id = new_id();
        c.updated = now_ms();
        self.with_store(|s| s.put_character(&c))?;
        Ok(c)
    }

    /// Saves a character as a Character Card V2 file.
    pub async fn character_export(&self, id: &str) -> Result<String, String> {
        let c = self
            .with_store(|s| Ok(settings::all_characters(s)?.into_iter().find(|c| c.id == id)))?
            .ok_or("Character not found.")?;
        let json = cards::export_card(&c);
        let name = format!("{}.card.json", cards::file_name(&c.name, "x").trim_end_matches(".x"));
        self.host.save_file(name, json.into_bytes(), "application/json".into()).await
    }

    // === Files: export, backup, restore ===

    /// Saves a picture or other file from a chat into Downloads.
    pub async fn save_file(&self, name: &str, data_b64: &str, mime: &str) -> Result<String, String> {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data_b64.as_bytes())
            .map_err(|_| "The file couldn't be saved.".to_string())?;
        if bytes.len() > 50 * 1024 * 1024 {
            return Err("This file is too big to save.".into());
        }
        let (stem, ext) = name.rsplit_once('.').unwrap_or((name, "bin"));
        let ext: String = ext.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect();
        let name = cards::file_name(stem, if ext.is_empty() { "bin" } else { &ext });
        let mime = if mime.contains('/') && mime.len() < 100 { mime } else { "application/octet-stream" };
        self.host.save_file(name, bytes, mime.to_string()).await
    }

    /// Saves a chat as a Markdown file.
    pub async fn export_chat(&self, conversation_id: &str) -> Result<String, String> {
        let (conv, msgs, name) = self.with_store(|s| {
            let conv = s.conversation(conversation_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            let name = match conv.character_id.as_deref() {
                Some(id) => settings::all_characters(s)?.into_iter().find(|c| c.id == id).map(|c| c.name),
                None => None,
            }
            .unwrap_or_else(|| "talkdude".into());
            Ok((conv.clone(), s.messages(conversation_id)?, name))
        })?;
        let md = cards::chat_markdown(&conv, &msgs, &name);
        self.host.save_file(cards::file_name(&conv.title, "md"), md.into_bytes(), "text/markdown".into()).await
    }

    /// Saves chats, memory, characters and settings (never API keys) to one file.
    pub async fn backup(&self) -> Result<String, String> {
        let b = self.with_store(backup::make_backup)?;
        let json = serde_json::to_vec(&b).map_err(err)?;
        self.host.save_file(format!("talkdude-backup-{}.json", backup::today()), json, "application/json".into()).await
    }

    /// Restores a talkdude 2 backup, or a talkdude 1 backup file.
    pub fn restore(&self, data: &str) -> Result<RestoreSummary, String> {
        let v: serde_json::Value = serde_json::from_str(data).map_err(|_| "This file is not a talkdude backup.".to_string())?;
        if v["app"] != "talkdude" {
            return Err("This file is not a talkdude backup.".into());
        }
        if v["version"].as_u64() == Some(1) || v["settings"].is_array() {
            let imported = self.with_store_mut(|s| s.transaction(|s| migrate::import(s, &v)))?;
            // talkdude 1 backups may carry keys; never replace a key that is already set.
            // The chats are already in; a key that can't be stored doesn't undo that.
            for (id, key) in &imported.keys {
                if !self.host.has_secret(id) {
                    let _ = self.host.set_secret(id, key);
                }
            }
            return Ok(RestoreSummary {
                conversations: imported.summary.conversations,
                notes: imported.summary.notes,
                characters: imported.summary.characters,
            });
        }
        let b: backup::Backup = serde_json::from_value(v).map_err(|_| "This backup is damaged.".to_string())?;
        self.with_store_mut(|s| s.transaction(|s| backup::restore(s, b)))
    }

    // === On-device models ===

    pub fn device_models(&self) -> Vec<DeviceModelInfo> {
        self.host
            .device_models()
            .into_iter()
            .map(|m| DeviceModelInfo {
                model: m.clone(),
                file: m.file().into(),
                vision_file: m.vision_file().map(String::from),
                downloaded: self.host.model_size(m.file()) == m.size,
                vision_downloaded: m.vision_file().map(|f| self.host.model_size(f) == m.vision_size).unwrap_or(false),
            })
            .collect()
    }

    pub fn stt_models(&self) -> Vec<stt::SttModelInfo> {
        stt::models_info(|f| self.host.model_size(f))
    }

    // === Moving over from talkdude 1.x ===

    pub fn import_v1(&self, data: serde_json::Value) -> Result<ImportSummary, String> {
        let imported = self.with_store_mut(|s| s.transaction(|s| migrate::import(s, &data)))?;
        for (id, key) in &imported.keys {
            self.host.set_secret(id, key)?;
        }
        self.with_store(|s| {
            let mut st = load_settings(s);
            st.imported_v1 = true;
            st.imported_v1_extras = true;
            st.imported_v1_tools = true;
            settings::save_settings(s, &st)
        })?;
        Ok(imported.summary)
    }

    /// Adds what a move before 2.0.5 left out, to chats that are still here.
    pub fn import_v1_extras(&self, data: serde_json::Value) -> Result<(), String> {
        if !self.settings()?.imported_v1_extras {
            self.with_store_mut(|s| s.transaction(|s| migrate::import_extras(s, &data)))?;
        } else {
            self.with_store_mut(|s| s.transaction(|s| migrate::import_tools(s, &data)))?;
        }
        self.with_store(|s| {
            let mut st = load_settings(s);
            st.imported_v1_extras = true;
            st.imported_v1_tools = true;
            settings::save_settings(s, &st)
        })
    }

    /// Keeps the Tools switched on in this chat.
    pub fn conversation_tools(&self, id: &str, tools: talkdude_core::ChatTools) -> Result<(), String> {
        let mut t = tools;
        if !["low", "medium", "high"].contains(&t.thinking_level.as_str()) {
            t.thinking_level = "high".into();
        }
        self.with_store(|s| s.set_tools(id, &t))
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::future::Future;
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};

    struct TestHost;
    impl Host for TestHost {
        fn secret(&self, id: &str) -> Option<String> { (!id.starts_with("nokey")).then(|| "test".into()) }
        fn set_secret(&self, _: &str, _: &str) -> Result<(), String> { Ok(()) }
        fn model_size(&self, _: &str) -> u64 { 0 }
        fn spawn(&self, _: impl Future<Output = ()> + Send + 'static) {}
        async fn save_file(&self, _: String, _: Vec<u8>, _: String) -> Result<String, String> { Err(String::new()) }
        async fn run_device(&self, _: host::DeviceJob, _: watch::Receiver<bool>, _: host::Emit) {}
        async fn run_js(&self, _: String) -> run::RunResult { unreachable!() }
        async fn extract(&self, _: String, _: Vec<u8>) -> Result<talkdude_core::FileText, String> { Err(String::new()) }
    }

    /// The first request starts the upload; after that the server never answers.
    fn silent_server() -> String {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let url = base.clone();
        std::thread::spawn(move || {
            let (mut first, _) = server.accept().unwrap();
            let _ = first.read(&mut [0; 4096]);
            let _ = write!(first, "HTTP/1.1 200 OK\r\nx-goog-upload-url: {url}/up\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
            drop(first);
            let silent = server.accept();
            std::thread::sleep(Duration::from_secs(30));
            drop(silent);
        });
        base
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stop_cuts_off_an_upload() {
        let app = std::sync::Arc::new(App::new(Store::open_in_memory().unwrap(), TestHost));
        let provider = Provider { id: "g".into(), kind: talkdude_core::ProviderKind::Gemini, name: "Gemini".into(), base_url: silent_server(), models: vec![], has_key: true };
        app.with_store(|s| s.save_provider(&provider)).unwrap();
        let id = app.gemini_upload_start("g", "a.mp4", "video/mp4", 100).await.unwrap();
        let (app2, id2) = (app.clone(), id.clone());
        let piece = tokio::spawn(async move { app2.gemini_upload_chunk(&id2, 0, "AAAA", false).await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!piece.is_finished());
        let t = Instant::now();
        app.gemini_upload_cancel(&id);
        assert!(piece.await.unwrap().is_err());
        assert!(t.elapsed() < Duration::from_secs(2));
    }
    /// A provider that retired its models: answers per (model in the request) or path.
    fn fake_provider(answer: impl Fn(&str, &str) -> (u16, String) + Send + 'static) -> String {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in server.incoming() {
                let mut s = s.unwrap();
                let mut req = Vec::new();
                let mut buf = [0u8; 65536];
                loop {
                    let n = s.read(&mut buf).unwrap_or(0);
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req).to_string();
                    let Some(end) = text.find("\r\n\r\n") else { continue };
                    let len = text.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                    if n == 0 || req.len() >= end + 4 + len {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&req).to_string();
                let path = text.split(' ').nth(1).unwrap_or("").to_string();
                let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
                let model = serde_json::from_str::<serde_json::Value>(body).ok().and_then(|j| j["model"].as_str().map(String::from)).unwrap_or_default();
                let (status, body) = answer(&path, &model);
                let kind = if body.starts_with("data:") { "text/event-stream" } else { "application/json" };
                let _ = write!(s, "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            }
        });
        base
    }

    fn says(text: &str) -> (u16, String) {
        (200, format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{text}\"}}}}]}}\n\n"))
    }

    async fn ask(providers: Vec<(&str, String, Vec<&str>)>) -> (std::sync::Arc<App<TestHost>>, Message, Vec<String>) {
        let app = std::sync::Arc::new(App::new(Store::open_in_memory().unwrap(), TestHost));
        let model = format!("{}::{}", providers[0].0, providers[0].2[0]);
        for (id, base, models) in providers {
            let p = Provider { id: id.into(), kind: talkdude_core::ProviderKind::Openai, name: id.into(), base_url: base, models: models.iter().map(|m| m.to_string()).collect(), has_key: true };
            app.with_store(|s| s.save_provider(&p)).unwrap();
        }
        let c = app.conversation_create("t".into(), model.clone(), None).unwrap();
        let (m, notices) = again(&app, &c.id, &model).await;
        (app, m, notices)
    }

    /// One more message in a chat.
    async fn again(app: &std::sync::Arc<App<TestHost>>, chat: &str, model: &str) -> (Message, Vec<String>) {
        let hi = Message { id: String::new(), conversation_id: chat.into(), role: Role::User, text: "hi".into(), thinking: String::new(), images: vec![], error: None, created: 0, files: vec![], sources: vec![], variants: vec![], variant: 0, branch: String::new(), branch_index: 0, branch_count: 0 };
        app.message_add(hi).unwrap();
        let notices = std::sync::Arc::new(Mutex::new(Vec::new()));
        let n = notices.clone();
        let sink: Sink = std::sync::Arc::new(move |ev| if let talkdude_core::StreamEvent::Notice(t) = ev { n.lock().unwrap().push(t) });
        let options = talkdude_core::AnswerOptions { model: model.into(), web: false, think: false, replace: None };
        let m = app.chat(chat.into(), options, None, sink).await.unwrap().unwrap();
        let notices = notices.lock().unwrap().clone();
        (m, notices)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_retired_model_is_replaced_for_good() {
        let base = fake_provider(|path, model| match (path, model) {
            ("/v1/models", _) => (200, r#"{"data":[{"id":"whisper-large-v3"},{"id":"openai/gpt-oss-120b"},{"id":"openai/gpt-oss-20b"}]}"#.into()),
            (_, "openai/gpt-oss-120b") => says("still here"),
            _ => (400, r#"{"error":{"message":"The model has been decommissioned","code":"model_decommissioned"}}"#.into()),
        });
        let (app, m, notices) = ask(vec![("groq", base, vec!["llama-3.3-70b-versatile", "qwen/qwen3-32b"])]).await;
        assert_eq!((m.text.as_str(), m.error), ("still here", None));
        assert_eq!(notices, ["llama-3.3-70b-versatile is no longer offered, so openai/gpt-oss-120b answered instead."]);
        assert_eq!(app.providers().unwrap()[0].models, ["openai/gpt-oss-120b", "openai/gpt-oss-20b"]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn another_provider_answers() {
        let dead = fake_provider(|_, _| (429, r#"{"error":{"message":"Rate limit exceeded: free-models-per-day."}}"#.into()));
        let broken = fake_provider(|_, _| (500, "<html>oops</html>".into()));
        let good = fake_provider(|_, _| says("hello"));
        let (_, m, _) = ask(vec![("a", dead, vec!["x:free", "y:free"]), ("b", broken, vec!["z"]), ("c", good, vec!["w"])]).await;
        assert_eq!((m.text.as_str(), m.error), ("hello", None));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn when_nobody_answers_the_first_reason_is_shown() {
        let a = fake_provider(|_, _| (401, "{}".into()));
        let b = fake_provider(|_, _| (402, r#"{"error":{"message":"Insufficient credits"}}"#.into()));
        let (_, m, _) = ask(vec![("a", a, vec!["x", "y"]), ("b", b, vec!["z"])]).await;
        let e = m.error.unwrap();
        assert!(e.starts_with("a: invalid API key") && e.contains("Also tried without luck: z.") && e.ends_with("need no key."), "{e}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_busy_model_gets_a_second_chance() {
        let n = std::sync::atomic::AtomicU32::new(0);
        let base = fake_provider(move |_, _| if n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 { (503, "{}".into()) } else { says("ok now") });
        let (_, m, _) = ask(vec![("a", base, vec!["only"])]).await;
        assert_eq!((m.text.as_str(), m.error), ("ok now", None));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn models_without_a_key_take_turns() {
        // Like OVHcloud: so many messages a minute for each model.
        let asked = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = asked.clone();
        let base = fake_provider(move |_, model| {
            let mut a = seen.lock().unwrap();
            a.push(model.to_string());
            if a.iter().filter(|m| *m == model).count() > 1 { (429, r#"{"message":"Too many requests"}"#.into()) } else { says(model) }
        });
        let (app, m, _) = ask(vec![("nokey", base, vec!["a", "b", "c", "d", "e"])]).await;
        assert_eq!(m.text, "a");
        for want in ["b", "c", "d", "e"] {
            let (m, notices) = again(&app, &m.conversation_id, "nokey::a").await;
            assert_eq!((m.text.as_str(), m.error), (want, None));
            assert!(notices.is_empty(), "changing between them is normal: {notices:?}");
        }
        // Each model that hit its limit was asked once more, then left alone.
        assert_eq!(*asked.lock().unwrap(), ["a", "a", "b", "b", "c", "c", "d", "d", "e"]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_model_that_now_wants_a_key_is_replaced() {
        let base = fake_provider(|path, model| match (path, model) {
            ("/v1/models", _) => (200, r#"{"data":[{"id":"new"}]}"#.into()),
            (_, "new") => says("hello"),
            _ => (401, r#"{"error":{"message":"Authentication required"}}"#.into()),
        });
        let (app, m, _) = ask(vec![("nokey", base, vec!["old"])]).await;
        assert_eq!((m.text.as_str(), m.error), ("hello", None));
        assert_eq!(app.providers().unwrap()[0].models, ["new"]);
    }
}
