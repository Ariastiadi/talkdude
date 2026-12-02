//! Settings: AI providers (with keys), persona, appearance.

use leptos::prelude::*;
use leptos::task::spawn_local;

use talkdude_core::presets::{preset, PRESETS};
use talkdude_core::{Provider, ProviderKind};

use crate::bridge;
use crate::icons;
use crate::state::ctx;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Providers,
    Persona,
    Appearance,
}

/// The provider being added or edited.
#[derive(Clone, Default, PartialEq)]
struct Draft {
    id: String,
    preset: String,
    kind: Option<ProviderKind>,
    name: String,
    base_url: String,
    key: String,
    has_key: bool,
    models: String,
    key_url: String,
    needs_key: bool,
}

impl Draft {
    fn from_preset(key: &str) -> Draft {
        let p = preset(key).unwrap_or(&PRESETS[0]);
        Draft {
            id: String::new(),
            preset: p.key.into(),
            kind: Some(p.kind),
            name: p.name.into(),
            base_url: p.base_url.into(),
            key: String::new(),
            has_key: false,
            models: p.models.join("\n"),
            key_url: p.key_url.into(),
            needs_key: p.needs_key,
        }
    }

    fn from_provider(p: &Provider) -> Draft {
        Draft {
            id: p.id.clone(),
            preset: String::new(),
            kind: Some(p.kind),
            name: p.name.clone(),
            base_url: p.base_url.clone(),
            key: String::new(),
            has_key: p.has_key,
            models: p.models.join("\n"),
            key_url: PRESETS
                .iter()
                .find(|x| x.base_url == p.base_url)
                .map(|x| x.key_url.to_string())
                .unwrap_or_default(),
            needs_key: !p.base_url.starts_with("http://"),
        }
    }

    fn to_provider(&self) -> Provider {
        Provider {
            id: self.id.clone(),
            kind: self.kind.unwrap_or(ProviderKind::Openai),
            name: self.name.clone(),
            base_url: self.base_url.clone(),
            models: self.models.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect(),
            has_key: false,
        }
    }
}

fn kind_label(k: ProviderKind) -> &'static str {
    match k {
        ProviderKind::Gemini => "Gemini",
        ProviderKind::Openai => "OpenAI-compatible",
        ProviderKind::Anthropic => "Anthropic",
    }
}

#[component]
pub fn SettingsDialog() -> impl IntoView {
    let c = ctx();
    let tab = RwSignal::new(Tab::Providers);
    let close = move || c.settings_open.set(false);
    let tab_btn = move |t: Tab, label: &'static str| {
        view! {
            <button class="tab" class:active=move || tab.get() == t role="tab" aria-selected=move || (tab.get() == t).to_string()
                on:click=move |_| tab.set(t)>{label}</button>
        }
    };
    view! {
        <div class="dialog-scrim" on:click=move |_| close()>
            <div class="dialog" role="dialog" aria-modal="true" aria-label="Settings" on:click=|ev| ev.stop_propagation()>
                <div class="dialog-head">
                    <h2>"Settings"</h2>
                    <button class="icon-btn" aria-label="Close" on:click=move |_| close()>{icons::close()}</button>
                </div>
                <div class="tabs" role="tablist">
                    {tab_btn(Tab::Providers, "AI providers")}
                    {tab_btn(Tab::Persona, "Persona")}
                    {tab_btn(Tab::Appearance, "Appearance")}
                </div>
                <div class="dialog-body">
                    {move || match tab.get() {
                        Tab::Providers => view! { <Providers /> }.into_any(),
                        Tab::Persona => view! { <Persona /> }.into_any(),
                        Tab::Appearance => view! { <Appearance /> }.into_any(),
                    }}
                </div>
            </div>
        </div>
    }
}

