//! Streaming a chat answer over HTTP. Used by the app backend: natively in the
//! Tauri app, and in a worker in the browser (Edge) version.

use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::watch;

use crate::protocol::{
    build_request, error_in, friendly_http_error, has_images, is_image_rejection, refusal, shorten, system_into_chat, without_images,
    Decoder, HttpRequest, Refusal, SseParser, IMAGE_SKIPPED,
};
use crate::types::{GenOptions, ProviderKind, StreamEvent, Turn};

/// Everything needed to reach one provider. Built by the backend; the key never leaves it.
pub struct Endpoint<'a> {
    pub kind: ProviderKind,
    pub name: &'a str,
    pub base_url: &'a str,
    pub api_key: &'a str,
}

/// No data for this long means the connection is dead.
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);

pub fn client() -> reqwest::Client {
    #[cfg(not(target_arch = "wasm32"))]
    {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .user_agent(concat!("talkdude/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("http client")
    }
    #[cfg(target_arch = "wasm32")]
    {
        reqwest::Client::new()
    }
}

/// Waits `d`.
pub async fn sleep(d: Duration) {
    #[cfg(not(target_arch = "wasm32"))]
    tokio::time::sleep(d).await;
    #[cfg(target_arch = "wasm32")]
    gloo_timers::future::sleep(d).await;
}

/// Runs `f`, giving up after `d` (Err).
pub async fn timeout<T>(d: Duration, f: impl std::future::Future<Output = T>) -> Result<T, ()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        tokio::time::timeout(d, f).await.map_err(|_| ())
    }
    #[cfg(target_arch = "wasm32")]
    {
        use futures_util::future::{select, Either};
        let f = std::pin::pin!(f);
        let t = std::pin::pin!(sleep(d));
        match select(f, t).await {
            Either::Left((v, _)) => Ok(v),
            Either::Right(_) => Err(()),
        }
    }
}

fn apply(client: &reqwest::Client, r: &HttpRequest, post: bool) -> reqwest::RequestBuilder {
    let mut b = if post { client.post(&r.url).body(r.body.clone()) } else { client.get(&r.url) };
    for (k, v) in &r.headers {
        b = b.header(k, v);
    }
    // Anthropic asks browser apps to say so; the key still never reaches the screen.
    #[cfg(target_arch = "wasm32")]
    if r.headers.iter().any(|(k, _)| k == "anthropic-version") {
        b = b.header("anthropic-dangerous-direct-browser-access", "true");
    }
    b
}

/// Takes the longest valid UTF-8 prefix out of `buf` (a character may be split across chunks).
fn take_utf8(buf: &mut Vec<u8>) -> String {
    let valid = match std::str::from_utf8(buf) {
        Ok(_) => buf.len(),
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        // Truly invalid bytes: decode lossily rather than stall.
        Err(_) => {
            let s = String::from_utf8_lossy(buf).into_owned();
            buf.clear();
            return s;
        }
    };
    let s = String::from_utf8(buf[..valid].to_vec()).unwrap_or_default();
    buf.drain(..valid);
    s
}

/// How a request ended (for switching to another model).
#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub struct Outcome {
    /// Why there is no answer.
    pub refused: Option<Refusal>,
    /// Some answer text arrived.
    pub got_text: bool,
    /// The provider asked to wait this many seconds.
    pub retry_after: Option<u64>,
}

impl Outcome {
    /// There is no answer, and the reason why another model may have one.
    pub fn failed(&self) -> Option<Refusal> {
        self.refused.filter(|_| !self.got_text)
    }
}

/// Free models can stand in a queue; after this long another one is quicker.
const START_TIMEOUT: Duration = Duration::from_secs(75);

