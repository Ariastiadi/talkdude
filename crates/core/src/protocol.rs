//! Building provider requests and decoding their streamed answers.
//! Pure functions: no network here, so all of it is unit-tested.

use serde_json::{json, Value};

use crate::types::{GenOptions, Image, ProviderKind, Role, StreamEvent, Turn, Usage};

/// An HTTP request ready to send.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

pub const ANTHROPIC_VERSION: &str = "2023-06-01";
const IMAGE_NOTE_ONE: &str = "[The user attached a picture, but this model can't see pictures.]";

pub fn trim_base(base: &str) -> &str {
    base.trim().trim_end_matches('/')
}

/// The OpenAI "max tokens" field name: reasoning models want max_completion_tokens.
fn token_limit_key(model: &str) -> &'static str {
    let m = model.rsplit('/').next().unwrap_or(model);
    if m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4") || m.starts_with("gpt-5") {
        "max_completion_tokens"
    } else {
        "max_tokens"
    }
}

fn data_url(img: &Image) -> String {
    format!("data:{};base64,{}", img.mime, img.data)
}

fn is_image(img: &Image) -> bool {
    img.mime.starts_with("image/") && img.file.is_none() && !img.data.is_empty()
}

/// What Gemini can take as a file in the message: pictures, sound, video and PDF.
pub fn is_gemini_media(img: &Image) -> bool {
    let m = img.mime.as_str();
    m.starts_with("image/") || m.starts_with("audio/") || m.starts_with("video/") || m == "application/pdf"
}

/// Gemini/Gemma models that stream their thinking when asked.
pub fn gemini_thinks(model: &str) -> bool {
    (model.starts_with("gemini-2.5") || model.starts_with("gemini-3") || model.starts_with("gemini-4") || model.starts_with("gemma-4"))
        && !model.contains("image")
        && !model.contains("tts")
}

/// Thinking set by level (Gemini 3, Gemma 4) rather than a token budget.
pub fn gemini_levels(model: &str) -> &'static [&'static str] {
    if model.starts_with("gemma-4") {
        &["high"]
    } else if model.starts_with("gemini-3") && model.contains("-pro") {
        // Gemini 3 Pro only takes low or high.
        &["low", "high"]
    } else if model.starts_with("gemini-3") || model.starts_with("gemini-4") {
        &["low", "medium", "high"]
    } else {
        &[]
    }
}

/// Gemini models that can run code (not image models).
pub fn gemini_runs_code(model: &str) -> bool {
    (model.starts_with("gemini-") || model.starts_with("gemma-4")) && !model.contains("image") && !model.contains("tts")
}

/// Gemini models that can search Google themselves.
pub fn gemini_searches(model: &str) -> bool {
    model.starts_with("gemini-") && !model.contains("image") && !model.contains("tts")
}

fn gemini_thinking(model: &str, opts: &GenOptions) -> Option<Value> {
    if !gemini_thinks(model) || opts.plain {
        return None;
    }
    let levels = gemini_levels(model);
    if !levels.is_empty() {
        if !opts.think {
            // "minimal" only exists on Gemini 3 Flash models; the rest get their lowest level.
            let low = if model.starts_with("gemini-3") && !model.contains("-pro") { "minimal" } else { levels[0] };
            return Some(json!({ "thinkingLevel": low }));
        }
        let level = if levels.contains(&opts.thinking_level.as_str()) { opts.thinking_level.as_str() } else { levels[levels.len() - 1] };
        return Some(json!({ "includeThoughts": true, "thinkingLevel": level }));
    }
    // Gemini 2.5: Flash can switch thinking off; Pro always thinks.
    if !opts.think && model.contains("flash") {
        return Some(json!({ "thinkingBudget": 0 }));
    }
    Some(json!({ "includeThoughts": true }))
}

const SAFETY_CATEGORIES: &[&str] = &[
    "HARM_CATEGORY_HARASSMENT",
    "HARM_CATEGORY_HATE_SPEECH",
    "HARM_CATEGORY_SEXUALLY_EXPLICIT",
    "HARM_CATEGORY_DANGEROUS_CONTENT",
    "HARM_CATEGORY_CIVIC_INTEGRITY",
];

