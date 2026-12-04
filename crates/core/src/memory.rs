//! Long-term memory: notes about the user, spoken memory commands, and picking
//! the notes that matter for a message. English and Indonesian.
//!
//!   "Save to memory: I'm allergic to peanuts"      -> save
//!   "I prefer short answers, save this to memory"   -> save
//!   "Simpan ke memori bahwa namaku Ari"             -> save
//!   "Remember that my cat is called Miso"           -> save (normal chats only)
//!   "Forget that I like jazz" / "Lupakan soal jazz" -> forget (normal chats only)
//!   "Delete my cat's name from memory"              -> forget

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub text: String,
    pub created: i64,
    pub updated: i64,
    /// How often the note was given to the AI.
    #[serde(default)]
    pub uses: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Save(String),
    Forget(String),
}

const SAVE_VERB: &str = r"(?:save|add|store|put|write|keep|simpan(?:kan)?|tambah(?:kan)?|masukkan|catat(?:kan)?)";
const THIS: &str = r"(?:this|that|it|these|ini|itu)";
const TO: &str = r"(?:to|in|into|ke|di|dalam)";
const MEMORY: &str = r"(?:memory|memories|memori|ingatan)";
const POLITE: &str = r"(?:please |pls |tolong |coba |hey |hi |ok |oke )*";

struct Patterns {
    save_leading: Regex,
    save_trailing: Regex,
    remember: Regex,
    question_start: Regex,
    forget: Regex,
    forget_from: Regex,
    filler: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| Patterns {
        save_leading: Regex::new(&format!(
            r"(?is)^{POLITE}{SAVE_VERB}\s+(?:{THIS}\s+)?{TO}\s+(?:my\s+|your\s+|the\s+|kamu\s+)?{MEMORY}\b(?:\s+(?:that|bahwa|kalau|kalo))?[\s:,.\-–]*(.*)$"
        ))
        .unwrap(),
        save_trailing: Regex::new(&format!(
            r"(?is)^(.*?)[\s,.;\-–]+(?:and |dan |terus )?{POLITE}{SAVE_VERB}\s+(?:{THIS}\s+)?{TO}\s+(?:my\s+)?{MEMORY}[\s.!]*$"
        ))
        .unwrap(),
        remember: Regex::new(&format!(
            r"(?is)^{POLITE}(?:remember|ingat(?:lah|kan)?|jangan lupa|don'?t forget|catat bahwa)(?:[^\p{{L}}]|$)\s*(?:(?:ya|bahwa|kalau|kalo|that|this|ini)(?:[^\p{{L}}]|$))?[\s:,.\-–]*(.{{4,}})$"
        ))
        .unwrap(),
        question_start: Regex::new(r"(?i)^(when|how|what|why|who|where|if|the time|kapan|bagaimana|gimana|apa|kenapa|siapa|gak|ga|nggak|ngga|tidak|kah)\b").unwrap(),
        forget: Regex::new(&format!(
            r"(?is)^{POLITE}(?:forget|lupakan|lupain)(?:[^\p{{L}}]|$)\s*(?:(?:that|about|tentang|soal|bahwa)(?:[^\p{{L}}]|$))?[\s:,.\-–]*(.{{3,}})$"
        ))
        .unwrap(),
        forget_from: Regex::new(&format!(
            r"(?is)^{POLITE}(?:remove|delete|hapus(?:kan)?|buang)\s+(.{{3,}}?)\s+(?:from|dari)\s+(?:my\s+)?{MEMORY}[\s.!]*$"
        ))
        .unwrap(),
        filler: Regex::new(r"(?i)^(please|pls|tolong|ya|dong|deh|now|sekarang)$").unwrap(),
    })
}

fn clean(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let quotes: &[char] = &['"', '\'', '“', '”', '‘', '’', '`'];
    let s = s.trim_matches(quotes);
    let s = s.trim_start_matches([' ', ':', ',', '.', '-', '–']);
    let s = s.trim_end_matches([' ', ',', ';', ':', '-', '–']);
    s.trim().to_string()
}

