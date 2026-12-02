//! Markdown to safe HTML.
//!
//! Model answers are untrusted text. Raw HTML in them is shown as text, links
//! may only point to http(s)/mailto, and pictures are never loaded from the
//! network (they become links), so an answer cannot run code or track the user.

use pulldown_cmark::{html, CowStr, Event, Options, Parser, Tag, TagEnd};

fn safe_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("https://") || u.starts_with("http://") || u.starts_with("mailto:") || u.starts_with('#')
}

pub fn render(markdown: &str) -> String {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    let events = Parser::new_ext(markdown, opts).map(|ev| match ev {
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
    let mut out = String::with_capacity(markdown.len() * 3 / 2);
    html::push_html(&mut out, events);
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
        assert!(h.contains(r#"<code class="language-rust">"#));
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
