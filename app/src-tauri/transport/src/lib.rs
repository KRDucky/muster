//! Checks for the desktop HTTP and WebSocket commands.
//! The Tauri crate applies these before it touches the network or the keychain.
//! Error text from here is fixed. It never echoes a URL, a header, or a secret.

use std::time::Duration;

use url::Url;

pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
pub const MAX_SECRET_BYTES: usize = 8 * 1024;
pub const MIN_RECONNECT_BACKOFF: Duration = Duration::from_millis(250);
pub const MAX_RECONNECT_BACKOFF: Duration = Duration::from_secs(30);

const MAX_HEADER_NAME: usize = 64;
const MAX_HEADER_VALUE: usize = 8 * 1024;
const MAX_HEADERS: usize = 40;

#[derive(Debug, PartialEq, Eq)]
pub enum TransportReject {
    InvalidUrl,
    UnsupportedMethod,
    InvalidHeader,
    BodyNotAllowed,
    BodyTooLarge,
    InvalidSecretKey,
    SecretTooLarge,
    InvalidId,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CheckedRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

pub fn check_http_request(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
) -> Result<CheckedRequest, TransportReject> {
    let method = canonical_method(method)?;
    let url = canonical_http_url(url)?;
    if body.is_some() && matches!(method.as_str(), "GET" | "HEAD") {
        return Err(TransportReject::BodyNotAllowed);
    }
    let body = match body {
        Some(text) if text.len() > MAX_BODY_BYTES => return Err(TransportReject::BodyTooLarge),
        Some(text) => Some(text.to_owned()),
        None => None,
    };
    Ok(CheckedRequest {
        method,
        url,
        headers: filter_headers(headers)?,
        body,
    })
}

pub fn check_websocket_url(url: &str) -> Result<String, TransportReject> {
    let parsed = parse_url(url)?;
    if !matches!(parsed.scheme(), "ws" | "wss") {
        return Err(TransportReject::InvalidUrl);
    }
    Ok(parsed.to_string())
}

pub fn validate_secret_key(key: &str) -> Result<(), TransportReject> {
    if key.is_empty() || key.len() > 128 || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(TransportReject::InvalidSecretKey);
    }
    Ok(())
}

pub fn validate_secret_value(value: &str) -> Result<(), TransportReject> {
    if value.is_empty() || value.len() > MAX_SECRET_BYTES {
        return Err(TransportReject::SecretTooLarge);
    }
    Ok(())
}

pub fn validate_request_id(id: &str) -> Result<(), TransportReject> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
    {
        return Err(TransportReject::InvalidId);
    }
    Ok(())
}

/// Replaces any supplied secret and drops oversized text.
/// Secrets shorter than 8 characters are left alone so a short error word is not wiped.
pub fn redact(message: &str, secrets: &[&str]) -> String {
    let mut text = message.to_owned();
    for secret in secrets {
        if secret.len() >= 8 {
            text = text.replace(secret, "[redacted]");
        }
    }
    if text.chars().count() > 180 {
        return "request failed".to_owned();
    }
    text
}

pub fn reject_message(reject: &TransportReject) -> &'static str {
    match reject {
        TransportReject::InvalidUrl => "invalid url",
        TransportReject::UnsupportedMethod => "unsupported method",
        TransportReject::InvalidHeader => "invalid header",
        TransportReject::BodyNotAllowed => "this method does not take a body",
        TransportReject::BodyTooLarge => "body is too large",
        TransportReject::InvalidSecretKey => "invalid secret key",
        TransportReject::SecretTooLarge => "secret is too large",
        TransportReject::InvalidId => "invalid request id",
    }
}

fn canonical_method(method: &str) -> Result<String, TransportReject> {
    let method = method.trim().to_ascii_uppercase();
    if matches!(
        method.as_str(),
        "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE"
    ) {
        Ok(method)
    } else {
        Err(TransportReject::UnsupportedMethod)
    }
}

fn canonical_http_url(url: &str) -> Result<String, TransportReject> {
    let parsed = parse_url(url)?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(TransportReject::InvalidUrl);
    }
    Ok(parsed.to_string())
}

fn parse_url(url: &str) -> Result<Url, TransportReject> {
    if url.len() > 2048
        || url
            .chars()
            .any(|character| character.is_whitespace() || character == '#' || character == '\\')
    {
        return Err(TransportReject::InvalidUrl);
    }
    let parsed = Url::parse(url).map_err(|_| TransportReject::InvalidUrl)?;
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.host_str().is_none() {
        return Err(TransportReject::InvalidUrl);
    }
    Ok(parsed)
}

