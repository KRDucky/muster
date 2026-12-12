//! Steam sign-in (Backend 02): create, sign in to, link and recover accounts
//! with a Steam identity, when the instance administrator turns it on.
//!
//! The desktop client listens on a one-shot loopback address and asks for a
//! sign-in address (`start`). Steam redirects the browser back to the
//! loopback address with a signed assertion, which the client forwards
//! (`verify`). Because the assertion only ever reaches the machine that
//! started the sign-in, a phished Steam link gives an attacker nothing.
//!
//! A verified assertion yields a ticket: 128 random bits, valid for what is
//! left of the attempt's ten minutes, stored as a hash. A ticket does exactly
//! one of: sign in, register, link to the signed-in account, or set a
//! password. A request that fails leaves the ticket unused.

mod openid;

use std::sync::Arc;

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, ClientIp, Json},
    audit,
    auth::{
        Authenticated, InstanceAdmin, LoginResponse, account_usable, allow_credential_attempt,
        allow_registration, hash_password, password_problem, revoke_all_sessions, second_factor,
        signed_in_tx,
    },
    invite_code,
    keys::{self, Confirmation, SignInMethods, Signed},
    registration::{self, NewAccount, Registered},
};
use openid::{Assertion, Refused};

/// How long an attempt, and the ticket it yields, stays usable.
const ATTEMPT_SECONDS: i64 = 10 * 60;
/// Concurrent confirmation requests to Steam.
const CONFIRM_SLOTS: usize = 8;

/// Steam's endpoint and the client that asks it to confirm assertions.
#[derive(Clone)]
pub(crate) struct Verifier {
    client: reqwest::Client,
    pub(crate) endpoint: Url,
    slots: Arc<Semaphore>,
}

impl Verifier {
    pub(crate) fn new() -> anyhow::Result<Self> {
        Ok(Self {
            client: openid::client()?,
            endpoint: Url::parse(openid::STEAM_ENDPOINT)?,
            slots: Arc::new(Semaphore::new(CONFIRM_SLOTS)),
        })
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/steam/start", post(start))
        .route("/api/v1/auth/steam/verify", post(verify))
        .route("/api/v1/auth/steam/login", post(login))
        .route("/api/v1/auth/steam/register", post(register))
        .route("/api/v1/auth/steam/password", post(set_password))
        .route("/api/v1/auth/steam/key", post(add_key))
        .route("/api/v1/account/steam", get(linked_identity).post(link))
        .route("/api/v1/account/steam/unlink", post(unlink))
        .route("/api/v1/admin/sign-in", get(get_methods).put(set_methods))
}

/// Whether the administrator turned Steam sign-in on. It also needs
/// `MUSTER_PUBLIC_URL`, which every sign-in names.
async fn enabled(state: &AppState) -> Result<bool, sqlx::Error> {
    if state.public_origin.is_none() {
        return Ok(false);
    }
    sqlx::query_scalar("SELECT steam_sign_in FROM instance_settings")
        .fetch_one(&state.db)
        .await
}

/// The server's origin, when Steam sign-in is available.
async fn require_enabled(state: &AppState) -> ApiResult<Arc<str>> {
    match (&state.public_origin, enabled(state).await?) {
        (Some(origin), true) => Ok(origin.clone()),
        _ => Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "steam_sign_in_disabled",
            "This server does not offer Steam sign-in",
        )),
    }
}

fn refused(reason: Refused) -> ApiError {
    match reason {
        Refused::Unreachable => ApiError::unavailable(reason.message()),
        _ => ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "steam_verification_failed",
            reason.message(),
        ),
    }
}

fn invalid_ticket() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "invalid_steam_ticket",
        "This Steam sign-in expired or was already used; sign in with Steam again",
    )
}

fn not_linked() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "steam_not_linked",
        "No account here is linked to this Steam account",
    )
}

fn busy() -> ApiError {
    ApiError::unavailable("Server is busy; try again shortly")
}

