//! Hands-free voice chat: listen → turn speech into text → send → read the
//! answer aloud → listen again. Tap the circle to finish speaking or interrupt.

use leptos::prelude::*;
use leptos::task::spawn_local;

use talkdude_core::Role;

use crate::icons;
use crate::mic;
use crate::speech;
use crate::state::{ctx, Ctx};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    Listening,
    Transcribing,
    Thinking,
    Speaking,
    Paused,
}

/// Starts voice chat (if a speech model is ready).
pub fn open(c: Ctx) {
    if !mic::ready(c) || c.busy() {
        return;
    }
    c.voice_open.set(true);
    c.voice_run.update(|r| *r += 1);
    let run = c.voice_run.get_untracked();
    spawn_local(async move { run_loop(c, run).await });
}

pub fn close(c: Ctx) {
    crate::camera::stop();
    c.voice_open.set(false);
    c.voice_run.update(|r| *r += 1);
    mic::stop_and_discard();
    speech::stop(c);
    c.stop();
    spawn_local(async move {
        let _ = crate::bridge::transcribe_stop().await;
    });
}

fn alive(c: Ctx, run: u64) -> bool {
    c.voice_open.get_untracked() && c.voice_run.get_untracked() == run
}

async fn run_loop(c: Ctx, run: u64) {
    let mut empty_turns = 0;
    while alive(c, run) {
        // 1. Listen until the user stops talking (or taps).
        c.voice_phase.set(Phase::Listening);
        c.voice_level.set(0.0);
        c.voice_tap.set(false);
        let state = std::rc::Rc::new(std::cell::RefCell::new(Detector::default()));
        let s2 = state.clone();
        let level = c.voice_level;
        if let Err(e) = mic::start(move |l| {
            level.set(l);
            s2.borrow_mut().feed(l);
        })
        .await
        {
            c.notify(e);
            close(c);
            return;
        }
        loop {
            mic::sleep(120).await;
            if !alive(c, run) {
                mic::stop_and_discard();
                return;
            }
            let done = state.borrow().done() || c.voice_tap.get_untracked();
            if done {
                break;
            }
        }
        c.voice_tap.set(false);
        let pcm = mic::stop();
        // 2. Speech to text.
        c.voice_phase.set(Phase::Transcribing);
        let text = match mic::transcribe(c, pcm).await {
            Ok(t) => t,
            Err(e) => {
                c.notify(e);
                close(c);
                return;
            }
        };
        if !alive(c, run) {
            return;
        }
        c.voice_heard.set(text.clone());
        if text.trim().is_empty() {
            empty_turns += 1;
            if empty_turns >= 3 {
                c.voice_phase.set(Phase::Paused);
                // Wait for a tap to listen again.
                while alive(c, run) && !c.voice_tap.get_untracked() {
                    mic::sleep(150).await;
                }
                c.voice_tap.set(false);
                empty_turns = 0;
            }
            continue;
        }
        empty_turns = 0;
        // 3. Send and wait for the answer.
        c.voice_phase.set(Phase::Thinking);
        // With the camera on, the AI also gets what it sees right now.
        if crate::camera::on() {
            let shot = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.query_selector(".voice-cam").ok().flatten())
                .and_then(|v| wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlVideoElement>(v).ok())
                .and_then(|v| crate::camera::snapshot(&v));
            if let Some(img) = shot {
                c.attachments.set(vec![crate::state::Attachment::Picture("camera.jpg".into(), img)]);
            }
        }
        c.voice_tap.set(false);
        let before = c.messages.with_untracked(|m| m.last().map(|x| x.id.clone()));
        if !c.send(text) {
            // Nothing was sent (no model ready, or another chat is answering).
            c.attachments.set(vec![]);
            close(c);
            return;
        }
        mic::sleep(50).await;
        while alive(c, run) && c.busy() {
            // A tap while it thinks stops the answer.
            if c.voice_tap.get_untracked() {
                c.voice_tap.set(false);
                c.stop();
            }
            mic::sleep(150).await;
        }
        if !alive(c, run) {
            return;
        }
        c.voice_tap.set(false);
        if c.messages.with_untracked(|m| m.last().map(|x| x.id.clone())) == before {
            // No new answer (stopped or failed before saving): listen again.
            continue;
        }
        // 4. Read it aloud.
        let last = c.messages.with_untracked(|m| m.last().cloned()).filter(|m| m.role == Role::Model && m.error.is_none() && !m.text.is_empty());
        if let Some(m) = last {
            c.voice_phase.set(Phase::Speaking);
            if c.speaking.get_untracked().as_deref() != Some(m.id.as_str()) {
                speech::speak(c, m.id.clone(), &m.text);
            }
            mic::sleep(300).await;
            while alive(c, run) && c.speaking.get_untracked().is_some() && !c.voice_tap.get_untracked() {
                mic::sleep(150).await;
            }
            if c.voice_tap.get_untracked() {
                speech::stop(c);
                c.voice_tap.set(false);
            }
        } else if let Some(e) = c.messages.with_untracked(|m| m.last().and_then(|x| x.error.clone())) {
            c.notify(e);
            close(c);
            return;
        }
    }
}