/// Looks for a memory command. `loose` is false in character chats, where
/// "remember that…" is usually part of the story.
pub fn parse_command(text: &str, loose: bool) -> Option<Command> {
    let t = text.trim();
    if t.is_empty() || t.chars().count() > 600 {
        return None;
    }
    let p = patterns();
    if let Some(c) = p.forget_from.captures(t) {
        let v = clean(&c[1]);
        if v.chars().count() >= 3 {
            return Some(Command::Forget(v));
        }
    }
    if let Some(c) = p.save_leading.captures(t) {
        let v = clean(c.get(1).map(|m| m.as_str()).unwrap_or(""));
        return Some(Command::Save(if p.filler.is_match(&v) { String::new() } else { v }));
    }
    if let Some(c) = p.save_trailing.captures(t) {
        let v = clean(&c[1]);
        if v.chars().count() >= 4 {
            return Some(Command::Save(v));
        }
    }
    if !loose {
        return None;
    }
    let is_question = t.trim_end().ends_with('?');
    if let Some(c) = p.remember.captures(t) {
        let v = clean(&c[1]);
        if v.chars().count() >= 4 && !p.question_start.is_match(&v) && !is_question {
            return Some(Command::Save(v));
        }
    }
    if let Some(c) = p.forget.captures(t) {
        let v = clean(&c[1]);
        if v.chars().count() >= 3 && !is_question {
            return Some(Command::Forget(v));
        }
    }
    None
}

const STOP: &str = "the a an and or but if then so to of in on at for with from by is are was were be been am i you he she it we they me my \
your our their this that these those do does did have has had not no yes just really very can could would should will \
yang dan atau di ke dari ini itu aku saya kamu dia kita kami mereka ada tidak bukan juga sudah belum akan bisa mau \
untuk dengan pada dalam karena jadi kalau apa siapa kenapa gimana ya sih dong kok aja deh nih";

fn stopwords() -> &'static HashSet<&'static str> {
    static S: OnceLock<HashSet<&'static str>> = OnceLock::new();
    S.get_or_init(|| STOP.split(' ').collect())
}

/// Rough word stem (English and Indonesian), so "cats"/"cat" and "kucingku"/"kucing" match.
pub fn stem(w: &str) -> String {
    let mut x = w.to_string();
    let n = |x: &String| x.chars().count();
    if n(&x) > 5 {
        for suf in ["nya", "ku", "mu", "lah", "kah", "pun"] {
            if let Some(s) = x.strip_suffix(suf) {
                x = s.to_string();
                break;
            }
        }
    }
    if n(&x) > 6 {
        for pre in ["meng", "meny", "mem", "men", "me", "ber", "be", "di", "ter", "pe", "ke", "se"] {
            if let Some(s) = x.strip_prefix(pre) {
                x = s.to_string();
                break;
            }
        }
    }
    if n(&x) > 5 {
        for suf in ["kan", "an", "i"] {
            if let Some(s) = x.strip_suffix(suf) {
                x = s.to_string();
                break;
            }
        }
    }
    // Short plurals too: "cats" → "cat".
    if n(&x) == 4 && x.ends_with('s') && !x.ends_with("ss") && !x.ends_with("us") && !x.ends_with("is") {
        x.pop();
    } else if n(&x) > 4 {
        if let Some(s) = x.strip_suffix("ies") {
            x = format!("{s}y");
        } else {
            // "watches" → "watch", but "likes" → "like" (not "lik").
            let es = ["sses", "xes", "zes", "ches", "shes"].iter().any(|e| x.ends_with(e));
            if es {
                x.truncate(x.len() - 2);
            } else if x.ends_with('s') && !x.ends_with("ss") {
                x.pop();
            } else {
                for suf in ["ing", "ed"] {
                    if let Some(s) = x.strip_suffix(suf) {
                        x = s.to_string();
                        // "liked"/"liking" → "like", "named" → "name" (short consonant-vowel-consonant stems).
                        let c: Vec<char> = x.chars().collect();
                        let vowel = |ch: char| "aeiou".contains(ch);
                        if c.len() == 3 && !vowel(c[0]) && vowel(c[1]) && !vowel(c[2]) && !"wxy".contains(c[2]) {
                            x.push('e');
                        }
                        break;
                    }
                }
            }
        }
    }
    x
}

