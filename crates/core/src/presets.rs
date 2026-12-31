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
    /// Ollama runs on this computer; OVHcloud and Kilo answer without an account.
    pub needs_key: bool,
    /// What to know before using it.
    pub note: &'static str,
}

/// Servers on the internet that answer without a key (their free models, a few messages a minute).
const KEYLESS_HOSTS: &[&str] = &["oai.endpoints.kepler.ai.cloud.ovh.net", "ai-gateway.kilo.ai", "api.kilo.ai"];

/// True for a provider that needs no key although it is on the internet.
pub fn keyless(base_url: &str) -> bool {
    let host = base_url.trim().strip_prefix("https://").and_then(|r| r.split(['/', '?', '#']).next()).unwrap_or("");
    KEYLESS_HOSTS.contains(&host.to_ascii_lowercase().as_str())
}

pub const PRESETS: &[Preset] = &[
    Preset {
        key: "ovh",
        name: "OVHcloud (free, no key)",
        kind: ProviderKind::Openai,
        base_url: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1",
        models: &["gpt-oss-120b", "Qwen3.8-27B", "Qwen3.5-397B-A17B", "Qwen3.5-9B", "gpt-oss-20b"],
        key_url: "",
        free: true,
        needs_key: false,
        note: "No account needed. OVHcloud, a French company, says it doesn't store what you send. Each model takes 2 messages a minute, so talkdude takes turns between them.",
    },
    Preset {
        key: "kilo",
        name: "Kilo (free, no key)",
        kind: ProviderKind::Openai,
        base_url: "https://ai-gateway.kilo.ai/api/v1",
        models: &["kilo-auto/free", "google/gemma-4-26b-a4b-it:free", "openrouter/free"],
        key_url: "",
        free: true,
        needs_key: false,
        note: "No account needed. The companies behind these free models may keep what you send and use it to improve their services: don't share anything private.",
    },
    Preset {
        key: "gemini",
        name: "Google Gemini (free tier)",
        kind: ProviderKind::Gemini,
        base_url: "https://generativelanguage.googleapis.com/v1beta",
        models: &["gemini-3.5-flash-lite", "gemini-3.1-flash-lite", "gemma-4-31b-it", "gemma-4-26b-a4b-it", "gemini-3.8-flash"],
        key_url: "https://aistudio.google.com/apikey",
        free: true,
        needs_key: true,
        note: "",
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
        note: "",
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
        note: "",
    },
    Preset {
        key: "zai",
        name: "Z.ai GLM (free models)",
        kind: ProviderKind::Openai,
        base_url: "https://api.z.ai/api/paas/v4",
        // Its other models cost money, also those with similar names.
        models: &["glm-4.7-flash", "glm-4.6v-flash"],
        key_url: "https://z.ai/manage-apikey/apikey-list",
        free: true,
        needs_key: true,
        note: "",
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
        note: "",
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
        note: "",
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
        note: "",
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
        note: "",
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
        note: "",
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
        note: "",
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
        note: "",
    },
];

pub fn preset(key: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.key == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_known_servers_need_no_key() {
        for p in PRESETS.iter().filter(|p| p.base_url.starts_with("https://")) {
            assert_eq!(keyless(p.base_url), !p.needs_key, "{}", p.key);
        }
        assert!(!keyless("https://ai-gateway.kilo.ai.example.com/v1"));
        assert!(!keyless("http://ai-gateway.kilo.ai/api/v1"));
    }
}
