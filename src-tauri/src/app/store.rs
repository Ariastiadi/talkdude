//! Conversations, messages, providers and settings in one SQLite file in the
//! app's private data folder.

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use talkdude_core::{Conversation, Image, Message, Provider, ProviderKind, Role};

pub struct Store {
    conn: Connection,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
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

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Store> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> rusqlite::Result<Store> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> rusqlite::Result<Store> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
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
        Ok(Store { conn })
    }

    // === Conversations ===

    pub fn conversations(&self) -> rusqlite::Result<Vec<Conversation>> {
        let mut st = self
            .conn
            .prepare("SELECT id, title, model, created, updated FROM conversations ORDER BY updated DESC")?;
        let rows = st.query_map([], |r| {
            Ok(Conversation { id: r.get(0)?, title: r.get(1)?, model: r.get(2)?, created: r.get(3)?, updated: r.get(4)? })
        })?;
        rows.collect()
    }

    pub fn conversation(&self, id: &str) -> rusqlite::Result<Option<Conversation>> {
        self.conn
            .query_row(
                "SELECT id, title, model, created, updated FROM conversations WHERE id = ?1",
                [id],
                |r| Ok(Conversation { id: r.get(0)?, title: r.get(1)?, model: r.get(2)?, created: r.get(3)?, updated: r.get(4)? }),
            )
            .optional()
    }

    pub fn create_conversation(&self, title: &str, model: &str) -> rusqlite::Result<Conversation> {
        let t = now_ms();
        let c = Conversation { id: new_id(), title: title.to_string(), model: model.to_string(), created: t, updated: t };
        self.conn.execute(
            "INSERT INTO conversations (id, title, model, created, updated) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![c.id, c.title, c.model, c.created, c.updated],
        )?;
        Ok(c)
    }

    pub fn rename_conversation(&self, id: &str, title: &str) -> rusqlite::Result<()> {
        self.conn.execute("UPDATE conversations SET title = ?2 WHERE id = ?1", params![id, title])?;
        Ok(())
    }

    pub fn set_conversation_model(&self, id: &str, model: &str) -> rusqlite::Result<()> {
        self.conn.execute("UPDATE conversations SET model = ?2 WHERE id = ?1", params![id, model])?;
        Ok(())
    }

    pub fn delete_conversation(&self, id: &str) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM conversations WHERE id = ?1", [id])?;
        Ok(())
    }

    // === Messages ===

    pub fn messages(&self, conversation_id: &str) -> rusqlite::Result<Vec<Message>> {
        let mut st = self.conn.prepare(
            "SELECT id, conversation_id, role, text, thinking, images, error, created
             FROM messages WHERE conversation_id = ?1 ORDER BY seq",
        )?;
        let rows = st.query_map([conversation_id], |r| {
            let role: String = r.get(2)?;
            let images: String = r.get(5)?;
            Ok(Message {
                id: r.get(0)?,
                conversation_id: r.get(1)?,
                role: role_from(&role),
                text: r.get(3)?,
                thinking: r.get(4)?,
                images: serde_json::from_str::<Vec<Image>>(&images).unwrap_or_default(),
                error: r.get(6)?,
                created: r.get(7)?,
            })
        })?;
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
        let images = serde_json::to_string(&m.images).unwrap_or_else(|_| "[]".into());
        self.conn.execute(
            "INSERT INTO messages (id, conversation_id, role, text, thinking, images, error, created, seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                     (SELECT COALESCE(MAX(seq), 0) + 1 FROM messages WHERE conversation_id = ?2))",
            params![m.id, m.conversation_id, role_str(m.role), m.text, m.thinking, images, m.error, m.created],
        )?;
        self.conn.execute("UPDATE conversations SET updated = ?2 WHERE id = ?1", params![m.conversation_id, m.created])?;
        Ok(m)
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
        let models = serde_json::to_string(&p.models).unwrap_or_else(|_| "[]".into());
        self.conn.execute(
            "INSERT INTO providers (id, kind, name, base_url, models, position)
             VALUES (?1, ?2, ?3, ?4, ?5, (SELECT COALESCE(MAX(position), 0) + 1 FROM providers))
             ON CONFLICT(id) DO UPDATE SET kind = ?2, name = ?3, base_url = ?4, models = ?5",
            params![p.id, kind_str(p.kind), p.name, p.base_url, models],
        )?;
        Ok(())
    }

    pub fn delete_provider(&self, id: &str) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM providers WHERE id = ?1", [id])?;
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(conv: &str, role: Role, text: &str) -> Message {
        Message {
            id: String::new(),
            conversation_id: conv.into(),
            role,
            text: text.into(),
            thinking: String::new(),
            images: vec![],
            error: None,
            created: 0,
        }
    }

    #[test]
    fn conversations_and_messages() {
        let s = Store::open_in_memory().unwrap();
        let c = s.create_conversation("New chat", "groq::m").unwrap();
        let a = s.add_message(msg(&c.id, Role::User, "one")).unwrap();
        let b = s.add_message(msg(&c.id, Role::Model, "two")).unwrap();
        s.add_message(msg(&c.id, Role::User, "three")).unwrap();
        let all = s.messages(&c.id).unwrap();
        assert_eq!(all.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["one", "two", "three"]);
        s.truncate_from(&c.id, &b.id).unwrap();
        assert_eq!(s.messages(&c.id).unwrap().len(), 1);
        assert_eq!(s.messages(&c.id).unwrap()[0].id, a.id);
        s.rename_conversation(&c.id, "Hello").unwrap();
        assert_eq!(s.conversations().unwrap()[0].title, "Hello");
        s.delete_conversation(&c.id).unwrap();
        assert!(s.conversations().unwrap().is_empty());
        assert!(s.messages(&c.id).unwrap().is_empty(), "messages go with their conversation");
    }

    #[test]
    fn providers_and_settings() {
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
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].models, vec!["a", "b"]);
        assert!(!got[0].has_key, "the store never claims a key");
        s.set_setting("theme", "\"dark\"").unwrap();
        s.set_setting("theme", "\"light\"").unwrap();
        assert_eq!(s.setting("theme").unwrap().as_deref(), Some("\"light\""));
        s.delete_provider("groq").unwrap();
        assert!(s.providers().unwrap().is_empty());
    }
}
