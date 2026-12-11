//! Announcing this server to discovery indexers (`MUSTER_DISCOVERY_INDEXERS`).
//!
//! While public listing is on, the server submits its public address to each
//! indexer its operator listed, the same submission anyone may make by hand
//! (API.md "Discovery indexer"). It also submits when listing is turned off:
//! the manifest then answers 404 and the indexer drops the entry at once.

use anyhow::{Context, Result, bail};
use reqwest::{StatusCode, Url};

/// Parses `MUSTER_DISCOVERY_INDEXERS`: comma-separated `https://` origins
/// (scheme, host, optional port, nothing else). Empty or unset means none.
pub fn parse_indexers(value: Option<&str>) -> Result<Vec<Url>> {
    value
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| {
            let url = Url::parse(item)
                .with_context(|| format!("Invalid MUSTER_DISCOVERY_INDEXERS entry {item:?}"))?;
            if url.scheme() != "https"
                || url.host_str().is_none()
                || url.path() != "/"
                || url.query().is_some()
                || url.fragment().is_some()
                || !url.username().is_empty()
                || url.password().is_some()
            {
                bail!(
                    "MUSTER_DISCOVERY_INDEXERS entries must be https:// origins \
                     (scheme, host and optional port only): {item:?}"
                );
            }
            Ok(url)
        })
        .collect()
}

/// What an indexer made of one submission.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Listed (`201`), or already listed (`200`).
    Listed,
    /// The manifest is no longer published; the indexer removed the entry.
    Removed,
    /// The indexer refused: its error `code`, or the HTTP status without one.
    Refused(String),
    /// No answer: unreachable, timed out, or not an address we may call.
    Failed(String),
}

