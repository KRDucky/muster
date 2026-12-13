//! Starter kinds (design 2026-12-12 "Starter kinds for new communities"): a
//! new community can start laid out for what it is, with categories and
//! channels made in the same transaction as the community. The kinds are
//! fixed here; `GET /api/v1/communities/kinds` serves them so clients can
//! preview exactly what a kind makes.
//!
//! Staff-type channels start restricted (Ian, 2026-12-13). Most are already
//! restricted by their type (announcement posting, rules and welcome pages,
//! documents, application review); the ones a type leaves open carry a deny
//! on the default role and an allow for each preset role that keeps the
//! permission (a default-role deny would otherwise take it from Admin too).

use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    api::{ApiError, ApiResult, Json},
    auth::Authenticated,
    permissions::Permission,
};

#[derive(Serialize)]
pub(super) struct Kind {
    id: &'static str,
    name: &'static str,
    summary: &'static str,
    categories: &'static [StarterCategory],
}

#[derive(Serialize)]
pub(super) struct StarterCategory {
    name: &'static str,
    channels: &'static [StarterChannel],
}

#[derive(Serialize)]
pub(super) struct StarterChannel {
    #[serde(rename = "type")]
    kind: &'static str,
    name: &'static str,
    /// The permission this channel keeps for staff, and the preset roles
    /// that keep it.
    #[serde(skip)]
    staff: Option<(Permission, &'static [&'static str])>,
}

const fn open(kind: &'static str, name: &'static str) -> StarterChannel {
    StarterChannel {
        kind,
        name,
        staff: None,
    }
}

const fn staff(
    kind: &'static str,
    name: &'static str,
    permission: Permission,
    roles: &'static [&'static str],
) -> StarterChannel {
    StarterChannel {
        kind,
        name,
        staff: Some((permission, roles)),
    }
}

const LEADERS: &[&str] = &["Admin", "Moderator", "Officer"];
const MODERATORS: &[&str] = &["Admin", "Moderator"];

pub(super) const KINDS: &[Kind] = &[
    Kind {
        id: "milsim",
        name: "Milsim unit",
        summary: "Ops calendar, applications, squad voice",
        categories: &[
            StarterCategory {
                name: "Information",
                channels: &[
                    open("announcement", "announcements"),
                    open("rules", "rules"),
                    open("application", "applications"),
                ],
            },
            StarterCategory {
                name: "Operations",
                channels: &[
                    staff("calendar", "operations", Permission::MessagesSend, LEADERS),
                    open("documents", "briefings"),
                    open("text", "general"),
                ],
            },
            StarterCategory {
                name: "Voice",
                channels: &[
                    staff("net", "command net", Permission::NetTransmit, LEADERS),
                    open("voice", "alpha squad"),
                    open("voice", "bravo squad"),
                ],
            },
        ],
    },
    Kind {
        id: "clan",
        name: "Gaming clan",
        summary: "Chat, LFG, events, voice, clips",
        categories: &[
            StarterCategory {
                name: "Information",
                channels: &[
                    open("announcement", "announcements"),
                    open("rules", "rules"),
                ],
            },
            StarterCategory {
                name: "Community",
                channels: &[
                    open("text", "general"),
                    open("text", "looking for group"),
                    open("calendar", "events"),
                    open("media", "clips"),
                ],
            },
            StarterCategory {
                name: "Voice",
                channels: &[open("voice", "lounge"), open("voice", "squad up")],
            },
        ],
    },
    Kind {
        id: "friends",
        name: "Friends",
        summary: "Chat, voice, media",
        categories: &[StarterCategory {
            name: "Hangout",
            channels: &[
                open("text", "general"),
                open("media", "media"),
                open("voice", "hangout"),
            ],
        }],
    },
    Kind {
        id: "creator",
        name: "Community or creator",
        summary: "Welcome, forum, stream, polls",
        categories: &[
            StarterCategory {
                name: "Start here",
                channels: &[
                    open("welcome", "welcome"),
                    open("rules", "rules"),
                    open("announcement", "announcements"),
                ],
            },
            StarterCategory {
                name: "Community",
                channels: &[
                    open("text", "general"),
                    open("forum", "forum"),
                    staff("poll", "polls", Permission::MessagesSend, MODERATORS),
                ],
            },
            StarterCategory {
                name: "Live",
                channels: &[open("stream", "stream"), open("voice", "stage")],
            },
        ],
    },
    Kind {
        id: "blank",
        name: "Blank",
        summary: "Start empty",
        categories: &[],
    },
];

