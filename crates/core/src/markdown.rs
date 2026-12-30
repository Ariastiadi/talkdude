//! Markdown to safe HTML.
//!
//! Model answers are untrusted text. Raw HTML in them is shown as text, links
//! may only point to http(s)/mailto, and pictures are never loaded from the
//! network (they become links), so an answer cannot run code or track the user.

use pulldown_cmark::{html, CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd};

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Languages the Run button supports.
pub fn runnable(lang: &str) -> bool {
    matches!(lang.to_ascii_lowercase().as_str(), "js" | "javascript" | "mjs" | "node")
}

/// Math written as TeX ($…$, $$…$$) becomes MathML, which browsers draw
/// themselves. Only MathML tags with plain attributes are kept; everything else
/// is escaped, so math cannot carry HTML.
fn math(tex: &str, display: bool) -> String {
    let style = if display { latex2mathml::DisplayStyle::Block } else { latex2mathml::DisplayStyle::Inline };
    match latex2mathml::latex_to_mathml(tex, style) {
        // latex2mathml writes a broken "</mro>" after \big( and friends.
        Ok(m) if !m.contains("PARSE ERROR") => sanitize_mathml(&m.replace("</mro>", "</mo>")),
        _ => format!(r#"<code class="tex">{}</code>"#, escape(tex)),
    }
}

const MATHML_TAGS: &[&str] = &[
    "math", "mi", "mo", "mn", "ms", "mtext", "mrow", "mfrac", "msqrt", "mroot", "msup", "msub", "msubsup", "munder", "mover",
    "munderover", "mtable", "mtr", "mtd", "mspace", "mstyle", "mpadded", "mphantom", "menclose", "semantics", "annotation",
];

fn sanitize_mathml(m: &str) -> String {
    let tag = regex::Regex::new(r#"^</?([a-z]+)((?:\s+[a-z][a-z\-]*="[^"<>&]*")*)\s*/?>"#).expect("regex");
    // Character references like &lang; or &#x0338; are plain text, so they are safe.
    let entity = regex::Regex::new(r"^&(#x[0-9a-fA-F]{1,6}|#[0-9]{1,7}|[A-Za-z][A-Za-z0-9]{1,15});").expect("regex");
    let mut out = String::with_capacity(m.len());
    let mut i = 0;
    while i < m.len() {
        let rest = &m[i..];
        if rest.starts_with('<') {
            if let Some(c) = tag.captures(rest) {
                let name = c.get(1).map(|x| x.as_str()).unwrap_or("");
                let attrs = c.get(2).map(|x| x.as_str()).unwrap_or("");
                let bad_attr = attrs.split_whitespace().any(|a| a.starts_with("on") || a.starts_with("href") || a.starts_with("src") || a.starts_with("style"));
                if MATHML_TAGS.contains(&name) && !bad_attr {
                    let whole = c.get(0).map(|x| x.as_str()).unwrap_or("");
                    out.push_str(whole);
                    i += whole.len();
                    continue;
                }
            }
        }
        if let Some(e) = entity.find(rest) {
            out.push_str(e.as_str());
            i += e.len();
            continue;
        }
        let ch = rest.chars().next().unwrap_or(' ');
        match ch {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
        i += ch.len_utf8();
    }
    out
}

/// A code block with a small bar: language, Copy and (for JavaScript) Run.
fn code_block(lang: &str, code: &str) -> String {
    let lang_clean: String = lang.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '+' || *c == '-' || *c == '#').take(20).collect();
    let run = if runnable(&lang_clean) { r#"<button class="code-btn" data-act="run" type="button">Run</button>"# } else { "" };
    let class = if lang_clean.is_empty() { String::new() } else { format!(r#" class="language-{lang_clean}""#) };
    format!(
        r#"<div class="code" data-lang="{l}"><div class="code-bar"><span class="code-lang">{l}</span><button class="code-btn" data-act="copy" type="button">Copy</button>{run}</div><pre><code{class}>{c}</code></pre><div class="code-out" hidden></div></div>"#,
        l = escape(&lang_clean),
        c = crate::highlight::highlight(&lang_clean, code),
    )
}

fn safe_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("https://") || u.starts_with("http://") || u.starts_with("mailto:") || u.starts_with('#')
}

pub fn render(markdown: &str) -> String {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_MATH);
    // Code blocks are collected and written with their own bar.
    let mut in_code: Option<(String, String)> = None;
    let mut events: Vec<Event> = Vec::new();
    for ev in Parser::new_ext(markdown, opts) {
        if let Some((_, buf)) = in_code.as_mut() {
            match ev {
                Event::Text(t) => buf.push_str(&t),
                Event::End(TagEnd::CodeBlock) => {
                    let (lang, buf) = in_code.take().unwrap_or_default();
                    events.push(Event::Html(CowStr::from(code_block(&lang, &buf))));
                }
                _ => {}
            }
            continue;
        }
        if let Event::Start(Tag::CodeBlock(kind)) = &ev {
            let lang = match kind {
                CodeBlockKind::Fenced(l) => l.split_whitespace().next().unwrap_or("").to_string(),
                CodeBlockKind::Indented => String::new(),
            };
            in_code = Some((lang, String::new()));
            continue;
        }
        events.push(match ev {
            Event::Html(s) | Event::InlineHtml(s) => Event::Text(s),
            Event::InlineMath(t) => Event::Html(CowStr::from(math(&t, false))),
            Event::DisplayMath(t) => Event::Html(CowStr::from(format!("<div class=\"math-block\">{}</div>", math(&t, true)))),
            Event::Start(Tag::Link { link_type, dest_url, title, id }) => {
                // Email autolinks keep the bare address; pulldown-cmark adds "mailto:".
                let ok = link_type == pulldown_cmark::LinkType::Email || safe_url(&dest_url);
                let dest_url = if ok { dest_url } else { CowStr::Borrowed("#") };
                Event::Start(Tag::Link { link_type, dest_url, title, id })
            }
            Event::Start(Tag::Image { link_type, dest_url, title, id }) => {
                let dest_url = if safe_url(&dest_url) && !dest_url.starts_with('#') { dest_url } else { CowStr::Borrowed("#") };
                Event::Start(Tag::Link { link_type, dest_url, title, id })
            }
            Event::End(TagEnd::Image) => Event::End(TagEnd::Link),
            other => other,
        });
    }
    // A code block still being written (while streaming).
    if let Some((lang, buf)) = in_code.take() {
        events.push(Event::Html(CowStr::from(code_block(&lang, &buf))));
    }
    let mut out = String::with_capacity(markdown.len() * 3 / 2);
    html::push_html(&mut out, events.into_iter());
    out
}

#[cfg(test)]
mod tests {
    use super::render;

    #[test]
    fn basic_markdown() {
        let h = render("# Hi\n\n**bold** and `code`\n\n```rust\nfn main() {}\n```\n");
        assert!(h.contains("<h1>Hi</h1>"));
        assert!(h.contains("<strong>bold</strong>"));
        assert!(h.contains("<code>code</code>"));
        assert!(h.contains(r#"<code class="language-rust"><span class="hl-k">fn</span> <span class="hl-f">main</span>() {}"#), "{h}");
        assert!(h.contains(r#"data-act="copy""#));
        assert!(!h.contains(r#"data-act="run""#), "only JavaScript runs");
        let j = render("```js\nconsole.log('<b>&')\n```");
        assert!(j.contains(r#"data-act="run""#));
        assert!(j.contains("'&lt;b&gt;&amp;'"), "{j}");
        let evil = render("```js\" onclick=\"x\nhi\n```");
        assert!(!evil.contains("onclick"));
        assert!(render("text\n\n```py\nprint(1)").contains("print</span>("), "unfinished block still shows");
    }

    #[test]
    fn math_is_mathml_and_safe() {
        let h = render("Area: $\\pi r^2$ and\n\n$$\\frac{a}{b}$$");
        assert!(h.contains("<math") && h.contains("<mfrac>"), "{h}");
        for money in ["It costs $5 and $10.", "Pay $20, get $5 back", "USD$100 vs $200"] {
            assert!(!render(money).contains("<math"), "{money}");
        }
        let evil = render("$x < y \\text{<img src=x onerror=alert(1)>}$");
        assert!(!evil.contains("<img"), "{evil}");
        assert!(render("$\\frac{$").contains("tex") || !render("$\\frac{$").contains("<math"));
        let angles = render("$\\langle v,w\\rangle$ and $\\big(x\\big)$");
        assert!(!angles.contains("&amp;") && !angles.contains("&lt;/mro"), "{angles}");
    }

    #[test]
    fn email_autolinks() {
        assert!(render("<me@example.com>").contains(r#"href="mailto:me@example.com""#));
    }

    #[test]
    fn code_is_highlighted() {
        let h = render("```rust\nfn main() { let x = \"<b>\"; // hi\n}\n```");
        assert!(h.contains(r#"<span class="hl-k">fn</span>"#), "{h}");
        assert!(h.contains(r#"<span class="hl-s">&quot;&lt;b&gt;&quot;</span>"#), "{h}");
        assert!(h.contains(r#"<span class="hl-c">// hi</span>"#), "{h}");
    }

    #[test]
    fn tables() {
        let h = render("| a | b |\n|---|---|\n| 1 | 2 |\n");
        assert!(h.contains("<table>"));
    }

    #[test]
    fn raw_html_is_escaped() {
        let h = render("<script>alert(1)</script>\n\nhi <img src=x onerror=alert(1)>");
        assert!(!h.contains("<script"));
        assert!(!h.contains("<img"));
        assert!(h.contains("&lt;script&gt;"));
    }

    #[test]
    fn dangerous_links_are_neutralised() {
        let h = render("[x](javascript:alert(1)) [y](https://example.com) [z](data:text/html,hi)");
        assert!(!h.contains("javascript:"));
        assert!(!h.contains("data:text"));
        assert!(h.contains(r#"href="https://example.com""#));
    }

    #[test]
    fn images_become_links() {
        let h = render("![cat](https://example.com/cat.png)");
        assert!(!h.contains("<img"));
        assert!(h.contains(r#"<a href="https://example.com/cat.png">cat</a>"#));
    }
}

#[cfg(test)]
mod fuzz {
    /// Odd text (any language, broken code blocks, emoji) never makes the renderer panic:
    /// on the screen a panic would stop the whole app.
    #[test]
    fn odd_text_never_panics() {
        let pieces = [
            "```", "```rust\n", "```py\n", "```js\n", "```json\n", "```sql\n", "```bash\n", "```c\n", "```html\n", "\n", " ", "é", "日本語", "🙂👍🏽", "\"", "'", "`",
            "/*", "*/", "//", "#", "<!--", "-->", "\\", "$", "$$", "\\(", "\\)", "[", "](", ")", "*", "**", "_", "|", "---", "- ", "1. ", "> ", "<b>", "&amp;", "0x1F", "1e9",
            "fn", "let", "\"\"\"", "r#\"", "\t", "\r\n", "ä\u{0301}", "\u{200d}", "\u{feff}", "=>", "::", "@", "%",
        ];
        let mut seed: u64 = 0x9e3779b97f4a7c15;
        for _ in 0..4000 {
            let mut s = String::new();
            let n = (seed % 40) as usize + 1;
            for _ in 0..n {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                s.push_str(pieces[(seed % pieces.len() as u64) as usize]);
            }
            let _ = super::render(&s);
        }
    }
}
