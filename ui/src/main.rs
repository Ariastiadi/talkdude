//! talkdude 2: the screen, written in Rust (Leptos) and compiled to WebAssembly.

mod back;
mod bridge;
mod camera;
mod characters;
mod files;
mod icons;
mod mic;
mod migrate;
#[cfg_attr(feature = "web", allow(dead_code))]
mod runner;
mod settings;
mod speech;
mod state;
mod voice;
#[cfg(feature = "web")]
mod web;

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;

use talkdude_core::web::Source;
use talkdude_core::{markdown, Message, Role};

use state::{ctx, Attachment, Ctx, SettingsTab};

fn main() {
    console_error_panic_hook::set_once();
    if let Some(boot) = document().get_element_by_id("boot") {
        boot.remove();
    }
    mount_to_body(App);
}

fn apply_theme(theme: &str) {
    if let Some(root) = document().document_element() {
        let cl = root.class_list();
        let _ = cl.remove_2("theme-dark", "theme-light");
        match theme {
            "dark" => {
                let _ = cl.add_1("theme-dark");
            }
            "light" => {
                let _ = cl.add_1("theme-light");
            }
            _ => {}
        }
    }
    tell_android(theme);
}

/// On Android the status and navigation bars take the app's colours, not the phone's.
fn tell_android(theme: &str) {
    let w = window();
    let Ok(bridge) = js_sys::Reflect::get(&w, &"TalkdudeUI".into()) else { return };
    if bridge.is_undefined() || bridge.is_null() {
        return;
    }
    let system_dark = w.match_media("(prefers-color-scheme: dark)").ok().flatten().map(|m| m.matches()).unwrap_or(false);
    let dark = match theme {
        "dark" => true,
        "light" => false,
        _ => system_dark,
    };
    if let Ok(f) = js_sys::Reflect::get(&bridge, &"setDark".into()) {
        if let Some(f) = f.dyn_ref::<js_sys::Function>() {
            let _ = f.call1(&bridge, &wasm_bindgen::JsValue::from_bool(dark));
        }
    }
}

/// Touch screens: Enter makes a new line, the send button sends.
fn coarse_pointer() -> bool {
    window().match_media("(pointer: coarse)").ok().flatten().map(|m| m.matches()).unwrap_or(false)
}

#[component]
fn App() -> impl IntoView {
    let c = Ctx::new();
    provide_context(c);
    c.load();
    back::install(c);
    Effect::new(move |_| apply_theme(&c.settings.with(|s| s.theme.clone())));
    // "Follow the system": switch the bars when the phone switches dark mode.
    if let Ok(Some(mq)) = window().match_media("(prefers-color-scheme: dark)") {
        let on_change = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
            tell_android(&c.settings.with_untracked(|s| s.theme.clone()));
        });
        let _ = mq.add_event_listener_with_callback("change", on_change.as_ref().unchecked_ref());
        on_change.forget();
    }

    view! {
        <div class="shell" class:drawer-open=move || c.sidebar_open.get()>
            <Sidebar />
            <div class="scrim" on:click=move |_| c.sidebar_open.set(false)></div>
            <main class="main">
                <Header />
                <Show when=move || c.characters_open.get() fallback=|| view! { <Chat /> <Composer /> }>
                    <characters::CharactersView />
                </Show>
            </main>
            <Show when=move || c.settings_open.get()>
                <settings::SettingsDialog />
            </Show>
            <Show when=move || c.voice_open.get()>
                <voice::VoiceChat />
            </Show>
            <Show when=move || c.fatal.get().is_some()>
                <div class="fatal" role="alert">
                    <div class="fatal-box">
                        <h2>"talkdude couldn't start"</h2>
                        <p>{move || c.fatal.get().unwrap_or_default()}</p>
                        <button class="btn-primary" on:click=|_| { if let Some(w) = web_sys::window() { let _ = w.location().reload(); } }>"Try again"</button>
                    </div>
                </div>
            </Show>
            <Show when=move || c.toast.get().is_some()>
                <div class="toast" role="status">{move || c.toast.get().unwrap_or_default()}</div>
            </Show>
        </div>
    }
}

#[component]
fn Brand() -> impl IntoView {
    view! { <div class="brand"><span class="dot"></span>"talkdude"</div> }
}

#[component]
fn Sidebar() -> impl IntoView {
    let c = ctx();
    let pinned = move || c.conversations.with(|v| v.iter().filter(|x| x.pinned && !x.archived).cloned().collect::<Vec<_>>());
    let others = move || c.conversations.with(|v| v.iter().filter(|x| !x.pinned && !x.archived).cloned().collect::<Vec<_>>());
    let archived = move || c.conversations.with(|v| v.iter().filter(|x| x.archived).cloned().collect::<Vec<_>>());
    let show_archived = RwSignal::new(false);
    let count = move || c.selected.with(|s| s.len());
    let all_archived = move || {
        c.selected.with(|sel| !sel.is_empty() && c.conversations.with(|cs| sel.iter().all(|id| cs.iter().any(|x| &x.id == id && x.archived))))
    };
    view! {
        <aside class="sidebar">
            <div class="side-top">
                <Brand />
                <button class="btn-new" on:click=move |_| c.new_chat()>{icons::plus()}<span>"New chat"</span></button>
                <button class="side-link" class:active=move || c.characters_open.get()
                    on:click=move |_| { c.characters_open.set(true); c.sidebar_open.set(false); }>
                    {icons::people()}<span>"Characters"</span>
                </button>
                <div class="side-search-row">
                    <input class="side-search" type="search" placeholder="Search chats" aria-label="Search chats"
                        prop:value=move || c.search.get()
                        on:input=move |ev| {
                            c.search.set(event_target_value(&ev));
                            c.reload_conversations();
                        } />
                    <button class="icon-btn small select-btn" class:on=move || c.selecting.get()
                        title="Select chats" aria-label="Select chats"
                        on:click=move |_| { c.selecting.update(|s| *s = !*s); c.selected.set(Default::default()); }>{icons::check()}</button>
                </div>
            </div>
            <nav class="conv-list" aria-label="Chats">
                <Show when=move || !pinned().is_empty()>
                    <div class="side-label">"Pinned"</div>
                    <For each=pinned key=|cv| (cv.id.clone(), cv.title.clone(), cv.pinned) let(cv)>
                        <ConvRow cv=cv />
                    </For>
                    <Show when=move || !others().is_empty()>
                        <div class="side-label">"Chats"</div>
                    </Show>
                </Show>
                <For each=others key=|cv| (cv.id.clone(), cv.title.clone(), cv.pinned) let(cv)>
                    <ConvRow cv=cv />
                </For>
                <Show when=move || !archived().is_empty()>
                    <button class="side-label archived-toggle" aria-expanded=move || show_archived.get().to_string()
                        on:click=move |_| show_archived.update(|o| *o = !*o)>
                        {icons::archive()}
                        <span>{move || format!("Archived ({})", archived().len())}</span>
                        <span class="chev">{move || if show_archived.get() || !c.search.with(|s| s.trim().is_empty()) { "▾" } else { "▸" }}</span>
                    </button>
                    <Show when=move || show_archived.get() || !c.search.with(|s| s.trim().is_empty())>
                        <For each=archived key=|cv| (cv.id.clone(), cv.title.clone(), cv.archived) let(cv)>
                            <ConvRow cv=cv />
                        </For>
                    </Show>
                </Show>
                <Show when=move || c.loaded.get() && c.conversations.with(|v| v.is_empty())>
                    <p class="side-empty">{move || if c.search.with(|s| s.trim().is_empty()) { "Your chats will show up here." } else { "No chats found." }}</p>
                </Show>
            </nav>
            <Show
                when=move || c.selecting.get()
                fallback=move || view! {
                    <button class="side-settings" on:click=move |_| c.open_settings(SettingsTab::Providers)>
                        {icons::gear()}<span>"Settings"</span>
                    </button>
                }
            >
                <div class="select-bar">
                    <span class="select-count">{move || format!("{} selected", count())}</span>
                    <button class="icon-btn small" title="Pin or unpin" aria-label="Pin selected" disabled=move || count() == 0
                        on:click=move |_| c.pin_selected()>{icons::pin()}</button>
                    <button class="icon-btn small" title=move || if all_archived() { "Bring back from the archive" } else { "Archive" }
                        aria-label=move || if all_archived() { "Unarchive selected" } else { "Archive selected" } disabled=move || count() == 0
                        on:click=move |_| c.archive_selected()>{icons::archive()}</button>
                    <button class="icon-btn small danger-icon" title="Delete" aria-label="Delete selected" disabled=move || count() == 0
                        on:click=move |_| c.delete_selected()>{icons::trash()}</button>
                    <button class="icon-btn small" title="Cancel" aria-label="Cancel selection"
                        on:click=move |_| { c.selecting.set(false); c.selected.set(Default::default()); }>{icons::close()}</button>
                </div>
            </Show>
        </aside>
    }
}

