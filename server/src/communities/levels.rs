//! Experience and levels, off until a community turns them on (Weft
//! decision "Backend 08: recurrence, RSVP limits and XP/levels").
//!
//! Members earn `ACTIVITY_XP` for a message, a forum post, a new or saved
//! document, or a document comment, at most once a minute per community,
//! and `ATTENDANCE_XP` when an event's host marks them as having attended.
//! Level `n` takes `100·n²` XP. Reaching a level grants the roles set as its
//! rewards; losing XP later (attendance unmarked) keeps them, as does a
//! moderator taking them away for good. Leaving the community forgets a
//! member's XP.

use axum::extract::State;
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::collections::HashSet;
use uuid::Uuid;

use super::{record, roles::locate};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json, Page, PageQuery, Path, Query},
    auth::Authenticated,
    permissions::{self, Need, Permission},
};

/// XP for one award of activity.
const ACTIVITY_XP: i64 = 10;
/// XP for attending an event occurrence.
const ATTENDANCE_XP: i64 = 50;
/// Reward entries per community.
const MAX_REWARDS: usize = 50;
/// Highest level a reward may be set for.
const MAX_LEVEL: i32 = 1000;

/// The level `xp` reaches: the largest `n` with `100·n² <= xp`.
pub(crate) fn level(xp: i64) -> i32 {
    i32::try_from((xp.max(0) / 100).isqrt()).unwrap_or(i32::MAX)
}

/// XP needed for `level`.
pub(crate) fn level_xp(level: i32) -> i64 {
    100i64.saturating_mul(i64::from(level).pow(2))
}

/// Adds `amount` XP to `user` in `community` if levels are on there and
/// they are a member, and grants the rewards of any level reached. With
/// `activity`, only if activity earned them nothing in the last minute.
/// Returns the XP added. Callers hold the community lock (shared at
/// least), so reward roles cannot be deleted meanwhile.
async fn award(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
    amount: i64,
    activity: bool,
) -> Result<i64, sqlx::Error> {
    let total: Option<i64> = sqlx::query_scalar(
        "INSERT INTO member_xp (community_id, user_id, xp, activity_at)
         SELECT c.id, m.user_id, $3, CASE WHEN $4 THEN now() END
         FROM communities c
         JOIN community_members m ON m.community_id = c.id AND m.user_id = $2
         WHERE c.id = $1 AND c.levels_enabled
         ON CONFLICT (community_id, user_id) DO UPDATE
         SET xp = member_xp.xp + EXCLUDED.xp,
             activity_at = coalesce(EXCLUDED.activity_at, member_xp.activity_at)
         WHERE NOT $4 OR member_xp.activity_at IS NULL
            OR member_xp.activity_at <= EXCLUDED.activity_at - interval '1 minute'
         RETURNING xp",
    )
    .bind(community)
    .bind(user)
    .bind(amount)
    .bind(activity)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(total) = total else {
        return Ok(0);
    };
    let (from, to) = (level(total - amount), level(total));
    if to > from {
        let granted: Vec<Uuid> = sqlx::query_scalar(
            "INSERT INTO community_member_roles (community_id, user_id, role_id)
             SELECT DISTINCT community_id, $2, role_id FROM level_rewards
             WHERE community_id = $1 AND level > $3 AND level <= $4
             ON CONFLICT DO NOTHING
             RETURNING role_id",
        )
        .bind(community)
        .bind(user)
        .bind(from)
        .bind(to)
        .fetch_all(&mut *conn)
        .await?;
        if !granted.is_empty() {
            record(conn, community, user, "member.level.reward", Some(user)).await?;
        }
    }
    Ok(amount)
}

/// Awards `ACTIVITY_XP` for activity, at most once a minute.
pub(crate) async fn award_activity(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
) -> Result<(), sqlx::Error> {
    award(conn, community, user, ACTIVITY_XP, true).await?;
    Ok(())
}

/// Awards `ATTENDANCE_XP`; returns what was added (`0` while levels are off).
pub(crate) async fn award_attendance(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
) -> Result<i64, sqlx::Error> {
    award(conn, community, user, ATTENDANCE_XP, false).await
}

/// Takes back `amount` XP awarded earlier, never below zero. Rewards stay.
pub(crate) async fn take_back(
    conn: &mut PgConnection,
    community: Uuid,
    user: Uuid,
    amount: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE member_xp SET xp = greatest(xp - $3, 0)
         WHERE community_id = $1 AND user_id = $2",
    )
    .bind(community)
    .bind(user)
    .bind(amount)
    .execute(conn)
    .await?;
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, Hash, sqlx::FromRow)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Reward {
    level: i32,
    role_id: Uuid,
}

