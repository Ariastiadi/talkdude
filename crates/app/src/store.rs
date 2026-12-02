//! Conversations, messages, providers, notes, characters and settings in one
//! SQLite file in the app's private data folder.

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Row};
use talkdude_core::characters::Character;
use talkdude_core::memory::Note;
use talkdude_core::{Conversation, Message, Provider, ProviderKind, Role};

pub struct Store {
    conn: Connection,
}

pub fn now_ms() -> i64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now() as i64
    }
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn role_str(r: Role) -> &'static str {
    match r {
        Role::User => "user",
        Role::Model => "model",
    }
}

fn role_from(s: &str) -> Role {
    if s == "model" {
        Role::Model
    } else {
        Role::User
    }
}

fn kind_str(k: ProviderKind) -> &'static str {
    match k {
        ProviderKind::Gemini => "gemini",
        ProviderKind::Openai => "openai",
        ProviderKind::Anthropic => "anthropic",
    }
}

fn kind_from(s: &str) -> ProviderKind {
    match s {
        "gemini" => ProviderKind::Gemini,
        "anthropic" => ProviderKind::Anthropic,
        _ => ProviderKind::Openai,
    }
}

fn json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "[]".into())
}

const CONV_COLS: &str = "id, title, model, created, updated, character_id, pinned";

fn conv_row(r: &Row) -> rusqlite::Result<Conversation> {
    Ok(Conversation {
        id: r.get(0)?,
        title: r.get(1)?,
        model: r.get(2)?,
        created: r.get(3)?,
        updated: r.get(4)?,
        character_id: r.get(5)?,
        pinned: r.get::<_, i64>(6)? != 0,
    })
}

const MSG_COLS: &str = "id, conversation_id, role, text, thinking, images, error, created, files, sources, variants, variant";

