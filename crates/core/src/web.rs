//! Web search and "read this link" for every AI. The app does the lookup itself
//! (no key, no account) and gives the results to the model as context.
//! Search: DuckDuckGo's plain HTML page, its "lite" page, then Wikipedia.

use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub url: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

pub const USER_AGENT: &str =
    "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Mobile Safari/537.36";

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

pub fn encode_query(q: &str) -> String {
    let mut s = String::new();
    for b in q.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => s.push(b as char),
            b' ' => s.push('+'),
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    s
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(v) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn decode_entities(s: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"&(#x[0-9a-fA-F]+|#[0-9]+|[a-zA-Z]+);")
        .replace_all(s, |c: &regex::Captures| {
            let e = &c[1];
            if let Some(h) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
                return u32::from_str_radix(h, 16).ok().and_then(char::from_u32).map(String::from).unwrap_or_default();
            }
            if let Some(d) = e.strip_prefix('#') {
                return d.parse::<u32>().ok().and_then(char::from_u32).map(String::from).unwrap_or_default();
            }
            match e {
                "amp" => "&",
                "lt" => "<",
                "gt" => ">",
                "quot" => "\"",
                "apos" => "'",
                "nbsp" => " ",
                "mdash" => "—",
                "ndash" => "–",
                "hellip" => "…",
                "rsquo" => "’",
                "lsquo" => "‘",
                "rdquo" => "”",
                "ldquo" => "“",
                _ => return c[0].to_string(),
            }
            .to_string()
        })
        .into_owned()
}

fn strip_tags(s: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    let t = re(&R, r"(?s)<[^>]*>").replace_all(s, "");
    decode_entities(&t).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Readable text and title of an HTML page.
pub fn html_to_text(html: &str) -> (String, String) {
    static TITLE: OnceLock<Regex> = OnceLock::new();
    static DROP: OnceLock<Regex> = OnceLock::new();
    static MAIN: OnceLock<Regex> = OnceLock::new();
    static BLOCK: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    static SPACES: OnceLock<Regex> = OnceLock::new();
    static LINES: OnceLock<Regex> = OnceLock::new();
    let title = re(&TITLE, r"(?is)<title[^>]*>(.*?)</title>")
        .captures(html)
        .map(|c| strip_tags(&c[1]))
        .unwrap_or_default();
    let cleaned = re(
        &DROP,
        r"(?is)<(script|style|noscript|svg|iframe|form|nav|footer|header|aside|button|select|template)\b[^>]*>.*?</(script|style|noscript|svg|iframe|form|nav|footer|header|aside|button|select|template)>|<!--.*?-->",
    )
    .replace_all(html, " ");
    let main = re(&MAIN, r"(?is)<(article|main)\b[^>]*>(.*)</(article|main)>")
        .captures(&cleaned)
        .map(|c| c[2].to_string())
        .unwrap_or_else(|| cleaned.to_string());
    let with_breaks = re(&BLOCK, r"(?i)</?(p|div|br|li|tr|h[1-6]|section|pre|blockquote|table|ul|ol)\b[^>]*>").replace_all(&main, "\n");
    let text = re(&TAG, r"(?s)<[^>]*>").replace_all(&with_breaks, "");
    let text = decode_entities(&text);
    let text = re(&SPACES, r"[ \t\x0C\x0B\u{a0}]+").replace_all(&text, " ");
    let text: String = text.lines().map(str::trim).collect::<Vec<_>>().join("\n");
    let text = re(&LINES, r"\n{3,}").replace_all(&text, "\n\n");
    (title, text.trim().to_string())
}

fn real_url(href: &str) -> Option<String> {
    let href = decode_entities(href);
    let href = if href.starts_with("//") { format!("https:{href}") } else { href };
    let url = match href.split_once("uddg=") {
        Some((_, rest)) => percent_decode(rest.split('&').next().unwrap_or("")),
        None => href,
    };
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) || lower.contains("duckduckgo.com") {
        return None;
    }
    Some(url)
}

