//! Microphone: records 16 kHz mono audio and turns it into text with Whisper
//! (on the device, in the Rust side of the app).

use std::cell::RefCell;
use std::rc::Rc;

use base64::Engine as _;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

use crate::bridge;
use crate::state::Ctx;

const RATE: f32 = 16_000.0;

pub struct Recorder {
    ctx: web_sys::AudioContext,
    stream: web_sys::MediaStream,
    node: web_sys::ScriptProcessorNode,
    buf: Rc<RefCell<Vec<f32>>>,
    rate: f32,
    _cb: Closure<dyn FnMut(web_sys::AudioProcessingEvent)>,
}

thread_local! {
    static CURRENT: RefCell<Option<Recorder>> = const { RefCell::new(None) };
}


fn rms(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

/// Starts recording. `on_level` gets the loudness of each ~0.25 s piece.
pub async fn start(on_level: impl FnMut(f32) + 'static) -> Result<(), String> {
    stop_and_discard();
    let w = web_sys::window().ok_or("no window")?;
    let md = w.navigator().media_devices().map_err(|_| "This device has no microphone access.")?;
    let c = web_sys::MediaStreamConstraints::new();
    let audio = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&audio, &"echoCancellation".into(), &true.into());
    let _ = js_sys::Reflect::set(&audio, &"noiseSuppression".into(), &true.into());
    let _ = js_sys::Reflect::set(&audio, &"channelCount".into(), &1.into());
    c.set_audio(&audio);
    let p = md.get_user_media_with_constraints(&c).map_err(|_| "The microphone can't be opened.")?;
    let stream: web_sys::MediaStream = JsFuture::from(p)
        .await
        .map_err(|_| "Microphone permission was denied. Allow it in the app settings.")?
        .dyn_into()
        .map_err(|_| "microphone")?;
    let opts = web_sys::AudioContextOptions::new();
    opts.set_sample_rate(RATE);
    let ctx = web_sys::AudioContext::new_with_context_options(&opts)
        .or_else(|_| web_sys::AudioContext::new())
        .map_err(|_| "Audio isn't available.")?;
    if ctx.state() != web_sys::AudioContextState::Running {
        if let Ok(p) = ctx.resume() {
            let _ = JsFuture::from(p).await;
        }
    }
    let src = ctx.create_media_stream_source(&stream).map_err(|_| "microphone source")?;
    let node = ctx
        .create_script_processor_with_buffer_size_and_number_of_input_channels_and_number_of_output_channels(4096, 1, 1)
        .map_err(|_| "audio processor")?;
    let buf: Rc<RefCell<Vec<f32>>> = Rc::new(RefCell::new(Vec::new()));
    let b2 = buf.clone();
    let mut on_level = on_level;
    let cb = Closure::<dyn FnMut(web_sys::AudioProcessingEvent)>::new(move |e: web_sys::AudioProcessingEvent| {
        if let Ok(input) = e.input_buffer() {
            if let Ok(data) = input.get_channel_data(0) {
                on_level(rms(&data));
                b2.borrow_mut().extend_from_slice(&data);
            }
        }
    });
    node.set_onaudioprocess(Some(cb.as_ref().unchecked_ref()));
    // A silent output keeps the processor running without echoing the voice.
    let mute = ctx.create_gain().map_err(|_| "gain")?;
    mute.gain().set_value(0.0);
    src.connect_with_audio_node(&node).map_err(|_| "connect")?;
    node.connect_with_audio_node(&mute).map_err(|_| "connect")?;
    mute.connect_with_audio_node(&ctx.destination()).map_err(|_| "connect")?;
    let rate = ctx.sample_rate();
    CURRENT.with(|c| *c.borrow_mut() = Some(Recorder { ctx, stream, node, buf, rate, _cb: cb }));
    Ok(())
}

fn close(r: &Recorder) {
    r.node.set_onaudioprocess(None);
    let _ = r.node.disconnect();
    for t in r.stream.get_tracks().iter() {
        if let Ok(t) = t.dyn_into::<web_sys::MediaStreamTrack>() {
            t.stop();
        }
    }
    let _ = r.ctx.close();
}

/// Stops and returns 16 kHz audio.
pub fn stop() -> Vec<f32> {
    let Some(r) = CURRENT.with(|c| c.borrow_mut().take()) else { return vec![] };
    close(&r);
    let pcm = r.buf.borrow().clone();
    resample(&pcm, r.rate, RATE)
}

pub fn stop_and_discard() {
    if let Some(r) = CURRENT.with(|c| c.borrow_mut().take()) {
        close(&r);
    }
}

pub fn resample(x: &[f32], from: f32, to: f32) -> Vec<f32> {
    if (from - to).abs() < 1.0 || x.is_empty() {
        return x.to_vec();
    }
    let ratio = from / to;
    let n = (x.len() as f32 / ratio) as usize;
    (0..n)
        .map(|i| {
            let pos = i as f32 * ratio;
            let j = pos as usize;
            let f = pos - j as f32;
            let a = x[j.min(x.len() - 1)];
            let b = x[(j + 1).min(x.len() - 1)];
            a + (b - a) * f
        })
        .collect()
}

/// Whisper on the device. Empty text means nothing was said.
pub async fn transcribe(c: Ctx, pcm: Vec<f32>) -> Result<String, String> {
    if pcm.len() < 4_000 || rms(&pcm) < 0.002 {
        return Ok(String::new());
    }
    let mut bytes = Vec::with_capacity(pcm.len() * 4);
    for v in &pcm {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    let (model, lang) = c.settings.with_untracked(|s| (s.stt_model.clone(), s.stt_language.clone()));
    bridge::transcribe(&b64, &model, &lang).await
}

/// True when a speech model is downloaded; otherwise opens Settings → Voice.
pub fn ready(c: Ctx) -> bool {
    if c.stt.with_untracked(|m| m.iter().any(|x| x.downloaded)) {
        return true;
    }
    c.notify("Download a speech model first (one time).");
    c.open_settings(crate::state::SettingsTab::Voice);
    false
}

pub async fn sleep(ms: i32) {
    let p = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
    });
    let _ = JsFuture::from(p).await;
}
