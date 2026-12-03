//! API keys. They stay in the Rust side of the app: the screen can save or
//! remove a key, but can never read one back.
//!
//! Windows and macOS: the system's own credential store (Credential Manager /
//! Keychain). Android and Linux: a file in the app's private data folder that
//! other apps cannot read (owner-only permissions).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
const SERVICE: &str = "io.github.ariastiadi.talkdude";

pub struct Secrets {
    file: PathBuf,
    lock: Mutex<()>,
}

impl Secrets {
    pub fn new(dir: PathBuf) -> Self {
        Secrets { file: dir.join("keys.json"), lock: Mutex::new(()) }
    }

    fn read_file(&self) -> BTreeMap<String, String> {
        std::fs::read_to_string(&self.file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn write_file(&self, map: &BTreeMap<String, String>) -> Result<(), String> {
        let json = serde_json::to_string(map).map_err(|e| e.to_string())?;
        let tmp = self.file.with_extension("tmp");
        write_private(&tmp, json.as_bytes())?;
        std::fs::rename(&tmp, &self.file).map_err(|e| format!("Could not save the key: {e}"))
    }

    pub fn get(&self, provider_id: &str) -> Option<String> {
        let _g = self.lock.lock().ok()?;
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        if let Ok(e) = keyring::Entry::new(SERVICE, provider_id) {
            if let Ok(k) = e.get_password() {
                return Some(k);
            }
        }
        self.read_file().get(provider_id).cloned()
    }

    #[allow(dead_code)]
    pub fn has(&self, provider_id: &str) -> bool {
        self.get(provider_id).map(|k| !k.is_empty()).unwrap_or(false)
    }

    /// Saves a key; an empty key removes it.
    pub fn set(&self, provider_id: &str, key: &str) -> Result<(), String> {
        let _g = self.lock.lock().map_err(|_| "busy".to_string())?;
        let mut map = self.read_file();
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            if let Ok(e) = keyring::Entry::new(SERVICE, provider_id) {
                let stored = if key.is_empty() {
                    matches!(e.delete_credential(), Ok(()) | Err(keyring::Error::NoEntry))
                } else {
                    e.set_password(key).is_ok()
                };
                if stored {
                    // Never keep a second copy in the file.
                    if map.remove(provider_id).is_some() {
                        self.write_file(&map)?;
                    }
                    return Ok(());
                }
                // The new key goes to the file; an older one in the store would hide it.
                let _ = e.delete_credential();
            }
        }
        if key.is_empty() {
            map.remove(provider_id);
        } else {
            map.insert(provider_id.to_string(), key.to_string());
        }
        self.write_file(&map)
    }
}

#[cfg(unix)]
fn write_private(path: &std::path::Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("Could not save the key: {e}"))?;
    f.write_all(data).map_err(|e| format!("Could not save the key: {e}"))
}

#[cfg(not(unix))]
fn write_private(path: &std::path::Path, data: &[u8]) -> Result<(), String> {
    std::fs::write(path, data).map_err(|e| format!("Could not save the key: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_read_remove() {
        let dir = std::env::temp_dir().join(format!("td-secrets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Secrets::new(dir.clone());
        assert!(!s.has("groq"));
        s.set("groq", "gsk_123").unwrap();
        assert_eq!(s.get("groq").as_deref(), Some("gsk_123"));
        assert!(s.has("groq"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("keys.json")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        s.set("groq", "").unwrap();
        assert!(!s.has("groq"));
        std::fs::remove_dir_all(dir).ok();
    }
}
