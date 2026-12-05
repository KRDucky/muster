//! Availability (Backend 08): the hours members of a `scheduling` channel
//! say they are free, as a heatmap for finding a time that suits most of
//! them (the client's `AvailabilityPanel`).
//!
//! Each hour is the start of a UTC hour, so members in different time zones
//! line up. Whoever can view the channel marks their own hours and sees how
//! many members are free in each; who is free is not shown. Only members
//! who can view the channel now are counted.

use axum::{Router, extract::State, http::StatusCode, routing::get};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Path, Query},
    auth::Authenticated,
    documents::Space,
    permissions::{self, Need},
};

const SCHEDULING_CHANNELS: &[&str] = &["scheduling"];
/// Widest window one read may cover.
const MAX_WINDOW_DAYS: i64 = 31;
/// Most hours one change may name: a week.
const MAX_HOURS: usize = 168;
/// How far back and ahead members may mark hours.
const PAST_DAYS: i64 = 1;
const AHEAD_DAYS: i64 = 90;
/// Marks older than this are dropped when their owner next changes theirs.
const KEEP_DAYS: i64 = 30;

pub(crate) fn router() -> Router<AppState> {
    Router::new().route("/api/v1/channels/{id}/availability", get(show).put(change))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Window {
    #[serde(with = "time::serde::rfc3339")]
    from: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    to: OffsetDateTime,
}

/// One hour at least one member is free (`AvailabilitySlot` in the client,
/// as an instant instead of a local day and hour).
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Slot {
    #[serde(with = "time::serde::rfc3339")]
    hour: OffsetDateTime,
    available_count: i64,
    /// Whether the caller is free then.
    mine: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Availability {
    /// Members who can view the channel.
    member_count: usize,
    /// Hours in the window with anyone free, in order; others have none.
    slots: Vec<Slot>,
}

/// `GET /api/v1/channels/{id}/availability?from&to` (can view): the hours
/// in `[from, to)`, at most 31 days, with how many members are free.
async fn show(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Query(window): Query<Window>,
) -> ApiResult<Json<Availability>> {
    if window.to <= window.from || window.to - window.from > Duration::days(MAX_WINDOW_DAYS) {
        return Err(ApiError::validation([(
            "to",
            "After from, and at most 31 days later",
        )]));
    }
    let mut tx = state.db.begin().await?;
    let space = Space::open(
        &mut tx,
        id,
        session.user_id,
        Need::View,
        SCHEDULING_CHANNELS,
    )
    .await?;
    let community = space.membership.community_id;
    let members: Vec<Uuid> =
        sqlx::query_scalar("SELECT user_id FROM community_members WHERE community_id = $1")
            .bind(community)
            .fetch_all(&mut *tx)
            .await?;
    let viewers = permissions::channel_viewers(&mut tx, community, id, &members).await?;
    let slots = sqlx::query_as(
        "SELECT hour, count(*) AS available_count, bool_or(user_id = $4) AS mine
         FROM availability
         WHERE channel_id = $1 AND hour >= $2 AND hour < $3 AND user_id = ANY($5)
         GROUP BY hour ORDER BY hour",
    )
    .bind(id)
    .bind(window.from)
    .bind(window.to)
    .bind(session.user_id)
    .bind(&viewers)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(Availability {
        member_count: viewers.len(),
        slots,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    /// Starts of UTC hours.
    #[serde(with = "hours")]
    hours: Vec<OffsetDateTime>,
    available: bool,
}

mod hours {
    use serde::{Deserialize, Deserializer};
    use time::{OffsetDateTime, format_description::well_known::Rfc3339};

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<OffsetDateTime>, D::Error> {
        Vec::<String>::deserialize(deserializer)?
            .iter()
            .map(|hour| OffsetDateTime::parse(hour, &Rfc3339).map_err(serde::de::Error::custom))
            .collect()
    }
}

/// `PUT /api/v1/channels/{id}/availability` `{ hours, available }` (can
/// view): marks up to 168 of the caller's hours free or not. Each hour is
/// the start of a UTC hour from a day ago to 90 days ahead. `204`.
async fn change(
    State(state): State<AppState>,
    session: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<Change>,
) -> ApiResult<StatusCode> {
    let now = OffsetDateTime::now_utc();
    let earliest = now - Duration::days(PAST_DAYS);
    let latest = now + Duration::days(AHEAD_DAYS);
    if input.hours.is_empty() || input.hours.len() > MAX_HOURS {
        return Err(ApiError::validation([("hours", "1 to 168 hours")]));
    }
    if input.hours.iter().any(|hour| {
        let utc = hour.to_offset(time::UtcOffset::UTC);
        utc.minute() != 0
            || utc.second() != 0
            || utc.nanosecond() != 0
            || *hour < earliest
            || *hour > latest
    }) {
        return Err(ApiError::validation([(
            "hours",
            "Starts of UTC hours, from a day ago to 90 days ahead",
        )]));
    }
    let mut tx = state.db.begin().await?;
    let space = Space::open(
        &mut tx,
        id,
        session.user_id,
        Need::Active,
        SCHEDULING_CHANNELS,
    )
    .await?;
    space.ensure_open(&mut tx).await?;
    if input.available {
        sqlx::query(
            "INSERT INTO availability (channel_id, user_id, hour)
             SELECT $1, $2, unnest($3::timestamptz[])
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(session.user_id)
        .bind(&input.hours)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query(
            "DELETE FROM availability WHERE channel_id = $1 AND user_id = $2 AND hour = ANY($3)",
        )
        .bind(id)
        .bind(session.user_id)
        .bind(&input.hours)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("DELETE FROM availability WHERE channel_id = $1 AND user_id = $2 AND hour < $3")
        .bind(id)
        .bind(session.user_id)
        .bind(now - Duration::days(KEEP_DAYS))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
