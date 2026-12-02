//! talkdude 2: the screen, written in Rust (Leptos) and compiled to WebAssembly.

mod bridge;
mod characters;
mod files;
mod icons;
mod mic;
mod migrate;
mod settings;
mod speech;
mod state;
mod voice;

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;

use talkdude_core::web::Source;
use talkdude_core::{markdown, Message, Role};

use state::{ctx, Attachment, Ctx, SettingsTab};

fn main() {
    console_error_panic_hook::set_once();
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
    Effect::new(move |_| apply_theme(&c.settings.with(|s| s.theme.clone())));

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
    let confirm = RwSignal::new(None::<String>);
    let renaming = RwSignal::new(None::<String>);
    view! {
        <aside class="sidebar">
            <div class="side-top">
                <Brand />
                <button class="btn-new" on:click=move |_| c.new_chat()>{icons::plus()}<span>"New chat"</span></button>
                <button class="side-link" class:active=move || c.characters_open.get()
                    on:click=move |_| { c.characters_open.set(true); c.sidebar_open.set(false); }>
                    {icons::people()}<span>"Characters"</span>
                </button>
                <input class="side-search" type="search" placeholder="Search chats" aria-label="Search chats"
                    prop:value=move || c.search.get()
                    on:input=move |ev| {
                        c.search.set(event_target_value(&ev));
                        c.reload_conversations();
                    } />
            </div>
            <nav class="conv-list" aria-label="Chats">
                <For each=move || c.conversations.get() key=|cv| (cv.id.clone(), cv.title.clone(), cv.pinned) let(cv)>
                    {
                        let id = cv.id.clone();
                        let (id_open, id_active, id_confirm, id_ask, id_del, id_pin, id_ren, id_ren2) =
                            (id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
                        let avatar = cv.character_id.as_ref().and_then(|ch| c.character_of(ch)).map(|ch| ch.avatar);
                        let title = cv.title.clone();
                        let pinned = cv.pinned;
                        view! {
                            <div class="conv" class:active=move || c.current.get().as_deref() == Some(id_active.as_str())>
                                <Show
                                    when=move || renaming.get().as_deref() == Some(id_ren.as_str())
                                    fallback={
                                        let title = title.clone();
                                        let avatar = avatar.clone();
                                        move || {
                                            let id_open = id_open.clone();
                                            view! {
                                                <button class="conv-title" title=title.clone() on:click=move |_| c.open(id_open.clone())>
                                                    {avatar.clone().map(|a| view! { <span class="conv-avatar">{avatar_text(&a)}</span> })}
                                                    {pinned.then(|| view! { <span class="pin-mark" aria-label="Pinned">"•"</span> })}
                                                    {title.clone()}
                                                </button>
                                            }
                                        }
                                    }
                                >
                                    {
                                        let id_ren2 = id_ren2.clone();
                                        let t = title.clone();
                                        view! {
                                            <input class="conv-rename" prop:value=t aria-label="Chat name"
                                                on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                                                    if ev.key() == "Enter" { c.rename(id_ren2.clone(), event_target_value(&ev)); renaming.set(None); }
                                                    if ev.key() == "Escape" { renaming.set(None); }
                                                }
                                                on:blur=move |_| renaming.set(None) />
                                        }
                                    }
                                </Show>
                                <Show
                                    when=move || confirm.get().as_deref() == Some(id_confirm.as_str())
                                    fallback={
                                        let id_ask = id_ask.clone();
                                        let id_pin = id_pin.clone();
                                        let id = id.clone();
                                        move || {
                                            let (a, p, r) = (id_ask.clone(), id_pin.clone(), id.clone());
                                            view! {
                                                <div class="conv-actions">
                                                    <button class="icon-btn small" title=if pinned { "Unpin" } else { "Pin" } aria-label=if pinned { "Unpin" } else { "Pin" }
                                                        on:click=move |_| c.toggle_pin(p.clone())>{icons::pin()}</button>
                                                    <button class="icon-btn small" title="Rename" aria-label="Rename"
                                                        on:click=move |_| renaming.set(Some(r.clone()))>{icons::pencil()}</button>
                                                    <button class="icon-btn small" title="Delete chat" aria-label="Delete chat"
                                                        on:click=move |_| confirm.set(Some(a.clone()))>{icons::trash()}</button>
                                                </div>
                                            }
                                        }
                                    }
                                >
                                    {
                                        let id_del = id_del.clone();
                                        view! {
                                            <button class="danger-chip" on:click=move |_| { confirm.set(None); c.delete(id_del.clone()); }>"Delete"</button>
                                            <button class="icon-btn small" aria-label="Cancel" on:click=move |_| confirm.set(None)>{icons::close()}</button>
                                        }
                                    }
                                </Show>
                            </div>
                        }
                    }
                </For>
                <Show when=move || c.loaded.get() && c.conversations.with(|v| v.is_empty())>
                    <p class="side-empty">{move || if c.search.with(|s| s.trim().is_empty()) { "Your chats will show up here." } else { "No chats found." }}</p>
                </Show>
            </nav>
            <button class="side-settings" on:click=move |_| c.open_settings(SettingsTab::Providers)>
                {icons::gear()}<span>"Settings"</span>
            </button>
        </aside>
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
                if v == "__add" {
                    c.open_settings(SettingsTab::Providers);
                    // Put the picker back on the current model.
                    let sel = c.settings.get_untracked().selected_model;
                    c.settings.update(|s| s.selected_model = String::new());
                    c.settings.update(|s| s.selected_model = sel);
                } else if v == "__device" {
                    c.open_settings(SettingsTab::Device);
                    let sel = c.settings.get_untracked().selected_model;
                    c.settings.update(|s| s.selected_model = String::new());
                    c.settings.update(|s| s.selected_model = sel);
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
                    {empty.then(|| view! { <option value="" selected=true>"No model yet"</option> })}
                    {groups.into_iter().map(|(group, items)| {
                        let sel = sel.clone();
                        view! {
                            <optgroup label=group>
                                {items.into_iter().map(|(id, label)| {
                                    let s = id == sel;
                                    view! { <option value=id selected=s>{label}</option> }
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
    let title = move || {
        c.current_conversation().and_then(|cv| {
            cv.character_id.as_ref().and_then(|id| c.character_of(id)).map(|ch| (ch.avatar, ch.name))
        })
    };
    view! {
        <header class="topbar">
            <button class="icon-btn menu-btn" aria-label="Chats" on:click=move |_| c.sidebar_open.update(|o| *o = !*o)>
                {icons::menu()}
            </button>
            <Show when=move || !c.characters_open.get() fallback=|| view! { <div class="topbar-title">"Characters"</div> }>
                {move || title().map(|(a, n)| view! { <div class="topbar-title char-title"><span class="conv-avatar">{avatar_text(&a)}</span>{n}</div> })}
                <ModelPicker />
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
        </header>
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
    view! {
        <div class="msg" class:user=is_user class:model=!is_user>
            {(!images.is_empty()).then(|| view! {
                <div class="msg-images">
                    {images.iter().map(|i| view! { <img class="msg-img" src=format!("data:{};base64,{}", i.mime, i.data) alt="Attached picture" /> }).collect_view()}
                </div>
            })}
            {(!files.is_empty()).then(|| view! {
                <div class="msg-files">
                    {files.iter().map(|f| view! { <span class="file-chip">{icons::doc()}{f.name.clone()}</span> }).collect_view()}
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
                view! { <div class="md" inner_html=html></div> }.into_any()
            }}
            {sources_view(m.sources.clone())}
            {m.error.clone().map(|e| view! { <div class="msg-error" role="alert">{e}</div> })}
            <div class="msg-actions">
                {(!is_user && !text.is_empty()).then(|| {
                    let (t, t2, id) = (text.clone(), text.clone(), id.clone());
                    let id2 = id.clone();
                    view! {
                        <button class="icon-btn small" title="Copy" aria-label="Copy" on:click=move |_| copy_text(t.clone(), c)>{icons::copy()}</button>
                        <button class="icon-btn small speak-btn" class:on=move || c.speaking.get().as_deref() == Some(id2.as_str())
                            title="Read aloud" aria-label="Read aloud" on:click=move |_| speech::speak(c, id.clone(), &t2)>{icons::speaker()}</button>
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
                {(is_user && last_user && !m.id.starts_with("local-")).then(|| {
                    let mid = m.id.clone();
                    let t = m.text.clone();
                    view! {
                        <button class="icon-btn small edit-btn" title="Edit" aria-label="Edit" disabled=move || c.busy()
                            on:click=move |_| { draft.set(t.clone()); c.editing.set(Some(mid.clone())); }>{icons::pencil()}</button>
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

    // Keep the newest text in view while it streams, unless the user scrolled up.
    Effect::new(move |_| {
        let _n = c.messages.with(|m| m.len());
        let _t = c.live.with(|l| l.as_ref().map(|l| l.text.len() + l.thinking.len()));
        if let Some(el) = scroller.get_untracked() {
            let near = el.scroll_height() - el.scroll_top() - el.client_height() < 160;
            if near || c.live.with_untracked(|l| l.as_ref().map(|l| l.text.is_empty()).unwrap_or(true)) {
                el.set_scroll_top(el.scroll_height());
            }
        }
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

    let live_view = move || {
        c.live.get().filter(|l| Some(&l.conversation_id) == c.current.get().as_ref() || l.conversation_id.is_empty()).map(|l| {
            let html = markdown::render(&l.text);
            view! {
                <div class="msg model live">
                    {(!l.thinking.is_empty()).then(|| view! {
                        <details class="thinking" open=l.text.is_empty()><summary>"Thinking…"</summary><div class="thinking-text">{l.thinking.clone()}</div></details>
                    })}
                    {l.notice.clone().map(|n| view! { <div class="msg-notice">{n}</div> })}
                    {if l.text.is_empty() && l.thinking.is_empty() {
                        view! {
                            <div class="typing-row">
                                <div class="typing" aria-label="Writing"><span></span><span></span><span></span></div>
                                {l.status.clone().map(|s| view! { <span class="status-text">{s}</span> })}
                            </div>
                        }.into_any()
                    } else {
                        view! { <div class="md" inner_html=html></div> }.into_any()
                    }}
                    {sources_view(l.sources.clone())}
                    {l.error.clone().map(|e| view! { <div class="msg-error" role="alert">{e}</div> })}
                </div>
            }
        })
    };

    view! {
        <div class="chat" node_ref=scroller on:click=on_click>
            <div class="chat-inner">
                <Show when=move || c.messages.with(|m| m.is_empty()) && !c.busy()>
                    <Welcome />
                </Show>
                {move || {
                    let hidden = c.replacing.get();
                    let ms: Vec<Message> = c.messages.get().into_iter().filter(|m| Some(&m.id) != hidden.as_ref()).collect();
                    let n = ms.len();
                    let last_user = ms.iter().rposition(|m| m.role == Role::User);
                    ms.into_iter().enumerate().map(|(i, m)| {
                        let last = i + 1 == n && m.role == Role::Model;
                        let lu = Some(i) == last_user;
                        view! { <Bubble m=m last=last last_user=lu /> }
                    }).collect_view()
                }}
                {live_view}
            </div>
        </div>
    }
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
                <p class="welcome-sub">"Pick how talkdude thinks. Free options: run an AI on this device (no key, works offline), or add Gemini, Groq or OpenRouter (free tiers)."</p>
                <div class="welcome-actions">
                    <button class="btn-primary" on:click=move |_| c.open_settings(SettingsTab::Device)>{icons::chip()}<span>"AI on this device"</span></button>
                    <button class="btn" on:click=move |_| c.open_settings(SettingsTab::Providers)>{icons::key()}<span>"Add AI provider"</span></button>
                </div>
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
            c.dictation.set(1);
            spawn_local(async move {
                if let Err(e) = mic::start(|_| {}).await {
                    c.dictation.set(0);
                    c.notify(e);
                }
            });
        }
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

    let resize = move || {
        if let Some(el) = area.get_untracked() {
            let style = el.unchecked_ref::<web_sys::HtmlElement>().style();
            let _ = style.set_property("height", "auto");
            let h = el.scroll_height().min(220);
            let _ = style.set_property("height", &format!("{h}px"));
        }
    };
    let submit = move || {
        let t = text.get_untracked();
        if (t.trim().is_empty() && c.attachments.with_untracked(|a| a.is_empty())) || c.busy() {
            return;
        }
        c.send(t);
        if c.busy() {
            text.set(String::new());
            if let Some(el) = area.get_untracked() {
                el.set_value("");
            }
            resize();
        }
    };
    let can_send = move || !text.with(|t| t.trim().is_empty()) || c.attachments.with(|a| !a.is_empty());

    view! {
        <div class="composer-wrap">
            <Show when=move || c.attachments.with(|a| !a.is_empty())>
                <div class="attach-row">
                    {move || c.attachments.get().into_iter().enumerate().map(|(i, a)| {
                        let remove = move |_| c.attachments.update(|v| { if i < v.len() { v.remove(i); } });
                        match a {
                            Attachment::Reading(_) => view! { <span class="file-chip reading">{icons::doc()}"Reading…"</span> }.into_any(),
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
                <input type="file" multiple class="hidden-input" node_ref=picker
                    accept="image/*,.pdf,.docx,.txt,.md,.csv,.json,.xml,.html,.htm,.log,.yaml,.yml,.toml,.ini,.rs,.py,.js,.ts,.tsx,.jsx,.java,.kt,.c,.cpp,.h,.cs,.go,.php,.rb,.swift,.sql,.sh"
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
                    placeholder="Message talkdude"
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
                    when=move || c.busy()
                    fallback=move || view! {
                        <button class="send-btn" aria-label="Send" title="Send" disabled=move || !can_send() on:click=move |_| submit()>{icons::send()}</button>
                    }
                >
                    <button class="send-btn stop" aria-label="Stop" title="Stop" on:click=move |_| c.stop()>{icons::stop()}</button>
                </Show>
            </div>
            <div class="composer-tools">
                <button class="toggle" class:on=move || c.settings.with(|s| s.web) aria-pressed=move || c.settings.with(|s| s.web).to_string()
                    title="Search the web before answering"
                    on:click=move |_| { c.settings.update(|s| s.web = !s.web); c.save_settings(); }>{icons::globe()}<span>"Web"</span></button>
                <Show when=move || c.model_thinks()>
                    <button class="toggle" class:on=move || c.settings.with(|s| s.think) aria-pressed=move || c.settings.with(|s| s.think).to_string()
                        title="Think before answering (slower, better)"
                        on:click=move |_| { c.settings.update(|s| s.think = !s.think); c.save_settings(); }>{icons::bulb()}<span>"Think"</span></button>
                </Show>
                <span class="composer-note">"AI can be wrong. Check important answers."</span>
            </div>
        </div>
    }
}
