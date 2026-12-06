//! Bot accounts: accounts a person owns and runs as programs. A bot uses the
//! same REST API and realtime socket as people, with its token in
//! `Authorization: Bearer`, except the account and identity routes behind
//! `auth::people_only`, and creating, joining or applying to communities. It
//! has no password, key or Steam identity, so nobody can sign in as it.
//!
//! Its token is a session that does not expire. Replacing it revokes every
//! earlier one, which also closes the bot's sockets. Bots stop working while
//! their owner is not active, and are deleted with their owner.
//!
//! The owner adds a bot to a community where they hold `community.manage`
//! (Weft decision "Backend 10: bot accounts"); from then on its roles are
//! set like any member's, and it leaves when kicked or banned.

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{get, patch, post},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    communities::{self, record},
    permissions::{self, Need, Permission},
    users::validate,
    webhooks::outbox,
};

/// Bots one person may own.
const MAX_PER_OWNER: i64 = 10;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/bots", get(list).post(create))
        .route("/api/v1/bots/{id}", patch(rename).delete(remove))
        .route("/api/v1/bots/{id}/token", post(replace_token))
}

/// Routes bots use, outside the people-only guard: adding a bot is done by
/// its owner, a person, which `create`'s caller check enforces itself.
pub(crate) fn community_router() -> Router<AppState> {
    Router::new().route("/api/v1/communities/{id}/bots", post(add_to_community))
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Bot {
    id: Uuid,
    username: String,
    display_name: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

macro_rules! columns {
    () => {
        " id, username, display_name, created_at "
    };
}

/// A bot with a token, shown when one is issued.
#[derive(Serialize)]
struct WithToken {
    #[serde(flatten)]
    bot: Bot,
    token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewBot {
    username: String,
    display_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Renamed {
    display_name: String,
}

/// A long-lived token for `bot`, after revoking its earlier ones.
async fn issue(conn: &mut PgConnection, bot: Uuid) -> ApiResult<String> {
    sqlx::query(
        "UPDATE user_sessions SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(bot)
    .execute(&mut *conn)
    .await?;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(ApiError::internal)?;
    let token = hex::encode(bytes);
    sqlx::query(
        "INSERT INTO user_sessions (id, user_id, token_hash, expires_at, user_agent)
         VALUES ($1, $2, $3, 'infinity', 'bot token')",
    )
    .bind(Uuid::now_v7())
    .bind(bot)
    .bind(Sha256::digest(token.as_bytes()).to_vec())
    .execute(&mut *conn)
    .await?;
    Ok(token)
}

/// The caller's bot `id`, locked; `404` for anyone else's.
async fn own(conn: &mut PgConnection, owner: Uuid, id: Uuid) -> ApiResult<()> {
    let found: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM users WHERE id = $1 AND bot_owner_id = $2 FOR UPDATE")
            .bind(id)
            .bind(owner)
            .fetch_optional(conn)
            .await?;
    found.map(|_| ()).ok_or_else(ApiError::not_found)
}

/// `GET /api/v1/bots`: the caller's bots, oldest first.
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
) -> ApiResult<Json<serde_json::Value>> {
    let items: Vec<Bot> = sqlx::query_as(concat!(
        "SELECT",
        columns!(),
        "FROM users WHERE bot_owner_id = $1 ORDER BY id"
    ))
    .bind(session.user_id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

/// `POST /api/v1/bots` `{ username, displayName }`: `201` with its token.
async fn create(
    State(state): State<AppState>,
    session: Authenticated,
    Json(input): Json<NewBot>,
) -> ApiResult<(StatusCode, Json<WithToken>)> {
    let username = input.username.trim().to_ascii_lowercase();
    let mut problems = validate::profile_problems(&input.display_name, None);
    if let Some(problem) = validate::username_problem(&username) {
        problems.push(("username", problem));
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    // Counted under the owner's row lock, so two requests cannot both pass.
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(session.user_id)
        .execute(&mut *tx)
        .await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE bot_owner_id = $1")
        .bind(session.user_id)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_PER_OWNER {
        return Err(ApiError::conflict("An account owns at most 10 bots"));
    }
    let inserted = sqlx::query_as::<_, Bot>(concat!(
        "INSERT INTO users (id, username, display_name, bot_owner_id)
         VALUES ($1, $2, $3, $4) RETURNING",
        columns!()
    ))
    .bind(Uuid::now_v7())
    .bind(&username)
    .bind(input.display_name.trim())
    .bind(session.user_id)
    .fetch_one(&mut *tx)
    .await;
    let bot = match inserted {
        Err(sqlx::Error::Database(db)) if db.is_unique_violation() => {
            return Err(ApiError::validation([(
                "username",
                "This username is taken",
            )]));
        }
        other => other?,
    };
    let token = issue(&mut tx, bot.id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(WithToken { bot, token })))
}

/// `PATCH /api/v1/bots/{id}` `{ displayName }`.
async fn rename(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Renamed>,
) -> ApiResult<Json<Bot>> {
    let problems = validate::profile_problems(&input.display_name, None);
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    own(&mut tx, session.user_id, id).await?;
    let bot: Bot = sqlx::query_as(concat!(
        "UPDATE users SET display_name = $2, updated_at = now() WHERE id = $1 RETURNING",
        columns!()
    ))
    .bind(id)
    .bind(input.display_name.trim())
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(bot))
}

/// `POST /api/v1/bots/{id}/token`: a new token; earlier ones stop working
/// and the bot's sockets close.
async fn replace_token(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<WithToken>> {
    let mut tx = state.db.begin().await?;
    own(&mut tx, session.user_id, id).await?;
    let token = issue(&mut tx, id).await?;
    let bot: Bot = sqlx::query_as(concat!("SELECT", columns!(), "FROM users WHERE id = $1"))
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(WithToken { bot, token }))
}

/// `DELETE /api/v1/bots/{id}`: deletes the bot account. Its messages stay
/// without an author, as for any deleted account.
async fn remove(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    own(&mut tx, session.user_id, id).await?;
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AddBot {
    bot_id: Uuid,
}

/// `POST /api/v1/communities/{id}/bots` `{ botId }`: the bot's owner adds it
/// where they hold `community.manage`. `204`; a bot already there is fine.
/// The bot joins with the default role only.
async fn add_to_community(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<AddBot>,
) -> ApiResult<StatusCode> {
    let session = session.person()?;
    let mut tx = state.db.begin().await?;
    permissions::check(
        &mut tx,
        id,
        session.user_id,
        Need::Permission(Permission::CommunityManage),
    )
    .await?;
    let owned: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM users
                        WHERE id = $1 AND bot_owner_id = $2 AND status = 'active')",
    )
    .bind(input.bot_id)
    .bind(session.user_id)
    .fetch_one(&mut *tx)
    .await?;
    if !owned {
        return Err(ApiError::validation([(
            "botId",
            "Must be one of your bots",
        )]));
    }
    if communities::bans::is_banned(&mut tx, id, input.bot_id).await? {
        return Err(communities::bans::banned());
    }
    let joined = sqlx::query(
        "INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)
         ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(input.bot_id)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if joined {
        record(&mut tx, id, session.user_id, "bot.add", Some(input.bot_id)).await?;
        outbox::member(
            &mut tx,
            state.instance_id,
            id,
            input.bot_id,
            "member.joined",
            ("via", "bot"),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
