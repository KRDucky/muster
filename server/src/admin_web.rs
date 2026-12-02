use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse},
    routing::get,
};
use serde::Serialize;
use sqlx::PgPool;

mod users;
use uuid::Uuid;

#[derive(Clone)]
struct AdminState {
    pool: PgPool,
    instance_id: Uuid,
}

#[derive(Serialize)]
struct Overview {
    instance_id: Uuid,
    version: &'static str,
    accounts: i64,
    active_accounts: i64,
    administrators: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct Account {
    id: Uuid,
    username: String,
    display_name: String,
    email: Option<String>,
    status: String,
    is_instance_admin: bool,
}

pub fn router(pool: PgPool, instance_id: Uuid) -> Router {
    Router::new()
        .route("/admin", get(page))
        .route("/admin/", get(page))
        .route("/admin/app.js", get(script))
        .route("/admin/style.css", get(styles))
        .route("/api/v1/admin/overview", get(overview))
        .route("/api/v1/admin/users", get(accounts).post(users::create))
        .route(
            "/api/v1/admin/users/{id}",
            axum::routing::patch(users::update),
        )
        .route(
            "/api/v1/admin/users/{id}/sessions/revoke",
            axum::routing::post(users::revoke),
        )
        .route("/api/v1/admin/audit", get(users::audit_log))
        .layer(DefaultBodyLimit::max(8192))
        .layer(axum::middleware::from_fn(security_headers))
        .with_state(AdminState { pool, instance_id })
}

async fn security_headers(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in [
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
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

fn internal(error: sqlx::Error) -> StatusCode {
    tracing::error!(%error, "Administrator API query failed");
    StatusCode::INTERNAL_SERVER_ERROR
}

async fn require_admin(pool: &PgPool, headers: &HeaderMap) -> Result<Uuid, StatusCode> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("Bearer"))
        .map(|(_, token)| token)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let id = muster_server::auth::resolve_session(pool, token)
        .await
        .map_err(|error| {
            tracing::error!(%error, "Administrator session lookup failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let admin: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM users
         WHERE id = $1 AND status = 'active' AND is_instance_admin)",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .map_err(internal)?;
    if !admin {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(id)
}

async fn overview(
    State(state): State<AdminState>,
    headers: HeaderMap,
) -> Result<Json<Overview>, StatusCode> {
    require_admin(&state.pool, &headers).await?;
    let (accounts, active_accounts, administrators) = sqlx::query_as::<_, (i64, i64, i64)>(
        "SELECT count(*), count(*) FILTER (WHERE status = 'active'),
         count(*) FILTER (WHERE is_instance_admin) FROM users",
    )
    .fetch_one(&state.pool)
    .await
    .map_err(internal)?;
    Ok(Json(Overview {
        instance_id: state.instance_id,
        version: env!("CARGO_PKG_VERSION"),
        accounts,
        active_accounts,
        administrators,
    }))
}

async fn accounts(
    State(state): State<AdminState>,
    headers: HeaderMap,
) -> Result<Json<Vec<Account>>, StatusCode> {
    require_admin(&state.pool, &headers).await?;
    let rows = sqlx::query_as::<_, Account>(
        "SELECT id, username, display_name, email, status, is_instance_admin
         FROM users ORDER BY username LIMIT 100",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(internal)?;
    Ok(Json(rows))
}