pub fn build_request(
    kind: ProviderKind,
    base_url: &str,
    api_key: &str,
    model: &str,
    system: &str,
    turns: &[Turn],
    max_tokens: Option<u32>,
    opts: &GenOptions,
) -> HttpRequest {
    let base = trim_base(base_url);
    let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
    match kind {
        ProviderKind::Gemini => {
            let contents: Vec<Value> = turns
                .iter()
                .filter_map(|t| {
                    let mut parts = Vec::new();
                    if !t.text.is_empty() {
                        parts.push(json!({ "text": t.text }));
                    }
                    if t.role == Role::User {
                        for img in t.images.iter().filter(|i| is_gemini_media(i)) {
                            match &img.file {
                                Some(f) => parts.push(json!({ "fileData": { "mimeType": img.mime, "fileUri": f.uri } })),
                                None => parts.push(json!({ "inlineData": { "mimeType": img.mime, "data": img.data } })),
                            }
                        }
                    }
                    if parts.is_empty() {
                        return None;
                    }
                    let role = if t.role == Role::Model { "model" } else { "user" };
                    Some(json!({ "role": role, "parts": parts }))
                })
                .collect();
            let mut gen = serde_json::Map::new();
            if let Some(m) = max_tokens {
                gen.insert("maxOutputTokens".into(), json!(m));
            }
            if let Some(t) = gemini_thinking(model, opts) {
                gen.insert("thinkingConfig".into(), t);
            }
            let mut body = json!({ "contents": contents, "generationConfig": gen });
            let mut tools = Vec::new();
            if opts.web_search && gemini_searches(model) && !opts.plain {
                tools.push(json!({ "googleSearch": {} }));
            }
            if opts.code_execution && gemini_runs_code(model) && !opts.plain {
                tools.push(json!({ "codeExecution": {} }));
            }
            if !tools.is_empty() {
                body["tools"] = Value::Array(tools);
            }
            if opts.safety_off {
                body["safetySettings"] =
                    Value::Array(SAFETY_CATEGORIES.iter().map(|c| json!({ "category": c, "threshold": "BLOCK_NONE" })).collect());
            }
            if !system.is_empty() {
                body["systemInstruction"] = json!({ "parts": [{ "text": system }] });
            }
            // The key goes in a header, never in the URL (URLs end up in logs).
            headers.push(("x-goog-api-key".into(), api_key.to_string()));
            HttpRequest {
                url: format!("{base}/models/{model}:streamGenerateContent?alt=sse"),
                headers,
                body: body.to_string(),
            }
        }
        ProviderKind::Openai => {
            let mut messages = Vec::new();
            if !system.is_empty() {
                messages.push(json!({ "role": "system", "content": system }));
            }
            // Many chat templates (vLLM, llama.cpp, LM Studio) need user/assistant to alternate.
            let mut merged: Vec<(&str, String, Vec<&Image>)> = Vec::new();
            for t in turns {
                let role = if t.role == Role::Model { "assistant" } else { "user" };
                let pics: Vec<&Image> =
                    if t.role == Role::User { t.images.iter().filter(|i| is_image(i)).collect() } else { vec![] };
                if t.text.is_empty() && pics.is_empty() {
                    continue;
                }
                match merged.last_mut() {
                    Some(last) if last.0 == role => {
                        if !t.text.is_empty() {
                            if !last.1.is_empty() {
                                last.1.push_str("\n\n");
                            }
                            last.1.push_str(&t.text);
                        }
                        last.2.extend(pics);
                    }
                    _ => merged.push((role, t.text.clone(), pics)),
                }
            }
            for (role, text, pics) in merged {
                let t = Turn { role: if role == "assistant" { Role::Model } else { Role::User }, text, images: vec![] };
                if t.role == Role::User && !pics.is_empty() {
                    let mut content = Vec::new();
                    if !t.text.is_empty() {
                        content.push(json!({ "type": "text", "text": t.text }));
                    }
                    for img in pics {
                        content.push(json!({ "type": "image_url", "image_url": { "url": data_url(img) } }));
                    }
                    messages.push(json!({ "role": role, "content": content }));
                } else if !t.text.is_empty() {
                    messages.push(json!({ "role": role, "content": t.text }));
                }
            }
            let mut body = json!({
                "model": model,
                "messages": messages,
                "stream": true,
            });
            if !opts.plain {
                body["stream_options"] = json!({ "include_usage": true });
            }
            // GLM thinks before every answer unless told not to.
            if base.contains("api.z.ai") && !opts.plain {
                body["thinking"] = json!({ "type": if opts.think { "enabled" } else { "disabled" } });
            }
            if let Some(m) = max_tokens {
                body[token_limit_key(model)] = json!(m);
            }
            if !api_key.is_empty() {
                headers.push(("Authorization".into(), format!("Bearer {api_key}")));
            }
            if base.contains("openrouter.ai") {
                headers.push(("HTTP-Referer".into(), "https://github.com/Ariastiadi/talkdude".into()));
                headers.push(("X-Title".into(), "talkdude".into()));
            }
            HttpRequest { url: format!("{base}/chat/completions"), headers, body: body.to_string() }
        }
        ProviderKind::Anthropic => {
            let mut messages: Vec<(String, Vec<Value>)> = Vec::new();
            for t in turns {
                let role = if t.role == Role::Model { "assistant" } else { "user" };
                let mut content = Vec::new();
                if !t.text.is_empty() {
                    content.push(json!({ "type": "text", "text": t.text }));
                }
                if t.role == Role::User {
                    for img in t.images.iter().filter(|i| is_image(i)) {
                        content.push(json!({
                            "type": "image",
                            "source": { "type": "base64", "media_type": img.mime, "data": img.data }
                        }));
                    }
                }
                if content.is_empty() {
                    continue;
                }
                // Anthropic needs strict user/assistant alternation: merge repeats.
                match messages.last_mut() {
                    Some((r, c)) if r == role => c.extend(content),
                    _ => messages.push((role.to_string(), content)),
                }
            }
            if messages.first().map(|(r, _)| r != "user").unwrap_or(false) {
                messages.insert(0, ("user".into(), vec![json!({ "type": "text", "text": "..." })]));
            }
            let messages: Vec<Value> =
                messages.into_iter().map(|(r, c)| json!({ "role": r, "content": c })).collect();
            let mut body = json!({
                "model": model,
                "max_tokens": max_tokens.unwrap_or(8192),
                "messages": messages,
                "stream": true,
            });
            if !system.is_empty() {
                body["system"] = json!(system);
            }
            headers.push(("x-api-key".into(), api_key.to_string()));
            headers.push(("anthropic-version".into(), ANTHROPIC_VERSION.into()));
            HttpRequest { url: format!("{base}/messages"), headers, body: body.to_string() }
        }
    }
}