// ---- The trip through Steam ----

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Start {
    /// The loopback address the client listens on.
    return_to: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Started {
    /// Open in the user's browser.
    url: String,
    expires_in: i64,
}

/// `POST /api/v1/auth/steam/start`.
async fn start(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    Json(input): Json<Start>,
) -> ApiResult<(StatusCode, Json<Started>)> {
    let origin = require_enabled(&state).await?;
    if !allow_credential_attempt(client) {
        return Err(ApiError::rate_limited());
    }
    let return_to = openid::loopback_return_to(input.return_to.trim()).ok_or_else(|| {
        ApiError::validation([(
            "returnTo",
            "Must be http://127.0.0.1:<port>/<path> or http://[::1]:<port>/<path>",
        )])
    })?;
    let (state_token, state_hash) = invite_code::generate()?;
    sqlx::query(
        "INSERT INTO steam_sign_ins (id, state_hash, return_to, expires_at)
         VALUES ($1, $2, $3, now() + make_interval(secs => $4))",
    )
    .bind(Uuid::now_v7())
    .bind(state_hash)
    .bind(return_to.as_str())
    .bind(ATTEMPT_SECONDS as f64)
    .execute(&state.db)
    .await?;
    let url = openid::sign_in_url(
        &state.steam.endpoint,
        &openid::bound(&return_to, &origin, &state_token),
    );
    Ok((
        StatusCode::CREATED,
        Json(Started {
            url: url.into(),
            expires_in: ATTEMPT_SECONDS,
        }),
    ))
}

#[derive(Deserialize)]
struct VerifyInput {
    /// The query string Steam redirected the browser to, as received.
    assertion: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Verified {
    ticket: String,
    /// Whether an account here is linked to this Steam identity: sign in if
    /// so, otherwise register or link.
    linked: bool,
    expires_in: i64,
}

/// `POST /api/v1/auth/steam/verify`: checks Steam's assertion and returns a
/// ticket. Each attempt is checked once, whatever the outcome.
async fn verify(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    Json(input): Json<VerifyInput>,
) -> ApiResult<Json<Verified>> {
    let origin = require_enabled(&state).await?;
    if !allow_credential_attempt(client) {
        return Err(ApiError::rate_limited());
    }
    let assertion = Assertion::parse(input.assertion.trim()).map_err(refused)?;
    let state_token = assertion
        .state()
        .ok_or_else(|| refused(Refused::WrongReturnTo))?;
    let state_hash =
        invite_code::hash(&state_token).ok_or_else(|| refused(Refused::WrongReturnTo))?;
    let attempt: Option<(Uuid, String, i64)> = sqlx::query_as(
        "UPDATE steam_sign_ins SET checked_at = now()
         WHERE state_hash = $1 AND checked_at IS NULL AND expires_at > now()
         RETURNING id, return_to, ceil(extract(epoch FROM expires_at - now()))::bigint",
    )
    .bind(state_hash)
    .fetch_optional(&state.db)
    .await?;
    let (id, return_to, expires_in) = attempt.ok_or_else(invalid_ticket)?;
    let return_to =
        Url::parse(&return_to).map_err(|error| ApiError::internal(error.to_string()))?;
    let steam_id = assertion
        .check(
            &state.steam.endpoint,
            &openid::bound(&return_to, &origin, &state_token),
        )
        .map_err(refused)?;
    let _slot = state
        .steam
        .slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
    assertion
        .confirm(&state.steam.client, &state.steam.endpoint)
        .await
        .map_err(refused)?;

    let (ticket, ticket_hash) = invite_code::generate()?;
    sqlx::query("UPDATE steam_sign_ins SET steam_id = $2, ticket_hash = $3 WHERE id = $1")
        .bind(id)
        .bind(steam_id)
        .bind(ticket_hash)
        .execute(&state.db)
        .await?;
    let linked: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM user_steam_identities WHERE steam_id = $1)",
    )
    .bind(steam_id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(Verified {
        ticket,
        linked,
        expires_in,
    }))
}

/// Spends a ticket inside the caller's transaction and returns its SteamID.
/// The ticket stays usable if the transaction does not commit.
async fn redeem(tx: &mut Transaction<'_, Postgres>, ticket: &str) -> ApiResult<i64> {
    let hash = invite_code::hash(ticket).ok_or_else(invalid_ticket)?;
    sqlx::query_scalar(
        "UPDATE steam_sign_ins SET used_at = now()
         WHERE ticket_hash = $1 AND used_at IS NULL AND expires_at > now()
         RETURNING steam_id",
    )
    .bind(hash)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(invalid_ticket)
}