const TOPICS: &[(&str, &[&str])] = &[
    ("food", &["food", "eat", "meal", "dish", "cook", "recipe", "spicy", "breakfast", "lunch", "dinner", "makan", "makanan", "masak", "pedas", "sarapan", "rendang", "nasi", "sate", "bakso", "mie", "pizza", "burger", "sushi", "vegetarian", "vegan", "halal", "kuliner"]),
    ("drink", &["drink", "coffee", "tea", "juice", "milk", "beer", "wine", "soda", "minum", "minuman", "kopi", "teh", "jus", "susu", "latte", "espresso", "boba", "cappuccino"]),
    ("family", &["family", "wife", "husband", "son", "daughter", "child", "children", "kid", "mother", "father", "mom", "dad", "brother", "sister", "parent", "keluarga", "istri", "suami", "anak", "ibu", "ayah", "bapak", "mama", "papa", "kakak", "adik", "cucu"]),
    ("pet", &["pet", "cat", "dog", "fish", "bird", "rabbit", "hamster", "kucing", "anjing", "ikan", "burung", "kelinci", "peliharaan"]),
    ("work", &["work", "job", "office", "company", "boss", "career", "colleague", "meeting", "salary", "kerja", "pekerjaan", "kantor", "perusahaan", "bos", "karier", "rekan", "rapat", "komisaris", "direktur", "manager", "engineer", "developer"]),
    ("study", &["school", "study", "college", "university", "campus", "exam", "class", "student", "sekolah", "kuliah", "kampus", "ujian", "kelas", "belajar", "skripsi", "mahasiswa", "siswa"]),
    ("place", &["live", "city", "country", "home", "house", "address", "town", "tinggal", "kota", "negara", "rumah", "alamat", "jakarta", "bandung", "surabaya", "bali", "yogyakarta", "indonesia", "domisili"]),
    ("hobby", &["hobby", "like", "love", "enjoy", "favorite", "favourite", "play", "game", "music", "song", "movie", "film", "book", "read", "sport", "football", "hobi", "suka", "senang", "favorit", "main", "musik", "lagu", "nonton", "buku", "baca", "olahraga", "bola"]),
    ("health", &["gym", "run", "diet", "sleep", "allergy", "allergic", "lari", "tidur", "alergi"]),
    ("language", &["english", "indonesian", "language", "bahasa", "inggris", "jawa", "sunda"]),
    ("style", &["short", "long", "answer", "reply", "formal", "casual", "tone", "explain", "singkat", "panjang", "jawaban", "santai", "penjelasan"]),
    ("name", &["name", "called", "nama", "panggil", "dipanggil"]),
    ("money", &["money", "budget", "save", "invest", "stock", "crypto", "uang", "anggaran", "tabungan", "investasi", "saham", "kripto"]),
    ("tech", &["app", "phone", "laptop", "computer", "code", "program", "android", "windows", "aplikasi", "komputer", "coding", "github"]),
    ("travel", &["travel", "trip", "holiday", "vacation", "flight", "hotel", "liburan", "jalan", "perjalanan", "mudik", "pesawat"]),
    ("plan", &["plan", "goal", "want", "dream", "tomorrow", "next", "rencana", "tujuan", "ingin", "pengen", "mimpi", "besok", "target"]),
];

fn topic_of() -> &'static HashMap<String, &'static str> {
    static T: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    T.get_or_init(|| {
        let mut m = HashMap::new();
        for (topic, list) in TOPICS {
            for w in *list {
                m.insert(stem(w), *topic);
            }
        }
        m
    })
}

pub fn words(s: &str) -> Vec<String> {
    let lower = s.to_lowercase();
    lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3 && !stopwords().contains(w))
        .map(stem)
        .collect()
}

fn features(s: &str) -> HashSet<String> {
    let mut f = HashSet::new();
    for w in words(s) {
        if let Some(t) = topic_of().get(&w) {
            f.insert(format!("#{t}"));
        }
        f.insert(w);
    }
    f
}

pub fn similarity(a: &str, b: &str) -> f64 {
    let a: HashSet<String> = words(a).into_iter().collect();
    let b: HashSet<String> = words(b).into_iter().collect();
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.iter().filter(|w| b.contains(*w)).count();
    inter as f64 / a.len().min(b.len()) as f64
}

/// True when (almost) every word of `a` is also in `b`.
pub fn covered_by(a: &str, b: &str) -> bool {
    let a: HashSet<String> = words(a).into_iter().collect();
    let b: HashSet<String> = words(b).into_iter().collect();
    if a.is_empty() {
        return true;
    }
    a.iter().filter(|w| b.contains(*w)).count() as f64 / a.len() as f64 >= 0.9
}

/// What adding `text` should do to the notes.
#[derive(Debug, PartialEq)]
pub enum AddPlan {
    /// Already known (an equal or more detailed note exists).
    Known(String),
    /// Replaces this note (same fact, new detail).
    Replace(String),
    New,
}

