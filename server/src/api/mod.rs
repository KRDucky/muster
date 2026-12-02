//! HTTP API conventions shared by every module: error shape, extractor
//! wrappers, pagination, capability discovery and common response headers.
//! Contains no domain logic and depends on no feature module.
//! See `docs/backend/API.md` for the contract these implement.

mod capabilities;
mod client_ip;
mod error;
mod extract;
mod page;

pub use client_ip::ClientIp;
pub use error::{ApiError, ApiResult};
pub use extract::{Json, Path, Query};
pub use page::{Page, PageQuery};

use axum::{
    Router,
    extract::Request,
    http::{HeaderValue, header},
    middleware::Next,
    response::Response,
    routing::get,
};

use crate::AppState;

pub(crate) fn router() -> Router<AppState> {
    Router::new().route("/api/capabilities", get(capabilities::capabilities))
}

pub(crate) async fn not_found() -> ApiError {
    ApiError::not_found()
}

pub(crate) async fn method_not_allowed() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        "Method not allowed",
    )
}

/// API responses carry per-user data: never cache them, never let a browser
/// guess their type. Routes may still set their own `Cache-Control`.
pub(crate) async fn default_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}