fn filter_headers(headers: &[(String, String)]) -> Result<Vec<(String, String)>, TransportReject> {
    if headers.len() > MAX_HEADERS {
        return Err(TransportReject::InvalidHeader);
    }
    let mut kept = Vec::with_capacity(headers.len());
    for (name, value) in headers {
        if !valid_header_name(name) || !valid_header_value(value) {
            return Err(TransportReject::InvalidHeader);
        }
        if DROP_HEADERS
            .iter()
            .any(|dropped| name.eq_ignore_ascii_case(dropped))
        {
            continue;
        }
        kept.push((name.to_owned(), value.to_owned()));
    }
    Ok(kept)
}

const DROP_HEADERS: &[&str] = &[
    "host",
    "connection",
    "content-length",
    "transfer-encoding",
    "cookie",
    "set-cookie",
    "proxy-authorization",
    "te",
    "upgrade",
];

fn valid_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_HEADER_NAME
        && name.bytes().all(|byte| {
            matches!(byte, b'!' | b'#'..=b'\'' | b'*' | b'+' | b'-' | b'.' | b'0'..=b'9'
                | b'A'..=b'Z' | b'^'..=b'z' | b'|' | b'~')
        })
}

fn valid_header_value(value: &str) -> bool {
    value.len() <= MAX_HEADER_VALUE
        && value
            .bytes()
            .all(|byte| byte == b'\t' || (0x20..=0x7e).contains(&byte))
}

/// Stream players the CSP allows as frames (tauri.conf.json frame-src). macOS and
/// Linux ask the navigation check about iframe loads too, so they must pass.
const EMBED_HOSTS: &[&str] = &[
    "player.twitch.tv",
    "www.youtube-nocookie.com",
    "player.kick.com",
];

/// What the desktop shell does with a URL the webview wants to load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Navigation {
    /// Load it in the app window.
    Allow,
    /// Hand it to the system browser or mail client (new windows only).
    OpenExternally,
    /// Do nothing.
    Block,
}

/// Schemes the system may open for the user. Never javascript:, data:, file: or the like.
const EXTERNAL_SCHEMES: &[&str] = &["http", "https", "mailto"];

/// A navigation in the app window: only the app and its blob downloads load there.
/// The window has no address bar, so an outside page would pass for the app.
/// `reports_subframes` is whether the platform's hook also reports iframe loads with
/// only the URL (WebKitGTK, WKWebView; not WebView2): then the stream players must
/// pass too, or their embeds never load. Never `OpenExternally`: iframe loads and
/// redirects must not open browser tabs on their own.
pub fn navigation_decision(
    url: &str,
    dev_url: Option<&str>,
    reports_subframes: bool,
) -> Navigation {
    if is_app_navigation(url, dev_url, reports_subframes) {
        Navigation::Allow
    } else {
        Navigation::Block
    }
}

/// Whether the main frame, having started to load `main_frame_url`, must be sent
/// back to the app. The page-load hook reports the main frame only, so unlike
/// `navigation_decision` it can refuse the stream players on every platform
/// without touching their iframes.
pub fn returns_to_app(main_frame_url: &str, dev_url: Option<&str>) -> bool {
    !is_app_navigation(main_frame_url, dev_url, false)
}

/// A new window (`target=_blank`, `window.open`). The shell never opens one; outside
/// web and mail links go to the system, and the app's own pages are ignored.
pub fn new_window_decision(url: &str, dev_url: Option<&str>) -> Navigation {
    if is_app_navigation(url, dev_url, false) {
        Navigation::Block
    } else {
        external_or_block(url)
    }
}

fn external_or_block(url: &str) -> Navigation {
    match Url::parse(url) {
        Ok(parsed) if EXTERNAL_SCHEMES.contains(&parsed.scheme()) => Navigation::OpenExternally,
        _ => Navigation::Block,
    }
}

