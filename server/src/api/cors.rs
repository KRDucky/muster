//! Cross-origin access to the API, for web clients served from another origin
//! (a web client talking to a second server, or to a discovery indexer).
//!
//! Any origin may call `/api/` paths. This is safe because the API uses no
//! ambient credentials: no cookies, and `Access-Control-Allow-Credentials` is
//! never sent. A page on another site can only make the requests it could
//! already make without a browser, using a bearer token it would have to hold.
//! Everything else (the bundled web client, `/admin`, `/.well-known`) stays
//! same-origin. No `Access-Control-Allow-Private-Network` is sent, so browsers
//! that enforce Private Network Access still keep public sites away from
//! servers on a private network.

use axum::http::{HeaderName, HeaderValue, Method, header, request::Parts};
use std::time::Duration;
use tower_http::cors::{AllowOrigin, CorsLayer};

/// Paths open to other origins.
const API_PREFIX: &str = "/api/";

/// The CORS layer shared by the instance and the indexer.
pub fn layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(
            |_origin: &HeaderValue, request: &Parts| request.uri.path().starts_with(API_PREFIX),
        ))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            header::RANGE,
            HeaderName::from_static("idempotency-key"),
        ])
        .expose_headers([
            header::RETRY_AFTER,
            header::LOCATION,
            header::CONTENT_DISPOSITION,
            header::CONTENT_RANGE,
            header::ACCEPT_RANGES,
        ])
        .max_age(Duration::from_secs(600))
}

#[cfg(test)]
mod tests {
    use axum::{
        Router,
        body::Body,
        http::{Request, StatusCode, header},
        routing::get,
    };
    use tower::ServiceExt;

    fn app() -> Router {
        Router::new()
            .route("/api/v1/thing", get(|| async { "ok" }))
            .route("/admin", get(|| async { "admin" }))
            .layer(super::layer())
    }

    async fn send(request: Request<Body>) -> axum::response::Response {
        app().oneshot(request).await.unwrap()
    }

    fn preflight(path: &str, headers: &str) -> Request<Body> {
        Request::options(path)
            .header(header::ORIGIN, "https://client.example")
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
            .header(header::ACCESS_CONTROL_REQUEST_HEADERS, headers)
            .body(Body::empty())
            .unwrap()
    }

    #[tokio::test]
    async fn api_paths_accept_any_origin_without_credentials() {
        let response = send(preflight(
            "/api/v1/thing",
            "authorization,content-type,idempotency-key",
        ))
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let h = response.headers();
        assert_eq!(
            h[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            "https://client.example"
        );
        let allowed = h[header::ACCESS_CONTROL_ALLOW_HEADERS].to_str().unwrap();
        for name in ["authorization", "content-type", "idempotency-key"] {
            assert!(allowed.contains(name), "{allowed}");
        }
        assert!(
            h[header::ACCESS_CONTROL_ALLOW_METHODS]
                .to_str()
                .unwrap()
                .contains("POST")
        );
        assert!(!h.contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS));

        let response = send(
            Request::get("/api/v1/thing")
                .header(header::ORIGIN, "https://client.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let h = response.headers();
        assert_eq!(
            h[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            "https://client.example"
        );
        assert!(
            h[header::ACCESS_CONTROL_EXPOSE_HEADERS]
                .to_str()
                .unwrap()
                .contains("retry-after")
        );
        assert!(!h.contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS));
        assert!(!h.contains_key("access-control-allow-private-network"));
    }

    #[tokio::test]
    async fn other_paths_stay_same_origin() {
        let response = send(preflight("/admin", "content-type")).await;
        assert!(
            !response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        );
        let response = send(
            Request::get("/admin")
                .header(header::ORIGIN, "https://client.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert!(
            !response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        );
    }
}
