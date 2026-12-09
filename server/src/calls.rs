//! Private 1:1 calls in direct conversations, peer to peer (MEDIA.md §14).
//! The server never carries their audio or video: it rings the other
//! participant, relays the two clients' WebRTC offer, answer and ICE
//! candidates between them, and hands each a short-lived TURN credential
//! for networks a direct connection cannot cross.
//!
//! Calls live in memory: they last as long as the process, and a restart
//! ends them (the media keeps flowing between the peers until they hang up,
//! as the server is not on its path).
//!
//! TURN credentials follow the TURN REST API convention coturn implements
//! (`use-auth-secret`): the username is `<expiry>:<account>` and the
//! password `base64(HMAC-SHA1(secret, username))`, so the TURN server checks
//! them with the shared secret alone.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use axum::{
    Router,
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    routing::{delete, get, post},
};
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    rate_limit::FixedWindow,
    realtime::Hub,
};

/// How long a call rings before it is missed.
const RING: Duration = Duration::from_secs(30);
/// How often a call checks that both participants are still connected; a
/// participant gone at two checks in a row ends it.
const CHECK: Duration = Duration::from_secs(15);
/// How long a TURN credential is valid. TURN servers check it on every
/// allocation and refresh, so it must outlast a long call.
const TURN_TTL: Duration = Duration::from_secs(12 * 60 * 60);
/// The largest signalling message relayed, as JSON.
const SIGNAL_MAX: usize = 16 * 1024;
/// Calls one account may start per `WINDOW`, and signals it may relay.
const START_LIMIT: u32 = 10;
const SIGNAL_LIMIT: u32 = 600;
const WINDOW: Duration = Duration::from_secs(60);

/// The ICE servers handed to callers (`MUSTER_STUN_URLS`,
/// `MUSTER_TURN_URLS`, `MUSTER_TURN_SECRET`).
#[derive(Clone, Debug, Default)]
pub struct Settings {
    stun: Vec<String>,
    turn: Vec<String>,
    secret: Option<String>,
}

impl Settings {
    /// Reads the settings through `var`. TURN needs both its addresses and
    /// its secret; STUN needs only addresses. Every address is checked for
    /// its scheme (`stun:`/`stuns:`, `turn:`/`turns:`).
    pub fn from_env(var: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let list = |name: &str, schemes: &[&str]| -> Result<Vec<String>> {
            let mut urls = Vec::new();
            for url in var(name).unwrap_or_default().split(',') {
                let url = url.trim();
                if url.is_empty() {
                    continue;
                }
                let scheme = url.split(':').next().unwrap_or_default();
                if !schemes.contains(&scheme) || url.len() <= scheme.len() + 1 {
                    bail!("{name}: {url} is not a {} address", schemes.join(" or "));
                }
                urls.push(url.to_owned());
            }
            Ok(urls)
        };
        let stun = list("MUSTER_STUN_URLS", &["stun", "stuns"])?;
        let turn = list("MUSTER_TURN_URLS", &["turn", "turns"])?;
        let secret = var("MUSTER_TURN_SECRET").filter(|secret| !secret.trim().is_empty());
        match (turn.is_empty(), &secret) {
            (false, None) => bail!("MUSTER_TURN_URLS needs MUSTER_TURN_SECRET"),
            (true, Some(_)) => bail!("MUSTER_TURN_SECRET needs MUSTER_TURN_URLS"),
            (_, Some(secret)) if secret.len() < 16 => {
                bail!("MUSTER_TURN_SECRET must be at least 16 characters")
            }
            _ => {}
        }
        Ok(Self { stun, turn, secret })
    }

    /// Whether a TURN relay is configured.
    pub fn has_turn(&self) -> bool {
        self.secret.is_some()
    }

    /// The ICE servers for `user`, with a TURN credential valid until
    /// `expires` (Unix seconds).
    fn ice_servers(&self, user: Uuid, expires: i64) -> Vec<Value> {
        let mut servers = Vec::new();
        if !self.stun.is_empty() {
            servers.push(json!({ "urls": self.stun }));
        }
        if let Some(secret) = &self.secret {
            let (username, credential) = turn_credential(secret, user, expires);
            servers.push(json!({
                "urls": self.turn,
                "username": username,
                "credential": credential,
            }));
        }
        servers
    }
}

