//! Native on-device AI: llama.cpp compiled into the app (via llama-cpp-2).
//!
//! Much faster than the WebAssembly engine because it uses the CPU's SIMD
//! instructions and several threads. Models are plain GGUF files stored in the
//! app's private data folder (`<app data>/models`).

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::mtmd::{mtmd_default_marker, MtmdContext, MtmdContextParams};

use crate::llm_core::{self, ChatMessage, GenParams, Loaded, STOP_EPOCH};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager};

// === Paths ===

fn models_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("models");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Only plain file names ending in .gguf are accepted (no paths).
pub fn model_path(app: &AppHandle, file: &str) -> Result<PathBuf, String> {
    let ok = (file.ends_with(".gguf") || file.ends_with(".safetensors"))
        && !file.contains('/')
        && !file.contains('\\')
        && !file.contains("..")
        && !file.is_empty();
    if !ok {
        return Err("Invalid model file name".into());
    }
    Ok(models_dir(app)?.join(file))
}

// === Model files ===

/// Runs off the main thread: unloading may wait for a reply that is still being written.
#[tauri::command]
pub async fn llm_delete(app: AppHandle, file: String) -> Result<(), String> {
    let path = model_path(&app, &file)?;
    tauri::async_runtime::spawn_blocking(move || {
        if LOADED.lock().unwrap().as_ref().map(|(m, v)| m == &path || v.as_ref() == Some(&path)).unwrap_or(false) {
            // Stop what the model is doing so it can be unloaded right away.
            STOP_EPOCH.fetch_add(1, Ordering::SeqCst);
        }
        unload_if(&path);
        if path.exists() {
            fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Cancel flags of running downloads, one per file (so cancelling one doesn't stop another).
fn downloads() -> &'static Mutex<HashMap<String, Arc<AtomicBool>>> {
    static D: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Streams a model from `url` into the models folder, reporting bytes written.
/// An interrupted download is resumed from where it stopped (HTTP Range).
#[tauri::command]
pub async fn llm_download(
    app: AppHandle,
    url: String,
    file: String,
    on_progress: Channel<u64>,
) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("Only HTTPS downloads are allowed".into());
    }
    // Say so before a big download, not after it.
    if talkdude_core::device::DEVICE_MODELS.iter().any(|m| m.file() == file || m.vision_file() == Some(file.as_str())) {
        cpu_ok()?;
    }
    let path = model_path(&app, &file)?;
    let part = path.with_extension("gguf.part");
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut map = downloads().lock().unwrap();
        if map.contains_key(&file) {
            return Err("This model is already downloading.".into());
        }
        map.insert(file.clone(), cancel.clone());
    }
    let res = download_to(&url, &part, &path, &cancel, &on_progress).await;
    downloads().lock().unwrap().remove(&file);
    res
}

async fn download_to(
    url: &str,
    part: &PathBuf,
    path: &PathBuf,
    cancel: &AtomicBool,
    on_progress: &Channel<u64>,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        // A stalled connection (e.g. Wi-Fi to mobile data) ends instead of hanging forever.
        .read_timeout(Duration::from_secs(40))
        .build()
        .map_err(|e| e.to_string())?;
    let have = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let mut req = client.get(url);
    if have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    let mut resp = req
        .send()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        if status == 416 {
            let _ = fs::remove_file(part);
        }
        return Err(format!("Download failed (HTTP {status}). Please try again."));
    }
    let resumed = status == 206 && have > 0;
    let mut written: u64 = if resumed { have } else { 0 };
    let total = resp.content_length().map(|l| l + written).unwrap_or(0);
    let mut out = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(part)
        .map_err(|e| e.to_string())?;
    let _ = on_progress.send(written);
    let mut last_report: u64 = written;
    loop {
        if cancel.load(Ordering::SeqCst) {
            drop(out);
            let _ = fs::remove_file(part);
            return Err("Download cancelled.".into());
        }
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                if let Err(e) = out.write_all(&chunk) {
                    drop(out);
                    let _ = fs::remove_file(part);
                    return Err(if e.raw_os_error() == Some(28) {
                        "Not enough free storage on this device for this model.".into()
                    } else {
                        e.to_string()
                    });
                }
                written += chunk.len() as u64;
                if written - last_report >= 512 * 1024 {
                    last_report = written;
                    let _ = on_progress.send(written);
                }
            }
            Ok(None) => break,
            Err(e) => {
                // Keep the partial file: the next try continues from here.
                let _ = out.flush();
                return Err(format!("Download interrupted ({e}). Tap Download again to continue."));
            }
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    drop(out);
    // Without a Content-Length, the known size of the file says whether it is complete.
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let expected = if total > 0 { total } else { expected_size(name).unwrap_or(0) };
    if expected > 0 && written != expected {
        return Err("Download was incomplete. Tap Download again to continue.".into());
    }
    fs::rename(part, path).map_err(|e| e.to_string())?;
    let _ = on_progress.send(written);
    Ok(())
}

/// Cancels the download of `file`, or every download when no file is given.
#[tauri::command]
pub fn llm_cancel_download(file: Option<String>) {
    let map = downloads().lock().unwrap();
    for (f, flag) in map.iter() {
        if file.as_deref().map(|x| x == f).unwrap_or(true) {
            flag.store(true, Ordering::SeqCst);
        }
    }
}

// === Inference worker ===
// llama.cpp objects stay on one dedicated thread; commands talk to it through a channel.


/// What to load, and how.
#[derive(Clone)]
struct Setup {
    path: PathBuf,
    mmproj: Option<PathBuf>,
    n_ctx: u32,
    n_threads: i32,
}

enum Job {
    Load {
        setup: Setup,
        reply: mpsc::Sender<Result<(), String>>,
    },
    Chat {
        messages: Vec<ChatMessage>,
        params: GenParams,
        on_token: Channel<String>,
        images: Vec<Vec<u8>>,
        /// Request id (from the app), so Stop cancels only this reply.
        req_id: u64,
        /// Value of STOP_EPOCH when the request was made; "stop everything" bumps it.
        epoch: u64,
        reply: mpsc::Sender<Result<(), String>>,
    },
    Unload {
        reply: Option<mpsc::Sender<()>>,
    },
}

static WORKER: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
/// Model file (and vision file) currently in memory.
static LOADED: Mutex<Option<(PathBuf, Option<PathBuf>)>> = Mutex::new(None);

fn worker() -> mpsc::Sender<Job> {
    WORKER
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Job>();
            std::thread::Builder::new()
                .name("talkdude-llm".into())
                .stack_size(16 * 1024 * 1024)
                .spawn(move || run_worker(rx))
                .expect("spawn llm worker");
            Mutex::new(tx)
        })
        .lock()
        .unwrap()
        .clone()
}

