//! Settings: AI providers (with keys), persona, appearance.

use leptos::prelude::*;
use leptos::task::spawn_local;

use talkdude_core::presets::{preset, PRESETS};
use talkdude_core::{Provider, ProviderKind};

use crate::bridge;
use crate::icons;
use crate::state::{ctx, SettingsTab};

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
    let tab = c.settings_tab;
    let close = move || c.settings_open.set(false);
    let tab_btn = move |t: SettingsTab, label: &'static str| {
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
                    <button class="icon-btn" aria-label="Close" data-close="" on:click=move |_| close()>{icons::close()}</button>
                </div>
                <div class="tabs" role="tablist">
                    {tab_btn(SettingsTab::Providers, "AI providers")}
                    {tab_btn(SettingsTab::Device, "On-device AI")}
                    {tab_btn(SettingsTab::Persona, "You & style")}
                    {tab_btn(SettingsTab::Memory, "Memory")}
                    {tab_btn(SettingsTab::Voice, "Voice")}
                    {tab_btn(SettingsTab::Appearance, "Appearance")}
                    {tab_btn(SettingsTab::Data, "Data")}
                </div>
                <div class="dialog-body">
                    {move || match tab.get() {
                        SettingsTab::Providers => view! { <Providers /> }.into_any(),
                        SettingsTab::Device => view! { <Device /> }.into_any(),
                        SettingsTab::Persona => view! { <PersonaTab /> }.into_any(),
                        SettingsTab::Memory => view! { <Memory /> }.into_any(),
                        SettingsTab::Voice => view! { <Voice /> }.into_any(),
                        SettingsTab::Appearance => view! { <Appearance /> }.into_any(),
                        SettingsTab::Data => view! { <Data /> }.into_any(),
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
                                        {kind_label(p.kind)} " · " {crate::state::count(p.models.len(), "model", "models")} " · "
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
                <p class="hint">{if cfg!(feature = "web") {
                    "Keys are kept by talkdude's own engine in this browser's private storage, only sent to the provider, and never shown again."
                } else {
                    "Keys are kept by the app itself (Windows Credential Manager / macOS Keychain / the app's private storage) and are never shown again."
                }}</p>
                <h3 class="sub-title">"Answers"</h3>
                <div class="form">
                    <label class="radio">
                        <input type="checkbox" prop:checked=move || c.settings.with(|s| s.fallback)
                            on:change=move |ev| { let on = event_target_checked(&ev); c.settings.update(|s| s.fallback = on); c.save_settings(); } />
                        "Keep going when a model hits its limit (another of your models answers)"
                    </label>
                    <label class="radio">
                        <input type="checkbox" prop:checked=move || !c.settings.with(|s| s.safety_off)
                            on:change=move |ev| { let on = event_target_checked(&ev); c.settings.update(|s| s.safety_off = !on); c.save_settings(); } />
                        "Gemini content filter"
                    </label>
                    <p class="hint">{move || if c.settings.with(|s| s.safety_off) {
                        "Off: Gemini's safety categories are set to BLOCK_NONE (18+). Google's own policies still apply."
                    } else {
                        "On: Gemini blocks answers it considers harmful (Google's default)."
                    }}</p>
                </div>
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
                            <button class="btn" data-close="" on:click=move |_| { status.set(None); draft.set(None); }>"Back"</button>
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
                            {
                                let ask = RwSignal::new(false);
                                view! {
                                    <Show when=move || ask.get() fallback=move || view! { <button class="btn danger" on:click=move |_| ask.set(true)>{icons::trash()}<span>"Delete"</span></button> }>
                                        <button class="btn danger" on:click=move |_| { ask.set(false); remove(); }>"Yes, delete"</button>
                                        <button class="btn" on:click=move |_| ask.set(false)>"Cancel"</button>
                                    </Show>
                                }
                            }
                        </div>
                    </div>
                }
            })}
        </Show>
    }
}

pub fn gb(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else {
        format!("{} MB", bytes / 1_000_000)
    }
}

