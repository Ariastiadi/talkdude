//! Writing an answer: memory commands, web search, the system prompt, then the
//! model (a cloud provider or the on-device engine). Saves the reply itself.

use futures_util::StreamExt;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tokio::sync::watch;

use talkdude_core::characters::{self, Character, Persona};
use talkdude_core::device::{self, DeviceModel, LocalMessage, DEVICE_PROVIDER_ID};
use talkdude_core::memory::{self, Command, Note};
use talkdude_core::net::{self, Endpoint};
use talkdude_core::web::{self, Source};
use talkdude_core::protocol::{gemini_searches, Refusal};
use talkdude_core::{prompt, split_model_id, AnswerOptions, GenOptions, Image, Message, Provider, ProviderKind, Role, StreamEvent, Turn};

use crate::host::{DeviceJob, Emit, Host};
use crate::settings::{all_characters, keyless, load_settings, needs_key, Settings};
use crate::store::{new_id, now_ms, Store};
use crate::App;

/// Where the events of one answer go (the screen's channel).
#[cfg(not(target_arch = "wasm32"))]
pub type Sink = Arc<dyn Fn(StreamEvent) + Send + Sync>;
#[cfg(target_arch = "wasm32")]
pub type Sink = std::rc::Rc<dyn Fn(StreamEvent)>;

/// What one answer needs from the database.
struct Context {
    messages: Vec<Message>,
    character: Option<Character>,
    persona: Persona,
    notes: Vec<Note>,
    settings: Settings,
    /// Facts pinned to this chat.
    pinned: Vec<String>,
    /// Tools of this chat.
    tools: Option<talkdude_core::ChatTools>,
}

fn load_context(s: &Store, conversation_id: &str, replace: Option<&str>) -> rusqlite::Result<Option<Context>> {
    let Some(conv) = s.conversation(conversation_id)? else { return Ok(None) };
    let settings = load_settings(s);
    let persona: Persona = s
        .setting("persona")?
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default();
    let character = match conv.character_id.as_deref() {
        Some(id) => all_characters(s)?.into_iter().find(|c| c.id == id),
        None => None,
    };
    Ok(Some(Context {
        messages: match replace {
            Some(id) => s.messages_before(conversation_id, id)?,
            None => s.messages(conversation_id)?,
        },
        character,
        persona,
        notes: s.notes()?,
        settings,
        pinned: conv.memories.iter().map(|m| m.text.clone()).collect(),
        tools: conv.tools.clone(),
    }))
}

pub fn add_note(s: &Store, text: &str) -> rusqlite::Result<Option<String>> {
    let text = text.trim();
    if text.chars().count() < 3 {
        return Ok(None);
    }
    let notes = s.notes()?;
    let now = now_ms();
    match memory::plan_add(&notes, text) {
        memory::AddPlan::Known(id) => {
            if let Some(n) = notes.iter().find(|n| n.id == id) {
                s.put_note(&Note { updated: now, ..n.clone() })?;
            }
        }
        memory::AddPlan::Replace(id) => {
            let created = notes.iter().find(|n| n.id == id).map(|n| n.created).unwrap_or(now);
            s.put_note(&Note { id, text: text.into(), created, updated: now, uses: 0 })?;
        }
        memory::AddPlan::New => s.put_note(&Note { id: new_id(), text: text.into(), created: now, updated: now, uses: 0 })?,
    }
    Ok(Some(text.to_string()))
}

pub fn short(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    } else {
        s.to_string()
    }
}

/// The chat for an on-device model: text turns cut to fit its context.
pub fn device_messages(system: &str, turns: &[Turn], n_ctx: u32, max_out: u32, sees_pictures: bool) -> Vec<LocalMessage> {
    let pairs: Vec<(bool, String)> = turns
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut text = t.text.clone();
            if text.trim().is_empty() && !t.images.is_empty() && t.role == Role::User {
                text = if i + 1 == turns.len() && sees_pictures { "(Look at the picture.)".into() } else { "(The user shared a picture.)".into() };
            }
            (t.role == Role::User, text)
        })
        .collect();
    device::fit_messages(system, &pairs, n_ctx, max_out)
}

/// A model to ask: its provider, name and key.
type Candidate = (Provider, String, String);
type Collected = Arc<Mutex<(String, String, Option<String>, Vec<Image>, Vec<Source>)>>;

/// Takes an answer off the "running" list when it ends, however it ends.
struct Running<'a> {
    list: &'a Mutex<std::collections::HashMap<String, (u64, watch::Sender<bool>)>>,
    conversation_id: String,
    run_id: u64,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        if let Ok(mut r) = self.list.lock() {
            if r.get(&self.conversation_id).map(|(id, _)| *id == self.run_id).unwrap_or(false) {
                r.remove(&self.conversation_id);
            }
        }
    }
}