fn msg_row(r: &Row) -> rusqlite::Result<Message> {
    let role: String = r.get(2)?;
    let images: String = r.get(5)?;
    let files: String = r.get(8)?;
    let sources: String = r.get(9)?;
    Ok(Message {
        id: r.get(0)?,
        conversation_id: r.get(1)?,
        role: role_from(&role),
        text: r.get(3)?,
        thinking: r.get(4)?,
        images: serde_json::from_str(&images).unwrap_or_default(),
        error: r.get(6)?,
        created: r.get(7)?,
        files: serde_json::from_str(&files).unwrap_or_default(),
        sources: serde_json::from_str(&sources).unwrap_or_default(),
        variants: serde_json::from_str(&r.get::<_, String>(10)?).unwrap_or_default(),
        variant: r.get::<_, i64>(11)?.max(0) as usize,
    })
}

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Store> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> rusqlite::Result<Store> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> rusqlite::Result<Store> {
        // The browser's storage has no shared memory, so no WAL there.
        #[cfg(not(target_arch = "wasm32"))]
        conn.execute_batch("PRAGMA journal_mode = WAL;")?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS conversations (
                 id TEXT PRIMARY KEY, title TEXT NOT NULL, model TEXT NOT NULL,
                 created INTEGER NOT NULL, updated INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS messages (
                 id TEXT PRIMARY KEY,
                 conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
                 role TEXT NOT NULL, text TEXT NOT NULL, thinking TEXT NOT NULL DEFAULT '',
                 images TEXT NOT NULL DEFAULT '[]', error TEXT, created INTEGER NOT NULL,
                 seq INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS messages_by_conv ON messages(conversation_id, seq);
             CREATE TABLE IF NOT EXISTS providers (
                 id TEXT PRIMARY KEY, kind TEXT NOT NULL, name TEXT NOT NULL,
                 base_url TEXT NOT NULL, models TEXT NOT NULL, position INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 2 {
            conn.execute_batch(
                "BEGIN;
                 ALTER TABLE conversations ADD COLUMN character_id TEXT;
                 ALTER TABLE conversations ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE messages ADD COLUMN files TEXT NOT NULL DEFAULT '[]';
                 ALTER TABLE messages ADD COLUMN sources TEXT NOT NULL DEFAULT '[]';
                 CREATE TABLE IF NOT EXISTS notes (
                     id TEXT PRIMARY KEY, text TEXT NOT NULL, created INTEGER NOT NULL,
                     updated INTEGER NOT NULL, uses INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE IF NOT EXISTS characters (
                     id TEXT PRIMARY KEY, data TEXT NOT NULL, updated INTEGER NOT NULL);
                 PRAGMA user_version = 2;
                 COMMIT;",
            )?;
        }
        if version < 3 {
            conn.execute_batch(
                "BEGIN;
                 ALTER TABLE messages ADD COLUMN variants TEXT NOT NULL DEFAULT '[]';
                 ALTER TABLE messages ADD COLUMN variant INTEGER NOT NULL DEFAULT 0;
                 PRAGMA user_version = 3;
                 COMMIT;",
            )?;
        }
        Ok(Store { conn })
    }

    // === Conversations ===

    pub fn conversations(&self) -> rusqlite::Result<Vec<Conversation>> {
        let mut st = self
            .conn
            .prepare(&format!("SELECT {CONV_COLS} FROM conversations ORDER BY pinned DESC, updated DESC"))?;
        let rows = st.query_map([], conv_row)?;
        rows.collect()
    }

    pub fn conversation(&self, id: &str) -> rusqlite::Result<Option<Conversation>> {
        self.conn
            .query_row(&format!("SELECT {CONV_COLS} FROM conversations WHERE id = ?1"), [id], conv_row)
            .optional()
    }

    pub fn create_conversation(&self, title: &str, model: &str, character_id: Option<&str>) -> rusqlite::Result<Conversation> {
        let t = now_ms();
        let c = Conversation {
            id: new_id(),
            title: title.to_string(),
            model: model.to_string(),
            created: t,
            updated: t,
            character_id: character_id.map(String::from),
            pinned: false,
        };
        self.insert_conversation(&c)?;
        Ok(c)
    }

    pub fn insert_conversation(&self, c: &Conversation) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO conversations (id, title, model, created, updated, character_id, pinned)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![c.id, c.title, c.model, c.created, c.updated, c.character_id, c.pinned as i64],
        )?;
        Ok(())
    }

    pub fn set_updated(&self, id: &str, updated: i64) -> rusqlite::Result<()> {
        self.conn.execute("UPDATE conversations SET updated = ?2 WHERE id = ?1", params![id, updated])?;
        Ok(())
    }

    pub fn rename_conversation(&self, id: &str, title: &str) -> rusqlite::Result<()> {
        self.conn.execute("UPDATE conversations SET title = ?2 WHERE id = ?1", params![id, title])?;
        Ok(())
    }

    pub fn set_conversation_model(&self, id: &str, model: &str) -> rusqlite::Result<()> {
        self.conn.execute("UPDATE conversations SET model = ?2 WHERE id = ?1", params![id, model])?;
        Ok(())
    }

    pub fn set_pinned(&self, id: &str, pinned: bool) -> rusqlite::Result<()> {
        self.conn.execute("UPDATE conversations SET pinned = ?2 WHERE id = ?1", params![id, pinned as i64])?;
        Ok(())
    }

    pub fn delete_conversation(&self, id: &str) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM conversations WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn delete_all_conversations(&self) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM conversations", [])?;
        Ok(())
    }

    // === Messages ===

    pub fn messages(&self, conversation_id: &str) -> rusqlite::Result<Vec<Message>> {
        let mut st = self
            .conn
            .prepare(&format!("SELECT {MSG_COLS} FROM messages WHERE conversation_id = ?1 ORDER BY seq"))?;
        let rows = st.query_map([conversation_id], msg_row)?;
        rows.collect()
    }

    /// Saves a new message at the end of its conversation (id and time filled in when empty).
    pub fn add_message(&self, mut m: Message) -> rusqlite::Result<Message> {
        if m.id.is_empty() {
            m.id = new_id();
        }
        if m.created == 0 {
            m.created = now_ms();
        }
        self.conn.execute(
            "INSERT INTO messages (id, conversation_id, role, text, thinking, images, error, created, files, sources, variants, variant, seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12,
                     (SELECT COALESCE(MAX(seq), 0) + 1 FROM messages WHERE conversation_id = ?2))",
            params![
                m.id,
                m.conversation_id,
                role_str(m.role),
                m.text,
                m.thinking,
                json(&m.images),
                m.error,
                m.created,
                json(&m.files),
                json(&m.sources),
                json(&m.variants),
                m.variant as i64
            ],
        )?;
        self.conn.execute(
            "UPDATE conversations SET updated = MAX(updated, ?2) WHERE id = ?1",
            params![m.conversation_id, m.created],
        )?;
        Ok(m)
    }

    pub fn message(&self, id: &str) -> rusqlite::Result<Option<Message>> {
        self.conn
            .query_row(&format!("SELECT {MSG_COLS} FROM messages WHERE id = ?1"), [id], msg_row)
            .optional()
    }

    /// Saves a changed answer (new version, or another version shown).
    pub fn update_answer(&self, m: &Message) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE messages SET text = ?2, thinking = ?3, error = ?4, sources = ?5, variants = ?6, variant = ?7, images = ?8 WHERE id = ?1",
            params![m.id, m.text, m.thinking, m.error, json(&m.sources), json(&m.variants), m.variant as i64, json(&m.images)],
        )?;
        Ok(())
    }

    /// Messages before this one (for writing it again).
    pub fn messages_before(&self, conversation_id: &str, message_id: &str) -> rusqlite::Result<Vec<Message>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {MSG_COLS} FROM messages WHERE conversation_id = ?1
               AND seq < (SELECT seq FROM messages WHERE id = ?2 AND conversation_id = ?1) ORDER BY seq"
        ))?;
        let rows = st.query_map(params![conversation_id, message_id], msg_row)?;
        rows.collect()
    }

    /// Changes a message's text (edit).
    pub fn set_message_text(&self, id: &str, text: &str) -> rusqlite::Result<()> {
        self.conn.execute("UPDATE messages SET text = ?2 WHERE id = ?1", params![id, text])?;
        Ok(())
    }

    /// Deletes a message and every message after it (used by "regenerate" and "edit").
    pub fn truncate_from(&self, conversation_id: &str, message_id: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "DELETE FROM messages WHERE conversation_id = ?1
               AND seq >= (SELECT seq FROM messages WHERE id = ?2 AND conversation_id = ?1)",
            params![conversation_id, message_id],
        )?;
        Ok(())
    }

    /// Deletes the messages after this one.
    pub fn truncate_after(&self, conversation_id: &str, message_id: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "DELETE FROM messages WHERE conversation_id = ?1
               AND seq > (SELECT seq FROM messages WHERE id = ?2 AND conversation_id = ?1)",
            params![conversation_id, message_id],
        )?;
        Ok(())
    }

    pub fn search(&self, query: &str) -> rusqlite::Result<Vec<Conversation>> {
        let like = format!("%{}%", query.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let mut st = self.conn.prepare(&format!(
            "SELECT {CONV_COLS} FROM conversations WHERE title LIKE ?1 ESCAPE '\\'
               OR id IN (SELECT conversation_id FROM messages WHERE text LIKE ?1 ESCAPE '\\')
             ORDER BY updated DESC LIMIT 100"
        ))?;
        let rows = st.query_map([like], conv_row)?;
        rows.collect()
    }

    // === Providers ===

    pub fn providers(&self) -> rusqlite::Result<Vec<Provider>> {
        let mut st = self.conn.prepare("SELECT id, kind, name, base_url, models FROM providers ORDER BY position")?;
        let rows = st.query_map([], |r| {
            let kind: String = r.get(1)?;
            let models: String = r.get(4)?;
            Ok(Provider {
                id: r.get(0)?,
                kind: kind_from(&kind),
                name: r.get(2)?,
                base_url: r.get(3)?,
                models: serde_json::from_str(&models).unwrap_or_default(),
                has_key: false,
            })
        })?;
        rows.collect()
    }

    pub fn provider(&self, id: &str) -> rusqlite::Result<Option<Provider>> {
        Ok(self.providers()?.into_iter().find(|p| p.id == id))
    }

    pub fn save_provider(&self, p: &Provider) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO providers (id, kind, name, base_url, models, position)
             VALUES (?1, ?2, ?3, ?4, ?5, (SELECT COALESCE(MAX(position), 0) + 1 FROM providers))
             ON CONFLICT(id) DO UPDATE SET kind = ?2, name = ?3, base_url = ?4, models = ?5",
            params![p.id, kind_str(p.kind), p.name, p.base_url, json(&p.models)],
        )?;
        Ok(())
    }

    pub fn delete_provider(&self, id: &str) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM providers WHERE id = ?1", [id])?;
        Ok(())
    }

    // === Notes (memory) ===

    pub fn notes(&self) -> rusqlite::Result<Vec<Note>> {
        let mut st = self.conn.prepare("SELECT id, text, created, updated, uses FROM notes ORDER BY updated DESC")?;
        let rows = st.query_map([], |r| {
            Ok(Note { id: r.get(0)?, text: r.get(1)?, created: r.get(2)?, updated: r.get(3)?, uses: r.get(4)? })
        })?;
        rows.collect()
    }

    pub fn put_note(&self, n: &Note) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO notes (id, text, created, updated, uses) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET text = ?2, updated = ?4, uses = ?5",
            params![n.id, n.text, n.created, n.updated, n.uses],
        )?;
        Ok(())
    }

    pub fn delete_note(&self, id: &str) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM notes WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn clear_notes(&self) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM notes", [])?;
        Ok(())
    }

    pub fn note_used(&self, ids: &[String]) -> rusqlite::Result<()> {
        for id in ids {
            self.conn.execute("UPDATE notes SET uses = uses + 1 WHERE id = ?1", [id])?;
        }
        Ok(())
    }

    // === Characters (custom ones and edited built-ins) ===

    pub fn stored_characters(&self) -> rusqlite::Result<Vec<Character>> {
        let mut st = self.conn.prepare("SELECT data FROM characters ORDER BY updated DESC")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(|r| r.ok()).filter_map(|d| serde_json::from_str(&d).ok()).collect())
    }

    pub fn put_character(&self, c: &Character) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO characters (id, data, updated) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET data = ?2, updated = ?3",
            params![c.id, serde_json::to_string(c).unwrap_or_default(), c.updated],
        )?;
        Ok(())
    }

    pub fn delete_character(&self, id: &str) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM characters WHERE id = ?1", [id])?;
        Ok(())
    }

    // === Settings (JSON values) ===

    pub fn setting(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn transaction<T>(&mut self, f: impl FnOnce(&Store) -> rusqlite::Result<T>) -> rusqlite::Result<T> {
        self.conn.execute_batch("BEGIN")?;
        match f(self) {
            Ok(v) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn msg(conv: &str, role: Role, text: &str) -> Message {
        Message {
            id: String::new(),
            conversation_id: conv.into(),
            role,
            text: text.into(),
            thinking: String::new(),
            images: vec![],
            error: None,
            created: 0,
            files: vec![],
            sources: vec![],
            variants: vec![],
            variant: 0,
        }
    }

    #[test]
    fn conversations_and_messages() {
        let s = Store::open_in_memory().unwrap();
        let c = s.create_conversation("New chat", "groq::m", Some("builtin-sora")).unwrap();
        let a = s.add_message(msg(&c.id, Role::User, "one")).unwrap();
        let b = s.add_message(msg(&c.id, Role::Model, "two")).unwrap();
        let mut m3 = msg(&c.id, Role::User, "three");
        m3.files.push(talkdude_core::FileText { name: "a.txt".into(), text: "x".into(), truncated: false });
        s.add_message(m3).unwrap();
        let all = s.messages(&c.id).unwrap();
        assert_eq!(all.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["one", "two", "three"]);
        assert_eq!(all[2].files[0].name, "a.txt");
        assert_eq!(s.conversation(&c.id).unwrap().unwrap().character_id.as_deref(), Some("builtin-sora"));
        assert_eq!(s.search("thr").unwrap().len(), 1);
        assert_eq!(s.search("50%").unwrap().len(), 0);
        s.truncate_after(&c.id, &a.id).unwrap();
        assert_eq!(s.messages(&c.id).unwrap().len(), 1);
        s.add_message(msg(&c.id, Role::Model, "two")).unwrap();
        s.truncate_from(&c.id, &b.id).unwrap();
        assert_eq!(s.messages(&c.id).unwrap().len(), 2, "b was already gone, nothing else removed");
        let mut m = s.messages(&c.id).unwrap().pop().unwrap();
        m.push_variant(talkdude_core::Variant { text: "again".into(), ..Default::default() });
        s.update_answer(&m).unwrap();
        let back = s.message(&m.id).unwrap().unwrap();
        assert_eq!((back.text.as_str(), back.variants.len(), back.variant), ("again", 2, 1));
        assert_eq!(s.messages_before(&c.id, &m.id).unwrap().len(), 1);
        s.set_pinned(&c.id, true).unwrap();
        assert!(s.conversations().unwrap()[0].pinned);
        s.delete_conversation(&c.id).unwrap();
        assert!(s.conversations().unwrap().is_empty());
        assert!(s.messages(&c.id).unwrap().is_empty(), "messages go with their conversation");
    }

    #[test]
    fn upgrade_from_phase_one_database() {
        let path = std::env::temp_dir().join(format!("td-upgrade-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE conversations (id TEXT PRIMARY KEY, title TEXT NOT NULL, model TEXT NOT NULL, created INTEGER NOT NULL, updated INTEGER NOT NULL);
                 CREATE TABLE messages (id TEXT PRIMARY KEY, conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE, role TEXT NOT NULL, text TEXT NOT NULL, thinking TEXT NOT NULL DEFAULT '', images TEXT NOT NULL DEFAULT '[]', error TEXT, created INTEGER NOT NULL, seq INTEGER NOT NULL);
                 INSERT INTO conversations VALUES ('c1', 'Old', 'x::y', 1, 1);
                 INSERT INTO messages (id, conversation_id, role, text, created, seq) VALUES ('m1', 'c1', 'user', 'hi', 1, 1);",
            )
            .unwrap();
        }
        let s = Store::open(&path).unwrap();
        let m = s.messages("c1").unwrap();
        assert_eq!(m[0].text, "hi");
        assert!(m[0].files.is_empty());
        drop(s);
        let s = Store::open(&path).unwrap(); // opening again must not fail
        assert_eq!(s.conversations().unwrap().len(), 1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn notes_characters_settings() {
        let s = Store::open_in_memory().unwrap();
        s.put_note(&Note { id: "n".into(), text: "likes kopi".into(), created: 1, updated: 1, uses: 0 }).unwrap();
        s.note_used(&["n".into()]).unwrap();
        assert_eq!(s.notes().unwrap()[0].uses, 1);
        let c = Character { id: "c".into(), name: "Bob".into(), updated: 5, ..Default::default() };
        s.put_character(&c).unwrap();
        assert_eq!(s.stored_characters().unwrap()[0].name, "Bob");
        s.set_setting("theme", "\"dark\"").unwrap();
        s.set_setting("theme", "\"light\"").unwrap();
        assert_eq!(s.setting("theme").unwrap().as_deref(), Some("\"light\""));
    }

    #[test]
    fn providers() {
        let s = Store::open_in_memory().unwrap();
        let mut p = Provider {
            id: "groq".into(),
            kind: ProviderKind::Openai,
            name: "Groq".into(),
            base_url: "https://api.groq.com/openai/v1".into(),
            models: vec!["a".into()],
            has_key: true,
        };
        s.save_provider(&p).unwrap();
        p.models.push("b".into());
        s.save_provider(&p).unwrap();
        let got = s.providers().unwrap();
        assert_eq!(got[0].models, vec!["a", "b"]);
        assert!(!got[0].has_key);
    }
}