/// A TURN REST API credential: `(username, password)`.
fn turn_credential(secret: &str, user: Uuid, expires: i64) -> (String, String) {
    let username = format!("{expires}:{user}");
    let mut mac =
        Hmac::<sha1::Sha1>::new_from_slice(secret.as_bytes()).expect("HMAC takes any key length");
    mac.update(username.as_bytes());
    let password = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
    (username, password)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Stage {
    Ringing,
    Active,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Call {
    id: Uuid,
    channel_id: Uuid,
    caller_id: Uuid,
    callee_id: Uuid,
    state: Stage,
    #[serde(with = "time::serde::rfc3339")]
    started_at: OffsetDateTime,
}

impl Call {
    fn participants(&self) -> [Uuid; 2] {
        [self.caller_id, self.callee_id]
    }

    fn other(&self, user: Uuid) -> Option<Uuid> {
        match user {
            _ if user == self.caller_id => Some(self.callee_id),
            _ if user == self.callee_id => Some(self.caller_id),
            _ => None,
        }
    }
}

/// The calls in progress, at most one per conversation.
#[derive(Default)]
pub struct Calls {
    calls: Mutex<HashMap<Uuid, Call>>,
    settings: Settings,
}

impl Calls {
    pub fn new(settings: Settings) -> Self {
        Self {
            calls: Mutex::default(),
            settings,
        }
    }

    pub fn has_turn(&self) -> bool {
        self.settings.has_turn()
    }

    fn get(&self, id: Uuid) -> Option<Call> {
        self.calls.lock().expect("calls lock").get(&id).cloned()
    }

    /// Starts a call, ending any other in the same conversation (a client
    /// that vanished mid-call must not block the next). Returns the new call
    /// and the one it replaced.
    fn start(&self, channel: Uuid, caller: Uuid, callee: Uuid) -> (Call, Option<Call>) {
        let call = Call {
            id: Uuid::now_v7(),
            channel_id: channel,
            caller_id: caller,
            callee_id: callee,
            state: Stage::Ringing,
            started_at: OffsetDateTime::now_utc(),
        };
        let mut calls = self.calls.lock().expect("calls lock");
        let old = calls
            .values()
            .find(|old| old.channel_id == channel)
            .map(|old| old.id);
        let old = old.and_then(|old| calls.remove(&old));
        calls.insert(call.id, call.clone());
        (call, old)
    }

    /// Ends `id` if it is still in `stage` (any stage for `None`).
    fn end(&self, id: Uuid, stage: Option<Stage>) -> Option<Call> {
        let mut calls = self.calls.lock().expect("calls lock");
        match calls.get(&id) {
            Some(call) if stage.is_none_or(|stage| call.state == stage) => calls.remove(&id),
            _ => None,
        }
    }

    fn accept(&self, id: Uuid, callee: Uuid) -> ApiResult<Call> {
        let mut calls = self.calls.lock().expect("calls lock");
        let call = calls
            .get_mut(&id)
            .filter(|call| call.other(callee).is_some())
            .ok_or_else(ApiError::not_found)?;
        if call.callee_id != callee {
            return Err(ApiError::conflict("Only the person called can accept"));
        }
        if call.state != Stage::Ringing {
            return Err(ApiError::conflict("This call was already accepted"));
        }
        call.state = Stage::Active;
        Ok(call.clone())
    }

    fn of(&self, user: Uuid) -> Vec<Call> {
        let mut calls: Vec<Call> = self
            .calls
            .lock()
            .expect("calls lock")
            .values()
            .filter(|call| call.other(user).is_some())
            .cloned()
            .collect();
        calls.sort_by_key(|call| call.id);
        calls
    }
}

/// Tells both participants that `call` ended, and why.
fn ended(hub: &Hub, call: &Call, reason: &str) {
    hub.send(
        &call.participants(),
        &json!({
            "type": "call.ended",
            "callId": call.id,
            "channelId": call.channel_id,
            "reason": reason,
        }),
    );
}

/// Watches `id`: missed if still ringing after `RING`; ended once a
/// participant has had no realtime connection at two checks in a row.
async fn watch(calls: Arc<Calls>, hub: Arc<Hub>, id: Uuid) {
    let mut away: HashMap<Uuid, u32> = HashMap::new();
    let mut waited = Duration::ZERO;
    loop {
        let step = if waited < RING {
            (RING - waited).min(CHECK)
        } else {
            CHECK
        };
        tokio::time::sleep(step).await;
        waited += step;
        let Some(call) = calls.get(id) else {
            return;
        };
        if call.state == Stage::Ringing && waited >= RING {
            if let Some(call) = calls.end(id, Some(Stage::Ringing)) {
                ended(&hub, &call, "missed");
            }
            return;
        }
        for user in call.participants() {
            let count = away.entry(user).or_default();
            *count = if hub.is_connected(user) {
                0
            } else {
                *count + 1
            };
        }
        if away.values().any(|&count| count >= 2) {
            if let Some(call) = calls.end(id, None) {
                ended(&hub, &call, "disconnected");
            }
            return;
        }
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/direct-channels/{id}/call", post(start))
        .route("/api/v1/calls", get(list))
        .route("/api/v1/calls/{id}", delete(hang_up))
        .route("/api/v1/calls/{id}/accept", post(accept))
        // A description with all its candidates outgrows the usual 8 KiB.
        .route(
            "/api/v1/calls/{id}/signal",
            post(signal).layer(DefaultBodyLimit::max(SIGNAL_MAX + 1024)),
        )
        .route("/api/v1/calls/{id}/ice-servers", get(ice_servers))
        .route("/api/v1/account/calls", get(settings).put(set_settings))
}

fn limited(name: &'static str, limit: u32, user: Uuid) -> ApiResult<()> {
    static WINDOWS: OnceLock<Mutex<HashMap<&'static str, FixedWindow<Uuid>>>> = OnceLock::new();
    let allowed = WINDOWS
        .get_or_init(Mutex::default)
        .lock()
        .is_ok_and(|mut windows| {
            windows
                .entry(name)
                .or_insert_with(|| FixedWindow::new(limit, WINDOW))
                .hit(user)
        });
    if allowed {
        Ok(())
    } else {
        Err(ApiError::rate_limited())
    }
}

/// `POST /api/v1/direct-channels/{id}/call`: rings the other participant.
async fn start(
    State(state): State<AppState>,
    session: Authenticated,
    Path(channel): Path<Uuid>,
) -> ApiResult<(StatusCode, Json<Call>)> {
    let user = session.user_id;
    limited("start", START_LIMIT, user)?;
    // Held until the call rings: leaving or a ban takes the communities'
    // lock exclusively, so none can commit between the check and the ring.
    let mut tx = state.db.begin().await?;
    let callee = crate::messages::direct_peer(&mut tx, channel, user).await?;
    let (call, old) = state.calls.start(channel, user, callee);
    if let Some(old) = old {
        ended(&state.realtime, &old, "replaced");
    }
    state.realtime.send(
        &call.participants(),
        &json!({ "type": "call.ringing", "call": call }),
    );
    tokio::spawn(watch(state.calls.clone(), state.realtime.clone(), call.id));
    drop(tx);
    Ok((StatusCode::CREATED, Json(call)))
}

/// `GET /api/v1/calls`: the caller's calls, ringing or active.
async fn list(State(state): State<AppState>, session: Authenticated) -> Json<Value> {
    Json(json!({ "items": state.calls.of(session.user_id) }))
}

/// One of `user`'s calls, still allowed: `404` for anyone else's or one
/// that is over. A participant refused because they may no longer message
/// the other ends it (`403`); a failure to check leaves it running. The
/// returned transaction holds the check's locks: the caller keeps it until
/// its effect is done, so no membership change commits in between.
async fn open(
    state: &AppState,
    id: Uuid,
    user: Uuid,
) -> ApiResult<(Call, sqlx::Transaction<'static, sqlx::Postgres>)> {
    let call = state
        .calls
        .get(id)
        .filter(|call| call.other(user).is_some())
        .ok_or_else(ApiError::not_found)?;
    let mut tx = state.db.begin().await?;
    if let Err(error) = crate::messages::direct_peer(&mut tx, call.channel_id, user).await {
        if error.status().is_client_error()
            && let Some(call) = state.calls.end(id, None)
        {
            ended(&state.realtime, &call, "ended");
        }
        return Err(error);
    }
    Ok((call, tx))
}

/// `POST /api/v1/calls/{id}/accept`: the person called answers.
async fn accept(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Call>> {
    let (_, held) = open(&state, id, session.user_id).await?;
    let call = state.calls.accept(id, session.user_id)?;
    state.realtime.send(
        &call.participants(),
        &json!({ "type": "call.accepted", "call": call }),
    );
    drop(held);
    Ok(Json(call))
}

/// `DELETE /api/v1/calls/{id}`: either participant hangs up, declines or
/// cancels.
async fn hang_up(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let user = session.user_id;
    let call = state
        .calls
        .get(id)
        .filter(|call| call.other(user).is_some())
        .ok_or_else(ApiError::not_found)?;
    let reason = match call.state {
        Stage::Ringing if user == call.callee_id => "declined",
        Stage::Ringing => "cancelled",
        Stage::Active => "ended",
    };
    let call = state.calls.end(id, None).ok_or_else(ApiError::not_found)?;
    ended(&state.realtime, &call, reason);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Signal {
    data: Value,
}

/// `POST /api/v1/calls/{id}/signal` `{ data }`: relays a WebRTC description
/// or candidate, as the client wrote it, to the other participant of an
/// accepted call.
async fn signal(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Signal>,
) -> ApiResult<StatusCode> {
    let user = session.user_id;
    limited("signal", SIGNAL_LIMIT, user)?;
    if !input.data.is_object() || input.data.to_string().len() > SIGNAL_MAX {
        return Err(ApiError::invalid_request(
            "data must be a JSON object of at most 16 KiB",
        ));
    }
    let (call, held) = open(&state, id, user).await?;
    if call.state != Stage::Active {
        return Err(ApiError::conflict("The call has not been accepted"));
    }
    let other = call.other(user).ok_or_else(ApiError::not_found)?;
    state.realtime.send(
        &[other],
        &json!({ "type": "call.signal", "callId": id, "from": user, "data": input.data }),
    );
    drop(held);
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/calls/{id}/ice-servers`: STUN and TURN for this call's
/// participants only, so the relay serves calls and nothing else.
async fn ice_servers(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    // Held to the end: no credential for someone just refused.
    let (_, mut held) = open(&state, id, session.user_id).await?;
    let relay_only: bool = sqlx::query_scalar("SELECT calls_relay_only FROM users WHERE id = $1")
        .bind(session.user_id)
        .fetch_one(&mut *held)
        .await?;
    let policy = transport_policy(relay_only, state.calls.has_turn());
    let expires = OffsetDateTime::now_utc() + TURN_TTL;
    Ok(Json(json!({
        "iceServers": state.calls.settings.ice_servers(session.user_id, expires.unix_timestamp()),
        "iceTransportPolicy": policy,
        "expiresAt": expires.format(&time::format_description::well_known::Rfc3339)
            .context("formatting a time")
            .map_err(ApiError::internal)?,
    })))
}

/// The `iceTransportPolicy` for a participant: only through the relay when
/// their account asks for it and the instance has one (without a relay the
/// call could not connect at all).
fn transport_policy(relay_only: bool, has_turn: bool) -> &'static str {
    if relay_only && has_turn {
        "relay"
    } else {
        "all"
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CallSettings {
    /// Whether the account's calls go only through the TURN relay, hiding
    /// its IP address from the other participant.
    relay_only: bool,
}

/// `GET /api/v1/account/calls`.
async fn settings(
    State(state): State<AppState>,
    session: Authenticated,
) -> ApiResult<Json<CallSettings>> {
    let relay_only = sqlx::query_scalar("SELECT calls_relay_only FROM users WHERE id = $1")
        .bind(session.user_id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(CallSettings { relay_only }))
}

/// `PUT /api/v1/account/calls` `{ relayOnly }` → `204`. Applies from the
/// next `ice-servers` request.
async fn set_settings(
    State(state): State<AppState>,
    session: Authenticated,
    Json(input): Json<CallSettings>,
) -> ApiResult<StatusCode> {
    sqlx::query("UPDATE users SET calls_relay_only = $2 WHERE id = $1")
        .bind(session.user_id)
        .bind(input.relay_only)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(vars: &[(&str, &str)]) -> Result<Settings> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        Settings::from_env(|name| vars.get(name).cloned())
    }

    #[test]
    fn reads_settings() {
        let none = settings(&[]).unwrap();
        assert!(!none.has_turn());
        assert!(none.ice_servers(Uuid::nil(), 0).is_empty());
        let both = settings(&[
            ("MUSTER_STUN_URLS", "stun:turn.example.org:3478"),
            (
                "MUSTER_TURN_URLS",
                "turn:turn.example.org:3478?transport=udp, turns:turn.example.org:5349",
            ),
            ("MUSTER_TURN_SECRET", "0123456789abcdef"),
        ])
        .unwrap();
        assert!(both.has_turn());
        let servers = both.ice_servers(Uuid::nil(), 1_800_000_000);
        assert_eq!(
            servers[0],
            json!({ "urls": ["stun:turn.example.org:3478"] })
        );
        assert_eq!(
            servers[1]["urls"],
            json!([
                "turn:turn.example.org:3478?transport=udp",
                "turns:turn.example.org:5349"
            ])
        );
        assert_eq!(
            servers[1]["username"],
            "1800000000:00000000-0000-0000-0000-000000000000"
        );
        for refused in [
            vec![("MUSTER_TURN_URLS", "turn:a.example:3478")],
            vec![("MUSTER_TURN_SECRET", "0123456789abcdef")],
            vec![
                ("MUSTER_TURN_URLS", "turn:a.example:3478"),
                ("MUSTER_TURN_SECRET", "short"),
            ],
            vec![
                ("MUSTER_TURN_URLS", "stun:a.example:3478"),
                ("MUSTER_TURN_SECRET", "0123456789abcdef"),
            ],
            vec![("MUSTER_STUN_URLS", "https://a.example")],
            vec![("MUSTER_STUN_URLS", "stun:")],
        ] {
            assert!(settings(&refused).is_err(), "{refused:?}");
        }
    }

    /// The password coturn computes for the same secret and username
    /// (checked with Python's `hmac` and `hashlib.sha1`).
    #[test]
    fn turn_credentials_match_coturn() {
        let (username, password) = turn_credential(
            "0123456789abcdef",
            Uuid::parse_str("0194a0b2-0000-7000-8000-000000000001").unwrap(),
            1_800_000_000,
        );
        assert_eq!(username, "1800000000:0194a0b2-0000-7000-8000-000000000001");
        assert_eq!(password, "HeGUcx+Ta5/eXriur5U6snp81D4=");
    }

    #[test]
    fn relays_only_when_asked_and_possible() {
        assert_eq!(transport_policy(true, true), "relay");
        assert_eq!(transport_policy(true, false), "all");
        assert_eq!(transport_policy(false, true), "all");
        assert_eq!(transport_policy(false, false), "all");
    }

    #[tokio::test(start_paused = true)]
    async fn calls_ring_answer_and_end() {
        let calls = Arc::new(Calls::default());
        let hub = Arc::new(Hub::default());
        let (a, b, channel) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());

        // Unanswered: missed after `RING`.
        let (call, old) = calls.start(channel, a, b);
        assert!(old.is_none());
        tokio::spawn(watch(calls.clone(), hub.clone(), call.id));
        tokio::time::sleep(RING - Duration::from_secs(1)).await;
        assert!(calls.get(call.id).is_some());
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(calls.get(call.id).is_none());

        // Only the callee accepts, once; a new call in the conversation
        // replaces it.
        let (call, _) = calls.start(channel, a, b);
        assert_eq!(
            calls.accept(call.id, a).unwrap_err().status(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            calls.accept(call.id, Uuid::now_v7()).unwrap_err().status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(calls.accept(call.id, b).unwrap().state, Stage::Active);
        assert!(calls.accept(call.id, b).is_err());
        assert_eq!(calls.of(a).len(), 1);
        assert!(calls.of(Uuid::now_v7()).is_empty());
        let (again, old) = calls.start(channel, b, a);
        assert_eq!(old.unwrap().id, call.id);
        assert_eq!(calls.of(a).len(), 1);

        // Answered, then both participants gone from realtime: ended at the
        // second check, not the first.
        calls.accept(again.id, a).unwrap();
        tokio::spawn(watch(calls.clone(), hub.clone(), again.id));
        tokio::time::sleep(CHECK + Duration::from_secs(1)).await;
        assert!(calls.get(again.id).is_some());
        tokio::time::sleep(CHECK).await;
        assert!(calls.get(again.id).is_none());
        assert!(calls.end(again.id, None).is_none());
    }
}