fn add_sources(to: &mut Vec<Source>, more: &[Source]) {
    for s in more {
        if !to.iter().any(|t| t.url == s.url) {
            to.push(s.clone());
        }
    }
}

/// Keeps what the model writes and passes it on to the screen. With `held`,
/// errors wait there (another model may still answer).
fn collector(c: Collected, sink: Sink, held: Option<Arc<Mutex<Option<String>>>>) -> impl FnMut(StreamEvent) + crate::host::MaybeSend + 'static {
    move |ev: StreamEvent| {
        if let Ok(mut g) = c.lock() {
            match &ev {
                StreamEvent::Text(t) => g.0.push_str(t),
                StreamEvent::Thinking(t) => g.1.push_str(t),
                StreamEvent::Image(i) => g.3.push(i.clone()),
                StreamEvent::Sources(s) => add_sources(&mut g.4, s),
                StreamEvent::Error(e) => {
                    if let Some(h) = &held {
                        if let Ok(mut h) = h.lock() {
                            *h = Some(e.clone());
                        }
                        return;
                    }
                    g.2 = Some(e.clone())
                }
                _ => {}
            }
        }
        if !matches!(ev, StreamEvent::Done) {
            (sink)(ev);
        }
    }
}

impl<H: Host> App<H> {
    /// Models to try when this one gives no answer: the same provider's others, then other providers.
    fn backup_models(&self, p: &Provider, model: &str) -> VecDeque<Candidate> {
        let mut out = VecDeque::new();
        let key = self.host.secret(&p.id).unwrap_or_default();
        // Without a key every model has its own small limit: all of them take turns.
        for m in p.models.iter().filter(|m| m.as_str() != model).take(if keyless(p) { 8 } else { 3 }) {
            out.push_back((p.clone(), m.clone(), key.clone()));
        }
        if let Ok(all) = self.with_store(|s| s.providers()) {
            for o in all.into_iter().filter(|o| o.id != p.id) {
                let k = self.host.secret(&o.id).unwrap_or_default();
                if k.is_empty() && needs_key(&o) {
                    continue;
                }
                for m in o.models.iter().take(if keyless(&o) { 4 } else { 2 }) {
                    out.push_back((o.clone(), m.clone(), k.clone()));
                }
            }
        }
        // Those that hit their limit a moment ago come last.
        out.make_contiguous().sort_by_key(|(p, m, _)| self.is_resting(&p.id, m));
        out.truncate(10);
        out
    }

    fn is_resting(&self, provider: &str, model: &str) -> bool {
        let Ok(mut r) = self.resting.lock() else { return false };
        let now = now_ms();
        r.retain(|_, until| *until > now);
        r.keys().any(|(p, m)| p == provider && (m.is_empty() || m == model))
    }

    /// Leaves a model (or, with an empty name, the whole provider) alone for a while.
    fn rest(&self, provider: &str, model: &str, seconds: u64) {
        if let Ok(mut r) = self.resting.lock() {
            r.insert((provider.into(), model.into()), now_ms() + seconds.clamp(5, 900) as i64 * 1000);
        }
    }

