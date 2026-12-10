//! The web client, served from `MUSTER_WEB_ROOT` when it is set: the built
//! `app/` (`npm run build`, its `dist/`). Muster then answers both the API
//! and the client on one origin, so a reverse proxy needs one route and the
//! browser no CORS.
//!
//! Every path that no API route takes is looked up in the directory; a path
//! that names no file and has no extension is a client route and gets
//! `index.html`. `/api/…` paths and missing assets stay JSON `404`s.
//! Hashed bundles under `/assets/` are cached for a year; everything else,
//! `index.html` above all, is revalidated so a new build shows at once.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, ensure};
use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use tower::ServiceExt;
use tower_http::services::ServeDir;

use crate::{AppState, api};

/// A built web client: its directory. `index.html` is read on every
/// request, so a new build shows without a restart.
#[derive(Clone, Debug)]
pub struct Web {
    dir: Arc<Path>,
}

impl Web {
    /// Opens `MUSTER_WEB_ROOT`, which must hold an `index.html`.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        ensure!(
            dir.is_dir(),
            "MUSTER_WEB_ROOT is not a directory: {}",
            dir.display()
        );
        ensure!(
            dir.join("index.html").is_file(),
            "MUSTER_WEB_ROOT has no index.html: {}",
            dir.display()
        );
        Ok(Self { dir: dir.into() })
    }
}

/// The router's fallback: the web client when there is one, otherwise (and
/// for the API) the JSON `404`.
pub(crate) async fn fallback(State(state): State<AppState>, request: Request) -> Response {
    let path = request.uri().path();
    let Some(web) = state.web.clone() else {
        return api::not_found().await.into_response();
    };
    if path == "/api" || path.starts_with("/api/") {
        return api::not_found().await.into_response();
    }
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return api::method_not_allowed().await.into_response();
    }
    let asset = path.starts_with("/assets/");
    let client_route = !asset
        && !path
            .rsplit('/')
            .next()
            .is_some_and(|last| last.contains('.'));
    let csp = policy(&state);
    let served = ServeDir::new(&*web.dir)
        .oneshot(request)
        .await
        .map(IntoResponse::into_response)
        .unwrap_or_else(|never| match never {});
    let mut response = match served.status() {
        status if status.is_success() || status == StatusCode::NOT_MODIFIED => served,
        StatusCode::NOT_FOUND if client_route => {
            let index = match tokio::fs::read(web.dir.join("index.html")).await {
                Ok(index) => index,
                Err(error) => {
                    tracing::warn!(%error, "The web client's index.html is unreadable");
                    return api::not_found().await.into_response();
                }
            };
            let mut index = Response::new(Body::from(index));
            index.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            );
            index
        }
        StatusCode::NOT_FOUND => return api::not_found().await.into_response(),
        _ => served,
    };
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(if asset {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        }),
    );
    let html = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/html"));
    if html {
        if let Ok(csp) = HeaderValue::from_str(&csp) {
            headers.insert(header::CONTENT_SECURITY_POLICY, csp);
        }
        headers.insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        );
    }
    response
}

/// The client's Content Security Policy: its own scripts only; other Muster
/// servers over `https:`/`wss:`; stream players from the embed allowlist.
fn policy(state: &AppState) -> String {
    let frames: Vec<&str> = state.embed_origins.origins().collect();
    format!(
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
         img-src 'self' data: blob: https:; media-src 'self' blob: https:; font-src 'self' data:; \
         connect-src 'self' https: wss:; worker-src 'self' blob:; frame-src {}; \
         object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
        if frames.is_empty() {
            "'none'".to_owned()
        } else {
            frames.join(" ")
        }
    )
}
