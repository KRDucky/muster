//! HTTP and WebSocket for the webview. The page never fetches the server origin itself.
//! Nothing here prints a request, a response, or a frame: the first realtime frame is an auth token.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use muster_transport::{
    check_http_request, check_websocket_url, reconnect_wait, redact, reject_message,
    validate_request_id, validate_secret_value, CancelTable, CheckedRequest, TransportReject,
    MAX_FRAME_BYTES, MAX_RECONNECT_BACKOFF, MIN_RECONNECT_BACKOFF,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

/// One socket per server; at most this many distinct servers connect at once.
const MAX_SOCKETS: usize = 16;

/// Maps a transport validation error to a fixed, user-safe message.
fn public(reject: TransportReject) -> String {
    reject_message(&reject).to_owned()
}

/// Per-server socket registry. The key is the server id, so a server holds at
/// most one socket at a time.
struct SocketRegistry {
    sockets: HashMap<String, mpsc::UnboundedSender<SocketCommand>>,
}

impl SocketRegistry {
    fn new() -> Self {
        Self {
            sockets: HashMap::new(),
        }
    }

    fn open(&mut self, id: &str) -> Result<mpsc::UnboundedReceiver<SocketCommand>, &'static str> {
        if self.sockets.contains_key(id) {
            return Err("socket already open");
        }
        if self.sockets.len() >= MAX_SOCKETS {
            return Err("too many sockets");
        }
        let (tx, rx) = mpsc::unbounded_channel();
        self.sockets.insert(id.to_owned(), tx);
        Ok(rx)
    }

    fn sender(&self, id: &str) -> Option<&mpsc::UnboundedSender<SocketCommand>> {
        self.sockets.get(id)
    }

    fn remove(&mut self, id: &str) {
        self.sockets.remove(id);
    }
}

pub struct TransportState {
    http: reqwest::Client,
    cancel: Mutex<CancelTable<tokio::sync::oneshot::Sender<()>>>,
    sockets: Mutex<SocketRegistry>,
}

enum SocketCommand {
    Send(String),
    Close,
}

