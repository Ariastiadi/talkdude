mod app;
mod llm;
mod llm_core;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init());

    // android-fs uses MediaStore for public writes, bypassing scoped storage
    // restrictions that block std::fs on API 29+.
    #[cfg(target_os = "android")]
    {
        builder = builder.plugin(tauri_plugin_android_fs::init());
    }

    builder
        .setup(|app| {
            app::init(app.handle())?;
            let mut window_builder = tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::App("index.html".into()),
            );

            #[cfg(desktop)]
            {
                window_builder = window_builder
                    .title("talkdude")
                    .inner_size(1024.0, 700.0)
                    .min_inner_size(360.0, 480.0)
                    .visible(false);
            }

            let window = window_builder.build().expect("failed to build main window");

            // Linux (WebKitGTK) turns the microphone and camera off unless asked.
            #[cfg(target_os = "linux")]
            {
                let _ = window.with_webview(|wv| {
                    use webkit2gtk::glib::object::Cast;
                    use webkit2gtk::{PermissionRequestExt, SettingsExt, WebViewExt};
                    let view = wv.inner();
                    if let Some(settings) = WebViewExt::settings(&view) {
                        settings.set_enable_media_stream(true);
                    }
                    view.connect_permission_request(|_, req| {
                        if req.downcast_ref::<webkit2gtk::UserMediaPermissionRequest>().is_some() {
                            req.allow();
                            true
                        } else {
                            false
                        }
                    });
                });
            }

            // The screen shows the window once its theme is known; if it never
            // gets that far, show it anyway so the app doesn't seem dead.
            #[cfg(desktop)]
            {
                let w = window.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(4));
                    if !w.is_visible().unwrap_or(true) {
                        let _ = w.show();
                    }
                });
            }
            #[cfg(not(desktop))]
            let _ = window;

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // The screen only manages model files; loading and chatting go through td_chat.
            llm::llm_delete,
            llm::llm_download,
            llm::llm_cancel_download,
            app::td_providers,
            app::td_provider_save,
            app::td_provider_delete,
            app::td_provider_models,
            app::td_settings,
            app::td_settings_save,
            app::td_persona,
            app::td_persona_save,
            app::td_conversations,
            app::td_messages,
            app::td_conversation_create,
            app::td_conversation_rename,
            app::td_conversation_model,
            app::td_conversation_pin,
            app::td_conversation_delete,
            app::td_conversations_delete_all,
            app::td_message_add,
            app::td_message_edit,
            app::td_message_branch,
            app::td_conversation_branch,
            app::td_conversation_title,
            app::td_conversations_archive,
            app::td_chat_memory_add,
            app::td_conversation_tools,
            app::td_gemini_upload_start,
            app::td_gemini_upload_chunk,
            app::td_gemini_upload_cancel,
            app::td_chat_memory_remove,
            app::td_import_v1_extras,
            app::td_chat_stop,
            app::td_message_variant,
            app::td_message_set_text,
            app::td_export_chat,
            app::td_backup,
            app::td_save_file,
            app::td_restore,
            app::td_character_import,
            app::td_character_export,
            app::td_extract,
            app::td_notes,
            app::td_note_add,
            app::td_note_update,
            app::td_note_delete,
            app::td_notes_clear,
            app::td_characters,
            app::td_character_save,
            app::td_character_delete,
            app::td_device_models,
            app::td_import_v1,
            app::td_chat,
            app::stt::td_stt_models,
            app::stt::td_transcribe,
            app::stt::td_transcribe_stop,
            app::stt::td_stt_unload,
        ])
        .run(context())
        .expect("error while running tauri application");
}

/// The app's configuration. WebViews before 97 don't know 'wasm-unsafe-eval' and would refuse
/// to start the screen; only they get the older, wider word for it.
fn context() -> tauri::Context<tauri::Wry> {
    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    #[cfg(target_os = "android")]
    if std::env::var("TALKDUDE_WEBVIEW").ok().and_then(|v| v.parse::<u32>().ok()).is_some_and(|v| v < 97) {
        use tauri::utils::config::{Csp, CspDirectiveSources};
        if let Some(Csp::DirectiveMap(csp)) = &mut context.config_mut().app.security.csp {
            csp.insert("script-src".into(), CspDirectiveSources::Inline("'self' 'unsafe-eval'".into()));
        }
    }
    context
}
