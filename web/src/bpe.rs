//! Byte-level BPE tokenizer read from a GGUF model file (Qwen 2.5, Llama 3.2),
//! so no separate tokenizer download is needed.

use std::collections::HashMap;

use candle_core::quantized::gguf_file::{Content, Value};

/// GPT-2's byte ↔ printable character table.
fn byte_chars() -> [char; 256] {
    let mut table = ['\0'; 256];
    let mut n = 0u32;
    for b in 0..256u32 {
        let printable = (33..=126).contains(&b) || (161..=172).contains(&b) || (174..=255).contains(&b);
        table[b as usize] = if printable {
            char::from_u32(b).unwrap()
        } else {
            let c = char::from_u32(256 + n).unwrap();
            n += 1;
            c
        };
    }
    table
}

pub struct Bpe {
    vocab: HashMap<String, u32>,
    tokens: Vec<String>,
    ranks: HashMap<(String, String), usize>,
    /// Control tokens (like <|im_start|>) written as-is in the prompt.
    specials: Vec<(String, u32)>,
    special_ids: std::collections::HashSet<u32>,
    split: fancy_regex::Regex,
    to_char: [char; 256],
    to_byte: HashMap<char, u8>,
    cache: std::cell::RefCell<HashMap<String, Vec<u32>>>,
}

const QWEN2_SPLIT: &str = r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";
const LLAMA3_SPLIT: &str = r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}{1,3}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";

fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a.iter().map(|x| x.to_string().map(|s| s.clone()).unwrap_or_default()).collect(),
        _ => vec![],
    }
}

impl Bpe {
    pub fn from_gguf(ct: &Content) -> Result<Bpe, String> {
        let tokens = strings(ct.metadata.get("tokenizer.ggml.tokens"));
        if tokens.is_empty() {
            return Err("This model file has no tokenizer.".into());
        }
        let merges = strings(ct.metadata.get("tokenizer.ggml.merges"));
        let types: Vec<i64> = match ct.metadata.get("tokenizer.ggml.token_type") {
            Some(Value::Array(a)) => a.iter().map(|x| x.to_i32().map(|v| v as i64).unwrap_or(1)).collect(),
            _ => vec![],
        };
        let pre = ct.metadata.get("tokenizer.ggml.pre").and_then(|v| v.to_string().ok()).cloned().unwrap_or_default();
        let pattern = if pre.contains("llama") { LLAMA3_SPLIT } else { QWEN2_SPLIT };
        let vocab: HashMap<String, u32> = tokens.iter().enumerate().map(|(i, t)| (t.clone(), i as u32)).collect();
        let ranks = merges
            .iter()
            .enumerate()
            .filter_map(|(i, m)| m.split_once(' ').map(|(a, b)| ((a.to_string(), b.to_string()), i)))
            .collect();
        let mut specials: Vec<(String, u32)> = types
            .iter()
            .enumerate()
            .filter(|(_, t)| **t == 3 || **t == 4)
            .map(|(i, _)| (tokens[i].clone(), i as u32))
            .filter(|(s, _)| !s.is_empty())
            .collect();
        // Longest first, so "<|im_start|>" wins over shorter matches.
        specials.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        let special_ids = specials.iter().map(|(_, i)| *i).collect();
        let to_char = byte_chars();
        let to_byte = to_char.iter().enumerate().map(|(b, c)| (*c, b as u8)).collect();
        Ok(Bpe {
            vocab,
            tokens,
            ranks,
            specials,
            special_ids,
            split: fancy_regex::Regex::new(pattern).map_err(|e| e.to_string())?,
            to_char,
            to_byte,
            cache: Default::default(),
        })
    }

    pub fn id(&self, token: &str) -> Option<u32> {
        self.vocab.get(token).copied()
    }

    fn bpe_word(&self, word: &str) -> Vec<u32> {
        if let Some(ids) = self.cache.borrow().get(word) {
            return ids.clone();
        }
        let mut parts: Vec<String> = word.bytes().map(|b| self.to_char[b as usize].to_string()).collect();
        while parts.len() > 1 {
            let mut best: Option<(usize, usize)> = None;
            for i in 0..parts.len() - 1 {
                if let Some(&r) = self.ranks.get(&(parts[i].clone(), parts[i + 1].clone())) {
                    if best.map(|(br, _)| r < br).unwrap_or(true) {
                        best = Some((r, i));
                    }
                }
            }
            let Some((_, i)) = best else { break };
            let merged = format!("{}{}", parts[i], parts[i + 1]);
            parts[i] = merged;
            parts.remove(i + 1);
        }
        let mut ids = Vec::with_capacity(parts.len());
        for p in &parts {
            match self.vocab.get(p) {
                Some(&id) => ids.push(id),
                None => {
                    // Fall back to single bytes.
                    for c in p.chars() {
                        if let Some(&id) = self.vocab.get(&c.to_string()) {
                            ids.push(id);
                        }
                    }
                }
            }
        }
        if word.len() < 64 {
            self.cache.borrow_mut().insert(word.to_string(), ids.clone());
        }
        ids
    }

    fn encode_plain(&self, text: &str, out: &mut Vec<u32>) {
        for m in self.split.find_iter(text) {
            let Ok(m) = m else { continue };
            out.extend(self.bpe_word(m.as_str()));
        }
    }

    /// Text to token ids; control tokens in the text become their ids.
    pub fn encode(&self, text: &str) -> Vec<u32> {
        let mut out = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            // The earliest special token in the rest.
            let next = self
                .specials
                .iter()
                .filter_map(|(s, id)| rest.find(s.as_str()).map(|p| (p, s.len(), *id)))
                .min_by_key(|(p, len, _)| (*p, usize::MAX - *len));
            match next {
                Some((p, len, id)) => {
                    self.encode_plain(&rest[..p], &mut out);
                    out.push(id);
                    rest = &rest[p + len..];
                }
                None => {
                    self.encode_plain(rest, &mut out);
                    break;
                }
            }
        }
        out
    }

    /// The bytes of one token (control tokens give nothing).
    pub fn token_bytes(&self, id: u32) -> Vec<u8> {
        if self.special_ids.contains(&id) {
            return vec![];
        }
        match self.tokens.get(id as usize) {
            Some(t) => t.chars().filter_map(|c| self.to_byte.get(&c).copied()).collect(),
            None => vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_table_round_trips() {
        let t = byte_chars();
        let mut seen = std::collections::HashSet::new();
        for c in t {
            assert!(seen.insert(c));
        }
        assert_eq!(t[b'a' as usize], 'a');
        assert_eq!(t[b' ' as usize], 'Ġ');
    }
}
