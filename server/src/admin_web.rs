//! Embedded instance administration: the static WebUI under `/admin` and the
//! instance-admin API under `/api/v1/admin`.

use axum::{
    Router,
    extract::State,
    http::header,
    response::{Html, IntoResponse},
    routing::{get, patch, post},
};
use serde::Serialize;
use uuid::Uuid;

mod address_bans;
mod addresses;
mod users;

use crate::{
    AppState,
    api::{ApiResult, Json},
    auth::InstanceAdmin,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Overview {
    instance_id: Uuid,
    version: &'static str,
    accounts: i64,
    active_accounts: i64,
    pending_accounts: i64,
    administrators: i64,
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/admin", get(page))
        .route("/admin/", get(page))
        .route("/admin/app.js", get(script))
        .route("/admin/style.css", get(styles))
        .route("/api/v1/admin/overview", get(overview))
        .route("/api/v1/admin/users", get(users::list).post(users::create))
        .route("/api/v1/admin/users/{id}", patch(users::update))
        .route("/api/v1/admin/users/{id}/approve", post(users::approve))
        .route("/api/v1/admin/users/{id}/deny", post(users::deny))
        .route(
            "/api/v1/admin/users/{id}/sessions/revoke",
            post(users::revoke),
        )
        .route(
            "/api/v1/admin/users/{id}/password",
            post(users::reset_password),
        )
        .route(
            "/api/v1/admin/users/{id}/2fa/reset",
            post(users::reset_two_factor),
        )
        .route(
            "/api/v1/admin/users/{id}/sessions",
            get(addresses::user_sessions),
        )
        .route("/api/v1/admin/addresses", get(addresses::list_shared))
        .route("/api/v1/admin/addresses/{tag}", get(addresses::lookup))
        .route(
            "/api/v1/admin/addresses/{tag}/sessions/revoke",
            post(addresses::revoke),
        )
        .route(
            "/api/v1/admin/address-bans",
            get(address_bans::list).post(address_bans::create),
        )
        .route(
            "/api/v1/admin/address-bans/{id}/lift",
            post(address_bans::lift),
        )
        .route("/api/v1/admin/audit", get(users::audit_log))
        .layer(axum::middleware::from_fn(security_headers))
}

async fn security_headers(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in [
        ("referrer-policy", "no-referrer"),
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
        ),
    ] {
        headers.insert(
            header::HeaderName::from_static(name),
            header::HeaderValue::from_static(value),
        );
    }
    response
}

async fn page() -> Html<&'static str> {
    Html(include_str!("../admin/index.html"))
}

async fn script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../admin/app.js"),
    )
}

async fn styles() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../admin/style.css"),
    )
}

async fn overview(State(state): State<AppState>, _: InstanceAdmin) -> ApiResult<Json<Overview>> {
    let (accounts, active_accounts, pending_accounts, administrators) =
        sqlx::query_as::<_, (i64, i64, i64, i64)>(
            "SELECT count(*), count(*) FILTER (WHERE status = 'active'),
             count(*) FILTER (WHERE status = 'pending'),
             count(*) FILTER (WHERE is_instance_admin) FROM users",
        )
        .fetch_one(&state.db)
        .await?;
    Ok(Json(Overview {
        instance_id: state.instance_id,
        version: env!("CARGO_PKG_VERSION"),
        accounts,
        active_accounts,
        pending_accounts,
        administrators,
    }))
}
