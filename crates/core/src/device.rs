//! AI models that run on the device (llama.cpp, GGUF files). No key, no limits.

use serde::Serialize;

/// Provider id used in model ids for on-device models: "device::<key>".
pub const DEVICE_PROVIDER_ID: &str = "device";

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceModel {
    pub key: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    /// Download size in bytes (also used to check the file is complete).
    pub size: u64,
    pub ctx: u32,
    /// Picture support ("eyes"): projector file and its size.
    pub vision_url: Option<&'static str>,
    pub vision_size: u64,
    /// Thinks before answering (Qwen 3.5): output has <think>…</think>.
    pub thinks: bool,
    pub note: &'static str,
}

impl DeviceModel {
    pub fn file(&self) -> &'static str {
        self.url.rsplit('/').next().unwrap_or(self.url)
    }
    pub fn vision_file(&self) -> Option<&'static str> {
        self.vision_url.map(|u| u.rsplit('/').next().unwrap_or(u))
    }
}

pub const DEVICE_MODELS: &[DeviceModel] = &[
    DeviceModel {
        key: "qwen2.5-0.5b",
        name: "Qwen 2.5 0.5B",
        url: "https://huggingface.co/bartowski/Qwen2.5-0.5B-Instruct-GGUF/resolve/main/Qwen2.5-0.5B-Instruct-Q4_K_M.gguf",
        size: 397_808_192,
        ctx: 4096,
        vision_url: None,
        vision_size: 0,
        thinks: false,
        note: "Smallest and fastest. Good for simple chats.",
    },
    DeviceModel {
        key: "llama3.2-1b",
        name: "Llama 3.2 1B",
        url: "https://huggingface.co/bartowski/Llama-3.2-1B-Instruct-GGUF/resolve/main/Llama-3.2-1B-Instruct-Q4_K_M.gguf",
        size: 807_694_464,
        ctx: 4096,
        vision_url: None,
        vision_size: 0,
        thinks: false,
        note: "Friendly all-rounder, best in English.",
    },
    DeviceModel {
        key: "qwen2.5-1.5b",
        name: "Qwen 2.5 1.5B",
        url: "https://huggingface.co/bartowski/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/Qwen2.5-1.5B-Instruct-Q4_K_M.gguf",
        size: 986_048_768,
        ctx: 8192,
        vision_url: None,
        vision_size: 0,
        thinks: false,
        note: "Good balance for phones. Speaks Indonesian well.",
    },
    DeviceModel {
        key: "qwen3.5-0.8b",
        name: "Qwen 3.5 0.8B",
        url: "https://huggingface.co/bartowski/Qwen_Qwen3.5-0.8B-GGUF/resolve/main/Qwen_Qwen3.5-0.8B-Q4_K_M.gguf",
        size: 579_615_840,
        ctx: 8192,
        vision_url: Some("https://huggingface.co/bartowski/Qwen_Qwen3.5-0.8B-GGUF/resolve/main/mmproj-Qwen_Qwen3.5-0.8B-f16.gguf"),
        vision_size: 204_987_104,
        thinks: true,
        note: "Newest small model. Can see pictures.",
    },
    DeviceModel {
        key: "qwen3.5-2b",
        name: "Qwen 3.5 2B",
        url: "https://huggingface.co/bartowski/Qwen_Qwen3.5-2B-GGUF/resolve/main/Qwen_Qwen3.5-2B-Q4_K_M.gguf",
        size: 1_396_198_496,
        ctx: 8192,
        vision_url: Some("https://huggingface.co/bartowski/Qwen_Qwen3.5-2B-GGUF/resolve/main/mmproj-Qwen_Qwen3.5-2B-f16.gguf"),
        vision_size: 668_227_136,
        thinks: true,
        note: "Smarter; needs about 3 GB of free memory. Can see pictures.",
    },
    DeviceModel {
        key: "qwen3.5-4b",
        name: "Qwen 3.5 4B",
        url: "https://huggingface.co/bartowski/Qwen_Qwen3.5-4B-GGUF/resolve/main/Qwen_Qwen3.5-4B-Q4_K_M.gguf",
        size: 3_013_027_808,
        ctx: 8192,
        vision_url: Some("https://huggingface.co/bartowski/Qwen_Qwen3.5-4B-GGUF/resolve/main/mmproj-Qwen_Qwen3.5-4B-f16.gguf"),
        vision_size: 672_423_488,
        thinks: true,
        note: "Best quality on the device; needs about 5 GB of free memory.",
    },
];