#[component]
fn Providers() -> impl IntoView {
    let c = ctx();
    let draft = RwSignal::new(None::<Draft>);
    let busy = RwSignal::new(false);
    let status = RwSignal::new(None::<(bool, String)>);
    let new_preset = RwSignal::new(PRESETS[0].key.to_string());

    let save = move |then_fetch: bool| {
        let Some(d) = draft.get_untracked() else { return };
        let key = if d.key.trim().is_empty() { None } else { Some(d.key.trim().to_string()) };
        busy.set(true);
        status.set(None);
        spawn_local(async move {
            match bridge::provider_save(&d.to_provider(), key).await {
                Ok(p) => {
                    let id = p.id.clone();
                    draft.update(|x| {
                        if let Some(x) = x {
                            x.id = p.id.clone();
                            x.has_key = p.has_key;
                            x.key.clear();
                            x.models = p.models.join("\n");
                        }
                    });
                    c.reload_providers();
                    if then_fetch {
                        let free_only = d.preset == "openrouter-free" || d.name.to_lowercase().contains("free models");
                        match bridge::provider_models(&id, free_only).await {
                            Ok(list) if list.is_empty() => status.set(Some((true, "Connected, but the list of models was empty.".into()))),
                            Ok(list) => {
                                let n = list.len();
                                let keep_existing = draft.with_untracked(|x| x.as_ref().map(|x| x.models.trim().to_string()).unwrap_or_default());
                                // Keep the user's picks; add the list only when they had none.
                                if keep_existing.is_empty() {
                                    let picked: Vec<String> = list.into_iter().take(30).collect();
                                    draft.update(|x| if let Some(x) = x { x.models = picked.join("\n") });
                                    if let Some(d2) = draft.get_untracked() {
                                        let _ = bridge::provider_save(&d2.to_provider(), None).await;
                                        c.reload_providers();
                                    }
                                    status.set(Some((true, format!("Connected. Added {} of {n} models.", n.min(30)))));
                                } else {
                                    status.set(Some((true, format!("Connected. {n} models available: {}", list.iter().take(12).cloned().collect::<Vec<_>>().join(", ")))));
                                }
                            }
                            Err(e) => status.set(Some((false, e))),
                        }
                    } else {
                        status.set(Some((true, "Saved.".into())));
                    }
                }
                Err(e) => status.set(Some((false, e))),
            }
            busy.set(false);
        });
    };

    let remove = move || {
        let Some(d) = draft.get_untracked() else { return };
        if d.id.is_empty() {
            draft.set(None);
            return;
        }
        spawn_local(async move {
            match bridge::provider_delete(&d.id).await {
                Ok(()) => {
                    draft.set(None);
                    c.reload_providers();
                }
                Err(e) => status.set(Some((false, e))),
            }
        });
    };

    let field = move |f: fn(&mut Draft, String)| {
        move |ev: leptos::ev::Event| {
            let v = event_target_value(&ev);
            draft.update(|d| if let Some(d) = d { f(d, v) });
        }
    };

    view! {
        <Show
            when=move || draft.get().is_some()
            fallback=move || view! {
                <div class="prov-list">
                    <For each=move || c.providers.get() key=|p| (p.id.clone(), p.name.clone(), p.models.len(), p.has_key) let(p)>
                        {
                            let p2 = p.clone();
                            view! {
                                <button class="prov-row" on:click=move |_| { status.set(None); draft.set(Some(Draft::from_provider(&p2))); }>
                                    <div class="prov-name">{p.name.clone()}</div>
                                    <div class="prov-meta">
                                        {kind_label(p.kind)} " · " {format!("{} models", p.models.len())} " · "
                                        {if p.has_key { "key saved" } else if p.base_url.starts_with("http://") { "no key needed" } else { "no key" }}
                                    </div>
                                </button>
                            }
                        }
                    </For>
                    <Show when=move || c.providers.with(|p| p.is_empty())>
                        <p class="hint">"No providers yet. Pick one below — the free ones are listed first."</p>
                    </Show>
                </div>
                <div class="add-row">
                    <select aria-label="Provider type" on:change=move |ev| new_preset.set(event_target_value(&ev))>
                        {PRESETS.iter().map(|p| view! { <option value=p.key selected=move || new_preset.get() == p.key>{p.name}</option> }).collect_view()}
                    </select>
                    <button class="btn-primary" on:click=move |_| { status.set(None); draft.set(Some(Draft::from_preset(&new_preset.get_untracked()))); }>
                        {icons::plus()}<span>"Add"</span>
                    </button>
                </div>
                <p class="hint">"Keys are kept by the app itself (Windows Credential Manager / macOS Keychain / the app's private storage) and are never shown again."</p>
            }
        >
            {move || draft.get().map(|d| {
                let key_url = d.key_url.clone();
                let has_key = d.has_key;
                let needs_key = d.needs_key;
                view! {
                    <div class="form">
                        <label>"Name"<input type="text" prop:value=d.name.clone() on:input=field(|d, v| d.name = v) /></label>
                        <label>"Base URL"<input type="url" inputmode="url" spellcheck="false" prop:value=d.base_url.clone()
                            on:input=field(|d, v| { d.needs_key = !v.trim().starts_with("http://"); d.base_url = v }) /></label>
                        <label>
                            {if needs_key { "API key" } else { "API key (optional)" }}
                            <input type="password" autocomplete="off" spellcheck="false"
                                placeholder=if has_key { "Saved — leave empty to keep it" } else { "Paste your key" }
                                prop:value=d.key.clone() on:input=field(|d, v| d.key = v) />
                        </label>
                        {(!key_url.is_empty()).then(|| {
                            let u = key_url.clone();
                            view! { <button class="link-btn" on:click=move |_| { let u = u.clone(); spawn_local(async move { bridge::open_url(&u).await }); }>"Get a key"</button> }
                        })}
                        <label>"Models (one per line)"<textarea rows="5" spellcheck="false" prop:value=d.models.clone() on:input=field(|d, v| d.models = v)></textarea></label>
                        {move || status.get().map(|(ok, msg)| view! { <div class=if ok { "status ok" } else { "status bad" } role="status">{msg}</div> })}
                        <div class="form-actions">
                            <button class="btn-primary" disabled=move || busy.get() on:click=move |_| save(false)>"Save"</button>
                            <button class="btn" disabled=move || busy.get() on:click=move |_| save(true)>"Test & get models"</button>
                            <button class="btn" on:click=move |_| { status.set(None); draft.set(None); }>"Back"</button>
                            {(has_key && !d.id.is_empty()).then(|| view! {
                                <button class="btn" disabled=move || busy.get() on:click=move |_| {
                                    draft.update(|x| if let Some(x) = x { x.key.clear() });
                                    let Some(d) = draft.get_untracked() else { return };
                                    spawn_local(async move {
                                        match bridge::provider_save(&d.to_provider(), Some(String::new())).await {
                                            Ok(_) => { draft.update(|x| if let Some(x) = x { x.has_key = false }); status.set(Some((true, "Key removed.".into()))); c.reload_providers(); }
                                            Err(e) => status.set(Some((false, e))),
                                        }
                                    });
                                }>"Remove key"</button>
                            })}
                            <button class="btn danger" on:click=move |_| remove()>{icons::trash()}<span>"Delete"</span></button>
                        </div>
                    </div>
                }
            })}
        </Show>
    }
}

