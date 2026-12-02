//! talkdude for Microsoft Edge: the screen talks to the app backend running in
//! a worker (web/), with the same commands as the Tauri app.

use std::cell::RefCell;
use std::collections::HashMap;

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

/// The worker's loader, built by Trunk next to the page.
const WORKER: &str = "./talkdude-web_loader.js";

struct Rpc {
    worker: web_sys::Worker,
    next: f64,
    pending: HashMap<u64, (js_sys::Function, js_sys::Function)>,
    channels: HashMap<u64, js_sys::Object>,
    fatal: Option<String>,
    /// Messages wait here until the worker is listening.
    booted: bool,
    queue: Vec<JsValue>,
}

thread_local! {
    static RPC: RefCell<Option<Rpc>> = const { RefCell::new(None) };
}

fn get(o: &JsValue, k: &str) -> JsValue {
    js_sys::Reflect::get(o, &k.into()).unwrap_or(JsValue::UNDEFINED)
}

fn on_message(e: web_sys::MessageEvent) {
    let d = e.data();
    if get(&d, "booted").as_bool() == Some(true) {
        RPC.with(|r| {
            if let Some(r) = r.borrow_mut().as_mut() {
                r.booted = true;
                for m in r.queue.drain(..) {
                    let _ = r.worker.post_message(&m);
                }
            }
        });
        return;
    }
    if let Some(ch) = get(&d, "channel").as_f64() {
        let obj = RPC.with(|r| r.borrow().as_ref().and_then(|r| r.channels.get(&(ch as u64)).cloned()));
        if let Some(obj) = obj {
            if let Ok(f) = get(&obj, "onmessage").dyn_into::<js_sys::Function>() {
                let _ = f.call1(&JsValue::NULL, &get(&d, "data"));
            }
        }
        return;
    }
    if let Some(id) = get(&d, "id").as_f64() {
        let p = RPC.with(|r| r.borrow_mut().as_mut().and_then(|r| r.pending.remove(&(id as u64))));
        if let Some((resolve, reject)) = p {
            if get(&d, "ok").as_bool() == Some(true) {
                let _ = resolve.call1(&JsValue::NULL, &get(&d, "value"));
            } else {
                let _ = reject.call1(&JsValue::NULL, &get(&d, "error"));
            }
        }
        return;
    }
    let save = get(&d, "save");
    if !save.is_undefined() {
        save_file(&save);
        return;
    }
    if let Some(msg) = get(&d, "fatal").as_string() {
        let waiting: Vec<(js_sys::Function, js_sys::Function)> = RPC.with(|r| {
            let mut g = r.borrow_mut();
            let Some(r) = g.as_mut() else { return vec![] };
            r.fatal = Some(msg.clone());
            r.pending.drain().map(|(_, v)| v).collect()
        });
        for (_, reject) in waiting {
            let _ = reject.call1(&JsValue::NULL, &JsValue::from_str(&msg));
        }
    }
}

/// Saves a file from the worker into Downloads.
fn save_file(save: &JsValue) {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else { return };
    let parts = js_sys::Array::of1(&get(save, "bytes"));
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type(&get(save, "mime").as_string().unwrap_or_default());
    let Ok(blob) = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &opts) else { return };
    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else { return };
    if let Ok(a) = doc.create_element("a").and_then(|a| a.dyn_into::<web_sys::HtmlAnchorElement>().map_err(Into::into)) {
        a.set_href(&url);
        a.set_download(&get(save, "name").as_string().unwrap_or_else(|| "talkdude.txt".into()));
        a.click();
    }
    let later = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    if let Some(w) = web_sys::window() {
        let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(later.unchecked_ref(), 60_000);
    }
}