#[component]
fn ConvRow(cv: talkdude_core::Conversation) -> impl IntoView {
    let c = ctx();
    let confirm = RwSignal::new(false);
    let renaming = RwSignal::new(false);
    let id = cv.id.clone();
    let avatar = cv.character_id.as_ref().and_then(|ch| c.character_of(ch)).map(|ch| ch.avatar);
    let title = cv.title.clone();
    let pinned = cv.pinned;
    let archived = cv.archived;
    let (id_active, id_sel, id_sel2, id_open, id_pin, id_del, id_ren) =
        (id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
    let id_arc = id.clone();
    let is_selected = Signal::derive(move || c.selected.with(|s| s.contains(&id_sel)));
    let toggle = move || {
        let id = id_sel2.clone();
        c.selected.update(|s| {
            if !s.remove(&id) {
                s.insert(id);
            }
        });
    };
    let toggle2 = toggle.clone();
    view! {
        <div class="conv" class:active=move || c.current.get().as_deref() == Some(id_active.as_str()) class:picked=is_selected>
            <Show when=move || c.selecting.get()>
                <input type="checkbox" class="conv-check" aria-label="Select chat" prop:checked=is_selected on:change={
                    let toggle = toggle.clone();
                    move |_| toggle()
                } />
            </Show>
            <Show
                when=move || renaming.get()
                fallback={
                    let title = title.clone();
                    let avatar = avatar.clone();
                    let toggle2 = toggle2.clone();
                    move || {
                        let id_open = id_open.clone();
                        let toggle2 = toggle2.clone();
                        view! {
                            <button class="conv-title" title=title.clone() on:click=move |_| {
                                if c.selecting.get_untracked() { toggle2() } else { c.open(id_open.clone()) }
                            }>
                                {avatar.clone().map(|a| view! { <span class="conv-avatar">{avatar_text(&a)}</span> })}
                                <span class="conv-name">{title.clone()}</span>
                            </button>
                        }
                    }
                }
            >
                {
                    let id_ren = id_ren.clone();
                    let id_ren2 = id_ren.clone();
                    let t = title.clone();
                    let t2 = title.clone();
                    let input: NodeRef<html::Input> = NodeRef::new();
                    // Ready to type straight away.
                    Effect::new(move |_| {
                        if let Some(el) = input.get() {
                            let _ = el.focus();
                            el.select();
                        }
                    });
                    let cancelled = StoredValue::new(false);
                    view! {
                        <input class="conv-rename" node_ref=input prop:value=t aria-label="Chat name"
                            on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                                if ev.key() == "Enter" {
                                    ev.prevent_default();
                                    let v = event_target_value(&ev);
                                    if !v.trim().is_empty() { c.rename(id_ren.clone(), v.trim().to_string()); }
                                    cancelled.set_value(true);
                                    renaming.set(false);
                                }
                                if ev.key() == "Escape" {
                                    ev.prevent_default();
                                    cancelled.set_value(true);
                                    renaming.set(false);
                                }
                            }
                            on:blur=move |ev| {
                                // Tapping elsewhere keeps the new name (Escape cancels).
                                if !cancelled.get_value() {
                                    let v = event_target_value(&ev);
                                    if !v.trim().is_empty() && v.trim() != t2 { c.rename(id_ren2.clone(), v.trim().to_string()); }
                                }
                                renaming.set(false);
                            } />
                    }
                }
            </Show>
            <Show when=move || !c.selecting.get()>
                {
                    let (id_pin, id_del, id_arc) = (id_pin.clone(), id_del.clone(), id_arc.clone());
                    view! {
                        <Show
                            when=move || confirm.get()
                            fallback={
                                let id_pin = id_pin.clone();
                                let id_arc = id_arc.clone();
                                move || {
                                    let p = id_pin.clone();
                                    let a = id_arc.clone();
                                    view! {
                                        <div class="conv-actions">
                                            {(!archived).then(|| view! {
                                                <button class="icon-btn small" class:on=pinned title=if pinned { "Unpin" } else { "Pin" } aria-label=if pinned { "Unpin" } else { "Pin" }
                                                    on:click=move |_| c.toggle_pin(p.clone())>{icons::pin()}</button>
                                            })}
                                            <button class="icon-btn small" class:on=archived title=if archived { "Bring back from the archive" } else { "Archive" }
                                                aria-label=if archived { "Unarchive" } else { "Archive" }
                                                on:click=move |_| c.toggle_archive(a.clone())>{icons::archive()}</button>
                                            <button class="icon-btn small" title="Rename" aria-label="Rename"
                                                on:click=move |_| renaming.set(true)>{icons::pencil()}</button>
                                            <button class="icon-btn small" title="Delete chat" aria-label="Delete chat"
                                                on:click=move |_| confirm.set(true)>{icons::trash()}</button>
                                        </div>
                                    }
                                }
                            }
                        >
                            {
                                let id_del = id_del.clone();
                                view! {
                                    <button class="danger-chip" on:click=move |_| { confirm.set(false); c.delete(id_del.clone()); }>"Delete"</button>
                                    <button class="icon-btn small" aria-label="Cancel" on:click=move |_| confirm.set(false)>{icons::close()}</button>
                                }
                            }
                        </Show>
                    }
                }
            </Show>
        </div>
    }
}

/// Emoji avatars show as text; picture avatars as a small image.
pub fn avatar_text(a: &str) -> AnyView {
    if a.starts_with("data:image/") {
        view! { <img class="avatar-img" src=a.to_string() alt="" /> }.into_any()
    } else {
        a.to_string().into_any()
    }
}

#[component]
fn ModelPicker() -> impl IntoView {
    let c = ctx();
    view! {
        <select class="model-picker" aria-label="Model"
            on:change=move |ev| {
                let v = event_target_value(&ev);
                if v == "__add" || v == "__device" {
                    // Put the picker back on the current model, so choosing this again works.
                    let sel = c.settings.get_untracked().selected_model;
                    event_target::<web_sys::HtmlSelectElement>(&ev).set_value(&sel);
                    c.open_settings(if v == "__add" { SettingsTab::Providers } else { SettingsTab::Device });
                } else {
                    c.set_model(v);
                }
            }>
            {move || {
                let sel = c.settings.with(|s| s.selected_model.clone());
                let mut groups: Vec<(String, Vec<(String, String)>)> = Vec::new();
                for (id, label, group) in c.model_choices() {
                    match groups.iter_mut().find(|g| g.0 == group) {
                        Some(g) => g.1.push((id, label)),
                        None => groups.push((group, vec![(id, label)])),
                    }
                }
                let empty = groups.is_empty();
                view! {
                    {empty.then(|| view! { <option value="" prop:selected=true>"No model yet"</option> })}
                    {groups.into_iter().map(|(group, items)| {
                        let sel = sel.clone();
                        view! {
                            <optgroup label=group>
                                {items.into_iter().map(|(id, label)| {
                                    let s = id == sel;
                                    // The property, not the attribute: it still works after the user picked by hand.
                                    view! { <option value=id prop:selected=s>{label}</option> }
                                }).collect_view()}
                            </optgroup>
                        }
                    }).collect_view()}
                    <option value="__device">"+ AI on this device (no key)…"</option>
                    <option value="__add">"+ Add AI provider…"</option>
                }
            }}
        </select>
    }
}