#[component]
fn Persona() -> impl IntoView {
    let c = ctx();
    let text = RwSignal::new(c.settings.with_untracked(|s| s.system_prompt.clone()));
    let saved = RwSignal::new(false);
    view! {
        <div class="form">
            <label>"How should talkdude answer? (system prompt)"
                <textarea rows="8" placeholder="e.g. Answer in Indonesian, short and friendly."
                    prop:value=move || text.get()
                    on:input=move |ev| { text.set(event_target_value(&ev)); saved.set(false); }></textarea>
            </label>
            <div class="form-actions">
                <button class="btn-primary" on:click=move |_| {
                    c.settings.update(|s| s.system_prompt = text.get_untracked());
                    c.save_settings();
                    saved.set(true);
                }>"Save"</button>
                <Show when=move || saved.get()><span class="status ok">"Saved."</span></Show>
            </div>
        </div>
    }
}

#[component]
fn Appearance() -> impl IntoView {
    let c = ctx();
    let opt = move |v: &'static str, label: &'static str| {
        view! {
            <label class="radio">
                <input type="radio" name="theme" value=v prop:checked=move || c.settings.with(|s| s.theme == v)
                    on:change=move |_| { c.settings.update(|s| s.theme = v.to_string()); c.save_settings(); } />
                {label}
            </label>
        }
    };
    view! {
        <div class="form">
            <div class="radio-group" role="radiogroup" aria-label="Theme">
                {opt("system", "Follow the system")}
                {opt("dark", "Dark")}
                {opt("light", "Light")}
            </div>
        </div>
    }
}
