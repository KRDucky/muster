//! Client-held identity keys (Backend 02): the desktop client keeps an
//! Ed25519 key pair per profile and proves it holds one by signing a one-time
//! challenge. The server stores only public keys, so there is no secret for
//! it to lose, leak or recover; recovery is the client's backup, or Steam
//! where the account has it linked.
//!
//! The signed message names this server's origin (`MUSTER_PUBLIC_URL`).
//! Clients put the origin of the server they are talking to there, so a
//! malicious server that relays another server's challenge only gets a
//! signature that other server refuses.
//!
//! Verification is `ed25519-dalek`'s `verify_strict`: weak (small-order) keys
//! and non-canonical signatures are refused. No cryptography of our own.

use std::{net::IpAddr, sync::Arc};

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, ClientIp, Json, Path},
    auth::{
        Authenticated, LoginResponse, account_usable, allow_credential_attempt, allow_registration,
        reauthenticate, second_factor, signed_in_tx,
    },
    invite_code, metadata,
    registration::{self, NewAccount, Registered},
};

/// How long a challenge may be signed and used.
const CHALLENGE_SECONDS: i64 = 120;
/// Keys per account: one per device or profile, with room for spares.
const MAX_KEYS: i64 = 10;
/// The first line of every signed message, so a signature made for Muster
/// cannot be mistaken for any other protocol's.
const DOMAIN: &str = "muster-key-auth-v1";

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/key/challenge", post(challenge))
        .route("/api/v1/auth/key/login", post(login))
        .route("/api/v1/auth/key/register", post(register))
        .route("/api/v1/account/keys", get(list).post(add))
        .route("/api/v1/account/keys/{id}/remove", post(remove))
}

/// The exact text a client signs (UTF-8, `\n` line ends, no trailing
/// newline): the domain line, this server's origin, the challenge.
pub fn signed_message(origin: &str, challenge: &str) -> String {
    format!("{DOMAIN}\n{origin}\n{challenge}")
}

/// Key sign-in needs `MUSTER_PUBLIC_URL`, which every signature names.
pub(crate) fn available(state: &AppState) -> bool {
    state.public_origin.is_some()
}

fn origin(state: &AppState) -> ApiResult<Arc<str>> {
    state.public_origin.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "key_sign_in_unavailable",
            "This server does not offer key sign-in (MUSTER_PUBLIC_URL is not set)",
        )
    })
}

fn invalid_signature() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "invalid_key_signature",
        "The signature does not match the key and challenge",
    )
}

fn invalid_challenge() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "invalid_key_challenge",
        "This challenge expired or was already used; request a new one",
    )
}

fn not_registered() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "key_not_registered",
        "No account here uses this key",
    )
}

fn base64_field<const N: usize>(field: &'static str, value: &str) -> ApiResult<[u8; N]> {
    URL_SAFE_NO_PAD
        .decode(value.trim())
        .ok()
        .and_then(|bytes| <[u8; N]>::try_from(bytes).ok())
        .ok_or_else(|| {
            ApiError::validation([(field, "Must be unpadded base64url of the right length")])
        })
}

/// A signature over a challenge, as a client sends it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Signed {
    /// The raw 32-byte Ed25519 public key, unpadded base64url.
    public_key: String,
    challenge: String,
    /// The 64-byte signature of `signed_message`, unpadded base64url.
    signature: String,
}

/// A checked signature whose challenge is not yet spent.
pub(crate) struct Proven {
    public_key: [u8; 32],
    challenge_hash: Vec<u8>,
}

impl Signed {
    /// Checks the signature for this server. Cheap; touches no storage.
    pub(crate) fn verify(&self, origin: &str) -> ApiResult<Proven> {
        let public_key = base64_field::<32>("publicKey", &self.public_key)?;
        let signature = base64_field::<64>("signature", &self.signature)?;
        let challenge_hash =
            invite_code::hash(self.challenge.trim()).ok_or_else(invalid_challenge)?;
        let key = VerifyingKey::from_bytes(&public_key)
            .ok()
            .filter(|key| !key.is_weak())
            .ok_or_else(|| {
                ApiError::validation([("publicKey", "Not a usable Ed25519 public key")])
            })?;
        key.verify_strict(
            signed_message(origin, self.challenge.trim()).as_bytes(),
            &Signature::from_bytes(&signature),
        )
        .map_err(|_| invalid_signature())?;
        Ok(Proven {
            public_key,
            challenge_hash,
        })
    }
}