#[component]
fn Device() -> impl IntoView {
    let c = ctx();
    let confirm = RwSignal::new(None::<String>);
    view! {
        <p class="hint">"These models run on this device: no key, no limits, works offline. Bigger models answer better but need more memory and are slower."</p>
        <div class="prov-list">
            <For each=move || c.device.get() key=|m| (m.key.clone(), m.downloaded, m.vision_downloaded) let(m)>
                {
                    let (file, url, size) = (m.file.clone(), m.url.clone(), m.size);
                    let file_p = file.clone();
                    let file_c = file.clone();
                    let file_d = file.clone();
                    let vfile = m.vision_file.clone();
                    let vurl = m.vision_url.clone();
                    let vsize = m.vision_size;
                    let key = m.key.clone();
                    let key2 = m.key.clone();
                    let progress = Signal::derive(move || c.downloads.with(|d| d.get(&file_p).copied()));
                    let vprog = {
                        let vf = vfile.clone().unwrap_or_default();
                        Signal::derive(move || c.downloads.with(|d| d.get(&vf).copied()))
                    };
                    let vfile_del = vfile.clone();
                    view! {
                        <div class="dev-row">
                            <div class="prov-name">{m.name.clone()}<span class="dev-size">{gb(m.size)}</span></div>
                            <div class="prov-meta">{m.note.clone()}</div>
                            {move || progress.get().map(|p| view! {
                                <div class="bar" role="progressbar" aria-valuenow=(p * 100.0).round().to_string()><div class="bar-fill" style=format!("width:{:.1}%", p * 100.0)></div></div>
                            })}
                            <div class="form-actions">
                                {if m.downloaded {
                                    let k = key.clone();
                                    view! {
                                        <button class="btn-primary" on:click=move |_| { c.set_model(format!("device::{k}")); c.settings_open.set(false); }>"Use"</button>
                                        <Show when={let k2 = key2.clone(); move || confirm.get().as_deref() == Some(k2.as_str())}
                                            fallback={let k3 = key2.clone(); move || { let k3 = k3.clone(); view! { <button class="btn" on:click=move |_| confirm.set(Some(k3.clone()))>{icons::trash()}<span>"Remove"</span></button> } }}>
                                            {
                                                let f = file_d.clone();
                                                let vf = vfile_del.clone();
                                                view! {
                                                    <button class="btn danger" on:click=move |_| {
                                                        let f = f.clone();
                                                        let vf = vf.clone();
                                                        confirm.set(None);
                                                        spawn_local(async move {
                                                            if let Err(e) = bridge::device_delete(&f).await { c.notify(e); }
                                                            if let Some(v) = vf { let _ = bridge::device_delete(&v).await; }
                                                            c.reload_providers();
                                                        });
                                                    }>"Remove it"</button>
                                                }
                                            }
                                        </Show>
                                    }.into_any()
                                } else {
                                    let (f, u) = (file.clone(), url.clone());
                                    let fc = file_c.clone();
                                    view! {
                                        <Show when=move || progress.get().is_none()
                                            fallback=move || { let fc = fc.clone(); view! { <button class="btn" on:click=move |_| { let fc = fc.clone(); spawn_local(async move { let _ = bridge::device_cancel(&fc).await; }); }>"Cancel"</button> } }>
                                            {
                                                let (f, u) = (f.clone(), u.clone());
                                                view! { <button class="btn-primary" on:click=move |_| c.download(f.clone(), u.clone(), size)>{icons::download()}<span>{format!("Download ({})", gb(size))}</span></button> }
                                            }
                                        </Show>
                                    }.into_any()
                                }}
                                {(m.downloaded && vfile.is_some() && !m.vision_downloaded).then(|| {
                                    let f = vfile.clone().unwrap_or_default();
                                    let u = vurl.clone().unwrap_or_default();
                                    view! {
                                        <Show when=move || vprog.get().is_none()>
                                            {
                                                let (f, u) = (f.clone(), u.clone());
                                                view! { <button class="btn" on:click=move |_| c.download(f.clone(), u.clone(), vsize)>{format!("Add picture support ({})", gb(vsize))}</button> }
                                            }
                                        </Show>
                                    }
                                })}
                                {m.vision_downloaded.then(|| {
                                    let vf = vfile.clone().unwrap_or_default();
                                    view! {
                                        <span class="status ok">"Can see pictures"</span>
                                        <button class="btn" title="Delete the picture support file (the model stays)" on:click=move |_| {
                                            let vf = vf.clone();
                                            spawn_local(async move {
                                                if let Err(e) = bridge::device_delete(&vf).await { c.notify(e); }
                                                c.reload_providers();
                                            });
                                        }>"Remove picture support"</button>
                                    }
                                })}
                            </div>
                            {move || vprog.get().map(|p| view! {
                                <div class="bar"><div class="bar-fill" style=format!("width:{:.1}%", p * 100.0)></div></div>
                            })}
                        </div>
                    }
                }
            </For>
        </div>
        <p class="hint">{if cfg!(feature = "web") {
            "Downloads come from Hugging Face and can continue after a break. In the Edge version the AI runs inside the browser, so it is slower than in the app: Qwen 2.5 0.5B is a good start."
        } else {
            "Downloads come from Hugging Face and can continue after a break. On phones, Qwen 2.5 1.5B or Qwen 3.5 0.8B is a good start."
        }}</p>
    }
}

