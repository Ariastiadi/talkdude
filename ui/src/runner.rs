//! "Run" for JavaScript code in answers, in the app: the code runs in its own
//! Web Worker. A worker can't touch the page, the app or its data; network and
//! storage functions are removed before the code starts, and the worker is shut
//! down after a few seconds, so endless loops can't hang anything.
//! (The Edge version runs code with the Boa engine in its backend instead.)

use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

use crate::bridge::RunOutput;

const TIME_LIMIT_MS: i32 = 8_000;

/// Set up inside the worker before the user's code.
const PRELUDE: &str = r#"
(() => {
  const out = []; let size = 0; const MAX = 20000;
  const show = (v) => {
    if (typeof v === "string") return v;
    try { const j = JSON.stringify(v); if (j !== undefined) return j; } catch (e) {}
    return String(v);
  };
  const log = (...a) => { const s = a.map(show).join(" "); if (size < MAX) { out.push(s); size += s.length + 1; } };
  const post = self.postMessage.bind(self);
  let sent = false;
  self.__td = {
    log,
    fail: (e) => { if (!sent) { sent = true; post({ output: out.join("\n"), error: (e && e.name ? e.name + ": " + e.message : String(e)) }); } },
    done: () => { setTimeout(() => { if (!sent) { sent = true; post({ output: out.join("\n"), error: null }); } }, 150); },
  };
  self.addEventListener("unhandledrejection", (ev) => self.__td.fail(ev.reason));
  self.console = { log, info: log, warn: log, error: log, debug: log };
  self.print = log;
  // No network or storage for the code.
  const scope = Object.getPrototypeOf(self);
  for (const k of ["fetch", "XMLHttpRequest", "WebSocket", "EventSource", "importScripts", "indexedDB", "caches",
                   "BroadcastChannel", "Request", "Response", "Worker", "SharedWorker", "navigator", "postMessage"]) {
    for (const o of [self, scope, Object.getPrototypeOf(scope), Object.getPrototypeOf(Object.getPrototypeOf(scope))]) {
      try { if (o && Object.prototype.hasOwnProperty.call(o, k)) delete o[k]; } catch (e) {}
    }
    try { Object.defineProperty(self, k, { value: undefined, writable: false, configurable: false }); } catch (e) {}
  }
})();
"#;

fn get(v: &JsValue, key: &str) -> JsValue {
    js_sys::Reflect::get(v, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
}

fn result(output: String, error: Option<String>) -> JsValue {
    let o = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&o, &"output".into(), &JsValue::from_str(&output));
    let _ = js_sys::Reflect::set(&o, &"error".into(), &error.map(|e| JsValue::from_str(&e)).unwrap_or(JsValue::NULL));
    o.into()
}

/// Runs JavaScript in a fresh worker and returns what it printed.
pub async fn run_js(code: &str) -> Result<RunOutput, String> {
    if code.len() > 100_000 {
        return Err("This code is too long to run.".into());
    }
    // The code is the worker's own script (no eval), wrapped so errors are reported.
    let script = format!("{PRELUDE}\ntry {{\n{code}\n;\n}} catch (e) {{ __td.fail(e); }}\n__td.done();\n");
    let parts = js_sys::Array::of1(&JsValue::from_str(&script));
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type("text/javascript");
    let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &opts).map_err(|_| "JavaScript could not start.".to_string())?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(|_| "JavaScript could not start.".to_string())?;
    let worker = match web_sys::Worker::new(&url) {
        Ok(w) => w,
        Err(_) => {
            let _ = web_sys::Url::revoke_object_url(&url);
            return Err("JavaScript can't run here.".into());
        }
    };

    let w = worker.clone();
    let done = js_sys::Promise::new(&mut |resolve, _reject| {
        let r1 = resolve.clone();
        let on_message = Closure::once_into_js(move |ev: web_sys::MessageEvent| {
            let _ = r1.call1(&JsValue::NULL, &ev.data());
        });
        w.set_onmessage(Some(on_message.unchecked_ref()));
        // A syntax error (or an error outside the try block) ends up here.
        let r2 = resolve.clone();
        let on_error = Closure::once_into_js(move |ev: web_sys::ErrorEvent| {
            ev.prevent_default();
            let _ = r2.call1(&JsValue::NULL, &result(String::new(), Some(ev.message())));
        });
        w.set_onerror(Some(on_error.unchecked_ref()));
        let r3 = resolve.clone();
        let on_timeout = Closure::once_into_js(move || {
            let _ = r3.call1(&JsValue::NULL, &result(String::new(), Some("The code ran too long and was stopped.".into())));
        });
        if let Some(win) = web_sys::window() {
            let _ = win.set_timeout_with_callback_and_timeout_and_arguments_0(on_timeout.unchecked_ref(), TIME_LIMIT_MS);
        }
    });
    let v = JsFuture::from(done).await.unwrap_or(JsValue::UNDEFINED);
    worker.terminate();
    let _ = web_sys::Url::revoke_object_url(&url);
    let output = get(&v, "output").as_string().unwrap_or_default();
    let error = get(&v, "error").as_string();
    Ok(RunOutput { output: output.trim_end().to_string(), error })
}
