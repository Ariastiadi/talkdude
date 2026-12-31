//! llama.cpp prompt formatting and token generation (no Tauri types, so it can be tested alone).

use std::num::NonZeroU32;
use std::sync::atomic::AtomicU64;

use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::context::session::{LlamaStateSeqFlags, SeqState};
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::token::LlamaToken;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::{LlamaChatMessage, LlamaModel};
use llama_cpp_2::mtmd::{mtmd_default_marker, MtmdBitmap, MtmdContext, MtmdInputText};
use llama_cpp_2::sampling::LlamaSampler;
use serde::Deserialize;
use talkdude_core::device::turns_to_drop;

/// Bumped by "Stop". A generation started with an older value stops at the next token.
pub static STOP_EPOCH: AtomicU64 = AtomicU64::new(0);

#[derive(Deserialize, Clone)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct GenParams {
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub top_k: Option<i32>,
    pub repeat_penalty: Option<f32>,
    /// For "thinking" models (Qwen 3.5): answer directly, without thinking first.
    pub no_think: Option<bool>,
    /// A job next to the chat (learning a fact): the chat's memory comes back afterwards.
    #[serde(default)]
    pub aside: bool,
}

/// Tokens of the prompt decoded by the engine so far (for tests and timing).
pub static PROMPT_TOKENS: AtomicU64 = AtomicU64::new(0);

/// The engine's working memory for a chat, kept between answers: the next
/// answer only reads what is new instead of the whole chat again.
pub struct Session {
    /// Borrows `Loaded::model` (boxed, so it never moves); dropped before it.
    ctx: LlamaContext<'static>,
    /// Tokens whose state is in the context.
    tokens: Vec<LlamaToken>,
    /// Models with a recurrent part (Qwen 3.5) can't forget the end of the chat,
    /// so their state is copied right before each answer, with its tokens.
    snapshot: Option<(Vec<LlamaToken>, SeqState)>,
}

pub struct Loaded {
    /// Declared first so it is dropped before the model it uses.
    pub session: Option<Session>,
    pub model: Box<LlamaModel>,
    pub n_ctx: u32,
    pub n_threads: i32,
    /// Vision projector ("eyes"), when the model has one loaded.
    pub mtmd: Option<MtmdContext>,
    /// Force the copy-before-answer way of keeping the chat (tests).
    pub force_snapshots: bool,
}

