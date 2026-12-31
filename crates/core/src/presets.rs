//! Providers offered when the user adds one. Free options first.
//! The model names are only a start: they are checked against the provider's own list
//! when it is added, and again when one stops working (see `models`).

use crate::types::ProviderKind;

pub struct Preset {
    pub key: &'static str,
    pub name: &'static str,
    pub kind: ProviderKind,
    pub base_url: &'static str,
    pub models: &'static [&'static str],
    /// Where to get a key.
    pub key_url: &'static str,
    pub free: bool,
    /// Ollama runs on this computer and needs no key.
    pub needs_key: bool,
}

pub const PRESETS: &[Preset] = &[
    Preset {
        key: "gemini",
        name: "Google Gemini (free tier)",
        kind: ProviderKind::Gemini,
        base_url: "https://generativelanguage.googleapis.com/v1beta",
        models: &["gemini-3.5-flash-lite", "gemini-3.1-flash-lite", "gemma-4-31b-it", "gemma-4-26b-a4b-it", "gemini-3.8-flash"],
        key_url: "https://aistudio.google.com/apikey",
        free: true,
        needs_key: true,
    },
    Preset {
        key: "openrouter-free",
        name: "OpenRouter (free models)",
        kind: ProviderKind::Openai,
        base_url: "https://openrouter.ai/api/v1",
        // Picks a free model that works right now; the named ones change every few weeks.
        models: &["openrouter/free"],
        key_url: "https://openrouter.ai/keys",
        free: true,
        needs_key: true,
    },
    Preset {
        key: "groq",
        name: "Groq (free, fast)",
        kind: ProviderKind::Openai,
        base_url: "https://api.groq.com/openai/v1",
        models: &["openai/gpt-oss-120b", "qwen/qwen3.8-27b", "openai/gpt-oss-20b"],
        key_url: "https://console.groq.com/keys",
        free: true,
        needs_key: true,
    },
    Preset {
        key: "ollama",
        name: "Ollama local (free, offline)",
        kind: ProviderKind::Openai,
        base_url: "http://localhost:11434/v1",
        models: &["llama3.2"],
        key_url: "https://ollama.com/download",
        free: true,
        needs_key: false,
    },
    Preset {
        key: "openai",
        name: "OpenAI",
        kind: ProviderKind::Openai,
        base_url: "https://api.openai.com/v1",
        models: &["gpt-4.1", "gpt-4.1-mini", "o4-mini"],
        key_url: "https://platform.openai.com/api-keys",
        free: false,
        needs_key: true,
    },
    Preset {
        key: "anthropic",
        name: "Claude (Anthropic)",
        kind: ProviderKind::Anthropic,
        base_url: "https://api.anthropic.com/v1",
        models: &["claude-sonnet-4-5", "claude-haiku-4-5"],
        key_url: "https://console.anthropic.com/settings/keys",
        free: false,
        needs_key: true,
    },
    Preset {
        key: "deepseek",
        name: "DeepSeek",
        kind: ProviderKind::Openai,
        base_url: "https://api.deepseek.com/v1",
        models: &["deepseek-chat", "deepseek-reasoner"],
        key_url: "https://platform.deepseek.com/api_keys",
        free: false,
        needs_key: true,
    },
    Preset {
        key: "mistral",
        name: "Mistral",
        kind: ProviderKind::Openai,
        base_url: "https://api.mistral.ai/v1",
        models: &["mistral-large-latest", "mistral-small-latest"],
        key_url: "https://console.mistral.ai/api-keys",
        free: false,
        needs_key: true,
    },
    Preset {
        key: "openrouter",
        name: "OpenRouter (all models)",
        kind: ProviderKind::Openai,
        base_url: "https://openrouter.ai/api/v1",
        models: &["openai/gpt-4.1-mini", "anthropic/claude-sonnet-4.5", "deepseek/deepseek-chat-v3.1"],
        key_url: "https://openrouter.ai/keys",
        free: false,
        needs_key: true,
    },
    Preset {
        key: "custom",
        name: "Other OpenAI-compatible",
        kind: ProviderKind::Openai,
        base_url: "https://",
        models: &[],
        key_url: "",
        free: false,
        needs_key: true,
    },
];

pub fn preset(key: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.key == key)
}
