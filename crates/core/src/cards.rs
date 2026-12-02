//! Character Card V2/V3 (SillyTavern, Chub) import and export, and chat export.

use base64::Engine as _;
use serde_json::{json, Value};

use crate::characters::Character;
use crate::types::{Conversation, Message, Role};

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

/// Reads the "chara" (V2) or "ccv3" (V3) text chunk of a character-card PNG.
pub fn png_card(bytes: &[u8]) -> Option<Value> {
    const SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    if bytes.len() < 8 || bytes[..8] != SIG {
        return None;
    }
    let mut pos = 8;
    let mut found: Option<String> = None;
    while pos + 8 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]) as usize;
        let kind = &bytes[pos + 4..pos + 8];
        let end = (pos + 8).checked_add(len)?;
        if end > bytes.len() {
            break;
        }
        if kind == b"tEXt" {
            let chunk = &bytes[pos + 8..end];
            if let Some(nul) = chunk.iter().position(|&b| b == 0) {
                let key = String::from_utf8_lossy(&chunk[..nul]);
                if key == "chara" || key == "ccv3" {
                    found = Some(chunk[nul + 1..].iter().map(|&b| b as char).collect());
                    if key == "ccv3" {
                        break;
                    }
                }
            }
        }
        if kind == b"IEND" {
            break;
        }
        pos = end + 4;
    }
    let raw = base64::engine::general_purpose::STANDARD.decode(found?.trim()).ok()?;
    serde_json::from_slice(&raw).ok()
}