#[component]
fn Header() -> impl IntoView {
    let c = ctx();
    // A memo: the title is only drawn again when it really changes, not with every change to a chat.
    let title = Memo::new(move |_| {
        c.current_conversation().and_then(|cv| {
            cv.character_id.as_ref().and_then(|id| c.character_of(id)).map(|ch| (ch.avatar, ch.name))
        })
    });
    view! {
        <header class="topbar" class:with-character=move || title.with(Option::is_some)>
            <button class="icon-btn menu-btn" aria-label="Chats" on:click=move |_| c.sidebar_open.update(|o| *o = !*o)>
                {icons::menu()}
            </button>
            <Show when=move || !c.characters_open.get() fallback=|| view! { <div class="topbar-title">"Characters"</div> }>
                {move || title.get().map(|(a, n)| view! { <div class="topbar-title char-title"><span class="conv-avatar">{avatar_text(&a)}</span><span class="title-name">{n}</span></div> })}
                <ModelPicker />
                <button class="icon-btn memory-btn" title="Memory: what talkdude knows about you" aria-label="Memory"
                    on:click=move |_| c.open_settings(SettingsTab::Memory)>{icons::notebook()}</button>
                <Show when=move || c.current.get().is_some()>
                    <button class="icon-btn pins-btn" class:on=move || !c.chat_memories().is_empty()
                        title="Pinned memories: always sent to the AI in this chat" aria-label="Pinned memories"
                        on:click=move |_| c.pins_open.update(|o| *o = !*o)>{icons::pin()}
                        {move || { let n = c.chat_memories().len(); (n > 0).then(|| view! { <span class="pin-count">{n}</span> }) }}
                    </button>
                </Show>
                <Show when=move || c.current.get().is_some()>
                    <button class="icon-btn export-btn" title="Save this chat as a file" aria-label="Export chat" on:click=move |_| {
                        let Some(id) = c.current.get_untracked() else { return };
                        spawn_local(async move {
                            match bridge::export_chat(&id).await {
                                Ok(p) => c.notify(format!("Saved to {p}")),
                                Err(e) => c.notify(e),
                            }
                        });
                    }>{icons::export()}</button>
                </Show>
            </Show>
            <Show when=move || c.pins_open.get() && c.current.get().is_some()>
                <PinsPanel />
            </Show>
        </header>
    }
}

/// The open chat's pinned memories: always sent to the AI in this chat.
#[component]
fn PinsPanel() -> impl IntoView {
    let c = ctx();
    let draft = RwSignal::new(String::new());
    let add = move || {
        let t = draft.get_untracked();
        if !t.trim().is_empty() {
            c.pin_to_chat(t);
            draft.set(String::new());
        }
    };
    // A new chat closes the panel.
    let opened_in = c.current.get_untracked();
    Effect::new(move |_| {
        if c.current.get() != opened_in {
            c.pins_open.set(false);
        }
    });
    view! {
        <div class="pins-panel" role="dialog" aria-label="Pinned memories">
            <div class="pins-head">
                <strong>"Pinned memories"</strong>
                <button class="icon-btn small" aria-label="Close" data-close="" on:click=move |_| c.pins_open.set(false)>{icons::close()}</button>
            </div>
            <p class="hint">"The AI always sees these in this chat."</p>
            <div class="pins-list">
                {move || {
                    let list = c.chat_memories();
                    if list.is_empty() {
                        view! { <p class="tools-empty">"Nothing pinned yet."</p> }.into_any()
                    } else {
                        list.into_iter().map(|m| {
                            let id = m.id.clone();
                            view! {
                                <div class="pin-row">
                                    <span class="pin-text">{m.text.clone()}</span>
                                    <button class="icon-btn small" title="Unpin" aria-label="Unpin" on:click=move |_| c.unpin_from_chat(id.clone())>{icons::close()}</button>
                                </div>
                            }
                        }).collect_view().into_any()
                    }
                }}
            </div>
            <div class="pins-add">
                <input type="text" placeholder="Add a memory…" aria-label="Add a memory" prop:value=move || draft.get()
                    on:input=move |ev| draft.set(event_target_value(&ev))
                    on:keydown=move |ev: leptos::ev::KeyboardEvent| if ev.key() == "Enter" { ev.prevent_default(); add(); } />
                <button class="btn" on:click=move |_| add()>"Add"</button>
            </div>
        </div>
    }
}

/// Copy or Run on a code block in an answer.
fn code_action(c: Ctx, btn: web_sys::Element) {
    let act = btn.get_attribute("data-act").unwrap_or_default();
    let Ok(Some(block)) = btn.closest(".code") else { return };
    let code = block.query_selector("pre code").ok().flatten().and_then(|e| e.text_content()).unwrap_or_default();
    let lang = block.get_attribute("data-lang").unwrap_or_default();
    match act.as_str() {
        "copy" => copy_text(code, c),
        "run" => {
            let out = block.query_selector(".code-out").ok().flatten();
            if let Some(o) = &out {
                o.set_text_content(Some("Running…"));
                let _ = o.remove_attribute("hidden");
                let _ = o.class_list().remove_1("bad");
            }
            spawn_local(async move {
                let r = bridge::run_code(&lang, &code).await;
                if let Some(o) = out {
                    match r {
                        Ok(r) => {
                            let mut text = r.output.clone();
                            if let Some(e) = &r.error {
                                if !text.is_empty() {
                                    text.push('\n');
                                }
                                text.push_str(e);
                                let _ = o.class_list().add_1("bad");
                            }
                            if text.is_empty() {
                                text = "(no output)".into();
                            }
                            o.set_text_content(Some(&text));
                        }
                        Err(e) => {
                            o.set_text_content(Some(&e));
                            let _ = o.class_list().add_1("bad");
                        }
                    }
                }
            });
        }
        _ => {}
    }
}

pub fn copy_text(text: String, c: Ctx) {
    let clip = window().navigator().clipboard();
    spawn_local(async move {
        let ok = wasm_bindgen_futures::JsFuture::from(clip.write_text(&text)).await.is_ok();
        c.notify(if ok { "Copied" } else { "Could not copy" });
    });
}

fn sources_view(sources: Vec<Source>) -> impl IntoView {
    (!sources.is_empty()).then(|| {
        view! {
            <details class="sources">
                <summary>{format!("Sources ({})", sources.len())}</summary>
                <ol>
                    {sources.into_iter().map(|s| {
                        let host = s.url.split('/').nth(2).unwrap_or("").to_string();
                        view! { <li><a href=s.url.clone()>{if s.title.is_empty() { s.url.clone() } else { s.title.clone() }}</a><span class="src-host">{host}</span></li> }
                    }).collect_view()}
                </ol>
            </details>
        }
    })
}

/// Pictures made by the model, each with a download button.
fn generated_images(images: Vec<talkdude_core::Image>) -> impl IntoView {
    let c = ctx();
    view! {
        <div class="gen-images">
            {images.into_iter().enumerate().map(|(i, img)| {
                let url = format!("data:{};base64,{}", img.mime, img.data);
                let ext = img.mime.split('/').nth(1).unwrap_or("png").to_string();
                let name = format!("talkdude-image-{}.{ext}", i + 1);
                view! {
                    <figure class="gen-image">
                        <img src=url alt="Picture made by the AI" />
                        <button class="btn small-btn" on:click=move |_| {
                            let (name, data, mime) = (name.clone(), img.data.clone(), img.mime.clone());
                            spawn_local(async move {
                                match bridge::save_file(&name, &data, &mime).await {
                                    Ok(p) => c.notify(format!("Saved to {p}")),
                                    Err(e) => c.notify(e),
                                }
                            });
                        }>{icons::download()}<span>"Download"</span></button>
                    </figure>
                }
            }).collect_view()}
        </div>
    }
}

