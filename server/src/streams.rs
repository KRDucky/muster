//! Live streams in stream channels (MEDIA.md §15): the ones the server
//! carries (a member live with `stream.live`, §13) and external ones, a
//! member's stream on Twitch, YouTube, Kick or a self-hosted Owncast shown
//! in the channel through the platform's player.
//!
//! External players are embedded only from an allowlist of origins: the
//! built-in players below and the owner's own (`MUSTER_EMBED_ORIGINS`, for
//! Owncast). The server checks a stream's player address when it is set and
//! again whenever streams are listed, so taking an origin off the list hides
//! its streams at once. An external stream is public on its platform: the
//! channel's permissions decide only who sees it here.

use std::sync::Arc;

use anyhow::{Result, bail};
use axum::{
    Router,
    extract::State,
    http::StatusCode,
    routing::{delete, get, put},
};
use reqwest::Url;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path},
    auth::Authenticated,
    media::Source,
    permissions::{self, Need, Permission, Scope},
};

/// The platforms' own players, always allowed: the addresses their embed
/// codes use (YouTube's without cookies).
const BUILT_IN: &[(&str, &str)] = &[
    ("https://player.twitch.tv", "twitch"),
    ("https://www.youtube-nocookie.com", "youtube"),
    ("https://player.kick.com", "kick"),
];

const MAX_URL: usize = 2048;
const MAX_TITLE: usize = 100;