/// A character from a card file (JSON or PNG). `avatar` replaces the card's own.
pub fn import_card(file_name: &str, bytes: &[u8], avatar: Option<String>) -> Result<Character, String> {
    let lower = file_name.to_ascii_lowercase();
    let json: Value = if lower.ends_with(".png") || bytes.starts_with(&[137, 80, 78, 71]) {
        png_card(bytes).ok_or("This PNG has no character card inside.")?
    } else {
        serde_json::from_slice(bytes).map_err(|_| "This file is not a character card (JSON or PNG).".to_string())?
    };
    let d = if json.get("data").map(|d| d.is_object()).unwrap_or(false) { &json["data"] } else { &json };
    let name = s(d, "name");
    if name.trim().is_empty() && s(d, "first_mes").is_empty() && s(d, "description").is_empty() {
        return Err("This file is not a character card.".into());
    }
    let td = &d["extensions"]["talkdude"];
    let personality = [s(d, "description"), s(d, "personality")]
        .into_iter()
        .filter(|x| !x.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let tagline = td["tagline"]
        .as_str()
        .map(String::from)
        .unwrap_or_else(|| s(d, "creator_notes").lines().next().unwrap_or("").chars().take(60).collect());
    let example = s(d, "mes_example").replace("<START>", "").trim().to_string();
    Ok(Character {
        id: String::new(),
        name: if name.trim().is_empty() { "Unnamed".into() } else { name.trim().chars().take(60).collect() },
        avatar: avatar.or_else(|| td["avatar"].as_str().map(String::from)).unwrap_or_else(|| "🙂".into()),
        tagline,
        personality,
        scenario: s(d, "scenario"),
        greeting: s(d, "first_mes"),
        example_dialogue: example,
        tags: d["tags"].as_array().map(|a| a.iter().filter_map(|t| t.as_str().map(String::from)).take(8).collect()).unwrap_or_default(),
        traits: td["traits"].as_array().map(|a| a.iter().filter_map(|t| t.as_str().map(String::from)).take(6).collect()).unwrap_or_default(),
        relation: td["relation"].as_str().unwrap_or("").to_string(),
        style: td["style"].as_array().map(|a| a.iter().filter_map(|t| t.as_str().map(String::from)).take(8).collect()).unwrap_or_default(),
        built_in: false,
        customized: false,
        updated: 0,
    })
}

/// A Character Card V2 JSON for a character.
pub fn export_card(c: &Character) -> String {
    let description = [crate::characters::quick_profile(c, "{{user}}"), c.personality.clone()]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let card = json!({
        "spec": "chara_card_v2",
        "spec_version": "2.0",
        "data": {
            "name": c.name,
            "description": description,
            "personality": "",
            "scenario": c.scenario,
            "first_mes": c.greeting,
            "mes_example": if c.example_dialogue.is_empty() { String::new() } else { format!("<START>\n{}", c.example_dialogue) },
            "creator_notes": c.tagline,
            "system_prompt": "",
            "post_history_instructions": "",
            "alternate_greetings": [],
            "tags": c.tags,
            "creator": "talkdude",
            "character_version": "1",
            "extensions": { "talkdude": { "avatar": c.avatar, "tagline": c.tagline, "traits": c.traits, "relation": c.relation, "style": c.style } }
        }
    });
    serde_json::to_string_pretty(&card).unwrap_or_default()
}

/// A safe file name from a title.
pub fn file_name(title: &str, ext: &str) -> String {
    let clean: String = title
        .chars()
        .map(|c| if "\\/:*?\"<>|\n\r\t".contains(c) { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let clean: String = clean.chars().take(60).collect();
    format!("{}.{ext}", if clean.is_empty() { "talkdude" } else { clean.as_str() })
}

/// A chat as Markdown.
pub fn chat_markdown(c: &Conversation, messages: &[Message], ai_name: &str) -> String {
    let mut out = format!("# {}\n\n", c.title);
    for m in messages {
        let who = if m.role == Role::User { "You" } else { ai_name };
        out.push_str(&format!("**{who}:**\n\n"));
        for f in &m.files {
            out.push_str(&format!("_Attached: {}_\n\n", f.name));
        }
        if !m.images.is_empty() {
            out.push_str(&format!("_{} picture(s)_\n\n", m.images.len()));
        }
        if !m.text.trim().is_empty() {
            out.push_str(m.text.trim());
            out.push_str("\n\n");
        }
        if !m.sources.is_empty() {
            out.push_str("Sources:\n");
            for (i, s) in m.sources.iter().enumerate() {
                out.push_str(&format!("{}. [{}]({})\n", i + 1, s.title, s.url));
            }
            out.push('\n');
        }
        out.push_str("---\n\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_with(key: &str, payload: &str) -> Vec<u8> {
        let mut v = vec![137, 80, 78, 71, 13, 10, 26, 10];
        let mut chunk = key.as_bytes().to_vec();
        chunk.push(0);
        chunk.extend(base64::engine::general_purpose::STANDARD.encode(payload).bytes());
        v.extend((chunk.len() as u32).to_be_bytes());
        v.extend(b"tEXt");
        v.extend(&chunk);
        v.extend([0, 0, 0, 0]);
        v.extend([0, 0, 0, 0]);
        v.extend(b"IEND");
        v.extend([0, 0, 0, 0]);
        v
    }

    #[test]
    fn json_and_png_cards() {
        let card = r#"{"spec":"chara_card_v2","data":{"name":"Mira","description":"A pirate.","personality":"Bold","first_mes":"Ahoy!","mes_example":"<START>\n{{char}}: Arr","tags":["fun"],"creator_notes":"Sky pirate\nmore"}}"#;
        let c = import_card("mira.json", card.as_bytes(), None).unwrap();
        assert_eq!(c.name, "Mira");
        assert_eq!(c.personality, "A pirate.\n\nBold");
        assert_eq!(c.example_dialogue, "{{char}}: Arr");
        assert_eq!(c.tagline, "Sky pirate");
        let p = import_card("mira.png", &png_with("chara", card), Some("data:image/webp;base64,AA".into())).unwrap();
        assert_eq!(p.greeting, "Ahoy!");
        assert!(p.avatar.starts_with("data:image/webp"));
        assert!(import_card("x.png", &png_with("other", card), None).is_err());
        assert!(import_card("x.json", b"{}", None).is_err());
        let again = import_card("e.json", export_card(&c).as_bytes(), None).unwrap();
        assert_eq!((again.name, again.greeting), (c.name.clone(), c.greeting.clone()));
    }

    #[test]
    fn names() {
        assert_eq!(file_name("a/b: c?", "md"), "a b c.md");
        assert_eq!(file_name("  ", "json"), "talkdude.json");
    }
}