/// Unloads the model if it is `path`, and waits so the file can be deleted (Windows locks mapped files).
fn unload_if(path: &PathBuf) {
    let loaded = LOADED.lock().unwrap().clone();
    if loaded.as_ref().map(|(m, v)| m == path || v.as_ref() == Some(path)).unwrap_or(false) {
        let (tx, rx) = mpsc::channel();
        if worker().send(Job::Unload { reply: Some(tx) }).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(60));
        }
        *LOADED.lock().unwrap() = None;
    }
}


/// Without a message for this long, the engine gives back its work memory
/// (and after three times this long, on phones, the model too).
const IDLE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 4 * 60 });

fn load(backend: &LlamaBackend, s: &Setup) -> Result<Loaded, String> {
    let params = LlamaModelParams::default();
    let model = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| LlamaModel::load_from_file(backend, &s.path, &params)))
        .map_err(|_| "The on-device engine crashed while loading the model. Try a smaller model.".to_string())?
        .map_err(|e| format!("Could not load the model: {e}. The file may be damaged; delete it and download again."))?;
    // Optional "eyes": if they fail, the model still works for text.
    let mtmd = s.mmproj.as_ref().and_then(|mp| {
        let params = MtmdContextParams {
            use_gpu: false,
            print_timings: false,
            n_threads: s.n_threads,
            media_marker: std::ffi::CString::new(mtmd_default_marker()).ok()?,
            image_min_tokens: -1,
            image_max_tokens: llm_core::image_tokens(s.n_ctx),
        };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| MtmdContext::init_from_file(&mp.to_string_lossy(), &model, &params))).ok()?.ok()
    });
    Ok(Loaded { session: None, model: Box::new(model), n_ctx: s.n_ctx, n_threads: s.n_threads, mtmd, force_snapshots: false })
}