/// Streams one answer. Always ends with exactly one `StreamEvent::Done`.
/// Setting `cancel` to true stops quietly (no error).
#[allow(clippy::too_many_arguments)]
pub async fn stream_chat(
    client: &reqwest::Client,
    ep: &Endpoint<'_>,
    model: &str,
    system: &str,
    turns: &[Turn],
    max_tokens: Option<u32>,
    opts: &GenOptions,
    mut cancel: watch::Receiver<bool>,
    mut emit: impl FnMut(StreamEvent),
) -> Outcome {
    let mut outcome = Outcome::default();
    let mut turns: Vec<Turn> = turns.to_vec();
    let mut system = system.to_string();
    let mut opts = opts.clone();
    let mut retried_without_images = false;
    let mut shortened = 0;
    loop {
        if *cancel.borrow() {
            break;
        }
        let req = build_request(ep.kind, ep.base_url, ep.api_key, model, &system, &turns, max_tokens, &opts);
        let sent = tokio::select! {
            r = timeout(START_TIMEOUT, apply(client, &req, true).send()) => Some(r),
            _ = cancel.wait_for(|c| *c) => None,
        };
        let resp = match sent {
            None => break,
            Some(Ok(Ok(r))) => r,
            Some(Ok(Err(_))) => {
                outcome.refused = Some(Refusal::Unreachable);
                emit(StreamEvent::Error(format!(
                    "Could not connect to {}. Check your internet connection or the Base URL.",
                    ep.name
                )));
                break;
            }
            Some(Err(())) => {
                outcome.refused = Some(Refusal::Busy);
                emit(StreamEvent::Error(format!("{} took too long to start. Try again.", ep.name)));
                break;
            }
        };
        let mut status = resp.status().as_u16();
        let header = |name: &str| resp.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        let retry_after: Option<u64> = header("retry-after").parse().ok();
        // Some servers answer in one piece, or put an error in an "OK" reply.
        let whole = resp.status().is_success() && header("content-type").contains("application/json");
        if whole || !resp.status().is_success() {
            let body = resp.text().await.unwrap_or_default();
            if whole {
                match error_in(&body) {
                    Some(code) => status = code,
                    None => {
                        let mut decoder = Decoder::new(ep.kind, ep.name);
                        for ev in decoder.decode(&body).into_iter().chain(decoder.finish()) {
                            emit(ev);
                        }
                        outcome.got_text = decoder.got_text();
                        if !outcome.got_text {
                            outcome.refused = Some(Refusal::Busy);
                            emit(StreamEvent::Error(empty_answer(ep.name)));
                        }
                        break;
                    }
                }
            }
            let why = refusal(status, &body);
            let lower = body.to_lowercase();
            let says = |words: &[&str]| (status == 400 || status == 422) && words.iter().any(|w| lower.contains(w));
            if !retried_without_images && has_images(&turns) && is_image_rejection(status, &body) {
                emit(StreamEvent::Notice(IMAGE_SKIPPED.to_string()));
                turns = without_images(&turns);
                retried_without_images = true;
                continue;
            }
            if why == Refusal::TooLong && shortened < 4 && shorten(&system, &mut turns) {
                if shortened == 0 {
                    emit(StreamEvent::Notice(format!("This chat is too long for {model}, so its oldest part was left out.")));
                }
                shortened += 1;
                continue;
            }
            if !system.is_empty() && says(&["system role", "developer instruction", "system instruction", "system message", "'system'", "\"system\""]) {
                system_into_chat(&std::mem::take(&mut system), &mut turns);
                continue;
            }
            if !opts.plain && says(&["thinking", "stream_options", "include_usage", "tool", "search", "code_execution", "code execution"]) {
                opts.plain = true;
                continue;
            }
            outcome.refused = Some(why);
            outcome.retry_after = retry_after;
            emit(StreamEvent::Error(friendly_http_error(status, &body, ep.name)));
            break;
        }

        let mut decoder = Decoder::new(ep.kind, ep.name);
        let mut parser = SseParser::new();
        let mut bytes = resp.bytes_stream();
        let mut pending: Vec<u8> = Vec::new();
        // Why it went wrong, once it did.
        let mut errored: Option<Refusal> = None;
        let mut cancelled = false;
        fn handle(payloads: Vec<String>, decoder: &mut Decoder, errored: &mut Option<Refusal>, emit: &mut impl FnMut(StreamEvent)) {
            for p in payloads {
                for ev in decoder.decode(&p) {
                    if matches!(ev, StreamEvent::Error(_)) {
                        *errored = Some(error_in(&p).map(|code| refusal(code, &p)).unwrap_or(Refusal::Other));
                    }
                    emit(ev);
                }
            }
        }
        loop {
            let next = tokio::select! {
                n = timeout(IDLE_TIMEOUT, bytes.next()) => n,
                _ = cancel.wait_for(|c| *c) => { cancelled = true; break; }
            };
            match next {
                Err(_) => {
                    emit(StreamEvent::Error(format!("{} stopped responding. Try again.", ep.name)));
                    errored = Some(Refusal::Busy);
                    break;
                }
                Ok(None) => break,
                Ok(Some(Err(_))) => {
                    emit(StreamEvent::Error(format!("The connection to {} was lost. Try again.", ep.name)));
                    errored = Some(Refusal::Busy);
                    break;
                }
                Ok(Some(Ok(chunk))) => {
                    pending.extend_from_slice(&chunk);
                    let text = take_utf8(&mut pending);
                    let payloads = parser.feed(&text);
                    handle(payloads, &mut decoder, &mut errored, &mut emit);
                }
            }
        }
        outcome.got_text = decoder.got_text();
        if !cancelled {
            if !pending.is_empty() {
                let rest = String::from_utf8_lossy(&pending).into_owned();
                let payloads = parser.feed(&rest);
                handle(payloads, &mut decoder, &mut errored, &mut emit);
            }
            let payloads = parser.finish();
            handle(payloads, &mut decoder, &mut errored, &mut emit);
            for ev in decoder.finish() {
                emit(ev);
            }
            outcome.got_text = decoder.got_text();
            if errored.is_none() && !decoder.got_text() {
                errored = Some(Refusal::Busy);
                emit(StreamEvent::Error(empty_answer(ep.name)));
            }
            outcome.refused = errored;
        }
        break;
    }
    emit(StreamEvent::Done);
    outcome
}

