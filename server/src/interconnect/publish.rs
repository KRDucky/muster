//! `GET /.well-known/muster-interconnect`: what peers need to recognise this
//! instance. Separate from the directory manifest `/.well-known/muster`, so
//! an instance can be peerable without being listed (decision D4).

use axum::{
    extract::State,
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use uuid::Uuid;

use super::keys::{self, PublishedKey};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json},
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    software: &'static str,
    interconnect: Versions,
    instance_id: Uuid,
    /// Where peers reach this instance now. A locator, not the identity.
    origin: String,
    policy: String,
    keys: Vec<PublishedKey>,
}

#[derive(Serialize)]
struct Versions {
    versions: &'static [&'static str],
}

/// `404` while Interconnect is disabled or `MUSTER_PUBLIC_URL` is unset.
pub(super) async fn document(State(state): State<AppState>) -> ApiResult<Response> {
    let policy = super::policy(&state.db).await?;
    let Some(origin) = state.public_origin.as_deref() else {
        return Err(ApiError::not_found());
    };
    if policy == "disabled" {
        return Err(ApiError::not_found());
    }
    let mut response = Json(Document {
        software: "muster",
        interconnect: Versions { versions: &["1"] },
        instance_id: state.instance_id,
        origin: origin.to_owned(),
        policy,
        keys: keys::published(&state.db).await?,
    })
    .into_response();
    // Public and identical for everyone; peers may keep it briefly.
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    Ok(response)
}