fn run_worker(rx: mpsc::Receiver<Job>) {
    let mut backend = match LlamaBackend::init() {
        Ok(b) => b,
        Err(e) => {
            // Answer every job with the error.
            for job in rx {
                let msg = format!("Could not start the on-device engine: {e}");
                match job {
                    Job::Load { reply, .. } | Job::Chat { reply, .. } => {
                        let _ = reply.send(Err(msg.clone()));
                    }
                    Job::Unload { reply } => {
                        if let Some(r) = reply {
                            let _ = r.send(());
                        }
                    }
                }
            }
            return;
        }
    };
    backend.void_logs();
    let mut current: Option<Loaded> = None;
    // The model to load again when it was put away while nobody was chatting.
    let mut setup: Option<Setup> = None;
    let mut idle = 0;

    loop {
        let job = match rx.recv_timeout(IDLE) {
            Ok(job) => job,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Nobody is chatting: give the memory back in two steps. Phones close
                // background apps that keep a lot of it.
                idle += 1;
                if idle == 1 {
                    if let Some(l) = current.as_mut() {
                        l.session = None;
                    }
                } else if idle == 3 && cfg!(any(target_os = "android", test)) {
                    current = None;
                }
                continue;
            }
        };
        idle = 0;
        match job {
            Job::Unload { reply } => {
                current = None;
                setup = None;
                if let Some(r) = reply {
                    let _ = r.send(());
                }
            }
            Job::Load { setup: wanted, reply } => {
                // Forget the old model first, so a failed load never leaves a stale "loaded" name.
                current = None;
                setup = None;
                *LOADED.lock().unwrap() = None;
                let res = load(&backend, &wanted).map(|l| {
                    let eyes = if l.mtmd.is_some() { wanted.mmproj.clone() } else { None };
                    *LOADED.lock().unwrap() = Some((wanted.path.clone(), eyes));
                    current = Some(l);
                    setup = Some(wanted);
                });
                let _ = reply.send(res);
            }
            Job::Chat {
                messages,
                params,
                on_token,
                images,
                req_id,
                epoch,
                reply,
            } => {
                let cancelled = move || STOP_EPOCH.load(Ordering::SeqCst) != epoch || stopped().lock().unwrap().contains(&req_id);
                if current.is_none() {
                    current = setup.as_ref().and_then(|s| load(&backend, s).ok());
                }
                let res = match current.as_mut() {
                    None => Err("No on-device model is loaded.".to_string()),
                    Some(l) => {
                        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            generate(&backend, l, &messages, &params, &images, &cancelled, &on_token)
                        }));
                        match r {
                            Ok(x) => x,
                            Err(_) => Err("CRASHED".to_string()),
                        }
                    }
                };
                let res = if matches!(&res, Err(e) if e == "CRASHED") {
                    // The model state can't be trusted after a panic: load it again next time.
                    current = None;
                    setup = None;
                    *LOADED.lock().unwrap() = None;
                    Err("The on-device engine hit an error. Please try again.".to_string())
                } else {
                    res
                };
                stopped().lock().unwrap().remove(&req_id);
                let _ = reply.send(res);
            }
        }
    }
}

/// Ids of replies the user stopped.
fn stopped() -> &'static Mutex<HashSet<u64>> {
    static S: OnceLock<Mutex<HashSet<u64>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashSet::new()))
}

fn generate(
    backend: &LlamaBackend,
    l: &mut Loaded,
    messages: &[ChatMessage],
    params: &GenParams,
    images: &[Vec<u8>],
    cancelled: &dyn Fn() -> bool,
    on_token: &Channel<String>,
) -> Result<(), String> {
    llm_core::generate(backend, l, messages, params, images, cancelled, &mut |t| { let _ = on_token.send(t); })
}