/// Request that lists a provider's models (also used as the connection test).
pub fn models_request(kind: ProviderKind, base_url: &str, api_key: &str) -> HttpRequest {
    let base = trim_base(base_url);
    let mut headers = Vec::new();
    let url = match kind {
        ProviderKind::Gemini => {
            headers.push(("x-goog-api-key".into(), api_key.to_string()));
            format!("{base}/models?pageSize=200")
        }
        ProviderKind::Openai => {
            if !api_key.is_empty() {
                headers.push(("Authorization".into(), format!("Bearer {api_key}")));
            }
            format!("{base}/models")
        }
        ProviderKind::Anthropic => {
            headers.push(("x-api-key".into(), api_key.to_string()));
            headers.push(("anthropic-version".into(), ANTHROPIC_VERSION.into()));
            format!("{base}/models?limit=100")
        }
    };
    HttpRequest { url, headers, body: String::new() }
}

/// Model ids from a models-list response. `free_only` keeps OpenRouter ":free" models.
pub fn parse_models(kind: ProviderKind, body: &str, free_only: bool) -> Vec<String> {
    let Ok(j) = serde_json::from_str::<Value>(body) else { return vec![] };
    let mut ids: Vec<String> = match kind {
        ProviderKind::Gemini => j["models"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|m| {
                        m["supportedGenerationMethods"]
                            .as_array()
                            .map(|s| s.iter().any(|x| x == "generateContent"))
                            .unwrap_or(true)
                    })
                    .filter_map(|m| m["name"].as_str())
                    .map(|n| n.trim_start_matches("models/").to_string())
                    .collect()
            })
            .unwrap_or_default(),
        _ => j["data"]
            .as_array()
            .map(|a| {
                a.iter()
                    // OpenRouter also lists models that only make pictures; Groq marks retired ones.
                    .filter(|m| m["architecture"]["output_modalities"].as_array().map(|o| o.iter().any(|x| x == "text")).unwrap_or(true))
                    .filter(|m| m["active"].as_bool() != Some(false))
                    .filter_map(|m| m["id"].as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default(),
    };
    if free_only {
        ids.retain(|m| crate::models::is_free_id(m));
    }
    ids.sort();
    ids.dedup();
    ids
}

/// Turns one SSE `data:` payload into events. Holds Anthropic's usage between events.
#[derive(Default)]
pub struct Decoder {
    kind: Option<ProviderKind>,
    input_tokens: u64,
    output_tokens: u64,
    provider_name: String,
    got_text: bool,
    /// Some OpenAI-compatible servers (Groq Qwen 3, DeepSeek R1 on Ollama) put
    /// <think>…</think> inside the answer text.
    think: crate::device::ThinkSplitter,
}

impl Decoder {
    pub fn new(kind: ProviderKind, provider_name: &str) -> Self {
        Decoder { kind: Some(kind), provider_name: provider_name.to_string(), ..Default::default() }
    }

    /// True once any answer text arrived.
    pub fn got_text(&self) -> bool {
        self.got_text
    }

    fn pieces(&mut self, pieces: Vec<crate::device::Piece>) -> Vec<StreamEvent> {
        pieces
            .into_iter()
            .filter_map(|p| match p {
                crate::device::Piece::Text(t) if !t.is_empty() => {
                    self.got_text = true;
                    Some(StreamEvent::Text(t))
                }
                crate::device::Piece::Thinking(t) if !t.is_empty() => Some(StreamEvent::Thinking(t)),
                _ => None,
            })
            .collect()
    }

    /// Whatever was held back at the end of the stream.
    pub fn finish(&mut self) -> Vec<StreamEvent> {
        let pieces = self.think.finish();
        self.pieces(pieces)
    }

    pub fn decode(&mut self, data: &str) -> Vec<StreamEvent> {
        let data = data.trim();
        if data.is_empty() || data == "[DONE]" {
            return vec![];
        }
        let Ok(j) = serde_json::from_str::<Value>(data) else { return vec![] };
        let mut out = Vec::new();
        match self.kind.unwrap_or(ProviderKind::Openai) {
            ProviderKind::Gemini => {
                if let Some(e) = j.get("error") {
                    let msg = e["message"].as_str().unwrap_or("the model returned an error");
                    out.push(StreamEvent::Error(format!("{}: {msg}", self.provider_name)));
                    return out;
                }
                if let Some(r) = j["promptFeedback"]["blockReason"].as_str() {
                    out.push(StreamEvent::Error(format!(
                        "{} blocked this request ({r}). Try rewording it.",
                        self.provider_name
                    )));
                }
                if let Some(cand) = j["candidates"].get(0) {
                    if let Some(parts) = cand["content"]["parts"].as_array() {
                        for p in parts {
                            if let Some(code) = p["executableCode"]["code"].as_str() {
                                let lang = p["executableCode"]["language"].as_str().unwrap_or("python").to_ascii_lowercase();
                                self.got_text = true;
                                out.push(StreamEvent::Text(format!("\n\n```{lang}\n{}\n```\n", code.trim_end())));
                                continue;
                            }
                            if let Some(r) = p.get("codeExecutionResult").filter(|r| r.is_object()) {
                                let output = r["output"].as_str().unwrap_or("").trim_end();
                                let label = if r["outcome"].as_str().map(|o| o.contains("OK")).unwrap_or(true) { "output" } else { "error" };
                                self.got_text = true;
                                out.push(StreamEvent::Text(format!("\n```{label}\n{output}\n```\n\n")));
                                continue;
                            }
                            if let Some(data) = p["inlineData"]["data"].as_str() {
                                let mime = p["inlineData"]["mimeType"].as_str().unwrap_or("image/png");
                                if mime.starts_with("image/") {
                                    self.got_text = true;
                                    out.push(StreamEvent::Image(crate::types::Image { mime: mime.to_string(), data: data.to_string(), ..Default::default() }));
                                }
                                continue;
                            }
                            if let Some(t) = p["text"].as_str() {
                                if t.is_empty() {
                                    continue;
                                }
                                if p["thought"].as_bool() == Some(true) {
                                    out.push(StreamEvent::Thinking(t.to_string()));
                                } else {
                                    self.got_text = true;
                                    out.push(StreamEvent::Text(t.to_string()));
                                }
                            }
                        }
                    }
                    if let Some(chunks) = cand["groundingMetadata"]["groundingChunks"].as_array() {
                        let sources: Vec<crate::web::Source> = chunks
                            .iter()
                            .filter_map(|c| {
                                let url = c["web"]["uri"].as_str()?;
                                let title = c["web"]["title"].as_str().unwrap_or(url);
                                Some(crate::web::Source { url: url.to_string(), title: title.to_string() })
                            })
                            .collect();
                        if !sources.is_empty() {
                            out.push(StreamEvent::Sources(sources));
                        }
                    }
                    if let Some(fr) = cand["finishReason"].as_str() {
                        if matches!(
                            fr,
                            "SAFETY" | "RECITATION" | "PROHIBITED_CONTENT" | "BLOCKLIST" | "SPII" | "IMAGE_SAFETY"
                        ) {
                            out.push(StreamEvent::Error(format!(
                                "{} stopped the answer ({fr}). Try rewording your message.",
                                self.provider_name
                            )));
                        }
                    }
                }
                if let Some(u) = j.get("usageMetadata") {
                    let p = u["promptTokenCount"].as_u64().unwrap_or(0);
                    let o = u["candidatesTokenCount"].as_u64().unwrap_or(0)
                        + u["thoughtsTokenCount"].as_u64().unwrap_or(0);
                    let t = u["totalTokenCount"].as_u64().unwrap_or(p + o);
                    out.push(StreamEvent::Usage(Usage { prompt_tokens: p, output_tokens: o, total_tokens: t }));
                }
            }
            ProviderKind::Openai => {
                if let Some(e) = j.get("error") {
                    let msg = e.as_str().or_else(|| e["message"].as_str()).unwrap_or("the model returned an error");
                    out.push(StreamEvent::Error(format!("{}: {msg}", self.provider_name)));
                    return out;
                }
                if let Some(delta) = j["choices"].get(0).map(|c| c.get("delta").unwrap_or(&c["message"])) {
                    let reasoning = delta["reasoning_content"].as_str().or_else(|| delta["reasoning"].as_str());
                    if let Some(r) = reasoning.filter(|r| !r.is_empty()) {
                        out.push(StreamEvent::Thinking(r.to_string()));
                    }
                    if let Some(c) = delta["content"].as_str().filter(|c| !c.is_empty()) {
                        let pieces = self.think.push(c);
                        out.extend(self.pieces(pieces));
                    }
                }
                if let Some(u) = j.get("usage").filter(|u| u.is_object()) {
                    out.push(StreamEvent::Usage(Usage {
                        prompt_tokens: u["prompt_tokens"].as_u64().unwrap_or(0),
                        output_tokens: u["completion_tokens"].as_u64().unwrap_or(0),
                        total_tokens: u["total_tokens"].as_u64().unwrap_or(0),
                    }));
                }
            }
            ProviderKind::Anthropic => match j["type"].as_str().unwrap_or("") {
                "message_start" => {
                    self.input_tokens = j["message"]["usage"]["input_tokens"].as_u64().unwrap_or(0);
                }
                "content_block_delta" => {
                    let d = &j["delta"];
                    match d["type"].as_str() {
                        Some("text_delta") => {
                            if let Some(t) = d["text"].as_str().filter(|t| !t.is_empty()) {
                                self.got_text = true;
                                out.push(StreamEvent::Text(t.to_string()));
                            }
                        }
                        Some("thinking_delta") => {
                            if let Some(t) = d["thinking"].as_str().filter(|t| !t.is_empty()) {
                                out.push(StreamEvent::Thinking(t.to_string()));
                            }
                        }
                        _ => {}
                    }
                }
                "message_delta" => {
                    if let Some(o) = j["usage"]["output_tokens"].as_u64() {
                        self.output_tokens = o;
                    }
                }
                "message_stop" => {
                    if self.input_tokens > 0 || self.output_tokens > 0 {
                        out.push(StreamEvent::Usage(Usage {
                            prompt_tokens: self.input_tokens,
                            output_tokens: self.output_tokens,
                            total_tokens: self.input_tokens + self.output_tokens,
                        }));
                    }
                }
                "error" => {
                    let msg = j["error"]["message"].as_str().unwrap_or("Anthropic API error");
                    out.push(StreamEvent::Error(format!("{}: {msg}", self.provider_name)));
                }
                _ => {}
            },
        }
        out
    }
}

/// Splits a byte stream into SSE `data:` payloads. Handles events split across
/// network chunks, CRLF line ends and multi-line data fields.
#[derive(Default)]
pub struct SseParser {
    buf: String,
    data: Vec<String>,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds text; returns every event payload completed by it.
    pub fn feed(&mut self, chunk: &str) -> Vec<String> {
        self.buf.push_str(chunk);
        let mut out = Vec::new();
        while let Some(nl) = self.buf.find('\n') {
            let line: String = self.buf.drain(..=nl).collect();
            let line = line.trim_end_matches(['\n', '\r']);
            self.line(line, &mut out);
        }
        out
    }

    /// Call at end of stream: returns a last event that had no blank line after it.
    pub fn finish(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let rest = std::mem::take(&mut self.buf);
        let rest = rest.trim_end_matches(['\n', '\r']);
        if !rest.is_empty() {
            self.line(rest, &mut out);
        }
        if !self.data.is_empty() {
            out.push(self.data.join("\n"));
            self.data.clear();
        }
        out
    }

    fn line(&mut self, line: &str, out: &mut Vec<String>) {
        if line.is_empty() {
            if !self.data.is_empty() {
                out.push(self.data.join("\n"));
                self.data.clear();
            }
        } else if let Some(v) = line.strip_prefix("data:") {
            self.data.push(v.strip_prefix(' ').unwrap_or(v).to_string());
        }
        // event:, id:, retry: and ":" comments are not needed.
    }
}

/// Why a provider turned a request down, and so what may still work.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Refusal {
    /// Out of messages for this model, or (`account`) for every model of this key.
    Limit { account: bool },
    /// Overloaded or broken right now.
    Busy,
    /// The model is retired, or not for this key.
    Gone,
    /// The chat is longer than the model (or the free plan) takes.
    TooLong,
    /// The key or the region isn't accepted: only another provider can help.
    Key,
    /// No connection to this provider.
    Unreachable,
    /// Something in the request; another model may not mind.
    Other,
}