#[component]
fn Bubble(m: Message, last: bool, last_user: bool) -> impl IntoView {
    let c = ctx();
    let is_user = m.role == Role::User;
    let html = if is_user { String::new() } else { markdown::render(&m.text) };
    let text = m.text.clone();
    let thinking = m.thinking.clone();
    let id = m.id.clone();
    let id_edit = m.id.clone();
    let editing = move || c.editing.get().as_deref() == Some(id_edit.as_str());
    let draft = RwSignal::new(m.text.clone());
    let images = m.images.clone();
    let files = m.files.clone();
    let id_reply = m.id.clone();
    let editing_reply = move || c.editing_reply.get().as_deref() == Some(id_reply.as_str());
    let reply_draft = RwSignal::new(m.text.clone());
    view! {
        <div class="msg" class:user=is_user class:model=!is_user>
            {(is_user && !images.is_empty()).then(|| view! {
                <div class="msg-images">
                    {images.iter().map(|i| {
                        let src = format!("data:{};base64,{}", i.mime, i.data);
                        if i.file.is_some() || i.mime == "application/pdf" {
                            let label = if i.name.is_empty() { "PDF".to_string() } else { i.name.clone() };
                            let note = i.file.as_ref().map(|f| {
                                if f.expires > js_sys::Date::now() as i64 { "Sent to Gemini, kept 48 hours" } else { "Gemini no longer keeps this file" }
                            });
                            view! { <span class="file-chip" title=note.unwrap_or("")>{if i.mime.starts_with("video/") { icons::camera().into_any() } else if i.mime.starts_with("audio/") { icons::speaker().into_any() } else { icons::doc().into_any() }}{label}</span> }.into_any()
                        } else if i.mime.starts_with("audio/") {
                            view! { <audio class="msg-audio" controls=true src=src></audio> }.into_any()
                        } else if i.mime.starts_with("video/") {
                            view! { <video class="msg-video" controls=true src=src></video> }.into_any()
                        } else if i.mime.starts_with("image/") {
                            view! { <img class="msg-img" src=src alt="Attached picture" /> }.into_any()
                        } else {
                            view! { <span class="file-chip">{icons::doc()}{i.mime.clone()}</span> }.into_any()
                        }
                    }).collect_view()}
                </div>
            })}
            {(!files.is_empty()).then(|| view! {
                <div class="msg-files">
                    {files.iter().filter(|f| !(f.native && images.iter().any(|i| i.name == f.name))).map(|f| view! { <span class="file-chip">{icons::doc()}{f.name.clone()}</span> }).collect_view()}
                </div>
            })}
            {(!thinking.is_empty()).then(|| view! {
                <details class="thinking"><summary>"Thinking"</summary><div class="thinking-text">{thinking.clone()}</div></details>
            })}
            {if is_user {
                let t = m.text.clone();
                let mid = m.id.clone();
                view! {
                    <Show when=editing.clone() fallback=move || view! { {(!t.is_empty()).then(|| view! { <div class="bubble">{t.clone()}</div> })} }>
                        {
                            let mid = mid.clone();
                            view! {
                                <div class="edit-box">
                                    <textarea rows="3" prop:value=move || draft.get() on:input=move |ev| draft.set(event_target_value(&ev))></textarea>
                                    <div class="form-actions">
                                        <button class="btn-primary" on:click=move |_| c.edit(mid.clone(), draft.get_untracked())>"Send"</button>
                                        <button class="btn" on:click=move |_| c.editing.set(None)>"Cancel"</button>
                                    </div>
                                </div>
                            }
                        }
                    </Show>
                }.into_any()
            } else {
                let mid = m.id.clone();
                view! {
                    <Show when=editing_reply.clone() fallback=move || view! { <div class="md" inner_html=html.clone()></div> }>
                        {
                            let mid = mid.clone();
                            view! {
                                <div class="edit-box">
                                    <textarea rows="6" prop:value=move || reply_draft.get() on:input=move |ev| reply_draft.set(event_target_value(&ev))></textarea>
                                    <div class="form-actions">
                                        <button class="btn-primary" on:click=move |_| c.edit_reply(mid.clone(), reply_draft.get_untracked())>"Save"</button>
                                        <button class="btn" on:click=move |_| c.editing_reply.set(None)>"Cancel"</button>
                                    </div>
                                </div>
                            }
                        }
                    </Show>
                }.into_any()
            }}
            {(!is_user && !images.is_empty()).then(|| generated_images(images.clone()))}
            {sources_view(m.sources.clone())}
            {m.error.clone().map(|e| view! { <div class="msg-error" role="alert">{e}</div> })}
            <div class="msg-actions">
                {(!is_user && !text.is_empty()).then(|| {
                    let (t, t2, t3, t4, id) = (text.clone(), text.clone(), text.clone(), text.clone(), id.clone());
                    let (id2, id3) = (id.clone(), id.clone());
                    let real = !id.starts_with("local-");
                    view! {
                        <button class="icon-btn small" title="Copy" aria-label="Copy" on:click=move |_| copy_text(t.clone(), c)>{icons::copy()}</button>
                        <button class="icon-btn small speak-btn" class:on=move || c.speaking.get().as_deref() == Some(id2.as_str())
                            title="Read aloud" aria-label="Read aloud" on:click=move |_| speech::speak(c, id.clone(), &t2)>{icons::speaker()}</button>
                        {real.then(|| view! {
                            <button class="icon-btn small" title="Edit this answer" aria-label="Edit reply" disabled=move || c.busy()
                                on:click=move |_| { reply_draft.set(t3.clone()); c.editing_reply.set(Some(id3.clone())); }>{icons::pencil()}</button>
                            <button class="icon-btn small" title="Pin to this chat's memory (always sent to the AI here)" aria-label="Pin to memory"
                                on:click=move |_| c.pin_to_chat(t4.clone())>{icons::pin()}</button>
                        })}
                    }
                })}
                {(!is_user && m.variants.len() > 1).then(|| {
                    let (id_a, id_b) = (m.id.clone(), m.id.clone());
                    let (cur, total) = (m.variant, m.variants.len());
                    view! {
                        <span class="variants">
                            <button class="icon-btn small" aria-label="Previous version" disabled={move || cur == 0 || c.busy()}
                                on:click=move |_| c.show_variant(id_a.clone(), cur.saturating_sub(1))>"‹"</button>
                            <span class="variant-count">{format!("{}/{}", cur + 1, total)}</span>
                            <button class="icon-btn small" aria-label="Next version" disabled={move || cur + 1 >= total || c.busy()}
                                on:click=move |_| c.show_variant(id_b.clone(), cur + 1)>"›"</button>
                        </span>
                    }
                })}
                {(!is_user && last).then(|| view! {
                    <button class="icon-btn small regen-btn" title="Write again" aria-label="Write again"
                        disabled=move || c.busy() on:click=move |_| c.regenerate()>{icons::redo()}</button>
                })}
                {(!is_user && !m.id.starts_with("local-")).then(|| {
                    let mid = m.id.clone();
                    view! {
                        <button class="icon-btn small" title="Continue from here in a new chat" aria-label="Continue in a new chat"
                            disabled=move || c.busy() on:click=move |_| c.branch_to_new_chat(mid.clone())>{icons::branch()}</button>
                    }
                })}
                {(is_user && m.branch_count > 1).then(|| {
                    let (id_a, id_b) = (m.id.clone(), m.id.clone());
                    let (cur, total) = (m.branch_index, m.branch_count);
                    view! {
                        <span class="variants" title="Versions of the chat after this message was edited">
                            <button class="icon-btn small" aria-label="Previous chat version" disabled={move || cur == 0 || c.busy()}
                                on:click=move |_| c.show_branch(id_a.clone(), cur.saturating_sub(1))>"‹"</button>
                            <span class="variant-count">{format!("{}/{}", cur + 1, total)}</span>
                            <button class="icon-btn small" aria-label="Next chat version" disabled={move || cur + 1 >= total || c.busy()}
                                on:click=move |_| c.show_branch(id_b.clone(), cur + 1)>"›"</button>
                        </span>
                    }
                })}
                {(is_user && !m.id.starts_with("local-")).then(|| {
                    let (mid, mid2) = (m.id.clone(), m.id.clone());
                    let (t, t2) = (m.text.clone(), m.text.clone());
                    let again = !last_user && !t2.trim().is_empty();
                    view! {
                        <button class="icon-btn small edit-btn" title="Edit (the chat as it is now stays as a version)" aria-label="Edit" disabled=move || c.busy()
                            on:click=move |_| { draft.set(t.clone()); c.editing.set(Some(mid.clone())); }>{icons::pencil()}</button>
                        {again.then(|| view! {
                            <button class="icon-btn small" title="Ask again from here (the chat as it is now stays as a version)" aria-label="Ask again"
                                disabled=move || c.busy() on:click=move |_| c.edit(mid2.clone(), t2.clone())>{icons::redo()}</button>
                        })}
                    }
                })}
            </div>
        </div>
    }
}

