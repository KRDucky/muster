//! Muster desktop shell. The webview never talks to a server origin directly:
//! HTTP and WebSocket traffic goes through the Rust transport commands, and
//! credentials live in the OS keychain through the secrets commands.

mod secrets;
mod transport_cmd;
mod tray;

use tauri::Manager;

/// Keeps every webview on the app: a clicked link to another site is refused
/// rather than loaded into a window that has no address bar.
fn navigation_guard() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("navigation-guard")
        .on_navigation(|webview, url| {
            let dev_url = webview.config().build.dev_url.as_ref();
            let dev_url = dev_url.filter(|_| tauri::is_dev()).map(|url| url.as_str());
            muster_transport::is_app_navigation(url.as_str(), dev_url)
        })
        .build()
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(navigation_guard())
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