pub fn refusal(status: u16, body: &str) -> Refusal {
    let b = body.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| b.contains(w));
    if status == 401
        || any(&["user location is not supported", "organization has been restricted", "has not been used in project", "service_disabled", "reported as leaked", "api key not valid", "invalid api key", "api_key_invalid", "incorrect api key"])
    {
        Refusal::Key
    } else if status == 402 || any(&["free-models-per", "promotion_model_limit", "insufficient balance", "key limit exceeded"]) {
        Refusal::Limit { account: true }
    } else if status == 413 || (status != 429 && any(&["context length", "context_length", "maximum context", "request too large", "too many tokens", "reduce the length", "input token count", "prompt is too long"])) {
        Refusal::TooLong
    } else if status == 429 {
        Refusal::Limit { account: false }
    } else if status == 404 || status == 403 || any(&["decommissioned", "model_not_found", "not a valid model", "unknown model", "no longer available", "period has ended", "model does not exist"]) {
        Refusal::Gone
    } else if status == 408 || status == 498 || status >= 500 || any(&["provider returned error", "overloaded"]) {
        Refusal::Busy
    } else {
        Refusal::Other
    }
}

/// The error inside a reply that came with "200 OK" (OpenRouter does this), as status and text.
pub fn error_in(payload: &str) -> Option<u16> {
    let j: Value = serde_json::from_str(payload).ok()?;
    let e = j.get("error").filter(|e| !e.is_null())?;
    let code = e["code"].as_u64().or_else(|| e["code"].as_str().and_then(|c| c.parse().ok())).or_else(|| e["status"].as_u64());
    Some(code.filter(|c| (400..600).contains(c)).unwrap_or(500) as u16)
}