#[component]
fn Chat() -> impl IntoView {
    let c = ctx();
    let scroller: NodeRef<html::Div> = NodeRef::new();

    // The view follows the newest text until the user scrolls up, and again once back at the end.
    let following = StoredValue::new(true);
    let last_top = StoredValue::new(0);
    let on_scroll = move |_| {
        let Some(el) = scroller.get_untracked() else { return };
        let (top, left) = (el.scroll_top(), el.scroll_height() - el.scroll_top() - el.client_height());
        if left <= 40 {
            following.set_value(left <= 4 || top >= last_top.get_value());
        } else if top < last_top.get_value() {
            following.set_value(false);
        }
        last_top.set_value(top);
    };
    Effect::new(move |prev: Option<(Option<String>, usize)>| {
        let chat = c.current.get();
        let (n, from_user) = c.messages.with(|m| (m.len(), m.last().is_some_and(|x| x.role == Role::User)));
        c.live.with(|_| ());
        let (old_chat, old_n) = prev.unwrap_or((None, 0));
        // Opening a chat or sending a message always goes to the end.
        let jump = old_n == 0 || old_chat != chat || (from_user && n != old_n);
        if jump {
            following.set_value(true);
        }
        if let Some(el) = scroller.get_untracked().filter(|_| following.get_value()) {
            // After the new messages are laid out (twice: messages off screen only get
            // their real height once they come into view).
            to_bottom_later(el, 2, following, jump);
        }
        (chat, n)
    });

    // Links in answers open in the browser, never inside the app; code blocks have Copy and Run.
    let on_click = move |ev: leptos::ev::MouseEvent| {
        let Some(t) = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) else { return };
        if let Ok(Some(btn)) = t.closest("[data-act]") {
            code_action(c, btn);
            return;
        }
        let Ok(Some(a)) = t.closest("a[href]") else { return };
        ev.prevent_default();
        let href = a.get_attribute("href").unwrap_or_default();
        let lower = href.to_ascii_lowercase();
        if lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:") {
            spawn_local(async move { bridge::open_url(&href).await });
        }
    };

    // Long chats start with the newest messages; earlier ones come on request.
    let shown = RwSignal::new(PAGE);
    Effect::new(move |_| {
        let _ = c.current.get();
        shown.set(PAGE);
    });
    let visible = Memo::new(move |_| {
        let hidden = c.replacing.get();
        c.messages.with(|all| all.iter().filter(|m| Some(&m.id) != hidden.as_ref()).cloned().collect::<Vec<Message>>())
    });
    let hidden_count = move || visible.with(|v| v.len()).saturating_sub(shown.get());
    let rows = Memo::new(move |_| {
        let ms = visible.get();
        let n = ms.len();
        let from = n.saturating_sub(shown.get());
        let last_user = ms.iter().rposition(|m| m.role == Role::User);
        ms.into_iter()
            .enumerate()
            .skip(from)
            .map(|(i, m)| {
                let last = i + 1 == n && m.role == Role::Model;
                let lu = Some(i) == last_user;
                (row_key(&m, last, lu), m, last, lu)
            })
            .collect::<Vec<_>>()
    });
    let show_earlier = move || {
        // Keep the view where it is while older messages appear above.
        let before = scroller.get_untracked().map(|el| el.scroll_height() - el.scroll_top());
        shown.update(|n| *n += PAGE);
        if let (Some(el), Some(b)) = (scroller.get_untracked(), before) {
            let cb = wasm_bindgen::closure::Closure::once_into_js(move || el.set_scroll_top(el.scroll_height() - b));
            if let Some(w) = web_sys::window() {
                let _ = w.request_animation_frame(cb.unchecked_ref());
            }
        }
    };

    view! {
        <div class="chat" node_ref=scroller on:click=on_click on:scroll=on_scroll>
            <div class="chat-inner">
                <Show when=move || c.messages.with(|m| m.is_empty()) && !c.busy_here()>
                    <Welcome />
                </Show>
                <Show when=move || hidden_count() != 0>
                    <button class="btn earlier-btn" on:click=move |_| show_earlier()>
                        {move || format!("Show earlier messages ({})", hidden_count())}
                    </button>
                </Show>
                // Keyed: a message is drawn again only when it changed.
                <For each=move || rows.get() key=|r| r.0.clone() let((_, m, last, lu))>
                    <Bubble m=m last=last last_user=lu />
                </For>
                <Show when=move || c.busy_here()>
                    <LiveBubble />
                </Show>
            </div>
        </div>
    }
}

/// Scrolls to the newest message on the next frame(s), unless the user scrolls up meanwhile.
fn to_bottom_later(el: web_sys::HtmlDivElement, frames: u32, following: StoredValue<bool>, jump: bool) {
    let cb = wasm_bindgen::closure::Closure::once_into_js(move || {
        if !jump && !following.try_get_value().unwrap_or(false) {
            return;
        }
        el.set_scroll_top(el.scroll_height());
        if frames > 1 {
            to_bottom_later(el, frames - 1, following, jump);
        }
    });
    if let Some(w) = web_sys::window() {
        let _ = w.request_animation_frame(cb.unchecked_ref());
    }
}