impl Proven {
    /// Spends the challenge inside the caller's transaction: it stays
    /// usable if the transaction does not commit.
    pub(crate) async fn spend(&self, conn: &mut PgConnection) -> ApiResult<()> {
        let spent = sqlx::query(
            "UPDATE key_challenges SET used_at = now()
             WHERE challenge_hash = $1 AND used_at IS NULL AND expires_at > now()",
        )
        .bind(&self.challenge_hash)
        .execute(conn)
        .await?;
        if spent.rows_affected() == 1 {
            Ok(())
        } else {
            Err(invalid_challenge())
        }
    }
}

// ---- Signing in ----

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Challenge {
    challenge: String,
    expires_in: i64,
}

/// `POST /api/v1/auth/key/challenge`: a challenge to sign, for any use.
async fn challenge(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
) -> ApiResult<(StatusCode, Json<Challenge>)> {
    origin(&state)?;
    if !allow_credential_attempt(client) {
        return Err(ApiError::rate_limited());
    }
    let (challenge, hash) = invite_code::generate()?;
    sqlx::query(
        "INSERT INTO key_challenges (challenge_hash, expires_at)
         VALUES ($1, now() + make_interval(secs => $2))",
    )
    .bind(hash)
    .bind(CHALLENGE_SECONDS as f64)
    .execute(&state.db)
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(Challenge {
            challenge,
            expires_in: CHALLENGE_SECONDS,
        }),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeyLogin {
    #[serde(flatten)]
    signed: Signed,
    two_factor_code: Option<String>,
}

/// `POST /api/v1/auth/key/login`.
async fn login(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    headers: HeaderMap,
    Json(input): Json<KeyLogin>,
) -> ApiResult<Json<LoginResponse>> {
    let proven = input.signed.verify(&origin(&state)?)?;
    let mut tx = state.db.begin().await?;
    proven.spend(&mut tx).await?;
    let account: Option<(Uuid, String, String, Uuid)> = sqlx::query_as(
        "SELECT u.id, u.username, u.status, k.id FROM user_keys k
         JOIN users u ON u.id = k.user_id WHERE k.public_key = $1
         FOR UPDATE OF u",
    )
    .bind(proven.public_key.as_slice())
    .fetch_optional(&mut *tx)
    .await?;
    // Not found rolls back, so the same signature can register instead.
    let (id, username, status, key_id) = account.ok_or_else(not_registered)?;
    account_usable(&status)?;
    second_factor(&mut tx, id, &username, input.two_factor_code.as_deref()).await?;
    sqlx::query("UPDATE user_keys SET last_used_at = now() WHERE id = $1")
        .bind(key_id)
        .execute(&mut *tx)
        .await?;
    let session = signed_in_tx(&mut tx, &state.db, id, &headers, client).await?;
    tx.commit().await?;
    Ok(Json(session))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeyRegister {
    #[serde(flatten)]
    signed: Signed,
    username: String,
    display_name: String,
    email: Option<String>,
    invite_code: Option<String>,
    message: Option<String>,
    label: Option<String>,
}

#[derive(Serialize)]
struct KeyRegistered {
    #[serde(flatten)]
    registered: Registered,
    /// Present when the account is active: the client is signed in at once.
    #[serde(flatten)]
    session: Option<LoginResponse>,
}

pub(crate) fn label_of(label: Option<&str>) -> ApiResult<String> {
    let label = label.map(str::trim).unwrap_or("");
    if label.is_empty() || metadata::single_line_ok(label, 64) {
        Ok(label.to_owned())
    } else {
        Err(ApiError::validation([(
            "label",
            "At most 64 characters on one line",
        )]))
    }
}

/// Adds a proven key to `user_id`, inside the caller's transaction, within
/// the per-account limit.
pub(crate) async fn insert_key(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    proven: &Proven,
    label: &str,
) -> ApiResult<Key> {
    sqlx::query("SELECT 1 FROM users WHERE id = $1 FOR UPDATE")
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM user_keys WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&mut **tx)
        .await?;
    if count >= MAX_KEYS {
        return Err(ApiError::conflict(
            "This account already has 10 keys; remove one first",
        ));
    }
    sqlx::query_as(
        "INSERT INTO user_keys (id, user_id, public_key, label) VALUES ($1, $2, $3, $4)
         RETURNING id, public_key, label, created_at, last_used_at",
    )
    .bind(Uuid::now_v7())
    .bind(user_id)
    .bind(proven.public_key.as_slice())
    .bind(label)
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| match &error {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            ApiError::conflict("This key is already registered here")
        }
        _ => ApiError::internal(error),
    })
}

