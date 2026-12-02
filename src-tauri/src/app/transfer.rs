//! Saving files for the user (chat export, backup, character cards) and
//! bringing them back (restore, card import). API keys are never written out.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use talkdude_core::cards;
use talkdude_core::characters::{Character, Persona};
use talkdude_core::memory::Note;
use talkdude_core::{Conversation, Message, Provider};

use super::store::{new_id, now_ms, Store};
use super::{err, load_settings, migrate, with_store, AppState, Settings};

/// Saves a file in the Downloads folder (Android: Download/talkdude). Returns where.
pub async fn save_file(app: &AppHandle, name: &str, bytes: Vec<u8>, mime: &str) -> Result<String, String> {
    #[cfg(target_os = "android")]
    {
        use tauri_plugin_android_fs::{AndroidFsExt, PublicGeneralPurposeDir};
        let app = app.clone();
        let (name, mime) = (name.to_string(), mime.to_string());
        return tauri::async_runtime::spawn_blocking(move || {
            let api = app.android_fs();
            let ps = api.public_storage();
            let _ = ps.request_permission();
            let uri = ps
                .create_new_file(None, PublicGeneralPurposeDir::Download, format!("talkdude/{name}"), Some(mime.as_str()))
                .map_err(|e| format!("Could not save the file: {e}"))?;
            api.write(&uri, &bytes).map_err(|e| format!("Could not save the file: {e}"))?;
            let _ = ps.scan(&uri);
            Ok(format!("Download/talkdude/{name}"))
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, mime);
        let dir = dirs_download().ok_or("No Downloads folder found.")?;
        std::fs::create_dir_all(&dir).map_err(err)?;
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), format!(".{e}")),
            None => (name.to_string(), String::new()),
        };
        let mut path = dir.join(name);
        let mut n = 1;
        while path.exists() {
            path = dir.join(format!("{stem} ({n}){ext}"));
            n += 1;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("Could not save the file: {e}"))?;
        Ok(path.display().to_string())
    }
}

#[cfg(not(target_os = "android"))]
fn dirs_download() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(std::path::PathBuf::from)?;
    Some(home.join("Downloads"))
}

fn today() -> String {
    // yyyy-mm-dd from the system clock (UTC is fine for a file name).
    let days = now_ms() / 86_400_000;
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

// === Chat export ===

#[tauri::command]
pub async fn td_export_chat(app: AppHandle, state: State<'_, AppState>, conversation_id: String) -> Result<String, String> {
    let (conv, msgs, name) = with_store(&state, |s| {
        let conv = s.conversation(&conversation_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let name = match conv.character_id.as_deref() {
            Some(id) => super::all_characters(s)?.into_iter().find(|c| c.id == id).map(|c| c.name),
            None => None,
        }
        .unwrap_or_else(|| "talkdude".into());
        Ok((conv.clone(), s.messages(&conversation_id)?, name))
    })?;
    let md = cards::chat_markdown(&conv, &msgs, &name);
    save_file(&app, &cards::file_name(&conv.title, "md"), md.into_bytes(), "text/markdown").await
}

// === Backup ===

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
        providers: s.providers()?.into_iter().map(|mut p| {
            p.has_key = false;
            p
        }).collect(),
    })
}

#[tauri::command]
pub async fn td_backup(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    let b = with_store(&state, make_backup)?;
    let json = serde_json::to_vec(&b).map_err(err)?;
    save_file(&app, &format!("talkdude-backup-{}.json", today()), json, "application/json").await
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
        if s.provider(&p.id)?.is_none() && super::check_base_url(&p.base_url).is_ok() {
            s.save_provider(p)?;
        }
    }
    if let Some(p) = &b.persona {
        if s.setting("persona")?.is_none() {
            s.set_setting("persona", &serde_json::to_string(p).unwrap_or_default())?;
        }
    }
    let mut st: Settings = load_settings(s);
    if st.system_prompt.trim().is_empty() && !b.system_prompt.trim().is_empty() {
        st.system_prompt = b.system_prompt.clone();
        s.set_setting("settings", &serde_json::to_string(&st).unwrap_or_default())?;
    }
    Ok(sum)
}

/// Restores a talkdude 2 backup, or a talkdude 1 backup file.
#[tauri::command]
pub fn td_restore(state: State<'_, AppState>, data: String) -> Result<RestoreSummary, String> {
    let v: serde_json::Value = serde_json::from_str(&data).map_err(|_| "This file is not a talkdude backup.".to_string())?;
    if v["app"] != "talkdude" {
        return Err("This file is not a talkdude backup.".into());
    }
    let mut s = state.store.lock().map_err(|_| "The database is busy. Try again.".to_string())?;
    if v["version"].as_u64() == Some(1) || v["settings"].is_array() {
        let imported = s.transaction(|s| migrate::import(s, &v)).map_err(err)?;
        return Ok(RestoreSummary {
            conversations: imported.summary.conversations,
            notes: imported.summary.notes,
            characters: imported.summary.characters,
        });
    }
    let b: Backup = serde_json::from_value(v).map_err(|_| "This backup is damaged.".to_string())?;
    s.transaction(|s| restore(s, b)).map_err(err)
}

// === Character cards ===

#[tauri::command]
pub fn td_character_import(state: State<'_, AppState>, name: String, data: String, avatar: Option<String>) -> Result<Character, String> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.as_bytes()).map_err(|_| "The file couldn't be read.".to_string())?;
    let mut c = cards::import_card(&name, &bytes, avatar)?;
    if c.avatar.len() > 400_000 {
        c.avatar = "🙂".into();
    }
    c.id = new_id();
    c.updated = now_ms();
    with_store(&state, |s| s.put_character(&c))?;
    Ok(c)
}

#[tauri::command]
pub async fn td_character_export(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<String, String> {
    let c = with_store(&state, |s| Ok(super::all_characters(s)?.into_iter().find(|c| c.id == id)))?.ok_or("Character not found.")?;
    let json = cards::export_card(&c);
    save_file(&app, &format!("{}.card.json", cards::file_name(&c.name, "x").trim_end_matches(".x")), json.into_bytes(), "application/json").await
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
            id: String::new(), conversation_id: c.id.clone(), role: Role::User, text: "hello".into(), thinking: String::new(),
            images: vec![], error: None, created: 0, files: vec![], sources: vec![], variants: vec![], variant: 0,
        }).unwrap();
        a.put_note(&Note { id: "n".into(), text: "likes kopi".into(), created: 1, updated: 1, uses: 0 }).unwrap();
        let b = make_backup(&a).unwrap();
        let json = serde_json::to_string(&b).unwrap();
        assert!(!json.contains("apiKey"));
        let fresh = Store::open_in_memory().unwrap();
        let sum = restore(&fresh, serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(sum, RestoreSummary { conversations: 1, notes: 1, characters: 0 });
        assert_eq!(fresh.messages(&c.id).unwrap()[0].text, "hello");
        // Twice is safe.
        let again = restore(&fresh, serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(again.notes, 0);
        assert_eq!(fresh.messages(&c.id).unwrap().len(), 1);
    }

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_789), (2026, 12, 2));
    }
}