/// The answer being written. Each part is drawn again only when that part changes.
#[component]
fn LiveBubble() -> impl IntoView {
    let c = ctx();
    fn part<T: PartialEq + Send + Sync + Default + 'static>(c: Ctx, f: fn(&state::Live) -> T) -> Memo<T> {
        Memo::new(move |_| c.live.with(|l| l.as_ref().map(f).unwrap_or_default()))
    }
    let has_thinking = part(c, |l| !l.thinking.is_empty());
    let has_text = part(c, |l| !l.text.is_empty());
    let waiting = part(c, |l| l.text.is_empty() && l.thinking.is_empty() && l.images.is_empty());
    let status = part(c, |l| l.status.clone());
    let notice = part(c, |l| l.notice.clone());
    let error = part(c, |l| l.error.clone());
    let sources = part(c, |l| l.sources.clone());
    let images = part(c, |l| l.images.len());
    // The thinking folds away when the answer starts; the user can open it again.
    let open = RwSignal::new(true);
    Effect::new(move |_| {
        if has_text.get() {
            open.set(false);
        }
    });
    let html = move || {
        c.live.with(|l| {
            let text = l.as_ref().map(|l| l.text.as_str()).unwrap_or("");
            // "[[remember: …]]" is for the app, not for reading.
            let tag = text.find("[[").filter(|i| {
                let t = text[*i..].trim_start_matches('[').trim_start().to_ascii_lowercase();
                t.starts_with("remember") || t.starts_with("ingat")
            });
            markdown::render(tag.map(|i| &text[..i]).unwrap_or(text))
        })
    };
    view! {
        <div class="msg model live">
            <Show when=move || has_thinking.get()>
                <details class="thinking" prop:open=move || open.get()>
                    <summary>"Thinking…"</summary>
                    <div class="thinking-text">{move || c.live.with(|l| l.as_ref().map(|l| l.thinking.clone()).unwrap_or_default())}</div>
                </details>
            </Show>
            {move || notice.get().map(|n| view! { <div class="msg-notice">{n}</div> })}
            <Show when=move || waiting.get() fallback=move || view! { <div class="md" inner_html=html></div> }>
                <div class="typing-row">
                    <div class="typing" aria-label="Writing"><span></span><span></span><span></span></div>
                    {move || status.get().map(|s| view! { <span class="status-text">{s}</span> })}
                </div>
            </Show>
            {move || (images.get() > 0).then(|| generated_images(c.live.with_untracked(|l| l.as_ref().map(|l| l.images.clone()).unwrap_or_default())))}
            {move || sources_view(sources.get())}
            {move || error.get().map(|e| view! { <div class="msg-error" role="alert">{e}</div> })}
        </div>
    }
}

/// How many messages a chat shows at first (and adds with "Show earlier").
const PAGE: usize = 40;

/// Changes when anything shown in a message changes.
fn row_key(m: &Message, last: bool, last_user: bool) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in m.text.bytes().chain(m.thinking.bytes()).chain(m.error.as_deref().unwrap_or("").bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!(
        "{}|{h:x}|{}|{}|{}|{}|{}|{}|{}|{}",
        m.id, m.text.len(), m.variant, m.variants.len(), m.branch_index, m.branch_count, m.images.len(), last, last_user
    )
}

#[component]
fn Welcome() -> impl IntoView {
    let c = ctx();
    let no_models = move || c.loaded.get() && c.model_choices().is_empty();
    view! {
        <div class="welcome">
            <div class="welcome-title">"talkdude"<span class="dot"></span></div>
            <Show
                when=no_models
                fallback=move || view! {
                    <Show when=move || c.loaded.get()>
                    <p class="welcome-sub">"What's up, dude? Ask me anything."</p>
                    <div class="welcome-chips">
                        {c.characters.get().into_iter().take(4).map(|ch| {
                            let id = ch.id.clone();
                            view! { <button class="chip" on:click=move |_| c.start_character(id.clone())>{avatar_text(&ch.avatar)}" "{ch.name.clone()}</button> }
                        }).collect_view()}
                    </div>
                    </Show>
                }
            >
                <AiSetup />
            </Show>
        </div>
    }
}

/// Mic button: first tap records, second tap turns the speech into text in the box.
fn dictate(c: Ctx, text: RwSignal<String>, area: NodeRef<html::Textarea>) {
    match c.dictation.get_untracked() {
        0 => {
            if !mic::ready(c) {
                return;
            }
            // 3 = starting (the browser may still be asking for the microphone).
            c.dictation.set(3);
            spawn_local(async move {
                match mic::start(|_| {}).await {
                    Ok(()) => {
                        if c.dictation.get_untracked() == 3 {
                            c.dictation.set(1);
                        } else {
                            mic::stop_and_discard();
                        }
                    }
                    Err(e) => {
                        c.dictation.set(0);
                        c.notify(e);
                    }
                }
            });
        }
        // Still starting (the browser may be asking for the microphone): wait for it.
        3 => {}
        1 => {
            let pcm = mic::stop();
            c.dictation.set(2);
            spawn_local(async move {
                match mic::transcribe(c, pcm).await {
                    Ok(t) if t.trim().is_empty() => c.notify("I didn't catch that. Try again a bit closer to the mic."),
                    Ok(t) => {
                        let cur = text.get_untracked();
                        let joined = if cur.trim().is_empty() { t } else { format!("{} {}", cur.trim_end(), t) };
                        text.set(joined.clone());
                        if let Some(el) = area.get_untracked() {
                            el.set_value(&joined);
                            let _ = el.focus();
                        }
                    }
                    Err(e) => c.notify(e),
                }
                c.dictation.set(0);
            });
        }
        _ => {}
    }
}