pub fn plan_add(notes: &[Note], text: &str) -> AddPlan {
    for n in notes {
        if n.text.eq_ignore_ascii_case(text) || covered_by(text, &n.text) {
            return AddPlan::Known(n.id.clone());
        }
    }
    for n in notes {
        if similarity(text, &n.text) >= 0.7 {
            return AddPlan::Replace(n.id.clone());
        }
    }
    AddPlan::New
}

/// The note that best matches a "forget …" request, if the match is clear.
pub fn best_match(notes: &[Note], query: &str) -> Option<String> {
    let q: HashSet<String> = words(query).into_iter().collect();
    if q.is_empty() {
        return None;
    }
    let mut best: Option<(String, f64)> = None;
    // Deleting the wrong note is worse than asking again, so the match must be clear:
    // most of the request's words, and at least two of them when it has two or more.
    // A name (a capitalised word like a city) that only one note has is clear enough on its own.
    let sets: Vec<HashSet<String>> = notes.iter().map(|n| words(&n.text).into_iter().collect()).collect();
    let names: Vec<HashSet<String>> = notes
        .iter()
        .map(|n| {
            n.text
                .split(|c: char| !c.is_alphanumeric())
                .skip(1)
                .filter(|w| w.chars().next().map(|c| c.is_uppercase()).unwrap_or(false))
                .flat_map(words)
                .collect()
        })
        .collect();
    let only_in_one = |w: &String| sets.iter().filter(|s| s.contains(w)).count() == 1;
    let need = if q.len() >= 2 { 2 } else { 1 };
    for ((n, nw), nm) in notes.iter().zip(&sets).zip(&names) {
        if nw.is_empty() {
            continue;
        }
        let hits: Vec<&String> = q.iter().filter(|w| nw.contains(*w)).collect();
        let hit = hits.len();
        let score = hit as f64 / q.len() as f64;
        let clear = (hit >= need && score >= 0.6) || (q.len() <= 3 && hits.iter().any(|w| nm.contains(*w) && only_in_one(w)));
        if clear && best.as_ref().map(|b| score > b.1).unwrap_or(true) {
            best = Some((n.id.clone(), score));
        }
    }
    best.map(|b| b.0)
}

/// The notes most relevant to `query` (BM25-like word weights, topics, recency, use).
pub fn relevant<'a>(notes: &'a [Note], query: &str, limit: usize, now_ms: i64) -> Vec<&'a Note> {
    if notes.is_empty() || limit == 0 {
        return vec![];
    }
    let q = features(query);
    let feats: Vec<HashSet<String>> = notes.iter().map(|n| features(&n.text)).collect();
    let mut df: HashMap<&str, usize> = HashMap::new();
    for f in &feats {
        for w in f {
            *df.entry(w.as_str()).or_default() += 1;
        }
    }
    let n_docs = notes.len() as f64;
    let mut scored: Vec<(f64, &Note)> = notes
        .iter()
        .zip(&feats)
        .map(|(n, f)| {
            let mut overlap = 0.0;
            for w in f {
                if !q.contains(w) {
                    continue;
                }
                let d = *df.get(w.as_str()).unwrap_or(&0) as f64;
                let idf = (1.0 + (n_docs - d + 0.5) / (d + 0.5)).ln();
                overlap += if w.starts_with('#') { idf * 0.6 } else { idf };
            }
            let age_days = (now_ms - n.updated) as f64 / 86_400_000.0;
            let core = if f.contains("#name") || f.contains("#style") || f.contains("#language") { 1.5 } else { 0.0 };
            let score = overlap * 3.0 + core + (2.0 - age_days / 15.0).max(0.0) + (n.uses.min(20) as f64) * 0.05;
            (score, n)
        })
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().take(limit).map(|s| s.1).collect()
}

pub fn notes_prompt(notes: &[&Note]) -> Option<String> {
    if notes.is_empty() {
        return None;
    }
    let mut s = String::from("[What you know about the user from earlier chats — use it naturally, don't list it back]");
    for n in notes {
        s.push_str("\n- ");
        s.push_str(&n.text);
    }
    Some(s)
}

pub const EXTRACT_PROMPT: &str = "You are a memory assistant. From the user's messages below, write down durable facts about the USER that would help in future chats: their name, age range, job or studies, where they live, family, pets, likes and dislikes, goals and plans, and how they want answers (language, length, tone).