#[component]
fn PersonaTab() -> impl IntoView {
    let c = ctx();
    let p0 = c.persona.get_untracked();
    let name = RwSignal::new(p0.name.clone());
    let about = RwSignal::new(p0.description.clone());
    let system = RwSignal::new(c.settings.with_untracked(|s| s.system_prompt.clone()));
    let saved = RwSignal::new(false);
    view! {
        <div class="form">
            <label>"Your name (characters use it)"
                <input type="text" prop:value=move || name.get() on:input=move |ev| { name.set(event_target_value(&ev)); saved.set(false); } /></label>
            <label>"About you (optional)"
                <textarea rows="3" placeholder="e.g. I live in Jakarta and work in finance." prop:value=move || about.get()
                    on:input=move |ev| { about.set(event_target_value(&ev)); saved.set(false); }></textarea></label>
            <label>"How should talkdude answer? (leave empty for talkdude's own style)"
                <textarea rows="6" placeholder="e.g. Answer in Indonesian, short and friendly." prop:value=move || system.get()
                    on:input=move |ev| { system.set(event_target_value(&ev)); saved.set(false); }></textarea></label>
            <div class="form-actions">
                <button class="btn-primary" on:click=move |_| {
                    let p = talkdude_core::characters::Persona { name: name.get_untracked(), description: about.get_untracked() };
                    c.persona.set(p.clone());
                    c.settings.update(|s| s.system_prompt = system.get_untracked());
                    c.save_settings();
                    spawn_local(async move {
                        match bridge::persona_save(&p).await {
                            Ok(()) => saved.set(true),
                            Err(e) => c.notify(e),
                        }
                    });
                }>"Save"</button>
                <Show when=move || saved.get()><span class="status ok">"Saved."</span></Show>
            </div>
            <Instructions />
        </div>
    }
}

/// The user's own instructions, each switched on or off (also in the Tools menu).
#[component]
fn Instructions() -> impl IntoView {
    let c = ctx();
    let new_text = RwSignal::new(String::new());
    let add = move || {
        let t = new_text.get_untracked().trim().to_string();
        if t.is_empty() {
            return;
        }
        let id = format!("i{}", js_sys::Date::now() as u64);
        c.settings.update(|s| s.instructions.push(bridge::Instruction { id, text: t, on: true }));
        c.save_settings();
        new_text.set(String::new());
    };
    view! {
        <h3 class="sub-title">"Your instructions"</h3>
        <p class="hint">"Short rules talkdude follows in normal chats when they are switched on, like \"Always answer in Indonesian\" or \"Explain like I'm new to this\". Switch them on or off here or in Tools under the message box."</p>
        <div class="ins-list">
            {move || c.settings.with(|s| s.instructions.clone()).into_iter().map(|ins| {
                let (id1, id2) = (ins.id.clone(), ins.id.clone());
                view! {
                    <div class="ins-item">
                        <input type="checkbox" aria-label="Use this instruction" prop:checked=ins.on on:change=move |_| {
                            let id = id1.clone();
                            c.settings.update(|s| { if let Some(i) = s.instructions.iter_mut().find(|i| i.id == id) { i.on = !i.on; } });
                            c.save_settings();
                        } />
                        <span class="ins-text">{ins.text.clone()}</span>
                        <button class="icon-btn small" title="Delete" aria-label="Delete instruction" on:click=move |_| {
                            let id = id2.clone();
                            c.settings.update(|s| s.instructions.retain(|i| i.id != id));
                            c.save_settings();
                        }>{icons::trash()}</button>
                    </div>
                }
            }).collect_view()}
        </div>
        <div class="add-row">
            <input type="text" placeholder="Add an instruction" maxlength="2000" prop:value=move || new_text.get()
                on:input=move |ev| new_text.set(event_target_value(&ev))
                on:keydown=move |ev: leptos::ev::KeyboardEvent| { if ev.key() == "Enter" { add(); } } />
            <button class="btn-primary" on:click=move |_| add()>{icons::plus()}<span>"Add"</span></button>
        </div>
    }
}

