//! Reading answers aloud: Android's speech engine (through the app) or the
//! system voices of the web view.

use leptos::prelude::*;
use talkdude_core::speech::{clean_for_speech, guess_language, split_for_speech};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use crate::state::Ctx;

fn android() -> Option<JsValue> {
    let w = web_sys::window()?;
    let b = js_sys::Reflect::get(&w, &"TalkdudeTTS".into()).ok()?;
    if b.is_undefined() || b.is_null() {
        return None;
    }
    let f: js_sys::Function = js_sys::Reflect::get(&b, &"available".into()).ok()?.dyn_into().ok()?;
    f.call0(&b).ok()?.as_bool().filter(|x| *x).map(|_| b)
}

fn call(obj: &JsValue, name: &str, args: &[JsValue]) -> Option<JsValue> {
    let f: js_sys::Function = js_sys::Reflect::get(obj, &name.into()).ok()?.dyn_into().ok()?;
    let arr = js_sys::Array::new();
    for a in args {
        arr.push(a);
    }
    f.apply(obj, &arr).ok()
}


pub fn stop(c: Ctx) {
    if let Some(b) = android() {
        call(&b, "stop", &[]);
    }
    if let Some(s) = web_sys::window().and_then(|w| w.speech_synthesis().ok()) {
        s.cancel();
    }
    c.speaking.set(None);
}

/// Reads a message aloud (tapping again on the same message stops).
pub fn speak(c: Ctx, id: String, markdown: &str) {
    let again = c.speaking.get_untracked().as_deref() == Some(id.as_str());
    stop(c);
    if again {
        return;
    }
    let text = clean_for_speech(markdown);
    if text.is_empty() {
        return;
    }
    let lang = guess_language(&text);
    let rate = c.settings.with_untracked(|s| s.speech_rate);
    let parts = split_for_speech(&text, 220);
    let n = parts.len();
    let speaking = c.speaking;
    speaking.set(Some(id.clone()));

    if let Some(b) = android() {
        // Android calls window.__tdTts(id, event) when a piece ends.
        let done_id = format!("{id}#{}", n - 1);
        let want = id.clone();
        let cb = Closure::<dyn FnMut(JsValue, JsValue)>::new(move |uid: JsValue, ev: JsValue| {
            let uid = uid.as_string().unwrap_or_default();
            let ev = ev.as_string().unwrap_or_default();
            // Only this reading's pieces count (stopping the previous one reports "stopped" too).
            let mine = uid.starts_with(&format!("{want}#"));
            if mine && ((uid == done_id && ev == "done") || ev == "error" || ev == "stopped") {
                if speaking.get_untracked().as_deref() == Some(want.as_str()) {
                    speaking.set(None);
                }
            }
        });
        if let Some(w) = web_sys::window() {
            let _ = js_sys::Reflect::set(&w, &"__tdTts".into(), cb.as_ref());
        }
        cb.forget();
        for (i, p) in parts.iter().enumerate() {
            let ok = call(&b, "speak", &[format!("{id}#{i}").into(), p.into(), lang.into(), JsValue::from_f64(rate as f64)])
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if !ok {
                c.notify("The phone's speech engine isn't ready. Check Text-to-speech in Android settings.");
                speaking.set(None);
                return;
            }
        }
        return;
    }

    let Some(synth) = web_sys::window().and_then(|w| w.speech_synthesis().ok()) else {
        c.notify("Reading aloud isn't available on this device.");
        speaking.set(None);
        return;
    };
    let voice = synth
        .get_voices()
        .iter()
        .filter_map(|v| v.dyn_into::<web_sys::SpeechSynthesisVoice>().ok())
        .find(|v| v.lang().replace('_', "-").starts_with(&lang[..2]));
    for (i, p) in parts.iter().enumerate() {
        let Ok(u) = web_sys::SpeechSynthesisUtterance::new_with_text(p) else { continue };
        u.set_lang(lang);
        u.set_rate(rate);
        if let Some(v) = &voice {
            u.set_voice(Some(v));
        }
        if i + 1 == n {
            let want = id.clone();
            let end = Closure::<dyn FnMut(JsValue)>::new(move |_| {
                if speaking.get_untracked().as_deref() == Some(want.as_str()) {
                    speaking.set(None);
                }
            });
            u.set_onend(Some(end.as_ref().unchecked_ref()));
            u.set_onerror(Some(end.as_ref().unchecked_ref()));
            end.forget();
        }
        synth.speak(&u);
    }
}
