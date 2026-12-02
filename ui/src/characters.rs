//! Characters: pick one to chat with, or make your own.

use leptos::prelude::*;
use leptos::task::spawn_local;

use talkdude_core::characters::Character;

use crate::bridge;
use crate::icons;
use crate::state::ctx;
use crate::avatar_text;

#[component]
pub fn CharactersView() -> impl IntoView {
    let c = ctx();
    let editing = RwSignal::new(None::<Character>);
    view! {
        <div class="chars">
            <Show when=move || editing.get().is_none() fallback=move || view! { <Editor editing=editing /> }>
                <div class="chars-head">
                    <p class="hint">"Chat with a character, or make your own. Every character works with any model."</p>
                    <div class="form-actions">
                        <label class="btn file-btn" title="Character Card V2/V3 (JSON or PNG), like SillyTavern or Chub">{icons::upload()}<span>"Import card"</span>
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
                                        Ok(ch) => { c.reload_characters(); c.notify(format!("{} was added.", ch.name)); }
                                        Err(e) => c.notify(e),
                                    }
                                });
                            } />
                        </label>
                        <button class="btn-primary" on:click=move |_| editing.set(Some(Character { avatar: "🙂".into(), ..Default::default() }))>
                            {icons::plus()}<span>"New character"</span>
                        </button>
                    </div>
                </div>
                <div class="char-grid">
                    <For each=move || c.characters.get() key=|ch| (ch.id.clone(), ch.updated) let(ch)>
                        {
                            let id = ch.id.clone();
                            let ch2 = ch.clone();
                            view! {
                                <div class="char-card">
                                    <button class="char-main" on:click=move |_| c.start_character(id.clone())>
                                        <span class="char-avatar">{avatar_text(&ch.avatar)}</span>
                                        <span class="char-name">{ch.name.clone()}</span>
                                        <span class="char-tag">{ch.tagline.clone()}</span>
                                    </button>
                                    <button class="icon-btn small char-edit" title="Edit" aria-label=format!("Edit {}", ch.name)
                                        on:click=move |_| editing.set(Some(ch2.clone()))>{icons::pencil()}</button>
                                </div>
                            }
                        }
                    </For>
                </div>
            </Show>
        </div>
    }
}

#[component]
fn Editor(editing: RwSignal<Option<Character>>) -> impl IntoView {
    let c = ctx();
    let draft = RwSignal::new(editing.get_untracked().unwrap_or_default());
    let status = RwSignal::new(None::<String>);
    let field = move |f: fn(&mut Character, String)| {
        move |ev: leptos::ev::Event| {
            let v = event_target_value(&ev);
            draft.update(|d| f(d, v));
        }
    };
    let save = move |start: bool| {
        let d = draft.get_untracked();
        spawn_local(async move {
            match bridge::character_save(&d).await {
                Ok(saved) => {
                    c.reload_characters();
                    editing.set(None);
                    if start {
                        c.start_character(saved.id);
                    }
                }
                Err(e) => status.set(Some(e)),
            }
        });
    };
    let remove = move || {
        let d = draft.get_untracked();
        spawn_local(async move {
            if bridge::character_delete(&d.id).await.is_ok() {
                c.reload_characters();
                editing.set(None);
                c.notify(if d.built_in { "Character reset" } else { "Character deleted" });
            }
        });
    };
    let d0 = draft.get_untracked();
    view! {
        <div class="form char-form">
            <div class="avatar-row">
                <label class="avatar-field">"Avatar (emoji)"
                    <input type="text" maxlength="8" prop:value=d0.avatar.clone() on:input=field(|d, v| d.avatar = v) />
                </label>
                <label class="grow">"Name"<input type="text" prop:value=d0.name.clone() on:input=field(|d, v| d.name = v) /></label>
            </div>
            <label>"Tagline (one short line)"<input type="text" maxlength="80" prop:value=d0.tagline.clone() on:input=field(|d, v| d.tagline = v) /></label>
            <label>"Personality and backstory (use {{char}} and {{user}} for names)"
                <textarea rows="5" prop:value=d0.personality.clone() on:input=field(|d, v| d.personality = v)></textarea></label>
            <label>"Scenario (optional)"<textarea rows="2" prop:value=d0.scenario.clone() on:input=field(|d, v| d.scenario = v)></textarea></label>
            <label>"First message"<textarea rows="3" prop:value=d0.greeting.clone() on:input=field(|d, v| d.greeting = v)></textarea></label>
            <label>"Example dialogue (optional)"<textarea rows="3" prop:value=d0.example_dialogue.clone() on:input=field(|d, v| d.example_dialogue = v)></textarea></label>
            {move || status.get().map(|s| view! { <div class="status bad" role="alert">{s}</div> })}
            <div class="form-actions">
                <button class="btn-primary" on:click=move |_| save(true)>"Save & chat"</button>
                <button class="btn" on:click=move |_| save(false)>"Save"</button>
                <button class="btn" on:click=move |_| editing.set(None)>"Back"</button>
                {(!d0.id.is_empty()).then(|| {
                    let id = d0.id.clone();
                    view! {
                        <button class="btn" on:click=move |_| {
                            let id = id.clone();
                            spawn_local(async move {
                                match bridge::character_export(&id).await {
                                    Ok(p) => c.notify(format!("Saved to {p}")),
                                    Err(e) => c.notify(e),
                                }
                            });
                        }>{icons::export()}<span>"Export card"</span></button>
                    }
                })}
                {(!d0.id.is_empty() && (!d0.built_in || d0.customized)).then(|| view! {
                    <button class="btn danger" on:click=move |_| remove()>
                        {if d0.built_in { "Reset to original" } else { "Delete" }}
                    </button>
                })}
            </div>
        </div>
    }
}
