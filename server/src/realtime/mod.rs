//! Realtime events and presence (Backend 05).
//!
//! One authenticated WebSocket per client at `GET /api/v1/realtime`. The
//! client sends `{ "type": "auth", "token": "…" }` as its first frame (tokens
//! never go in URLs); the server answers `{ "type": "ready", … }` and then
//! sends events as JSON frames discriminated by `type`.
//!
//! Fan-out is in memory: this is a single server process (see
//! ARCHITECTURE.md). Each connection has a bounded queue; a client that
//! cannot keep up is disconnected and resynchronizes over REST.
//!
//! A database trigger notifies the hub when a session is revoked or deleted,
//! or an account stops being active, whatever code path did it, and the hub
//! closes the affected sockets at once. Each socket also re-checks its
//! session every 30 seconds, which covers expiry and a missed notification.

mod presence;

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    extract::{
        State,
        ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade},
    },
    response::Response,
    routing::get,
};
use futures_util::FutureExt;
use serde::Deserialize;
use serde_json::json;
use sqlx::{PgPool, postgres::PgListener};
use tokio::sync::{Notify, mpsc};
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ClientIp},
    auth::{Principal, resolve_session},
    rate_limit::{Limiter, client_bucket},
};

/// How long a client has to authenticate after connecting.
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the server pings, and re-checks the session.
const PING_EVERY: Duration = Duration::from_secs(30);
/// A connection that sends nothing (not even a pong) for this long is closed.
const IDLE_LIMIT: Duration = Duration::from_secs(75);
/// Events waiting to be sent to one connection before it counts as too slow.
const QUEUE: usize = 64;
/// Open connections per account (devices, windows).
const MAX_CONNECTIONS_PER_USER: usize = 10;
/// How long a returning connection waits for its user's media to finish
/// closing (`Hub::hold_if_gone`) before it is turned away. The close
/// itself takes no time worth counting (the hold is taken only once the
/// close runs in its community's task, not while it waits there); this
/// bounds the wait should it ever stick. The socket is not read meanwhile, which is harmless: the
/// client, having authenticated, waits for `ready` before it sends
/// anything; what it does send waits in the socket's buffer; and the
/// server has not pinged it yet, so no pong is due (`IDLE_LIMIT`).
const RETURN_WAIT: Duration = Duration::from_secs(5);
/// Frames a client may send per `PING_EVERY` window.
const MAX_CLIENT_FRAMES: u32 = 60;
/// Largest frame a client may send.
const MAX_FRAME_BYTES: usize = 16 * 1024;
/// New connections per client address per minute. Unauthenticated sockets
/// live up to `AUTH_TIMEOUT`, so this bounds what one address can hold open.
const CONNECTS_PER_MINUTE: u32 = 30;

/// Close codes (RFC 6455 private range).
mod close {
    /// No, an invalid or a late `auth` frame; or the session ended.
    pub const UNAUTHORIZED: u16 = 4001;
    /// Too slow to keep up, too many frames, or a malformed frame.
    pub const POLICY: u16 = 4008;
    /// Nothing heard from the client for too long.
    pub const IDLE: u16 = 4009;
    /// Too many connections for this account.
    pub const TOO_MANY: u16 = 4029;
    /// Busy ending this account's previous media: reconnect (the standard
    /// "try again later").
    pub const TRY_AGAIN: u16 = 1013;
}

/// A return turned away: its user's media was still being closed after
/// `RETURN_WAIT`.
#[derive(Debug, PartialEq)]
struct Busy;

struct Connection {
    id: u64,
    session_id: Uuid,
    events: mpsc::Sender<Utf8Bytes>,
    /// Closes the socket: session revoked, account suspended, or too slow.
    kill: Arc<Notify>,
}

