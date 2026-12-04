//! Characters: pick someone to talk to, or create your own Chat AI.

use leptos::prelude::*;
use leptos::task::spawn_local;

use talkdude_core::characters::{Character, RELATIONS, STYLES, TRAITS};

use crate::avatar_text;
use crate::bridge;
use crate::icons;
use crate::state::ctx;

const CATEGORIES: &[&str] = &["All", "Mine", "Comfort", "Adventure", "Learning", "Fun", "Mystery", "Roleplay"];
const QUICK_EMOJIS: &[&str] = &["🙂", "😎", "🥰", "🤖", "🧙", "🦊", "🐱", "👩🏻", "👨🏻", "🧛", "🧚", "🦸", "👻", "🐉", "🌸", "⭐"];

#[component]
pub fn CharactersView() -> impl IntoView {
    let c = ctx();
    let editing = RwSignal::new(None::<Character>);
    let detail = RwSignal::new(None::<Character>);
    Effect::new(move |_| c.sheet_open.set(editing.with(|e| e.is_some()) || detail.with(|d| d.is_some())));
    on_cleanup(move || c.sheet_open.set(false));
    let query = RwSignal::new(String::new());
    let category = RwSignal::new("All");
    let list = move || {
        let q = query.get().to_lowercase();
        let cat = category.get();
        c.characters.get().into_iter().filter(|ch| {
            if cat == "Mine" && ch.built_in && !ch.customized {
                return false;
            }
            if cat != "All" && cat != "Mine" && !ch.tags.iter().any(|t| t.eq_ignore_ascii_case(cat)) {
                return false;
            }
            q.trim().is_empty()
                || ch.name.to_lowercase().contains(q.trim())
                || ch.tagline.to_lowercase().contains(q.trim())
                || ch.tags.iter().any(|t| t.to_lowercase().contains(q.trim()))
        }).collect::<Vec<_>>()
    };
    let new_character = move || editing.set(Some(Character { avatar: "🙂".into(), ..Default::default() }));
    view! {
        <div class="chars">
            <Show when=move || editing.get().is_none() fallback=move || view! { <Editor editing=editing /> }>
                <div class="chars-head">
                    <input class="chars-search" type="search" placeholder="Search characters…" aria-label="Search characters"
                        prop:value=move || query.get() on:input=move |ev| query.set(event_target_value(&ev)) />
                    <button class="btn-primary" on:click=move |_| new_character()>{icons::plus()}<span>"Create"</span></button>
                    <label class="icon-btn file-btn" title="Import a Character Card (JSON or PNG, like SillyTavern or Chub)" aria-label="Import character card">
                        {icons::upload()}
                        <input type="file" accept=".json,.png,application/json,image/png" class="hidden-input" on:change=move |ev| {
                            let input: web_sys::HtmlInputElement = event_target(&ev);
                            let Some(f) = input.files().and_then(|l| l.get(0)) else { return };
                            input.set_value("");
                            spawn_local(async move {
                                let name = f.name();
                                let avatar = if name.to_ascii_lowercase().ends_with(".png") { crate::files::avatar_from(&f).await } else { None };
                                let r = match crate::files::read_base64(&f).await {
                                    Ok(b) => bridge::character_import(&name, &b, avatar).await,
                                    Err(e) => Err(e),
                                };
                                match r {
                                    Ok(ch) => { c.reload_characters(); c.notify(format!("{} was added.", ch.name)); detail.set(Some(ch)); }
                                    Err(e) => c.notify(e),
                                }
                            });
                        } />
                    </label>
                </div>
                <Show when=move || query.with(|q| q.trim().is_empty()) && category.get() == "All">
                    <button class="create-hero" on:click=move |_| new_character()>
                        <span class="create-hero-art" aria-hidden="true"><span></span><span></span><span></span></span>
                        <span class="create-hero-text">
                            <span class="create-hero-title">"Create a Chat AI"</span>
                            <span class="create-hero-sub">"Give it a name, a face and a personality. A new friend, a story character, anyone you like."</span>
                        </span>
                        <span class="create-hero-go">"›"</span>
                    </button>
                </Show>
                <div class="category-chips" role="tablist" aria-label="Categories">
                    {CATEGORIES.iter().map(|cat| {
                        let cat: &'static str = cat;
                        view! { <button class="chip" class:on=move || category.get() == cat role="tab" on:click=move |_| category.set(cat)>{cat}</button> }
                    }).collect_view()}
                </div>
                <div class="char-grid">
                    <For each=list key=|ch| (ch.id.clone(), ch.updated) let(ch)>
                        {
                            let ch2 = ch.clone();
                            view! {
                                <button class="char-card" on:click=move |_| detail.set(Some(ch2.clone()))>
                                    <span class="char-avatar">{avatar_text(&ch.avatar)}</span>
                                    <span class="char-text">
                                        <span class="char-name">{ch.name.clone()}</span>
                                        <span class="char-tag">{ch.tagline.clone()}</span>
                                    </span>
                                    {(!ch.built_in || ch.customized).then(|| view! { <span class="mine-badge">{if ch.built_in { "EDITED" } else { "MINE" }}</span> })}
                                </button>
                            }
                        }
                    </For>
                </div>
                <Show when=move || list().is_empty()>
                    <p class="hint chars-empty">"No characters here yet. Create one or import a character card."</p>
                </Show>
            </Show>
            {move || detail.get().map(|d| view! { <Detail ch=d detail=detail editing=editing /> })}
        </div>
    }
}

