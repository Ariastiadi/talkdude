//! Writing an answer: memory commands, web search, the system prompt, then the
//! model (a cloud provider or the on-device engine). Saves the reply itself.

use std::sync::{Arc, Mutex};

use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Manager, State};
use tokio::sync::watch;

use talkdude_core::characters::{self, Character, Persona};
use talkdude_core::device::{self, DeviceModel, Piece, ThinkSplitter, DEVICE_PROVIDER_ID};
use talkdude_core::memory::{self, Command, Note};
use talkdude_core::net::{self, Endpoint};
use talkdude_core::web::{self, Source};
use talkdude_core::{prompt, split_model_id, AnswerOptions, Message, Role, StreamEvent};

use super::store::{new_id, now_ms, Store};
use super::{err, load_settings, with_store, AppState};

/// What one answer needs from the database.
struct Context {
    messages: Vec<Message>,
    character: Option<Character>,
    persona: Persona,
    notes: Vec<Note>,
    learning: bool,
    custom_system: String,
}

fn load_context(s: &Store, conversation_id: &str, replace: Option<&str>) -> rusqlite::Result<Option<Context>> {
    let Some(conv) = s.conversation(conversation_id)? else { return Ok(None) };
    let settings = load_settings(s);
    let persona: Persona = s
        .setting("persona")?
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default();
    let character = match conv.character_id.as_deref() {
        Some(id) => super::all_characters(s)?.into_iter().find(|c| c.id == id),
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
        learning: settings.learning,
        custom_system: settings.system_prompt,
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

/// Model file on this device, when it is completely downloaded.
fn device_file(app: &AppHandle, file: &str, size: u64) -> Option<String> {
    let path = app.path().app_data_dir().ok()?.join("models").join(file);
    let len = std::fs::metadata(path).ok()?.len();
    (len == size).then(|| file.to_string())
}

pub fn is_phone() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
}

#[tauri::command]
pub async fn td_chat(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    options: AnswerOptions,
    now: Option<String>,
    on_event: Channel<StreamEvent>,
) -> Result<Option<Message>, String> {
    let send = |ev: StreamEvent| {
        let _ = on_event.send(ev);
    };
    let fail = |msg: String| -> Result<Option<Message>, String> {
        let _ = on_event.send(StreamEvent::Error(msg.clone()));
        let _ = on_event.send(StreamEvent::Done);
        Err(msg)
    };

    // Which model.
    let Some((provider_id, model_name)) = split_model_id(&options.model).map(|(a, b)| (a.to_string(), b.to_string())) else {
        return fail("Pick a model first.".into());
    };
    let device_model: Option<&'static DeviceModel> = if provider_id == DEVICE_PROVIDER_ID {
        match device::device_model(&model_name) {
            Some(m) => Some(m),
            None => return fail("This on-device model is not available.".into()),
        }
    } else {
        None
    };
    let provider = if device_model.is_none() {
        match with_store(&state, |s| s.provider(&provider_id))? {
            Some(p) => Some(p),
            None => return fail("This model's provider was removed. Pick another model.".into()),
        }
    } else {
        None
    };
    let key = provider.as_ref().map(|p| state.secrets.get(&p.id).unwrap_or_default()).unwrap_or_default();
    if let Some(p) = &provider {
        if key.is_empty() && super::needs_key(p) {
            return fail(format!("{}: add an API key in Settings first.", p.name));
        }
    }
    if let Some(m) = device_model {
        if device_file(&app, m.file(), m.size).is_none() {
            return fail(format!("{} isn't downloaded yet. Get it in Settings → On-device AI.", m.name));
        }
    }

    // Register so "Stop" can reach this answer.
    static RUN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let run_id = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (tx, cancel) = watch::channel(false);
    {
        let mut r = state.running.lock().map_err(err)?;
        if let Some((_, old)) = r.insert(conversation_id.clone(), (run_id, tx)) {
            let _ = old.send(true);
        }
    }
    let unregister = |state: &AppState| {
        if let Ok(mut r) = state.running.lock() {
            if r.get(&conversation_id).map(|(id, _)| *id == run_id).unwrap_or(false) {
                r.remove(&conversation_id);
            }
        }
    };

    let Some(ctx) = with_store(&state, |s| load_context(s, &conversation_id, options.replace.as_deref()))? else {
        unregister(&state);
        return fail("This chat was deleted.".into());
    };
    let is_character = ctx.character.is_some();
    let last_user = ctx.messages.iter().rposition(|m| m.role == Role::User);
    let user_text = last_user.map(|i| ctx.messages[i].text.clone()).unwrap_or_default();

    // 1. Memory commands ("save to memory: …", "lupakan …").
    let mut memory_hint: Option<String> = None;
    let command = memory::parse_command(&user_text, !is_character);
    let was_command = command.is_some();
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
                match with_store(&state, |s| add_note(s, &content))? {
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
                let removed = with_store(&state, |s| {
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
    let mut cancel_web = cancel.clone();
    let web_work = async {
        if !links.is_empty() {
            send(StreamEvent::Status("Reading the link…".into()));
            for url in &links {
                if let Some((title, text)) = net::page_text(&state.client, url, budget.page).await {
                    sources.push(Source { url: url.clone(), title: title.clone() });
                    web_blocks.push(format!("[{}] Opened link: {url}\n{text}", sources.len()));
                }
            }
        }
        if options.web && !user_text.trim().is_empty() {
            let q = web::query_from(&user_text);
            send(StreamEvent::Status("Searching the web…".into()));
            let hits = net::search(&state.client, &q).await;
            if !hits.is_empty() {
                let mut opened = 0;
                for h in hits.iter().take(6) {
                    if opened >= budget.open_pages {
                        break;
                    }
                    if sources.iter().any(|s| s.url == h.url) {
                        continue;
                    }
                    send(StreamEvent::Status(format!("Reading {}…", short(&h.title, 40))));
                    if let Some((_, text)) = net::page_text(&state.client, &h.url, budget.page).await {
                        sources.push(Source { url: h.url.clone(), title: h.title.clone() });
                        web_blocks.push(format!("[{}] {} — {}\n{text}", sources.len(), h.title, h.url));
                        opened += 1;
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
            } else {
                web_blocks.push(format!("[Web search for \"{q}\" found nothing or the search pages could not be reached.]"));
            }
        }
    };
    tokio::select! {
        _ = web_work => {},
        _ = cancel_web.wait_for(|c| *c) => {},
    }
    if *cancel.borrow() {
        unregister(&state);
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
        None => parts.push(if ctx.custom_system.trim().is_empty() {
            prompt::DEFAULT_SYSTEM.to_string()
        } else {
            ctx.custom_system.trim().to_string()
        }),
    }
    if let Some(p) = characters::persona_prompt(&ctx.persona) {
        parts.push(p);
    }
    if ctx.learning {
        let limit = if device_model.is_some() { 6 } else { 12 };
        let picked = memory::relevant(&ctx.notes, &user_text, limit, now_ms());
        let ids: Vec<String> = picked.iter().map(|n| n.id.clone()).collect();
        if let Some(p) = memory::notes_prompt(&picked) {
            parts.push(p);
            let _ = with_store(&state, |s| s.note_used(&ids));
        }
    }
    if let Some(h) = memory_hint {
        parts.push(h);
    }
    if !is_character {
        if let Some(now) = now.filter(|n| !n.trim().is_empty()) {
            parts.push(format!("Current date and time: {}.", now.trim()));
        }
    }
    if !web_blocks.is_empty() {
        parts.push(web_blocks.join("\n\n"));
        parts.push(web::WEB_RULES.into());
    }
    let system = parts.join("\n\n");
    let turns = prompt::turns_from(&ctx.messages, prompt::file_budget(device_model.is_some(), is_phone()));
    if turns.is_empty() {
        unregister(&state);
        return fail("There is nothing to answer yet.".into());
    }

    // 4. The model.
    let collected = Arc::new(Mutex::new((String::new(), String::new(), None::<String>)));
    {
        let c = collected.clone();
        let on_event = on_event.clone();
        let emit = move |ev: StreamEvent| {
            if let Ok(mut g) = c.lock() {
                match &ev {
                    StreamEvent::Text(t) => g.0.push_str(t),
                    StreamEvent::Thinking(t) => g.1.push_str(t),
                    StreamEvent::Error(e) => g.2 = Some(e.clone()),
                    _ => {}
                }
            }
            if !matches!(ev, StreamEvent::Done) {
                let _ = on_event.send(ev);
            }
        };
        match (device_model, &provider) {
            (Some(m), _) => {
                send(StreamEvent::Status(format!("Starting {}…", m.name)));
                run_device(&app, m, &system, &ctx.messages, &turns, options.think, cancel.clone(), emit).await;
            }
            (None, Some(p)) => {
                let ep = Endpoint { kind: p.kind, name: &p.name, base_url: &p.base_url, api_key: &key };
                net::stream_chat(&state.client, &ep, &model_name, &system, &turns, None, cancel.clone(), emit).await;
            }
            _ => {}
        }
    }
    let stopped = *cancel.borrow();
    unregister(&state);
    let (text, thinking, error) = {
        let g = collected.lock().map_err(err)?;
        g.clone()
    };
    send(StreamEvent::Done);
    if text.is_empty() && error.is_none() && stopped {
        return Ok(None);
    }
    if with_store(&state, |s| s.conversation(&conversation_id))?.is_none() {
        return Ok(None); // deleted while answering
    }
    let saved = match options.replace.as_deref() {
        Some(id) => {
            let Some(mut old) = with_store(&state, |s| s.message(id))? else { return Ok(None) };
            old.push_variant(talkdude_core::Variant { text, thinking, sources, error: error.clone() });
            with_store(&state, |s| s.update_answer(&old))?;
            old
        }
        None => {
            let m = Message {
                id: String::new(),
                conversation_id: conversation_id.clone(),
                role: Role::Model,
                text,
                thinking,
                images: vec![],
                error: error.clone(),
                created: 0,
                files: vec![],
                sources,
                variants: vec![],
                variant: 0,
            };
            with_store(&state, |s| s.add_message(m))?
        }
    };

    // 5. Learn durable facts about the user, in the background (normal chats only).
    if ctx.learning && !is_character && !was_command && error.is_none() && !stopped && memory::worth_learning(&user_text) {
        super::learn::queue(app.clone(), conversation_id, options.model.clone(), user_text);
    }
    Ok(Some(saved))
}

/// Runs the on-device engine with the chat, splitting <think> blocks.
pub async fn run_device(
    app: &AppHandle,
    m: &'static DeviceModel,
    system: &str,
    messages: &[Message],
    turns: &[talkdude_core::Turn],
    think: bool,
    mut cancel: watch::Receiver<bool>,
    emit: impl FnMut(StreamEvent) + Send + 'static,
) {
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
    let n_ctx = if is_phone() { m.ctx.min(4096) } else { m.ctx.min(8192) };
    let max_out: u32 = if is_phone() { 768 } else { 1024 };

    // Load (or switch) the model.
    let info = crate::llm::llm_info();
    let loaded = info["loaded"].as_str().map(String::from);
    let has_eyes = info["vision"].as_bool().unwrap_or(false);
    let want_eyes = eyes.is_some();
    if loaded.as_deref() != Some(m.file()) || has_eyes != want_eyes {
        push(StreamEvent::Status(format!("Loading {}… (first time can take a moment)", m.name)));
        match crate::llm::llm_load(app.clone(), m.file().to_string(), Some(n_ctx), eyes.clone()).await {
            Ok(seeing) => {
                if want_eyes && !seeing {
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
    let pairs: Vec<(bool, String)> = turns
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut text = t.text.clone();
            if text.trim().is_empty() && !t.images.is_empty() && t.role == Role::User {
                text = if i + 1 == turns.len() && want_eyes { "(Look at the picture.)".into() } else { "(The user shared a picture.)".into() };
            }
            (t.role == Role::User, text)
        })
        .collect();
    let msgs: Vec<crate::llm_core::ChatMessage> = device::fit_messages(system, &pairs, n_ctx, max_out)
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
