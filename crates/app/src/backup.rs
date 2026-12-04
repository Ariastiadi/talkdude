//! Backup and restore. API keys are never written to a backup.

use serde::{Deserialize, Serialize};

use talkdude_core::characters::{Character, Persona};
use talkdude_core::memory::Note;
use talkdude_core::{Conversation, Message, Provider};

use crate::settings::{check_base_url, load_settings, save_settings, Settings};
use crate::store::{now_ms, Store};

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Backup {
    pub app: String,
    pub version: u32,
    pub exported_at: i64,
    pub conversations: Vec<Conversation>,
    pub messages: Vec<Message>,
    pub notes: Vec<Note>,
    pub characters: Vec<Character>,
    pub persona: Option<Persona>,
    pub system_prompt: String,
    /// Providers without their keys.
    pub providers: Vec<Provider>,
    /// Preferences and the user's own instructions (no keys in here).
    pub settings: Option<Settings>,
    /// Earlier versions of chats after edited messages.
    pub branches: Vec<BranchRow>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct BranchRow {
    pub branch: String,
    pub index: usize,
    pub conversation_id: String,
    /// The messages of that version (JSON).
    pub snapshot: String,
}

pub fn make_backup(s: &Store) -> rusqlite::Result<Backup> {
    let conversations = s.conversations()?;
    let mut messages = Vec::new();
    for c in &conversations {
        messages.extend(s.messages(&c.id)?);
    }
    Ok(Backup {
        app: "talkdude".into(),
        version: 2,
        exported_at: now_ms(),
        conversations,
        messages,
        notes: s.notes()?,
        characters: s.stored_characters()?,
        persona: s.setting("persona")?.and_then(|v| serde_json::from_str(&v).ok()),
        system_prompt: load_settings(s).system_prompt,
        settings: Some(load_settings(s)),
        branches: s
            .all_branches()?
            .into_iter()
            .map(|(branch, index, conversation_id, snapshot)| BranchRow { branch, index, conversation_id, snapshot })
            .collect(),
        providers: s
            .providers()?
            .into_iter()
            .map(|mut p| {
                p.has_key = false;
                p
            })
            .collect(),
    })
}

#[derive(Serialize, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RestoreSummary {
    pub conversations: usize,
    pub notes: usize,
    pub characters: usize,
}

/// Restores a backup: a chat replaces the same chat here unless the one here is newer.
pub fn restore(s: &Store, b: Backup) -> rusqlite::Result<RestoreSummary> {
    let mut sum = RestoreSummary::default();
    for c in &b.conversations {
        if let Some(local) = s.conversation(&c.id)? {
            if local.updated > c.updated {
                continue;
            }
            s.delete_conversation(&c.id)?;
        }
        s.insert_conversation(c)?;
        for m in b.messages.iter().filter(|m| m.conversation_id == c.id) {
            s.add_message(m.clone())?;
        }
        for r in b.branches.iter().filter(|r| r.conversation_id == c.id) {
            s.put_branch_raw(&r.branch, r.index, &r.conversation_id, &r.snapshot)?;
        }
        s.set_updated(&c.id, c.updated)?;
        sum.conversations += 1;
    }
    let have: std::collections::HashSet<String> = s.notes()?.into_iter().map(|n| n.id).collect();
    for n in b.notes.iter().filter(|n| !have.contains(&n.id)) {
        s.put_note(n)?;
        sum.notes += 1;
    }
    let chars: std::collections::HashMap<String, i64> = s.stored_characters()?.into_iter().map(|c| (c.id, c.updated)).collect();
    for c in &b.characters {
        if chars.get(&c.id).map(|u| *u >= c.updated).unwrap_or(false) {
            continue;
        }
        s.put_character(c)?;
        sum.characters += 1;
    }
    for p in &b.providers {
        if s.provider(&p.id)?.is_none() && check_base_url(&p.base_url).is_ok() {
            s.save_provider(p)?;
        }
    }
    if let Some(p) = &b.persona {
        if s.setting("persona")?.is_none() {
            s.set_setting("persona", &serde_json::to_string(p).unwrap_or_default())?;
        }
    }
    let mut st = load_settings(s);
    if st.system_prompt.trim().is_empty() && !b.system_prompt.trim().is_empty() {
        st.system_prompt = b.system_prompt.clone();
    }
    if let Some(from) = &b.settings {
        // Preferences come back; what belongs to this device (the chosen model,
        // the move from talkdude 1) stays. Instructions are added, not replaced.
        let mut instructions = st.instructions.clone();
        for i in &from.instructions {
            if !instructions.iter().any(|x| x.id == i.id || x.text.trim() == i.text.trim()) {
                instructions.push(i.clone());
            }
        }
        let keep = st.clone();
        st = from.clone();
        st.selected_model = keep.selected_model;
        st.imported_v1 = keep.imported_v1;
        st.imported_v1_extras = keep.imported_v1_extras;
        st.imported_v1_tools = keep.imported_v1_tools;
        if st.system_prompt.trim().is_empty() {
            st.system_prompt = keep.system_prompt;
        }
        st.instructions = instructions;
    }
    save_settings(s, &st)?;
    Ok(sum)
}

/// yyyy-mm-dd from the clock (UTC is fine for a file name).
pub fn today() -> String {
    let days = now_ms().div_euclid(86_400_000);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use talkdude_core::Role;

    #[test]
    fn backup_round_trip() {
        let a = Store::open_in_memory().unwrap();
        let c = a.create_conversation("Hi", "x::y", None).unwrap();
        a.add_message(Message {
            id: String::new(),
            conversation_id: c.id.clone(),
            role: Role::User,
            text: "hello".into(),
            thinking: String::new(),
            images: vec![],
            error: None,
            created: 0,
            files: vec![],
            sources: vec![],
            variants: vec![],
            variant: 0,
            branch: String::new(),
            branch_index: 0,
            branch_count: 0,
        })
        .unwrap();
        a.put_note(&Note { id: "n".into(), text: "likes kopi".into(), created: 1, updated: 1, uses: 0 }).unwrap();
        let mut st = load_settings(&a);
        st.instructions.push(crate::settings::Instruction { id: "i1".into(), text: "Answer in Indonesian".into(), on: true });
        st.theme = "dark".into();
        save_settings(&a, &st).unwrap();
        let b = make_backup(&a).unwrap();
        let json = serde_json::to_string(&b).unwrap();
        assert!(!json.contains("apiKey"));
        let fresh = Store::open_in_memory().unwrap();
        let sum = restore(&fresh, serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(sum, RestoreSummary { conversations: 1, notes: 1, characters: 0 });
        assert_eq!(fresh.messages(&c.id).unwrap()[0].text, "hello");
        let st = load_settings(&fresh);
        assert_eq!(st.instructions.len(), 1);
        assert_eq!(st.theme, "dark");
        // Twice is safe.
        let again = restore(&fresh, serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(load_settings(&fresh).instructions.len(), 1);
        assert_eq!(again.notes, 0);
        assert_eq!(fresh.messages(&c.id).unwrap().len(), 1);
    }

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_789), (2026, 12, 2));
    }
}