#[component]
fn Memory() -> impl IntoView {
    let c = ctx();
    let notes = RwSignal::new(Vec::<talkdude_core::memory::Note>::new());
    let filter = RwSignal::new(String::new());
    let new_note = RwSignal::new(String::new());
    let clear_ask = RwSignal::new(false);
    let reload = move || {
        spawn_local(async move {
            if let Ok(n) = bridge::notes().await {
                notes.set(n);
            }
        });
    };
    reload();
    view! {
        <div class="form">
            <label class="radio">
                <input type="checkbox" prop:checked=move || c.settings.with(|s| s.learning)
                    on:change=move |ev| { let on = event_target_checked(&ev); c.settings.update(|s| s.learning = on); c.save_settings(); } />
                "Learn about me from chats and use what it learned"
            </label>
            <p class="hint">"In normal chats you can also say \"save to memory: …\", \"simpan ke memori …\", \"remember that …\" or \"lupakan …\" (\"save to memory\" also works with characters). Memory stays on this device."</p>
            <div class="add-row">
                <input type="text" placeholder="Add something talkdude should know" prop:value=move || new_note.get()
                    on:input=move |ev| new_note.set(event_target_value(&ev))
                    on:keydown=move |ev: leptos::ev::KeyboardEvent| if ev.key() == "Enter" {
                        let t = new_note.get_untracked();
                        if t.trim().is_empty() { return; }
                        spawn_local(async move { match bridge::note_add(&t).await { Ok(()) => { new_note.set(String::new()); reload(); } Err(e) => c.notify(e) } });
                    } />
                <button class="btn-primary" on:click=move |_| {
                    let t = new_note.get_untracked();
                    if t.trim().is_empty() { return; }
                    spawn_local(async move { match bridge::note_add(&t).await { Ok(()) => { new_note.set(String::new()); reload(); } Err(e) => c.notify(e) } });
                }>{icons::plus()}<span>"Add"</span></button>
            </div>
            <input type="search" class="side-search" placeholder="Search memory" prop:value=move || filter.get() on:input=move |ev| filter.set(event_target_value(&ev)) />
            <div class="note-list">
                {move || {
                    let f = filter.get().to_lowercase();
                    let list: Vec<_> = notes.get().into_iter().filter(|n| f.is_empty() || n.text.to_lowercase().contains(&f)).collect();
                    if list.is_empty() {
                        return view! { <p class="hint">"Nothing saved yet."</p> }.into_any();
                    }
                    list.into_iter().map(|n| {
                        let (id, id2) = (n.id.clone(), n.id.clone());
                        view! {
                            <div class="note-row">
                                <input type="text" prop:value=n.text.clone() aria-label="Memory note"
                                    on:change=move |ev| { let t = event_target_value(&ev); let id = id.clone(); spawn_local(async move { if let Err(e) = bridge::note_update(&id, &t).await { c.notify(e); } reload(); }); } />
                                <button class="icon-btn small" aria-label="Delete memory" on:click=move |_| {
                                    let id = id2.clone();
                                    spawn_local(async move { if let Err(e) = bridge::note_delete(&id).await { c.notify(e); } reload(); });
                                }>{icons::trash()}</button>
                            </div>
                        }
                    }).collect_view().into_any()
                }}
            </div>
            <div class="form-actions">
                <Show when=move || clear_ask.get() fallback=move || view! { <button class="btn" on:click=move |_| clear_ask.set(true)>"Forget everything…"</button> }>
                    <button class="btn danger" on:click=move |_| { clear_ask.set(false); spawn_local(async move { if let Err(e) = bridge::notes_clear().await { c.notify(e); } reload(); }); }>"Yes, forget everything"</button>
                    <button class="btn" on:click=move |_| clear_ask.set(false)>"Cancel"</button>
                </Show>
            </div>
        </div>
    }
}