impl TransportState {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(60))
            .build()
            .expect("http client");
        Self {
            http,
            cancel: Mutex::new(CancelTable::new()),
            sockets: Mutex::new(SocketRegistry::new()),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpRequest {
    pub id: String,
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body_base64: String,
}

#[tauri::command]
pub async fn http_request(
    state: tauri::State<'_, TransportState>,
    request: HttpRequest,
) -> Result<HttpResponse, String> {
    validate_request_id(&request.id).map_err(public)?;
    let checked = check_http_request(
        &request.method,
        &request.url,
        &request.headers,
        request.body.as_deref(),
    )
    .map_err(public)?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let token = state
        .cancel
        .lock()
        .expect("cancel lock")
        .begin(&request.id, tx)
        .map_err(str::to_owned)?;
    let timeout = Duration::from_millis(request.timeout_ms.unwrap_or(30_000).clamp(1, 60_000));
    let result = tokio::select! {
        _ = rx => Err("cancelled".to_owned()),
        response = send_http(&state.http, &checked, timeout) => response,
    };
    let _ = state
        .cancel
        .lock()
        .expect("cancel lock")
        .finish(&request.id, token);
    result
}

#[tauri::command]
pub fn http_cancel(state: tauri::State<'_, TransportState>, id: String) -> Result<(), String> {
    validate_request_id(&id).map_err(public)?;
    if let Some(cancel) = state.cancel.lock().expect("cancel lock").cancel(&id) {
        let _ = cancel.send(());
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WsOpen {
    pub id: String,
    pub url: String,
    pub token: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WsSend {
    pub id: String,
    pub text: String,
}

/// Events the socket pump emits so the adapter can render per-server state.
/// The production implementation re-emits them as Tauri events; tests use an
/// in-memory log.
trait SocketEvents {
    fn emit_state(&self, id: &str, state: &str);
    fn emit_close(&self, id: &str, code: u16, reason: &str);
    fn emit_message(&self, id: &str, text: &str);
    fn emit_binary(&self, id: &str, base64: &str);
}

impl SocketEvents for AppHandle {
    fn emit_state(&self, id: &str, state: &str) {
        let _ = self.emit(
            "transport-ws-state",
            serde_json::json!({ "id": id, "state": state }),
        );
    }

    fn emit_close(&self, id: &str, code: u16, reason: &str) {
        let _ = self.emit(
            "transport-ws-close",
            serde_json::json!({ "id": id, "code": code, "reason": reason }),
        );
    }

    fn emit_message(&self, id: &str, text: &str) {
        let _ = self.emit(
            "transport-ws-message",
            serde_json::json!({ "id": id, "text": text }),
        );
    }

    fn emit_binary(&self, id: &str, base64: &str) {
        let _ = self.emit(
            "transport-ws-message",
            serde_json::json!({ "id": id, "binaryBase64": base64 }),
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PumpOutcome {
    ExplicitClose,
    /// `ready_for` is how long this connection had been authenticated (zero if
    /// it never was), so the caller can start the backoff over after a good run.
    /// can start the backoff over.
    UnexpectedDrop {
        ready_for: Duration,
    },
}

#[tauri::command]
pub async fn ws_open(
    app: AppHandle,
    state: tauri::State<'_, TransportState>,
    request: WsOpen,
) -> Result<(), String> {
    validate_request_id(&request.id).map_err(public)?;
    let url = check_websocket_url(&request.url).map_err(public)?;
    validate_secret_value(&request.token).map_err(public)?;
    let commands = state
        .sockets
        .lock()
        .expect("socket lock")
        .open(&request.id)?;
    let id = request.id;
    let token = request.token;
    tauri::async_runtime::spawn(async move {
        let mut commands = commands;
        run_socket_loop(&app, &id, &url, &token, &mut commands).await;
        app.state::<TransportState>()
            .sockets
            .lock()
            .expect("socket lock")
            .remove(&id);
    });
    Ok(())
}

#[tauri::command]
pub fn ws_send(state: tauri::State<'_, TransportState>, request: WsSend) -> Result<(), String> {
    validate_request_id(&request.id).map_err(public)?;
    if request.text.len() > MAX_FRAME_BYTES {
        return Err("body is too large".to_owned());
    }
    let sockets = state.sockets.lock().expect("socket lock");
    let sender = sockets
        .sender(&request.id)
        .ok_or_else(|| "socket is not open".to_owned())?;
    sender
        .send(SocketCommand::Send(request.text))
        .map_err(|_| "socket is not open".to_owned())
}

#[tauri::command]
pub fn ws_close(state: tauri::State<'_, TransportState>, id: String) -> Result<(), String> {
    validate_request_id(&id).map_err(public)?;
    if let Some(sender) = state.sockets.lock().expect("socket lock").sender(&id) {
        let _ = sender.send(SocketCommand::Close);
    }
    Ok(())
}

async fn send_http(
    client: &reqwest::Client,
    request: &CheckedRequest,
    timeout: Duration,
) -> Result<HttpResponse, String> {
    let method =
        reqwest::Method::from_bytes(request.method.as_bytes()).map_err(|_| "unsupported method")?;
    let mut builder = client.request(method, &request.url).timeout(timeout);
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    if let Some(body) = &request.body {
        builder = builder.body(body.clone());
    }
    let response = match builder.send().await {
        Ok(response) if response.status().is_redirection() => {
            return Err("redirect refused".to_owned())
        }
        Ok(response) => response,
        Err(err) if err.is_timeout() => return Err("request timed out".to_owned()),
        Err(err) if err.is_redirect() => return Err("redirect refused".to_owned()),
        Err(err) => {
            let secret = request
                .headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
                .map(|(_, value)| value.as_str());
            let secrets: Vec<&str> = secret.into_iter().collect();
            return Err(redact(&err.to_string(), &secrets));
        }
    };
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .filter(|(name, _)| !name.as_str().eq_ignore_ascii_case("set-cookie"))
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|text| (name.as_str().to_owned(), text.to_owned()))
        })
        .collect();
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| "response read failed".to_owned())?;
        if body.len() + chunk.len() > muster_transport::MAX_BODY_BYTES {
            return Err("response is too large".to_owned());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(HttpResponse {
        status,
        headers,
        body_base64: base64::engine::general_purpose::STANDARD.encode(body),
    })
}

/// Owns a socket for one server for its whole life: reconnecting with backoff
/// after an unexpected drop, and stopping (without reconnect) on an explicit
/// close. Emits `disconnected` before returning.
async fn run_socket_loop<E>(
    events: &E,
    id: &str,
    url: &str,
    token: &str,
    commands: &mut mpsc::UnboundedReceiver<SocketCommand>,
) where
    E: SocketEvents,
{
    let mut backoff = MIN_RECONNECT_BACKOFF;
    loop {
        match pump_socket(events, id, url, token, commands).await {
            PumpOutcome::ExplicitClose => {
                events.emit_state(id, "disconnected");
                break;
            }
            PumpOutcome::UnexpectedDrop { ready_for } => {
                events.emit_state(id, "reconnecting");
                let wait = reconnect_wait(backoff, ready_for);
                if wait_for_reconnect(commands, wait).await {
                    events.emit_state(id, "disconnected");
                    break;
                }
                backoff = (wait * 2).min(MAX_RECONNECT_BACKOFF);
            }
        }
    }
}

/// Sleeps out the reconnect backoff unless the adapter asks to close first.
/// Returns `true` to stop (explicit close or the command channel is gone) and
/// `false` to retry. A stale `Send` queued while disconnected is dropped.
async fn wait_for_reconnect(
    commands: &mut mpsc::UnboundedReceiver<SocketCommand>,
    backoff: Duration,
) -> bool {
    let sleep = tokio::time::sleep(backoff);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            _ = &mut sleep => return false,
            command = commands.recv() => match command {
                Some(SocketCommand::Send(_)) => continue,
                Some(SocketCommand::Close) | None => return true,
            },
        }
    }
}

/// One connection attempt: connect, authenticate, then pump until a drop or
/// an explicit close. The caller decides whether to reconnect.
async fn pump_socket<E>(
    events: &E,
    id: &str,
    url: &str,
    token: &str,
    commands: &mut mpsc::UnboundedReceiver<SocketCommand>,
) -> PumpOutcome
where
    E: SocketEvents,
{
    events.emit_state(id, "connecting");
    let stream = match tokio_tungstenite::connect_async(url).await {
        Ok((stream, _)) => stream,
        Err(_) => {
            events.emit_close(id, 1006, "");
            return PumpOutcome::UnexpectedDrop {
                ready_for: Duration::ZERO,
            };
        }
    };
    let (write, read) = stream.split();
    pump_split(events, id, token, commands, write, read).await
}

/// Frame loop over an established connection. The first text frame sent is the
/// auth frame; a failed write emits the same close event as a read error.
async fn pump_split<E, S, R, F>(
    events: &E,
    id: &str,
    token: &str,
    commands: &mut mpsc::UnboundedReceiver<SocketCommand>,
    mut write: S,
    mut read: R,
) -> PumpOutcome
where
    E: SocketEvents,
    S: Sink<Message, Error = F> + Unpin,
    R: Stream<Item = Result<Message, F>> + Unpin,
{
    let auth_frame = auth_frame(token);
    if write.send(Message::Text(auth_frame.into())).await.is_err() {
        events.emit_close(id, 1006, "");
        return PumpOutcome::UnexpectedDrop {
            ready_for: Duration::ZERO,
        };
    }
    let mut ready_at: Option<Instant> = None;
    loop {
        tokio::select! {
            incoming = read.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if ready_at.is_none() && is_ready_frame(text.as_str()) {
                            ready_at = Some(Instant::now());
                            events.emit_state(id, "authenticated");
                        }
                        events.emit_message(id, text.as_str());
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        if bytes.len() > MAX_FRAME_BYTES {
                            events.emit_close(id, 1009, "frame too large");
                            return PumpOutcome::UnexpectedDrop { ready_for: ready_for(ready_at) };
                        }
                        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
                        events.emit_binary(id, &encoded);
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if write.send(Message::Pong(payload)).await.is_err() {
                            events.emit_close(id, 1006, "");
                            return PumpOutcome::UnexpectedDrop { ready_for: ready_for(ready_at) };
                        }
                    }
                    Some(Ok(Message::Close(frame))) => {
                        let (code, reason) = frame
                            .map(|frame| (u16::from(frame.code), frame.reason.to_string()))
                            .unwrap_or((1000, String::new()));
                        events.emit_close(id, code, &reason);
                        return PumpOutcome::UnexpectedDrop { ready_for: ready_for(ready_at) };
                    }
                    Some(Ok(Message::Pong(_) | Message::Frame(_))) => {}
                    Some(Err(_)) | None => {
                        events.emit_close(id, 1006, "");
                        return PumpOutcome::UnexpectedDrop { ready_for: ready_for(ready_at) };
                    }
                }
            }
            command = commands.recv() => {
                match command {
                    Some(SocketCommand::Send(text)) => {
                        if write.send(Message::Text(text.into())).await.is_err() {
                            events.emit_close(id, 1006, "");
                            return PumpOutcome::UnexpectedDrop { ready_for: ready_for(ready_at) };
                        }
                    }
                    Some(SocketCommand::Close) | None => {
                        let _ = write.send(Message::Close(None)).await;
                        events.emit_close(id, 1000, "");
                        return PumpOutcome::ExplicitClose;
                    }
                }
            }
        }
    }
}