/// A clear message for an HTTP error from a provider.
pub fn friendly_http_error(status: u16, body: &str, provider_name: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .map(|j| if j.is_array() { j[0].clone() } else { j })
        .and_then(|j| {
            let e = j.get("error").cloned().unwrap_or(Value::Null);
            // OpenRouter passes on what the company behind the model said.
            let raw = e["metadata"]["raw"].as_str().filter(|r| !r.trim_start().starts_with(['{', '<']));
            raw.or_else(|| e.as_str())
                .or_else(|| e["message"].as_str())
                .or_else(|| j["message"].as_str())
                .map(|s| s.chars().take(300).collect::<String>())
        })
        .unwrap_or_else(|| if body.trim_start().starts_with('<') { String::new() } else { body.chars().take(200).collect() });
    let lower = body.to_lowercase();
    if lower.contains("data policy") {
        return format!("{provider_name}: your privacy settings there block free models. Allow them at https://openrouter.ai/settings/privacy and try again.");
    }
    if lower.contains("user location is not supported") {
        return format!("{provider_name} doesn't work in your country. Pick another AI.");
    }
    if lower.contains("free-models-per-day") {
        return format!("{provider_name}: today's free messages are used up. New ones come at 00:00 UTC.");
    }
    if lower.contains("promotion_model_limit") {
        return format!("{provider_name}: the free messages for your connection are used up for now. Try again later.");
    }
    match refusal(status, body) {
        Refusal::Key if status == 401 || status == 400 => format!("{provider_name}: invalid API key. Check it in Settings."),
        Refusal::Limit { .. } if status == 402 => format!("{provider_name}: no credit left. {detail}"),
        Refusal::Limit { .. } => format!("{provider_name}: rate limit reached. Try again in a moment."),
        Refusal::TooLong => format!("{provider_name}: this message is too long for the model. {detail}"),
        Refusal::Gone if status == 403 => format!("{provider_name}: access denied. {detail}"),
        Refusal::Gone => format!("{provider_name}: model not found. {detail}"),
        Refusal::Busy if status >= 500 => format!("{provider_name} is having problems ({status}). Try again."),
        _ => format!("{provider_name}: request failed ({status}). {detail}"),
    }
    .trim_end()
    .to_string()
}

/// A shorter chat for a model that found it too long: the oldest turns go first, then the
/// start of the last message. False when there is nothing left to leave out.
pub fn shorten(system: &str, turns: &mut Vec<Turn>) -> bool {
    let costs: Vec<usize> = turns.iter().map(|t| t.text.chars().count() + 16).collect();
    let total = system.chars().count() + costs.iter().sum::<usize>();
    let drop = crate::device::turns_to_drop(system.chars().count(), &costs, total * 11 / 20);
    if drop > 0 {
        turns.drain(..drop);
        while turns.len() > 1 && turns[0].role == Role::Model {
            turns.remove(0);
        }
        return true;
    }
    let Some(last) = turns.last_mut() else { return false };
    let n = last.text.chars().count();
    if n < 2_000 {
        return false;
    }
    last.text = format!("[…]{}", last.text.chars().skip(n * 9 / 20).collect::<String>());
    true
}

