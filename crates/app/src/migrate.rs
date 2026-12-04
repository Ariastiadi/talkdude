//! Moving data from talkdude 1.x (IndexedDB "LumiAI", read by the screen on
//! first start) into the Rust side: chats, providers and keys, memory,
//! characters, persona and settings, pinned memories, archived chats, answer
//! versions and edited-message versions. Safe to run twice.

use serde::Serialize;
use serde_json::Value;

use talkdude_core::characters::{Character, Persona};
use talkdude_core::memory::Note;
use talkdude_core::web::Source;
use talkdude_core::{presets, Conversation, FileText, Image, Message, PinnedMemory, Provider, ProviderKind, Role, Variant};

use crate::settings::{Instruction, Settings};
use crate::store::Store;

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

/// Text, thinking, pictures, sources and code of 1.x message parts.
struct Parts {
    text: String,
    thinking: String,
    images: Vec<Image>,
    files: Vec<FileText>,
    sources: Vec<Source>,
}

fn parts_of(parts: &Value) -> Parts {
    let empty = vec![];
    let mut out = Parts { text: String::new(), thinking: String::new(), images: vec![], files: vec![], sources: vec![] };
    for p in parts.as_array().unwrap_or(&empty) {
        match p["type"].as_str() {
            Some("text") => out.text.push_str(p["text"].as_str().unwrap_or("")),
            Some("thinking") => out.thinking.push_str(p["text"].as_str().unwrap_or("")),
            Some("inlineData") => {
                let mime = str_of(p, "mimeType");
                if mime.starts_with("image/") {
                    out.images.push(Image { mime, data: str_of(p, "data"), ..Default::default() });
                }
            }
            Some("fileText") => out.files.push(FileText {
                name: str_of(p, "name"),
                text: str_of(p, "text"),
                truncated: p["truncated"].as_bool().unwrap_or(false),
                native: false,
            }),
            Some("searchGrounding") => {
                for src in p["sources"].as_array().unwrap_or(&empty) {
                    out.sources.push(Source { url: str_of(src, "uri"), title: str_of(src, "title") });
                }
            }
            // Gemini's code and its result, shown the way talkdude 2 shows them.
            Some("executableCode") => {
                let lang = p["language"].as_str().unwrap_or("python").to_ascii_lowercase();
                out.text.push_str(&format!("\n\n```{lang}\n{}\n```\n", p["code"].as_str().unwrap_or("").trim_end()));
            }
            Some("codeExecutionResult") => {
                let label = if p["outcome"].as_str().map(|o| o.contains("OK")).unwrap_or(true) { "output" } else { "error" };
                out.text.push_str(&format!("\n```{label}\n{}\n```\n\n", p["output"].as_str().unwrap_or("").trim_end()));
            }
            _ => {}
        }
    }
    out.text = out.text.trim().to_string();
    out
}

/// Versions of a chat after edited messages: (group, index) → 1.x snapshot.
struct Branches<'a> {
    snapshots: std::collections::HashMap<String, Vec<(usize, &'a Value)>>,
}