    /// The on-device model that can stand in when no other AI answers.
    fn device_backup(&self) -> Option<&'static DeviceModel> {
        self.host.device_models().into_iter().filter(|m| self.device_file_ready(m.file(), m.size)).max_by_key(|m| (m.size < 1_500_000_000, m.size))
    }

    /// Model file on this device, when it is completely downloaded.
    pub fn device_file_ready(&self, file: &str, size: u64) -> bool {
        self.host.model_size(file) == size
    }

    /// Writes an answer to the chat and saves it. `options.replace` writes a new
    /// version of that answer instead of a new message.
    pub async fn chat(self: &Arc<Self>, conversation_id: String, options: AnswerOptions, now: Option<String>, sink: Sink) -> Result<Option<Message>, String> {
        // Whatever happens, the screen gets an error (if any) and "Done", so it never stays busy.
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let d = done.clone();
        let inner = sink.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let watched: Sink = Arc::new(move |ev: StreamEvent| {
            if matches!(ev, StreamEvent::Done) {
                d.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            (inner)(ev)
        });
        #[cfg(target_arch = "wasm32")]
        let watched: Sink = std::rc::Rc::new(move |ev: StreamEvent| {
            if matches!(ev, StreamEvent::Done) {
                d.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            (inner)(ev)
        });
        let result = self.chat_inner(conversation_id, options, now, watched).await;
        if !done.load(std::sync::atomic::Ordering::SeqCst) {
            if let Err(e) = &result {
                (sink)(StreamEvent::Error(e.clone()));
            }
            (sink)(StreamEvent::Done);
        }
        result
    }

    async fn chat_inner(self: &Arc<Self>, conversation_id: String, options: AnswerOptions, now: Option<String>, sink: Sink) -> Result<Option<Message>, String> {
        let send = |ev: StreamEvent| (sink)(ev);
        let fail = |msg: String| -> Result<Option<Message>, String> {
            (sink)(StreamEvent::Error(msg.clone()));
            (sink)(StreamEvent::Done);
            Err(msg)
        };

        // Which model.
        let Some((provider_id, model_name)) = split_model_id(&options.model).map(|(a, b)| (a.to_string(), b.to_string())) else {
            return fail("Pick a model first.".into());
        };
        let device_model: Option<&'static DeviceModel> = if provider_id == DEVICE_PROVIDER_ID {
            match self.host.device_models().into_iter().find(|m| m.key == model_name) {
                Some(m) => Some(m),
                None => return fail("This on-device model is not available here.".into()),
            }
        } else {
            None
        };
        let provider = if device_model.is_none() {
            match self.with_store(|s| s.provider(&provider_id))? {
                Some(p) => Some(p),
                None => return fail("This model's provider was removed. Pick another model.".into()),
            }
        } else {
            None
        };
        let key = provider.as_ref().map(|p| self.host.secret(&p.id).unwrap_or_default()).unwrap_or_default();
        if let Some(p) = &provider {
            if key.is_empty() && needs_key(p) {
                return fail(format!("{}: add an API key in Settings first.", p.name));
            }
        }
        if let Some(m) = device_model {
            if !self.device_file_ready(m.file(), m.size) {
                return fail(format!("{} isn't downloaded yet. Get it in Settings → On-device AI.", m.name));
            }
        }

        // Register so "Stop" can reach this answer.
        static RUN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let run_id = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (tx, cancel) = watch::channel(false);
        {
            let mut r = self.running.lock().map_err(|e| e.to_string())?;
            if let Some((_, old)) = r.insert(conversation_id.clone(), (run_id, tx)) {
                let _ = old.send(true);
            }
        }
        let running = Running { list: &self.running, conversation_id: conversation_id.clone(), run_id };
        let unregister = || {
            if let Ok(mut r) = self.running.lock() {
                if r.get(&conversation_id).map(|(id, _)| *id == run_id).unwrap_or(false) {
                    r.remove(&conversation_id);
                }
            }
        };

        let Some(ctx) = self.with_store(|s| load_context(s, &conversation_id, options.replace.as_deref()))? else {
            unregister();
            return fail("This chat was deleted.".into());
        };
        let is_character = ctx.character.is_some();
        let last_user = ctx.messages.iter().rposition(|m| m.role == Role::User);
        let user_text = last_user.map(|i| ctx.messages[i].text.clone()).unwrap_or_default();

        // 1. Memory commands ("save to memory: …", "lupakan …"). A new version of an
        // answer doesn't run the command again (it would forget a second note).
        let mut memory_hint: Option<String> = None;
        let was_command = memory::parse_command(&user_text, !is_character).is_some();
        let command = if options.replace.is_some() { None } else { memory::parse_command(&user_text, !is_character) };
        if let Some(cmd) = command {
            match cmd {
                Command::Save(content) => {
                    let content = if content.is_empty() {
                        // "save this to memory" on its own: the message before it.
                        last_user
                            .and_then(|i| ctx.messages[..i].iter().rev().find(|m| m.role == Role::User))
                            .map(|m| m.text.clone())
                            .unwrap_or_default()
                    } else {
                        content
                    };
                    match self.with_store(|s| add_note(s, &content))? {
                        Some(t) => {
                            send(StreamEvent::Memory(format!("Saved to memory: {}", short(&t, 70))));
                            memory_hint = Some(format!("[Memory update] The user asked you to remember this, and it is now saved: \"{t}\". Confirm briefly and naturally."));
                        }
                        None => {
                            memory_hint = Some("[Memory update] The user asked you to save something to memory, but it wasn't clear what. Ask what to remember.".into());
                        }
                    }
                }
                Command::Forget(query) => {
                    let removed = self.with_store(|s| {
                        let notes = s.notes()?;
                        match memory::best_match(&notes, &query) {
                            Some(id) => {
                                let text = notes.iter().find(|n| n.id == id).map(|n| n.text.clone());
                                s.delete_note(&id)?;
                                Ok(text)
                            }
                            None => Ok(None),
                        }
                    })?;
                    match removed {
                        Some(t) => {
                            send(StreamEvent::Memory(format!("Removed from memory: {}", short(&t, 70))));
                            memory_hint = Some(format!("[Memory update] Removed from memory as the user asked: \"{t}\". Confirm briefly."));
                        }
                        None => {
                            memory_hint = Some(format!("[Memory update] The user asked you to forget \"{query}\", but nothing like it was saved. Tell them."));
                        }
                    }
                }
            }
        }

        // 2. Web: open links in the message; search when asked.
        let budget = web::budget_for(device_model.is_some());
        let mut web_blocks: Vec<String> = Vec::new();
        let mut sources: Vec<Source> = Vec::new();
        let links = web::urls_in(&user_text, if device_model.is_some() { 1 } else { 3 });
        // Gemini searches Google itself (with its own sources); other models use the app's search.
        let gemini_search = options.web && provider.as_ref().map(|p| p.kind == ProviderKind::Gemini).unwrap_or(false) && gemini_searches(&model_name);
        let mut cancel_web = cancel.clone();
        let client = self.client.clone();
        let web_work = async {
            if !links.is_empty() {
                send(StreamEvent::Status("Reading the link…".into()));
                let mut pages = open_pages(&client, &links, links.len(), budget.page);
                while let Some((i, page)) = pages.next().await {
                    if let Some((title, text)) = page {
                        let url = &links[i];
                        sources.push(Source { url: url.clone(), title });
                        web_blocks.push(format!("[{}] Opened link: {url}\n{text}", sources.len()));
                    }
                }
            }
            if options.web && !gemini_search && !user_text.trim().is_empty() {
                web_blocks.extend(search_web(&client, &user_text, budget, &mut sources, &send).await);
            }
        };
        tokio::select! {
            _ = web_work => {},
            _ = cancel_web.wait_for(|c| *c) => {},
        }
        if *cancel.borrow() {
            unregister();
            send(StreamEvent::Done);
            return Ok(None);
        }
        if !sources.is_empty() {
            send(StreamEvent::Sources(sources.clone()));
        }

        // 3. System prompt.
        let mut parts: Vec<String> = Vec::new();
        match &ctx.character {
            Some(c) => parts.push(characters::character_prompt(c, &ctx.persona)),
            None => {
                parts.push(if ctx.settings.system_prompt.trim().is_empty() {
                    prompt::DEFAULT_SYSTEM.to_string()
                } else {
                    ctx.settings.system_prompt.trim().to_string()
                });
                let mine: Vec<String> = ctx.settings.instructions.iter().filter(|i| i.on && !i.text.trim().is_empty()).map(|i| format!("- {}", i.text.trim())).collect();
                if !mine.is_empty() {
                    parts.push(format!("Always follow these instructions from the user:\n{}", mine.join("\n")));
                }
            }
        }
        if let Some(p) = characters::persona_prompt(&ctx.persona) {
            parts.push(p);
        }
        if ctx.settings.learning {
            // On-device models keep the chat in memory between answers, but only while the
            // start of the prompt stays the same: they get the same notes all day.
            let picked = if device_model.is_some() {
                memory::relevant(&ctx.notes, "", 6, now_ms() / 86_400_000 * 86_400_000)
            } else {
                memory::relevant(&ctx.notes, &user_text, 12, now_ms())
            };
            let ids: Vec<String> = picked.iter().map(|n| n.id.clone()).collect();
            if let Some(p) = memory::notes_prompt(&picked) {
                parts.push(p);
                if device_model.is_none() {
                    let _ = self.with_store(|s| s.note_used(&ids));
                }
            }
        }
        if !ctx.pinned.is_empty() {
            parts.push(format!(
                "[Pinned memories: always keep these facts in mind]\n{}",
                ctx.pinned.iter().map(|m| format!("- {m}")).collect::<Vec<_>>().join("\n")
            ));
        }
        // No command matched, but the user asks to remember something: the AI tags the fact.
        let tag_rule = !is_character && memory_hint.is_none() && ctx.settings.learning && options.replace.is_none() && memory::asks_to_remember(&user_text);
        if let Some(h) = memory_hint {
            parts.push(h);
        }
        if tag_rule {
            parts.push(memory::REMEMBER_TAG_RULE.into());
        }
        if !is_character {
            if let Some(now) = now.filter(|n| !n.trim().is_empty()) {
                if device_model.is_some() {
                    // The date only, so the prompt stays the same from message to message.
                    parts.push(format!("Today's date: {}.", now.split(',').next().unwrap_or(&now).trim()));
                } else {
                    parts.push(format!("Current date and time: {}.", now.trim()));
                }
            }
        }
        let mut web_text = if web_blocks.is_empty() { String::new() } else { format!("{}\n\n{}", web_blocks.join("\n\n"), web::WEB_RULES) };
        if device_model.is_none() && !web_text.is_empty() {
            parts.push(std::mem::take(&mut web_text));
        }
        let system = parts.join("\n\n");
        let gemini_id = provider.as_ref().filter(|p| p.kind == ProviderKind::Gemini).map(|p| p.id.as_str());
        let messages = files_for(&ctx.messages, gemini_id, now_ms());
        let mut turns = prompt::turns_from(&messages, prompt::file_budget(device_model.is_some(), self.host.is_phone()));
        // On-device: right before the question, so the chat before it needn't be read again.
        if let Some(t) = turns.last_mut().filter(|t| t.role == Role::User && !web_text.is_empty()) {
            t.text = format!("{web_text}\n\n{}", t.text);
        }
        if turns.is_empty() {
            unregister();
            return fail("There is nothing to answer yet.".into());
        }

        // 4. The model (another one takes over when it hits its limit).
        let gen = GenOptions {
            think: options.think,
            thinking_level: ctx.tools.as_ref().map(|t| t.thinking_level.clone()).unwrap_or_else(|| ctx.settings.thinking_level.clone()),
            code_execution: ctx.tools.as_ref().map(|t| t.code_execution).unwrap_or(ctx.settings.code_execution),
            web_search: gemini_search,
            safety_off: ctx.settings.safety_off,
            plain: false,
        };
        let collected = Arc::new(Mutex::new((String::new(), String::new(), None::<String>, Vec::<Image>::new(), Vec::<Source>::new())));
        // The model that actually answered (another one may take over).
        let mut answered_by = options.model.clone();
        match (device_model, &provider) {
            (Some(m), _) => {
                send(StreamEvent::Status(format!("Starting {}…", m.name)));
                let job = DeviceJob { model: m, system: system.clone(), messages: messages.clone(), turns: turns.clone(), think: options.think };
                let emit: Emit = Box::new(collector(collected.clone(), sink.clone(), None));
                self.host.run_device(job, cancel.clone(), emit).await;
            }
            (None, Some(p)) => {
                let mut queue = if ctx.settings.fallback { self.backup_models(p, &model_name) } else { VecDeque::new() };
                let mut current: Candidate = (p.clone(), model_name.clone(), key.clone());
                let mut system = system.clone();
                let mut gen = gen.clone();
                // Providers whose list of models was read again in this answer.
                let mut refreshed: Vec<String> = Vec::new();
                let mut tried: Vec<String> = Vec::new();
                let mut first_error: Option<String> = None;
                let mut waited = false;
                loop {
                    let held = Arc::new(Mutex::new(None::<String>));
                    let (cp, cm, ck) = &current;
                    let ep = Endpoint { kind: cp.kind, name: &cp.name, base_url: &cp.base_url, api_key: ck };
                    // It hit its limit a moment ago and another one is free: no need to ask.
                    let skip = self.is_resting(&cp.id, cm) && queue.iter().any(|q| !self.is_resting(&q.0.id, &q.1));
                    let out = if skip {
                        net::Outcome { refused: Some(Refusal::Limit { account: false }), ..Default::default() }
                    } else {
                        let emit = collector(collected.clone(), sink.clone(), Some(held.clone()));
                        net::stream_chat(&self.client, &ep, cm, &system, &turns, None, &gen, cancel.clone(), emit).await
                    };
                    let error = held.lock().ok().and_then(|mut h| h.take());
                    if *cancel.borrow() {
                        break;
                    }
                    let Some(why) = out.failed() else {
                        // An answer (perhaps cut off, with an error at its end).
                        if let Some(e) = error {
                            if let Ok(mut g) = collected.lock() {
                                g.2 = Some(e.clone());
                            }
                            send(StreamEvent::Error(e));
                        }
                        break;
                    };
                    if let Ok(mut g) = collected.lock() {
                        // Nothing of the failed attempt stays (it may have been thinking already).
                        g.1.clear();
                        g.2 = None;
                    }
                    let no_key = ck.is_empty() && keyless(cp);
                    // Without a key there is no wrong key: this model just isn't free any more.
                    let (why, error) = match why {
                        Refusal::Key if no_key => (Refusal::Gone, Some(format!("{}: {cm} is no longer free without a key.", cp.name))),
                        w => (w, error),
                    };
                    let reason = error.clone().unwrap_or_default();
                    first_error = first_error.or(error);
                    let (pid, failed) = (cp.id.clone(), cm.clone());
                    // Google's own search has a separate, small quota: the app searches instead.
                    let own_search = gen.web_search && matches!(why, Refusal::Limit { .. } | Refusal::Other);
                    if !own_search {
                        if let Refusal::Limit { account } = why {
                            if !skip {
                                let wait = out.retry_after.unwrap_or(if account { 300 } else { 60 });
                                self.rest(&pid, if account { "" } else { &failed }, wait);
                            }
                        }
                        tried.push(failed.clone());
                        if why == Refusal::Gone && !refreshed.contains(&pid) {
                            // Retired: take the models the provider has now.
                            refreshed.push(pid.clone());
                            if let Some(now) = self.provider_refresh(&pid).await {
                                queue.retain(|q| q.0.id != pid);
                                if ctx.settings.fallback || !now.contains(&failed) {
                                    let fresh = now.into_iter().filter(|m| !tried.contains(m)).take(3);
                                    for m in fresh.collect::<Vec<_>>().into_iter().rev() {
                                        queue.push_front((current.0.clone(), m, current.2.clone()));
                                    }
                                }
                            }
                        }
                        if matches!(why, Refusal::Key | Refusal::Unreachable | Refusal::Limit { account: true }) {
                            queue.retain(|q| q.0.id != pid);
                        }
                    }
                    let next = if own_search { Some(current.clone()) } else { queue.pop_front() };
                    let Some(n) = next else {
                        // Nobody else to ask. A busy model often answers a moment later.
                        if !waited && matches!(why, Refusal::Busy | Refusal::Limit { account: false }) && out.retry_after.unwrap_or(0) <= 20 {
                            waited = true;
                            send(StreamEvent::Status(format!("{failed} is busy, trying again…")));
                            let mut stop = cancel.clone();
                            tokio::select! {
                                _ = net::sleep(std::time::Duration::from_secs(out.retry_after.unwrap_or(4).max(2))) => {},
                                _ = stop.wait_for(|c| *c) => break,
                            }
                            continue;
                        }
                        if let Some(m) = self.device_backup().filter(|_| ctx.settings.fallback) {
                            send(StreamEvent::Notice(format!("{} didn't answer, so {} on this device did.", tried[0], m.name)));
                            send(StreamEvent::Status(format!("Starting {}…", m.name)));
                            answered_by = talkdude_core::make_model_id(DEVICE_PROVIDER_ID, m.key);
                            let messages = files_for(&ctx.messages, None, now_ms());
                            let turns = prompt::turns_from(&messages, prompt::file_budget(true, self.host.is_phone()));
                            let job = DeviceJob { model: m, system: system.clone(), messages, turns, think: false };
                            let emit: Emit = Box::new(collector(collected.clone(), sink.clone(), None));
                            self.host.run_device(job, cancel.clone(), emit).await;
                            break;
                        }
                        let mut e = first_error.take().unwrap_or_else(|| "There was no answer. Try again.".into());
                        if tried.len() > 1 {
                            e = format!("{e}\n\nAlso tried without luck: {}.", tried[1..].join(", "));
                        }
                        let has_keyless = self.with_store(|s| s.providers()).map(|all| all.iter().any(keyless)).unwrap_or(true);
                        if !has_keyless && matches!(why, Refusal::Key | Refusal::Limit { .. } | Refusal::Gone) {
                            e += "\n\nSettings → AI providers also has free ones that need no key.";
                        }
                        if let Ok(mut g) = collected.lock() {
                            g.2 = Some(e.clone());
                        }
                        send(StreamEvent::Error(e));
                        break;
                    };
                    // Taking turns is how the ones without a key work: nothing to report.
                    let turn = no_key && n.0.id == pid && matches!(why, Refusal::Limit { .. });
                    if !own_search && !turn {
                        send(StreamEvent::Notice(match why {
                            Refusal::Limit { .. } => format!("{failed} hit its limit, so {} answered instead.", n.1),
                            Refusal::Gone => format!("{failed} is no longer offered, so {} answered instead.", n.1),
                            // Something the user can fix: say what.
                            Refusal::Key => format!("{reason} Meanwhile {} answered.", n.1),
                            _ => format!("{failed} didn't answer, so {} did.", n.1),
                        }));
                    }
                    // Google search was Gemini's job; another kind of model gets the app's search.
                    let can_search = !own_search && n.0.kind == ProviderKind::Gemini && gemini_searches(&n.1);
                    if gen.web_search && !can_search {
                        gen.web_search = false;
                        let mut found = sources.clone();
                        let mut blocks = Vec::new();
                        let mut stop = cancel.clone();
                        tokio::select! {
                            b = search_web(&self.client, &user_text, budget, &mut found, &send) => blocks = b,
                            _ = stop.wait_for(|c| *c) => {},
                        }
                        if *cancel.borrow() {
                            break;
                        }
                        if !blocks.is_empty() {
                            system = format!("{system}\n\n{}\n\n{}", blocks.join("\n\n"), web::WEB_RULES);
                        }
                        if found.len() > sources.len() {
                            send(StreamEvent::Sources(found.clone()));
                            sources = found;
                        }
                    }
                    answered_by = talkdude_core::make_model_id(&n.0.id, &n.1);
                    current = n;
                }
            }
            _ => {}
        }
        let stopped = *cancel.borrow();
        unregister();
        drop(running);
        let (mut text, thinking, error, images, found) = {
            let g = collected.lock().map_err(|e| e.to_string())?;
            g.clone()
        };
        add_sources(&mut sources, &found);
        // "[[remember: …]]" from the AI: saved to memory, not shown.
        let (clean, facts) = memory::take_remember_tags(&text);
        let mut remembered = false;
        if !facts.is_empty() {
            text = clean;
            if tag_rule {
                for f in facts.iter().take(2) {
                    if let Some(t) = self.with_store(|s| add_note(s, f))? {
                        send(StreamEvent::Memory(format!("Saved to memory: {}", short(&t, 70))));
                        remembered = true;
                    }
                }
            }
        }
        send(StreamEvent::Done);
        if text.is_empty() && images.is_empty() && error.is_none() && stopped {
            return Ok(None);
        }
        if self.with_store(|s| s.conversation(&conversation_id))?.is_none() {
            return Ok(None); // deleted while answering
        }
        let saved = match options.replace.as_deref() {
            Some(id) => {
                let Some(mut old) = self.with_store(|s| s.message(id))? else { return Ok(None) };
                old.push_variant(talkdude_core::Variant { text, thinking, sources, error: error.clone(), images });
                self.with_store(|s| s.update_answer(&old))?;
                old
            }
            None => {
                let m = Message {
                    id: String::new(),
                    conversation_id: conversation_id.clone(),
                    role: Role::Model,
                    text,
                    thinking,
                    images,
                    error: error.clone(),
                    created: 0,
                    files: vec![],
                    sources,
                    variants: vec![],
                    variant: 0,
                    branch: String::new(),
                    branch_index: 0,
                    branch_count: 0,
                };
                self.with_store(|s| s.add_message(m))?
            }
        };

        // 5. Learn durable facts about the user, in the background (normal chats only).
        // Free plans give few messages (OpenRouter 50 a day): only clearly personal ones are worth one more.
        let (by, by_model) = split_model_id(&answered_by).unwrap_or_default();
        let few = talkdude_core::models::is_free_id(by_model) || self.with_store(|s| s.provider(by)).ok().flatten().is_some_and(|p| keyless(&p));
        let scarce = few && !memory::is_personal(&user_text);
        if ctx.settings.learning && !is_character && !was_command && !remembered && error.is_none() && !stopped && !scarce && memory::worth_learning(&user_text) {
            self.learn(conversation_id, answered_by, user_text);
        }
        Ok(Some(saved))
    }
}