/// The instructions as part of the first message, for models without a system role.
pub fn system_into_chat(system: &str, turns: &mut Vec<Turn>) {
    match turns.iter_mut().find(|t| t.role == Role::User) {
        Some(t) => t.text = format!("{system}\n\n---\n\n{}", t.text),
        None => turns.insert(0, Turn { role: Role::User, text: system.to_string(), images: vec![] }),
    }
}

/// True when a 4xx error says the model does not take pictures.
pub fn is_image_rejection(status: u16, body: &str) -> bool {
    if !(400..500).contains(&status) || status == 401 || status == 429 {
        return false;
    }
    let b = body.to_lowercase();
    ["image", "vision", "multimodal", "multi-modal", "content must be a string", "unsupported content", "does not support", "not support"]
        .iter()
        .any(|k| b.contains(k))
}

pub fn has_images(turns: &[Turn]) -> bool {
    turns.iter().any(|t| t.images.iter().any(is_image))
}

/// The same chat without pictures, with a short note where they were.
pub fn without_images(turns: &[Turn]) -> Vec<Turn> {
    turns
        .iter()
        .map(|t| {
            let n = t.images.iter().filter(|i| is_image(i)).count();
            if n == 0 {
                return t.clone();
            }
            let note = if n == 1 {
                IMAGE_NOTE_ONE.to_string()
            } else {
                format!("[The user attached {n} pictures, but this model can't see pictures.]")
            };
            Turn {
                role: t.role,
                text: if t.text.is_empty() { note } else { format!("{note}\n{}", t.text) },
                images: t.images.iter().filter(|i| !is_image(i)).cloned().collect(),
            }
        })
        .collect()
}

pub const IMAGE_SKIPPED: &str = "This model can't see pictures, so they were left out of the question.";

#[cfg(test)]
mod tests {
    use super::*;

    fn turns() -> Vec<Turn> {
        vec![
            Turn { role: Role::Model, text: "Hi!".into(), images: vec![] },
            Turn {
                role: Role::User,
                text: "What is this?".into(),
                images: vec![Image { mime: "image/png".into(), data: "QUJD".into(), ..Default::default() }],
            },
        ]
    }