fn empty_answer(name: &str) -> String {
    format!("{name} sent back an empty answer. Try again or pick another model.")
}

/// Lists models (also proves the key and URL work).
pub async fn list_models(client: &reqwest::Client, ep: &Endpoint<'_>, free_only: bool) -> Result<Vec<String>, String> {
    let req = crate::protocol::models_request(ep.kind, ep.base_url, ep.api_key);
    let resp = apply(client, &req, false).send().await.map_err(|_| {
        format!("Could not connect to {}. Check your internet connection or the Base URL.", ep.name)
    })?;
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(friendly_http_error(status, &body, ep.name));
    }
    Ok(crate::protocol::parse_models(ep.kind, &body, free_only))
}

// === Gemini Files API (big sound, video and PDF files, kept 48 hours) ===

/// Where uploads go for this Gemini base URL ("…/v1beta" → "…/upload/v1beta/files").
pub fn upload_url(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    match base.rsplit_once('/') {
        Some((origin, version)) if version.starts_with('v') => format!("{origin}/upload/{version}/files"),
        _ => format!("{base}/upload/v1beta/files"),
    }
}

/// Starts a resumable upload; returns the address the file's pieces go to.
pub async fn upload_start(client: &reqwest::Client, base_url: &str, api_key: &str, name: &str, mime: &str, size: u64) -> Result<String, String> {
    let resp = client
        .post(upload_url(base_url))
        .header("x-goog-api-key", api_key)
        .header("X-Goog-Upload-Protocol", "resumable")
        .header("X-Goog-Upload-Command", "start")
        .header("X-Goog-Upload-Header-Content-Length", size.to_string())
        .header("X-Goog-Upload-Header-Content-Type", mime)
        .header("Content-Type", "application/json")
        .body(serde_json::json!({ "file": { "display_name": name } }).to_string())
        .send()
        .await
        .map_err(|_| "Could not reach Gemini to upload the file. Check your internet connection.".to_string())?;
    let status = resp.status().as_u16();
    let url = resp.headers().get("x-goog-upload-url").and_then(|v| v.to_str().ok()).map(String::from);
    if !(200..300).contains(&status) {
        let body = resp.text().await.unwrap_or_default();
        return Err(friendly_http_error(status, &body, "Gemini"));
    }
    url.ok_or_else(|| "Gemini didn't accept the upload.".to_string())
}

/// Sends one piece of the file. The last one finishes the upload and returns Gemini's file record.
pub async fn upload_chunk(client: &reqwest::Client, url: &str, offset: u64, bytes: Vec<u8>, last: bool) -> Result<Option<serde_json::Value>, String> {
    let resp = client
        .post(url)
        .header("X-Goog-Upload-Command", if last { "upload, finalize" } else { "upload" })
        .header("X-Goog-Upload-Offset", offset.to_string())
        .body(bytes)
        .send()
        .await
        .map_err(|_| "The upload stopped. Check your internet connection and try again.".to_string())?;
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(friendly_http_error(status, &body, "Gemini"));
    }
    if !last {
        return Ok(None);
    }
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| "Gemini sent an unexpected reply.".to_string())?;
    Ok(Some(v["file"].clone()))
}