/// Who is connected, and the queues to reach them.
#[derive(Default)]
pub struct Hub {
    connections: Mutex<HashMap<Uuid, Vec<Connection>>>,
    /// Each user's newest connection id (`epoch`).
    epochs: Mutex<HashMap<Uuid, u64>>,
    /// Users whose media is being closed (`hold_if_gone`), each with what
    /// wakes their returns once it is; changed only under `connections`.
    closing: Mutex<HashMap<Uuid, Arc<Notify>>>,
    next_id: AtomicU64,
    /// The newest presence announcement started for each user; older ones
    /// that finish later are dropped, so the last event a client sees
    /// describes the latest state.
    announcing: Mutex<HashMap<Uuid, u64>>,
    next_announcement: AtomicU64,
}

impl Hub {
    /// Adds a connection. `None` when the account has too many already;
    /// otherwise whether this is its first (the user just came online).
    /// While `user`'s media is being closed, waits for that to finish, but
    /// for `RETURN_WAIT` at most: then `Busy`, and nothing is added.
    async fn register(&self, user: Uuid, connection: Connection) -> Result<Option<bool>, Busy> {
        let deadline = tokio::time::Instant::now() + RETURN_WAIT;
        loop {
            let closed = {
                let mut connections = self.connections.lock().expect("hub lock");
                let Some(closing) = self.closing.lock().expect("hub lock").get(&user).cloned()
                else {
                    let entry = connections.entry(user).or_default();
                    if entry.len() >= MAX_CONNECTIONS_PER_USER {
                        return Ok(None);
                    }
                    self.epochs
                        .lock()
                        .expect("hub lock")
                        .insert(user, connection.id);
                    entry.push(connection);
                    return Ok(Some(entry.len() == 1));
                };
                // Waiting before the lock is let go, so the close cannot
                // finish unseen in between.
                let mut closed = Box::pin(closing.notified_owned());
                closed.as_mut().enable();
                closed
            };
            if tokio::time::timeout_at(deadline, closed).await.is_err() {
                return Err(Busy);
            }
        }
    }

    /// Removes a connection. When it was the user's last, `Some` with their
    /// epoch as they left, read under the same lock, so a return and a
    /// second leave meanwhile cannot lend it theirs.
    fn unregister(&self, user: Uuid, id: u64) -> Option<Option<u64>> {
        let mut connections = self.connections.lock().expect("hub lock");
        let entry = connections.get_mut(&user)?;
        entry.retain(|connection| connection.id != id);
        if entry.is_empty() {
            connections.remove(&user);
            Some(self.epochs.lock().expect("hub lock").get(&user).copied())
        } else {
            None
        }
    }

    /// Changes whenever `user` gets a new connection, so a timer started
    /// when they left can tell they came back meanwhile.
    pub(crate) fn epoch(&self, user: Uuid) -> Option<u64> {
        self.epochs.lock().expect("hub lock").get(&user).copied()
    }

    /// While `user` has stayed gone since `epoch`, a hold that keeps them
    /// (and only them) from coming back until it is dropped, so what is
    /// closed under it cannot race a return. `None` once they came back.
    pub(crate) fn hold_if_gone(
        self: &Arc<Self>,
        user: Uuid,
        epoch: Option<u64>,
    ) -> Option<impl Sized + Send + use<>> {
        let connections = self.connections.lock().expect("hub lock");
        let gone = !connections.contains_key(&user)
            && self.epochs.lock().expect("hub lock").get(&user).copied() == epoch;
        gone.then(|| {
            self.closing
                .lock()
                .expect("hub lock")
                .insert(user, Arc::new(Notify::new()));
            Hold {
                hub: self.clone(),
                user,
            }
        })
    }

    /// Drops `user`'s epoch once they have stayed gone since `epoch`, so the
    /// map holds only users connected or just gone.
    fn forget(&self, user: Uuid, epoch: Option<u64>) {
        // Both locks, in `register`'s order, so a return cannot slip between.
        let connections = self.connections.lock().expect("hub lock");
        let mut epochs = self.epochs.lock().expect("hub lock");
        if !connections.contains_key(&user) && epochs.get(&user).copied() == epoch {
            epochs.remove(&user);
        }
    }

    /// Whether the user has any open connection.
    pub(crate) fn is_connected(&self, user: Uuid) -> bool {
        self.connections
            .lock()
            .expect("hub lock")
            .contains_key(&user)
    }