/// The origins external players may be embedded from: the built-in ones and
/// the owner's (`MUSTER_EMBED_ORIGINS`), each with its provider.
#[derive(Clone, Debug)]
pub struct EmbedOrigins(Arc<[(String, &'static str)]>);

impl Default for EmbedOrigins {
    fn default() -> Self {
        Self(
            BUILT_IN
                .iter()
                .map(|(origin, provider)| ((*origin).to_owned(), *provider))
                .collect(),
        )
    }
}

impl EmbedOrigins {
    /// Every origin players may be embedded from.
    pub(crate) fn origins(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(origin, _)| origin.as_str())
    }

    /// The built-in origins and the owner's, from `value`: comma-separated
    /// `https://` origins (scheme, host and port only) of self-hosted
    /// Owncast players.
    pub fn parse(value: Option<&str>) -> Result<Self> {
        let mut origins: Vec<(String, &'static str)> = Self::default().0.to_vec();
        for item in value.unwrap_or_default().split(',') {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            let url = Url::parse(item)
                .map_err(|_| anyhow::anyhow!("MUSTER_EMBED_ORIGINS: {item} is not a URL"))?;
            let bare = url.path() == "/" && url.query().is_none() && url.fragment().is_none();
            if url.scheme() != "https"
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || !bare
            {
                bail!("MUSTER_EMBED_ORIGINS: {item} is not an https:// origin");
            }
            let origin = url.origin().ascii_serialization();
            if !origins.iter().any(|(known, _)| *known == origin) {
                origins.push((origin, "owncast"));
            }
        }
        Ok(Self(origins.into()))
    }

    /// The provider of a player address on the list, or `None`: an
    /// `https://` address of a listed origin, without credentials.
    fn provider(&self, url: &Url) -> Option<&'static str> {
        if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        let origin = url.origin().ascii_serialization();
        self.0
            .iter()
            .find(|(known, _)| *known == origin)
            .map(|(_, provider)| *provider)
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/streams/embed-origins", get(origins))
        .route("/api/v1/communities/{id}/streams", get(list))
        .route(
            "/api/v1/channels/{id}/external-stream",
            put(set_external).delete(end_own),
        )
        .route(
            "/api/v1/channels/{id}/external-streams/{user}",
            delete(end_other),
        )
}

/// `GET /api/v1/streams/embed-origins`: where external players may come
/// from, for clients to check an address before offering it.
async fn origins(State(state): State<AppState>, _session: Authenticated) -> Json<Value> {
    let items: Vec<Value> = state
        .embed_origins
        .0
        .iter()
        .map(|(origin, provider)| json!({ "origin": origin, "provider": provider }))
        .collect();
    Json(json!({ "items": items }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct External {
    embed_url: String,
    title: String,
}

/// `PUT /api/v1/channels/{id}/external-stream` `{ embedUrl, title }`: the
/// caller is live on another platform, shown in this stream channel through
/// its player. Needs `stream.live` there. Replaces their earlier one there.
async fn set_external(
    State(state): State<AppState>,
    session: Authenticated,
    Path(channel): Path<Uuid>,
    Json(input): Json<External>,
) -> ApiResult<Json<Value>> {
    let user = session.user_id;
    let title = input.title.trim();
    if title.is_empty() || title.chars().count() > MAX_TITLE {
        return Err(ApiError::validation([(
            "title",
            format!("Between 1 and {MAX_TITLE} characters"),
        )]));
    }
    let url = (input.embed_url.len() <= MAX_URL)
        .then(|| Url::parse(input.embed_url.trim()).ok())
        .flatten();
    let Some((url, provider)) = url.and_then(|url| {
        let provider = state.embed_origins.provider(&url)?;
        Some((url, provider))
    }) else {
        return Err(ApiError::validation([(
            "embedUrl",
            "Not a player address this instance allows (GET /api/v1/streams/embed-origins)",
        )]));
    };
    let mut tx = state.db.begin().await?;
    let found: Option<(Option<Uuid>, String, bool)> =
        sqlx::query_as("SELECT community_id, type, archived FROM channels WHERE id = $1")
            .bind(channel)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((Some(community), kind, archived)) = found else {
        return Err(ApiError::not_found());
    };
    // Unviewable channels are 404, before their type is revealed.
    permissions::check_in_shared(
        &mut tx,
        community,
        user,
        Scope::Channel(channel),
        Need::Permission(Permission::ChannelsView),
    )
    .await?;
    if kind != "stream" {
        return Err(ApiError::invalid_request(
            "External streams belong in stream channels",
        ));
    }
    if archived {
        return Err(ApiError::conflict("This channel is archived"));
    }
    permissions::check_in_shared(
        &mut tx,
        community,
        user,
        Scope::Channel(channel),
        Need::Permission(Permission::StreamLive),
    )
    .await?;
    let (id, started_at): (Uuid, OffsetDateTime) = sqlx::query_as(
        "INSERT INTO external_streams (id, channel_id, community_id, user_id, embed_url, title)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (channel_id, user_id) DO UPDATE
             SET id = EXCLUDED.id, embed_url = EXCLUDED.embed_url, title = EXCLUDED.title,
                 started_at = now()
         RETURNING id, started_at",
    )
    .bind(Uuid::now_v7())
    .bind(channel)
    .bind(community)
    .bind(user)
    .bind(url.as_str())
    .bind(title)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(external_json(
        id, title, user, community, channel, provider, &url, started_at,
    )))
}

#[allow(clippy::too_many_arguments)]
fn external_json(
    id: Uuid,
    title: &str,
    user: Uuid,
    community: Uuid,
    channel: Uuid,
    provider: &str,
    url: &Url,
    started_at: OffsetDateTime,
) -> Value {
    json!({
        "id": id,
        "title": title,
        "broadcasterId": user,
        "communityId": community,
        "channelId": channel,
        "method": "external",
        "provider": provider,
        "publicOnProvider": true,
        "embedUrl": url.as_str(),
        "hlsUrl": null,
        "viewerCount": null,
        "startedAt": started_at.format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
    })
}

/// `DELETE /api/v1/channels/{id}/external-stream`: the caller's external
/// stream there ends. `404` without one.
async fn end_own(
    State(state): State<AppState>,
    session: Authenticated,
    Path(channel): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let ended = sqlx::query("DELETE FROM external_streams WHERE channel_id = $1 AND user_id = $2")
        .bind(channel)
        .bind(session.user_id)
        .execute(&state.db)
        .await?
        .rows_affected();
    if ended == 0 {
        return Err(ApiError::not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/v1/channels/{id}/external-streams/{userId}`: takes someone's
/// external stream off the channel. Needs `channels.manage` there.
async fn end_other(
    State(state): State<AppState>,
    session: Authenticated,
    Path((channel, user)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let community: Option<Uuid> =
        sqlx::query_scalar("SELECT community_id FROM channels WHERE id = $1")
            .bind(channel)
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
    let community = community.ok_or_else(ApiError::not_found)?;
    permissions::check_in_shared(
        &mut tx,
        community,
        session.user_id,
        Scope::Channel(channel),
        Need::Permission(Permission::ChannelsManage),
    )
    .await?;
    let ended = sqlx::query("DELETE FROM external_streams WHERE channel_id = $1 AND user_id = $2")
        .bind(channel)
        .bind(user)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    tx.commit().await?;
    if ended == 0 {
        return Err(ApiError::not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(sqlx::FromRow)]
struct StreamChannel {
    id: Uuid,
    name: String,
    group_id: Option<Uuid>,
    category_id: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct ExternalRow {
    id: Uuid,
    channel_id: Uuid,
    user_id: Uuid,
    embed_url: String,
    title: String,
    started_at: OffsetDateTime,
}

/// `GET /api/v1/communities/{id}/streams`: what is live in the community's
/// stream channels the caller can view, newest first: members live there
/// through the server (`method: "relay"`) and external streams still
/// allowed (by the origin list and by their streamer's `stream.live`).
async fn list(
    State(state): State<AppState>,
    session: Authenticated,
    Path(community): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let mut conn = state.db.acquire().await?;
    let membership = permissions::check(&mut conn, community, session.user_id, Need::View).await?;
    let channels: Vec<StreamChannel> = sqlx::query_as(
        "SELECT id, name, group_id, category_id FROM channels
         WHERE community_id = $1 AND type = 'stream' AND NOT archived",
    )
    .bind(community)
    .fetch_all(&mut *conn)
    .await?;
    let visible: Vec<&StreamChannel> = channels
        .iter()
        .filter(|channel| {
            membership.is_owner
                || membership
                    .in_channel(channel.group_id, channel.category_id, channel.id)
                    .contains(&Permission::ChannelsView)
        })
        .collect();
    let ids: Vec<Uuid> = visible.iter().map(|channel| channel.id).collect();
    let mut items: Vec<(OffsetDateTime, Value)> = Vec::new();

    // External streams, while their origin is allowed and their streamer
    // still may go live there.
    let rows: Vec<ExternalRow> = sqlx::query_as(
        "SELECT id, channel_id, user_id, embed_url, title, started_at FROM external_streams
         WHERE channel_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    for row in rows {
        let Some((url, provider)) = Url::parse(&row.embed_url).ok().and_then(|url| {
            let provider = state.embed_origins.provider(&url)?;
            Some((url, provider))
        }) else {
            continue;
        };
        if !may_go_live(&mut conn, community, row.user_id, row.channel_id).await? {
            continue;
        }
        items.push((
            row.started_at,
            external_json(
                row.id,
                &row.title,
                row.user_id,
                community,
                row.channel_id,
                provider,
                &url,
                row.started_at,
            ),
        ));
    }

    // Members live through the server: a camera or screen in a stream
    // channel (routing takes down any whose sender may not).
    if let Some(media) = state.media() {
        let mut live: Vec<Uuid> = media
            .senders(community)
            .await
            .into_iter()
            .filter(|(_, source)| matches!(source, Source::Camera | Source::Screen))
            .map(|(user, _)| user)
            .collect();
        live.sort();
        live.dedup();
        let states: Vec<(Uuid, Uuid, OffsetDateTime)> = sqlx::query_as(
            "SELECT user_id, channel_id, joined_at FROM voice_states
             WHERE community_id = $1 AND channel_id = ANY($2)",
        )
        .bind(community)
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await?;
        for &(user, channel, joined) in states.iter().filter(|(user, ..)| live.contains(user)) {
            let hls = match &state.hls {
                Some(broadcasts) => broadcasts.url(community, user).await,
                None => None,
            };
            let watching = states.iter().filter(|(_, c, _)| *c == channel).count() - 1;
            let name = visible
                .iter()
                .find(|c| c.id == channel)
                .map(|c| c.name.clone())
                .unwrap_or_default();
            items.push((
                joined,
                json!({
                    "id": user,
                    "title": name,
                    "broadcasterId": user,
                    "communityId": community,
                    "channelId": channel,
                    "method": "relay",
                    "provider": "relay",
                    "publicOnProvider": false,
                    "embedUrl": null,
                    "hlsUrl": hls,
                    "viewerCount": watching,
                    "startedAt": joined.format(&time::format_description::well_known::Rfc3339)
                        .unwrap_or_default(),
                }),
            ));
        }
    }
    items.sort_by_key(|item| std::cmp::Reverse(item.0));
    Ok(Json(
        json!({ "items": items.into_iter().map(|(_, item)| item).collect::<Vec<_>>() }),
    ))
}

/// Whether `user` still has `stream.live` in `channel`.
async fn may_go_live(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
    channel: Uuid,
) -> ApiResult<bool> {
    match permissions::check_in_shared(
        conn,
        community,
        user,
        Scope::Channel(channel),
        Need::Permission(Permission::StreamLive),
    )
    .await
    {
        Ok(_) => Ok(true),
        Err(error) if error.status().is_client_error() => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_player_addresses() {
        let origins = EmbedOrigins::parse(Some(
            " https://watch.example.org , https://live.example.net:8443/",
        ))
        .unwrap();
        let provider = |url: &str| origins.provider(&Url::parse(url).unwrap());
        assert_eq!(
            provider("https://player.twitch.tv/?channel=muster&parent=muster.example"),
            Some("twitch")
        );
        assert_eq!(
            provider("https://www.youtube-nocookie.com/embed/abc"),
            Some("youtube")
        );
        assert_eq!(provider("https://player.kick.com/muster"), Some("kick"));
        assert_eq!(
            provider("https://watch.example.org/embed/video"),
            Some("owncast")
        );
        assert_eq!(
            provider("https://live.example.net:8443/embed/video"),
            Some("owncast")
        );
        for refused in [
            "http://player.twitch.tv/?channel=muster",
            "https://www.youtube.com/embed/abc",
            "https://player.twitch.tv.evil.example/",
            "https://user:pass@player.kick.com/muster",
            "https://live.example.net/embed/video",
            "javascript:alert(1)",
        ] {
            assert_eq!(provider(refused), None, "{refused}");
        }
        for refused in [
            "http://watch.example.org",
            "https://watch.example.org/embed",
            "https://user@watch.example.org",
            "watch.example.org",
            "https://watch.example.org/?a=1",
        ] {
            assert!(EmbedOrigins::parse(Some(refused)).is_err(), "{refused}");
        }
        assert_eq!(EmbedOrigins::parse(None).unwrap().0.len(), BUILT_IN.len());
    }
}
