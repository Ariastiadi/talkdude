//! Reading answers aloud: Markdown to plain sentences, language guess, chunks.

/// Plain text for a speech engine: no code blocks, links, symbols or emoji noise.
pub fn clean_for_speech(md: &str) -> String {
    let mut out = String::new();
    let mut in_code = false;
    for line in md.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            if !in_code {
                out.push_str("(code)\n");
            }
            in_code = !in_code;
            continue;
        }
        if in_code || t.starts_with('|') && t.contains("---") {
            continue;
        }
        let t = t.trim_start_matches(['#', '>', ' ']);
        let t = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).unwrap_or(t);
        out.push_str(&strip_inline(t));
        out.push('\n');
    }
    out.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

fn strip_inline(s: &str) -> String {
    // [text](url) -> text ; drop bare URLs ; drop * _ ` ~ and [1] citations.
    let mut out = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '[' {
            if let Some(close) = chars[i..].iter().position(|&x| x == ']').map(|p| p + i) {
                let inner: String = chars[i + 1..close].iter().collect();
                if close + 1 < chars.len() && chars[close + 1] == '(' {
                    if let Some(end) = chars[close..].iter().position(|&x| x == ')').map(|p| p + close) {
                        out.push_str(&inner);
                        i = end + 1;
                        continue;
                    }
                }
                if inner.chars().all(|x| x.is_ascii_digit()) && !inner.is_empty() {
                    i = close + 1;
                    continue;
                }
            }
        }
        if (c == 'h') && chars[i..].iter().collect::<String>().starts_with("http") {
            let rest: String = chars[i..].iter().collect();
            if rest.starts_with("http://") || rest.starts_with("https://") {
                while i < chars.len() && !chars[i].is_whitespace() {
                    i += 1;
                }
                out.push_str("link");
                continue;
            }
        }
        if !matches!(c, '*' | '_' | '`' | '~') {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// "id-ID" when the text looks Indonesian, otherwise "en-US".
pub fn guess_language(text: &str) -> &'static str {
    const ID: &[&str] = &["yang", "dan", "di", "ke", "dari", "ini", "itu", "aku", "saya", "kamu", "tidak", "untuk", "dengan", "ada", "juga", "bisa", "sudah", "akan", "apa", "karena", "jadi", "kalau", "atau", "nya", "ya", "kita", "mereka"];
    const EN: &[&str] = &["the", "and", "is", "are", "you", "to", "of", "in", "that", "it", "for", "with", "this", "was", "have", "be", "on", "not", "what", "can"];
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).collect();
    let id = words.iter().filter(|w| ID.contains(w)).count();
    let en = words.iter().filter(|w| EN.contains(w)).count();
    if id > en {
        "id-ID"
    } else {
        "en-US"
    }
}

/// Pieces of at most ~`max` characters, cut at sentence ends where possible.
pub fn split_for_speech(text: &str, max: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    for sentence in text.split_inclusive(['.', '!', '?', '\n']) {
        if cur.chars().count() + sentence.chars().count() > max && !cur.trim().is_empty() {
            parts.push(cur.trim().to_string());
            cur.clear();
        }
        if sentence.chars().count() > max {
            for w in sentence.split_inclusive(' ') {
                if cur.chars().count() + w.chars().count() > max && !cur.trim().is_empty() {
                    parts.push(cur.trim().to_string());
                    cur.clear();
                }
                cur.push_str(w);
            }
        } else {
            cur.push_str(sentence);
        }
    }
    if !cur.trim().is_empty() {
        parts.push(cur.trim().to_string());
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_markdown() {
        let s = clean_for_speech("# Title\n**Bold** and [a link](https://x.com) [1]\n```rust\nfn x(){}\n```\n- item https://a.b/c done");
        assert_eq!(s, "Title\nBold and a link\n(code)\nitem link done");
    }

    #[test]
    fn language_and_chunks() {
        assert_eq!(guess_language("Aku suka kopi dan teh, kamu juga ya?"), "id-ID");
        assert_eq!(guess_language("I like coffee and tea, what about you?"), "en-US");
        let parts = split_for_speech("One. Two two two. Three three three three.", 12);
        assert!(parts.iter().all(|p| p.chars().count() <= 12 || !p.contains(' ')));
        assert_eq!(parts.join(" "), "One. Two two two. Three three three three.");
    }
}