    /// Everyone connected right now.
    pub(crate) fn connected_users(&self) -> Vec<Uuid> {
        self.connections
            .lock()
            .expect("hub lock")
            .keys()
            .copied()
            .collect()
    }

    /// Queues `event` for every connection of each of `users`. Callers must
    /// have decided those users may see it. A connection whose queue is full
    /// is closed.
    pub(crate) fn send(&self, users: &[Uuid], event: &serde_json::Value) {
        let frame = Utf8Bytes::from(event.to_string());
        let connections = self.connections.lock().expect("hub lock");
        for user in users {
            for connection in connections.get(user).into_iter().flatten() {
                if connection.events.try_send(frame.clone()).is_err() {
                    connection.kill.notify_one();
                }
            }
        }
    }

    /// Starts an announcement about `user`, superseding any in flight.
    pub(crate) fn begin_announcement(&self, user: Uuid) -> u64 {
        let ticket = self.next_announcement.fetch_add(1, Ordering::Relaxed);
        self.announcing
            .lock()
            .expect("hub lock")
            .insert(user, ticket);
        ticket
    }

    /// Runs `send` with whether `user` is connected right now, unless a newer
    /// announcement about them has started. Checking, reading the connection
    /// state and sending happen under one lock, so announcements cannot
    /// overtake each other.
    pub(crate) fn finish_announcement(
        &self,
        user: Uuid,
        ticket: u64,
        send: impl FnOnce(&Self, bool),
    ) {
        let mut announcing = self.announcing.lock().expect("hub lock");
        if announcing.get(&user) != Some(&ticket) {
            return;
        }
        let connected = self.is_connected(user);
        send(self, connected);
        if !connected {
            announcing.remove(&user);
        }
    }

    /// Closes `user`'s sockets, as suspending the account does.
    pub(crate) fn close_user(&self, user: Uuid) {
        self.close_where(|owner, _| owner == user);
    }

    fn close_where(&self, matches: impl Fn(Uuid, &Connection) -> bool) {
        let connections = self.connections.lock().expect("hub lock");
        for (user, list) in connections.iter() {
            for connection in list {
                if matches(*user, connection) {
                    connection.kill.notify_one();
                }
            }
        }
    }
}

/// `Hub::hold_if_gone`'s hold: dropped, it lets its user come back.
struct Hold {
    hub: Arc<Hub>,
    user: Uuid,
}

impl Drop for Hold {
    fn drop(&mut self) {
        // Never panics, as it may run while a close unwinds.
        let _connections = self
            .hub
            .connections
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let closed = self
            .hub
            .closing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.user);
        if let Some(closed) = closed {
            closed.notify_waiters();
        }
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/realtime", get(upgrade))
        .merge(presence::router())
}

fn allow_connect(client: IpAddr) -> bool {
    static LIMITER: Limiter<IpAddr> = Limiter::new(CONNECTS_PER_MINUTE, Duration::from_secs(60));
    LIMITER.hit(client_bucket(client))
}

/// `GET /api/v1/realtime`.
async fn upgrade(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    if !allow_connect(client) {
        return Err(ApiError::rate_limited());
    }
    Ok(ws
        .max_message_size(MAX_FRAME_BYTES)
        .max_frame_size(MAX_FRAME_BYTES)
        .on_upgrade(move |socket| run(state, socket)))
}