/// The kind a create asked for: `None` for none or `blank`; `400` keyed
/// `kind` for one this server does not have.
pub(super) fn resolve(kind: Option<&str>) -> ApiResult<Option<&'static Kind>> {
    match kind {
        None | Some("blank") => Ok(None),
        Some(id) => KINDS
            .iter()
            .find(|k| k.id == id)
            .map(Some)
            .ok_or_else(|| ApiError::validation([("kind", "Unknown community kind")])),
    }
}

/// `GET /api/v1/communities/kinds`: every kind and what it makes.
pub(super) async fn list(_: Authenticated) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "items": KINDS }))
}

/// Makes `kind`'s categories and channels in `community`, which already has
/// its preset roles. Not audited one by one: they are part of the creation.
pub(super) async fn lay_out(
    conn: &mut PgConnection,
    community: Uuid,
    kind: &Kind,
) -> Result<(), sqlx::Error> {
    for (i, category) in kind.categories.iter().enumerate() {
        let category_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO channel_categories (id, community_id, name, position)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(category_id)
        .bind(community)
        .bind(category.name)
        .bind(i32::try_from(i).unwrap_or(i32::MAX))
        .execute(&mut *conn)
        .await?;
        for (j, channel) in category.channels.iter().enumerate() {
            let channel_id = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO channels (id, community_id, category_id, type, name, topic, position)
                 VALUES ($1, $2, $3, $4, $5, '', $6)",
            )
            .bind(channel_id)
            .bind(community)
            .bind(category_id)
            .bind(channel.kind)
            .bind(channel.name)
            .bind(i32::try_from(j).unwrap_or(i32::MAX))
            .execute(&mut *conn)
            .await?;
            if let Some((permission, roles)) = channel.staff {
                restrict(conn, community, channel_id, permission, roles).await?;
            }
        }
    }
    Ok(())
}

/// Denies `permission` to the default role in `channel` and allows it to each
/// of `roles`. A role missing by name is an error, not a silent skip.
async fn restrict(
    conn: &mut PgConnection,
    community: Uuid,
    channel: Uuid,
    permission: Permission,
    roles: &[&str],
) -> Result<(), sqlx::Error> {
    let name = [permission.name()];
    let empty: [&str; 0] = [];
    let default_role: Uuid =
        sqlx::query_scalar("SELECT id FROM community_roles WHERE community_id = $1 AND is_default")
            .bind(community)
            .fetch_one(&mut *conn)
            .await?;
    let mut rows = vec![(default_role, &empty[..], &name[..])];
    for role in roles {
        let id: Uuid = sqlx::query_scalar(
            "SELECT id FROM community_roles WHERE community_id = $1 AND name = $2 AND NOT is_default",
        )
        .bind(community)
        .bind(role)
        .fetch_one(&mut *conn)
        .await?;
        rows.push((id, &name[..], &empty[..]));
    }
    for (role, allow, deny) in rows {
        sqlx::query(
            "INSERT INTO permission_overrides (id, community_id, channel_id, role_id, allow, deny)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(Uuid::now_v7())
        .bind(community)
        .bind(channel)
        .bind(role)
        .bind(allow)
        .bind(deny)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::PRESET_ROLES;

    #[test]
    fn every_channel_is_a_real_type() {
        for kind in KINDS {
            for channel in kind.categories.iter().flat_map(|c| c.channels) {
                assert!(
                    super::super::channels::CHANNEL_TYPES.contains(&channel.kind),
                    "{}: {}",
                    kind.id,
                    channel.kind
                );
            }
        }
    }

    #[test]
    fn staff_channels_name_preset_roles_and_a_channel_permission() {
        for kind in KINDS {
            for channel in kind.categories.iter().flat_map(|c| c.channels) {
                let Some((permission, roles)) = channel.staff else {
                    continue;
                };
                assert!(permission.channel_scoped(), "{}: {}", kind.id, channel.name);
                for role in roles {
                    assert!(
                        PRESET_ROLES.iter().any(|(name, _)| name == role),
                        "{}: no preset role {role}",
                        kind.id
                    );
                }
            }
        }
    }

    #[test]
    fn the_web_clients_mock_matches() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../app/src/mocks/starterKinds.json"
        );
        let mock: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect(path)).unwrap();
        assert_eq!(
            serde_json::to_value(KINDS).unwrap(),
            mock,
            "update app/src/mocks/starterKinds.json to match"
        );
    }
}