/// Waits until Gemini has finished preparing a file (videos take a while).
pub async fn wait_for_file(client: &reqwest::Client, base_url: &str, api_key: &str, mut file: serde_json::Value) -> Result<serde_json::Value, String> {
    let base = base_url.trim().trim_end_matches('/').to_string();
    for _ in 0..200 {
        match file["state"].as_str().unwrap_or("ACTIVE") {
            "ACTIVE" => return Ok(file),
            "FAILED" => return Err("Gemini couldn't process this file.".into()),
            _ => {}
        }
        sleep(Duration::from_secs(3)).await;
        let name = file["name"].as_str().unwrap_or("").to_string();
        if name.is_empty() {
            return Ok(file);
        }
        let resp = client
            .get(format!("{base}/{name}"))
            .header("x-goog-api-key", api_key)
            .send()
            .await
            .map_err(|_| "Lost the connection while Gemini prepared the file.".to_string())?;
        let body = resp.text().await.unwrap_or_default();
        file = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    }
    Err("Gemini is taking too long to prepare this file.".into())
}

// === Web ===

/// Downloads a page as text (at most 1.5 MB, 9 seconds).
pub async fn get_text(client: &reqwest::Client, url: &str) -> Result<(String, String), String> {
    timeout(Duration::from_secs(9), get_text_inner(client, url)).await.map_err(|_| "timed out".to_string())?
}

async fn get_text_inner(client: &reqwest::Client, url: &str) -> Result<(String, String), String> {
    let b = client
        .get(url)
        .header("Accept", "text/html,application/xhtml+xml,text/plain,application/json;q=0.9,*/*;q=0.5")
        .header("Accept-Language", "en,id;q=0.8");
    // Browsers set their own User-Agent.
    #[cfg(not(target_arch = "wasm32"))]
    let b = b.header("User-Agent", crate::web::USER_AGENT);
    let resp = b.send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let ctype = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut body: Vec<u8> = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        body.extend_from_slice(&chunk);
        if body.len() > 1_500_000 {
            break;
        }
    }
    Ok((String::from_utf8_lossy(&body).into_owned(), ctype))
}

/// Readable text of a web page (None for files like PDFs and pictures).
pub async fn page_text(client: &reqwest::Client, url: &str, max_chars: usize) -> Option<(String, String)> {
    let (body, ctype) = get_text(client, url).await.ok()?;
    if ["pdf", "image", "audio", "video", "zip", "octet"].iter().any(|k| ctype.contains(k)) {
        return None;
    }
    let looks_html = ctype.contains("html") || body.trim_start().get(..15).map(|s| s.to_ascii_lowercase().starts_with("<!doctype") || s.to_ascii_lowercase().starts_with("<html")).unwrap_or(false);
    let (title, text) = if looks_html { crate::web::html_to_text(&body) } else { (url.to_string(), body) };
    if text.trim().is_empty() {
        return None;
    }
    Some((if title.is_empty() { url.to_string() } else { title }, text.chars().take(max_chars).collect()))
}

/// Searches the web: DuckDuckGo, its lite page, then Wikipedia (English, Indonesian).
pub async fn search(client: &reqwest::Client, query: &str) -> Vec<crate::web::Hit> {
    use crate::web::*;
    if let Ok((html, _)) = get_text(client, &duckduckgo_url(query)).await {
        let h = parse_duckduckgo(&html);
        if !h.is_empty() {
            return h;
        }
    }
    if let Ok((html, _)) = get_text(client, &duckduckgo_lite_url(query)).await {
        let h = parse_duckduckgo_lite(&html);
        if !h.is_empty() {
            return h;
        }
    }
    for lang in ["en", "id"] {
        if let Ok((json, _)) = get_text(client, &wikipedia_url(query, lang)).await {
            let h = parse_wikipedia(&json, lang);
            if !h.is_empty() {
                return h;
            }
        }
    }
    vec![]
}

