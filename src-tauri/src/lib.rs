mod app;
mod llm;
mod llm_core;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_http::init())
        .plugin(tauri_plugin_fs::init());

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

            window_builder
                .build()
                .expect("failed to build main window");

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            llm::llm_list,
            llm::llm_delete,
            llm::llm_download,
            llm::llm_cancel_download,
            llm::llm_import_chunk,
            llm::llm_load,
            llm::llm_chat,
            llm::llm_stop,
            llm::llm_info,
            app::td_providers,
            app::td_provider_save,
            app::td_provider_delete,
            app::td_provider_models,
            app::td_settings,
            app::td_settings_save,
            app::td_conversations,
            app::td_messages,
            app::td_conversation_create,
            app::td_conversation_rename,
            app::td_conversation_model,
            app::td_conversation_delete,
            app::td_message_add,
            app::td_messages_truncate,
            app::td_chat,
            app::td_chat_stop,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