fn common_prefix(a: &[LlamaToken], b: &[LlamaToken]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

/// Picture budget per image (tokens): small enough for phones.
pub fn image_tokens(n_ctx: u32) -> i32 {
    if n_ctx <= 4096 { 256 } else { 512 }
}

pub fn build_prompt(model: &LlamaModel, messages: &[ChatMessage]) -> Result<String, String> {
    let chat: Vec<LlamaChatMessage> = messages
        .iter()
        .map(|m| LlamaChatMessage::new(m.role.clone(), m.content.replace('\0', "")))
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    if let Ok(tmpl) = model.chat_template(None) {
        if let Ok(p) = model.apply_chat_template(&tmpl, &chat, true) {
            return Ok(p);
        }
    }
    // Fallback: ChatML, understood by most instruction-tuned models.
    let mut p = String::new();
    for m in messages {
        p.push_str(&format!("<|im_start|>{}\n{}<|im_end|>\n", m.role, m.content.replace('\0', "")));
    }
    p.push_str("<|im_start|>assistant\n");
    Ok(p)
}

/// Writes an answer. A job next to the chat (`params.aside`) puts the engine's memory of
/// the chat back afterwards, so the next answer doesn't have to read it all again.
pub fn generate(
    backend: &LlamaBackend,
    l: &mut Loaded,
    messages: &[ChatMessage],
    params: &GenParams,
    images: &[Vec<u8>],
    cancelled: &dyn Fn() -> bool,
    on_token: &mut dyn FnMut(String),
) -> Result<(), String> {
    let saved = l.session.as_mut().filter(|s| params.aside && !s.tokens.is_empty()).and_then(|s| {
        let state = s.ctx.state_seq_get(0, LlamaStateSeqFlags::default()).ok()?;
        Some((s.tokens.clone(), state, s.snapshot.take()))
    });
    let result = answer(backend, l, messages, params, images, cancelled, on_token);
    if let (Some(s), Some((tokens, state, snapshot))) = (l.session.as_mut(), saved) {
        s.ctx.clear_kv_cache();
        s.tokens.clear();
        s.snapshot = None;
        if s.ctx.state_seq_set(&state, 0).is_ok() {
            s.tokens = tokens;
            s.snapshot = snapshot;
        }
    }
    result
}

fn answer(
    backend: &LlamaBackend,
    l: &mut Loaded,
    messages: &[ChatMessage],
    params: &GenParams,
    images: &[Vec<u8>],
    cancelled: &dyn Fn() -> bool,
    on_token: &mut dyn FnMut(String),
) -> Result<(), String> {
    if cancelled() {
        return Ok(());
    }
    let model: &LlamaModel = &l.model;
    let vocab = model.vocab();
    let max_tokens = params.max_tokens.unwrap_or(768).clamp(16, 4096);
    let n_ctx = l.n_ctx.max(512);

    // Fit the prompt: drop the oldest turns first (keeping the system prompt), then
    // shorten the last message (keeping its end, where the question usually is), then
    // shorten the system prompt (keeping its start). Never cut the template itself.
    let mut msgs: Vec<ChatMessage> = messages.to_vec();
    let images: &[Vec<u8>] = if l.mtmd.is_some() { images } else { &[] };
    // Pictures go where the markers are, at the start of the newest user message.
    let marker_prefix = if images.is_empty() { String::new() } else { format!("{}\n", mtmd_default_marker().repeat(images.len())) };
    if !images.is_empty() {
        if let Some(last) = msgs.iter_mut().rev().find(|m| m.role == "user") {
            last.content = format!("{marker_prefix}{}", last.content);
        }
    }
    let image_budget = images.len() as u32 * (image_tokens(n_ctx) as u32 + 16);
    let budget = (n_ctx - max_tokens.min(n_ctx / 2)).saturating_sub(image_budget).max(256);
    let no_think = params.no_think.unwrap_or(false);
    // Qwen-style models skip their thinking when the answer starts with an empty think block.
    // It is kept apart from the prompt, so the chat before it stays the same from answer to answer.
    let suffix_for = |p: &str| -> Vec<LlamaToken> {
        if no_think && p.ends_with("<|im_start|>assistant\n") {
            vocab.tokenize(b"<think>\n\n</think>\n\n", false, true)
        } else {
            vec![]
        }
    };
    let mut rounds = 0;
    let mut final_prompt: Option<String> = None;
    let mut suffix: Vec<LlamaToken>;
    let tokens = loop {
        let prompt = build_prompt(model, &msgs)?;
        let toks = vocab.tokenize(prompt.as_bytes(), false, true);
        suffix = suffix_for(&prompt);
        let total = (toks.len() + suffix.len()) as u32;
        if total <= budget || rounds > 400 {
            if total <= budget {
                final_prompt = Some(prompt);
                break toks;
            }
            // Last resort: keep the end.
            let keep = budget as usize;
            suffix.clear();
            break toks[toks.len().saturating_sub(keep)..].to_vec();
        }
        rounds += 1;
        let has_system = msgs.first().map(|m| m.role == "system").unwrap_or(false);
        let first_turn = if has_system { 1 } else { 0 };
        if msgs.len() > first_turn + 1 {
            // Oldest turns first, in the same blocks as the app (see `turns_to_drop`).
            let costs: Vec<usize> = msgs[first_turn..].iter().map(|m| vocab.tokenize(m.content.as_bytes(), false, true).len() + 5).collect();
            let rest = (total as usize).saturating_sub(costs.iter().sum());
            let mut drop = turns_to_drop(rest, &costs, budget as usize).max(1);
            while drop + 1 < costs.len() && msgs[first_turn + drop].role != "user" {
                drop += 1;
            }
            msgs.drain(first_turn..first_turn + drop);
            continue;
        }
        let last = msgs.len() - 1;
        let last_len = msgs[last].content.chars().count();
        let sys_len = if has_system { msgs[0].content.chars().count() } else { 0 };
        if last_len > 400 && (last_len >= sys_len || sys_len <= 400) {
            // Keep the picture markers at the front and the end of the text (the question).
            let body: String = msgs[last].content.strip_prefix(marker_prefix.as_str()).unwrap_or(&msgs[last].content).to_string();
            let body_len = body.chars().count();
            let keep = body_len * 7 / 10;
            let tail: String = body.chars().skip(body_len - keep).collect();
            msgs[last].content = if msgs[last].content.starts_with(marker_prefix.as_str()) { format!("{marker_prefix}{tail}") } else { tail };
        } else if has_system && sys_len > 400 {
            let keep = sys_len * 7 / 10;
            msgs[0].content = msgs[0].content.chars().take(keep).collect();
        } else {
            let keep = budget as usize;
            break toks[toks.len().saturating_sub(keep)..].to_vec();
        }
    };

    // The engine's memory for this model: made once, kept between answers.
    if l.session.is_none() {
        let ctx_params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(n_ctx))
            .with_n_batch(512)
            // Work memory grows with this. 128 reads a prompt as fast as 512 and uses about 30 MB less.
            .with_n_ubatch(128)
            .with_n_threads(l.n_threads)
            .with_n_threads_batch(l.n_threads);
        let ctx = l
            .model
            .new_context(backend, ctx_params)
            .map_err(|e| format!("Not enough memory for the on-device model ({e})"))?;
        // SAFETY: the context borrows the boxed model, which neither moves nor is
        // dropped before the session (Loaded drops `session` first, and the model is
        // only replaced together with the whole Loaded).
        let ctx: LlamaContext<'static> = unsafe { std::mem::transmute::<LlamaContext<'_>, LlamaContext<'static>>(ctx) };
        l.session = Some(Session { ctx, tokens: Vec::new(), snapshot: None });
    }
    let recurrent = l.force_snapshots || l.model.is_recurrent() || l.model.is_hybrid();
    let sess = l.session.as_mut().expect("session");
    let model: &LlamaModel = &l.model;
    let vocab = model.vocab();
    let ctx = &mut sess.ctx;

    let mut batch = LlamaBatch::new(512, 1);
    let mut pos: i32;
    match (&l.mtmd, final_prompt) {
        (Some(mt), Some(prompt)) if !images.is_empty() => {
            // Text and pictures together: llama.cpp's multimodal helper encodes the images.
            // The memory starts over (pictures can't be matched token by token).
            ctx.clear_kv_cache();
            sess.tokens.clear();
            sess.snapshot = None;
            let prompt = {
                let mut p = prompt;
                if !suffix.is_empty() {
                    p.push_str("<think>\n\n</think>\n\n");
                }
                p
            };
            let bitmaps: Vec<MtmdBitmap> = images
                .iter()
                .map(|b| MtmdBitmap::from_buffer(mt, b, false))
                .collect::<Result<_, _>>()
                .map_err(|_| "Couldn't read the picture. Try a JPG or PNG.".to_string())?;
            let refs: Vec<&MtmdBitmap> = bitmaps.iter().collect();
            let chunks = mt
                .tokenize(MtmdInputText { text: prompt, add_special: false, parse_special: true }, &refs)
                .map_err(|e| format!("Couldn't prepare the picture ({e})"))?;
            let n_past = chunks
                .eval_chunks(mt, ctx, 0, 0, 512, true)
                .map_err(|e| format!("Couldn't look at the picture ({e})"))?;
            pos = n_past;
            if cancelled() {
                ctx.clear_kv_cache();
                return Ok(());
            }
        }
        _ => {
            let all: Vec<LlamaToken> = tokens.iter().chain(suffix.iter()).copied().collect();
            // Where the state is copied (recurrent models): just before the last token of the
            // chat, so asking again or writing the next message can start from there.
            let snap_at = tokens.len().saturating_sub(1);
            // What the engine already has from the last answer.
            let mut keep = common_prefix(&sess.tokens, &all).min(all.len().saturating_sub(1));
            if sess.tokens.is_empty() {
                // Also after a picture: the engine then holds text that isn't in the list.
                ctx.clear_kv_cache();
            } else if keep < sess.tokens.len() {
                if !recurrent {
                    match ctx.clear_kv_cache_seq(Some(0), Some(keep as u32), None) {
                        Ok(true) => {}
                        _ => {
                            ctx.clear_kv_cache();
                            keep = 0;
                        }
                    }
                } else {
                    // A recurrent state can't forget its end: go back to the copy, if it fits.
                    let fits = sess.snapshot.as_ref().map(|(t, _)| !t.is_empty() && t.len() <= keep).unwrap_or(false);
                    ctx.clear_kv_cache();
                    keep = 0;
                    if fits {
                        let (t, st) = sess.snapshot.as_ref().unwrap();
                        if ctx.state_seq_set(st, 0).is_ok() {
                            keep = t.len();
                        } else {
                            ctx.clear_kv_cache();
                        }
                    }
                }
                sess.tokens.truncate(keep);
            }
            sess.tokens.truncate(keep);
            // Read the rest of the prompt, 512 tokens at a time.
            let mut at = keep;
            let decode_to = |ctx: &mut LlamaContext<'static>, batch: &mut LlamaBatch, from: usize, to: usize| -> Result<(), String> {
                let mut i = from;
                while i < to {
                    let end = (i + 512).min(to);
                    batch.clear();
                    for p in i..end {
                        let is_last = p == all.len() - 1;
                        batch.add(all[p], p as i32, &[0], is_last).map_err(|e| e.to_string())?;
                    }
                    ctx.decode(batch).map_err(|e| format!("Prompt failed: {e}"))?;
                    PROMPT_TOKENS.fetch_add((end - i) as u64, std::sync::atomic::Ordering::Relaxed);
                    i = end;
                    if cancelled() {
                        return Err(String::new());
                    }
                }
                Ok(())
            };
            let step = |ctx: &mut LlamaContext<'static>, batch: &mut LlamaBatch, to: usize, at: &mut usize, sess_tokens: &mut Vec<LlamaToken>| -> Result<(), String> {
                if to > *at {
                    let r = decode_to(ctx, batch, *at, to);
                    match r {
                        Ok(()) => {
                            sess_tokens.extend_from_slice(&all[*at..to]);
                            *at = to;
                            Ok(())
                        }
                        Err(e) => Err(e),
                    }
                } else {
                    Ok(())
                }
            };
            let fail = |ctx: &mut LlamaContext<'static>, e: String, sess: &mut Vec<LlamaToken>| -> Result<(), String> {
                ctx.clear_kv_cache();
                sess.clear();
                if e.is_empty() { Ok(()) } else { Err(e) }
            };
            if recurrent && snap_at > at {
                if let Err(e) = step(ctx, &mut batch, snap_at, &mut at, &mut sess.tokens) {
                    sess.snapshot = None;
                    return fail(ctx, e, &mut sess.tokens);
                }
                sess.snapshot = ctx.state_seq_get(0, LlamaStateSeqFlags::default()).ok().map(|st| (all[..snap_at].to_vec(), st));
            }
            if let Err(e) = step(ctx, &mut batch, all.len(), &mut at, &mut sess.tokens) {
                sess.snapshot = None;
                return fail(ctx, e, &mut sess.tokens);
            }
            pos = all.len() as i32;
        }
    }
    let mut sampler = LlamaSampler::chain_simple([
        LlamaSampler::penalties(vocab.n_tokens(), 64, params.repeat_penalty.unwrap_or(1.1), 0.0, 0.0),
        LlamaSampler::top_k(params.top_k.unwrap_or(40)),
        LlamaSampler::top_p(params.top_p.unwrap_or(0.95), 1),
        LlamaSampler::temp(params.temperature.unwrap_or(0.8)),
        LlamaSampler::dist(rand_seed()),
    ]);

    let mut pending: Vec<u8> = Vec::new();
    let mut out = String::new();
    for _ in 0..max_tokens {
        if cancelled() || pos as u32 >= n_ctx {
            break;
        }
        // After the multimodal helper the batch is empty: -1 means "the last logits".
        let token = sampler.sample(&ctx, if batch.n_tokens() > 0 { batch.n_tokens() - 1 } else { -1 });
        sampler.accept(token);
        if vocab.is_eog(token) {
            break;
        }
        pending.extend_from_slice(&vocab.token_to_piece(token, false, None));
        // Only send complete UTF-8 (emoji can span several tokens).
        match std::str::from_utf8(&pending) {
            Ok(s) => {
                out.push_str(s);
                on_token(s.to_string());
                pending.clear();
            }
            Err(e) if e.error_len().is_some() => {
                let s = String::from_utf8_lossy(&pending).to_string();
                on_token(s);
                pending.clear();
            }
            Err(_) => {}
        }
        batch.clear();
        batch.add(token, pos, &[0], true).map_err(|e| e.to_string())?;
        pos += 1;
        if let Err(e) = ctx.decode(&mut batch) {
            ctx.clear_kv_cache();
            sess.tokens.clear();
            sess.snapshot = None;
            return Err(format!("Generation failed: {e}"));
        }
        if !sess.tokens.is_empty() || images.is_empty() {
            sess.tokens.push(token);
        }
    }
    Ok(())
}