Rules:
- One short fact per line, starting with \"- \", written in third person (\"The user ...\").
- Only facts the user clearly said about themselves. Ignore questions, jokes, role-play and anything said by the assistant.
- Skip passwords, ID numbers, bank details, health, religion, politics and other sensitive details.
- At most 3 lines. If there is nothing worth remembering, reply exactly: NONE";

/// Messages that obviously hold nothing durable aren't worth a model call.
pub fn worth_learning(text: &str) -> bool {
    let t = text.trim();
    if t.chars().count() < 12 {
        return false;
    }
    static R: OnceLock<Regex> = OnceLock::new();
    let r = R.get_or_init(|| Regex::new(r"(?i)\b(i|i'm|im|my|me|mine|aku|saya|gue|gw|ku|namaku|nama saya)\b").unwrap());
    r.is_match(t) || t.chars().count() > 120
}

/// A clearly personal fact: worth learning right away.
pub fn is_personal(text: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = R.get_or_init(|| Regex::new(r"(?i)\b(my name|call me|i live|i work|i study|i like|i love|i hate|i prefer|my (wife|husband|son|daughter|kid|cat|dog|job|birthday)|nama(ku| saya| aku)|panggil (aku|saya)|(aku|saya|gue|gw) (tinggal|kerja|bekerja|kuliah|sekolah|suka|benci|lebih suka|punya|lahir)|istri(ku| saya)|suami(ku| saya)|anak(ku| saya)|ulang tahun(ku| saya))\b").unwrap());
    r.is_match(text)
}

/// Facts from the extraction reply (sensitive lines dropped).
pub fn parse_extracted(reply: &str) -> Vec<String> {
    if reply.trim_start().to_uppercase().starts_with("NONE") {
        return vec![];
    }
    static S: OnceLock<Regex> = OnceLock::new();
    let sensitive = S.get_or_init(|| Regex::new(r"(?i)password|kata sandi|\bpin\b|\bnik\b|ktp|rekening|credit card|kartu kredit").unwrap());
    reply
        .lines()
        .map(|l| l.trim().trim_start_matches(|c: char| c == '-' || c == '*' || c == '•' || c.is_ascii_digit() || c == '.' || c == ')').trim().to_string())
        .filter(|l| {
            let n = l.chars().count();
            let lower = l.to_lowercase();
            // Facts are written as "The user …"; anything else is not a note.
            (6..=200).contains(&n)
                && !l.eq_ignore_ascii_case("none")
                && !sensitive.is_match(l)
                && (lower.contains("user") || lower.contains("pengguna"))
                && !l.contains('<')
        })
        .take(3)
        .collect()
}

/// The user seems to ask the AI to remember something (when no command matched).
pub fn asks_to_remember(text: &str) -> bool {
    let t = text.to_lowercase();
    ["remember", "memor", "ingat", "simpan", "catat", "jangan lupa", "keep in mind", "note this", "note that"].iter().any(|w| t.contains(w))
}

/// Asked for when [`asks_to_remember`]: the AI adds the fact in a tag the app saves.
pub const REMEMBER_TAG_RULE: &str = "If the user asks you to remember something about them, also add one line at the very end: [[remember: <the fact, short, in third person>]]";

/// Takes "[[remember: …]]" lines out of an answer and returns the facts.
pub fn take_remember_tags(text: &str) -> (String, Vec<String>) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)\[\[\s*(?:remember|ingat)\s*:\s*([^\]]{3,300})\]\]\s*").unwrap());
    let facts: Vec<String> = re.captures_iter(text).filter_map(|c| c.get(1)).map(|m| m.as_str().trim().to_string()).collect();
    if facts.is_empty() {
        return (text.to_string(), facts);
    }
    (re.replace_all(text, "").trim_end().to_string(), facts)
}