/// Fails unless `ticket` is unused and unexpired, without spending it.
async fn ticket_is_live(db: &PgPool, ticket: &str) -> ApiResult<()> {
    let hash = invite_code::hash(ticket).ok_or_else(invalid_ticket)?;
    let live: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM steam_sign_ins
                        WHERE ticket_hash = $1 AND used_at IS NULL AND expires_at > now())",
    )
    .bind(hash)
    .fetch_one(db)
    .await?;
    if live { Ok(()) } else { Err(invalid_ticket()) }
}

/// The account linked to `steam_id`, locked for the caller's transaction.
async fn linked_account(
    tx: &mut Transaction<'_, Postgres>,
    steam_id: i64,
) -> ApiResult<(Uuid, String)> {
    let account: Option<(Uuid, String, String)> = sqlx::query_as(
        "SELECT u.id, u.username, u.status FROM user_steam_identities s
         JOIN users u ON u.id = s.user_id WHERE s.steam_id = $1
         FOR UPDATE OF u",
    )
    .bind(steam_id)
    .fetch_optional(&mut **tx)
    .await?;
    let (id, username, status) = account.ok_or_else(not_linked)?;
    account_usable(&status)?;
    Ok((id, username))
}

// ---- What a ticket can do ----

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TicketLogin {
    ticket: String,
    two_factor_code: Option<String>,
}

/// `POST /api/v1/auth/steam/login`.
async fn login(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    headers: HeaderMap,
    Json(input): Json<TicketLogin>,
) -> ApiResult<Json<LoginResponse>> {
    require_enabled(&state).await?;
    let mut tx = state.db.begin().await?;
    let steam_id = redeem(&mut tx, &input.ticket).await?;
    let (id, username) = linked_account(&mut tx, steam_id).await?;
    second_factor(&mut tx, id, &username, input.two_factor_code.as_deref()).await?;
    // The ticket is spent only together with the session it buys.
    let session = signed_in_tx(&mut tx, &state.db, id, &headers, client).await?;
    tx.commit().await?;
    Ok(Json(session))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TicketRegister {
    ticket: String,
    username: String,
    display_name: String,
    email: Option<String>,
    invite_code: Option<String>,
    message: Option<String>,
}

fn already_linked(error: sqlx::Error) -> ApiError {
    match &error {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            ApiError::conflict(if db.constraint() == Some("user_steam_identities_pkey") {
                "This account already has a Steam account linked; unlink it first"
            } else {
                "This Steam account is already linked to an account here"
            })
        }
        _ => ApiError::internal(error),
    }
}

#[derive(Serialize)]
struct SteamRegistered {
    #[serde(flatten)]
    registered: Registered,
    /// Present when the account is active: the client is signed in at once.
    #[serde(flatten)]
    session: Option<LoginResponse>,
}