/// A character's page: who they are, then chat, edit or share.
#[component]
fn Detail(ch: Character, detail: RwSignal<Option<Character>>, editing: RwSignal<Option<Character>>) -> impl IntoView {
    let c = ctx();
    let (id, id2) = (ch.id.clone(), ch.id.clone());
    let ch_edit = ch.clone();
    let ch_copy = Character {
        id: String::new(),
        name: format!("{} (copy)", ch.name).chars().take(60).collect(),
        built_in: false,
        customized: false,
        updated: 0,
        ..ch.clone()
    };
    let quick = talkdude_core::characters::quick_profile(&ch, "you");
    let about: String = ch.personality.replace("{{char}}", &ch.name).replace("{{user}}", "you").chars().take(400).collect();
    view! {
        <div class="sheet-scrim" on:click=move |_| detail.set(None)>
            <div class="sheet" role="dialog" aria-label=ch.name.clone() on:click=|ev| ev.stop_propagation()>
                <button class="icon-btn sheet-close" aria-label="Close" data-close="" on:click=move |_| detail.set(None)>{icons::close()}</button>
                <span class="char-avatar big">{avatar_text(&ch.avatar)}</span>
                <h2 class="sheet-title">{ch.name.clone()}</h2>
                <p class="sheet-sub">{ch.tagline.clone()}</p>
                {(!ch.tags.is_empty()).then(|| view! {
                    <div class="tag-row">{ch.tags.iter().map(|t| view! { <span class="tag">{t.clone()}</span> }).collect_view()}</div>
                })}
                {(!quick.is_empty()).then(|| view! { <p class="sheet-quick">{quick.clone()}</p> })}
                {(!about.is_empty()).then(|| view! { <p class="sheet-about">{about.clone()}</p> })}
                <div class="form-actions sheet-actions">
                    <button class="btn-primary" on:click=move |_| { detail.set(None); c.start_character(id.clone()); }>{icons::send()}<span>"Chat"</span></button>
                    <button class="btn" on:click=move |_| { detail.set(None); editing.set(Some(ch_edit.clone())); }>{icons::pencil()}<span>"Edit"</span></button>
                    <button class="btn" title="Make your own character from this one" on:click=move |_| { detail.set(None); editing.set(Some(ch_copy.clone())); }>{icons::copy()}<span>"Copy"</span></button>
                    <button class="btn" on:click=move |_| {
                        let id = id2.clone();
                        spawn_local(async move {
                            match bridge::character_export(&id).await {
                                Ok(p) => c.notify(format!("Saved to {p}")),
                                Err(e) => c.notify(e),
                            }
                        });
                    }>{icons::export()}<span>"Export card"</span></button>
                </div>
            </div>
        </div>
    }
}

