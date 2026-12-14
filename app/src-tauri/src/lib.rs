//! Muster desktop shell. The webview never talks to a server origin directly:
//! HTTP and WebSocket traffic goes through the Rust transport commands, and
//! credentials live in the OS keychain through the secrets commands.

mod secrets;
mod transport_cmd;
mod tray;

use muster_transport::{navigation_decision, new_window_decision, Navigation};
use tauri::webview::NewWindowResponse;
use tauri::{Url, WebviewWindowBuilder};

/// Hands `url` to the system browser or mail client when the decision says so.
/// Returns whether the app window may load it.
fn follow(decision: Navigation, url: &Url) -> bool {
    if decision == Navigation::OpenExternally {
        let _ = tauri_plugin_opener::open_url(url.as_str(), None::<&str>);
    }
    decision == Navigation::Allow
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .setup(|app| {
            // The main window is built here ("create": false in tauri.conf.json)
            // because only a window builder takes a new-window handler. The window
            // has no address bar, so it only ever shows the app; outside links
            // (clicked or target=_blank) open in the system browser.
            let dev_url = app
                .config()
                .build
                .dev_url
                .clone()
                .filter(|_| tauri::is_dev());
            let dev_url_new = dev_url.clone();
            let config = app
                .config()
                .app
                .windows
                .iter()
                .find(|window| window.label == "main")
                .expect("main window in tauri.conf.json");
            WebviewWindowBuilder::from_config(app.handle(), config)?
                .on_navigation(move |url| {
                    let dev_url = dev_url.as_ref().map(Url::as_str);
                    follow(navigation_decision(url.as_str(), dev_url), url)
                })
                .on_new_window(move |url, _features| {
                    let dev_url = dev_url_new.as_ref().map(Url::as_str);
                    follow(new_window_decision(url.as_str(), dev_url), &url);
                    NewWindowResponse::Deny
                })
                .build()?;
            Ok(())
        })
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