pub fn device_model(key: &str) -> Option<&'static DeviceModel> {
    DEVICE_MODELS.iter().find(|m| m.key == key)
}

/// One message for the on-device chat template.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct LocalMessage {
    pub role: String,
    pub content: String,
}

/// How many of the oldest turns to leave out so the chat fits (never the newest one).
/// They go in blocks of a third of the space, not one by one: the start of the chat then
/// stays the same for many answers, and the engine can reuse what it already read.
pub fn turns_to_drop(system: usize, turns: &[usize], budget: usize) -> usize {
    let over = (system + turns.iter().sum::<usize>()).saturating_sub(budget);
    if over == 0 {
        return 0;
    }
    let block = (budget / 3).max(1);
    let target = over.div_ceil(block) * block;
    let mut gone = 0;
    let mut n = 0;
    while n + 1 < turns.len() && gone < target {
        gone += turns[n];
        n += 1;
    }
    n
}

/// Turns the chat into template messages that fit the context window
/// (about 3.5 characters per token). The system prompt may use at most half.
pub fn fit_messages(system: &str, turns: &[(bool, String)], ctx: u32, max_out: u32) -> Vec<LocalMessage> {
    let budget = ((ctx.saturating_sub(max_out).saturating_sub(64)) as f64 * 3.5) as usize;
    let mut system = system.to_string();
    if system.chars().count() > budget / 2 {
        system = system.chars().take(budget / 2).collect::<String>() + "\n[…]";
    }
    // Merge repeated roles: chat templates expect alternating turns.
    let mut msgs: Vec<LocalMessage> = Vec::new();
    for (is_user, text) in turns {
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let role = if *is_user { "user" } else { "assistant" };
        match msgs.last_mut() {
            Some(m) if m.role == role => {
                m.content.push_str("\n\n");
                m.content.push_str(text);
            }
            _ => msgs.push(LocalMessage { role: role.into(), content: text.into() }),
        }
    }
    let costs: Vec<usize> = msgs.iter().map(|m| m.content.chars().count() + 16).collect();
    let drop = turns_to_drop(system.chars().count(), &costs, budget);
    let mut kept = msgs.split_off(drop);
    // The newest message alone is too long: keep its end.
    if let [only] = kept.as_mut_slice() {
        let room = budget.saturating_sub(system.chars().count()).max(200);
        let len = only.content.chars().count();
        if len > room {
            only.content = only.content.chars().skip(len - room).collect();
        }
    }
    while kept.first().map(|m| m.role != "user").unwrap_or(false) {
        kept.remove(0);
    }
    let mut out = vec![LocalMessage { role: "system".into(), content: system }];
    out.extend(kept);
    out
}

/// Splits streamed "<think>…</think>" text into thinking and answer, even when
/// the tags arrive cut in half across pieces.
#[derive(Default)]
pub struct ThinkSplitter {
    buf: String,
    in_think: bool,
    started: bool,
}

pub enum Piece {
    Text(String),
    Thinking(String),
}