/// Files as the answering AI can take them. Gemini gets sound, video and PDF
/// files themselves (not the PDF's text again); a file Gemini no longer keeps,
/// or one another AI can't open, becomes a short note in the message instead.
pub fn files_for(messages: &[Message], gemini_provider: Option<&str>, now: i64) -> Vec<Message> {
    messages
        .iter()
        .map(|m| {
            let mut m = m.clone();
            let mut notes: Vec<String> = Vec::new();
            let label = |i: &Image| if i.name.is_empty() { i.mime.clone() } else { i.name.clone() };
            m.images.retain(|i| {
                let picture = i.mime.starts_with("image/") && i.file.is_none();
                if picture {
                    return true;
                }
                match (gemini_provider, &i.file) {
                    (Some(_), None) => true,
                    (Some(g), Some(f)) if f.provider == g && f.expires > now + 60_000 => true,
                    (Some(_), Some(_)) => {
                        notes.push(format!("[{} was shared here, but Gemini no longer keeps it (uploaded files last 48 hours) or it was sent with another key. Ask for it again if it matters.]", label(i)));
                        false
                    }
                    (None, _) => {
                        // A PDF has its text below; sound and video can't be read by this AI.
                        if !m.files.iter().any(|f| f.native && f.name == i.name) {
                            notes.push(format!("[The user shared {}, which only Gemini models can open.]", label(i)));
                        }
                        false
                    }
                }
            });
            // Gemini reads the PDF itself: its text would only repeat it.
            let kept: Vec<String> = m.images.iter().filter(|i| i.mime == "application/pdf").map(|i| i.name.clone()).collect();
            m.files.retain(|f| !(f.native && kept.contains(&f.name)));
            if !notes.is_empty() {
                m.text = if m.text.trim().is_empty() { notes.join("\n") } else { format!("{}\n\n{}", m.text, notes.join("\n")) };
            }
            m
        })
        .collect()
}