    #[test]
    fn refusals() {
        use Refusal::*;
        assert_eq!(refusal(400, r#"{"error":{"message":"The model `llama-3.3-70b-versatile` has been decommissioned","code":"model_decommissioned"}}"#), Gone);
        assert_eq!(refusal(404, "models/x is not found for API version v1beta"), Gone);
        assert_eq!(refusal(413, r#"{"error":{"message":"Request too large for model `openai/gpt-oss-120b` on tokens per minute (TPM): Limit 8000, Requested 9500","code":"rate_limit_exceeded"}}"#), TooLong);
        assert_eq!(refusal(429, "Rate limit reached for model x on tokens per minute"), Limit { account: false });
        assert_eq!(refusal(429, "Rate limit exceeded: free-models-per-day."), Limit { account: true });
        assert_eq!(refusal(400, "User location is not supported for the API use."), Key);
        assert_eq!(refusal(503, "The model is overloaded"), Busy);
        assert_eq!(refusal(400, "Provider returned error"), Busy);
        assert_eq!(refusal(400, "bad field"), Other);
        assert_eq!(error_in(r#"{"error":{"message":"Provider returned error","code":429}}"#), Some(429));
        assert_eq!(error_in(r#"{"choices":[]}"#), None);
        assert!(friendly_http_error(404, r#"{"error":{"message":"No endpoints found matching your data policy (Free model publication)."}}"#, "OpenRouter").contains("settings/privacy"));
    }

    #[test]
    fn long_chats_get_shorter() {
        let mut t: Vec<Turn> = (0..20).map(|i| Turn { role: if i % 2 == 0 { Role::User } else { Role::Model }, text: format!("{i} {}", "x".repeat(500)), images: vec![] }).collect();
        assert!(shorten("sys", &mut t));
        assert!(t.len() < 12 && t[0].role == Role::User && t.last().unwrap().text.starts_with("19 "));
        let mut one = vec![Turn { role: Role::User, text: format!("{}question?", "file ".repeat(2000)), images: vec![] }];
        assert!(shorten("sys", &mut one) && one[0].text.ends_with("question?") && one[0].text.len() < 6000);
        assert!(!shorten("sys", &mut vec![Turn { role: Role::User, text: "short".into(), images: vec![] }]));
    }

    #[test]
    fn openai_request() {
        let r = build_request(ProviderKind::Openai, "https://openrouter.ai/api/v1/", "k1", "o4-mini", "Be nice", &turns(), Some(100), &GenOptions::default());
        assert_eq!(r.url, "https://openrouter.ai/api/v1/chat/completions");
        assert!(r.headers.contains(&("Authorization".into(), "Bearer k1".into())));
        assert!(r.headers.iter().any(|(k, _)| k == "X-Title"));
        let b: Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(b["messages"][0]["role"], "system");
        assert_eq!(b["messages"][1]["role"], "assistant");
        assert_eq!(b["messages"][2]["content"][1]["image_url"]["url"], "data:image/png;base64,QUJD");
        assert_eq!(b["max_completion_tokens"], 100);
        assert!(b.get("max_tokens").is_none());
    }

    #[test]
    fn ollama_without_key_has_no_auth_header() {
        let two = vec![
            Turn { role: Role::Model, text: "Hello!".into(), images: vec![] },
            Turn { role: Role::User, text: "a".into(), images: vec![] },
            Turn { role: Role::User, text: "b".into(), images: vec![] },
        ];
        let r = build_request(ProviderKind::Openai, "http://localhost:11434/v1", "", "llama3.2", "", &two, None, &GenOptions::default());
        let b: Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(b["messages"].as_array().unwrap().len(), 2);
        assert_eq!(b["messages"][1]["content"], "a\n\nb");
        let r = build_request(ProviderKind::Openai, "http://localhost:11434/v1", "", "llama3.2", "", &turns(), None, &GenOptions::default());
        assert!(!r.headers.iter().any(|(k, _)| k == "Authorization"));
        let b: Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(b["messages"][0]["role"], "assistant");
    }

    #[test]
    fn anthropic_request_alternates_and_starts_with_user() {
        let mut t = turns();
        t.push(Turn { role: Role::User, text: "more".into(), images: vec![] });
        let r = build_request(ProviderKind::Anthropic, "https://api.anthropic.com/v1", "k", "claude-haiku-4-5", "sys", &t, None, &GenOptions::default());
        assert_eq!(r.url, "https://api.anthropic.com/v1/messages");
        let b: Value = serde_json::from_str(&r.body).unwrap();
        let m = b["messages"].as_array().unwrap();
        assert_eq!(m[0]["role"], "user");
        assert_eq!(m[1]["role"], "assistant");
        assert_eq!(m[2]["role"], "user");
        assert_eq!(m[2]["content"].as_array().unwrap().len(), 3);
        assert_eq!(b["system"], "sys");
        assert_eq!(b["max_tokens"], 8192);
        assert!(r.headers.contains(&("x-api-key".into(), "k".into())));
    }

    #[test]
    fn gemini_request_keeps_key_out_of_url() {
        let r = build_request(ProviderKind::Gemini, "https://generativelanguage.googleapis.com/v1beta", "SECRET", "gemini-3.1-flash-lite", "sys", &turns(), None, &GenOptions::default());
        assert_eq!(r.url, "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.1-flash-lite:streamGenerateContent?alt=sse");
        assert!(!r.url.contains("SECRET"));
        let b: Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(b["contents"][0]["role"], "model");
        assert_eq!(b["contents"][1]["parts"][1]["inlineData"]["mimeType"], "image/png");
        assert_eq!(b["systemInstruction"]["parts"][0]["text"], "sys");
        assert_eq!(b["generationConfig"]["thinkingConfig"]["includeThoughts"], true);
    }

    #[test]
    fn sse_parser_handles_split_chunks_and_crlf() {
        let mut p = SseParser::new();
        assert!(p.feed("data: {\"a\":").is_empty());
        assert_eq!(p.feed("1}\r\n\r\ndata: x\n"), vec!["{\"a\":1}".to_string()]);
        assert_eq!(p.feed(": keep-alive\n\nevent: e\ndata: y\n\n"), vec!["x".to_string(), "y".to_string()]);
        p.feed("data: last");
        assert_eq!(p.finish(), vec!["last".to_string()]);
    }

    #[test]
    fn decode_openai() {
        let mut d = Decoder::new(ProviderKind::Openai, "Groq");
        assert_eq!(d.decode(r#"{"choices":[{"delta":{"reasoning_content":"hmm","content":"Hel"}}]}"#),
            vec![StreamEvent::Thinking("hmm".into()), StreamEvent::Text("Hel".into())]);
        assert!(d.got_text());
        assert_eq!(d.decode("[DONE]"), vec![]);
        assert_eq!(d.decode(r#"{"error":{"message":"bad"}}"#), vec![StreamEvent::Error("Groq: bad".into())]);
        let u = d.decode(r#"{"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":4,"total_tokens":7}}"#);
        // <think> inside the answer text goes to the thinking box.
        let mut q = Decoder::new(ProviderKind::Openai, "Groq");
        let mut ev = q.decode(r#"{"choices":[{"delta":{"content":"<thi"}}]}"#);
        ev.extend(q.decode(r#"{"choices":[{"delta":{"content":"nk>plan</think>\n\nHi"}}]}"#));
        ev.extend(q.finish());
        assert_eq!(ev, vec![StreamEvent::Thinking("plan".into()), StreamEvent::Text("Hi".into())]);
        assert_eq!(u, vec![StreamEvent::Usage(Usage { prompt_tokens: 3, output_tokens: 4, total_tokens: 7 })]);
    }

    #[test]
    fn decode_anthropic() {
        let mut d = Decoder::new(ProviderKind::Anthropic, "Claude");
        assert!(d.decode(r#"{"type":"message_start","message":{"usage":{"input_tokens":10}}}"#).is_empty());
        assert_eq!(d.decode(r#"{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}"#), vec![StreamEvent::Text("Hi".into())]);
        d.decode(r#"{"type":"message_delta","usage":{"output_tokens":5}}"#);
        assert_eq!(d.decode(r#"{"type":"message_stop"}"#),
            vec![StreamEvent::Usage(Usage { prompt_tokens: 10, output_tokens: 5, total_tokens: 15 })]);
    }

    #[test]
    fn decode_gemini() {
        let mut d = Decoder::new(ProviderKind::Gemini, "Gemini");
        let ev = d.decode(r#"{"candidates":[{"content":{"parts":[{"text":"plan","thought":true},{"text":"Answer"}]}}],"usageMetadata":{"promptTokenCount":2,"candidatesTokenCount":3,"totalTokenCount":5}}"#);
        assert_eq!(ev[0], StreamEvent::Thinking("plan".into()));
        assert_eq!(ev[1], StreamEvent::Text("Answer".into()));
        assert!(matches!(ev[2], StreamEvent::Usage(_)));
        let ev = d.decode(r#"{"candidates":[{"content":{"parts":[]},"finishReason":"SAFETY"}]}"#);
        assert!(matches!(&ev[0], StreamEvent::Error(m) if m.contains("SAFETY")));
        let ev = d.decode(r#"{"promptFeedback":{"blockReason":"OTHER"}}"#);
        assert!(matches!(&ev[0], StreamEvent::Error(m) if m.contains("OTHER")));
    }

    #[test]
    fn errors_and_images() {
        assert!(friendly_http_error(401, "", "X").contains("invalid API key"));
        assert!(friendly_http_error(404, r#"{"error":{"message":"no such model"}}"#, "X").contains("no such model"));
        assert!(friendly_http_error(503, "", "X").contains("(503)"));
        assert!(is_image_rejection(400, r#"{"error":"image input is not supported"}"#));
        assert!(!is_image_rejection(401, "image"));
        assert!(has_images(&turns()));
        let w = without_images(&turns());
        assert!(!has_images(&w));
        assert!(w[1].text.starts_with("[The user attached a picture"));
        assert!(w[1].text.ends_with("What is this?"));
    }

    #[test]
    fn parse_model_lists() {
        let ids = parse_models(ProviderKind::Openai, r#"{"data":[{"id":"b:free"},{"id":"a"},{"id":"b:free"}]}"#, false);
        assert_eq!(ids, vec!["a", "b:free"]);
        assert_eq!(parse_models(ProviderKind::Openai, r#"{"data":[{"id":"b:free"},{"id":"a"}]}"#, true), vec!["b:free"]);
        let g = parse_models(ProviderKind::Gemini, r#"{"models":[{"name":"models/gemini-x","supportedGenerationMethods":["generateContent"]},{"name":"models/embed","supportedGenerationMethods":["embedContent"]}]}"#, false);
        assert_eq!(g, vec!["gemini-x"]);
    }

    #[test]
    fn gemini_gets_uploaded_files() {
        let mut t = turns();
        t.last_mut().unwrap().images.push(Image {
            mime: "video/mp4".into(),
            name: "v.mp4".into(),
            file: Some(crate::types::RemoteFile { uri: "https://g/files/abc".into(), provider: "gemini".into(), expires: 1, size: 1 }),
            ..Default::default()
        });
        let r = build_request(ProviderKind::Gemini, "https://g/v1beta", "K", "gemini-3.1-flash-lite", "", &t, None, &GenOptions::default());
        assert!(r.body.contains("\"fileData\"") && r.body.contains("https://g/files/abc"), "{}", r.body);
        let o = build_request(ProviderKind::Openai, "https://o/v1", "K", "m", "", &t, None, &GenOptions::default());
        assert!(!o.body.contains("files/abc"));
    }

    #[test]
    fn gemini_tools_thinking_and_parts() {
        let opts = GenOptions { think: false, thinking_level: "low".into(), code_execution: true, web_search: true, safety_off: true, plain: false };
        let r = build_request(ProviderKind::Gemini, "https://g/v1beta", "K", "gemini-3.1-flash-lite", "", &turns(), None, &opts);
        let b: Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(b["generationConfig"]["thinkingConfig"]["thinkingLevel"], "minimal");
        assert_eq!(b["tools"][0], json!({ "googleSearch": {} }));
        assert_eq!(b["tools"][1], json!({ "codeExecution": {} }));
        assert_eq!(b["safetySettings"][0]["threshold"], "BLOCK_NONE");
        let on = GenOptions { think: true, thinking_level: "low".into(), ..Default::default() };
        let r = build_request(ProviderKind::Gemini, "https://g/v1beta", "K", "gemini-3.1-flash-lite", "", &turns(), None, &on);
        let b: Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(b["generationConfig"]["thinkingConfig"]["thinkingLevel"], "low");
        assert!(b.get("tools").is_none() && b.get("safetySettings").is_none());
        // Gemini 3 Pro has no "minimal" level and no "medium".
        let r = build_request(ProviderKind::Gemini, "https://g/v1beta", "K", "gemini-3-pro-preview", "", &turns(), None, &opts);
        let b: Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(b["generationConfig"]["thinkingConfig"]["thinkingLevel"], "low");
        assert_eq!(gemini_levels("gemini-3.1-pro-preview"), &["low", "high"]);
        assert!(!gemini_thinks("gemini-2.5-flash-image"));
        let mut d = Decoder::new(ProviderKind::Gemini, "Gemini");
        let ev = d.decode(r#"{"candidates":[{"content":{"parts":[{"executableCode":{"language":"PYTHON","code":"print(2+2)"}},{"codeExecutionResult":{"outcome":"OUTCOME_OK","output":"4\n"}},{"inlineData":{"mimeType":"image/png","data":"AAA"}}]},"groundingMetadata":{"groundingChunks":[{"web":{"uri":"https://a.example","title":"A"}}]}}]}"#);
        assert!(matches!(&ev[0], StreamEvent::Text(t) if t.contains("```python\nprint(2+2)")));
        assert!(matches!(&ev[1], StreamEvent::Text(t) if t.contains("```output\n4")));
        assert!(matches!(&ev[2], StreamEvent::Image(i) if i.mime == "image/png"));
        assert!(matches!(&ev[3], StreamEvent::Sources(s) if s[0].url == "https://a.example"));
    }
}
