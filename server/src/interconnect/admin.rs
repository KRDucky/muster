//! Administrator controls for Interconnect: turning it on and off, and
//! rotating the instance key. Each change is audited in its transaction.

use axum::{extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};

use super::keys::{self, PublishedKey};
use crate::{
    AppState,
    api::{ApiError, ApiResult, Json},
    audit,
    auth::InstanceAdmin,
};

/// Accepted policies. Interconnect 1.3 adds `restricted` and `public`.
const POLICIES: &[&str] = &["disabled", "approved"];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Overview {
    policy: String,
    /// `MUSTER_PUBLIC_URL`; Interconnect cannot be turned on without it.
    public_url: Option<String>,
    keys: Vec<PublishedKey>,
}

async fn overview(state: &AppState) -> ApiResult<Json<Overview>> {
    Ok(Json(Overview {
        policy: super::policy(&state.db).await?,
        public_url: state.public_origin.as_deref().map(str::to_owned),
        keys: keys::published(&state.db).await?,
    }))
}

/// `GET /api/v1/admin/interconnect`
pub(super) async fn get(
    State(state): State<AppState>,
    InstanceAdmin(_): InstanceAdmin,
) -> ApiResult<Json<Overview>> {
    overview(&state).await
}

#[derive(Deserialize)]
pub(super) struct PolicyInput {
    policy: String,
}

/// `PUT /api/v1/admin/interconnect`: sets the policy. Turning Interconnect on
/// creates the instance key the first time and reuses it afterwards.
pub(super) async fn put(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Json(input): Json<PolicyInput>,
) -> ApiResult<Json<Overview>> {
    let policy = input.policy.trim();
    if !POLICIES.contains(&policy) {
        return Err(ApiError::validation([(
            "policy",
            "Must be \"disabled\" or \"approved\"",
        )]));
    }
    if policy != "disabled" && state.public_origin.is_none() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "public_url_required",
            "Interconnect needs MUSTER_PUBLIC_URL, which peers use to reach this server",
        ));
    }
    let mut tx = state.db.begin().await?;
    // The row lock serialises concurrent changes, so at most one key is made.
    sqlx::query("SELECT 1 FROM instance_settings FOR UPDATE")
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE instance_settings SET interconnect_policy = $1, updated_at = now()")
        .bind(policy)
        .execute(&mut *tx)
        .await?;
    if policy != "disabled" {
        keys::ensure_active(&mut tx)
            .await
            .map_err(ApiError::internal)?;
    }
    audit::record(
        &mut tx,
        actor,
        state.instance_id,
        "interconnect.policy.update",
    )
    .await?;
    tx.commit().await?;
    overview(&state).await
}

#[derive(Deserialize)]
pub(super) struct RotateInput {
    compromised: bool,
}

/// `POST /api/v1/admin/interconnect/keys/rotate`
pub(super) async fn rotate(
    State(state): State<AppState>,
    InstanceAdmin(actor): InstanceAdmin,
    Json(input): Json<RotateInput>,
) -> ApiResult<Json<Overview>> {
    let mut tx = state.db.begin().await?;
    let policy: String =
        sqlx::query_scalar("SELECT interconnect_policy FROM instance_settings FOR UPDATE")
            .fetch_one(&mut *tx)
            .await?;
    if policy == "disabled" {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "interconnect_disabled",
            "Turn Interconnect on before rotating its key",
        ));
    }
    keys::rotate(&mut tx, state.instance_id, input.compromised)
        .await
        .map_err(ApiError::internal)?;
    audit::record(&mut tx, actor, state.instance_id, "interconnect.key.rotate").await?;
    tx.commit().await?;
    overview(&state).await
}
