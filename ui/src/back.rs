//! Escape (keyboard) and Back (Android) close the window on top instead of
//! leaving the app: settings, voice chat, a character sheet, the Tools menu,
//! the chat list drawer.

use leptos::prelude::*;
use wasm_bindgen::{closure::Closure, JsCast, JsValue};

use crate::state::Ctx;

/// Something is open on top of the chat.
fn any_open(c: Ctx) -> bool {
    c.settings_open.get()
        || c.voice_open.get()
        || c.sidebar_open.get()
        || c.characters_open.get()
        || c.sheet_open.get()
        || c.tools_open.get()
        || c.pins_open.get()
        || c.selecting.get()
}

/// Closes the top-most open thing. False when nothing was open.
pub fn close_top(c: Ctx) -> bool {
    if c.sidebar_open.get_untracked() {
        c.sidebar_open.set(false);
        return true;
    }
    // Close buttons of open windows carry data-close; the last one is on top.
    if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
        if let Ok(list) = doc.query_selector_all("[data-close]") {
            for i in (0..list.length()).rev() {
                let Some(el) = list.item(i).and_then(|n| n.dyn_into::<web_sys::HtmlElement>().ok()) else { continue };
                if el.offset_width() > 0 || el.offset_height() > 0 {
                    el.click();
                    return true;
                }
            }
        }
    }
    if c.selecting.get_untracked() {
        c.selecting.set(false);
        c.selected.set(Default::default());
        return true;
    }
    if c.characters_open.get_untracked() {
        c.characters_open.set(false);
        return true;
    }
    false
}

fn any_open_now(c: Ctx) -> bool {
    untrack(|| any_open(c))
}

fn push(pushed: StoredValue<bool>) {
    if let Some(h) = web_sys::window().and_then(|w| w.history().ok()) {
        if h.push_state_with_url(&JsValue::from_str("td-overlay"), "", None).is_ok() {
            pushed.set_value(true);
        }
    }
}

pub fn install(c: Ctx) {
    let Some(w) = web_sys::window() else { return };
    // Escape closes the top window.
    let esc = Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
        if ev.key() != "Escape" || ev.default_prevented() || ev.is_composing() {
            return;
        }
        // Escape in a field with text in it clears or leaves that field, not the window.
        if let Some(t) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok()) {
            let tag = t.tag_name().to_ascii_lowercase();
            let typing = match tag.as_str() {
                "input" => !t.unchecked_ref::<web_sys::HtmlInputElement>().value().is_empty(),
                "textarea" => !t.unchecked_ref::<web_sys::HtmlTextAreaElement>().value().is_empty(),
                "select" => true,
                _ => false,
            };
            if typing {
                let _ = t.blur();
                return;
            }
        }
        if close_top(c) {
            ev.prevent_default();
        }
    });
    let _ = w.add_event_listener_with_callback("keydown", esc.as_ref().unchecked_ref());
    esc.forget();

    // Back: while something is open there is one extra history entry, so Back
    // lands here (popstate) instead of closing the app.
    let pushed = StoredValue::new(false);
    let popping = StoredValue::new(false);
    let pop = Closure::<dyn FnMut(JsValue)>::new(move |_| {
        if popping.get_value() {
            // Our own step back after closing something on screen.
            popping.set_value(false);
            if any_open_now(c) && !pushed.get_value() {
                push(pushed);
            }
            return;
        }
        pushed.set_value(false);
        close_top(c);
        if any_open_now(c) {
            push(pushed);
        }
    });
    let _ = w.add_event_listener_with_callback("popstate", pop.as_ref().unchecked_ref());
    pop.forget();

    Effect::new(move |_| {
        let open = any_open(c);
        let Some(h) = web_sys::window().and_then(|w| w.history().ok()) else { return };
        if open && !pushed.get_value() {
            // Wait for our own step back to finish first.
            if !popping.get_value() {
                push(pushed);
            }
        } else if !open && pushed.get_value() {
            // Closed on screen: take the extra entry away again (once).
            pushed.set_value(false);
            popping.set_value(true);
            let _ = h.back();
        }
    });
}