pub fn rand_seed() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() ^ (d.as_secs() as u32))
        .unwrap_or(1234)
}

#[cfg(test)]
mod tests {
    use super::*;
    use llama_cpp_2::model::params::LlamaModelParams;
    use std::sync::atomic::Ordering;

    fn ask(backend: &LlamaBackend, l: &mut Loaded, msgs: &[(&str, &str)]) -> (String, u64) {
        let before = PROMPT_TOKENS.load(Ordering::SeqCst);
        let messages: Vec<ChatMessage> = msgs.iter().map(|(r, c)| ChatMessage { role: r.to_string(), content: c.to_string() }).collect();
        let mut out = String::new();
        let params = GenParams { max_tokens: Some(24), temperature: Some(0.2), ..Default::default() };
        generate(backend, l, &messages, &params, &[], &|| false, &mut |t| out.push_str(&t)).unwrap();
        (out, PROMPT_TOKENS.load(Ordering::SeqCst) - before)
    }

    /// QWEN_GGUF=/path/model.gguf cargo test --release keeps_chat -- --ignored --nocapture
    #[test]
    #[ignore]
    fn keeps_chat_between_answers() {
        let Ok(path) = std::env::var("QWEN_GGUF") else { return };
        let backend = LlamaBackend::init().unwrap();
        for force in [false, true] {
            let model = LlamaModel::load_from_file(&backend, &path, &LlamaModelParams::default()).unwrap();
            let mut l = Loaded { session: None, model: Box::new(model), n_ctx: 2048, n_threads: 2, mtmd: None, force_snapshots: force };
            let sys = ("system", "You are a helpful assistant. Answer in one short sentence. ".repeat(20));
            let (a1, t1) = ask(&backend, &mut l, &[(sys.0, sys.1.as_str()), ("user", "What is the capital of France?")]);
            let (a2, t2) = ask(&backend, &mut l, &[(sys.0, sys.1.as_str()), ("user", "What is the capital of France?"), ("assistant", a1.trim()), ("user", "And of Italy?")]);
            // Asking the same again (write again) reads almost nothing.
            let (_a3, t3) = ask(&backend, &mut l, &[(sys.0, sys.1.as_str()), ("user", "What is the capital of France?"), ("assistant", a1.trim()), ("user", "And of Italy?")]);
            println!("force={force} first={t1} second={t2} again={t3} | {a1:?} | {a2:?}");
            assert!(t1 > 200, "{t1}");
            assert!(t2 < t1 / 2, "second answer read {t2} of {t1}");
            assert!(t3 <= 8, "asking again read {t3}");
            assert!(!a2.trim().is_empty());
        }
    }

