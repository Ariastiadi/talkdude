//! Saving files for the user (chat export, backup, character cards).

use tauri::AppHandle;

/// Saves a file in the Downloads folder (Android: Download/talkdude). Returns where.
pub async fn save_file(app: &AppHandle, name: &str, bytes: Vec<u8>, mime: &str) -> Result<String, String> {
    #[cfg(target_os = "android")]
    {
        use tauri_plugin_android_fs::{AndroidFsExt, PublicGeneralPurposeDir};
        let app = app.clone();
        let (name, mime) = (name.to_string(), mime.to_string());
        return tauri::async_runtime::spawn_blocking(move || {
            let api = app.android_fs();
            let ps = api.public_storage();
            let _ = ps.request_permission();
            let uri = ps
                .create_new_file(None, PublicGeneralPurposeDir::Download, format!("talkdude/{name}"), Some(mime.as_str()))
                .map_err(|e| format!("Could not save the file: {e}"))?;
            api.write(&uri, &bytes).map_err(|e| format!("Could not save the file: {e}"))?;
            let _ = ps.scan(&uri);
            Ok(format!("Download/talkdude/{name}"))
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "android"))]
    {
        use tauri::Manager;
        let _ = mime;
        // The real Downloads folder (it may have moved, e.g. to OneDrive, or have a translated name).
        let dir = app.path().download_dir().ok().or_else(dirs_download).ok_or("No Downloads folder found.")?;
        let name = &safe_windows_name(name);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), format!(".{e}")),
            None => (name.to_string(), String::new()),
        };
        let mut path = dir.join(name);
        let mut n = 1;
        while path.exists() {
            path = dir.join(format!("{stem} ({n}){ext}"));
            n += 1;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("Could not save the file: {e}"))?;
        Ok(path.display().to_string())
    }
}

#[cfg(not(target_os = "android"))]
fn dirs_download() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(std::path::PathBuf::from)?;
    Some(home.join("Downloads"))
}

/// Windows refuses names like "CON.md" or "nul.json" (they are devices).
#[cfg(not(target_os = "android"))]
fn safe_windows_name(name: &str) -> String {
    let stem = name.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
    if reserved { format!("talkdude-{name}") } else { name.to_string() }
}
