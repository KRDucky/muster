//! Muster desktop shell. The webview never talks to a server origin directly:
//! HTTP and WebSocket traffic goes through the Rust transport commands, and
//! credentials live in the OS keychain through the secrets commands.

mod secrets;
mod transport_cmd;
mod tray;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .manage(transport_cmd::TransportState::new())
        .invoke_handler(tauri::generate_handler![
            secrets::secret_get,
            secrets::secret_set,
            secrets::secret_remove,
            transport_cmd::http_request,
            transport_cmd::http_cancel,
            transport_cmd::ws_open,
            transport_cmd::ws_send,
            transport_cmd::ws_close,
            tray::tray_set_badge,
            tray::tray_set_voice,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
