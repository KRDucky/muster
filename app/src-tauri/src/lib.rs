//! Muster desktop shell. The webview never talks to a server origin directly:
//! HTTP and WebSocket traffic goes through the Rust transport commands, and
//! credentials live in the OS keychain through the secrets commands.

mod secrets;
mod transport_cmd;
mod tray;

use std::sync::Mutex;
use std::time::Instant;

use muster_transport::{navigation_decision, new_window_decision, Navigation, OpenThrottle};
use tauri::webview::NewWindowResponse;
use tauri::{Url, WebviewWindowBuilder};

/// Whether wry's navigation hook also reports iframe loads (WebKitGTK and WKWebView
/// do, with only the URL; WebView2 reports main-frame navigations only).
const NAVIGATION_REPORTS_SUBFRAMES: bool = !cfg!(windows);

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .setup(|app| {
            // The main window is built here ("create": false in tauri.conf.json)
            // because only a window builder takes a new-window handler. The window
            // has no address bar, so it only ever shows the app. Navigations (which
            // also fire for iframes and redirects) never open anything; outside
            // target=_blank / window.open links open in the system browser.
            let dev_url = app
                .config()
                .build
                .dev_url
                .clone()
                .filter(|_| tauri::is_dev());
            let dev_url_new = dev_url.clone();
            let throttle = Mutex::new(OpenThrottle::default());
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
                    navigation_decision(url.as_str(), dev_url, NAVIGATION_REPORTS_SUBFRAMES)
                        == Navigation::Allow
                })
                .on_new_window(move |url, _features| {
                    let dev_url = dev_url_new.as_ref().map(Url::as_str);
                    let open =
                        new_window_decision(url.as_str(), dev_url) == Navigation::OpenExternally;
                    if open
                        && throttle
                            .lock()
                            .is_ok_and(|mut t| t.try_open(Instant::now()))
                    {
                        let _ = tauri_plugin_opener::open_url(url.as_str(), None::<&str>);
                    }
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