fn chip_picker(options: &'static [&'static str], selected: Signal<Vec<String>>, toggle: impl Fn(&'static str) + Copy + 'static) -> impl IntoView {
    view! {
        <div class="chip-picker">
            {options.iter().map(|o| {
                let o: &'static str = o;
                view! { <button type="button" class="chip" class:on=move || selected.with(|s| s.iter().any(|x| x == o)) on:click=move |_| toggle(o)>{o}</button> }
            }).collect_view()}
        </div>
    }
}

const STEPS: &[&str] = &["Who", "Personality", "First message"];

#[component]
fn Editor(editing: RwSignal<Option<Character>>) -> impl IntoView {
    let c = ctx();
    let start = editing.get_untracked().unwrap_or_default();
    let is_new = start.id.is_empty();
    let draft = RwSignal::new(start.clone());
    let tags_text = RwSignal::new(start.tags.join(", "));
    let status = RwSignal::new(None::<String>);
    let step = RwSignal::new(0usize);
    let advanced = RwSignal::new(!is_new);
    // Leaving with unsaved changes asks first (X, Back and Escape all come here).
    let asking = RwSignal::new(false);
    let start_tags = StoredValue::new(start.tags.join(", "));
    let original = StoredValue::new(start.clone());
    let changed = move || {
        original.with_value(|o| draft.with(|d| d != o)) || start_tags.with_value(|st| tags_text.with(|t| t != st))
    };
    let close = move || {
        if changed() && !asking.get_untracked() {
            asking.set(true);
        } else {
            editing.set(None);
        }
    };
    let field = move |f: fn(&mut Character, String)| {
        move |ev: leptos::ev::Event| {
            let v = event_target_value(&ev);
            draft.update(|d| f(d, v));
        }
    };
    let traits = Signal::derive(move || draft.with(|d| d.traits.clone()));
    let style = Signal::derive(move || draft.with(|d| d.style.clone()));
    let relation = Signal::derive(move || draft.with(|d| if d.relation.is_empty() { vec![] } else { vec![d.relation.clone()] }));
    let check = move |upto: usize| -> Option<String> {
        let d = draft.get_untracked();
        if d.name.trim().is_empty() {
            return Some("Give your character a name.".into());
        }
        if upto >= 1 && d.personality.trim().is_empty() && d.traits.is_empty() {
            return Some("Pick a few traits or describe the personality.".into());
        }
        None
    };
    let saving = RwSignal::new(false);
    let save = move |chat: bool| {
        if saving.get_untracked() {
            return; // a double tap would make two characters
        }
        if let Some(e) = check(2) {
            status.set(Some(e));
            return;
        }
        saving.set(true);
        let mut d = draft.get_untracked();
        d.tags = tags_text.get_untracked().split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).take(8).collect();
        spawn_local(async move {
            match bridge::character_save(&d).await {
                Ok(saved) => {
                    c.reload_characters();
                    editing.set(None);
                    if chat {
                        c.start_character(saved.id);
                    } else {
                        c.notify(format!("{} saved", saved.name));
                    }
                }
                Err(e) => status.set(Some(e)),
            }
            saving.set(false);
        });
    };
    let remove = move || {
        let d = draft.get_untracked();
        spawn_local(async move {
            match bridge::character_delete(&d.id).await {
                Ok(()) => {
                    c.reload_characters();
                    editing.set(None);
                    c.notify(if d.built_in { "Character reset" } else { "Character deleted" });
                }
                Err(e) => status.set(Some(e)),
            }
        });
    };
    let shows = move |n: usize| !is_new || step.get() == n;
    let d0 = start.clone();
    view! {
        <div class="form char-form">
            <div class="char-form-head">
                <h2 class="sheet-title">{if is_new { "Create a Chat AI".to_string() } else { format!("Edit {}", d0.name) }}</h2>
                <button class="icon-btn" aria-label="Close" data-close="" on:click=move |_| close()>{icons::close()}</button>
            </div>
            <Show when=move || asking.get()>
                <div class="discard-ask" role="alert">
                    <span>"Leave without saving your changes?"</span>
                    <button class="btn" on:click=move |_| asking.set(false)>"Keep editing"</button>
                    <button class="btn danger" data-close="" on:click=move |_| editing.set(None)>"Discard"</button>
                </div>
            </Show>
            {is_new.then(|| view! {
                <div class="steps">
                    {STEPS.iter().enumerate().map(|(i, label)| view! {
                        <button type="button" class="step" class:active=move || step.get() == i class:done={move || step.get() > i}
                            on:click=move |_| { if i <= step.get_untracked() || check(i - 1).is_none() { status.set(None); step.set(i); } }>
                            <span class="step-dot">{move || if step.get() > i { "✓".to_string() } else { (i + 1).to_string() }}</span>
                            <span>{*label}</span>
                        </button>
                    }).collect_view()}
                </div>
            })}

            <Show when=move || shows(0)>
                <div class="avatar-block">
                    <label class="avatar-pick" title="Use a photo" aria-label="Choose a photo">
                        <span class="char-avatar big">{move || avatar_text(&draft.with(|d| d.avatar.clone()))}</span>
                        <span class="avatar-badge">{icons::camera()}</span>
                        <input type="file" accept="image/*" class="hidden-input" on:change=move |ev| {
                            let input: web_sys::HtmlInputElement = event_target(&ev);
                            let Some(f) = input.files().and_then(|l| l.get(0)) else { return };
                            input.set_value("");
                            spawn_local(async move {
                                match crate::files::avatar_from(&f).await {
                                    Some(url) => draft.update(|d| d.avatar = url),
                                    None => status.set(Some("That picture couldn't be read.".into())),
                                }
                            });
                        } />
                    </label>
                    <div class="emoji-row">
                        {QUICK_EMOJIS.iter().map(|e| {
                            let e: &'static str = e;
                            view! { <button type="button" class="emoji" class:on=move || draft.with(|d| d.avatar == e) on:click=move |_| draft.update(|d| d.avatar = e.to_string())>{e}</button> }
                        }).collect_view()}
                        <input class="emoji-input" maxlength="8" placeholder="✏️" aria-label="Any emoji"
                            on:input=move |ev| { let v = event_target_value(&ev); if !v.trim().is_empty() { draft.update(|d| d.avatar = v.trim().to_string()); } } />
                    </div>
                    <span class="hint">"Tap the circle to use a photo, or pick an emoji."</span>
                </div>
                <label>"Name"<input type="text" maxlength="40" placeholder="e.g. Nara" prop:value=draft.with_untracked(|d| d.name.clone()) on:input=field(|d, v| d.name = v) /></label>
                <label>"Short description"<input type="text" maxlength="80" placeholder="e.g. Your sarcastic best friend from college" prop:value=draft.with_untracked(|d| d.tagline.clone()) on:input=field(|d, v| d.tagline = v) /></label>
            </Show>

            <Show when=move || shows(1)>
                <div class="field">
                    <span class="field-label">"Personality (pick up to 6)"</span>
                    {chip_picker(TRAITS, traits, move |o| draft.update(|d| {
                        if let Some(i) = d.traits.iter().position(|x| x == o) { d.traits.remove(i); } else if d.traits.len() < 6 { d.traits.push(o.to_string()); }
                    }))}
                </div>
                <div class="field">
                    <span class="field-label">{move || { let n = draft.with(|d| d.name.trim().to_string()); if n.is_empty() { "They are your…".to_string() } else { format!("{n} is your…") } }}</span>
                    {chip_picker(RELATIONS, relation, move |o| draft.update(|d| d.relation = if d.relation == o { String::new() } else { o.to_string() }))}
                </div>
                <div class="field">
                    <span class="field-label">"How they talk"</span>
                    {chip_picker(STYLES, style, move |o| draft.update(|d| {
                        if let Some(i) = d.style.iter().position(|x| x == o) { d.style.remove(i); } else { d.style.push(o.to_string()); }
                    }))}
                </div>
                <label>"Describe them in your own words (use {{char}} and {{user}} for names)"
                    <textarea rows="5" placeholder="Background, looks, likes and dislikes, how they treat {{user}}, things they always say…"
                        prop:value=draft.with_untracked(|d| d.personality.clone()) on:input=field(|d, v| d.personality = v)></textarea></label>
            </Show>

            <Show when=move || shows(2)>
                <label>"First message"<textarea rows="4" placeholder="*looks up and smiles* Hey {{user}}! Where have you been?"
                    prop:value=draft.with_untracked(|d| d.greeting.clone()) on:input=field(|d, v| d.greeting = v)></textarea></label>
                <label>"Scenario (optional)"<textarea rows="2" placeholder="Where and when does the chat take place?"
                    prop:value=draft.with_untracked(|d| d.scenario.clone()) on:input=field(|d, v| d.scenario = v)></textarea></label>
                <button type="button" class="link-btn" on:click=move |_| advanced.update(|a| *a = !*a)>{move || if advanced.get() { "Hide advanced" } else { "Advanced" }}</button>
                <Show when=move || advanced.get()>
                    <label>"Example dialogue"<textarea rows="3" placeholder="{{user}}: Hi!\n{{char}}: *waves* Hey there!"
                        prop:value=draft.with_untracked(|d| d.example_dialogue.clone()) on:input=field(|d, v| d.example_dialogue = v)></textarea></label>
                    <label>"Tags (comma separated)"<input type="text" placeholder="Comfort, Adventure, Learning, Fun, Mystery, Roleplay"
                        prop:value=move || tags_text.get() on:input=move |ev| tags_text.set(event_target_value(&ev)) /></label>
                </Show>
            </Show>

            {move || status.get().map(|s| view! { <div class="status bad" role="alert">{s}</div> })}
            <div class="form-actions">
                {if is_new {
                    view! {
                        <Show when=move || step.get() == 0 fallback=move || view! { <button class="btn" on:click=move |_| { status.set(None); step.update(|s| *s -= 1); }>"Back"</button> }>
                            <button class="btn" on:click=move |_| close()>"Cancel"</button>
                        </Show>
                        <Show when=move || step.get() + 1 < STEPS.len() fallback=move || view! { <button class="btn-primary" on:click=move |_| save(true)>"Create & chat"</button> }>
                            <button class="btn-primary" on:click=move |_| {
                                match check(step.get_untracked()) {
                                    Some(e) => status.set(Some(e)),
                                    None => { status.set(None); step.update(|s| *s += 1); }
                                }
                            }>"Next"</button>
                        </Show>
                    }.into_any()
                } else {
                    let d = d0.clone();
                    view! {
                        <button class="btn-primary" on:click=move |_| save(true)>"Save & chat"</button>
                        <button class="btn" on:click=move |_| save(false)>"Save"</button>
                        <button class="btn" on:click=move |_| close()>"Back"</button>
                        {(!d.built_in || d.customized).then(|| {
                            let ask = RwSignal::new(false);
                            let built_in = d.built_in;
                            view! {
                                <Show when=move || ask.get()
                                    fallback=move || view! { <button class="btn danger" on:click=move |_| ask.set(true)>{if built_in { "Reset to original…" } else { "Delete…" }}</button> }>
                                    <button class="btn danger" on:click=move |_| { ask.set(false); remove(); }>{if built_in { "Yes, reset" } else { "Yes, delete" }}</button>
                                    <button class="btn" on:click=move |_| ask.set(false)>"Cancel"</button>
                                </Show>
                            }
                        })}
                    }.into_any()
                }}
            </div>
        </div>
    }
}
