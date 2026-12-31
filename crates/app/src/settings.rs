//! Settings, provider address rules and the character list.

use serde::{Deserialize, Serialize};

use talkdude_core::characters::{self, Character};
use talkdude_core::{Provider, ProviderKind};

use crate::store::Store;

/// http:// is only allowed for this device and the home network (e.g. Ollama);
/// everything on the internet must use https:// so keys are never sent in the clear.
pub fn check_base_url(raw: &str) -> Result<String, String> {
    let u = url::Url::parse(raw.trim()).map_err(|_| "The Base URL is not a valid address.".to_string())?;
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    if host.is_empty() {
        return Err("The Base URL has no host.".into());
    }
    match u.scheme() {
        "https" => {}
        "http" => {
            let local = host == "localhost"
                || host.ends_with(".local")
                || host.ends_with(".localhost")
                || match host.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
                    Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
                    Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback(),
                    Err(_) => false,
                };
            if !local {
                return Err("Use https:// for servers on the internet (http:// only works for this device or your home network).".into());
            }
        }
        _ => return Err("The Base URL must start with https://".into()),
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("Put the key in the API key field, not in the Base URL.".into());
    }
    Ok(raw.trim().trim_end_matches('/').to_string())
}

/// Servers on this device or the home network (like Ollama) need no key, and a few on the internet.
pub fn needs_key(p: &Provider) -> bool {
    !(p.kind == ProviderKind::Openai && (keyless(p) || check_base_url(&p.base_url).map(|u| u.starts_with("http://")).unwrap_or(false)))
}

/// A free server on the internet without accounts: it counts messages per connection.
pub fn keyless(p: &Provider) -> bool {
    talkdude_core::presets::keyless(&p.base_url) || (cfg!(test) && p.id.starts_with("nokey"))
}

fn yes() -> bool {
    true
}
fn high() -> String {
    "high".into()
}

/// One of the user's own instructions; only the switched-on ones are used.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Instruction {
    pub id: String,
    pub text: String,
    pub on: bool,
}
fn one() -> f32 {
    1.0
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Custom instructions; empty means talkdude's own.
    pub system_prompt: String,
    /// "system" | "dark" | "light"
    pub theme: String,
    pub selected_model: String,
    /// Learn facts about the user from chats and use saved notes.
    #[serde(default = "yes")]
    pub learning: bool,
    /// Web search switch in the message box.
    pub web: bool,
    /// On-device thinking models think first.
    pub think: bool,
    /// Read every answer aloud.
    pub auto_read: bool,
    #[serde(default = "one")]
    pub speech_rate: f32,
    /// Data from talkdude 1.x has been moved over.
    pub imported_v1: bool,
    /// What moves before 2.0.5 left out (pinned memories, archive, versions) has been added.
    pub imported_v1_extras: bool,
    /// Each chat's Tools from talkdude 1 have been added (2.0.6).
    pub imported_v1_tools: bool,
    /// Speech model: "tiny" | "base".
    pub stt_model: String,
    /// Speech language: "auto" (Indonesian or English) | "id" | "en" | "any".
    pub stt_language: String,
    /// Gemini 3 thinking: "low" | "medium" | "high".
    #[serde(default = "high")]
    pub thinking_level: String,
    /// Gemini runs code to work things out.
    pub code_execution: bool,
    /// Gemini's content filter off (18+). The provider's own rules still apply.
    pub safety_off: bool,
    /// When a model hits its limit, another model answers.
    #[serde(default = "yes")]
    pub fallback: bool,
    /// The user's own instructions, added to every normal chat when switched on.
    pub instructions: Vec<Instruction>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            system_prompt: String::new(),
            theme: "system".into(),
            selected_model: String::new(),
            learning: true,
            web: false,
            think: false,
            auto_read: false,
            speech_rate: 1.0,
            imported_v1: false,
            imported_v1_extras: false,
            imported_v1_tools: false,
            stt_model: "tiny".into(),
            stt_language: "auto".into(),
            thinking_level: "high".into(),
            code_execution: false,
            safety_off: false,
            fallback: true,
            instructions: vec![],
        }
    }
}

pub fn load_settings(s: &Store) -> Settings {
    let mut st: Settings = s
        .setting("settings")
        .ok()
        .flatten()
        .and_then(|r| serde_json::from_str(&r).ok())
        .unwrap_or_default();
    if st.theme.is_empty() {
        st.theme = "system".into();
    }
    if st.stt_model.is_empty() {
        st.stt_model = "tiny".into();
    }
    if st.stt_language.is_empty() {
        st.stt_language = "auto".into();
    }
    if !["low", "medium", "high"].contains(&st.thinking_level.as_str()) {
        st.thinking_level = "high".into();
    }
    st
}

pub fn save_settings(s: &Store, st: &Settings) -> rusqlite::Result<()> {
    s.set_setting("settings", &serde_json::to_string(st).unwrap_or_default())
}

/// Built-ins (with the user's edits) and the user's own characters.
pub fn all_characters(s: &Store) -> rusqlite::Result<Vec<Character>> {
    let stored = s.stored_characters()?;
    let mut list: Vec<Character> = stored.iter().filter(|c| !c.id.starts_with("builtin-")).cloned().collect();
    for b in characters::built_in() {
        list.push(stored.iter().find(|c| c.id == b.id).cloned().unwrap_or(b));
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_urls() {
        assert_eq!(check_base_url("https://api.groq.com/openai/v1/").unwrap(), "https://api.groq.com/openai/v1");
        assert!(check_base_url("http://localhost:11434/v1").is_ok());
        assert!(check_base_url("http://192.168.1.20:11434/v1").is_ok());
        assert!(check_base_url("http://mybox.local:11434/v1").is_ok());
        assert!(check_base_url("http://api.example.com/v1").is_err());
        assert!(check_base_url("ftp://x").is_err());
        assert!(check_base_url("https://user:pw@api.example.com").is_err());
        assert!(check_base_url("https://").is_err());
    }

    #[test]
    fn settings_defaults() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(s.learning);
        assert_eq!(s.speech_rate, 1.0);
        let old: Settings = serde_json::from_str(r#"{"theme":"dark","selectedModel":"a::b"}"#).unwrap();
        assert!(old.learning && old.theme == "dark");
        assert!(old.fallback && old.thinking_level == "high" && old.instructions.is_empty());
    }
}
