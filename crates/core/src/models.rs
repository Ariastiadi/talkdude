//! Choosing models from a provider's own list. Providers, the free ones most of all,
//! retire models every few weeks, so names written into the app don't last.

/// Words in the names of models that don't chat.
const NOT_CHAT: &[&str] = &[
    "whisper", "tts", "orpheus", "guard", "embed", "rerank", "moderation", "image", "imagen", "dall-e", "veo", "sora", "lyria",
    "audio", "realtime", "transcribe", "speech", "ocr", "toolcall", "aqa", "live", "robotics", "computer-use", "deep-research",
    "nano-banana", "parakeet", "davinci", "babbage", "-instruct-0914", "bge-", "diffusion", "olala",
];

pub fn can_chat(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    !NOT_CHAT.iter().any(|w| id.contains(w))
}

/// Free models of OpenRouter, Kilo (and their routers that pick one) and Z.ai.
pub fn is_free_id(id: &str) -> bool {
    id.ends_with(":free") || matches!(id, "openrouter/free" | "kilo-auto/free" | "glm-4.7-flash" | "glm-4.5-flash" | "glm-4.6v-flash")
}

/// Lower is better: quick, roomy and dependable models first.
fn rank(id: &str) -> u8 {
    let id = id.to_ascii_lowercase();
    let has = |w: &str| id.contains(w);
    if id == "openrouter/free" || id == "kilo-auto/free" {
        0
    } else if has("gemini-1") || has("gemini-2") {
        9
    } else if has("preview") || has("experimental") || has("latest") {
        7
    } else if has("flash-lite") {
        1
    } else if has("gpt-oss-120b") {
        2
    } else if has("gemma-4") {
        3
    } else if has("qwen3") || has("glm-") || has("nemotron-3") || has("sonnet") || has("-mini") || has("deepseek-chat") {
        4
    } else if has("flash") || has("haiku") || has("gpt-oss-20b") {
        5
    } else if has("-pro") || has("opus") || has("argon") {
        8
    } else {
        6
    }
}

fn numbers(id: &str) -> Vec<u64> {
    id.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect()
}

/// The best few chat models of a provider.
pub fn recommended(available: &[String], n: usize) -> Vec<String> {
    let mut ids: Vec<&String> = available.iter().filter(|m| can_chat(m)).collect();
    // Among equals the highest numbers come first ("3.5" before "3.1"), else the provider's order.
    ids.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| numbers(b).cmp(&numbers(a))));
    ids.into_iter().take(n).cloned().collect()
}

/// Keeps the saved models the provider still has. When some are gone (or none were
/// saved), its best ones take their place.
pub fn refreshed(saved: &[String], available: &[String]) -> Vec<String> {
    if available.is_empty() {
        return saved.to_vec();
    }
    // "x:online" is "x" with an extra; "x:free" is a model of its own.
    let there = |m: &String| {
        let base = [":online", ":nitro", ":floor"].iter().find_map(|s| m.strip_suffix(s)).unwrap_or(m);
        available.iter().any(|a| a == m || a == base)
    };
    let mut out: Vec<String> = saved.iter().filter(|m| there(m)).cloned().collect();
    if out.is_empty() || out.len() < saved.len() {
        let want = saved.len().clamp(3, 8);
        for m in recommended(available, 12) {
            if out.len() >= want {
                break;
            }
            if !out.contains(&m) {
                out.push(m);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn retired_groq_models_are_replaced() {
        let now = v(&["whisper-large-v3", "openai/gpt-oss-20b", "openai/gpt-oss-120b", "openai/gpt-oss-safeguard-20b", "qwen/qwen3.8-27b", "canopylabs/orpheus-v1-english"]);
        assert_eq!(refreshed(&v(&["llama-3.3-70b-versatile", "qwen/qwen3-32b"]), &now), v(&["openai/gpt-oss-120b", "qwen/qwen3.8-27b", "openai/gpt-oss-20b"]));
    }

    #[test]
    fn models_that_still_exist_stay() {
        let now = v(&["a", "b", "c", "openrouter/free"]);
        assert_eq!(refreshed(&v(&["b", "a:online"]), &now), v(&["b", "a:online"]));
        assert_eq!(refreshed(&v(&["b"]), &[]), v(&["b"]), "an empty list changes nothing");
        let r = refreshed(&v(&["b", "old:free"]), &now);
        assert_eq!(r[..2], v(&["b", "openrouter/free"]));
    }

    #[test]
    fn openrouter_free_list() {
        // The real list of 31 December 2026.
        let now = v(&["prime-intellect/intellect-4:free", "~recursive/flint-latest:free", "recursive/flint-v1.1:free", "scaledown/toolcall:free",
            "liquid/lfm-3-1.7b:free", "particle-ai/particle-1:free", "nvidia/nemotron-3.5-super-vl:free", "~z-ai/glm-latest:free", "z-ai/glm-5.3:free",
            "nvidia/nemotron-3.5-lightning:free", "nvidia/nemotron-3-ultra-550b-a55b:free", "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free",
            "google/gemma-4-26b-a4b-it:free", "google/gemma-4-31b-it:free", "openrouter/free"]);
        let best = recommended(&now, 5);
        assert_eq!(best, v(&["openrouter/free", "google/gemma-4-31b-it:free", "google/gemma-4-26b-a4b-it:free", "z-ai/glm-5.3:free", "nvidia/nemotron-3-ultra-550b-a55b:free"]));
        assert!(refreshed(&v(&["meta-llama/llama-3.3-70b-instruct:free"]), &now).contains(&"openrouter/free".to_string()));
    }

    #[test]
    fn servers_without_a_key() {
        let ovh = v(&["bge-m3", "Olala-v1.0-translate", "Qwen3Guard-Gen-8B", "stable-diffusion-xl-base-v10", "whisper-large-v3-turbo", "Mistral-Small-3.2-24B-Instruct-2506", "Qwen3.5-9B", "Qwen3.8-27B", "gpt-oss-20b", "gpt-oss-120b"]);
        assert_eq!(recommended(&ovh, 4), v(&["gpt-oss-120b", "Qwen3.8-27B", "Qwen3.5-9B", "gpt-oss-20b"]));
        assert_eq!(recommended(&v(&["google/gemma-4-26b-a4b-it:free", "openrouter/free", "kilo-auto/free"]), 3), v(&["openrouter/free", "kilo-auto/free", "google/gemma-4-26b-a4b-it:free"]));
        assert!(is_free_id("glm-4.7-flash") && !is_free_id("glm-5.3-flash") && !is_free_id("glm-4.7-flashx"));
    }

    #[test]
    fn gemini_starts_with_the_roomy_free_models() {
        let now = v(&["gemini-2.5-flash", "gemini-3.1-flash-lite", "gemini-3.5-flash-lite", "gemini-3.8-flash", "gemma-4-31b-it", "gemini-embedding-2", "gemini-3.1-flash-image", "gemini-3.1-pro-preview", "gemini-flash-lite-latest"]);
        assert_eq!(recommended(&now, 4), v(&["gemini-3.5-flash-lite", "gemini-3.1-flash-lite", "gemma-4-31b-it", "gemini-3.8-flash"]));
    }
}