/// `POST /api/v1/auth/key/register`: an account whose only credential is the
/// key, under the instance's registration policy. Active accounts are signed
/// in in the same call.
async fn register(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    headers: HeaderMap,
    Json(input): Json<KeyRegister>,
) -> ApiResult<(StatusCode, Json<KeyRegistered>)> {
    let proven = input.signed.verify(&origin(&state)?)?;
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
    let label = label_of(input.label.as_deref())?;
    let mut tx = state.db.begin().await?;
    proven.spend(&mut tx).await?;
    let registered = registration::create_account(
        &mut tx,
        &state.db,
        state.instance_id,
        client,
        &account,
        None,
    )
    .await?;
    insert_key(&mut tx, registered.id, &proven, &label).await?;
    let session = if registered.status == "active" {
        Some(signed_in_tx(&mut tx, &state.db, registered.id, &headers, client).await?)
    } else {
        None
    };
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(KeyRegistered {
            registered,
            session,
        }),
    ))
}

// ---- The signed-in account's keys ----

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Key {
    id: Uuid,
    #[serde(serialize_with = "as_base64")]
    public_key: Vec<u8>,
    label: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    last_used_at: Option<OffsetDateTime>,
}

fn as_base64<S: serde::Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&URL_SAFE_NO_PAD.encode(bytes))
}

/// `GET /api/v1/account/keys`.
async fn list(State(state): State<AppState>, session: Authenticated) -> ApiResult<Json<Vec<Key>>> {
    let keys = sqlx::query_as(
        "SELECT id, public_key, label, created_at, last_used_at FROM user_keys
         WHERE user_id = $1 ORDER BY created_at, id",
    )
    .bind(session.user_id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(keys))
}

/// How an account owner confirms a change to how the account signs in: its
/// current password, or a fresh signature by one of its keys. A stolen
/// session alone is not enough.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Confirmation {
    current_password: Option<String>,
    key_proof: Option<Signed>,
}

impl Confirmation {
    pub(crate) async fn check(
        self,
        state: &AppState,
        client: IpAddr,
        user_id: Uuid,
    ) -> ApiResult<()> {
        if let Some(proof) = self.key_proof {
            if !allow_credential_attempt(client) {
                return Err(ApiError::rate_limited());
            }
            let proven = proof.verify(&origin(state)?)?;
            let mut tx = state.db.begin().await?;
            proven.spend(&mut tx).await?;
            let own: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM user_keys WHERE user_id = $1 AND public_key = $2)",
            )
            .bind(user_id)
            .bind(proven.public_key.as_slice())
            .fetch_one(&mut *tx)
            .await?;
            if !own {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "That key does not belong to this account",
                ));
            }
            tx.commit().await?;
            return Ok(());
        }
        let password = self.current_password.ok_or_else(|| {
            ApiError::validation([(
                "currentPassword",
                "Confirm with your current password or a signature by one of your keys (keyProof)",
            )])
        })?;
        reauthenticate(state, client, user_id, password).await?;
        Ok(())
    }
}

/// The ways an account can sign in, read inside the caller's transaction
/// after locking the account.
pub(crate) struct SignInMethods {
    pub(crate) password: bool,
    pub(crate) steam: bool,
    pub(crate) keys: i64,
}

impl SignInMethods {
    pub(crate) async fn of(conn: &mut PgConnection, user_id: Uuid) -> Result<Self, sqlx::Error> {
        sqlx::query("SELECT 1 FROM users WHERE id = $1 FOR UPDATE")
            .bind(user_id)
            .execute(&mut *conn)
            .await?;
        let (password, steam, keys) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM user_credentials WHERE user_id = $1),
                    EXISTS (SELECT 1 FROM user_steam_identities WHERE user_id = $1),
                    (SELECT count(*) FROM user_keys WHERE user_id = $1)",
        )
        .bind(user_id)
        .fetch_one(conn)
        .await?;
        Ok(Self {
            password,
            steam,
            keys,
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddKey {
    /// The new key's signature over its own challenge.
    key: Signed,
    label: Option<String>,
    #[serde(flatten)]
    confirmation: Confirmation,
}

/// `POST /api/v1/account/keys`: adds a key (another device or profile).
async fn add(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    session: Authenticated,
    Json(input): Json<AddKey>,
) -> ApiResult<(StatusCode, Json<Key>)> {
    let origin = origin(&state)?;
    let label = label_of(input.label.as_deref())?;
    let proven = input.key.verify(&origin)?;
    input
        .confirmation
        .check(&state, client, session.user_id)
        .await?;
    let mut tx = state.db.begin().await?;
    proven.spend(&mut tx).await?;
    let key = insert_key(&mut tx, session.user_id, &proven, &label).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(key)))
}