#[component]
fn Voice() -> impl IntoView {
    let c = ctx();
    view! {
        <div class="form">
            <h3 class="form-head">"Speaking to talkdude"</h3>
            <p class="hint">"Tap the mic in the message box to speak instead of typing, or the wave button for a hands-free voice chat. Your voice is turned into text on this device with Whisper; only the text goes to the AI."</p>
            <div class="prov-list">
                <For each=move || c.stt.get() key=|m| (m.key.clone(), m.downloaded) let(m)>
                    {
                        let (file, url, size, key) = (m.file.clone(), m.url.clone(), m.size, m.key.clone());
                        let fp = file.clone();
                        let progress = Signal::derive(move || c.downloads.with(|d| d.get(&fp).copied()));
                        let k_sel = key.clone();
                        let selected = move || c.settings.with(|s| s.stt_model == k_sel);
                        view! {
                            <div class="dev-row" class:chosen=selected.clone()>
                                <div class="prov-name">{m.name.clone()}<span class="dev-size">{gb(m.size)}</span></div>
                                <div class="prov-meta">{m.note.clone()}</div>
                                {move || progress.get().map(|p| view! {
                                    <div class="bar"><div class="bar-fill" style=format!("width:{:.1}%", p * 100.0)></div></div>
                                })}
                                <div class="form-actions">
                                    {if m.downloaded {
                                        let (k, f) = (key.clone(), file.clone());
                                        let sel2 = selected.clone();
                                        view! {
                                            <Show when=move || !sel2() fallback=|| view! { <span class="status ok">"In use"</span> }>
                                                {
                                                    let k = k.clone();
                                                    view! { <button class="btn-primary" on:click=move |_| { let k = k.clone(); c.settings.update(|s| s.stt_model = k); c.save_settings(); }>"Use"</button> }
                                                }
                                            </Show>
                                            {
                                                let ask = RwSignal::new(false);
                                                view! {
                                                    <Show when=move || ask.get() fallback=move || view! { <button class="btn" on:click=move |_| ask.set(true)>{icons::trash()}<span>"Remove"</span></button> }>
                                                        {
                                                            let f = f.clone();
                                                            view! {
                                                                <button class="btn danger" on:click=move |_| {
                                                                    ask.set(false);
                                                                    let f = f.clone();
                                                                    spawn_local(async move {
                                                                        let _ = bridge::stt_unload().await;
                                                                        if let Err(e) = bridge::device_delete(&f).await { c.notify(e); }
                                                                        c.reload_providers();
                                                                    });
                                                                }>"Remove it"</button>
                                                                <button class="btn" on:click=move |_| ask.set(false)>"Cancel"</button>
                                                            }
                                                        }
                                                    </Show>
                                                }
                                            }
                                        }.into_any()
                                    } else {
                                        let (f, u, k) = (file.clone(), url.clone(), key.clone());
                                        view! {
                                            <Show when=move || progress.get().is_none()>
                                                {
                                                    let (f, u, k) = (f.clone(), u.clone(), k.clone());
                                                    view! { <button class="btn-primary" on:click=move |_| {
                                                        c.settings.update(|s| s.stt_model = k.clone());
                                                        c.save_settings();
                                                        c.download(f.clone(), u.clone(), size);
                                                    }>{icons::download()}<span>{format!("Download ({})", gb(size))}</span></button> }
                                                }
                                            </Show>
                                        }.into_any()
                                    }}
                                </div>
                            </div>
                        }
                    }
                </For>
            </div>
            <label>"Language you speak"
                <select class="plain-select" on:change=move |ev| { let v = event_target_value(&ev); c.settings.update(|s| s.stt_language = v); c.save_settings(); }>
                    {[("auto", "Indonesian or English (automatic)"), ("id", "Indonesian"), ("en", "English"), ("any", "Any language (automatic)")].into_iter().map(|(v, l)| {
                        view! { <option value=v selected=move || c.settings.with(|s| s.stt_language == v)>{l}</option> }
                    }).collect_view()}
                </select>
            </label>
            <h3 class="form-head">"Reading answers aloud"</h3>
            <label class="radio">
                <input type="checkbox" prop:checked=move || c.settings.with(|s| s.auto_read)
                    on:change=move |ev| { let on = event_target_checked(&ev); c.settings.update(|s| s.auto_read = on); c.save_settings(); } />
                "Read every answer aloud"
            </label>
            <label>{move || format!("Speaking speed: {:.1}×", c.settings.with(|s| s.speech_rate))}
                <input type="range" min="0.5" max="2" step="0.1" prop:value=move || c.settings.with(|s| s.speech_rate).to_string()
                    on:change=move |ev| { if let Ok(v) = event_target_value(&ev).parse::<f32>() { c.settings.update(|s| s.speech_rate = v); c.save_settings(); } } />
            </label>
            <div class="form-actions">
                <button class="btn" on:click=move |_| crate::speech::speak(c, "test-voice-en".into(), "Hi! This is how talkdude sounds in English.")>{icons::speaker()}<span>"Test English"</span></button>
                <button class="btn" on:click=move |_| crate::speech::speak(c, "test-voice-id".into(), "Halo! Begini suara talkdude dalam bahasa Indonesia.")>{icons::speaker()}<span>"Test Indonesian"</span></button>
            </div>
            <p class="hint">"Answers are read with your device's own voices. Tap the speaker under an answer to read it aloud; tap again to stop."</p>
        </div>
    }
}

