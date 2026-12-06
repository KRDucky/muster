//! Interconnect: optional interoperability between independently hosted
//! instances (see `docs/backend/INTERCONNECT.md`). Off by default; while the
//! policy is `disabled` no key exists and nothing is published.

mod admin;
pub mod keys;
mod publish;

use axum::{
    Router,
    routing::{get, post},
};
use sqlx::PgPool;

use crate::AppState;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/admin/interconnect",
            get(admin::get).put(admin::put),
        )
        .route(
            "/api/v1/admin/interconnect/keys/rotate",
            post(admin::rotate),
        )
        .route("/.well-known/muster-interconnect", get(publish::document))
}

/// The instance's Interconnect policy: `disabled` or `approved`.
pub(crate) async fn policy(db: &PgPool) -> sqlx::Result<String> {
    sqlx::query_scalar("SELECT interconnect_policy FROM instance_settings")
        .fetch_one(db)
        .await
}