/// Decides when the user has finished talking: speech, then ~1.3 s of quiet.
#[derive(Default)]
struct Detector {
    noise: f32,
    heard: bool,
    quiet: u32,
    total: u32,
}

impl Detector {
    fn feed(&mut self, l: f32) {
        self.total += 1;
        if self.noise == 0.0 {
            self.noise = l.max(0.002);
        }
        let speaking = l > (self.noise * 3.0).max(0.012);
        if speaking {
            self.heard = true;
            self.quiet = 0;
        } else {
            self.quiet += 1;
            // Follow the background noise slowly.
            self.noise = self.noise * 0.95 + l * 0.05;
        }
    }
    fn done(&self) -> bool {
        // 4096 samples at 16 kHz ≈ 0.26 s per piece.
        (self.heard && self.quiet >= 5) || self.total >= 115 || (!self.heard && self.total >= 46)
    }
}

#[component]
pub fn VoiceChat() -> impl IntoView {
    let c = ctx();
    let label = move || match c.voice_phase.get() {
        Phase::Listening => "Listening… tap when you're done",
        Phase::Transcribing => "Understanding…",
        Phase::Thinking => "Thinking…",
        Phase::Speaking => "Speaking… tap to interrupt",
        Phase::Paused => "Paused. Tap to talk",
    };
    let scale = move || {
        let l = c.voice_level.get();
        if c.voice_phase.get() == Phase::Listening {
            1.0 + (l * 12.0).min(0.6)
        } else {
            1.0
        }
    };
    let cam_on = RwSignal::new(false);
    let front = RwSignal::new(true);
    let video: NodeRef<leptos::html::Video> = NodeRef::new();
    let open_cam = move || {
        let Some(v) = video.get_untracked() else { return };
        let f = front.get_untracked();
        leptos::task::spawn_local(async move {
            match crate::camera::start(&v, f).await {
                Ok(()) => cam_on.set(true),
                Err(e) => {
                    cam_on.set(false);
                    c.notify(e);
                }
            }
        });
    };
    view! {
        <div class="voice-chat" class:with-cam=move || cam_on.get() role="dialog" aria-label="Voice chat">
            <button class="icon-btn voice-close" aria-label="End voice chat" data-close="" on:click=move |_| close(c)>{icons::close()}</button>
            <video class="voice-cam" node_ref=video autoplay=true muted=true playsinline=true class:shown=move || cam_on.get()></video>
            <div class="voice-cam-tools">
                <button class="icon-btn" class:on=move || cam_on.get() title="Camera: the AI also sees what you show it"
                    aria-label=move || if cam_on.get() { "Turn camera off" } else { "Turn camera on" }
                    on:click=move |_| { if cam_on.get_untracked() { crate::camera::stop(); cam_on.set(false); } else { open_cam(); } }>{icons::camera()}</button>
                <Show when=move || cam_on.get()>
                    <button class="icon-btn" title="Switch camera" aria-label="Switch camera" on:click=move |_| { front.update(|f| *f = !*f); open_cam(); }>{icons::redo()}</button>
                </Show>
            </div>
            <button class=move || format!("voice-orb {:?}", c.voice_phase.get()).to_lowercase()
                style=move || format!("transform: scale({:.2})", scale())
                aria-label=label
                on:click=move |_| c.voice_tap.set(true)>
                <span class="voice-dot"></span>
            </button>
            <div class="voice-label">{label}</div>
            <div class="voice-heard">{move || c.voice_heard.get()}</div>
        </div>
    }
}