/// Starts the worker (once).
pub fn start() {
    RPC.with(|r| {
        if r.borrow().is_some() {
            return;
        }
        let Ok(worker) = web_sys::Worker::new(WORKER) else { return };
        let cb = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(on_message);
        worker.set_onmessage(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
        *r.borrow_mut() = Some(Rpc { worker, next: 1.0, pending: HashMap::new(), channels: HashMap::new(), fatal: None, booted: false, queue: Vec::new() });
    });
}

/// A channel the worker streams into (answers, download progress).
pub struct Channel(js_sys::Object);

impl Channel {
    pub fn new() -> Self {
        start();
        let o = js_sys::Object::new();
        RPC.with(|r| {
            if let Some(r) = r.borrow_mut().as_mut() {
                let id = r.next;
                r.next += 1.0;
                let _ = js_sys::Reflect::set(&o, &"__channel".into(), &JsValue::from_f64(id));
                r.channels.insert(id as u64, o.clone());
            }
        });
        Channel(o)
    }

    pub fn set_onmessage(&self, f: &js_sys::Function) {
        let _ = js_sys::Reflect::set(&self.0, &"onmessage".into(), f);
    }
}

impl AsRef<JsValue> for Channel {
    fn as_ref(&self) -> &JsValue {
        self.0.as_ref()
    }
}

/// The worker can't receive functions: channels go as their number only.
fn plain_args(args: &JsValue) -> (JsValue, Vec<u64>) {
    let out = js_sys::Object::new();
    let mut used = Vec::new();
    if let Ok(keys) = js_sys::Reflect::own_keys(args) {
        for k in keys.iter() {
            let v = js_sys::Reflect::get(args, &k).unwrap_or(JsValue::UNDEFINED);
            let ch = get(&v, "__channel").as_f64().filter(|_| v.is_object());
            let v = match ch {
                Some(id) => {
                    used.push(id as u64);
                    let o = js_sys::Object::new();
                    let _ = js_sys::Reflect::set(&o, &"__channel".into(), &JsValue::from_f64(id));
                    o.into()
                }
                None => v,
            };
            let _ = js_sys::Reflect::set(&out, &k, &v);
        }
    }
    (out.into(), used)
}

/// Runs a command in the worker.
pub async fn invoke(cmd: &str, args: JsValue) -> Result<JsValue, JsValue> {
    match cmd {
        "plugin:window|show" => return Ok(JsValue::NULL),
        "plugin:opener|open_url" => {
            if let (Some(w), Some(url)) = (web_sys::window(), get(&args, "url").as_string()) {
                if url.starts_with("https://") || url.starts_with("http://") || url.starts_with("mailto:") {
                    let _ = w.open_with_url_and_target_and_features(&url, "_blank", "noopener,noreferrer");
                }
            }
            return Ok(JsValue::NULL);
        }
        _ => {}
    }
    start();
    let (plain, channels) = plain_args(&args);
    let mut sent: Result<(), JsValue> = Ok(());
    let p = js_sys::Promise::new(&mut |resolve, reject| {
        RPC.with(|r| {
            let mut g = r.borrow_mut();
            let Some(r) = g.as_mut() else {
                let _ = reject.call1(&JsValue::NULL, &JsValue::from_str("talkdude could not start."));
                return;
            };
            if let Some(f) = &r.fatal {
                let _ = reject.call1(&JsValue::NULL, &JsValue::from_str(f));
                return;
            }
            let id = r.next;
            r.next += 1.0;
            r.pending.insert(id as u64, (resolve, reject));
            let msg = js_sys::Object::new();
            let _ = js_sys::Reflect::set(&msg, &"id".into(), &JsValue::from_f64(id));
            let _ = js_sys::Reflect::set(&msg, &"cmd".into(), &JsValue::from_str(cmd));
            let _ = js_sys::Reflect::set(&msg, &"args".into(), &plain);
            if r.booted {
                sent = r.worker.post_message(&msg);
            } else {
                r.queue.push(msg.into());
            }
        });
    });
    sent?;
    let result = JsFuture::from(p).await;
    RPC.with(|r| {
        if let Some(r) = r.borrow_mut().as_mut() {
            for id in channels {
                r.channels.remove(&id);
            }
        }
    });
    result
}

/// Data handed over from talkdude 1 for Edge (stored by the helper on first start).
pub async fn take_v1_data() -> Option<serde_json::Value> {
    let local = get(&get(&get(&js_sys::global(), "chrome"), "storage"), "local");
    let f = get(&local, "get").dyn_into::<js_sys::Function>().ok()?;
    let p = f.call1(&local, &JsValue::from_str("v1")).ok()?.dyn_into::<js_sys::Promise>().ok()?;
    let r = JsFuture::from(p).await.ok()?;
    let v = get(&r, "v1");
    if v.is_undefined() || v.is_null() {
        return None;
    }
    serde_wasm_bindgen::from_value(v).ok()
}

/// Forgets the handed-over data (it holds old keys) once it is moved.
pub async fn drop_v1_data() {
    let local = get(&get(&get(&js_sys::global(), "chrome"), "storage"), "local");
    if let Ok(f) = get(&local, "remove").dyn_into::<js_sys::Function>() {
        if let Ok(p) = f.call1(&local, &JsValue::from_str("v1")) {
            if let Ok(p) = p.dyn_into::<js_sys::Promise>() {
                let _ = JsFuture::from(p).await;
            }
        }
    }
}