#[component]
fn Data() -> impl IntoView {
    let c = ctx();
    let ask = RwSignal::new(false);
    view! {
        <div class="form">
            <p class="hint">{if cfg!(feature = "web") {
                "Everything stays on this computer, in talkdude's own database inside Edge's private storage."
            } else {
                "Everything stays on this device: chats in the app's database, keys in the app's own key store (Windows Credential Manager, macOS Keychain, or the app's private storage)."
            }}</p>
            <div class="form-actions">
                <button class="btn-primary" on:click=move |_| {
                    spawn_local(async move {
                        match bridge::backup().await {
                            Ok(p) => c.notify(format!("Backup saved to {p}")),
                            Err(e) => c.notify(e),
                        }
                    });
                }>{icons::export()}<span>"Back up everything"</span></button>
                <label class="btn file-btn">{icons::upload()}<span>"Restore a backup"</span>
                    <input type="file" accept=".json,application/json" class="hidden-input" on:change=move |ev| {
                        let input: web_sys::HtmlInputElement = event_target(&ev);
                        let Some(f) = input.files().and_then(|l| l.get(0)) else { return };
                        input.set_value("");
                        spawn_local(async move {
                            let r = match crate::files::read_text(&f).await {
                                Ok(t) => bridge::restore(&t).await,
                                Err(e) => Err(e),
                            };
                            match r {
                                Ok(sm) => {
                                    c.notify(format!("Restored {}, {}, {}.", crate::state::count(sm.conversations, "chat", "chats"), crate::state::count(sm.notes, "memory", "memories"), crate::state::count(sm.characters, "character", "characters")));
                                    c.reload_conversations();
                                    c.reload_characters();
                                    c.reload_providers();
                                }
                                Err(e) => c.notify(e),
                            }
                        });
                    } />
                </label>
            </div>
            <p class="hint">"A backup has your chats, memory, characters and settings, but never your API keys. Restoring keeps chats that are newer on this device. Backups from talkdude 1 work too."</p>
            <div class="form-actions">
                <button class="btn" on:click=move |_| {
                    c.settings.update(|s| s.imported_v1 = false);
                    spawn_local(async move {
                        let before = c.toast.get_untracked();
                        crate::migrate::run(c).await;
                        if c.toast.get_untracked() == before {
                            c.notify("Nothing new from talkdude 1 was found on this device.");
                        }
                        c.reload_conversations();
                        c.reload_providers();
                        c.reload_characters();
                    });
                }>"Import chats from talkdude 1 again"</button>
            </div>
            <div class="form-actions">
                <Show when=move || ask.get() fallback=move || view! { <button class="btn danger" on:click=move |_| ask.set(true)>{icons::trash()}<span>"Delete all chats…"</span></button> }>
                    <button class="btn danger" on:click=move |_| {
                        ask.set(false);
                        spawn_local(async move {
                            match bridge::conversations_delete_all().await {
                                Ok(()) => { c.new_chat(); c.reload_conversations(); c.notify("All chats deleted."); }
                                Err(e) => c.notify(e),
                            }
                        });
                    }>"Yes, delete all chats"</button>
                    <button class="btn" on:click=move |_| ask.set(false)>"Cancel"</button>
                </Show>
            </div>
            <p class="hint">{concat!("talkdude ", env!("CARGO_PKG_VERSION"), " · GPL-3.0 · github.com/Ariastiadi/talkdude")}</p>
            <p class="hint">"An honest, laid-back AI chat companion. Based on Lumi AI (MIT) by Looper."</p>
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