#[cfg(test)]
mod upload_tests {
    #[test]
    fn upload_address() {
        assert_eq!(super::upload_url("https://generativelanguage.googleapis.com/v1beta"), "https://generativelanguage.googleapis.com/upload/v1beta/files");
        assert_eq!(super::upload_url("https://generativelanguage.googleapis.com/v1beta/"), "https://generativelanguage.googleapis.com/upload/v1beta/files");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Role;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// A one-shot HTTP server that answers each connection with the next canned response.
    async fn serve(responses: Vec<(u16, &'static str, Vec<&'static str>)>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let h = tokio::spawn(async move {
            let mut bodies = Vec::new();
            for (status, ctype, chunks) in responses {
                let (mut s, _) = l.accept().await.unwrap();
                let mut req = Vec::new();
                let mut buf = [0u8; 65536];
                // Read headers + body (Content-Length).
                loop {
                    let n = s.read(&mut buf).await.unwrap();
                    req.extend_from_slice(&buf[..n]);
                    let txt = String::from_utf8_lossy(&req).to_string();
                    if let Some(i) = txt.find("\r\n\r\n") {
                        let len = txt.lines()
                            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                            .unwrap_or(0);
                        if req.len() >= i + 4 + len { break; }
                    }
                    if n == 0 { break; }
                }
                bodies.push(String::from_utf8_lossy(&req).to_string());
                let head = format!("HTTP/1.1 {status} X\r\ncontent-type: {ctype}\r\nconnection: close\r\n\r\n");
                s.write_all(head.as_bytes()).await.unwrap();
                for c in chunks {
                    s.write_all(c.as_bytes()).await.unwrap();
                    s.flush().await.unwrap();
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                s.shutdown().await.ok();
            }
            bodies
        });
        (format!("http://{addr}/v1"), h)
    }

    fn ep(base: &str) -> Endpoint<'_> {
        Endpoint { kind: ProviderKind::Openai, name: "Test", base_url: base, api_key: "sk-test" }
    }

    async fn run(base: &str, turns: Vec<Turn>) -> Vec<StreamEvent> {
        let (_tx, rx) = watch::channel(false);
        let mut evs = Vec::new();
        stream_chat(&client(), &ep(base), "m", "sys", &turns, None, &GenOptions::default(), rx, |e| evs.push(e)).await;
        evs
    }

    fn hello() -> Vec<Turn> {
        vec![Turn { role: Role::User, text: "hi".into(), images: vec![] }]
    }

    #[tokio::test]
    async fn streams_text_split_mid_character() {
        // "é" (c3 a9) is split across two network chunks.
        let (base, h) = serve_bytes(vec![
            b"data: {\"choices\":[{\"delta\":{\"content\":\"caf\xc3".to_vec(),
            b"\xa9 ok\"}}]}\n\ndata: [DONE]\n\n".to_vec(),
        ]).await;
        let evs = run(&base, hello()).await;
        assert_eq!(evs, vec![StreamEvent::Text("café ok".into()), StreamEvent::Done]);
        let req = h.await.unwrap();
        assert!(req.contains("authorization: Bearer sk-test") || req.contains("Authorization: Bearer sk-test"));
    }

    async fn serve_bytes(chunks: Vec<Vec<u8>>) -> (String, tokio::task::JoinHandle<String>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let h = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = vec![0u8; 65536];
            let n = s.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            s.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n").await.unwrap();
            for c in chunks {
                s.write_all(&c).await.unwrap();
                s.flush().await.unwrap();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            s.shutdown().await.ok();
            req
        });
        (format!("http://{addr}/v1"), h)
    }

    #[tokio::test]
    async fn http_error_is_friendly() {
        let (base, _h) = serve(vec![(401, "application/json", vec!["{\"error\":{\"message\":\"bad key\"}}"])]).await;
        let evs = run(&base, hello()).await;
        assert!(matches!(&evs[0], StreamEvent::Error(m) if m.contains("invalid API key")));
        assert_eq!(evs.last(), Some(&StreamEvent::Done));
        assert_eq!(evs.len(), 2);
    }

    #[tokio::test]
    async fn retries_without_pictures() {
        let (base, h) = serve(vec![
            (400, "application/json", vec!["{\"error\":{\"message\":\"model does not support image input\"}}"]),
            (200, "text/event-stream", vec!["data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n"]),
        ]).await;
        let turns = vec![Turn {
            role: Role::User,
            text: "look".into(),
            images: vec![crate::types::Image { mime: "image/png".into(), data: "QUJD".into(), ..Default::default() }],
        }];
        let evs = run(&base, turns).await;
        assert_eq!(evs, vec![
            StreamEvent::Notice(IMAGE_SKIPPED.into()),
            StreamEvent::Text("ok".into()),
            StreamEvent::Done,
        ]);
        let reqs = h.await.unwrap();
        assert!(reqs[0].contains("image_url"));
        assert!(!reqs[1].contains("image_url"));
    }

