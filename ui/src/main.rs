//! talkdude 2: the screen, written in Rust (Leptos) and compiled to WebAssembly.

mod bridge;
mod icons;
mod settings;
mod state;

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;

use talkdude_core::{markdown, Message, Role};

use state::{ctx, Ctx};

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
    window()
        .match_media("(pointer: coarse)")
        .ok()
        .flatten()
        .map(|m| m.matches())
        .unwrap_or(false)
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
                <Chat />
                <Composer />
            </main>
            <Show when=move || c.settings_open.get()>
                <settings::SettingsDialog />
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
    view! {
        <aside class="sidebar">
            <div class="side-top">
                <Brand />
                <button class="btn-new" on:click=move |_| c.new_chat()>{icons::plus()}<span>"New chat"</span></button>
            </div>
            <nav class="conv-list" aria-label="Chats">
                <For each=move || c.conversations.get() key=|cv| (cv.id.clone(), cv.title.clone()) let(cv)>
                    {
                        let id = cv.id.clone();
                        let id_open = id.clone();
                        let id_active = id.clone();
                        let id_confirm = id.clone();
                        let id_ask = id.clone();
                        let id_del = id.clone();
                        view! {
                            <div class="conv" class:active=move || c.current.get().as_deref() == Some(id_active.as_str())>
                                <button class="conv-title" title=cv.title.clone() on:click=move |_| c.open(id_open.clone())>
                                    {cv.title.clone()}
                                </button>
                                <Show
                                    when=move || confirm.get().as_deref() == Some(id_confirm.as_str())
                                    fallback=move || {
                                        let id_ask = id_ask.clone();
                                        view! {
                                            <button class="icon-btn small" title="Delete chat" aria-label="Delete chat"
                                                on:click=move |_| confirm.set(Some(id_ask.clone()))>{icons::trash()}</button>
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
            </nav>
            <button class="side-settings" on:click=move |_| { c.settings_open.set(true); c.sidebar_open.set(false); }>
                {icons::gear()}<span>"Settings"</span>
            </button>
        </aside>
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
                    c.settings_open.set(true);
                } else {
                    c.set_model(v);
                }
            }>
            {move || {
                let sel = c.settings.with(|s| s.selected_model.clone());
                let choices = c.model_choices();
                let mut groups: Vec<(String, Vec<(String, String)>)> = Vec::new();
                for (id, label, prov) in choices {
                    match groups.iter_mut().find(|g| g.0 == prov) {
                        Some(g) => g.1.push((id, label)),
                        None => groups.push((prov, vec![(id, label)])),
                    }
                }
                let empty = groups.is_empty();
                view! {
                    {empty.then(|| view! { <option value="" selected=true>"No model yet"</option> })}
                    {groups.into_iter().map(|(prov, items)| {
                        let sel = sel.clone();
                        view! {
                            <optgroup label=prov>
                                {items.into_iter().map(|(id, label)| {
                                    let s = id == sel;
                                    view! { <option value=id selected=s>{label}</option> }
                                }).collect_view()}
                            </optgroup>
                        }
                    }).collect_view()}
                    <option value="__add">"+ Add provider…"</option>
                }
            }}
        </select>
    }
}

#[component]
fn Header() -> impl IntoView {
    let c = ctx();
    view! {
        <header class="topbar">
            <button class="icon-btn menu-btn" aria-label="Chats" on:click=move |_| c.sidebar_open.update(|o| *o = !*o)>
                {icons::menu()}
            </button>
            <ModelPicker />
        </header>
    }
}

fn copy_text(text: String, c: Ctx) {
    let clip = window().navigator().clipboard();
    spawn_local(async move {
        let ok = wasm_bindgen_futures::JsFuture::from(clip.write_text(&text)).await.is_ok();
        c.notify(if ok { "Copied" } else { "Could not copy" });
    });
}

#[component]
fn Bubble(m: Message, last: bool) -> impl IntoView {
    let c = ctx();
    let is_user = m.role == Role::User;
    let html = if is_user { String::new() } else { markdown::render(&m.text) };
    let text = m.text.clone();
    let thinking = m.thinking.clone();
    view! {
        <div class="msg" class:user=is_user class:model=!is_user>
            {(!thinking.is_empty()).then(|| view! {
                <details class="thinking"><summary>"Thinking"</summary><div class="thinking-text">{thinking.clone()}</div></details>
            })}
            {if is_user {
                view! { <div class="bubble">{m.text.clone()}</div> }.into_any()
            } else {
                view! { <div class="md" inner_html=html></div> }.into_any()
            }}
            {m.error.clone().map(|e| view! { <div class="msg-error" role="alert">{e}</div> })}
            {(!is_user).then(|| {
                let text = text.clone();
                view! {
                    <div class="msg-actions">
                        {(!text.is_empty()).then(|| {
                            let t = text.clone();
                            view! { <button class="icon-btn small" title="Copy" aria-label="Copy" on:click=move |_| copy_text(t.clone(), c)>{icons::copy()}</button> }
                        })}
                        {last.then(|| view! {
                            <button class="icon-btn small regen-btn" title="Write again" aria-label="Write again"
                                disabled=move || c.busy() on:click=move |_| c.regenerate()>{icons::redo()}</button>
                        })}
                    </div>
                }
            })}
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

    // Links in answers open in the browser, never inside the app.
    let on_click = move |ev: leptos::ev::MouseEvent| {
        let Some(t) = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) else { return };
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
                        view! { <div class="typing" aria-label="Writing"><span></span><span></span><span></span></div> }.into_any()
                    } else {
                        view! { <div class="md" inner_html=html></div> }.into_any()
                    }}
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
                    let ms = c.messages.get();
                    let n = ms.len();
                    ms.into_iter().enumerate().map(|(i, m)| {
                        let last = i + 1 == n && m.role == Role::Model;
                        view! { <Bubble m=m last=last /> }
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
    view! {
        <div class="welcome">
            <div class="welcome-title">"talkdude"<span class="dot"></span></div>
            <Show
                when=move || c.loaded.get() && c.providers.with(|p| p.iter().all(|p| p.models.is_empty()))
                fallback=|| view! { <p class="welcome-sub">"What's up, dude? Ask me anything."</p> }
            >
                <p class="welcome-sub">"Add an AI provider to start. Gemini, Groq and OpenRouter have free tiers; Ollama runs on your own computer."</p>
                <button class="btn-primary" on:click=move |_| c.settings_open.set(true)>{icons::key()}<span>"Add AI provider"</span></button>
            </Show>
        </div>
    }
}

#[component]
fn Composer() -> impl IntoView {
    let c = ctx();
    let text = RwSignal::new(String::new());
    let area: NodeRef<html::Textarea> = NodeRef::new();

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
        if t.trim().is_empty() || c.busy() {
            return;
        }
        c.send(t);
        text.set(String::new());
        if let Some(el) = area.get_untracked() {
            el.set_value("");
        }
        resize();
    };

    view! {
        <div class="composer-wrap">
            <div class="composer">
                <textarea
                    node_ref=area
                    rows="1"
                    placeholder="Message talkdude"
                    aria-label="Message"
                    prop:value=move || text.get()
                    on:input=move |ev| { text.set(event_target_value(&ev)); resize(); }
                    on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                        if ev.key() == "Enter" && !ev.shift_key() && !ev.is_composing() && !coarse_pointer() {
                            ev.prevent_default();
                            submit();
                        }
                    }
                ></textarea>
                <Show
                    when=move || c.busy()
                    fallback=move || view! {
                        <button class="send-btn" aria-label="Send" title="Send"
                            disabled=move || text.with(|t| t.trim().is_empty())
                            on:click=move |_| submit()>{icons::send()}</button>
                    }
                >
                    <button class="send-btn stop" aria-label="Stop" title="Stop" on:click=move |_| c.stop()>{icons::stop()}</button>
                </Show>
            </div>
            <div class="composer-note">"AI can be wrong. Check important answers."</div>
        </div>
    }
}