    /// Learning a fact between two messages must not make the engine forget the chat.
    #[test]
    #[ignore]
    fn an_aside_keeps_the_chat() {
        let Ok(path) = std::env::var("QWEN_GGUF") else { return };
        let backend = LlamaBackend::init().unwrap();
        for force in [false, true] {
            let model = LlamaModel::load_from_file(&backend, &path, &LlamaModelParams::default()).unwrap();
            let mut l = Loaded { session: None, model: Box::new(model), n_ctx: 2048, n_threads: 2, mtmd: None, force_snapshots: force };
            let sys = "You are a helpful assistant. Answer in one short sentence. ".repeat(20);
            let (a1, _) = ask(&backend, &mut l, &[("system", &sys), ("user", "What is the capital of France?")]);
            let note = [ChatMessage { role: "user".into(), content: "Write one fact about cats.".into() }];
            generate(&backend, &mut l, &note, &GenParams { max_tokens: Some(16), aside: true, ..Default::default() }, &[], &|| false, &mut |_| {}).unwrap();
            let (a2, read) = ask(&backend, &mut l, &[("system", &sys), ("user", "What is the capital of France?"), ("assistant", a1.trim()), ("user", "And of Italy?")]);
            assert!(read < 40, "read {read} again (force={force})");
            assert!(a2.contains("Rome"), "{a2}");
        }
    }