/// `POST /api/v1/account/keys/{id}/remove`: refused for the account's last
/// way to sign in.
async fn remove(
    State(state): State<AppState>,
    ClientIp(client): ClientIp,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(confirmation): Json<Confirmation>,
) -> ApiResult<StatusCode> {
    confirmation.check(&state, client, session.user_id).await?;
    let mut tx = state.db.begin().await?;
    let methods = SignInMethods::of(&mut tx, session.user_id).await?;
    let owned: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM user_keys WHERE id = $1 AND user_id = $2)",
    )
    .bind(id)
    .bind(session.user_id)
    .fetch_one(&mut *tx)
    .await?;
    if !owned {
        return Err(ApiError::not_found());
    }
    if !methods.password && !methods.steam && methods.keys <= 1 {
        return Err(ApiError::conflict(
            "This is the account's only way to sign in; add another key or link Steam first",
        ));
    }
    sqlx::query("DELETE FROM user_keys WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes challenges an hour after they expire.
pub async fn purge_challenges(db: &PgPool) -> Result<u64, sqlx::Error> {
    Ok(
        sqlx::query("DELETE FROM key_challenges WHERE expires_at < now() - interval '1 hour'")
            .execute(db)
            .await?
            .rows_affected(),
    )
}

/// Runs `purge_challenges` hourly for the life of the process.
pub async fn run_cleanup(db: PgPool) {
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(60 * 60));
    loop {
        interval.tick().await;
        if let Err(error) = purge_challenges(&db).await {
            tracing::warn!(%error, "key challenge cleanup failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    const ORIGIN: &str = "https://muster.example.org";

    fn signed(key: &SigningKey, origin: &str, challenge: &str) -> Signed {
        Signed {
            public_key: URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes()),
            challenge: challenge.to_owned(),
            signature: URL_SAFE_NO_PAD.encode(
                key.sign(signed_message(origin, challenge).as_bytes())
                    .to_bytes(),
            ),
        }
    }

    fn key(seed: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed; 32])
    }

    const CHALLENGE: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn accepts_a_signature_for_this_server() {
        let proven = signed(&key(1), ORIGIN, CHALLENGE).verify(ORIGIN).unwrap();
        assert_eq!(proven.public_key, *key(1).verifying_key().as_bytes());
        assert_eq!(Some(proven.challenge_hash), invite_code::hash(CHALLENGE));
    }

    fn code(result: ApiResult<Proven>) -> String {
        match result {
            Ok(_) => "ok".into(),
            Err(error) => error.code().to_owned(),
        }
    }

    #[test]
    fn refuses_signatures_for_other_servers_keys_or_challenges() {
        // Relayed from another server: signed for its origin, not ours.
        assert_eq!(
            code(signed(&key(1), "https://other.example", CHALLENGE).verify(ORIGIN)),
            "invalid_key_signature"
        );
        // Another key's signature.
        let mut forged = signed(&key(1), ORIGIN, CHALLENGE);
        forged.public_key = URL_SAFE_NO_PAD.encode(key(2).verifying_key().as_bytes());
        assert_eq!(code(forged.verify(ORIGIN)), "invalid_key_signature");
        // Signed for one challenge, presented with another.
        let mut swapped = signed(&key(1), ORIGIN, CHALLENGE);
        swapped.challenge = "f".repeat(32);
        assert_eq!(code(swapped.verify(ORIGIN)), "invalid_key_signature");
        // Malformed parts.
        let mut short = signed(&key(1), ORIGIN, CHALLENGE);
        short.signature.pop();
        assert_eq!(code(short.verify(ORIGIN)), "validation_failed");
        let mut bad = signed(&key(1), ORIGIN, CHALLENGE);
        bad.challenge = "not a challenge".into();
        assert_eq!(code(bad.verify(ORIGIN)), "invalid_key_challenge");
    }

    #[test]
    fn refuses_weak_keys() {
        // The identity point: a small-order key that "verifies" anything.
        let mut identity = [0u8; 32];
        identity[0] = 1;
        let weak = Signed {
            public_key: URL_SAFE_NO_PAD.encode(identity),
            challenge: CHALLENGE.into(),
            signature: URL_SAFE_NO_PAD.encode([0u8; 64]),
        };
        assert_eq!(code(weak.verify(ORIGIN)), "validation_failed");
    }

    #[test]
    fn signed_message_is_stable() {
        assert_eq!(
            signed_message(ORIGIN, CHALLENGE),
            "muster-key-auth-v1\nhttps://muster.example.org\n0123456789abcdef0123456789abcdef"
        );
    }
}
