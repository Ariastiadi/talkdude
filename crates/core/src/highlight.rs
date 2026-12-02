//! Simple syntax colours for code blocks: keywords, strings, comments,
//! numbers. Every piece is escaped, so code can never become HTML.

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

struct Lang {
    keywords: &'static [&'static str],
    line_comment: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    /// Backtick strings (JavaScript) and similar.
    backtick: bool,
}

const C_LIKE: &[&str] = &[
    "if", "else", "for", "while", "do", "return", "break", "continue", "switch", "case", "default", "class", "struct", "enum",
    "new", "this", "true", "false", "null", "void", "public", "private", "protected", "static", "const", "try", "catch",
    "finally", "throw", "import", "package", "extends", "implements", "interface", "int", "long", "float", "double", "char",
    "boolean", "bool", "string", "var", "let", "func", "fn", "fun", "val", "go", "defer", "type", "namespace", "using", "include",
];

fn lang(name: &str) -> Lang {
    let n = name.to_ascii_lowercase();
    let c_comments = (&["//"][..], Some(("/*", "*/")));
    match n.as_str() {
        "js" | "javascript" | "mjs" | "node" | "ts" | "typescript" | "jsx" | "tsx" => Lang {
            keywords: &[
                "const", "let", "var", "function", "return", "if", "else", "for", "while", "do", "of", "in", "new", "class",
                "extends", "import", "from", "export", "default", "async", "await", "try", "catch", "finally", "throw", "true",
                "false", "null", "undefined", "this", "typeof", "instanceof", "switch", "case", "break", "continue", "interface",
                "type", "enum", "implements", "yield", "delete", "void",
            ],
            line_comment: c_comments.0,
            block_comment: c_comments.1,
            backtick: true,
        },
        "py" | "python" => Lang {
            keywords: &[
                "def", "return", "if", "elif", "else", "for", "while", "in", "not", "and", "or", "is", "import", "from", "as",
                "class", "try", "except", "finally", "raise", "with", "lambda", "yield", "pass", "break", "continue", "True",
                "False", "None", "global", "nonlocal", "async", "await", "print", "self",
            ],
            line_comment: &["#"],
            block_comment: None,
            backtick: false,
        },
        "rs" | "rust" => Lang {
            keywords: &[
                "fn", "let", "mut", "pub", "use", "mod", "struct", "enum", "impl", "trait", "for", "in", "if", "else", "match",
                "loop", "while", "return", "break", "continue", "as", "ref", "move", "async", "await", "dyn", "where", "self",
                "Self", "crate", "super", "const", "static", "true", "false", "type", "unsafe", "Some", "None", "Ok", "Err",
            ],
            line_comment: c_comments.0,
            block_comment: c_comments.1,
            backtick: false,
        },
        "sh" | "bash" | "shell" | "zsh" | "console" | "powershell" | "ps1" => Lang {
            keywords: &["if", "then", "else", "elif", "fi", "for", "do", "done", "while", "case", "esac", "function", "in", "echo", "export", "sudo", "cd", "return"],
            line_comment: &["#"],
            block_comment: None,
            backtick: true,
        },
        "sql" => Lang {
            keywords: &[
                "select", "from", "where", "insert", "into", "values", "update", "set", "delete", "create", "table", "drop",
                "alter", "join", "left", "right", "inner", "outer", "on", "group", "by", "order", "having", "limit", "and", "or",
                "not", "null", "as", "distinct", "count", "sum", "avg", "primary", "key", "index", "union", "case", "when", "then",
                "end", "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "CREATE", "TABLE", "JOIN",
                "LEFT", "INNER", "ON", "GROUP", "BY", "ORDER", "HAVING", "LIMIT", "AND", "OR", "NOT", "NULL", "AS", "DISTINCT",
            ],
            line_comment: &["--"],
            block_comment: Some(("/*", "*/")),
            backtick: false,
        },
        "json" => Lang { keywords: &["true", "false", "null"], line_comment: &[], block_comment: None, backtick: false },
        "css" | "scss" => Lang { keywords: &["important", "inherit", "none", "auto"], line_comment: &[], block_comment: Some(("/*", "*/")), backtick: false },
        "html" | "xml" | "svg" | "vue" => Lang { keywords: &[], line_comment: &[], block_comment: Some(("<!--", "-->")), backtick: false },
        "yaml" | "yml" | "toml" | "ini" | "r" | "rb" | "ruby" | "perl" => Lang {
            keywords: &["true", "false", "null", "yes", "no", "def", "end", "if", "else", "do", "class", "module", "return"],
            line_comment: &["#"],
            block_comment: None,
            backtick: false,
        },
        "output" | "error" | "text" | "txt" | "plain" | "" => Lang { keywords: &[], line_comment: &[], block_comment: None, backtick: false },
        _ => Lang { keywords: C_LIKE, line_comment: c_comments.0, block_comment: c_comments.1, backtick: false },
    }
}