/// `POST /api/v1/auth/steam/register`: an account without a password, under
/// the same registration policy as `POST /api/v1/auth/register`. An active
/// account is signed in in the same call, so joining a server that offers
/// Steam sign-in takes one request after the trip through Steam.
async fn register(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    headers: HeaderMap,
    Json(input): Json<TicketRegister>,
) -> ApiResult<(StatusCode, Json<SteamRegistered>)> {
    require_enabled(&state).await?;
    if registration::policy(&state.db).await? == registration::Policy::Closed {
        return Err(registration::registration_closed());
    }
    if !allow_registration(client) {
        return Err(ApiError::rate_limited());
    }
    let account = NewAccount::new(
        &input.username,
        &input.display_name,
        input.email.as_deref(),
        input.invite_code.as_deref(),
        input.message.as_deref(),
    );
    let problems = account.problems();
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    let steam_id = redeem(&mut tx, &input.ticket).await?;
    let registered = registration::create_account(
        &mut tx,
        &state.db,
        state.instance_id,
        client,
        &account,
        None,
    )
    .await?;
    sqlx::query("INSERT INTO user_steam_identities (user_id, steam_id) VALUES ($1, $2)")
        .bind(registered.id)
        .bind(steam_id)
        .execute(&mut *tx)
        .await
        .map_err(already_linked)?;
    // Account, link, spent ticket and session commit together.
    let session = if registered.status == "active" {
        Some(signed_in_tx(&mut tx, &state.db, registered.id, &headers, client).await?)
    } else {
        None
    };
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(SteamRegistered {
            registered,
            session,
        }),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TicketPassword {
    ticket: String,
    new_password: String,
    two_factor_code: Option<String>,
}

/// `POST /api/v1/auth/steam/password`: sets the linked account's password
/// (recovery, or a first password for a Steam-only account) and signs out
/// every session.
async fn set_password(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    Json(input): Json<TicketPassword>,
) -> ApiResult<StatusCode> {
    require_enabled(&state).await?;
    if !allow_credential_attempt(client) {
        return Err(ApiError::rate_limited());
    }
    if let Some(problem) = password_problem(&input.new_password) {
        return Err(ApiError::validation([("newPassword", problem)]));
    }
    // Hashing takes one of a few shared slots: only spend it on a live
    // ticket. The ticket is spent below, inside the transaction.
    ticket_is_live(&state.db, &input.ticket).await?;
    let hash = hash_password(input.new_password)
        .await
        .map_err(|_| busy())?;
    let mut tx = state.db.begin().await?;
    let steam_id = redeem(&mut tx, &input.ticket).await?;
    let (id, username) = linked_account(&mut tx, steam_id).await?;
    second_factor(&mut tx, id, &username, input.two_factor_code.as_deref()).await?;
    sqlx::query(
        "INSERT INTO user_credentials (user_id, password_hash) VALUES ($1, $2)
         ON CONFLICT (user_id) DO UPDATE
         SET password_hash = EXCLUDED.password_hash, updated_at = now()",
    )
    .bind(id)
    .bind(hash)
    .execute(&mut *tx)
    .await?;
    revoke_all_sessions(&mut tx, id, None).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TicketKey {
    ticket: String,
    /// The new key's signature over a challenge from
    /// `POST /api/v1/auth/key/challenge`.
    key: Signed,
    label: Option<String>,
    two_factor_code: Option<String>,
}

/// `POST /api/v1/auth/steam/key`: recovery for an account that lost its key.
/// Adds a new key to the account linked to the Steam identity and signs in,
/// in one transaction.
async fn add_key(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    headers: HeaderMap,
    Json(input): Json<TicketKey>,
) -> ApiResult<Json<LoginResponse>> {
    let origin = require_enabled(&state).await?;
    let proven = input.key.verify(&origin)?;
    let label = keys::label_of(input.label.as_deref())?;
    let mut tx = state.db.begin().await?;
    let steam_id = redeem(&mut tx, &input.ticket).await?;
    let (id, username) = linked_account(&mut tx, steam_id).await?;
    second_factor(&mut tx, id, &username, input.two_factor_code.as_deref()).await?;
    proven.spend(&mut tx).await?;
    keys::insert_key(&mut tx, id, &proven, &label).await?;
    let session = signed_in_tx(&mut tx, &state.db, id, &headers, client).await?;
    tx.commit().await?;
    Ok(Json(session))
}

// ---- The signed-in account's link ----

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Identity {
    /// A decimal string: SteamIDs exceed what JSON numbers hold exactly.
    #[serde(serialize_with = "as_string")]
    steam_id: i64,
    #[serde(with = "time::serde::rfc3339")]
    linked_at: OffsetDateTime,
}

fn as_string<S: serde::Serializer>(value: &i64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(value)
}

async fn identity(db: &PgPool, user_id: Uuid) -> Result<Option<Identity>, sqlx::Error> {
    sqlx::query_as("SELECT steam_id, linked_at FROM user_steam_identities WHERE user_id = $1")
        .bind(user_id)
        .fetch_optional(db)
        .await
}

/// `GET /api/v1/account/steam`.
async fn linked_identity(
    State(state): State<AppState>,
    session: Authenticated,
) -> ApiResult<Json<Identity>> {
    identity(&state.db, session.user_id)
        .await?
        .map(Json)
        .ok_or_else(not_linked)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Link {
    ticket: String,
    #[serde(flatten)]
    confirmation: Confirmation,
}

/// `POST /api/v1/account/steam`: links a verified Steam identity to the
/// signed-in account, confirmed with its password or one of its keys.
async fn link(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    session: Authenticated,
    Json(input): Json<Link>,
) -> ApiResult<(StatusCode, Json<Identity>)> {
    require_enabled(&state).await?;
    if identity(&state.db, session.user_id).await?.is_some() {
        return Err(ApiError::conflict(
            "This account already has a Steam account linked; unlink it first",
        ));
    }
    input
        .confirmation
        .check(&state, client, session.user_id)
        .await?;
    let mut tx = state.db.begin().await?;
    let steam_id = redeem(&mut tx, &input.ticket).await?;
    let linked: Identity = sqlx::query_as(
        "INSERT INTO user_steam_identities (user_id, steam_id) VALUES ($1, $2)
         RETURNING steam_id, linked_at",
    )
    .bind(session.user_id)
    .bind(steam_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(already_linked)?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(linked)))
}

/// `POST /api/v1/account/steam/unlink`: refused while Steam is the account's
/// only way to sign in.
async fn unlink(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    session: Authenticated,
    Json(confirmation): Json<Confirmation>,
) -> ApiResult<StatusCode> {
    if identity(&state.db, session.user_id).await?.is_none() {
        return Err(not_linked());
    }
    let last_way_in = || {
        ApiError::conflict(
            "Set a password or add a key before unlinking Steam, or you could not sign in",
        )
    };
    // Said before asking for a confirmation a Steam-only account cannot give.
    let mut tx = state.db.begin().await?;
    let methods = SignInMethods::of(&mut tx, session.user_id).await?;
    tx.rollback().await?;
    if !methods.password && methods.keys == 0 {
        return Err(last_way_in());
    }
    confirmation.check(&state, client, session.user_id).await?;
    // Checked again and deleted under the account lock, so a concurrent key
    // removal cannot leave the account with no way in.
    let mut tx = state.db.begin().await?;
    let methods = SignInMethods::of(&mut tx, session.user_id).await?;
    if !methods.password && methods.keys == 0 {
        return Err(last_way_in());
    }
    sqlx::query("DELETE FROM user_steam_identities WHERE user_id = $1")
        .bind(session.user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Administration ----

/// What clients may offer on the sign-in screen, besides passwords.
#[derive(Serialize)]
pub(crate) struct Methods {
    /// Steam sign-in, registration and linking (administrator's choice).
    steam: bool,
    /// Identity keys: on whenever `MUSTER_PUBLIC_URL` is set.
    keys: bool,
}

/// What an administrator can change.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MethodsInput {
    steam: bool,
}

pub(crate) async fn methods(state: &AppState) -> Result<Methods, sqlx::Error> {
    Ok(Methods {
        steam: enabled(state).await?,
        keys: keys::available(state),
    })
}

/// `GET /api/v1/admin/sign-in`.
async fn get_methods(
    State(state): State<AppState>,
    _admin: InstanceAdmin,
) -> ApiResult<Json<Methods>> {
    Ok(Json(methods(&state).await?))
}

/// `PUT /api/v1/admin/sign-in`. Turning Steam off stops new Steam sign-ins
/// and registrations; existing links and sessions stay.
async fn set_methods(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Json(input): Json<MethodsInput>,
) -> ApiResult<Json<Methods>> {
    if input.steam && state.public_origin.is_none() {
        return Err(ApiError::conflict(
            "Steam sign-in needs MUSTER_PUBLIC_URL, the address clients reach this server at",
        ));
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("UPDATE instance_settings SET steam_sign_in = $1")
        .bind(input.steam)
        .execute(&mut *tx)
        .await?;
    audit::record(&mut tx, actor, state.instance_id, "instance.sign_in.update").await?;
    tx.commit().await?;
    Ok(Json(methods(&state).await?))
}

/// Deletes attempts an hour after they expire.
pub async fn purge_attempts(db: &PgPool) -> Result<u64, sqlx::Error> {
    Ok(
        sqlx::query("DELETE FROM steam_sign_ins WHERE expires_at < now() - interval '1 hour'")
            .execute(db)
            .await?
            .rows_affected(),
    )
}

/// Runs `purge_attempts` hourly for the life of the process.
pub async fn run_cleanup(db: PgPool) {
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(60 * 60));
    loop {
        interval.tick().await;
        if let Err(error) = purge_attempts(&db).await {
            tracing::warn!(%error, "Steam sign-in cleanup failed");
        }
    }
}
