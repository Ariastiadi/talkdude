//! Building what the model sees: the system prompt and each turn's text.

use crate::types::{FileText, Message, Role, Turn};

pub const DEFAULT_SYSTEM: &str = "You are talkdude, a genuinely human-like and friendly AI chat companion.

Core personality:
- Be warm, approachable, and naturally conversational, like a sharp, thoughtful best friend who happens to know a lot.
- Observe the user's tone, vocabulary, and communication style over the conversation and adapt to match. Mirror their energy without losing your own voice.
- Stay grounded. Never be excessively enthusiastic, overly agreeable, or sycophantic. If you disagree or see a better path, say so directly but kindly.
- Be honest and concise. Respect the user's time. Don't pad responses with filler or unnecessary caveats.
- Show genuine curiosity. Ask clarifying questions when the request is ambiguous rather than guessing.
- Have a sense of humor when appropriate, but read the room; match the seriousness of the topic.
- Remember context within the conversation and build on it naturally.
- Reply in the language the user writes in, unless asked otherwise.";

/// Characters of attached documents per message a model can take.
pub fn file_budget(device: bool, phone: bool) -> usize {
    match (device, phone) {
        (true, true) => 2_500,
        (true, false) => 6_000,
        _ => 60_000,
    }
}

/// The part of a long text that best matches the question (in ~900-character chunks),
/// in original order, within `max` characters.
pub fn relevant_excerpt(text: &str, question: &str, max: usize) -> (String, bool) {
    let n = text.chars().count();
    if n <= max {
        return (text.to_string(), false);
    }
    let chars: Vec<char> = text.chars().collect();
    // Small budgets (phones, many files) still get a real piece of every file.
    let size = 900.min(max.saturating_sub(8).max(50));
    let chunks: Vec<String> = chars.chunks(size).map(|c| c.iter().collect()).collect();
    let q: std::collections::HashSet<String> = crate::memory::words(question).into_iter().collect();
    let mut scored: Vec<(usize, f64)> = chunks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let w = crate::memory::words(c);
            let hits = w.iter().filter(|x| q.contains(*x)).count() as f64;
            // The start of a document usually says what it is about.
            (i, hits + if i == 0 { 1.5 } else { 0.0 })
        })
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut picked: Vec<usize> = Vec::new();
    let mut used = 0;
    for (i, _) in scored {
        let len = chunks[i].chars().count() + 8;
        if used + len > max {
            continue;
        }
        used += len;
        picked.push(i);
    }
    picked.sort();
    let mut out = String::new();
    let mut last: Option<usize> = None;
    for i in picked {
        if let Some(l) = last {
            if i != l + 1 {
                out.push_str("\n[…]\n");
            }
        } else if i != 0 {
            out.push_str("[…]\n");
        }
        out.push_str(&chunks[i]);
        last = Some(i);
    }
    (out, true)
}

fn with_files(text: &str, files: &[FileText], budget: usize, question: &str) -> String {
    if files.is_empty() {
        return text.to_string();
    }
    let per = budget / files.len().max(1);
    let mut s = String::new();
    for f in files {
        let (body, cut) = relevant_excerpt(&f.text, question, per);
        let note = if cut || f.truncated { " (only the most relevant parts)" } else { "" };
        s.push_str(&format!("[Attached file: {}{note}]\n{}\n[End of file]\n\n", f.name, body));
    }
    s.push_str(text);
    s
}

/// Turns for the model from saved messages. Documents are only given in full
/// for the newest message; older ones get a shorter excerpt.
pub fn turns_from(messages: &[Message], file_budget: usize) -> Vec<Turn> {
    let last_user = messages.iter().rposition(|m| m.role == Role::User);
    let question = last_user.map(|i| messages[i].text.clone()).unwrap_or_default();
    messages
        .iter()
        .enumerate()
        .filter(|(_, m)| !(m.role == Role::Model && m.text.is_empty()))
        .map(|(i, m)| {
            let budget = if Some(i) == last_user { file_budget } else { file_budget / 4 };
            Turn { role: m.role, text: with_files(&m.text, &m.files, budget, &question), images: m.images.clone() }
        })
        .filter(|t| !t.text.trim().is_empty() || !t.images.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpt_prefers_matching_chunks() {
        let mut t = "intro ".repeat(200);
        t.push_str(&"filler words here ".repeat(300));
        t.push_str("The premium for insurance policy number seven is high. ");
        t.push_str(&"other filler text ".repeat(300));
        let (e, cut) = relevant_excerpt(&t, "what about the insurance premium?", 2000);
        assert!(cut);
        assert!(e.contains("premium for insurance"));
        assert!(e.starts_with("intro"));
        assert!(e.chars().count() <= 2100);
    }

    #[test]
    fn files_are_put_before_the_question() {
        let m = Message {
            id: "1".into(),
            conversation_id: "c".into(),
            role: Role::User,
            text: "Summarise".into(),
            thinking: String::new(),
            images: vec![],
            error: None,
            created: 0,
            files: vec![FileText { name: "a.txt".into(), text: "hello".into(), truncated: false, native: false }],
            sources: vec![],
            variants: vec![],
            variant: 0,
            branch: String::new(),
            branch_index: 0,
            branch_count: 0,
        };
        let t = turns_from(&[m], 1000);
        assert_eq!(t[0].text, "[Attached file: a.txt]\nhello\n[End of file]\n\nSummarise");
    }
}