/// The 64-bit Android engine is built for ARMv8.2 phones (dot-product and half-precision
/// instructions, from about 2018), which makes it several times faster. Older processors
/// would crash on those instructions, so they get a clear message instead.
#[cfg(all(target_os = "android", target_arch = "aarch64"))]
fn cpu_ok() -> Result<(), String> {
    extern "C" {
        fn getauxval(t: std::os::raw::c_ulong) -> std::os::raw::c_ulong;
    }
    const AT_HWCAP: std::os::raw::c_ulong = 16;
    const HWCAP_ASIMDHP: std::os::raw::c_ulong = 1 << 10;
    const HWCAP_ASIMDDP: std::os::raw::c_ulong = 1 << 20;
    let caps = unsafe { getauxval(AT_HWCAP) };
    if caps & HWCAP_ASIMDDP != 0 && caps & HWCAP_ASIMDHP != 0 {
        Ok(())
    } else {
        Err("This phone's processor is too old for on-device AI (it needs a 2018 or newer processor). Use Gemini or another AI provider instead.".into())
    }
}

#[cfg(not(all(target_os = "android", target_arch = "aarch64")))]
fn cpu_ok() -> Result<(), String> {
    Ok(())
}

/// How many cores the model uses. Every step waits for the slowest one, so slow
/// cores (the small ones in a phone, the second thread of a desktop core) only hold it back.
fn default_threads() -> i32 {
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    if cfg!(target_os = "android") {
        let speeds: Vec<u32> = (0..n)
            .filter_map(|i| std::fs::read_to_string(format!("/sys/devices/system/cpu/cpu{i}/cpufreq/cpuinfo_max_freq")).ok())
            .filter_map(|s| s.trim().parse().ok())
            .collect();
        return fast_cores(&speeds).unwrap_or(n.saturating_sub(2)).clamp(2, 4) as i32;
    }
    num_cpus::get_physical().min(n.saturating_sub(1)).clamp(1, 8) as i32
}

/// Cores faster than the slowest kind; None when they are all the same or unknown.
fn fast_cores(speeds: &[u32]) -> Option<usize> {
    let slowest = speeds.iter().min()?;
    Some(speeds.iter().filter(|s| *s > slowest).count()).filter(|n| *n > 0)
}

#[tauri::command]
/// Loads a model (and its "eyes"). Returns true when the eyes are loaded.
pub async fn llm_load(app: AppHandle, file: String, n_ctx: Option<u32>, mmproj: Option<String>) -> Result<bool, String> {
    cpu_ok()?;
    let path = model_path(&app, &file)?;
    if !path.exists() {
        return Err("This model is not downloaded yet.".into());
    }
    let eyes = match mmproj {
        Some(f) => {
            let p = model_path(&app, &f)?;
            if p.exists() { Some(p) } else { None }
        }
        None => None,
    };
    if LOADED.lock().unwrap().as_ref() == Some(&(path.clone(), eyes.clone())) {
        return Ok(eyes.is_some());
    }
    let (reply, rx) = mpsc::channel();
    worker()
        .send(Job::Load {
            setup: Setup { path, mmproj: eyes, n_ctx: n_ctx.unwrap_or(4096), n_threads: default_threads() },
            reply,
        })
        .map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || rx.recv().unwrap_or(Err("engine stopped".into())))
        .await
        .map_err(|e| e.to_string())??;
    Ok(LOADED.lock().unwrap().as_ref().map(|(_, v)| v.is_some()).unwrap_or(false))
}

#[tauri::command]
pub async fn llm_chat(
    messages: Vec<ChatMessage>,
    params: GenParams,
    images: Option<Vec<String>>,
    req_id: Option<u64>,
    on_token: Channel<String>,
) -> Result<(), String> {
    use base64::Engine as _;
    let images: Vec<Vec<u8>> = images
        .unwrap_or_default()
        .iter()
        .filter_map(|b| base64::engine::general_purpose::STANDARD.decode(b).ok())
        .collect();
    let (reply, rx) = mpsc::channel();
    let epoch = STOP_EPOCH.load(Ordering::SeqCst);
    worker()
        .send(Job::Chat {
            messages,
            params,
            on_token,
            images,
            req_id: req_id.unwrap_or(0),
            epoch,
            reply,
        })
        .map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || rx.recv().unwrap_or(Err("engine stopped".into())))
        .await
        .map_err(|e| e.to_string())?
}

