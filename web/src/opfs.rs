//! Model files in the browser's private file storage (OPFS, "models" folder).

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};

use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    FileSystemDirectoryHandle, FileSystemFileHandle, FileSystemGetDirectoryOptions, FileSystemGetFileOptions,
    FileSystemReadWriteOptions, FileSystemSyncAccessHandle,
};

thread_local! {
    /// File sizes, kept up to date by downloads and deletes.
    static SIZES: RefCell<HashMap<String, u64>> = RefCell::new(HashMap::new());
}

fn js_err(e: JsValue) -> String {
    e.as_string()
        .or_else(|| js_sys::Reflect::get(&e, &"message".into()).ok().and_then(|m| m.as_string()))
        .unwrap_or_else(|| "storage error".into())
}

/// Only plain model file names (no paths).
pub fn valid_name(file: &str) -> bool {
    (file.ends_with(".gguf") || file.ends_with(".safetensors"))
        && !file.contains('/')
        && !file.contains('\\')
        && !file.contains("..")
        && !file.is_empty()
}

pub async fn models_dir() -> Result<FileSystemDirectoryHandle, String> {
    let g: web_sys::WorkerGlobalScope = js_sys::global().unchecked_into();
    let root: FileSystemDirectoryHandle = JsFuture::from(g.navigator().storage().get_directory()).await.map_err(js_err)?.unchecked_into();
    let opts = FileSystemGetDirectoryOptions::new();
    opts.set_create(true);
    let d = JsFuture::from(root.get_directory_handle_with_options("models", &opts)).await.map_err(js_err)?;
    Ok(d.unchecked_into())
}

pub async fn file_handle(name: &str, create: bool) -> Result<FileSystemFileHandle, String> {
    if !valid_name(name) {
        return Err("Invalid model file name".into());
    }
    let dir = models_dir().await?;
    let opts = FileSystemGetFileOptions::new();
    opts.set_create(create);
    let h = JsFuture::from(dir.get_file_handle_with_options(name, &opts)).await.map_err(js_err)?;
    Ok(h.unchecked_into())
}

pub async fn sync_handle(name: &str, create: bool) -> Result<FileSystemSyncAccessHandle, String> {
    let fh = file_handle(name, create).await?;
    let h = JsFuture::from(fh.create_sync_access_handle()).await.map_err(js_err)?;
    Ok(h.unchecked_into())
}

/// Reads the sizes of all model files once at start.
pub async fn scan() {
    let Ok(dir) = models_dir().await else { return };
    let Ok(values) = js_sys::Reflect::get(&dir, &"values".into()).and_then(|f| f.dyn_into::<js_sys::Function>()) else { return };
    let Ok(iter) = values.call0(&dir) else { return };
    let Ok(next) = js_sys::Reflect::get(&iter, &"next".into()).and_then(|f| f.dyn_into::<js_sys::Function>()) else { return };
    loop {
        let Ok(p) = next.call0(&iter) else { break };
        let Ok(r) = JsFuture::from(js_sys::Promise::from(p)).await else { break };
        if js_sys::Reflect::get(&r, &"done".into()).ok().and_then(|d| d.as_bool()).unwrap_or(true) {
            break;
        }
        let Ok(h) = js_sys::Reflect::get(&r, &"value".into()) else { break };
        let Ok(fh) = h.dyn_into::<FileSystemFileHandle>() else { continue };
        let name = fh.name();
        if let Ok(file) = JsFuture::from(fh.get_file()).await {
            let file: web_sys::File = file.unchecked_into();
            set_size(&name, file.size() as u64);
        }
    }
}

pub fn size(name: &str) -> u64 {
    SIZES.with(|s| s.borrow().get(name).copied().unwrap_or(0))
}

pub fn set_size(name: &str, n: u64) {
    SIZES.with(|s| {
        s.borrow_mut().insert(name.to_string(), n);
    });
}

pub async fn delete(name: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err("Invalid model file name".into());
    }
    let dir = models_dir().await?;
    // A download that is stopping may still hold the file for a moment.
    let mut removed = false;
    for _ in 0..15 {
        match JsFuture::from(dir.remove_entry(name)).await {
            Ok(_) => {
                removed = true;
                break;
            }
            Err(e) => {
                let missing = js_sys::Reflect::get(&e, &"name".into()).ok().and_then(|n| n.as_string()).as_deref() == Some("NotFoundError");
                if missing {
                    removed = true;
                    break;
                }
                talkdude_core::net::sleep(std::time::Duration::from_millis(200)).await;
            }
        }
    }
    SIZES.with(|s| {
        s.borrow_mut().remove(name);
    });
    if removed { Ok(()) } else { Err("The model file is still in use. Try again in a moment.".into()) }
}

/// Reads a whole file.
pub async fn read_all(name: &str) -> Result<Vec<u8>, String> {
    let h = sync_handle(name, false).await?;
    let mut r = SyncReader::new(h)?;
    let mut out = Vec::with_capacity(r.size as usize);
    r.read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Read + Seek over an OPFS file, without loading it all into memory.
pub struct SyncReader {
    h: FileSystemSyncAccessHandle,
    pos: u64,
    pub size: u64,
}

impl SyncReader {
    pub fn new(h: FileSystemSyncAccessHandle) -> Result<Self, String> {
        let size = h.get_size().map_err(js_err)? as u64;
        Ok(SyncReader { h, pos: 0, size })
    }
}

impl Drop for SyncReader {
    fn drop(&mut self) {
        self.h.close();
    }
}

impl Read for SyncReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.size || buf.is_empty() {
            return Ok(0);
        }
        let opts = FileSystemReadWriteOptions::new();
        opts.set_at(self.pos as f64);
        let n = self
            .h
            .read_with_u8_array_and_options(buf, &opts)
            .map_err(|e| std::io::Error::other(js_err(e)))? as usize;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for SyncReader {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let p = match to {
            SeekFrom::Start(p) => p as i64,
            SeekFrom::End(d) => self.size as i64 + d,
            SeekFrom::Current(d) => self.pos as i64 + d,
        };
        if p < 0 {
            return Err(std::io::Error::other("seek before start"));
        }
        self.pos = p as u64;
        Ok(self.pos)
    }
}

/// Writes at a position.
pub fn write_at(h: &FileSystemSyncAccessHandle, at: u64, data: &[u8]) -> Result<(), String> {
    let opts = FileSystemReadWriteOptions::new();
    opts.set_at(at as f64);
    h.write_with_u8_array_and_options(data, &opts).map_err(js_err)?;
    Ok(())
}