pub fn parse_duckduckgo(html: &str) -> Vec<Hit> {
    static BLOCK: OnceLock<Regex> = OnceLock::new();
    static A: OnceLock<Regex> = OnceLock::new();
    static SNIP: OnceLock<Regex> = OnceLock::new();
    let mut hits = Vec::new();
    let starts: Vec<usize> = re(&BLOCK, r#"<div[^>]*class="[^"]*\bresult\b[^"]*""#)
        .find_iter(html)
        .map(|m| m.start())
        .collect();
    for (i, &s) in starts.iter().enumerate() {
        let e = starts.get(i + 1).copied().unwrap_or(html.len());
        let block = &html[s..e];
        if block[..block.find('>').unwrap_or(0)].contains("result--ad") {
            continue;
        }
        let Some(a) = re(&A, r#"(?s)<a[^>]*class="[^"]*result__a[^"]*"[^>]*href="([^"]*)"[^>]*>(.*?)</a>|<a[^>]*href="([^"]*)"[^>]*class="[^"]*result__a[^"]*"[^>]*>(.*?)</a>"#).captures(block) else { continue };
        let href = a.get(1).or(a.get(3)).map(|m| m.as_str()).unwrap_or("");
        let title = strip_tags(a.get(2).or(a.get(4)).map(|m| m.as_str()).unwrap_or(""));
        let Some(url) = real_url(href) else { continue };
        let snippet = re(&SNIP, r#"(?s)class="[^"]*result__snippet[^"]*"[^>]*>(.*?)</(a|div|td)>"#)
            .captures(block)
            .map(|c| strip_tags(&c[1]))
            .unwrap_or_default();
        if !title.is_empty() {
            hits.push(Hit { title, url, snippet });
        }
    }
    hits
}

pub fn parse_duckduckgo_lite(html: &str) -> Vec<Hit> {
    static A: OnceLock<Regex> = OnceLock::new();
    static SNIP: OnceLock<Regex> = OnceLock::new();
    let links: Vec<(usize, String, String)> = re(&A, r#"(?s)<a[^>]*href="([^"]*)"[^>]*class=['"][^'"]*result-link[^'"]*['"][^>]*>(.*?)</a>|<a[^>]*class=['"][^'"]*result-link[^'"]*['"][^>]*href="([^"]*)"[^>]*>(.*?)</a>"#)
        .captures_iter(html)
        .map(|c| {
            let whole = c.get(0).unwrap();
            let href = c.get(1).or(c.get(3)).map(|m| m.as_str().to_string()).unwrap_or_default();
            let title = strip_tags(c.get(2).or(c.get(4)).map(|m| m.as_str()).unwrap_or(""));
            (whole.end(), href, title)
        })
        .collect();
    let mut hits = Vec::new();
    for (i, (end, href, title)) in links.iter().enumerate() {
        let Some(url) = real_url(href) else { continue };
        let next = links.get(i + 1).map(|l| l.0).unwrap_or(html.len());
        let snippet = re(&SNIP, r#"(?s)class=['"]result-snippet['"][^>]*>(.*?)</td>"#)
            .captures(&html[*end..next])
            .map(|c| strip_tags(&c[1]))
            .unwrap_or_default();
        if !title.is_empty() {
            hits.push(Hit { title: title.clone(), url, snippet });
        }
    }
    hits
}

pub fn parse_wikipedia(json: &str, lang: &str) -> Vec<Hit> {
    let Ok(j) = serde_json::from_str::<serde_json::Value>(json) else { return vec![] };
    j["query"]["search"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| {
                    let title = s["title"].as_str()?;
                    Some(Hit {
                        title: format!("{title} (Wikipedia)"),
                        url: format!("https://{lang}.wikipedia.org/wiki/{}", encode_query(&title.replace(' ', "_")).replace('+', "_")),
                        snippet: strip_tags(s["snippet"].as_str().unwrap_or("")),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn duckduckgo_url(q: &str) -> String {
    format!("https://html.duckduckgo.com/html/?q={}&kl=wt-wt", encode_query(q))
}
pub fn duckduckgo_lite_url(q: &str) -> String {
    format!("https://lite.duckduckgo.com/lite/?q={}&kl=wt-wt", encode_query(q))
}
pub fn wikipedia_url(q: &str, lang: &str) -> String {
    format!(
        "https://{lang}.wikipedia.org/w/api.php?action=query&list=search&srsearch={}&format=json&srlimit=4",
        encode_query(q)
    )
}

/// Links in a message (at most `max`, without trailing punctuation).
pub fn urls_in(text: &str, max: usize) -> Vec<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let mut out: Vec<String> = Vec::new();
    for m in re(&R, r#"(?i)https?://[^\s<>"')\]]+"#).find_iter(text) {
        let u = m.as_str().trim_end_matches(['.', ',', ';', '!', '?']).to_string();
        if !out.contains(&u) {
            out.push(u);
        }
        if out.len() >= max {
            break;
        }
    }
    out
}

/// Search phrase from a chat message: no links, short.
pub fn query_from(text: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    let t = re(&R, r#"(?i)https?://[^\s<>"')\]]+"#).replace_all(text, " ");
    t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(160).collect()
}

/// How much web text fits a model.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub results: usize,
    pub page: usize,
    pub open_pages: usize,
}

pub fn budget_for(device: bool) -> Budget {
    if device {
        Budget { results: 1500, page: 1200, open_pages: 1 }
    } else {
        Budget { results: 4000, page: 6000, open_pages: 3 }
    }
}

pub fn results_block(query: &str, hits: &[Hit], max_chars: usize) -> String {
    let mut s = format!("[Web search results for \"{query}\"]");
    for (i, h) in hits.iter().enumerate() {
        let line = format!("\n{}. {} — {}\n   {}", i + 1, h.title, h.url, h.snippet);
        if s.chars().count() + line.chars().count() > max_chars {
            break;
        }
        s.push_str(&line);
    }
    s
}

pub const WEB_RULES: &str = "Use the web content above when it helps. Cite sources inline as [1], [2] matching the numbers, and say so if the results don't answer the question. Today's date matters for anything recent.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duckduckgo_html() {
        let html = r#"<div class="result results_links web-result"><h2><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fa%3Fb%3D1&amp;rut=x">Example &amp; <b>Co</b></a></h2>
            <a class="result__snippet" href="x">The <b>best</b> example.</a></div>
            <div class="result result--ad"><a class="result__a" href="https://ads.example">Ad</a></div>
            <div class="result"><a class="result__a" href="https://duckduckgo.com/y.js?x">Tracker</a></div>"#;
        let h = parse_duckduckgo(html);
        assert_eq!(h, vec![Hit { title: "Example & Co".into(), url: "https://example.com/a?b=1".into(), snippet: "The best example.".into() }]);
    }

    #[test]
    fn duckduckgo_lite() {
        let html = r#"<tr><td><a rel="nofollow" href="https://one.example/" class='result-link'>One</a></td></tr>
            <tr><td class='result-snippet'>First snippet</td></tr>
            <tr><td><a rel="nofollow" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Ftwo.example%2F" class='result-link'>Two</a></td></tr>"#;
        let h = parse_duckduckgo_lite(html);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].snippet, "First snippet");
        assert_eq!(h[1].url, "https://two.example/");
    }

    #[test]
    fn wikipedia() {
        let j = r#"{"query":{"search":[{"title":"Bank Indonesia","snippet":"central <span>bank</span> &amp; more"}]}}"#;
        let h = parse_wikipedia(j, "id");
        assert_eq!(h[0].url, "https://id.wikipedia.org/wiki/Bank_Indonesia");
        assert_eq!(h[0].snippet, "central bank & more");
    }

    #[test]
    fn page_text() {
        let html = "<html><head><title>Hi &amp; bye</title><style>x{}</style></head><body><nav>menu</nav><article><h1>Head</h1><p>One&nbsp;two</p><script>evil()</script><p>Three</p></article></body></html>";
        let (t, body) = html_to_text(html);
        assert_eq!(t, "Hi & bye");
        assert_eq!(body, "Head\n\nOne two\n\nThree");
    }

    #[test]
    fn urls_and_queries() {
        assert_eq!(urls_in("see https://a.com/x. and https://a.com/x, ok", 3), vec!["https://a.com/x"]);
        assert_eq!(query_from("what about https://a.com  this?"), "what about this?");
        assert_eq!(encode_query("a b&c"), "a+b%26c");
    }
}