/// The bundled app, the dev server (`dev_url`, debug builds only), its own blob
/// downloads, and with `embeds` the stream players.
fn is_app_navigation(url: &str, dev_url: Option<&str>, embeds: bool) -> bool {
    if matches!(url, "about:blank" | "about:srcdoc") {
        return true;
    }
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let target = match parsed.scheme() {
        "blob" => match Url::parse(parsed.path()) {
            Ok(inner) => inner,
            Err(_) => return false,
        },
        _ => parsed,
    };
    let host = target.host_str();
    match target.scheme() {
        "tauri" => host == Some("localhost") && target.port().is_none(),
        "http" | "https" if host == Some("tauri.localhost") => target.port().is_none(),
        "https" if embeds && host.is_some_and(|host| EMBED_HOSTS.contains(&host)) => {
            target.port().is_none()
        }
        "http" | "https" => dev_url
            .and_then(|dev| Url::parse(dev).ok())
            .is_some_and(|dev| dev.origin() == target.origin()),
        _ => false,
    }
}

/// The wait before reconnecting after a drop: the minimum again when that
/// connection had stayed ready for at least the longest backoff, otherwise the
/// current (growing) one, so a server that closes right after `ready` is not hammered.
pub fn reconnect_wait(backoff: Duration, ready_for: Duration) -> Duration {
    if ready_for >= MAX_RECONNECT_BACKOFF {
        MIN_RECONNECT_BACKOFF
    } else {
        backoff
    }
}

/// Shortest gap between two URLs handed to the system browser.
pub const MIN_OPEN_INTERVAL: Duration = Duration::from_secs(1);

/// Drops an external open that comes less than `MIN_OPEN_INTERVAL` after the
/// last one, so a page cannot flood the desktop with browser tabs.
#[derive(Default)]
pub struct OpenThrottle {
    last: Option<std::time::Instant>,
}

impl OpenThrottle {
    pub fn try_open(&mut self, now: std::time::Instant) -> bool {
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < MIN_OPEN_INTERVAL)
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

/// In-flight HTTP calls keyed by client id. Each call gets a token. Cleanup
/// removes only that token, so a retry that reused the id keeps its own slot.
pub struct CancelTable<T> {
    next: u64,
    slots: std::collections::HashMap<String, (u64, T)>,
}

impl<T> Default for CancelTable<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> CancelTable<T> {
    pub fn new() -> Self {
        Self {
            next: 0,
            slots: std::collections::HashMap::new(),
        }
    }

    pub fn begin(&mut self, id: &str, value: T) -> Result<u64, &'static str> {
        if self.slots.contains_key(id) {
            return Err("request already running");
        }
        let token = self.next;
        self.next = self.next.wrapping_add(1);
        self.slots.insert(id.to_owned(), (token, value));
        Ok(token)
    }

    pub fn cancel(&mut self, id: &str) -> Option<T> {
        self.slots.remove(id).map(|(_, value)| value)
    }