impl ThinkSplitter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, s: &str) -> Vec<Piece> {
        self.buf.push_str(s);
        let mut out = Vec::new();
        loop {
            if !self.in_think {
                // Leading whitespace before a <think> block is dropped.
                if !self.started {
                    let t = self.buf.trim_start();
                    if t.is_empty() {
                        return out;
                    }
                    if "<think>".starts_with(t) && t.len() < 7 {
                        return out; // might still become "<think>"
                    }
                    if let Some(rest) = t.strip_prefix("<think>") {
                        self.buf = rest.to_string();
                        self.in_think = true;
                        self.started = true;
                        continue;
                    }
                    self.started = true;
                }
                out.extend(self.flush_safe(false));
                return out;
            }
            if let Some(i) = self.buf.find("</think>") {
                let thought: String = self.buf[..i].to_string();
                if !thought.is_empty() {
                    out.push(Piece::Thinking(thought));
                }
                self.buf = self.buf[i + 8..].trim_start().to_string();
                self.in_think = false;
                continue;
            }
            out.extend(self.flush_safe(true));
            return out;
        }
    }

    /// Emits everything except a tail that could be the start of a closing tag.
    fn flush_safe(&mut self, thinking: bool) -> Vec<Piece> {
        let tag = if thinking { "</think>" } else { "" };
        let mut keep = 0;
        if !tag.is_empty() {
            for n in (1..tag.len()).rev() {
                if self.buf.ends_with(&tag[..n]) {
                    keep = n;
                    break;
                }
            }
        }
        let cut = self.buf.len() - keep;
        let emit: String = self.buf[..cut].to_string();
        self.buf = self.buf[cut..].to_string();
        if emit.is_empty() {
            return vec![];
        }
        vec![if thinking { Piece::Thinking(emit) } else { Piece::Text(emit) }]
    }

    pub fn finish(&mut self) -> Vec<Piece> {
        let rest = std::mem::take(&mut self.buf);
        if rest.is_empty() {
            return vec![];
        }
        // An unfinished think block: show it as the answer rather than lose it.
        vec![Piece::Text(rest)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(parts: &[&str]) -> (String, String) {
        let mut s = ThinkSplitter::new();
        let (mut t, mut th) = (String::new(), String::new());
        let mut all = Vec::new();
        for p in parts {
            all.extend(s.push(p));
        }
        all.extend(s.finish());
        for p in all {
            match p {
                Piece::Text(x) => t.push_str(&x),
                Piece::Thinking(x) => th.push_str(&x),
            }
        }
        (t, th)
    }

    #[test]
    fn think_split_across_pieces() {
        assert_eq!(run(&["<th", "ink>plan ", "it</thi", "nk>\n\nHello", " there"]), ("Hello there".into(), "plan it".into()));
        assert_eq!(run(&["Hello ", "<b>x</b>"]), ("Hello <b>x</b>".into(), "".into()));
        assert_eq!(run(&["  ", "<think>", "</think>", "Hi"]), ("Hi".into(), "".into()));
        assert_eq!(run(&["<", "3 you"]), ("<3 you".into(), "".into()));
    }

    #[test]
    fn a_long_chat_keeps_the_same_start() {
        // 200 messages, one more each time: the first message kept may only change now and then.
        let all: Vec<(bool, String)> = (0..200).map(|i| (i % 2 == 0, format!("{i} {}", "word ".repeat(20 + i % 13)))).collect();
        let mut starts = Vec::new();
        for n in (21..200).step_by(2) {
            let m = fit_messages("You are helpful.", &all[..n], 4096, 768);
            assert_eq!(m.last().unwrap().content, all[n - 1].1.trim());
            assert!(m.iter().map(|x| x.content.chars().count()).sum::<usize>() <= 11_424);
            starts.push(m[1].content.clone());
        }
        let changes = starts.windows(2).filter(|w| w[0] != w[1]).count();
        assert!((2..=8).contains(&changes), "{changes} of {}", starts.len());
    }

    #[test]
    fn fit_keeps_newest_and_starts_with_user() {
        let turns: Vec<(bool, String)> = (0..200).map(|i| (i % 2 == 0, format!("message number {i} {}", "x".repeat(100)))).collect();
        let m = fit_messages("sys", &turns, 4096, 512, );
        assert_eq!(m[0].role, "system");
        assert_eq!(m[1].role, "user");
        assert!(m.last().unwrap().content.contains("message number 199"));
        let total: usize = m.iter().map(|x| x.content.len()).sum();
        assert!(total < ((4096 - 512 - 64) as f64 * 3.5) as usize + 200);
    }

    #[test]
    fn catalog_files() {
        let m = device_model("qwen3.5-2b").unwrap();
        assert_eq!(m.file(), "Qwen_Qwen3.5-2B-Q4_K_M.gguf");
        assert_eq!(m.vision_file(), Some("mmproj-Qwen_Qwen3.5-2B-f16.gguf"));
    }
}