#[component]
fn Composer() -> impl IntoView {
    let c = ctx();
    let text = RwSignal::new(String::new());
    let area: NodeRef<html::Textarea> = NodeRef::new();
    let picker: NodeRef<html::Input> = NodeRef::new();

    // Grow with the text (up to a limit). Measuring forces a layout, so it only
    // happens when the box may need another size, not on every key.
    let last_len = StoredValue::new(0usize);
    let resize = move || {
        if let Some(el) = area.get_untracked() {
            let len = el.value().len();
            let shrank = len < last_len.get_value();
            last_len.set_value(len);
            let grows = el.scroll_height() > el.client_height() && el.client_height() < 220;
            if !shrank && !grows {
                return;
            }
            let style = el.unchecked_ref::<web_sys::HtmlElement>().style();
            let _ = style.set_property("height", "auto");
            let h = el.scroll_height().min(220);
            let _ = style.set_property("height", &format!("{h}px"));
        }
    };
    let submit = move || {
        let t = text.get_untracked();
        if t.trim().is_empty() && c.attachments.with_untracked(|a| a.is_empty()) {
            return;
        }
        if c.send(t) {
            text.set(String::new());
            if let Some(el) = area.get_untracked() {
                el.set_value("");
            }
            resize();
        }
    };
    let can_send = move || !text.with(|t| t.trim().is_empty()) || c.attachments.with(|a| !a.is_empty());
    // Sending failed: the text comes back.
    Effect::new(move |_| {
        if let Some(t) = c.retry_text.get() {
            c.retry_text.set(None);
            if text.with_untracked(|x| x.trim().is_empty()) {
                text.set(t.clone());
                if let Some(el) = area.get_untracked() {
                    el.set_value(&t);
                }
            }
        }
    });

    view! {
        <div class="composer-wrap">
            <Show when=move || c.attachments.with(|a| !a.is_empty())>
                <div class="attach-row">
                    {move || c.attachments.get().into_iter().enumerate().map(|(i, a)| {
                        let remove = move |_| c.attachments.update(|v| { if i < v.len() { v.remove(i); } });
                        match a {
                            Attachment::Reading(_) => view! { <span class="file-chip reading">{icons::doc()}"Reading…"</span> }.into_any(),
                            Attachment::Uploading(_, name, pct) => view! {
                                <span class="file-chip reading" title="Sending to Gemini (it keeps the file 48 hours)">{icons::upload()}{format!("{name} · {pct}%")}
                                    <button class="chip-x" aria-label="Stop sending" on:click=remove>{icons::close()}</button></span>
                            }.into_any(),
                            // A PDF's text for other AIs travels with the PDF chip.
                            Attachment::File(f) if f.native => ().into_any(),
                            Attachment::Picture(name, img) if !img.mime.starts_with("image/") || img.file.is_some() => {
                                let icon = if img.mime.starts_with("video/") { icons::camera().into_any() } else if img.mime.starts_with("audio/") { icons::speaker().into_any() } else { icons::doc().into_any() };
                                let (n1, n2) = (name.clone(), name.clone());
                                // Removing a PDF also removes its text.
                                let remove_all = move |_| c.attachments.update(|v| {
                                    if i < v.len() { v.remove(i); }
                                    v.retain(|x| !matches!(x, Attachment::File(f) if f.native && f.name == n2));
                                });
                                view! {
                                    <span class="file-chip" title=if img.file.is_some() { "Sent to Gemini (kept 48 hours)" } else { "" }>{icon}{n1}
                                        <button class="chip-x" aria-label="Remove file" on:click=remove_all>{icons::close()}</button></span>
                                }.into_any()
                            }
                            Attachment::Picture(_, img) => view! {
                                <span class="pic-chip"><img src=format!("data:{};base64,{}", img.mime, img.data) alt="Picture to send" />
                                    <button class="chip-x" aria-label="Remove picture" on:click=remove>{icons::close()}</button></span>
                            }.into_any(),
                            Attachment::File(f) => view! {
                                <span class="file-chip">{icons::doc()}{f.name.clone()}
                                    <button class="chip-x" aria-label="Remove file" on:click=remove>{icons::close()}</button></span>
                            }.into_any(),
                        }
                    }).collect_view()}
                </div>
            </Show>
            <div class="composer">
                <input type="file" multiple class="hidden-input" tabindex="-1" aria-hidden="true" node_ref=picker
                    accept="image/*,audio/*,video/*,.pdf,.docx,.txt,.md,.csv,.json,.xml,.html,.htm,.log,.yaml,.yml,.toml,.ini,.rs,.py,.js,.ts,.tsx,.jsx,.java,.kt,.c,.cpp,.h,.cs,.go,.php,.rb,.swift,.sql,.sh"
                    on:change=move |ev| {
                        let input: web_sys::HtmlInputElement = event_target(&ev);
                        if let Some(files) = input.files() { files::add(c, files); }
                        input.set_value("");
                    } />
                <button class="icon-btn tool-btn" title="Attach pictures or files" aria-label="Attach"
                    on:click=move |_| { if let Some(p) = picker.get_untracked() { p.click(); } }>{icons::clip()}</button>
                <textarea
                    node_ref=area
                    rows="1"
                    placeholder="Message"
                    aria-label="Message"
                    prop:value=move || text.get()
                    on:input=move |ev| { text.set(event_target_value(&ev)); resize(); }
                    on:paste=move |ev: leptos::ev::ClipboardEvent| {
                        if let Some(files) = ev.clipboard_data().and_then(|d| d.files()) {
                            if files.length() > 0 { ev.prevent_default(); files::add(c, files); }
                        }
                    }
                    on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                        if ev.key() == "Enter" && !ev.shift_key() && !ev.is_composing() && !coarse_pointer() {
                            ev.prevent_default();
                            submit();
                        }
                    }
                ></textarea>
                <button class="icon-btn tool-btn mic-btn" class:rec=move || c.dictation.get() == 1 class:wait=move || c.dictation.get() == 2
                    title=move || match c.dictation.get() { 1 => "Stop and write what I said", 2 => "Writing what you said…", _ => "Speak instead of typing" }
                    aria-label="Dictate" disabled=move || c.dictation.get() == 2
                    on:click=move |_| dictate(c, text, area)>{icons::mic()}</button>
                <Show when=move || !c.busy() && text.with(|t| t.trim().is_empty()) && c.attachments.with(|a| a.is_empty()) && c.dictation.get() == 0>
                    <button class="icon-btn tool-btn wave-btn" title="Voice chat" aria-label="Voice chat" on:click=move |_| voice::open(c)>{icons::wave()}</button>
                </Show>
                <Show
                    when=move || c.busy_here()
                    fallback=move || view! {
                        <button class="send-btn" aria-label="Send" title="Send" disabled=move || !can_send() on:click=move |_| submit()>{icons::send()}</button>
                    }
                >
                    <button class="send-btn stop" aria-label="Stop" title="Stop" on:click=move |_| c.stop()>{icons::stop()}</button>
                </Show>
            </div>
            <ToolsBar />
        </div>
    }
}

/// A row in the Tools menu with a switch.
fn tool_row(icon: AnyView, title: &'static str, sub: &'static str, on: Signal<bool>, flip: impl Fn() + 'static) -> impl IntoView {
    view! {
        <button class="tool-row" role="menuitemcheckbox" aria-checked=move || on.get().to_string() on:click=move |_| flip()>
            <span class="tool-ic">{icon}</span>
            <span class="tool-text"><span class="tool-title">{title}</span><span class="tool-sub">{sub}</span></span>
            <span class="switch" class:on=move || on.get()><span class="knob"></span></span>
        </button>
    }
}

/// Web search, thinking, code and the user's instructions, under the message box.
#[component]
fn ToolsBar() -> impl IntoView {
    let c = ctx();
    let open = c.tools_open;
    on_cleanup(move || open.set(false));
    let web = Signal::derive(move || c.settings.with(|s| s.web));
    let think = Signal::derive(move || c.settings.with(|s| s.think));
    let code = Signal::derive(move || c.settings.with(|s| s.code_execution));
    // Tools belong to the open chat (and are the start for new chats).
    let save = move |f: fn(&mut bridge::Settings)| {
        c.settings.update(f);
        c.save_tools();
    };
    let shows_think = move || c.model_thinks();
    let shows_code = move || c.model_runs_code();
    let active = move || {
        let mut n = 0;
        if web.get() {
            n += 1;
        }
        if think.get() && shows_think() {
            n += 1;
        }
        if code.get() && shows_code() {
            n += 1;
        }
        n + c.settings.with(|s| s.instructions.iter().filter(|i| i.on).count())
    };
    view! {
        <div class="composer-tools">
            <div class="tools-wrap">
                <button class="toggle tools-btn" class:on=move || open.get() aria-haspopup="menu" aria-expanded=move || open.get().to_string()
                    title="Tools: web search, thinking, code and your instructions"
                    on:click=move |_| open.update(|o| *o = !*o)>
                    {icons::tools()}<span>"Tools"</span>
                    <Show when=move || active() != 0><span class="tools-count">{active}</span></Show>
                </button>
                <Show when=move || open.get()>
                    <div class="popup-backdrop" data-close="" on:click=move |_| open.set(false)></div>
                    <div class="tools-menu" role="menu">
                        <div class="tools-head">"Tools"</div>
                        {tool_row(icons::globe().into_any(), "Web search", "Search the internet and read pages before answering", web, move || save(|s| s.web = !s.web))}
                        <Show when=shows_think>
                            {tool_row(icons::bulb().into_any(), "Think first", "Slower, but better at hard questions", think, move || save(|s| s.think = !s.think))}
                            <Show when=move || think.get() && !c.thinking_levels().is_empty()>
                                <div class="level-row" role="group" aria-label="Thinking level">
                                    {move || c.thinking_levels().iter().map(|l| {
                                        let l = *l;
                                        view! {
                                            <button class="chip level" class:on=move || c.settings.with(|s| s.thinking_level == l)
                                                on:click=move |_| { c.settings.update(|s| s.thinking_level = l.to_string()); c.save_tools(); }>
                                                {match l { "low" => "Low", "medium" => "Medium", _ => "High" }}
                                            </button>
                                        }
                                    }).collect_view()}
                                </div>
                            </Show>
                        </Show>
                        <Show when=shows_code>
                            {tool_row(icons::code().into_any(), "Code execution", "Gemini writes and runs Python to work things out", code, move || save(|s| s.code_execution = !s.code_execution))}
                        </Show>
                        <div class="tools-sub-head">"Your instructions"</div>
                        <Show when=move || c.settings.with(|s| s.instructions.is_empty())>
                            <p class="tools-empty">"Tell talkdude how to answer, for example \"Always answer in Indonesian\"."</p>
                        </Show>
                        {move || c.settings.with(|s| s.instructions.clone()).into_iter().map(|ins| {
                            let id = ins.id.clone();
                            view! {
                                <label class="ins-row">
                                    <input type="checkbox" prop:checked=ins.on on:change=move |_| {
                                        let id = id.clone();
                                        c.settings.update(|s| { if let Some(i) = s.instructions.iter_mut().find(|i| i.id == id) { i.on = !i.on; } });
                                        c.save_settings();
                                    } />
                                    <span>{ins.text.clone()}</span>
                                </label>
                            }
                        }).collect_view()}
                        <button class="link-btn" on:click=move |_| { open.set(false); c.open_settings(SettingsTab::Persona); }>"Manage instructions…"</button>
                    </div>
                </Show>
            </div>
            <Show when=move || web.get()>
                <button class="chip active-chip" title="Web search is on (tap to turn off)" on:click=move |_| save(|s| s.web = false)>{icons::globe()}"Web"</button>
            </Show>
            <Show when=move || think.get() && shows_think()>
                <button class="chip active-chip" title="Thinking is on (tap to turn off)" on:click=move |_| save(|s| s.think = false)>
                    {icons::bulb()}{move || if c.thinking_levels().is_empty() { "Think".to_string() } else {
                        format!("Think · {}", match c.settings.with(|s| s.thinking_level.clone()).as_str() { "low" => "Low", "medium" => "Medium", _ => "High" })
                    }}
                </button>
            </Show>
            <Show when=move || code.get() && shows_code()>
                <button class="chip active-chip" title="Code execution is on (tap to turn off)" on:click=move |_| save(|s| s.code_execution = false)>{icons::code()}"Code"</button>
            </Show>
            <span class="composer-note">"AI can be wrong. Check important answers."</span>
        </div>
    }
}