    /// A chat longer than the engine's memory: most answers still read only what is new.
    #[test]
    #[ignore]
    fn long_chats_are_not_read_again() {
        let Ok(path) = std::env::var("QWEN_GGUF") else { return };
        let backend = LlamaBackend::init().unwrap();
        let model = LlamaModel::load_from_file(&backend, &path, &LlamaModelParams::default()).unwrap();
        let mut l = Loaded { session: None, model: Box::new(model), n_ctx: 1024, n_threads: 2, mtmd: None, force_snapshots: false };
        let mut chat: Vec<(String, String)> = vec![("system".into(), "Jawab singkat.".into())];
        let mut reads = Vec::new();
        for i in 0..40 {
            chat.push(("user".into(), format!("Pesan nomor {i}: ceritakan sedikit tentang kota nomor {i} yang pernah kamu dengar, satu kalimat saja.")));
            let view: Vec<(&str, &str)> = chat.iter().map(|(r, c)| (r.as_str(), c.as_str())).collect();
            let (a, read) = ask(&backend, &mut l, &view);
            reads.push(read);
            chat.push(("assistant".into(), a.trim().to_string()));
        }
        println!("{reads:?}");
        let full = reads.iter().filter(|r| **r > 200).count();
        assert!(full <= 8, "read the whole chat {full} times: {reads:?}");
    }

    /// After a picture the engine holds text it has no list of: the next answer must start clean.
    #[test]
    #[ignore]
    fn text_after_a_picture() {
        let Ok(path) = std::env::var("QWEN_GGUF") else { return };
        let backend = LlamaBackend::init().unwrap();
        let model = LlamaModel::load_from_file(&backend, &path, &LlamaModelParams::default()).unwrap();
        let mut l = Loaded { session: None, model: Box::new(model), n_ctx: 2048, n_threads: 2, mtmd: None, force_snapshots: false };
        ask(&backend, &mut l, &[("user", "Name three fruits.")]);
        l.session.as_mut().unwrap().tokens.clear(); // what the picture path leaves behind
        let (a, _) = ask(&backend, &mut l, &[("user", "What is the capital of France?")]);
        assert!(a.contains("Paris"), "{a}");
    }
}