    #[tokio::test]
    async fn too_long_for_a_free_plan() {
        let ok = vec!["data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n"];
        let too_large = "{\"error\":{\"message\":\"Request too large for model on tokens per minute (TPM): Limit 8000\",\"code\":\"rate_limit_exceeded\"}}";
        let (base, h) = serve(vec![(413, "application/json", vec![too_large]), (413, "application/json", vec![too_large]), (200, "text/event-stream", ok)]).await;
        let turns: Vec<Turn> = (0..21).map(|i| Turn { role: if i % 2 == 0 { Role::User } else { Role::Model }, text: format!("turn{i} {}", "word ".repeat(100)), images: vec![] }).collect();
        let evs = run(&base, turns).await;
        assert!(matches!(&evs[0], StreamEvent::Notice(m) if m.contains("too long")));
        assert_eq!(evs[1..], [StreamEvent::Text("ok".into()), StreamEvent::Done]);
        let reqs = h.await.unwrap();
        assert!(reqs[2].len() < reqs[1].len() && reqs[1].len() < reqs[0].len());
        assert!(reqs[2].contains("turn20"));
    }

    #[tokio::test]
    async fn settings_a_model_refuses_are_left_out() {
        let ok = vec!["data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n"];
        let (base, h) = serve(vec![
            (400, "application/json", vec!["{\"error\":{\"message\":\"System role not supported\"}}"]),
            (422, "application/json", vec!["{\"message\":\"extra fields: stream_options\"}"]),
            (200, "text/event-stream", ok),
        ]).await;
        assert_eq!(run(&base, hello()).await, vec![StreamEvent::Text("ok".into()), StreamEvent::Done]);
        let reqs = h.await.unwrap();
        assert!(reqs[0].contains("\"role\":\"system\"") && !reqs[1].contains("\"role\":\"system\"") && reqs[1].contains("sys\\n"));
        assert!(reqs[1].contains("stream_options") && !reqs[2].contains("stream_options"));
    }

    #[tokio::test]
    async fn errors_and_answers_in_one_piece() {
        let (base, _h) = serve(vec![(200, "application/json", vec!["{\"error\":{\"message\":\"Provider returned error\",\"code\":429}}"])]).await;
        let (_tx, rx) = watch::channel(false);
        let out = stream_chat(&client(), &ep(&base), "m", "", &hello(), None, &GenOptions::default(), rx, |_| {}).await;
        assert_eq!(out.failed(), Some(Refusal::Limit { account: false }));
        let (base, _h) = serve(vec![(200, "application/json", vec!["{\"choices\":[{\"message\":{\"content\":\"hi there\"}}]}"])]).await;
        assert_eq!(run(&base, hello()).await, vec![StreamEvent::Text("hi there".into()), StreamEvent::Done]);
    }

    #[tokio::test]
    async fn empty_answer_is_explained() {
        let (base, _h) = serve(vec![(200, "text/event-stream", vec!["data: [DONE]\n\n"])]).await;
        let evs = run(&base, hello()).await;
        assert!(matches!(&evs[0], StreamEvent::Error(m) if m.contains("empty answer")));
    }

    #[tokio::test]
    async fn connection_refused() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        drop(l);
        let evs = run(&format!("http://{addr}/v1"), hello()).await;
        assert!(matches!(&evs[0], StreamEvent::Error(m) if m.contains("Could not connect")));
    }

    #[tokio::test]
    async fn stop_ends_quietly() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = vec![0u8; 65536];
            let _ = s.read(&mut buf).await;
            s.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n").await.unwrap();
            tokio::time::sleep(Duration::from_secs(30)).await;
        });
        let (tx, rx) = watch::channel(false);
        let base = format!("http://{addr}/v1");
        let task = tokio::spawn(async move {
            let mut evs = Vec::new();
            stream_chat(&client(), &ep(&base), "m", "", &hello(), None, &GenOptions::default(), rx, |e| evs.push(e)).await;
            evs
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        tx.send(true).unwrap();
        let evs = tokio::time::timeout(Duration::from_secs(5), task).await.unwrap().unwrap();
        assert_eq!(evs, vec![StreamEvent::Text("a".into()), StreamEvent::Done]);
    }

    #[tokio::test]
    async fn lists_models() {
        let (base, _h) = serve(vec![(200, "application/json", vec!["{\"data\":[{\"id\":\"b\"},{\"id\":\"a\"}]}"])]).await;
        let m = list_models(&client(), &ep(&base), false).await.unwrap();
        assert_eq!(m, vec!["a", "b"]);
    }
}
