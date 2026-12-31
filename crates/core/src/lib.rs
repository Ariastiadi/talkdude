//! talkdude core: everything that is the same in the app backend and the UI.

pub mod cards;
pub mod characters;
pub mod device;
pub mod highlight;
pub mod markdown;
pub mod memory;
pub mod models;
pub mod web;
pub mod presets;
pub mod prompt;
pub mod protocol;
pub mod speech;
pub mod types;

#[cfg(feature = "net")]
pub mod net;

pub use types::*;

/// Short title from the first user message.
pub fn title_from(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let line = line.trim_start_matches(['#', '>', '-', '*', ' ']);
    let mut t: String = line.chars().take(48).collect();
    if line.chars().count() > 48 {
        t = t.trim_end().to_string();
        t.push('…');
    }
    if t.is_empty() {
        "New chat".to_string()
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn titles() {
        assert_eq!(super::title_from("\n\n# Hello there\nmore"), "Hello there");
        assert_eq!(super::title_from("   "), "New chat");
        let long = "a".repeat(60);
        assert_eq!(super::title_from(&long).chars().count(), 49);
    }
}