fn closing(code: u16, reason: &'static str) -> Message {
    Message::Close(Some(CloseFrame {
        code,
        reason: Utf8Bytes::from_static(reason),
    }))
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum ClientFrame {
    #[serde(rename = "auth")]
    Auth { token: String },
}

/// Waits for the `auth` frame and resolves its session.
async fn authenticate(state: &AppState, socket: &mut WebSocket) -> Option<(Principal, String)> {
    let frame = tokio::time::timeout(AUTH_TIMEOUT, socket.recv())
        .await
        .ok()??
        .ok()?;
    let Message::Text(text) = frame else {
        return None;
    };
    let Ok(ClientFrame::Auth { token }) = serde_json::from_str(&text) else {
        return None;
    };
    let principal = resolve_session(&state.db, &token).await.ok()??;
    Some((principal, token))
}

async fn run(state: AppState, mut socket: WebSocket) {
    let Some((principal, token)) = authenticate(&state, &mut socket).await else {
        let _ = socket
            .send(closing(close::UNAUTHORIZED, "Authentication failed"))
            .await;
        return;
    };
    let user = principal.user_id;
    let hub = state.realtime.clone();
    let (events, mut queue) = mpsc::channel(QUEUE);
    let kill = Arc::new(Notify::new());
    let id = hub.next_id.fetch_add(1, Ordering::Relaxed);
    let connection = Connection {
        id,
        session_id: principal.session_id,
        events,
        kill: kill.clone(),
    };
    let first = match hub.register(user, connection).await {
        Ok(Some(first)) => first,
        Ok(None) => {
            let _ = socket
                .send(closing(close::TOO_MANY, "Too many connections"))
                .await;
            return;
        }
        Err(Busy) => {
            let _ = socket.send(closing(close::TRY_AGAIN, "Try again")).await;
            return;
        }
    };

    let own = presence::preference(&state.db, user)
        .await
        .unwrap_or_default();
    // The session is checked again now the socket is in the hub, where a
    // revocation from here on finds it (`spawn_listener`): one made while
    // it authenticated, waited to join, or read the presence is caught
    // here, before anything is sent.
    let current = matches!(
        resolve_session(&state.db, &token).await,
        Ok(Some(again)) if again.session_id == principal.session_id
    );
    let ready = json!({ "type": "ready", "userId": user, "presence": own });
    if !current {
        let _ = socket
            .send(closing(close::UNAUTHORIZED, "Session ended"))
            .await;
    } else if socket
        .send(Message::Text(ready.to_string().into()))
        .await
        .is_ok()
    {
        if first {
            presence::announce(&state, user, false).await;
        }
        serve(&state, &mut socket, &mut queue, &kill, &token).await;
    }

    if let Some(epoch) = hub.unregister(user, id) {
        end_media_unless_back(&state, user, epoch);
        presence::announce(&state, user, false).await;
    }
}

/// How long a user may be without a socket before their media ends. A
/// page reload's new socket comes well within it.
const MEDIA_GRACE: Duration = Duration::from_secs(10);

/// Closes `user`'s media from the app (not a WHIP stream) in every
/// community unless a socket of theirs comes back within `MEDIA_GRACE`
/// (`epoch` is theirs as they left): a client gone without leaving (sleep,
/// crash, lost network) would otherwise stay in voice for good. Then
/// forgets their epoch if they are still gone.
fn end_media_unless_back(state: &AppState, user: Uuid, epoch: Option<u64>) {
    let state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(MEDIA_GRACE).await;
        // Back meanwhile, even if gone again (that leave has its own timer).
        let back = || state.realtime.epoch(user) != epoch || state.realtime.is_connected(user);
        if let Some(media) = state.media() {
            let mut ended = false;
            for community in media.communities().await {
                if back() {
                    break;
                }
                if media
                    .close_app(community, user, {
                        let hub = state.realtime.clone();
                        move || hub.hold_if_gone(user, epoch)
                    })
                    .await
                {
                    tracing::info!(%community, %user, "media ended: no socket left");
                    crate::voice::resync(&state, community);
                    ended = true;
                }
            }
            // Out of their voice channel too, at once.
            if ended {
                crate::voice::nudge(&state);
            }
        }
        state.realtime.forget(user, epoch);
    });
}

