//! Read-only ActivityStreams discovery preview. This deliberately does not
//! accept activities or sign requests yet. See docs/backend/ACTIVITYPUB.md.

use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{Path, Query, State, rejection::QueryRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    AppState,
    api::{ApiError, ApiResult},
};

const AS_CONTEXT: &str = "https://www.w3.org/ns/activitystreams";
const AS_MIME: &str = "application/activity+json";

/// Separate operator opt-in for precisely one public community. Never
/// infer this from registration, public listing, or Interconnect policy.
#[derive(Clone)]
pub struct Preview {
    community: Uuid,
    origin: String,
}

impl Preview {
    pub fn parse(value: Option<&str>, public_url: Option<&reqwest::Url>) -> Result<Option<Self>> {
        let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
            return Ok(None);
        };
        let community =
            Uuid::parse_str(value).context("Invalid MUSTER_ACTIVITYPUB_PREVIEW_COMMUNITY")?;
        let url = public_url.context("ActivityPub preview requires MUSTER_PUBLIC_URL")?;
        ensure!(
            url.scheme() == "https" && url.host_str().is_some(),
            "ActivityPub preview requires an HTTPS MUSTER_PUBLIC_URL"
        );
        Ok(Some(Self {
            community,
            origin: url.origin().ascii_serialization(),
        }))
    }

    fn username(&self) -> String {
        format!("community-{}", self.community)
    }

    fn resource(&self) -> String {
        let authority = self.origin.trim_start_matches("https://");
        format!("acct:{}@{authority}", self.username())
    }

    fn actor_id(&self) -> String {
        format!("{}/activitypub/communities/{}", self.origin, self.community)
    }

    fn actor(&self, name: &str, description: &str) -> Value {
        let id = self.actor_id();
        json!({
            "@context": AS_CONTEXT,
            "id": id,
            "type": "Group",
            "preferredUsername": self.username(),
            "name": name,
            "summary": escape_html(description),
            "inbox": format!("{id}/inbox"),
            "outbox": format!("{id}/outbox")
        })
    }

    fn webfinger(&self) -> Value {
        json!({
            "subject": self.resource(),
            "links": [{
                "rel": "self",
                "type": AS_MIME,
                "href": self.actor_id()
            }]
        })
    }

    fn outbox(&self) -> Value {
        json!({
            "@context": AS_CONTEXT,
            "id": format!("{}/outbox", self.actor_id()),
            "type": "OrderedCollection",
            "totalItems": 0,
            "orderedItems": []
        })
    }
}

/// ActivityStreams summaries are HTML; the stored community description is
/// plain text. Do not let it become executable markup on a remote client.
fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/.well-known/webfinger", get(webfinger))
        .route("/activitypub/communities/{id}", get(actor))
        .route("/activitypub/communities/{id}/outbox", get(outbox))
        .route("/activitypub/communities/{id}/inbox", post(inbox))
}

fn preview(state: &AppState) -> ApiResult<&Preview> {
    state
        .activitypub_preview
        .as_ref()
        .ok_or_else(ApiError::not_found)
}

/// This is the same visibility boundary as the public directory manifest,
/// with the additional explicit preview opt-in. Read only the two fields
/// needed for the actor, never users, channels, roles or member counts.
async fn public_metadata(state: &AppState, preview: &Preview) -> ApiResult<(String, String)> {
    sqlx::query_as(
        "SELECT c.name, c.description FROM communities c
         CROSS JOIN instance_settings s
         WHERE c.id = $1 AND s.public_listing
           AND c.status = 'active' AND c.deleting_at IS NULL
           AND c.recruitment IN ('open', 'application')",
    )
    .bind(preview.community)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(ApiError::not_found)
}

fn matching_preview<'a>(state: &'a AppState, id: &str) -> ApiResult<&'a Preview> {
    let preview = preview(state)?;
    if id != preview.community.to_string() {
        return Err(ApiError::not_found());
    }
    Ok(preview)
}

fn document(body: Value, mime: &'static str) -> Response {
    ([(header::CONTENT_TYPE, mime)], Json(body)).into_response()
}

#[derive(Deserialize)]
struct ResourceQuery {
    resource: String,
}

async fn webfinger(
    State(state): State<AppState>,
    query: std::result::Result<Query<ResourceQuery>, QueryRejection>,
) -> ApiResult<Response> {
    let preview = preview(&state)?;
    let Query(query) = query.map_err(ApiError::from)?;
    if query.resource != preview.resource() {
        return Err(ApiError::not_found());
    }
    public_metadata(&state, preview).await?;
    Ok(document(preview.webfinger(), "application/jrd+json"))
}

async fn actor(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Response> {
    let preview = matching_preview(&state, &id)?;
    let (name, description) = public_metadata(&state, preview).await?;
    Ok(document(preview.actor(&name, &description), AS_MIME))
}

async fn outbox(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Response> {
    let preview = matching_preview(&state, &id)?;
    public_metadata(&state, preview).await?;
    Ok(document(preview.outbox(), AS_MIME))
}

async fn inbox(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Response> {
    let preview = matching_preview(&state, &id)?;
    public_metadata(&state, preview).await?;
    // Fail closed: no signature verification, actor fetch, delivery queue or
    // mutation is wired up in this preview. A success would imply acceptance.
    Err(ApiError::new(
        StatusCode::NOT_IMPLEMENTED,
        "activitypub_preview",
        "Activity delivery is not implemented in the discovery preview",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "01930000-0000-7000-8000-000000000001";

    #[test]
    fn preview_is_explicit_and_requires_https() {
        let https = reqwest::Url::parse("https://muster.example:8443").unwrap();
        let http = reqwest::Url::parse("http://localhost:8781").unwrap();
        assert!(Preview::parse(None, Some(&https)).unwrap().is_none());
        assert!(Preview::parse(Some(" "), None).unwrap().is_none());
        assert!(Preview::parse(Some(ID), None).is_err());
        assert!(Preview::parse(Some(ID), Some(&http)).is_err());
        assert!(Preview::parse(Some("not-a-uuid"), Some(&https)).is_err());
    }

    #[test]
    fn actor_identity_is_canonical_and_summary_is_escaped() {
        let url = reqwest::Url::parse("https://muster.example:8443").unwrap();
        let preview = Preview::parse(Some(ID), Some(&url)).unwrap().unwrap();
        let id = format!("https://muster.example:8443/activitypub/communities/{ID}");
        let actor = preview.actor("Example Guild", "<script>&");
        assert_eq!(actor["id"], id);
        assert_eq!(actor["type"], "Group");
        assert_eq!(actor["summary"], "&lt;script&gt;&amp;");
        assert_eq!(actor["inbox"], format!("{id}/inbox"));
        assert_eq!(
            preview.webfinger()["subject"],
            format!("acct:community-{ID}@muster.example:8443")
        );
        assert_eq!(preview.webfinger()["links"][0]["href"], actor["id"]);
        assert_eq!(preview.outbox()["totalItems"], 0);
        assert!(actor.get("publicKey").is_none());
    }
}
