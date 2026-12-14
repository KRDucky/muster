//! Muster desktop shell. The webview never talks to a server origin directly:
//! HTTP and WebSocket traffic goes through the Rust transport commands, and
//! credentials live in the OS keychain through the secrets commands.

mod secrets;
mod transport_cmd;
mod tray;

use std::sync::Mutex;
use std::time::Instant;

use muster_transport::{
    navigation_decision, new_window_decision, returns_to_app, Navigation, OpenThrottle,
};
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{Emitter, Url, WebviewWindowBuilder};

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
            // target=_blank / window.open links open in the system browser. The
            // page-load hook sees the main frame only, so a main frame that still
            // ends up on another page (a stream player on macOS/Linux) goes back.
            let dev_url = app
                .config()
                .build
                .dev_url
                .clone()
                .filter(|_| tauri::is_dev());
            let dev_url_new = dev_url.clone();
            let dev_url_load = dev_url.clone();
            // Where the bundled app is served (tauri.conf.json: no useHttpsScheme).
            let app_url = dev_url.clone().unwrap_or_else(|| {
                let bundled = if cfg!(windows) {
                    "http://tauri.localhost/"
                } else {
                    "tauri://localhost/"
                };
                Url::parse(bundled).expect("app url")
            });
            let throttle = Mutex::new(OpenThrottle::default());
            let handle = app.handle().clone();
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
                    let allowed = || {
                        throttle
                            .lock()
                            .is_ok_and(|mut t| t.try_open(Instant::now()))
                    };
                    if open
                        && allowed()
                        && tauri_plugin_opener::open_url(url.as_str(), None::<&str>).is_err()
                    {
                        // Fixed text: the URL or error may carry tokens.
                        eprintln!("muster: could not open a link in the system browser");
                        let _ = handle.emit(
                            "desktop-link-open-failed",
                            serde_json::json!({ "url": url.as_str() }),
                        );
                    }
                    NewWindowResponse::Deny
                })
                .on_page_load(move |window, payload| {
                    let dev_url = dev_url_load.as_ref().map(Url::as_str);
                    if payload.event() == PageLoadEvent::Started
                        && returns_to_app(payload.url().as_str(), dev_url)
                        && window.navigate(app_url.clone()).is_err()
                    {
                        eprintln!("muster: could not return the window to the app");
                    }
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