/// Relays events until the client leaves or the connection must close.
async fn serve(
    state: &AppState,
    socket: &mut WebSocket,
    queue: &mut mpsc::Receiver<Utf8Bytes>,
    kill: &Notify,
    token: &str,
) {
    let mut ticks = tokio::time::interval(PING_EVERY);
    ticks.tick().await;
    let mut heard = tokio::time::Instant::now();
    let mut frames = 0u32;
    // Revoked, suspended, or the queue overflowed: either way the client
    // must reconnect (and resynchronize, or sign in again).
    let killed = || {
        Some(closing(
            close::UNAUTHORIZED,
            "Connection closed by the server",
        ))
    };
    let closing_with = loop {
        // In this order: a close already asked for wins over any event
        // queued, so nothing goes out once it is known.
        tokio::select! {
            biased;
            () = kill.notified() => break killed(),
            _ = ticks.tick() => {
                frames = 0;
                if heard.elapsed() > IDLE_LIMIT {
                    break Some(closing(close::IDLE, "No response"));
                }
                // Expiry, or a revocation the listener missed.
                if !matches!(resolve_session(&state.db, token).await, Ok(Some(_))) {
                    break Some(closing(close::UNAUTHORIZED, "Session ended"));
                }
                if socket.send(Message::Ping(Default::default())).await.is_err() {
                    break None;
                }
            }
            frame = socket.recv() => {
                let Some(Ok(frame)) = frame else { break None };
                heard = tokio::time::Instant::now();
                frames += 1;
                if frames > MAX_CLIENT_FRAMES {
                    break Some(closing(close::POLICY, "Too many frames"));
                }
                // Pings are answered by the WebSocket layer; the client has
                // nothing else to say yet. Unknown frames are ignored so
                // newer clients keep working.
                if let Message::Close(_) = frame {
                    break None;
                }
            }
            event = queue.recv() => {
                let Some(event) = event else { break None };
                // A close asked for since the select began still wins.
                if kill.notified().now_or_never().is_some() {
                    break killed();
                }
                if socket.send(Message::Text(event)).await.is_err() {
                    break None;
                }
            }
        }
    };
    if let Some(frame) = closing_with {
        let _ = socket.send(frame).await;
    }
}

