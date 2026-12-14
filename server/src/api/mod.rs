//! HTTP API conventions shared by every module: error shape, extractor
//! wrappers, pagination and common response headers.
//! Contains no domain logic and depends on no feature module.
//! See `docs/backend/API.md` for the contract these implement.

mod client_ip;
pub mod cors;
mod error;
mod extract;
mod page;

pub use client_ip::ClientIp;
pub use error::{ApiError, ApiResult};
pub use extract::{Json, Path, Query};
pub use page::{Page, PageQuery, key_cursor, parse_key_cursor};

/// For `#[serde(deserialize_with = "crate::api::nullable")]`: a field that
/// must be present but may be `null`. Plain `Option` fields treat a missing
/// field as `null`, so a request that leaves out a field meaning "remove"
/// (a vote, an RSVP) would remove it by accident.
pub fn nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    serde::Deserialize::deserialize(deserializer)
}

/// For `#[serde(default, deserialize_with = "crate::api::double_option")]`
/// on an `Option<Option<T>>`: tells an absent field (`None`) from an
/// explicit `null` (`Some(None)`).
pub fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    serde::Deserialize::deserialize(deserializer).map(Some)
}

use axum::{
    extract::Request,
    http::{HeaderValue, header},
    middleware::Next,
    response::Response,
};

/// A case-insensitive `LIKE`/`ILIKE` pattern matching `text` anywhere, with
/// `%`, `_` and `\` in `text` matched literally.
pub fn contains_pattern(text: &str) -> String {
    let mut pattern = String::with_capacity(text.len() + 2);
    pattern.push('%');
    for c in text.chars() {
        if matches!(c, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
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

#[cfg(test)]
mod tests {
    #[test]
    fn contains_patterns_are_literal() {
        assert_eq!(super::contains_pattern(r"100%_off\"), r"%100\%\_off\\%");
    }
}