/// First start: pick how talkdude thinks, and start right here.
#[component]
fn AiSetup() -> impl IntoView {
    let c = ctx();
    let key = RwSignal::new(String::new());
    let status = RwSignal::new(None::<(bool, String)>);
    let busy = RwSignal::new(false);
    // The model to suggest: small for phones and the Edge version.
    let pick = move || {
        let phone = coarse_pointer();
        let prefer: &[&str] = if cfg!(feature = "web") { &["qwen2.5-0.5b"] } else if phone { &["qwen2.5-1.5b", "qwen3.5-0.8b"] } else { &["qwen3.5-0.8b", "qwen2.5-1.5b"] };
        c.device.with(|d| prefer.iter().find_map(|k| d.iter().find(|m| m.key == *k)).or_else(|| d.first()).cloned())
    };
    let progress = move || pick().and_then(|m| c.downloads.with(|d| d.get(&m.file).copied()));
    // When the download finishes, start with that model.
    Effect::new(move |prev: Option<bool>| {
        let done = pick().map(|m| m.downloaded).unwrap_or(false);
        if done && prev == Some(false) {
            if let Some(m) = pick() {
                c.set_model(format!("device::{}", m.key));
            }
        }
        done
    });
    // Saves the provider, checks it, and starts with its best model.
    let start = move |preset: &'static str, name: &'static str, k: Option<String>, status: RwSignal<Option<(bool, String)>>| {
        let p = talkdude_core::presets::preset(preset).expect("a known preset");
        let prov = talkdude_core::Provider {
            id: String::new(),
            kind: p.kind,
            name: if k.is_some() { name.into() } else { p.name.into() },
            base_url: p.base_url.into(),
            models: p.models.iter().map(|m| m.to_string()).collect(),
            has_key: false,
        };
        busy.set(true);
        status.set(Some((true, if k.is_some() { "Checking the key…" } else { "Connecting…" }.into())));
        spawn_local(async move {
            match bridge::provider_save(&prov, k).await {
                Ok(saved) => match bridge::provider_models(&saved.id, false).await {
                    Ok(list) => {
                        // Only the models that are really there.
                        let mut saved = saved;
                        saved.models = talkdude_core::models::refreshed(&saved.models, &list);
                        let _ = bridge::provider_save(&saved, None).await;
                        c.reload_providers();
                        c.set_model(talkdude_core::make_model_id(&saved.id, &saved.models[0]));
                        status.set(None);
                        c.notify(format!("{name} is ready. Say hi!"));
                    }
                    Err(e) => {
                        let _ = bridge::provider_delete(&saved.id).await;
                        status.set(Some((false, e)));
                    }
                },
                Err(e) => status.set(Some((false, e))),
            }
            busy.set(false);
        });
    };
    let start_gemini = move || {
        if busy.get_untracked() {
            return; // already checking (Enter pressed twice)
        }
        let k = key.get_untracked().trim().to_string();
        if k.len() < 20 {
            status.set(Some((false, "Paste the whole key from Google AI Studio.".into())));
            return;
        }
        start("gemini", "Google Gemini", Some(k), status);
    };
    let cloud_status = RwSignal::new(None::<(bool, String)>);
    view! {
        <p class="welcome-sub">"Choose an AI to start. All are free."</p>
        <div class="setup-cards">
            <div class="setup-card">
                <div class="setup-head">{icons::globe()}<span class="setup-title">"Cloud AI without a key"</span></div>
                <p class="setup-sub">"No account and nothing to download. Runs at OVHcloud in Europe, which says it doesn't store what you send. A few messages a minute."</p>
                <button class="btn-primary" disabled=move || busy.get() on:click=move |_| start("ovh", "OVHcloud", None, cloud_status)>"Start now"</button>
                {move || cloud_status.get().map(|(ok, m)| view! { <div class=if ok { "status ok" } else { "status bad" }>{m}</div> })}
            </div>
            <div class="setup-card">
                <div class="setup-head">{icons::chip()}<span class="setup-title">"On-device AI"</span></div>
                <p class="setup-sub">"Runs on this device. No key, no limits, works offline."</p>
                {move || pick().map(|m| {
                    let (file, url, size, key2) = (m.file.clone(), m.url.clone(), m.size, m.key.clone());
                    view! {
                        <p class="setup-model">{format!("{} · {}", m.name, crate::settings::gb(m.size))}</p>
                        {move || match progress() {
                            Some(p) => view! {
                                <div class="bar"><div class="bar-fill" style=format!("width:{:.0}%", p * 100.0)></div></div>
                                <span class="hint">{format!("Getting your on-device AI ready… {:.0}%", p * 100.0)}</span>
                            }.into_any(),
                            None => {
                                let (file, url, key2) = (file.clone(), url.clone(), key2.clone());
                                if m.downloaded {
                                    view! { <button class="btn-primary" on:click=move |_| c.set_model(format!("device::{key2}"))>"Start"</button> }.into_any()
                                } else {
                                    view! { <button class="btn-primary" on:click=move |_| c.download(file.clone(), url.clone(), size)>{icons::download()}<span>"Download and start"</span></button> }.into_any()
                                }
                            }
                        }}
                    }
                })}
            </div>
            <div class="setup-card">
                <div class="setup-head">{icons::key()}<span class="setup-title">"Google Gemini"</span></div>
                <p class="setup-sub">"Smarter answers, pictures, files and Google Search. Needs a free key."</p>
                <button class="link-btn" on:click=move |_| { spawn_local(async move { bridge::open_url("https://aistudio.google.com/apikey").await }); }>"Get a free key at Google AI Studio"</button>
                <div class="add-row">
                    <input type="password" autocomplete="off" spellcheck="false" placeholder="Paste your key"
                        prop:value=move || key.get() on:input=move |ev| key.set(event_target_value(&ev))
                        on:keydown=move |ev: leptos::ev::KeyboardEvent| { if ev.key() == "Enter" { start_gemini(); } } />
                    <button class="btn-primary" disabled=move || busy.get() on:click=move |_| start_gemini()>"Start"</button>
                </div>
                {move || status.get().map(|(ok, m)| view! { <div class=if ok { "status ok" } else { "status bad" }>{m}</div> })}
            </div>
        </div>
        <button class="link-btn setup-more" on:click=move |_| c.open_settings(SettingsTab::Providers)>"Other AI providers: Kilo, Groq, OpenRouter, OpenAI, Claude, Ollama…"</button>
    }
}