/// A member's standing.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Standing {
    xp: i64,
    level: i32,
    /// XP at which the current level was reached.
    level_xp: i64,
    /// XP needed for the next level.
    next_level_xp: i64,
}

impl Standing {
    fn new(xp: i64) -> Self {
        let level = level(xp);
        Self {
            xp,
            level,
            level_xp: level_xp(level),
            next_level_xp: level_xp(level.saturating_add(1)),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Levels {
    enabled: bool,
    /// By level, then role.
    rewards: Vec<Reward>,
    /// The caller's standing.
    me: Standing,
}

async fn load(conn: &mut PgConnection, community: Uuid, user: Uuid) -> ApiResult<Levels> {
    let (enabled, xp): (bool, i64) = sqlx::query_as(
        "SELECT c.levels_enabled,
                coalesce((SELECT x.xp FROM member_xp x
                          WHERE x.community_id = c.id AND x.user_id = $2), 0)
         FROM communities c WHERE c.id = $1",
    )
    .bind(community)
    .bind(user)
    .fetch_one(&mut *conn)
    .await?;
    let rewards = current_rewards(conn, community).await?;
    Ok(Levels {
        enabled,
        rewards,
        me: Standing::new(xp),
    })
}

async fn current_rewards(conn: &mut PgConnection, community: Uuid) -> ApiResult<Vec<Reward>> {
    Ok(sqlx::query_as(
        "SELECT level, role_id FROM level_rewards WHERE community_id = $1
         ORDER BY level, role_id",
    )
    .bind(community)
    .fetch_all(conn)
    .await?)
}

/// `GET /api/v1/communities/{id}/levels`: members see the settings and
/// their own standing.
pub(super) async fn show(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Levels>> {
    let mut conn = state.db.acquire().await?;
    permissions::check(&mut conn, id, user.user_id, Need::View).await?;
    Ok(Json(load(&mut conn, id, user.user_id).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct LevelsInput {
    enabled: bool,
    rewards: Vec<Reward>,
}

/// `PUT /api/v1/communities/{id}/levels` `{ enabled, rewards }`:
/// `community.manage`. Adding or removing a reward also takes what
/// assigning its role takes: `roles.manage`, a higher role, and every
/// permission it carries.
pub(super) async fn update(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Json(input): Json<LevelsInput>,
) -> ApiResult<Json<Levels>> {
    if input.rewards.len() > MAX_REWARDS {
        return Err(ApiError::validation([(
            "rewards",
            format!("At most {MAX_REWARDS} rewards"),
        )]));
    }
    let mut problems = Vec::new();
    let mut wanted = HashSet::new();
    for (index, reward) in input.rewards.iter().enumerate() {
        if !(1..=MAX_LEVEL).contains(&reward.level) {
            problems.push((
                format!("rewards.{index}.level"),
                format!("Between 1 and {MAX_LEVEL}"),
            ));
        } else if !wanted.insert(reward.clone()) {
            problems.push((format!("rewards.{index}"), "Listed twice".to_owned()));
        }
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let mut tx = state.db.begin().await?;
    let me = permissions::check(
        &mut tx,
        id,
        user.user_id,
        Need::Permission(Permission::CommunityManage),
    )
    .await?;
    let current: HashSet<Reward> = current_rewards(&mut tx, id).await?.into_iter().collect();
    for (index, reward) in input.rewards.iter().enumerate() {
        if current.contains(reward) {
            continue;
        }
        let field = format!("rewards.{index}.roleId");
        let (position, is_default, granted) = match locate(&mut tx, id, reward.role_id).await {
            Ok(found) => found,
            Err(_) => return Err(ApiError::validation([(field, "No such role")])),
        };
        if is_default {
            return Err(ApiError::validation([(
                field,
                "Every member has the default role",
            )]));
        }
        may_assign(&me, position, &granted)?;
    }
    for reward in current.difference(&wanted) {
        let (position, _, granted) = locate(&mut tx, id, reward.role_id).await?;
        may_assign(&me, position, &granted)?;
    }
    sqlx::query("UPDATE communities SET levels_enabled = $2 WHERE id = $1")
        .bind(id)
        .bind(input.enabled)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM level_rewards WHERE community_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let (levels, roles): (Vec<i32>, Vec<Uuid>) = input
        .rewards
        .iter()
        .map(|reward| (reward.level, reward.role_id))
        .unzip();
    sqlx::query(
        "INSERT INTO level_rewards (community_id, level, role_id)
         SELECT $1, level, role_id FROM unnest($2::int[], $3::uuid[]) AS r(level, role_id)",
    )
    .bind(id)
    .bind(&levels)
    .bind(&roles)
    .execute(&mut *tx)
    .await?;
    record(&mut tx, id, user.user_id, "levels.update", None).await?;
    let levels = load(&mut tx, id, user.user_id).await?;
    tx.commit().await?;
    Ok(Json(levels))
}

/// `403` unless `me` may assign a role at `position` carrying `granted`.
fn may_assign(
    me: &permissions::Membership,
    position: i32,
    granted: &[Permission],
) -> ApiResult<()> {
    if me.has(Permission::RolesManage) && me.outranks(position) && me.may_grant(granted) {
        Ok(())
    } else {
        Err(ApiError::forbidden())
    }
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Ranked {
    /// 1 for the most XP; members with the same XP share a rank.
    rank: i64,
    user_id: Uuid,
    username: String,
    display_name: String,
    xp: i64,
    #[sqlx(skip)]
    level: i32,
}

/// Cursor for the leaderboard order: `<user id>.<xp>`.
fn rank_cursor(row: &Ranked) -> String {
    format!("{}.{}", row.user_id, row.xp)
}

fn parse_rank_cursor(cursor: &str) -> ApiResult<(Uuid, i64)> {
    let invalid = || ApiError::invalid_request("Invalid cursor");
    let (id, xp) = cursor.split_once('.').ok_or_else(invalid)?;
    Ok((
        Uuid::parse_str(id).map_err(|_| invalid())?,
        xp.parse().map_err(|_| invalid())?,
    ))
}

/// `GET /api/v1/communities/{id}/levels/members?cursor&limit`: members
/// who have earned XP, most first. `409` while levels are off.
pub(super) async fn leaderboard(
    State(state): State<AppState>,
    user: Authenticated,
    Path(id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Ranked>>> {
    let after = page.cursor.as_deref().map(parse_rank_cursor).transpose()?;
    let mut conn = state.db.acquire().await?;
    permissions::check(&mut conn, id, user.user_id, Need::View).await?;
    let enabled: bool = sqlx::query_scalar("SELECT levels_enabled FROM communities WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *conn)
        .await?;
    if !enabled {
        return Err(ApiError::conflict("Levels are off in this community"));
    }
    let mut rows: Vec<Ranked> = sqlx::query_as(
        "SELECT * FROM (
             SELECT rank() OVER (ORDER BY x.xp DESC) AS rank,
                    x.user_id, u.username, u.display_name, x.xp
             FROM member_xp x JOIN users u ON u.id = x.user_id
             WHERE x.community_id = $1 AND x.xp > 0
         ) ranked
         WHERE $2::uuid IS NULL OR xp < $3 OR (xp = $3 AND user_id > $2)
         ORDER BY xp DESC, user_id
         LIMIT $4",
    )
    .bind(id)
    .bind(after.map(|(user, _)| user))
    .bind(after.map(|(_, xp)| xp))
    .bind(page.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    for row in &mut rows {
        row.level = level(row.xp);
    }
    Ok(Json(Page::from_rows(rows, &page, rank_cursor)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_follow_the_square_curve() {
        assert_eq!(level(0), 0);
        assert_eq!(level(-5), 0);
        assert_eq!(level(99), 0);
        assert_eq!(level(100), 1);
        assert_eq!(level(399), 1);
        assert_eq!(level(400), 2);
        assert_eq!(level(10_000), 10);
        assert_eq!(level(i64::MAX), 303_700_049);
        assert_eq!(level_xp(0), 0);
        assert_eq!(level_xp(3), 900);
        assert_eq!(level_xp(i32::MAX), i64::MAX);
        for xp in [0, 1, 99, 100, 101, 2_499, 2_500, 1_000_000] {
            let n = level(xp);
            assert!(level_xp(n) <= xp && xp < level_xp(n + 1));
        }
    }

    #[test]
    fn standing_spans_the_current_level() {
        let standing = Standing::new(450);
        assert_eq!(
            (standing.level, standing.level_xp, standing.next_level_xp),
            (2, 400, 900)
        );
    }

    #[test]
    fn rank_cursor_round_trip_and_rejection() {
        let id = Uuid::now_v7();
        assert_eq!(parse_rank_cursor(&format!("{id}.42")).unwrap(), (id, 42));
        assert!(parse_rank_cursor("nope").is_err());
        assert!(parse_rank_cursor(&format!("{id}.x")).is_err());
        assert!(parse_rank_cursor("x.1").is_err());
    }
}