impl<'a> Branches<'a> {
    fn new(data: &'a Value) -> Self {
        let mut snapshots: std::collections::HashMap<String, Vec<(usize, &'a Value)>> = std::collections::HashMap::new();
        if let Some(list) = data["messageBranches"].as_array() {
            for b in list {
                let g = str_of(b, "branchGroupId");
                if !g.is_empty() {
                    snapshots.entry(g).or_default().push((b["branchIndex"].as_u64().unwrap_or(0) as usize, &b["snapshot"]));
                }
            }
        }
        for v in snapshots.values_mut() {
            v.sort_by_key(|(i, _)| *i);
        }
        Branches { snapshots }
    }

    /// Which version a message shown at a branch point is: the saved one that
    /// starts with it, or else the newest (not saved yet).
    fn index_of(&self, group: &str, message_id: &str) -> usize {
        let Some(list) = self.snapshots.get(group) else { return 0 };
        for (i, snap) in list {
            if snap.as_array().and_then(|a| a.first()).map(|m| str_of(m, "id")) == Some(message_id.to_string()) {
                return *i;
            }
        }
        list.iter().map(|(i, _)| i + 1).max().unwrap_or(0)
    }
}

/// A 1.x message as a talkdude 2 message (None when there is nothing in it).
fn message_of(m: &Value, conversation_id: &str, fallback_created: i64, branches: &Branches) -> Option<Message> {
    let p = parts_of(&m["parts"]);
    let id = str_of(m, "id");
    let group = str_of(m, "branchGroupId");
    let mut msg = Message {
        id: id.clone(),
        conversation_id: conversation_id.to_string(),
        role: if m["role"] == "model" { Role::Model } else { Role::User },
        text: p.text,
        thinking: p.thinking,
        images: p.images,
        error: None,
        created: m["createdAt"].as_i64().filter(|c| *c > 0).unwrap_or(fallback_created),
        files: p.files,
        sources: p.sources,
        variants: vec![],
        variant: 0,
        branch: String::new(),
        branch_index: 0,
        branch_count: 0,
    };
    // Earlier answers ("swipes") become versions (‹ 1/2 ›).
    if let Some(swipes) = m["swipes"].as_array().filter(|s| s.len() > 1) {
        msg.variants = swipes
            .iter()
            .map(|sw| {
                let q = parts_of(sw);
                Variant { text: q.text, thinking: q.thinking, sources: q.sources, error: None, images: q.images }
            })
            .collect();
        msg.variant = (m["swipeIndex"].as_u64().unwrap_or(swipes.len() as u64 - 1) as usize).min(msg.variants.len() - 1);
    }
    if !group.is_empty() {
        msg.branch_index = branches.index_of(&group, &id);
        msg.branch = group;
    }
    if msg.text.is_empty() && msg.images.is_empty() && msg.files.is_empty() && msg.variants.is_empty() {
        return None;
    }
    Some(msg)
}

/// Saves the 1.x versions of a chat after its edited messages.
fn import_branches(s: &Store, conversation_id: &str, branches: &Branches, fallback_created: i64) -> rusqlite::Result<()> {
    for (group, list) in &branches.snapshots {
        for (idx, snap) in list {
            let Some(arr) = snap.as_array() else { continue };
            if arr.first().map(|m| str_of(m, "conversationId")) != Some(conversation_id.to_string()) {
                continue;
            }
            let mut msgs: Vec<Message> = arr.iter().filter_map(|m| message_of(m, conversation_id, fallback_created, branches)).collect();
            if let Some(first) = msgs.first_mut() {
                first.branch = group.clone();
                first.branch_index = *idx;
            } else {
                continue;
            }
            s.put_branch_raw(group, *idx, conversation_id, &serde_json::to_string(&msgs).unwrap_or_else(|_| "[]".into()))?;
        }
    }
    Ok(())
}

fn memories_of(c: &Value) -> Vec<PinnedMemory> {
    c["memories"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    let text = str_of(m, "text");
                    (!text.trim().is_empty()).then(|| PinnedMemory {
                        id: { let id = str_of(m, "id"); if id.is_empty() { crate::store::new_id() } else { id } },
                        text,
                        created: m["createdAt"].as_i64().unwrap_or(0),
                    })
                })
                .take(talkdude_core::MAX_PINNED)
                .collect()
        })
        .unwrap_or_default()
}

pub fn import(s: &Store, data: &Value) -> rusqlite::Result<Imported> {
    import_with(s, data, false, false)
}

/// For data moved by talkdude 2.0.5: only the Tools of each chat (nothing else
/// is touched, so pins or archive changed since stay as they are).
pub fn import_tools(s: &Store, data: &Value) -> rusqlite::Result<Imported> {
    import_with(s, data, true, true)
}

/// For data moved before talkdude 2.0.5: adds only what that move left out
/// (pinned memories, archived chats, answer versions, versions after edited
/// messages, custom instructions) to chats that are still here.
pub fn import_extras(s: &Store, data: &Value) -> rusqlite::Result<Imported> {
    import_with(s, data, true, false)
}