/// Reads web pages, `at_once` at a time, and gives them back in the order asked for.
fn open_pages<'a>(client: &'a reqwest::Client, urls: &'a [String], at_once: usize, max_chars: usize) -> impl futures_util::Stream<Item = (usize, Option<(String, String)>)> + Unpin + 'a {
    Box::pin(
        futures_util::stream::iter(urls.iter().enumerate())
            .map(move |(i, url)| async move { (i, net::page_text(client, url, max_chars).await) })
            .buffered(at_once.max(1)),
    )
}

/// The app's own web search: opens the best pages and lists the rest.
async fn search_web(
    client: &reqwest::Client,
    user_text: &str,
    budget: web::Budget,
    sources: &mut Vec<Source>,
    send: &impl Fn(StreamEvent),
) -> Vec<String> {
    let mut web_blocks = Vec::new();
    let q = web::query_from(user_text);
    send(StreamEvent::Status("Searching the web…".into()));
    let hits = net::search(client, &q).await;
    if hits.is_empty() {
        web_blocks.push(format!("[Web search for \"{q}\" found nothing or the search pages could not be reached.]"));
        return web_blocks;
    }
    let best: Vec<&web::Hit> = hits.iter().filter(|h| !sources.iter().any(|s| s.url == h.url)).take(6).collect();
    let urls: Vec<String> = best.iter().map(|h| h.url.clone()).collect();
    if budget.open_pages > 0 && !best.is_empty() {
        send(StreamEvent::Status(format!("Reading {}…", short(&best[0].title, 40))));
        let mut opened = 0;
        let mut pages = open_pages(client, &urls, budget.open_pages, budget.page);
        while let Some((i, page)) = pages.next().await {
            if let Some((_, text)) = page {
                let h = best[i];
                sources.push(Source { url: h.url.clone(), title: h.title.clone() });
                web_blocks.push(format!("[{}] {} — {}\n{text}", sources.len(), h.title, h.url));
                opened += 1;
                if opened >= budget.open_pages {
                    break;
                }
            }
        }
    }
    // Snippets of the rest, numbered after the opened pages.
    let rest: Vec<web::Hit> = hits.into_iter().filter(|h| !sources.iter().any(|s| s.url == h.url)).take(5).collect();
    if !rest.is_empty() {
        let start = sources.len();
        for h in &rest {
            sources.push(Source { url: h.url.clone(), title: h.title.clone() });
        }
        let mut block = web::results_block(&q, &rest, budget.results);
        // Renumber "1." → "[start+1]".
        for (i, _) in rest.iter().enumerate() {
            block = block.replacen(&format!("\n{}. ", i + 1), &format!("\n[{}] ", start + i + 1), 1);
        }
        web_blocks.push(block);
    }
    web_blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use talkdude_core::{FileText, RemoteFile};

    fn msg(images: Vec<Image>, files: Vec<FileText>) -> Message {
        Message {
            id: "m".into(),
            conversation_id: "c".into(),
            role: Role::User,
            text: "look".into(),
            thinking: String::new(),
            images,
            error: None,
            created: 1,
            files,
            sources: vec![],
            variants: vec![],
            variant: 0,
            branch: String::new(),
            branch_index: 0,
            branch_count: 0,
        }
    }

    #[test]
    fn files_go_where_they_can_be_read() {
        let pic = Image { mime: "image/jpeg".into(), data: "AA".into(), ..Default::default() };
        let pdf = Image { mime: "application/pdf".into(), data: "BB".into(), name: "a.pdf".into(), file: None };
        let pdf_text = FileText { name: "a.pdf".into(), text: "report".into(), truncated: false, native: true };
        let video = Image {
            mime: "video/mp4".into(),
            data: String::new(),
            name: "v.mp4".into(),
            file: Some(RemoteFile { uri: "https://g/files/1".into(), provider: "gemini".into(), expires: 10_000_000, size: 9 }),
        };
        let m = msg(vec![pic.clone(), pdf.clone(), video.clone()], vec![pdf_text.clone()]);

        // Gemini: everything as files, the PDF text not repeated.
        let g = files_for(&[m.clone()], Some("gemini"), 1_000);
        assert_eq!(g[0].images.len(), 3);
        assert!(g[0].files.is_empty());
        assert_eq!(g[0].text, "look");

        // Expired or another key: a note instead.
        let late = files_for(&[m.clone()], Some("gemini"), 20_000_000);
        assert_eq!(late[0].images.len(), 2);
        assert!(late[0].text.contains("v.mp4") && late[0].text.contains("48 hours"));

        // Another AI: the picture, the PDF's text, and a note about the video.
        let o = files_for(&[m], None, 1_000);
        assert_eq!(o[0].images, vec![pic]);
        assert_eq!(o[0].files, vec![pdf_text]);
        assert!(o[0].text.contains("only Gemini") && o[0].text.contains("v.mp4") && !o[0].text.contains("a.pdf"));
    }
}