fn span(class: &str, text: &str, out: &mut String) {
    out.push_str(&format!("<span class=\"{class}\">{}</span>", escape(text)));
}

/// Coloured, escaped HTML for a piece of code.
pub fn highlight(lang_name: &str, code: &str) -> String {
    let l = lang(lang_name);
    let plain = l.keywords.is_empty() && l.line_comment.is_empty() && l.block_comment.is_none();
    if plain || code.len() > 200_000 {
        return escape(code);
    }
    let mut out = String::with_capacity(code.len() * 2);
    let mut i = 0;
    let b = code.as_bytes();
    while i < code.len() {
        let rest = &code[i..];
        // Comments.
        if let Some(c) = l.line_comment.iter().find(|c| rest.starts_with(**c)) {
            let _ = c;
            let end = rest.find('\n').unwrap_or(rest.len());
            span("hl-c", &rest[..end], &mut out);
            i += end;
            continue;
        }
        if let Some((open, close)) = l.block_comment {
            if rest.starts_with(open) {
                let end = rest[open.len()..].find(close).map(|p| p + open.len() + close.len()).unwrap_or(rest.len());
                span("hl-c", &rest[..end], &mut out);
                i += end;
                continue;
            }
        }
        let ch = rest.chars().next().unwrap_or(' ');
        // Strings.
        if ch == '"' || ch == '\'' || (ch == '`' && l.backtick) {
            let mut j = ch.len_utf8();
            let mut escaped = false;
            for c in rest[j..].chars() {
                j += c.len_utf8();
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == ch || (c == '\n' && ch != '`') {
                    break;
                }
            }
            span("hl-s", &rest[..j], &mut out);
            i += j;
            continue;
        }
        // Numbers.
        if ch.is_ascii_digit() && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')) {
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_')).unwrap_or(rest.len());
            span("hl-n", &rest[..end], &mut out);
            i += end;
            continue;
        }
        // Words.
        if ch.is_alphabetic() || ch == '_' {
            let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
            let word = &rest[..end];
            if l.keywords.contains(&word) {
                span("hl-k", word, &mut out);
            } else if rest[end..].starts_with('(') {
                span("hl-f", word, &mut out);
            } else {
                out.push_str(&escape(word));
            }
            i += end;
            continue;
        }
        out.push_str(&escape(&ch.to_string()));
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::highlight;

    #[test]
    fn colours_and_escapes() {
        let h = highlight("python", "def f(x):  # add\n    return x + 1 if x else \"<none>\"");
        assert!(h.contains(r#"<span class="hl-k">def</span>"#));
        assert!(h.contains(r#"<span class="hl-f">f</span>"#));
        assert!(h.contains(r#"<span class="hl-c"># add</span>"#));
        assert!(h.contains(r#"<span class="hl-n">1</span>"#));
        assert!(h.contains("&lt;none&gt;"));
        assert!(!h.contains("<none>"));
        assert_eq!(highlight("text", "<b>"), "&lt;b&gt;");
        // Unclosed string and comment don't break.
        assert!(highlight("js", "let s = 'abc").ends_with("</span>"));
        assert!(highlight("c", "/* open").contains("hl-c"));
    }
}
