//! Data shared by the backend and the UI. Everything here is plain data (serde),
//! so it crosses the Tauri bridge as JSON unchanged.

use serde::{Deserialize, Serialize};

/// Which wire protocol a provider speaks.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    /// Google Gemini (generativelanguage.googleapis.com).
    Gemini,
    /// OpenAI and every OpenAI-compatible server (Groq, OpenRouter, DeepSeek, Mistral, Ollama, ...).
    Openai,
    /// Anthropic Claude.
    Anthropic,
}

/// A provider as the UI sees it. The API key is never part of this: the backend
/// keeps keys to itself and only tells the UI whether one is saved.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub kind: ProviderKind,
    pub name: String,
    /// Base URL without trailing slash, e.g. https://api.openai.com/v1
    pub base_url: String,
    /// Model ids shown in the model picker.
    pub models: Vec<String>,
    /// True when an API key is saved for this provider (filled in by the backend).
    #[serde(default)]
    pub has_key: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Model,
}

/// A picture (or, for Gemini, a sound, video or PDF file) attached to a turn:
/// base64 without the data: prefix, or a file uploaded to Gemini's Files API.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    pub mime: String,
    /// Empty for an uploaded file.
    pub data: String,
    /// File name (sound, video and PDF files).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<RemoteFile>,
}

/// A big file kept by Gemini (Files API) for 48 hours.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RemoteFile {
    pub uri: String,
    /// The Gemini provider (API key) that uploaded it; only that key can read it.
    pub provider: String,
    /// When Gemini deletes it (ms since 1970).
    pub expires: i64,
    pub size: u64,
}

/// Tools switched on for one chat.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ChatTools {
    pub web: bool,
    pub think: bool,
    pub thinking_level: String,
    pub code_execution: bool,
}

/// One turn of the conversation as sent to a model.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Turn {
    pub role: Role,
    pub text: String,
    #[serde(default)]
    pub images: Vec<Image>,
}

/// Text read from an attached document (PDF, Word, text, code).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FileText {
    pub name: String,
    pub text: String,
    #[serde(default)]
    pub truncated: bool,
    /// Gemini gets the file itself (a PDF); this text is for other AIs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub native: bool,
}

/// What the UI asks the backend to answer (the backend reads the chat itself).
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AnswerOptions {
    /// Composite model id ("providerId::model" or "device::<key>").
    pub model: String,
    /// Search the web before answering.
    #[serde(default)]
    pub web: bool,
    /// On-device thinking models: think first (slower, better).
    #[serde(default)]
    pub think: bool,
    /// Write this answer again: a new version is added to that message.
    #[serde(default)]
    pub replace: Option<String>,
}

/// A request to a cloud provider (built by the backend).
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ChatRequest {
    pub provider_id: String,
    pub model: String,
    #[serde(default)]
    pub system: String,
    pub turns: Vec<Turn>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub prompt_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
}

/// Streamed from the backend to the UI while a reply is being written.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum StreamEvent {
    Text(String),
    Thinking(String),
    Usage(Usage),
    /// Something the user should know that is not an error (e.g. pictures were skipped).
    Notice(String),
    /// What the app is doing before the answer starts ("Searching the web…").
    Status(String),
    /// Web pages the answer used.
    Sources(Vec<crate::web::Source>),
    /// A memory change ("Saved to memory: …").
    Memory(String),
    /// A picture made by the model (Gemini image models).
    Image(Image),
    Error(String),
    Done,
}

/// Extra abilities of a request, used where the provider has them (Gemini).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct GenOptions {
    /// Think before answering (shown as "Thinking").
    pub think: bool,
    /// Gemini 3: "low" | "medium" | "high".
    pub thinking_level: String,
    /// Gemini runs Python to work things out.
    pub code_execution: bool,
    /// Gemini searches Google itself (grounding) instead of the app's web search.
    pub web_search: bool,
    /// Gemini's content filter off (BLOCK_NONE). The provider's own rules still apply.
    pub safety_off: bool,
    /// Only the chat, no extra settings: for models that refuse one of them.
    pub plain: bool,
}

impl Default for GenOptions {
    fn default() -> Self {
        GenOptions { think: true, thinking_level: "high".into(), code_execution: false, web_search: false, safety_off: false, plain: false }
    }
}

/// A saved conversation (list entry).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: String,
    pub title: String,
    /// Composite model id ("providerId::model").
    pub model: String,
    pub created: i64,
    pub updated: i64,
    /// Character this chat is with.
    #[serde(default)]
    pub character_id: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    /// Hidden from the main list (still searchable).
    #[serde(default)]
    pub archived: bool,
    /// Pinned memories: always sent to the AI in this chat.
    #[serde(default)]
    pub memories: Vec<PinnedMemory>,
    /// Tools of this chat (None: chats from before 2.0.6 use the current ones).
    #[serde(default)]
    pub tools: Option<ChatTools>,
}