fn import_with(s: &Store, data: &Value, extras_only: bool, tools_only: bool) -> rusqlite::Result<Imported> {
    let empty = vec![];
    let settings = data["settings"].as_array().unwrap_or(&empty);
    let mut sum = ImportSummary::default();
    let mut keys = Vec::new();

    // Providers and keys.
    let gemini_key = setting(settings, "gemini_api_key").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    let has_gemini = s.provider("gemini")?.is_some();
    if !extras_only && !gemini_key.is_empty() && !has_gemini {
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
    if let Some(list) = setting(settings, "talkdude_providers").and_then(|v| v.as_array()).filter(|_| !extras_only) {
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
            let Ok(base_url) = crate::settings::check_base_url(&base) else { continue };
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
    if let Some(t) = setting(settings, "talkdude_theme").and_then(|v| v.as_str()).filter(|_| !extras_only) {
        if ["system", "dark", "light"].contains(&t) {
            st.theme = t.into();
        }
    }
    if let Some(m) = setting(settings, "talkdude_selected_model").and_then(|v| v.as_str()).filter(|_| !extras_only) {
        if st.selected_model.is_empty() {
            st.selected_model = model_id(m);
        }
    }
    if let Some(b) = setting(settings, "talkdude_learning").and_then(|v| v.as_bool()).filter(|_| !extras_only) {
        st.learning = b;
    }
    // Custom instructions: each one stays, switched on when it was in use.
    if st.instructions.is_empty() && !tools_only {
        st.instructions = data["customInstructions"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|c| !str_of(c, "content").trim().is_empty())
                    .map(|c| Instruction {
                        id: { let id = str_of(c, "id"); if id.is_empty() { crate::store::new_id() } else { id } },
                        text: str_of(c, "content").trim().chars().take(2000).collect(),
                        on: c["isDefault"].as_bool() == Some(true),
                    })
                    .take(30)
                    .collect()
            })
            .unwrap_or_default();
    }
    s.set_setting("settings", &serde_json::to_string(&st).unwrap_or_default())?;
    if let Some(p) = setting(settings, "talkdude_persona").filter(|_| !extras_only) {
        let persona = Persona { name: str_of(p, "name"), description: str_of(p, "description") };
        if s.setting("persona")?.is_none() && (!persona.name.is_empty() || !persona.description.is_empty()) {
            s.set_setting("persona", &serde_json::to_string(&persona).unwrap_or_default())?;
        }
    }

    // Memory notes.
    if let Some(list) = setting(settings, "talkdude_learned_notes").and_then(|v| v.as_array()).filter(|_| !extras_only) {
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
    if let Some(list) = data["characters"].as_array().filter(|_| !extras_only) {
        let have: std::collections::HashSet<String> = s.stored_characters()?.into_iter().map(|c| c.id).collect();
        for c in list {
            let id = str_of(c, "id");
            if id.is_empty() || have.contains(&id) {
                continue;
            }
            let built_in = c["builtIn"].as_bool().unwrap_or(false);
            let list_of = |k: &str| -> Vec<String> { c[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default() };
            s.put_character(&Character {
                id,
                name: str_of(c, "name"),
                avatar: str_of(c, "avatar"),
                tagline: str_of(c, "tagline"),
                personality: str_of(c, "personality"),
                traits: list_of("traits"),
                relation: str_of(c, "relation"),
                style: list_of("style"),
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
    let branches = Branches::new(data);
    let mut msgs_by_conv: std::collections::HashMap<String, Vec<&Value>> = std::collections::HashMap::new();
    if let Some(list) = data["messages"].as_array() {
        for m in list {
            msgs_by_conv.entry(str_of(m, "conversationId")).or_default().push(m);
        }
    }
    if let Some(list) = data["conversations"].as_array() {
        for c in list {
            let id = str_of(c, "id");
            if id.is_empty() {
                continue;
            }
            let created = c["createdAt"].as_i64().unwrap_or(0);
            if let Some(have) = s.conversation(&id)? {
                // Already moved: add what an earlier move left out, keep everything else.
                if c["archived"].as_bool() == Some(true) && !have.archived && !tools_only {
                    s.set_archived(&id, true)?;
                }
                if have.tools.is_none() && ["searchEnabled", "thinkingEnabled", "codeExecutionEnabled"].iter().any(|k| c[*k].as_bool() == Some(true)) {
                    s.set_tools(&id, &talkdude_core::ChatTools {
                        web: c["searchEnabled"].as_bool().unwrap_or(false),
                        think: c["thinkingEnabled"].as_bool().unwrap_or(false),
                        thinking_level: c["thinkingLevel"].as_str().filter(|l| ["low", "medium", "high"].contains(l)).unwrap_or("high").to_string(),
                        code_execution: c["codeExecutionEnabled"].as_bool().unwrap_or(false),
                    })?;
                }
                if tools_only {
                    continue;
                }
                if have.memories.is_empty() {
                    let mem = memories_of(c);
                    if !mem.is_empty() {
                        s.set_memories(&id, &mem)?;
                    }
                }
                for m in msgs_by_conv.remove(&id).unwrap_or_default() {
                    let Some(new) = message_of(m, &id, created, &branches) else { continue };
                    let Some(mut old) = s.message(&new.id)? else { continue };
                    if old.conversation_id != id {
                        continue;
                    }
                    if old.variants.is_empty() && !new.variants.is_empty() && old.role == Role::Model {
                        old.variants = new.variants.clone();
                        old.variant = new.variant;
                        s.update_answer(&old)?;
                    }
                    if old.branch.is_empty() && !new.branch.is_empty() {
                        s.set_branch(&old.id, &new.branch, new.branch_index)?;
                    }
                }
                import_branches(s, &id, &branches, created)?;
                continue;
            }
            if extras_only {
                continue; // removed in talkdude 2: stays removed
            }
            let conv = Conversation {
                id: id.clone(),
                title: { let t = str_of(c, "title"); if t.trim().is_empty() { "New chat".into() } else { t } },
                model: model_id(&str_of(c, "model")),
                created,
                updated: c["updatedAt"].as_i64().unwrap_or(0),
                character_id: c["characterId"].as_str().map(String::from),
                pinned: c["pinned"].as_i64().unwrap_or(0) > 0 && c["archived"].as_bool() != Some(true),
                archived: c["archived"].as_bool() == Some(true),
                memories: memories_of(c),
                // The Tools this chat had in talkdude 1.
                tools: Some(talkdude_core::ChatTools {
                    web: c["searchEnabled"].as_bool().unwrap_or(false) || c["urlContextEnabled"].as_bool().unwrap_or(false),
                    think: c["thinkingEnabled"].as_bool().unwrap_or(false),
                    thinking_level: c["thinkingLevel"].as_str().filter(|l| ["low", "medium", "high"].contains(l)).unwrap_or("high").to_string(),
                    code_execution: c["codeExecutionEnabled"].as_bool().unwrap_or(false),
                })
                .filter(|_| ["searchEnabled", "thinkingEnabled", "codeExecutionEnabled", "thinkingLevel"].iter().any(|k| !c[*k].is_null())),
            };
            s.insert_conversation(&conv)?;
            sum.conversations += 1;
            let mut ms = msgs_by_conv.remove(&id).unwrap_or_default();
            ms.sort_by_key(|m| m["createdAt"].as_i64().unwrap_or(0));
            for m in ms {
                let Some(msg) = message_of(m, &id, conv.created, &branches) else { continue };
                s.add_message(msg)?;
                sum.messages += 1;
            }
            import_branches(s, &id, &branches, conv.created)?;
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
        assert_eq!(st.system_prompt, "");
        assert_eq!((st.instructions[0].text.as_str(), st.instructions[0].on), ("Be brief.", true));
        let ch = &s.stored_characters().unwrap()[0];
        assert_eq!((ch.personality.as_str(), ch.traits.clone()), ("nice", vec!["Cheerful".to_string()]));
        // Second run adds nothing.
        let again = import(&s, &data).unwrap();
        assert_eq!(again.summary, ImportSummary::default());
    }

    #[test]
    fn keeps_pins_archive_versions_and_edits() {
        let data = serde_json::json!({
            "settings": [],
            "customInstructions": [{"id": "i1", "name": "Short", "content": "Be brief.", "isDefault": false}],
            "conversations": [{"id": "c1", "title": "T", "model": "gemini-3.1-flash-lite", "createdAt": 1, "updatedAt": 9,
                "archived": true, "pinned": 3, "memories": [{"id": "pm", "text": "Likes tea", "createdAt": 2}],
                "searchEnabled": true, "thinkingLevel": "low", "codeExecutionEnabled": true}],
            "messages": [
                {"id": "u1", "conversationId": "c1", "role": "user", "createdAt": 2, "parts": [{"type": "text", "text": "q"}]},
                {"id": "a1", "conversationId": "c1", "role": "model", "createdAt": 3, "swipeIndex": 1,
                 "parts": [{"type": "text", "text": "second"}],
                 "swipes": [[{"type": "text", "text": "first"}], [{"type": "text", "text": "second"}]]},
                {"id": "u2", "conversationId": "c1", "role": "user", "createdAt": 4, "branchGroupId": "g", "parts": [{"type": "text", "text": "edited"}]},
                {"id": "a2", "conversationId": "c1", "role": "model", "createdAt": 5, "parts": [
                    {"type": "executableCode", "language": "PYTHON", "code": "print(1)"},
                    {"type": "codeExecutionResult", "outcome": "OUTCOME_OK", "output": "1"}]}
            ],
            "messageBranches": [{"id": "b0", "conversationId": "c1", "branchGroupId": "g", "branchIndex": 0, "createdAt": 4, "snapshot": [
                {"id": "u2old", "conversationId": "c1", "role": "user", "createdAt": 4, "branchGroupId": "g", "parts": [{"type": "text", "text": "original"}]},
                {"id": "a2old", "conversationId": "c1", "role": "model", "createdAt": 5, "parts": [{"type": "text", "text": "old answer"}]}]}]
        });
        let s = Store::open_in_memory().unwrap();
        import(&s, &data).unwrap();
        let c = s.conversation("c1").unwrap().unwrap();
        assert!(c.archived && !c.pinned);
        assert_eq!(c.memories[0].text, "Likes tea");
        let t = c.tools.clone().unwrap();
        assert!(t.web && !t.think && t.code_execution && t.thinking_level == "low");
        let ms = s.messages("c1").unwrap();
        assert_eq!((ms[1].variants.len(), ms[1].variant), (2, 1));
        assert_eq!((ms[2].branch.as_str(), ms[2].branch_index, ms[2].branch_count), ("g", 1, 2));
        assert!(ms[3].text.contains("```python\nprint(1)\n```") && ms[3].text.contains("```output\n1\n```"));
        let old = s.show_branch("c1", "u2", 0).unwrap();
        assert_eq!(old.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["q", "second", "original", "old answer"]);
        let st: Settings = serde_json::from_str(&s.setting("settings").unwrap().unwrap()).unwrap();
        assert_eq!((st.instructions[0].text.as_str(), st.instructions[0].on), ("Be brief.", false));

        // Moved by an older version (no extras), one chat removed since: extras fill in, nothing comes back.
        let s = Store::open_in_memory().unwrap();
        let mut plain = data.clone();
        plain["messageBranches"] = serde_json::json!([]);
        for c in plain["conversations"].as_array_mut().unwrap() {
            c["archived"] = serde_json::json!(false);
            c["memories"] = serde_json::json!([]);
            for k in ["searchEnabled", "thinkingLevel", "codeExecutionEnabled"] {
                c.as_object_mut().unwrap().remove(k);
            }
        }
        for m in plain["messages"].as_array_mut().unwrap() {
            m.as_object_mut().unwrap().remove("swipes");
            m.as_object_mut().unwrap().remove("branchGroupId");
        }
        import(&s, &plain).unwrap();
        let mut extra = data.clone();
        extra["conversations"].as_array_mut().unwrap().push(serde_json::json!({"id": "gone", "title": "Removed", "model": "x", "createdAt": 1, "updatedAt": 1}));
        // Moved by 2.0.5 (extras done): only the Tools are added, a removed pin stays removed.
        let s5 = Store::open_in_memory().unwrap();
        import(&s5, &plain).unwrap();
        import_tools(&s5, &data).unwrap();
        let c5 = s5.conversation("c1").unwrap().unwrap();
        assert!(c5.tools.as_ref().map(|t| t.web).unwrap_or(false) && c5.memories.is_empty() && !c5.archived);
        let r = import_extras(&s, &extra).unwrap();
        assert_eq!(r.summary, ImportSummary::default());
        assert!(s.conversation("gone").unwrap().is_none());
        let c = s.conversation("c1").unwrap().unwrap();
        assert!(c.archived);
        assert_eq!(c.memories.len(), 1);
        let ms = s.messages("c1").unwrap();
        assert_eq!(ms[1].variants.len(), 2);
        assert_eq!((ms[2].branch_index, ms[2].branch_count), (1, 2));
    }
}
