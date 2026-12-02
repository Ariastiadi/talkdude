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

/// A code block with a small bar: language, Copy and (for JavaScript) Run.
fn code_block(lang: &str, code: &str) -> String {
    let lang_clean: String = lang.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '+' || *c == '-' || *c == '#').take(20).collect();
    let run = if runnable(&lang_clean) { r#"<button class="code-btn" data-act="run" type="button">Run</button>"# } else { "" };
    let class = if lang_clean.is_empty() { String::new() } else { format!(r#" class="language-{lang_clean}""#) };
    format!(
        r#"<div class="code" data-lang="{l}"><div class="code-bar"><span class="code-lang">{l}</span><button class="code-btn" data-act="copy" type="button">Copy</button>{run}</div><pre><code{class}>{c}</code></pre><div class="code-out" hidden></div></div>"#,
        l = escape(&lang_clean),
        c = escape(code),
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
            Event::Start(Tag::Link { link_type, dest_url, title, id }) => {
                let dest_url = if safe_url(&dest_url) { dest_url } else { CowStr::Borrowed("#") };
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
        assert!(h.contains(r#"<code class="language-rust">fn main() {}"#));
        assert!(h.contains(r#"data-act="copy""#));
        assert!(!h.contains(r#"data-act="run""#), "only JavaScript runs");
        let j = render("```js\nconsole.log('<b>&')\n```");
        assert!(j.contains(r#"data-act="run""#));
        assert!(j.contains("console.log('&lt;b&gt;&amp;')"));
        let evil = render("```js\" onclick=\"x\nhi\n```");
        assert!(!evil.contains("onclick"));
        assert!(render("text\n\n```py\nprint(1)").contains("print(1)"), "unfinished block still shows");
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