/// A chat title from a model's reply: one line, no quotes or markdown.
pub fn clean_title(reply: &str) -> String {
    let line = reply.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let t = line
        .trim_start_matches(|c: char| c == '#' || c == '*' || c == '-' || c.is_whitespace())
        .trim_start_matches("Title:")
        .trim_start_matches("title:")
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '*' | '`' | '“' | '”' | '«' | '»'))
        .trim_end_matches('.')
        .trim();
    if t.chars().count() > 80 {
        return String::new();
    }
    t.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save(s: &str) -> Option<Command> {
        Some(Command::Save(s.into()))
    }

    #[test]
    fn commands() {
        assert_eq!(parse_command("Save to memory: I'm allergic to peanuts", true), save("I'm allergic to peanuts"));
        assert_eq!(parse_command("I prefer short answers, save this to memory", true), save("I prefer short answers"));
        assert_eq!(parse_command("Simpan ke memori bahwa namaku Ari", true), save("namaku Ari"));
        assert_eq!(parse_command("tolong simpan ini ke memori: aku kerja di bank", true), save("aku kerja di bank"));
        assert_eq!(parse_command("Remember that my cat is called Miso", true), save("my cat is called Miso"));
        assert_eq!(parse_command("Ingat ya, aku kerja di bank", true), save("aku kerja di bank"));
        assert_eq!(parse_command("remember when we went to Bali?", true), None);
        assert_eq!(parse_command("Remember that my cat is called Miso", false), None);
        assert_eq!(parse_command("save to memory please", false), save(""));
        assert_eq!(parse_command("Forget that I like jazz", true), Some(Command::Forget("I like jazz".into())));
        assert_eq!(parse_command("Lupakan soal jazz", true), Some(Command::Forget("jazz".into())));
        assert_eq!(parse_command("Delete my cat's name from memory", true), Some(Command::Forget("my cat's name".into())));
        assert_eq!(parse_command("What's the weather like?", true), None);
        assert_eq!(parse_command("rememberable things", true), None);
    }

    fn note(id: &str, text: &str) -> Note {
        Note { id: id.into(), text: text.into(), created: 0, updated: 0, uses: 0 }
    }

    #[test]
    fn adding_and_forgetting() {
        let notes = vec![note("a", "The user lives in Bandung with two cats named Miso and Tofu")];
        assert_eq!(plan_add(&notes, "The user lives in Bandung"), AddPlan::Known("a".into()));
        assert_eq!(plan_add(&notes, "The user likes jazz"), AddPlan::New);
        assert_eq!(best_match(&notes, "my cats"), Some("a".into()));
        assert_eq!(best_match(&notes, "football"), None);
        let jazz = vec![
            note("j1", "The user likes jazz"),
            note("j2", "The user plays jazz piano"),
            note("b", "The user works at a bank"),
        ];
        assert_eq!(best_match(&jazz, "that I like jazz"), Some("j1".into()));
        assert_eq!(best_match(&jazz, "my work schedule"), None);
        let city = vec![note("c", "The user lives in Bandung"), note("k", "The user likes kopi")];
        assert_eq!(best_match(&city, "my address in Bandung"), Some("c".into()));
        assert_eq!(stem("likes"), "like");
        assert_eq!(stem("watches"), "watch");
        assert_eq!(stem("named"), "name");
        assert_eq!(stem("working"), "work");
        assert_eq!(best_match(&notes, "my cat's name"), Some("a".into()));
    }

    #[test]
    fn relevance() {
        let notes = vec![
            note("a", "The user's favourite drink is kopi susu"),
            note("b", "The user works as a komisaris at an insurance company"),
            note("c", "The user has a cat named Miso"),
        ];
        let r = relevant(&notes, "what should I drink tonight?", 1, 0);
        assert_eq!(r[0].id, "a");
        let r = relevant(&notes, "my kucing is sick", 1, 0);
        assert_eq!(r[0].id, "c");
    }

    #[test]
    fn extraction() {
        assert!(parse_extracted("NONE").is_empty());
        let f = parse_extracted("- The user lives in Bandung.\n- The user's PIN is 1234\n- ok\n2. The user likes kopi.\nHalo dari **Rust**!\n<script>x</script> user");
        assert_eq!(f, vec!["The user lives in Bandung.", "The user likes kopi."]);
        assert!(is_personal("namaku Ari"));
        assert!(worth_learning("I really like long walks"));
        assert!(!worth_learning("ok thanks"));
    }

    #[test]
    fn remember_tags_and_titles() {
        let (t, f) = take_remember_tags("Sure, noted!\n[[remember: The user likes jazz]]\n");
        assert_eq!(t, "Sure, noted!");
        assert_eq!(f, vec!["The user likes jazz"]);
        let (t, f) = take_remember_tags("Nothing here");
        assert_eq!((t.as_str(), f.len()), ("Nothing here", 0));
        assert!(asks_to_remember("Tolong ingat aku suka kopi"));
        assert!(!asks_to_remember("What is 2+2?"));
        assert_eq!(clean_title("\"Trip to Bali\"\n"), "Trip to Bali");
        assert_eq!(clean_title("**Title: Cooking rice.**"), "Cooking rice");
        assert_eq!(clean_title(&"x".repeat(100)), "");
    }
}