/// Stops one reply (by its request id), or every running and queued reply when no id is given.
#[tauri::command]
pub fn llm_stop(req_id: Option<u64>) {
    match req_id {
        Some(id) => {
            let mut s = stopped().lock().unwrap();
            if s.len() > 1000 {
                s.clear();
            }
            s.insert(id);
        }
        None => {
            STOP_EPOCH.fetch_add(1, Ordering::SeqCst);
        }
    }
}

#[tauri::command]
pub fn llm_info() -> serde_json::Value {
    serde_json::json!({
        "native": true,
        "threads": default_threads(),
        "loaded": LOADED.lock().unwrap().as_ref().and_then(|(p, _)| p.file_name()).map(|f| f.to_string_lossy().to_string()),
        "vision": LOADED.lock().unwrap().as_ref().map(|(_, v)| v.is_some()).unwrap_or(false),
    })
}

/// The size a known model file should have.
fn expected_size(file: &str) -> Option<u64> {
    for m in talkdude_core::device::DEVICE_MODELS {
        if m.file() == file {
            return Some(m.size);
        }
        if m.vision_file() == Some(file) {
            return Some(m.vision_size);
        }
    }
    talkdude_app::stt::STT_MODELS.iter().find(|m| m.file == file).map(|m| m.size)
}

#[cfg(test)]
mod tests {
    #[test]
    fn counts_fast_cores() {
        let phone = |fast: usize, slow: usize| [vec![2_400_000; fast], vec![1_800_000; slow]].concat();
        assert_eq!(super::fast_cores(&phone(2, 6)), Some(2));
        assert_eq!(super::fast_cores(&phone(4, 4)), Some(4));
        assert_eq!(super::fast_cores(&phone(0, 8)), None);
        assert_eq!(super::fast_cores(&[]), None);
    }

    /// The model is put away while nobody chats and comes back by itself with the next message.
    /// QWEN_GGUF=/path/model.gguf cargo test --release idle -- --ignored
    #[test]
    #[ignore]
    fn idle_model_comes_back() {
        use super::*;
        let Ok(path) = std::env::var("QWEN_GGUF") else { return };
        let path = PathBuf::from(path);
        let (reply, rx) = mpsc::channel();
        worker().send(Job::Load { setup: Setup { path: path.clone(), mmproj: None, n_ctx: 1024, n_threads: 2 }, reply }).unwrap();
        rx.recv().unwrap().unwrap();
        let rss = || {
            let s = std::fs::read_to_string("/proc/self/status").unwrap();
            s.lines().find(|l| l.starts_with("RssAnon")).and_then(|l| l.split_whitespace().nth(1)).and_then(|n| n.parse::<u64>().ok()).unwrap() / 1024
        };
        let ask = || {
            let out = Arc::new(Mutex::new(String::new()));
            let o = out.clone();
            let on_token = Channel::<String>::new(move |b| {
                if let tauri::ipc::InvokeResponseBody::Json(j) = b {
                    o.lock().unwrap().push_str(&serde_json::from_str::<String>(&j).unwrap());
                }
                Ok(())
            });
            let (reply, rx) = mpsc::channel();
            let messages = vec![ChatMessage { role: "user".into(), content: "What is the capital of France?".into() }];
            let params = GenParams { max_tokens: Some(24), temperature: Some(0.1), ..Default::default() };
            worker().send(Job::Chat { messages, params, on_token, images: vec![], req_id: 0, epoch: STOP_EPOCH.load(Ordering::SeqCst), reply }).unwrap();
            rx.recv().unwrap().unwrap();
            let text = out.lock().unwrap().clone();
            text
        };
        assert!(ask().contains("Paris"));
        let busy = rss();
        std::thread::sleep(Duration::from_secs(5));
        let idle = rss();
        println!("memory: {busy} MB while chatting, {idle} MB after a while");
        assert!(idle + 40 < busy, "{busy} -> {idle}");
        assert_eq!(LOADED.lock().unwrap().as_ref().map(|l| l.0.clone()), Some(path));
        assert!(ask().contains("Paris"));
    }
}