/// A fact pinned to one chat.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PinnedMemory {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub created: i64,
}

/// Most pinned memories one chat keeps.
pub const MAX_PINNED: usize = 15;

/// A saved message.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub conversation_id: String,
    pub role: Role,
    pub text: String,
    #[serde(default)]
    pub thinking: String,
    #[serde(default)]
    pub images: Vec<Image>,
    /// Set when the reply failed; shown under the message.
    #[serde(default)]
    pub error: Option<String>,
    pub created: i64,
    #[serde(default)]
    pub files: Vec<FileText>,
    #[serde(default)]
    pub sources: Vec<crate::web::Source>,
    /// Other versions of an answer ("swipes"); empty when there is only one.
    #[serde(default)]
    pub variants: Vec<Variant>,
    /// Which of `variants` is shown.
    #[serde(default)]
    pub variant: usize,
    /// An edited message starts versions of the chat from here on ("‹ 1/2 ›"):
    /// all versions share this id. Empty when it was never edited.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub branch: String,
    /// Which version this is, and how many there are (filled in when loading).
    #[serde(default)]
    pub branch_index: usize,
    #[serde(default)]
    pub branch_count: usize,
}

/// One version of an answer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Variant {
    pub text: String,
    pub thinking: String,
    pub sources: Vec<crate::web::Source>,
    pub error: Option<String>,
    /// Pictures the AI made for this version.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Image>,
}

impl Message {
    pub fn as_variant(&self) -> Variant {
        Variant {
            text: self.text.clone(),
            thinking: self.thinking.clone(),
            sources: self.sources.clone(),
            error: self.error.clone(),
            images: if self.role == Role::Model { self.images.clone() } else { vec![] },
        }
    }
    /// Shows version `i` (keeps the list).
    pub fn show_variant(&mut self, i: usize) {
        if let Some(v) = self.variants.get(i).cloned() {
            self.text = v.text;
            self.thinking = v.thinking;
            self.sources = v.sources;
            self.error = v.error;
            if self.role == Role::Model {
                self.images = v.images;
            }
            self.variant = i;
        }
    }
    /// Adds a new version of this answer and shows it.
    pub fn push_variant(&mut self, v: Variant) {
        if self.variants.is_empty() {
            self.variants.push(self.as_variant());
        } else {
            let cur = self.as_variant();
            if let Some(slot) = self.variants.get_mut(self.variant) {
                *slot = cur;
            }
        }
        self.variants.push(v);
        let last = self.variants.len() - 1;
        self.show_variant(last);
    }
}

/// Separator in composite model ids: "providerId::model".
pub const MODEL_SEP: &str = "::";

pub fn make_model_id(provider_id: &str, model: &str) -> String {
    format!("{provider_id}{MODEL_SEP}{model}")
}

/// Splits "providerId::model". Returns None when there is no separator.
pub fn split_model_id(id: &str) -> Option<(&str, &str)> {
    id.split_once(MODEL_SEP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_ids_round_trip() {
        let id = make_model_id("groq", "qwen/qwen3-32b");
        assert_eq!(split_model_id(&id), Some(("groq", "qwen/qwen3-32b")));
        assert_eq!(split_model_id("plain"), None);
    }

    #[test]
    fn variants() {
        let mut m = Message {
            id: "m".into(), conversation_id: "c".into(), role: Role::Model, text: "one".into(), thinking: String::new(),
            images: vec![], error: None, created: 0, files: vec![], sources: vec![], variants: vec![], variant: 0, branch: String::new(), branch_index: 0, branch_count: 0,
        };
        m.push_variant(Variant { text: "two".into(), ..Default::default() });
        assert_eq!((m.text.as_str(), m.variants.len(), m.variant), ("two", 2, 1));
        m.show_variant(0);
        assert_eq!(m.text, "one");
        m.push_variant(Variant { text: "three".into(), ..Default::default() });
        assert_eq!(m.variants.iter().map(|v| v.text.as_str()).collect::<Vec<_>>(), ["one", "two", "three"]);
        assert_eq!(m.variant, 2);
    }

    #[test]
    fn stream_event_json_shape() {
        let j = serde_json::to_string(&StreamEvent::Text("hi".into())).unwrap();
        assert_eq!(j, r#"{"type":"text","value":"hi"}"#);
        let j = serde_json::to_string(&StreamEvent::Done).unwrap();
        assert_eq!(j, r#"{"type":"done"}"#);
    }
}
