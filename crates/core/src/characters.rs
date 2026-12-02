//! Characters (Chai / Character.AI style) and the user's persona.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Character {
    pub id: String,
    pub name: String,
    /// An emoji, or a data: URL picture.
    pub avatar: String,
    pub tagline: String,
    pub personality: String,
    pub scenario: String,
    pub greeting: String,
    pub example_dialogue: String,
    pub tags: Vec<String>,
    /// Quick picks from the creator: personality traits (up to 6),
    /// what the character is to the user, and how they write.
    pub traits: Vec<String>,
    pub relation: String,
    pub style: Vec<String>,
    pub built_in: bool,
    /// A built-in the user edited (stored under the same id).
    pub customized: bool,
    pub updated: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Persona {
    pub name: String,
    pub description: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Starter {
    id: String,
    name: String,
    avatar: String,
    tagline: String,
    personality: String,
    scenario: String,
    greeting: String,
    example_dialogue: String,
    tags: Vec<String>,
}

/// The characters that come with the app.
pub fn built_in() -> Vec<Character> {
    let list: Vec<Starter> = serde_json::from_str(include_str!("characters.json")).unwrap_or_default();
    list.into_iter()
        .map(|s| Character {
            id: format!("builtin-{}", s.id),
            name: s.name,
            avatar: s.avatar,
            tagline: s.tagline,
            personality: s.personality,
            scenario: s.scenario,
            greeting: s.greeting,
            example_dialogue: s.example_dialogue,
            tags: s.tags,
            traits: vec![],
            relation: String::new(),
            style: vec![],
            built_in: true,
            customized: false,
            updated: 0,
        })
        .collect()
}

pub fn fill_names(text: &str, char_name: &str, user_name: &str) -> String {
    let user = if user_name.trim().is_empty() { "the user" } else { user_name.trim() };
    text.replace("{{char}}", char_name).replace("{{user}}", user)
}

pub fn character_prompt(c: &Character, persona: &Persona) -> String {
    let user = if persona.name.trim().is_empty() { "the user" } else { persona.name.trim() };
    let mut s = format!(
        "You are {}. Stay fully in character in this roleplay chat with {user}.\n\
         Write only your own character's words and actions; never speak or act for the user. Use *asterisks* for actions. \
         Keep replies vivid but not overly long, and keep the story moving.\nReply in the language the user writes in.",
        c.name
    );
    let fill = |t: &str| fill_names(t.trim(), &c.name, &persona.name);
    let quick = quick_profile(c, user);
    if !c.personality.trim().is_empty() || !quick.is_empty() {
        let body = [quick, fill(&c.personality)].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n");
        s.push_str(&format!("\n\n[Character]\n{body}"));
    }
    if !c.scenario.trim().is_empty() {
        s.push_str(&format!("\n\n[Scenario]\n{}", fill(&c.scenario)));
    }
    if !c.example_dialogue.trim().is_empty() {
        s.push_str(&format!("\n\n[Example dialogue, for style only]\n{}", fill(&c.example_dialogue)));
    }
    s
}

/// Options offered by the character creator.
pub const TRAITS: &[&str] = &[
    "Cheerful", "Caring", "Witty", "Sarcastic", "Shy", "Confident", "Calm", "Chaotic",
    "Wise", "Mysterious", "Playful", "Flirty", "Grumpy", "Nerdy", "Brave", "Dramatic",
];
pub const RELATIONS: &[&str] = &["Friend", "Best friend", "Partner", "Crush", "Mentor", "Sibling", "Rival", "Coworker", "Stranger"];
pub const STYLES: &[&str] = &["Casual", "Formal", "Short replies", "Long replies", "Uses emojis", "Describes actions", "Funny", "Poetic"];

/// The creator's quick picks as plain sentences.
pub fn quick_profile(c: &Character, user: &str) -> String {
    let mut out = Vec::new();
    if !c.traits.is_empty() {
        out.push(format!("Personality: {}.", c.traits.join(", ").to_lowercase()));
    }
    if !c.relation.trim().is_empty() {
        out.push(format!("{} is {user}'s {}.", c.name, c.relation.trim().to_lowercase()));
    }
    if !c.style.is_empty() {
        out.push(format!("Writing style: {}.", c.style.join(", ").to_lowercase()));
    }
    out.join(" ")
}

pub fn persona_prompt(p: &Persona) -> Option<String> {
    if p.name.trim().is_empty() && p.description.trim().is_empty() {
        return None;
    }
    let mut s = String::from("[About the user]");
    if !p.name.trim().is_empty() {
        s.push_str(&format!("\nName: {}", p.name.trim()));
    }
    if !p.description.trim().is_empty() {
        s.push('\n');
        s.push_str(p.description.trim());
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starters_load() {
        let b = built_in();
        assert_eq!(b.len(), 8);
        assert!(b.iter().all(|c| c.id.starts_with("builtin-") && !c.greeting.is_empty()));
    }

    #[test]
    fn prompt_fills_names() {
        let c = &built_in()[0];
        let p = character_prompt(c, &Persona { name: "Ari".into(), description: String::new() });
        assert!(p.starts_with(&format!("You are {}", c.name)));
        assert!(!p.contains("{{char}}") && !p.contains("{{user}}"));
        assert!(p.contains("Ari"));
    }
}
