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
        let _ = (app, mime);
        let dir = dirs_download().ok_or("No Downloads folder found.")?;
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