fn ready_for(ready_at: Option<Instant>) -> Duration {
    ready_at.map_or(Duration::ZERO, |at| at.elapsed())
}

fn is_ready_frame(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text)
        .map(|value| value.get("type").and_then(serde_json::Value::as_str) == Some("ready"))
        .unwrap_or(false)
}

/// The first frame the server expects, in the exact shape the API documents.
fn auth_frame(token: &str) -> String {
    let token_json = serde_json::to_string(token).expect("serializing a string cannot fail");
    format!("{{\"type\":\"auth\",\"token\":{token_json}}}")
}

#[cfg(test)]
mod tests {
    use super::{
        auth_frame, is_ready_frame, pump_split, PumpOutcome, SocketCommand, SocketEvents,
        SocketRegistry,
    };
    use futures_util::{FutureExt, Sink, Stream, StreamExt};
    use std::collections::VecDeque;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Poll};
    use std::time::Duration;
    use tokio::sync::mpsc;
    use tokio_tungstenite::tungstenite::{Error, Message};

    #[derive(Clone, Default)]
    struct EventLog {
        states: Arc<Mutex<Vec<(String, String)>>>,
        closes: Arc<Mutex<Vec<(String, u16, String)>>>,
        messages: Arc<Mutex<Vec<(String, String)>>>,
    }

    impl EventLog {
        fn states(&self) -> Vec<(String, String)> {
            self.states.lock().expect("event lock").clone()
        }

        fn closes(&self) -> Vec<(String, u16, String)> {
            self.closes.lock().expect("event lock").clone()
        }

        fn messages(&self) -> Vec<(String, String)> {
            self.messages.lock().expect("event lock").clone()
        }
    }

    impl SocketEvents for EventLog {
        fn emit_state(&self, id: &str, state: &str) {
            self.states
                .lock()
                .expect("event lock")
                .push((id.to_owned(), state.to_owned()));
        }

        fn emit_close(&self, id: &str, code: u16, reason: &str) {
            self.closes
                .lock()
                .expect("event lock")
                .push((id.to_owned(), code, reason.to_owned()));
        }

        fn emit_message(&self, id: &str, text: &str) {
            self.messages
                .lock()
                .expect("event lock")
                .push((id.to_owned(), text.to_owned()));
        }

        fn emit_binary(&self, id: &str, base64: &str) {
            self.messages
                .lock()
                .expect("event lock")
                .push((id.to_owned(), format!("binary:{base64}")));
        }
    }

    /// A `Sink<Message>` that records text frames and can fail a chosen send.
    #[derive(Clone)]
    struct RecordingSink {
        sent: Arc<Mutex<Vec<String>>>,
        fail_on: Option<usize>,
    }

    impl RecordingSink {
        fn ok() -> Self {
            Self {
                sent: Arc::new(Mutex::new(Vec::new())),
                fail_on: None,
            }
        }

        fn fail_after(attempt: usize) -> Self {
            Self {
                sent: Arc::new(Mutex::new(Vec::new())),
                fail_on: Some(attempt),
            }
        }

        fn sent(&self) -> Vec<String> {
            self.sent.lock().expect("sink lock").clone()
        }
    }

    impl Sink<Message> for RecordingSink {
        type Error = Error;

        fn poll_ready(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            let sent = self.sent.lock().expect("sink lock").len();
            if self.fail_on == Some(sent) {
                Poll::Ready(Err(mock_error()))
            } else {
                Poll::Ready(Ok(()))
            }
        }

        fn start_send(self: Pin<&mut Self>, item: Message) -> Result<(), Self::Error> {
            if let Message::Text(text) = item {
                self.sent.lock().expect("sink lock").push(text.to_string());
            }
            Ok(())
        }

        fn poll_flush(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn poll_close(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }
    }

    /// A `Stream` that yields the scripted frames and then stays pending.
    #[derive(Default)]
    struct ScriptedStream {
        frames: VecDeque<Result<Message, Error>>,
    }

    impl ScriptedStream {
        fn with_frames(frames: Vec<Result<Message, Error>>) -> Self {
            Self {
                frames: frames.into(),
            }
        }
    }

    impl Stream for ScriptedStream {
        type Item = Result<Message, Error>;

        fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            match self.get_mut().frames.pop_front() {
                Some(frame) => Poll::Ready(Some(frame)),
                None => Poll::Pending,
            }
        }
    }

    fn mock_error() -> Error {
        Error::Io(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "mock write failure",
        ))
    }

    #[test]
    fn one_socket_per_server() {
        let mut registry = SocketRegistry::new();
        let _first = registry.open("server-a").unwrap();
        assert!(registry.open("server-a").is_err());
        let _second = registry.open("server-b").unwrap();
        assert!(registry.open("server-b").is_err());
    }

    #[test]
    fn auth_frame_matches_the_api_shape() {
        assert_eq!(
            auth_frame("secret-token"),
            "{\"type\":\"auth\",\"token\":\"secret-token\"}"
        );
        assert!(is_ready_frame("{\"type\":\"ready\",\"userId\":\"u1\"}"));
        assert!(!is_ready_frame("{\"type\":\"presence.changed\"}"));
    }

    #[tokio::test]
    async fn auth_frame_is_sent_first() {
        let events = EventLog::default();
        let events_out = events.clone();
        let sink = RecordingSink::ok();
        let sink_out = sink.clone();
        let stream = ScriptedStream::default();
        let (tx, rx) = mpsc::unbounded_channel();
        let mut rx = rx;

        // A message is queued before the socket starts: auth must still go first.
        tx.send(SocketCommand::Send("hello".to_owned())).unwrap();

        let handle = tokio::spawn(async move {
            pump_split(&events, "server-1", "secret-token", &mut rx, sink, stream).await
        });

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while sink_out.sent().len() < 2 && tokio::time::Instant::now() < deadline {
            tokio::task::yield_now().await;
        }
        assert_eq!(
            sink_out.sent(),
            vec![
                "{\"type\":\"auth\",\"token\":\"secret-token\"}".to_owned(),
                "hello".to_owned(),
            ]
        );

        tx.send(SocketCommand::Close).unwrap();
        let outcome = tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("pump task timed out")
            .expect("pump task panicked");
        assert_eq!(outcome, PumpOutcome::ExplicitClose);
        assert_eq!(
            events_out.closes(),
            vec![("server-1".to_owned(), 1000, String::new())]
        );
    }

    #[tokio::test]
    async fn ready_frame_emits_authenticated_state() {
        let events = EventLog::default();
        let events_out = events.clone();
        let sink = RecordingSink::ok();
        let stream = ScriptedStream::with_frames(vec![Ok(Message::Text(
            "{\"type\":\"ready\",\"userId\":\"u1\"}".into(),
        ))]);
        let (tx, rx) = mpsc::unbounded_channel();
        let mut rx = rx;

        let handle = tokio::spawn(async move {
            pump_split(&events, "server-1", "secret-token", &mut rx, sink, stream).await
        });

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while events_out.states().is_empty() && tokio::time::Instant::now() < deadline {
            tokio::task::yield_now().await;
        }
        assert_eq!(
            events_out.states(),
            vec![("server-1".to_owned(), "authenticated".to_owned())]
        );
        assert_eq!(
            events_out.messages(),
            vec![(
                "server-1".to_owned(),
                "{\"type\":\"ready\",\"userId\":\"u1\"}".to_owned(),
            )]
        );

        tx.send(SocketCommand::Close).unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(2), handle).await;
    }

    #[tokio::test]
    async fn reveals_bug_drop_after_ready_is_reported_for_backoff_reset() {
        let events = EventLog::default();
        let sink = RecordingSink::ok();
        // Ready, then the connection drops 50 ms later.
        let ready = Message::Text("{\"type\":\"ready\",\"userId\":\"u1\"}".into());
        let drop_later = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            Err(mock_error())
        };
        let stream =
            Box::pin(futures_util::stream::iter([Ok(ready)]).chain(drop_later.into_stream()));
        let (_tx, rx) = mpsc::unbounded_channel();
        let mut rx = rx;

        let handle = tokio::spawn(async move {
            pump_split(&events, "server-1", "secret-token", &mut rx, sink, stream).await
        });

        let outcome = tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("pump task timed out")
            .expect("pump task panicked");
        let PumpOutcome::UnexpectedDrop { ready_for } = outcome else {
            panic!("expected a drop, got {outcome:?}");
        };
        assert!(
            ready_for >= Duration::from_millis(50),
            "ready for {ready_for:?}"
        );
    }

    #[tokio::test]
    async fn pong_write_failure_emits_close() {
        let events = EventLog::default();
        let events_out = events.clone();
        let sink = RecordingSink::fail_after(1);
        let stream = ScriptedStream::with_frames(vec![Ok(Message::Ping(vec![1, 2, 3].into()))]);
        let (_tx, rx) = mpsc::unbounded_channel();
        let mut rx = rx;

        let handle = tokio::spawn(async move {
            pump_split(&events, "server-1", "secret-token", &mut rx, sink, stream).await
        });

        let outcome = tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("pump task timed out")
            .expect("pump task panicked");
        assert_eq!(
            outcome,
            PumpOutcome::UnexpectedDrop {
                ready_for: Duration::ZERO
            }
        );
        assert_eq!(
            events_out.closes(),
            vec![("server-1".to_owned(), 1006, String::new())]
        );
    }

    #[tokio::test]
    async fn text_send_write_failure_emits_close() {
        let events = EventLog::default();
        let events_out = events.clone();
        let sink = RecordingSink::fail_after(1);
        let stream = ScriptedStream::default();
        let (tx, rx) = mpsc::unbounded_channel();
        let mut rx = rx;

        tx.send(SocketCommand::Send("hello".to_owned())).unwrap();

        let handle = tokio::spawn(async move {
            pump_split(&events, "server-1", "secret-token", &mut rx, sink, stream).await
        });

        let outcome = tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("pump task timed out")
            .expect("pump task panicked");
        assert_eq!(
            outcome,
            PumpOutcome::UnexpectedDrop {
                ready_for: Duration::ZERO
            }
        );
        assert_eq!(
            events_out.closes(),
            vec![("server-1".to_owned(), 1006, String::new())]
        );
    }
}
