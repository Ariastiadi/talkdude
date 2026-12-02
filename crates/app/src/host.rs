//! What the app backend needs from the platform it runs on: the Tauri app
//! (Windows, macOS, Linux, Android) or the browser version (Edge).

use std::future::Future;

use tokio::sync::watch;

use talkdude_core::device::DeviceModel;
use talkdude_core::{FileText, Message, StreamEvent, Turn};

use crate::run::RunResult;

/// `Send` natively (Tauri runs commands on many threads); nothing in the browser.
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSend: Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send + ?Sized> MaybeSend for T {}
#[cfg(target_arch = "wasm32")]
pub trait MaybeSend {}
#[cfg(target_arch = "wasm32")]
impl<T: ?Sized> MaybeSend for T {}

#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSync: Sync {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Sync + ?Sized> MaybeSync for T {}
#[cfg(target_arch = "wasm32")]
pub trait MaybeSync {}
#[cfg(target_arch = "wasm32")]
impl<T: ?Sized> MaybeSync for T {}

/// Where streamed pieces of an answer go.
#[cfg(not(target_arch = "wasm32"))]
pub type Emit = Box<dyn FnMut(StreamEvent) + Send>;
#[cfg(target_arch = "wasm32")]
pub type Emit = Box<dyn FnMut(StreamEvent)>;

/// One answer from the on-device engine.
pub struct DeviceJob {
    pub model: &'static DeviceModel,
    pub system: String,
    /// The chat so far (for pictures in the newest message).
    pub messages: Vec<Message>,
    pub turns: Vec<Turn>,
    /// Thinking models think first.
    pub think: bool,
}

pub trait Host: MaybeSend + MaybeSync + 'static {
    /// The saved API key of a provider.
    fn secret(&self, provider_id: &str) -> Option<String>;
    /// Saves a key ("" removes it).
    fn set_secret(&self, provider_id: &str, key: &str) -> Result<(), String>;
    fn has_secret(&self, provider_id: &str) -> bool {
        self.secret(provider_id).map(|k| !k.is_empty()).unwrap_or(false)
    }
    /// Size of a downloaded model file (0 when missing).
    fn model_size(&self, file: &str) -> u64;
    /// Phones get smaller limits.
    fn is_phone(&self) -> bool {
        false
    }
    /// On-device models this platform can run.
    fn device_models(&self) -> Vec<&'static DeviceModel> {
        talkdude_core::device::DEVICE_MODELS.iter().collect()
    }
    /// Runs work in the background.
    fn spawn(&self, work: impl Future<Output = ()> + MaybeSend + 'static);
    /// Saves a file for the user (Downloads). Returns where.
    fn save_file(&self, name: String, bytes: Vec<u8>, mime: String) -> impl Future<Output = Result<String, String>> + MaybeSend;
    /// Writes an answer with an on-device model. Ends without `Done` (the caller sends it).
    fn run_device(&self, job: DeviceJob, cancel: watch::Receiver<bool>, emit: Emit) -> impl Future<Output = ()> + MaybeSend;
    /// Runs JavaScript from an answer in the sandbox.
    fn run_js(&self, code: String) -> impl Future<Output = RunResult> + MaybeSend;
    /// Reads an attached document.
    fn extract(&self, name: String, bytes: Vec<u8>) -> impl Future<Output = Result<FileText, String>> + MaybeSend;
}