/// Submits `public_url` to `indexer` (`POST /api/v1/directory/instances`).
pub async fn submit(
    client: &reqwest::Client,
    allow_local: bool,
    indexer: &Url,
    public_url: &Url,
) -> Outcome {
    let Ok(endpoint) = indexer.join("api/v1/directory/instances") else {
        return Outcome::Failed("invalid indexer address".into());
    };
    if let Err(reason) = crate::outbound::check(&endpoint, allow_local) {
        return Outcome::Failed(reason.into());
    }
    let body = serde_json::json!({ "url": public_url.origin().ascii_serialization() });
    let response = match client
        .post(endpoint)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body.to_string())
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) if crate::outbound::refused(&error) => {
            return Outcome::Failed("not a public address".into());
        }
        Err(error) if error.is_timeout() => return Outcome::Failed("timed out".into()),
        Err(_) => return Outcome::Failed("unreachable".into()),
    };
    let status = response.status();
    if status == StatusCode::OK || status == StatusCode::CREATED {
        return Outcome::Listed;
    }
    // Error bodies are small JSON envelopes ({ code, message }); never read much.
    let code = match response.bytes().await {
        Ok(bytes) if bytes.len() <= 16 * 1024 => {
            serde_json::from_slice::<serde_json::Value>(&bytes)
                .ok()
                .and_then(|v| v.get("code").and_then(|c| c.as_str()).map(str::to_owned))
        }
        _ => None,
    };
    match code {
        Some(code) if status == StatusCode::UNPROCESSABLE_ENTITY && code == "not_published" => {
            Outcome::Removed
        }
        Some(code) => Outcome::Refused(code),
        None => Outcome::Refused(status.as_u16().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Json;
    use axum::{Router, extract::State, http::StatusCode, response::IntoResponse, routing::post};
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    type Seen = Arc<Mutex<Vec<(String, Value)>>>;

    /// A fake indexer answering every submission with `status` and `body`, recording path and body.
    async fn fake_indexer(status: u16, body: Option<Value>) -> (reqwest::Url, Seen) {
        let seen: Seen = Arc::default();
        async fn submit(
            State((seen, status, body)): State<(Seen, u16, Option<Value>)>,
            uri: axum::http::Uri,
            Json(input): Json<Value>,
        ) -> axum::response::Response {
            seen.lock().unwrap().push((uri.path().to_owned(), input));
            let status = StatusCode::from_u16(status).unwrap();
            match body {
                Some(body) => (status, Json(body)).into_response(),
                None => status.into_response(),
            }
        }
        let app = Router::new()
            .route("/api/v1/directory/instances", post(submit))
            .with_state((seen.clone(), status, body));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (
            reqwest::Url::parse(&format!("http://{address}")).unwrap(),
            seen,
        )
    }

    fn client() -> reqwest::Client {
        crate::outbound::client("muster-test", true).unwrap()
    }

    fn public() -> reqwest::Url {
        reqwest::Url::parse("https://muster.example.org").unwrap()
    }

    #[test]
    fn parses_indexer_origins() {
        let list = parse_indexers(Some(" https://a.example , https://b.example:8443 ")).unwrap();
        assert_eq!(
            list.iter().map(reqwest::Url::as_str).collect::<Vec<_>>(),
            ["https://a.example/", "https://b.example:8443/"]
        );
        assert!(parse_indexers(None).unwrap().is_empty());
        assert!(parse_indexers(Some("")).unwrap().is_empty());
        for bad in [
            "http://a.example",
            "https://a.example/path",
            "https://a.example?q=1",
            "nonsense",
        ] {
            let error = parse_indexers(Some(bad)).unwrap_err();
            assert!(
                format!("{error:#}").contains("MUSTER_DISCOVERY_INDEXERS"),
                "{bad}: {error:#}"
            );
        }
    }

    #[tokio::test]
    async fn submits_the_public_origin() {
        let (indexer, seen) = fake_indexer(201, Some(json!({}))).await;
        assert_eq!(
            submit(&client(), true, &indexer, &public()).await,
            Outcome::Listed
        );
        assert_eq!(
            *seen.lock().unwrap(),
            [(
                "/api/v1/directory/instances".to_owned(),
                json!({ "url": "https://muster.example.org" })
            )]
        );
        let (indexer, _) = fake_indexer(200, Some(json!({}))).await;
        assert_eq!(
            submit(&client(), true, &indexer, &public()).await,
            Outcome::Listed
        );
    }

    #[tokio::test]
    async fn submits_once_with_or_without_a_trailing_slash() {
        let (indexer, seen) = fake_indexer(201, Some(json!({}))).await;
        let bare = reqwest::Url::parse(indexer.as_str().trim_end_matches('/')).unwrap();
        submit(&client(), true, &bare, &public()).await;
        submit(&client(), true, &indexer, &public()).await;
        let paths: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .map(|(p, _)| p.clone())
            .collect();
        assert_eq!(
            paths,
            ["/api/v1/directory/instances", "/api/v1/directory/instances"]
        );
    }

    #[tokio::test]
    async fn reads_the_indexers_answer() {
        let (gone, _) = fake_indexer(
            422,
            Some(json!({ "code": "not_published", "message": "m" })),
        )
        .await;
        assert_eq!(
            submit(&client(), true, &gone, &public()).await,
            Outcome::Removed
        );
        let (failed, _) = fake_indexer(
            422,
            Some(json!({ "code": "verification_failed", "message": "m" })),
        )
        .await;
        assert_eq!(
            submit(&client(), true, &failed, &public()).await,
            Outcome::Refused("verification_failed".into())
        );
        let (busy, _) = fake_indexer(429, None).await;
        assert_eq!(
            submit(&client(), true, &busy, &public()).await,
            Outcome::Refused("429".into())
        );
    }

    #[tokio::test]
    async fn reports_an_unreachable_indexer() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let nobody = reqwest::Url::parse(&format!("http://{address}")).unwrap();
        assert!(matches!(
            submit(&client(), true, &nobody, &public()).await,
            Outcome::Failed(_)
        ));
        let (local, seen) = fake_indexer(201, Some(json!({}))).await;
        assert!(matches!(
            submit(&client(), false, &local, &public()).await,
            Outcome::Failed(_)
        ));
        assert!(seen.lock().unwrap().is_empty());
    }
}
