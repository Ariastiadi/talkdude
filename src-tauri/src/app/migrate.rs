//! Moving data from talkdude 1.x (IndexedDB "LumiAI", read by the screen on
//! first start) into the Rust side: chats, providers and keys, memory,
//! characters, persona and settings. Safe to run twice.

use serde::Serialize;
use serde_json::Value;

use talkdude_core::characters::{Character, Persona};
use talkdude_core::memory::Note;
use talkdude_core::web::Source;
use talkdude_core::{presets, Conversation, FileText, Image, Message, Provider, ProviderKind, Role};

use super::store::Store;
use super::Settings;

#[derive(Serialize, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    pub conversations: usize,
    pub messages: usize,
    pub providers: usize,
    pub notes: usize,
    pub characters: usize,
}

fn setting<'a>(settings: &'a [Value], key: &str) -> Option<&'a Value> {
    settings.iter().find(|s| s["key"] == key).map(|s| &s["value"])
}

fn str_of(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

/// 1.x model ids: Gemini models had no provider part.
fn model_id(m: &str) -> String {
    if m.is_empty() || m.contains("::") {
        m.to_string()
    } else {
        format!("gemini::{m}")
    }
}

pub struct Imported {
    pub summary: ImportSummary,
    /// (provider id, key) pairs to store in the key store.
    pub keys: Vec<(String, String)>,
}

pub fn import(s: &Store, data: &Value) -> rusqlite::Result<Imported> {
    let empty = vec![];
    let settings = data["settings"].as_array().unwrap_or(&empty);
    let mut sum = ImportSummary::default();
    let mut keys = Vec::new();

    // Providers and keys.
    let gemini_key = setting(settings, "gemini_api_key").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    let has_gemini = s.provider("gemini")?.is_some();
    if !gemini_key.is_empty() && !has_gemini {
        let p = presets::preset("gemini").unwrap();
        s.save_provider(&Provider {
            id: "gemini".into(),
            kind: ProviderKind::Gemini,
            name: "Google Gemini".into(),
            base_url: p.base_url.into(),
            models: p.models.iter().map(|m| m.to_string()).collect(),
            has_key: false,
        })?;
        keys.push(("gemini".to_string(), gemini_key.to_string()));
        sum.providers += 1;
    }
    if let Some(list) = setting(settings, "talkdude_providers").and_then(|v| v.as_array()) {
        for p in list {
            let kind = match p["type"].as_str() {
                Some("anthropic") => ProviderKind::Anthropic,
                Some("gemini") => ProviderKind::Gemini,
                Some("openai") => ProviderKind::Openai,
                _ => continue, // "local" (on-device) is built in now
            };
            let id = str_of(p, "id");
            if id.is_empty() || id.contains("::") || s.provider(&id)?.is_some() {
                continue;
            }
            let base = str_of(p, "baseUrl");
            let Ok(base_url) = super::check_base_url(&base) else { continue };
            s.save_provider(&Provider {
                id: id.clone(),
                kind,
                name: str_of(p, "name"),
                base_url,
                models: p["models"].as_array().map(|a| a.iter().filter_map(|m| m.as_str().map(String::from)).collect()).unwrap_or_default(),
                has_key: false,
            })?;
            let key = str_of(p, "apiKey");
            if !key.trim().is_empty() {
                keys.push((id, key.trim().to_string()));
            }
            sum.providers += 1;
        }
    }

    // Settings, persona, default instructions.
    let mut st: Settings = s.setting("settings")?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    if let Some(t) = setting(settings, "talkdude_theme").and_then(|v| v.as_str()) {
        if ["system", "dark", "light"].contains(&t) {
            st.theme = t.into();
        }
    }
    if let Some(m) = setting(settings, "talkdude_selected_model").and_then(|v| v.as_str()) {
        if st.selected_model.is_empty() {
            st.selected_model = model_id(m);
        }
    }
    if let Some(b) = setting(settings, "talkdude_learning").and_then(|v| v.as_bool()) {
        st.learning = b;
    }
    if st.system_prompt.trim().is_empty() {
        let defaults: Vec<String> = data["customInstructions"]
            .as_array()
            .map(|a| a.iter().filter(|c| c["isDefault"].as_bool() == Some(true)).map(|c| str_of(c, "content")).filter(|c| !c.trim().is_empty()).collect())
            .unwrap_or_default();
        if !defaults.is_empty() {
            st.system_prompt = defaults.join("\n\n");
        }
    }
    s.set_setting("settings", &serde_json::to_string(&st).unwrap_or_default())?;
    if let Some(p) = setting(settings, "talkdude_persona") {
        let persona = Persona { name: str_of(p, "name"), description: str_of(p, "description") };
        if s.setting("persona")?.is_none() && (!persona.name.is_empty() || !persona.description.is_empty()) {
            s.set_setting("persona", &serde_json::to_string(&persona).unwrap_or_default())?;
        }
    }

    // Memory notes.
    if let Some(list) = setting(settings, "talkdude_learned_notes").and_then(|v| v.as_array()) {
        let have: std::collections::HashSet<String> = s.notes()?.into_iter().map(|n| n.id).collect();
        for n in list {
            let id = str_of(n, "id");
            let text = str_of(n, "text");
            if id.is_empty() || text.trim().is_empty() || have.contains(&id) {
                continue;
            }
            s.put_note(&Note {
                id,
                text,
                created: n["createdAt"].as_i64().unwrap_or(0),
                updated: n["updatedAt"].as_i64().unwrap_or(0),
                uses: n["uses"].as_u64().unwrap_or(0) as u32,
            })?;
            sum.notes += 1;
        }
    }

    // Characters (custom ones and edited built-ins).
    if let Some(list) = data["characters"].as_array() {
        let have: std::collections::HashSet<String> = s.stored_characters()?.into_iter().map(|c| c.id).collect();
        for c in list {
            let id = str_of(c, "id");
            if id.is_empty() || have.contains(&id) {
                continue;
            }
            let built_in = c["builtIn"].as_bool().unwrap_or(false);
            let mut personality = str_of(c, "personality");
            let quick: Vec<String> = [
                c["traits"].as_array().filter(|a| !a.is_empty()).map(|a| format!("Personality: {}.", a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ").to_lowercase())),
                c["relation"].as_str().filter(|r| !r.trim().is_empty()).map(|r| format!("{{{{char}}}} is {{{{user}}}}'s {}.", r.trim().to_lowercase())),
                c["style"].as_array().filter(|a| !a.is_empty()).map(|a| format!("Writing style: {}.", a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ").to_lowercase())),
            ]
            .into_iter()
            .flatten()
            .collect();
            if !quick.is_empty() {
                personality = format!("{}\n{}", quick.join(" "), personality).trim().to_string();
            }
            s.put_character(&Character {
                id,
                name: str_of(c, "name"),
                avatar: str_of(c, "avatar"),
                tagline: str_of(c, "tagline"),
                personality,
                scenario: str_of(c, "scenario"),
                greeting: str_of(c, "greeting"),
                example_dialogue: str_of(c, "exampleDialogue"),
                tags: c["tags"].as_array().map(|a| a.iter().filter_map(|t| t.as_str().map(String::from)).collect()).unwrap_or_default(),
                built_in,
                customized: built_in,
                updated: c["updatedAt"].as_i64().unwrap_or(0),
            })?;
            sum.characters += 1;
        }
    }

    // Conversations and messages.
    let mut msgs_by_conv: std::collections::HashMap<String, Vec<&Value>> = std::collections::HashMap::new();
    if let Some(list) = data["messages"].as_array() {
        for m in list {
            msgs_by_conv.entry(str_of(m, "conversationId")).or_default().push(m);
        }
    }
    if let Some(list) = data["conversations"].as_array() {
        for c in list {
            let id = str_of(c, "id");
            if id.is_empty() || s.conversation(&id)?.is_some() {
                continue;
            }
            let conv = Conversation {
                id: id.clone(),
                title: { let t = str_of(c, "title"); if t.trim().is_empty() { "New chat".into() } else { t } },
                model: model_id(&str_of(c, "model")),
                created: c["createdAt"].as_i64().unwrap_or(0),
                updated: c["updatedAt"].as_i64().unwrap_or(0),
                character_id: c["characterId"].as_str().map(String::from),
                pinned: c["pinned"].as_i64().unwrap_or(0) > 0,
            };
            s.insert_conversation(&conv)?;
            sum.conversations += 1;
            let mut ms = msgs_by_conv.remove(&id).unwrap_or_default();
            ms.sort_by_key(|m| m["createdAt"].as_i64().unwrap_or(0));
            for m in ms {
                let mut msg = Message {
                    id: str_of(m, "id"),
                    conversation_id: id.clone(),
                    role: if m["role"] == "model" { Role::Model } else { Role::User },
                    text: String::new(),
                    thinking: String::new(),
                    images: vec![],
                    error: None,
                    created: m["createdAt"].as_i64().unwrap_or(0),
                    files: vec![],
                    sources: vec![],
                    variants: vec![],
                    variant: 0,
                };
                for p in m["parts"].as_array().unwrap_or(&empty) {
                    match p["type"].as_str() {
                        Some("text") => msg.text.push_str(p["text"].as_str().unwrap_or("")),
                        Some("thinking") => msg.thinking.push_str(p["text"].as_str().unwrap_or("")),
                        Some("inlineData") => {
                            let mime = str_of(p, "mimeType");
                            if mime.starts_with("image/") {
                                msg.images.push(Image { mime, data: str_of(p, "data") });
                            }
                        }
                        Some("fileText") => msg.files.push(FileText {
                            name: str_of(p, "name"),
                            text: str_of(p, "text"),
                            truncated: p["truncated"].as_bool().unwrap_or(false),
                        }),
                        Some("searchGrounding") => {
                            for src in p["sources"].as_array().unwrap_or(&empty) {
                                msg.sources.push(Source { url: str_of(src, "uri"), title: str_of(src, "title") });
                            }
                        }
                        _ => {}
                    }
                }
                if msg.text.is_empty() && msg.images.is_empty() && msg.files.is_empty() {
                    continue;
                }
                if msg.created == 0 {
                    msg.created = conv.created;
                }
                s.add_message(msg)?;
                sum.messages += 1;
            }
            // add_message moves "updated" forward; keep the original order of chats.
            s.set_updated(&conv.id, conv.updated)?;
        }
    }
    Ok(Imported { summary: sum, keys })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_a_v1_dump_once() {
        let s = Store::open_in_memory().unwrap();
        let data = serde_json::json!({
            "settings": [
                {"key": "gemini_api_key", "value": " AIzaTest "},
                {"key": "talkdude_providers", "value": [
                    {"id": "p1", "type": "openai", "name": "Groq", "baseUrl": "https://api.groq.com/openai/v1", "apiKey": "gsk_1", "models": ["llama"]},
                    {"id": "device", "type": "local", "name": "On-device", "baseUrl": "", "apiKey": "", "models": []},
                    {"id": "bad", "type": "openai", "name": "Bad", "baseUrl": "http://evil.example", "apiKey": "x", "models": []}
                ]},
                {"key": "talkdude_theme", "value": "dark"},
                {"key": "talkdude_selected_model", "value": "gemini-3.1-flash-lite"},
                {"key": "talkdude_persona", "value": {"name": "Ari", "description": "Komisaris"}},
                {"key": "talkdude_learned_notes", "value": [{"id": "n1", "text": "The user likes kopi", "createdAt": 1, "updatedAt": 2, "uses": 3}]}
            ],
            "customInstructions": [{"content": "Be brief.", "isDefault": true}],
            "characters": [{"id": "c1", "name": "Bob", "avatar": "🙂", "personality": "nice", "traits": ["Cheerful"], "greeting": "Hi", "tags": []}],
            "conversations": [{"id": "conv1", "title": "Hello", "model": "p1::llama", "createdAt": 10, "updatedAt": 20, "pinned": 5}],
            "messages": [
                {"id": "m2", "conversationId": "conv1", "role": "model", "createdAt": 12, "parts": [
                    {"type": "thinking", "text": "hmm"}, {"type": "text", "text": "Hi there"},
                    {"type": "searchGrounding", "queries": [], "sources": [{"uri": "https://a.com", "title": "A"}]}]},
                {"id": "m1", "conversationId": "conv1", "role": "user", "createdAt": 11, "parts": [
                    {"type": "text", "text": "Hello"}, {"type": "inlineData", "mimeType": "image/png", "data": "QUJD"},
                    {"type": "fileText", "name": "a.txt", "mimeType": "text/plain", "text": "file"}]}
            ]
        });
        let r = import(&s, &data).unwrap();
        assert_eq!(r.summary, ImportSummary { conversations: 1, messages: 2, providers: 2, notes: 1, characters: 1 });
        assert_eq!(r.keys, vec![("gemini".to_string(), "AIzaTest".to_string()), ("p1".to_string(), "gsk_1".to_string())]);
        let m = s.messages("conv1").unwrap();
        assert_eq!(m[0].text, "Hello");
        assert_eq!(m[0].images.len(), 1);
        assert_eq!(m[0].files[0].name, "a.txt");
        assert_eq!(m[1].thinking, "hmm");
        assert_eq!(m[1].sources[0].url, "https://a.com");
        let c = s.conversation("conv1").unwrap().unwrap();
        assert!(c.pinned);
        assert_eq!(c.updated, 20);
        let st: Settings = serde_json::from_str(&s.setting("settings").unwrap().unwrap()).unwrap();
        assert_eq!(st.theme, "dark");
        assert_eq!(st.selected_model, "gemini::gemini-3.1-flash-lite");
        assert_eq!(st.system_prompt, "Be brief.");
        assert!(s.stored_characters().unwrap()[0].personality.starts_with("Personality: cheerful."));
        // Second run adds nothing.
        let again = import(&s, &data).unwrap();
        assert_eq!(again.summary, ImportSummary::default());
    }
}