/// Listens for the database's session and account notifications and closes
/// the affected sockets. Reconnects on its own if the connection drops; the
/// per-socket re-check covers anything missed meanwhile.
pub(crate) fn spawn_listener(db: PgPool, hub: Arc<Hub>) {
    tokio::spawn(async move {
        loop {
            let mut listener = match PgListener::connect_with(&db).await {
                Ok(listener) => listener,
                Err(error) => {
                    tracing::warn!(%error, "realtime listener could not connect; retrying");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                }
            };
            if let Err(error) = listener.listen("muster_realtime").await {
                tracing::warn!(%error, "realtime listener could not subscribe; retrying");
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
            loop {
                match listener.recv().await {
                    Ok(notification) => apply(&hub, notification.payload()),
                    Err(error) => {
                        tracing::warn!(%error, "realtime listener lost its connection");
                        break;
                    }
                }
            }
        }
    });
}

fn apply(hub: &Hub, payload: &str) {
    match payload.split_once(':') {
        Some(("session", id)) => {
            if let Ok(id) = id.parse::<Uuid>() {
                hub.close_where(|_, connection| connection.session_id == id);
            }
        }
        Some(("user", id)) => {
            if let Ok(id) = id.parse::<Uuid>() {
                hub.close_user(id);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(
        hub: &Hub,
        session_id: Uuid,
    ) -> (Connection, mpsc::Receiver<Utf8Bytes>, Arc<Notify>) {
        let (events, queue) = mpsc::channel(2);
        let kill = Arc::new(Notify::new());
        let connection = Connection {
            id: hub.next_id.fetch_add(1, Ordering::Relaxed),
            session_id,
            events,
            kill: kill.clone(),
        };
        (connection, queue, kill)
    }

    #[tokio::test]
    async fn tracks_first_and_last_connections() {
        let hub = Hub::default();
        let user = Uuid::now_v7();
        let (a, _qa, _) = connection(&hub, Uuid::now_v7());
        let (b, _qb, _) = connection(&hub, Uuid::now_v7());
        let (a_id, b_id) = (a.id, b.id);
        assert_eq!(hub.register(user, a).await.unwrap(), Some(true));
        assert_eq!(hub.register(user, b).await.unwrap(), Some(false));
        assert!(hub.is_connected(user));
        assert!(hub.unregister(user, a_id).is_none());
        assert!(hub.unregister(user, b_id).is_some());
        assert!(!hub.is_connected(user));
    }

    #[tokio::test]
    async fn a_return_changes_the_epoch() {
        let hub = Hub::default();
        let user = Uuid::now_v7();
        let (a, _qa, _) = connection(&hub, Uuid::now_v7());
        let a_id = a.id;
        hub.register(user, a).await.unwrap();
        assert!(hub.unregister(user, a_id).is_some());
        let gone = hub.epoch(user);
        let (b, _qb, _) = connection(&hub, Uuid::now_v7());
        let b_id = b.id;
        hub.register(user, b).await.unwrap();
        assert_ne!(hub.epoch(user), gone, "a return is seen");
        assert!(hub.unregister(user, b_id).is_some());
        assert_ne!(hub.epoch(user), gone, "even once they left again");
    }

    #[tokio::test]
    async fn forgets_the_epoch_of_who_stayed_gone() {
        let hub = Hub::default();
        let user = Uuid::now_v7();
        let (a, _qa, _) = connection(&hub, Uuid::now_v7());
        let a_id = a.id;
        hub.register(user, a).await.unwrap();
        assert!(hub.unregister(user, a_id).is_some());
        let gone = hub.epoch(user);
        // Back, then a stale timer: kept.
        let (b, _qb, _) = connection(&hub, Uuid::now_v7());
        let b_id = b.id;
        hub.register(user, b).await.unwrap();
        hub.forget(user, gone);
        assert!(hub.epoch(user).is_some());
        // Connected: kept even for the current epoch.
        hub.forget(user, hub.epoch(user));
        assert!(hub.epoch(user).is_some());
        // Gone since: forgotten.
        assert!(hub.unregister(user, b_id).is_some());
        hub.forget(user, hub.epoch(user));
        assert!(hub.epochs.lock().unwrap().is_empty());
    }

    /// A return waits for the close of its user's media, without blocking
    /// the runtime: on a single thread, another user still connects and
    /// the close still finishes meanwhile.
    #[test]
    fn a_return_waits_while_media_closes() {
        use std::sync::atomic::AtomicBool;
        let (done, finished) = std::sync::mpsc::channel();
        let test = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let hub = Arc::new(Hub::default());
                let user = Uuid::now_v7();
                let (a, _qa, _) = connection(&hub, Uuid::now_v7());
                let a_id = a.id;
                hub.register(user, a).await.unwrap();
                assert!(hub.unregister(user, a_id).is_some());
                let epoch = hub.epoch(user);
                let held = hub.hold_if_gone(user, epoch).expect("gone");
                let back = Arc::new(AtomicBool::new(false));
                let (b, _qb, _) = connection(&hub, Uuid::now_v7());
                let returning = {
                    let (hub, back) = (hub.clone(), back.clone());
                    tokio::spawn(async move {
                        hub.register(user, b).await.unwrap();
                        back.store(true, Ordering::SeqCst);
                    })
                };
                // Nobody else waits: another user connects meanwhile.
                let other = {
                    let hub = hub.clone();
                    let (c, _qc, _) = connection(&hub, Uuid::now_v7());
                    tokio::spawn(async move {
                        hub.register(Uuid::now_v7(), c).await.unwrap();
                    })
                };
                tokio::time::sleep(Duration::from_millis(100)).await;
                assert!(other.is_finished(), "another user is not held up");
                assert!(!back.load(Ordering::SeqCst), "a return waits for the close");
                drop(held);
                returning.await.unwrap();
                assert!(back.load(Ordering::SeqCst));
                assert!(
                    hub.hold_if_gone(user, epoch).is_none(),
                    "back: nothing closes"
                );
            });
            let _ = done.send(());
        });
        if finished.recv_timeout(Duration::from_secs(5)).is_err() && !test.is_finished() {
            panic!("a waiting return blocked the runtime");
        }
        test.join().unwrap();
    }

    /// A return gives up after `RETURN_WAIT` on a close that never ends,
    /// and is not let in meanwhile; once the close ends, it gets in.
    #[tokio::test(start_paused = true)]
    async fn a_return_gives_up_on_a_stuck_close() {
        let hub = Arc::new(Hub::default());
        let user = Uuid::now_v7();
        let (a, _qa, _) = connection(&hub, Uuid::now_v7());
        let a_id = a.id;
        hub.register(user, a).await.unwrap();
        assert!(hub.unregister(user, a_id).is_some());
        let epoch = hub.epoch(user);
        let held = hub.hold_if_gone(user, epoch).expect("gone");
        let (b, _qb, _) = connection(&hub, Uuid::now_v7());
        let gave_up = tokio::time::timeout(RETURN_WAIT * 2, hub.register(user, b)).await;
        assert_eq!(
            gave_up,
            Ok(Err(Busy)),
            "the return gave up within its bound"
        );
        assert!(!hub.is_connected(user), "not let in during the close");
        drop(held);
        let (c, _qc, _) = connection(&hub, Uuid::now_v7());
        assert_eq!(hub.register(user, c).await, Ok(Some(true)));
        assert!(hub.is_connected(user));
    }

    #[tokio::test]
    async fn each_leave_keeps_its_own_epoch() {
        let hub = Arc::new(Hub::default());
        let user = Uuid::now_v7();
        let (a, _qa, _) = connection(&hub, Uuid::now_v7());
        let a_id = a.id;
        hub.register(user, a).await.unwrap();
        let left_a = hub.unregister(user, a_id).expect("last");
        let (b, _qb, _) = connection(&hub, Uuid::now_v7());
        let b_id = b.id;
        hub.register(user, b).await.unwrap();
        let left_b = hub.unregister(user, b_id).expect("last");
        assert_ne!(left_a, left_b, "each leave has its own epoch");
        assert!(
            hub.hold_if_gone(user, left_a).is_none(),
            "the older leave's timer closes nothing"
        );
        assert!(hub.hold_if_gone(user, left_b).is_some());
    }

    #[test]
    fn older_announcements_never_overtake_newer_ones() {
        let hub = Hub::default();
        let user = Uuid::now_v7();
        let older = hub.begin_announcement(user);
        let newer = hub.begin_announcement(user);
        let mut sent = Vec::new();
        hub.finish_announcement(user, newer, |_, connected| sent.push(("newer", connected)));
        // The older one finishes last, as after a slow query: dropped.
        hub.finish_announcement(user, older, |_, connected| sent.push(("older", connected)));
        assert_eq!(sent, [("newer", false)]);
        // Finished and offline: nothing is kept for the user.
        assert!(hub.announcing.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn caps_connections_per_user() {
        let hub = Hub::default();
        let user = Uuid::now_v7();
        let mut keep = Vec::new();
        for _ in 0..MAX_CONNECTIONS_PER_USER {
            let (c, q, _) = connection(&hub, Uuid::now_v7());
            keep.push(q);
            assert!(hub.register(user, c).await.unwrap().is_some());
        }
        let (extra, _q, _) = connection(&hub, Uuid::now_v7());
        assert_eq!(hub.register(user, extra).await.unwrap(), None);
    }

    #[tokio::test]
    async fn closes_slow_connections_and_revoked_sessions() {
        let hub = Hub::default();
        let (user, session) = (Uuid::now_v7(), Uuid::now_v7());
        let (c, mut queue, kill) = connection(&hub, session);
        hub.register(user, c).await.unwrap();
        // Queue of two: the third event finds it full.
        for n in 0..3 {
            hub.send(&[user], &json!({ "n": n }));
        }
        tokio::time::timeout(Duration::from_secs(1), kill.notified())
            .await
            .expect("slow connection closed");
        assert!(queue.recv().await.is_some());

        let other = Uuid::now_v7();
        let (c, _q, kill) = connection(&hub, Uuid::now_v7());
        hub.register(other, c).await.unwrap();
        apply(&hub, &format!("session:{}", Uuid::now_v7()));
        assert!(
            tokio::time::timeout(Duration::from_millis(50), kill.notified())
                .await
                .is_err(),
            "unrelated sessions stay open"
        );
        apply(&hub, &format!("user:{other}"));
        tokio::time::timeout(Duration::from_secs(1), kill.notified())
            .await
            .expect("suspended account closed");
    }
}