    pub fn finish(&mut self, id: &str, token: u64) -> Option<T> {
        match self.slots.get(id) {
            Some((slot, _)) if *slot == token => self.slots.remove(id).map(|(_, value)| value),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_allows_the_client_methods_and_keeps_authorization() {
        let checked = check_http_request(
            "post",
            "https://example.com/api/capabilities",
            &[
                ("Accept".into(), "application/json".into()),
                ("Authorization".into(), "Bearer session-token".into()),
                ("Cookie".into(), "dropped=1".into()),
                ("Host".into(), "evil.example".into()),
            ],
            Some("{\"ok\":true}"),
        )
        .unwrap();
        assert_eq!(checked.method, "POST");
        assert_eq!(checked.url, "https://example.com/api/capabilities");
        assert_eq!(
            checked.headers,
            vec![
                ("Accept".into(), "application/json".into()),
                ("Authorization".into(), "Bearer session-token".into()),
            ]
        );
        assert_eq!(checked.body.as_deref(), Some("{\"ok\":true}"));
    }

    #[test]
    fn http_rejects_unsafe_urls_methods_and_bodies() {
        assert_eq!(
            check_http_request("GET", "file:///etc/passwd", &[], None).unwrap_err(),
            TransportReject::InvalidUrl
        );
        assert_eq!(
            check_http_request("GET", "https://user:secret@example.com/", &[], None).unwrap_err(),
            TransportReject::InvalidUrl
        );
        assert_eq!(
            check_http_request("GET", "https://example.com/a#b", &[], None).unwrap_err(),
            TransportReject::InvalidUrl
        );
        assert_eq!(
            check_http_request("TRACE", "https://example.com/", &[], None).unwrap_err(),
            TransportReject::UnsupportedMethod
        );
        assert_eq!(
            check_http_request("GET", "https://example.com/", &[], Some("nope")).unwrap_err(),
            TransportReject::BodyNotAllowed
        );
        let huge = "x".repeat(MAX_BODY_BYTES + 1);
        assert_eq!(
            check_http_request("POST", "https://example.com/", &[], Some(&huge)).unwrap_err(),
            TransportReject::BodyTooLarge
        );
        assert_eq!(
            check_http_request(
                "GET",
                "http://[::1]:9080/api/capabilities",
                &[("Accept".into(), "application/json".into())],
                None
            )
            .unwrap()
            .url,
            "http://[::1]:9080/api/capabilities"
        );
    }

    #[test]
    fn headers_reject_injection() {
        assert_eq!(
            check_http_request(
                "GET",
                "https://example.com/",
                &[("Accept".into(), "application/json\r\nX-Injected: 1".into())],
                None
            )
            .unwrap_err(),
            TransportReject::InvalidHeader
        );
    }

    #[test]
    fn websocket_urls_are_ws_or_wss_only() {
        assert_eq!(
            check_websocket_url("wss://example.com/api/v1/realtime").unwrap(),
            "wss://example.com/api/v1/realtime"
        );
        assert_eq!(
            check_websocket_url("https://example.com/api/v1/realtime").unwrap_err(),
            TransportReject::InvalidUrl
        );
        assert_eq!(
            check_websocket_url("wss://user@example.com/socket").unwrap_err(),
            TransportReject::InvalidUrl
        );
    }

    #[test]
    fn secret_keys_are_short_labels_and_errors_hide_the_value() {
        assert_eq!(validate_secret_key("session:https://example.com"), Ok(()));
        assert_eq!(
            validate_secret_key(""),
            Err(TransportReject::InvalidSecretKey)
        );
        assert_eq!(
            validate_secret_key("has space"),
            Err(TransportReject::InvalidSecretKey)
        );
        assert_eq!(
            validate_secret_value(""),
            Err(TransportReject::SecretTooLarge)
        );
        let token = "super-secret-token";
        let message = redact(&format!("keychain failed while storing {token}"), &[token]);
        assert!(!message.contains(token));
        assert!(message.contains("[redacted]"));
    }

    #[test]
    fn finishing_a_cancelled_request_does_not_cancel_its_retry() {
        let mut table = CancelTable::new();
        let first = table.begin("same-id", "first").expect("first");
        assert_eq!(table.cancel("same-id"), Some("first"));
        let second = table.begin("same-id", "retry").expect("retry");
        assert_eq!(table.finish("same-id", first), None);
        assert_eq!(table.finish("same-id", second), Some("retry"));
    }

    #[test]
    fn reveals_bug_app_webview_follows_links_off_the_app() {
        let dev = Some("http://localhost:1420/");
        for url in [
            "tauri://localhost/",
            "tauri://localhost/index.html?x=1",
            "http://tauri.localhost/",
            "https://tauri.localhost/settings",
            "http://localhost:1420/",
            "blob:http://tauri.localhost/6f1c2e9a",
            "about:blank",
            "https://player.twitch.tv/?channel=x",
            "https://www.youtube-nocookie.com/embed/abc",
        ] {
            assert!(is_app_navigation(url, dev, true), "should allow {url}");
        }
        for url in [
            "https://evil.example/login",
            "http://tauri.localhost.evil.example/",
            "http://tauri.localhost:8080/",
            "http://tauri.localhost@evil.example/",
            "tauri://localhost@evil.example/",
            "blob:blob:http://tauri.localhost/6f1c2e9a",
            "tauri://localhost.evil.example/",
            "http://localhost:1421/",
            "blob:https://evil.example/6f1c2e9a",
            "http://player.twitch.tv/",
            "javascript:alert(1)",
            "data:text/html,<h1>sign in</h1>",
            "file:///etc/passwd",
            "not a url",
        ] {
            assert!(!is_app_navigation(url, dev, true), "should refuse {url}");
        }
        // A release build has no dev server.
        assert!(!is_app_navigation("http://localhost:1420/", None, true));
    }

    #[test]
    fn reveals_bug_only_new_windows_open_outside_links() {
        // Navigations also fire for iframes and redirects (WebKitGTK, WKWebView),
        // so they never open anything; only target=_blank / window.open does.
        use Navigation::{Allow, Block, OpenExternally};
        let dev = Some("http://localhost:1420/");
        let cases = [
            // (url, in the app window, as a new window / target=_blank)
            ("tauri://localhost/", Allow, Block),
            ("http://tauri.localhost/settings", Allow, Block),
            ("http://localhost:1420/", Allow, Block),
            ("blob:http://tauri.localhost/6f1c2e9a", Allow, Block),
            ("about:blank", Allow, Block),
            ("https://player.twitch.tv/?channel=x", Allow, OpenExternally),
            ("https://evil.example/login", Block, OpenExternally),
            ("http://example.com/", Block, OpenExternally),
            (
                "http://tauri.localhost.evil.example/",
                Block,
                OpenExternally,
            ),
            (
                "http://tauri.localhost@evil.example/",
                Block,
                OpenExternally,
            ),
            ("http://tauri.localhost:8080/", Block, OpenExternally),
            ("mailto:someone@example.com", Block, OpenExternally),
            ("javascript:alert(1)", Block, Block),
            ("data:text/html,<h1>sign in</h1>", Block, Block),
            ("file:///etc/passwd", Block, Block),
            ("blob:https://evil.example/6f1c2e9a", Block, Block),
            ("tauri://localhost.evil.example/", Block, Block),
            ("ftp://example.com/", Block, Block),
            ("not a url", Block, Block),
        ];
        for (url, in_app, new_window) in cases {
            assert_eq!(
                navigation_decision(url, dev, true),
                in_app,
                "navigate to {url}"
            );
            assert_eq!(
                new_window_decision(url, dev),
                new_window,
                "new window for {url}"
            );
        }
    }

    #[test]
    fn reveals_bug_reconnect_backoff_resets_after_a_ready_connection() {
        // After many failed attempts the backoff sits at the cap.
        assert_eq!(
            reconnect_wait(MAX_RECONNECT_BACKOFF, MAX_RECONNECT_BACKOFF * 2),
            MIN_RECONNECT_BACKOFF
        );
        assert_eq!(
            reconnect_wait(MAX_RECONNECT_BACKOFF, Duration::ZERO),
            MAX_RECONNECT_BACKOFF
        );
    }

    #[test]
    fn reveals_bug_main_window_stays_on_a_player_page_on_macos_and_linux() {
        let dev = Some("http://localhost:1420/");
        for url in [
            "https://player.twitch.tv/?channel=x",
            "https://www.youtube-nocookie.com/embed/abc",
            "https://player.kick.com/x",
            "https://evil.example/login",
            "http://localhost:1421/",
        ] {
            assert!(returns_to_app(url, dev), "main frame on {url} must go back");
        }
        for url in [
            "tauri://localhost/",
            "http://tauri.localhost/index.html",
            "http://localhost:1420/",
            "about:blank",
        ] {
            assert!(!returns_to_app(url, dev), "main frame on {url} is the app");
        }
        assert!(returns_to_app("http://localhost:1420/", None));
    }

    #[test]
    fn reveals_bug_main_window_can_navigate_to_a_stream_player() {
        let dev = Some("http://localhost:1420/");
        let player = "https://player.twitch.tv/?channel=x";
        // WebView2 reports only main-frame navigations: a player page there is a
        // top-level load and must not show in the app window.
        assert_eq!(navigation_decision(player, dev, false), Navigation::Block);
        assert_eq!(
            navigation_decision("http://tauri.localhost/", dev, false),
            Navigation::Allow
        );
        // WebKitGTK and WKWebView report iframe loads through the same hook with
        // only the URL, so the players must pass there or embeds never load.
        assert_eq!(navigation_decision(player, dev, true), Navigation::Allow);
    }

    #[test]
    fn reveals_bug_server_that_closes_right_after_ready_gets_a_storm() {
        let backoff = Duration::from_secs(4);
        assert_eq!(reconnect_wait(backoff, Duration::from_millis(100)), backoff);
        assert_eq!(
            reconnect_wait(backoff, Duration::from_secs(60)),
            MIN_RECONNECT_BACKOFF
        );
    }

    #[test]
    fn reveals_bug_external_opens_are_not_rate_limited() {
        let start = std::time::Instant::now();
        let mut throttle = OpenThrottle::default();
        assert!(throttle.try_open(start));
        assert!(!throttle.try_open(start + Duration::from_millis(300)));
        assert!(!throttle.try_open(start + Duration::from_millis(999)));
        assert!(throttle.try_open(start + Duration::from_secs(1)));
        assert!(!throttle.try_open(start + Duration::from_millis(1500)));
    }
}
