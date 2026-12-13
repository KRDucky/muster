//! Announcing this server to discovery indexers (`MUSTER_DISCOVERY_INDEXERS`).
//!
//! While public listing is on, the server submits its public address to each
//! indexer its operator listed, the same submission anyone may make by hand
//! (API.md "Discovery indexer"). It also submits when listing is turned off:
//! the manifest then answers 404 and the indexer drops the entry at once.

use anyhow::{Context, Result, bail};
use reqwest::{StatusCode, Url};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::{sync::Notify, time::Instant};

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
        .try_fold(Vec::new(), |mut list: Vec<Url>, url: Result<Url>| {
            // The same indexer listed twice is submitted to once.
            let url = url?;
            if !list.contains(&url) {
                list.push(url);
            }
            Ok(list)
        })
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
    /// Worth trying again later: unreachable, timed out, busy (`429`,
    /// `5xx`), or the indexer could not fetch our manifest this time. Carries
    /// the indexer's error `code`, the HTTP status, or a transport reason.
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
    let code = small_body(response, 16 * 1024).await.and_then(|bytes| {
        serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|v| v.get("code").and_then(|c| c.as_str()).map(str::to_owned))
    });
    match code {
        Some(code) if status == StatusCode::UNPROCESSABLE_ENTITY && code == "not_published" => {
            Outcome::Removed
        }
        Some(code) if temporary(status) || code == "verification_failed" => Outcome::Failed(code),
        None if temporary(status) => Outcome::Failed(status.as_u16().to_string()),
        Some(code) => Outcome::Refused(code),
        None => Outcome::Refused(status.as_u16().to_string()),
    }
}

/// The body, read a chunk at a time, unless it is larger than `limit`.
async fn small_body(mut response: reqwest::Response, limit: usize) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if body.len() + chunk.len() > limit {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some(body)
}

/// Answers that say "not now" rather than "no".
fn temporary(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

/// When the announcement loop wakes.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// After start, so the server is listening when the indexer checks it.
    pub first: Duration,
    /// Between announcements while listing is on.
    pub every: Duration,
    /// After an indexer could not be reached, or listing could not be read;
    /// doubled after each further failure, up to `every`.
    pub retry: Duration,
    /// After a removal the indexer answered from its cache (it re-checks a
    /// server at most once a minute), to make sure the entry goes.
    pub recheck: Duration,
}

impl Timing {
    pub const DEFAULT: Self = Self {
        first: Duration::from_secs(30),
        every: Duration::from_secs(24 * 60 * 60),
        retry: Duration::from_secs(60 * 60),
        recheck: Duration::from_secs(2 * 60),
    };
}

/// Announces `public_url` to `indexers` for as long as it runs: after
/// `timing.first` and every `timing.every` while `listing()` is on, and on
/// every `changed` notification either way. Never returns.
pub async fn run_with<F, Fut>(
    client: reqwest::Client,
    allow_local: bool,
    indexers: Vec<Url>,
    public_url: Url,
    timing: Timing,
    changed: Arc<Notify>,
    mut listing: F,
) where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<bool>>,
{
    let mut next = Some(Instant::now() + timing.first);
    // A removal still owed to an indexer that failed or answered from cache.
    let mut removal_owed = false;
    let mut rechecked = false;
    // A listing change not yet acted on; kept until the listing could be read.
    let mut change_pending = false;
    // Failed rounds in a row, for the retry backoff.
    let mut failures: u32 = 0;
    loop {
        change_pending |= tokio::select! {
            () = async {
                match next {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            } => false,
            () = changed.notified() => true,
        };
        let on = match listing().await {
            Ok(on) => on,
            Err(error) => {
                tracing::warn!(%error, "could not read public listing; announcing later");
                next = Some(Instant::now() + timing.retry);
                continue;
            }
        };
        let by_change = std::mem::take(&mut change_pending);
        if by_change {
            rechecked = false;
        }
        if !on && !by_change && !removal_owed {
            next = None;
            continue;
        }
        let (mut failed, mut still_listed) = (false, false);
        // All at once: a slow indexer does not hold up the others.
        let outcomes = futures_util::future::join_all(
            indexers
                .iter()
                .map(|indexer| submit(&client, allow_local, indexer, &public_url)),
        )
        .await;
        for (indexer, outcome) in indexers.iter().zip(outcomes) {
            let indexer = indexer.as_str();
            match &outcome {
                Outcome::Listed if on => tracing::info!(indexer, "listed in discovery indexer"),
                Outcome::Listed => {
                    still_listed = true;
                    if rechecked {
                        tracing::info!(
                            indexer,
                            "indexer still lists this server; it drops it at its next check"
                        );
                    } else {
                        tracing::info!(indexer, "indexer still lists this server; checking again");
                    }
                }
                Outcome::Removed if on => tracing::warn!(
                    indexer,
                    "discovery indexer could not find this server's manifest and removed it; \
                     check MUSTER_PUBLIC_URL and that the proxy forwards /.well-known/muster"
                ),
                Outcome::Removed => tracing::info!(indexer, "removed from discovery indexer"),
                Outcome::Refused(code) => {
                    tracing::warn!(indexer, code, "discovery indexer refused this server")
                }
                Outcome::Failed(reason) if failures == 0 => {
                    failed = true;
                    tracing::warn!(
                        indexer,
                        reason,
                        "could not reach discovery indexer; retrying later"
                    );
                }
                Outcome::Failed(reason) => {
                    failed = true;
                    tracing::debug!(indexer, reason, "discovery indexer still unreachable");
                }
            }
        }
        let recheck = !on && still_listed && !rechecked;
        rechecked |= recheck;
        removal_owed = !on && (failed || recheck);
        failures = if failed {
            failures.saturating_add(1)
        } else {
            0
        };
        let retry = timing
            .retry
            .saturating_mul(1 << failures.saturating_sub(1).min(16))
            .min(timing.every.max(timing.retry));
        let now = Instant::now();
        next = [
            recheck.then_some(timing.recheck),
            failed.then_some(retry),
            on.then_some(timing.every),
        ]
        .into_iter()
        .flatten()
        .min()
        .map(|delay| now + delay);
    }
}

/// Announces this server to `indexers` (`MUSTER_DISCOVERY_INDEXERS`) with the
/// default timing, for as long as the server runs.
pub async fn run(state: crate::AppState, indexers: Vec<Url>) {
    run_timed(state, indexers, Timing::DEFAULT).await;
}

/// As `run`, with the given timing. Returns at once when there is nothing to
/// announce or no public address to announce.
pub async fn run_timed(state: crate::AppState, indexers: Vec<Url>, timing: Timing) {
    if indexers.is_empty() {
        return;
    }
    let Some(public_url) = state
        .public_origin
        .as_deref()
        .and_then(|origin| Url::parse(origin).ok())
    else {
        tracing::warn!(
            "MUSTER_DISCOVERY_INDEXERS is set but MUSTER_PUBLIC_URL is not; not announcing"
        );
        return;
    };
    tracing::info!(
        count = indexers.len(),
        "announcing this server to discovery indexers while public listing is on"
    );
    let db = state.db.clone();
    run_with(
        state.outbound.clone(),
        state.outbound_allow_local,
        indexers,
        public_url,
        timing,
        state.listing_changed.clone(),
        move || {
            let db = db.clone();
            async move {
                Ok(
                    sqlx::query_scalar("SELECT public_listing FROM instance_settings")
                        .fetch_one(&db)
                        .await?,
                )
            }
        },
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Json;
    use axum::{Router, extract::State, http::StatusCode, response::IntoResponse, routing::post};
    use serde_json::{Value, json};
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    };
    use std::time::Duration;
    use tokio::sync::Notify;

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
            Outcome::Failed("verification_failed".into()),
            "the indexer could not reach us this time; worth retrying"
        );
        let (busy, _) = fake_indexer(429, None).await;
        assert_eq!(
            submit(&client(), true, &busy, &public()).await,
            Outcome::Failed("429".into())
        );
        let (unavailable, _) =
            fake_indexer(503, Some(json!({ "code": "unavailable", "message": "m" }))).await;
        assert_eq!(
            submit(&client(), true, &unavailable, &public()).await,
            Outcome::Failed("unavailable".into())
        );
        let (proxy, _) = fake_indexer(502, None).await;
        assert_eq!(
            submit(&client(), true, &proxy, &public()).await,
            Outcome::Failed("502".into())
        );
        let (blocked, _) =
            fake_indexer(403, Some(json!({ "code": "host_blocked", "message": "m" }))).await;
        assert_eq!(
            submit(&client(), true, &blocked, &public()).await,
            Outcome::Refused("host_blocked".into())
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

    /// A fake indexer whose answer can change between submissions; counts them.
    async fn switchable_indexer(
        answer: Arc<Mutex<(u16, Value)>>,
    ) -> (reqwest::Url, Arc<std::sync::atomic::AtomicUsize>) {
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (seen, a) = (count.clone(), answer);
        let app = Router::new().route(
            "/api/v1/directory/instances",
            post(move || {
                let (seen, a) = (seen.clone(), a.clone());
                async move {
                    seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let (status, body) = a.lock().unwrap().clone();
                    (StatusCode::from_u16(status).unwrap(), Json(body)).into_response()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (
            reqwest::Url::parse(&format!("http://{address}")).unwrap(),
            count,
        )
    }

    const FAST: Timing = Timing {
        first: Duration::from_millis(10),
        every: Duration::from_secs(10),
        retry: Duration::from_millis(50),
        recheck: Duration::from_millis(50),
    };

    struct Running {
        listed: Arc<AtomicBool>,
        changed: Arc<Notify>,
        task: tokio::task::JoinHandle<()>,
    }

    impl Drop for Running {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    fn start(indexers: Vec<reqwest::Url>, listed: bool) -> Running {
        let flag = Arc::new(AtomicBool::new(listed));
        let changed = Arc::new(Notify::new());
        let read = flag.clone();
        let task = tokio::spawn(run_with(
            client(),
            true,
            indexers,
            public(),
            FAST,
            changed.clone(),
            move || {
                let read = read.clone();
                async move { Ok(read.load(SeqCst)) }
            },
        ));
        Running {
            listed: flag,
            changed,
            task,
        }
    }

    fn listed() -> Arc<Mutex<(u16, Value)>> {
        Arc::new(Mutex::new((201, json!({}))))
    }

    async fn settle() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    #[tokio::test]
    async fn announces_after_start_when_listed() {
        let (indexer, count) = switchable_indexer(listed()).await;
        let _run = start(vec![indexer], true);
        settle().await;
        assert_eq!(count.load(SeqCst), 1);
    }

    #[tokio::test]
    async fn stays_quiet_when_not_listed() {
        let (indexer, count) = switchable_indexer(listed()).await;
        let _run = start(vec![indexer], false);
        settle().await;
        assert_eq!(count.load(SeqCst), 0);
    }

    #[tokio::test]
    async fn announces_a_change_either_way() {
        let answer = listed();
        let (indexer, count) = switchable_indexer(answer.clone()).await;
        let run = start(vec![indexer], false);
        settle().await;
        run.listed.store(true, SeqCst);
        run.changed.notify_one();
        settle().await;
        assert_eq!(count.load(SeqCst), 1);
        *answer.lock().unwrap() = (422, json!({ "code": "not_published", "message": "m" }));
        run.listed.store(false, SeqCst);
        run.changed.notify_one();
        settle().await;
        assert_eq!(count.load(SeqCst), 2);
    }

    #[tokio::test]
    async fn rechecks_a_removal_the_indexer_ignored() {
        let answer = Arc::new(Mutex::new((200, json!({}))));
        let (indexer, count) = switchable_indexer(answer.clone()).await;
        let run = start(vec![indexer], false);
        settle().await;
        run.changed.notify_one();
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(count.load(SeqCst), 1);
        *answer.lock().unwrap() = (422, json!({ "code": "not_published", "message": "m" }));
        settle().await;
        assert_eq!(
            count.load(SeqCst),
            2,
            "one recheck, then quiet once removed"
        );
    }

    #[tokio::test]
    async fn one_failing_indexer_does_not_stop_the_others() {
        let dead = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            drop(listener);
            reqwest::Url::parse(&format!("http://{address}")).unwrap()
        };
        let (indexer, count) = switchable_indexer(listed()).await;
        let _run = start(vec![dead, indexer], true);
        settle().await;
        assert!(
            count.load(SeqCst) >= 2,
            "retried after the dead one failed: {}",
            count.load(SeqCst)
        );
    }

    #[test]
    fn a_repeated_indexer_is_submitted_once() {
        let list = parse_indexers(Some(
            "https://a.example, https://b.example, https://a.example/",
        ))
        .unwrap();
        assert_eq!(
            list.iter().map(reqwest::Url::as_str).collect::<Vec<_>>(),
            ["https://a.example/", "https://b.example/"]
        );
    }

    #[tokio::test]
    async fn a_slow_indexer_does_not_hold_up_the_others() {
        let app = Router::new().route(
            "/api/v1/directory/instances",
            post(|| async {
                tokio::time::sleep(Duration::from_secs(2)).await;
                (StatusCode::CREATED, Json(json!({}))).into_response()
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let slow =
            reqwest::Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (fast, count) = switchable_indexer(listed()).await;
        let _run = start(vec![slow, fast], true);
        settle().await;
        assert_eq!(count.load(SeqCst), 1, "submitted alongside the slow one");
    }

    #[tokio::test]
    async fn retries_a_failing_indexer_less_and_less_often() {
        let (indexer, count) = switchable_indexer(Arc::new(Mutex::new((
            503,
            json!({ "code": "unavailable" }),
        ))))
        .await;
        let _run = start(vec![indexer], true);
        // Every 50 ms would be about 9 tries by now; doubling (50, 100, 200) gives 4.
        tokio::time::sleep(Duration::from_millis(450)).await;
        assert!(count.load(SeqCst) <= 5, "tries: {}", count.load(SeqCst));
        assert!(count.load(SeqCst) >= 3, "tries: {}", count.load(SeqCst));
    }

    #[tokio::test]
    async fn survives_a_failing_listing_check() {
        let (indexer, count) = switchable_indexer(listed()).await;
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let task = tokio::spawn(run_with(
            client(),
            true,
            vec![indexer],
            public(),
            FAST,
            Arc::new(Notify::new()),
            move || {
                let calls = calls.clone();
                async move {
                    if calls.fetch_add(1, SeqCst) == 0 {
                        anyhow::bail!("database down")
                    }
                    Ok(true)
                }
            },
        ));
        settle().await;
        task.abort();
        assert!(count.load(SeqCst) >= 1);
    }

    #[tokio::test]
    async fn rechecks_only_once_if_the_indexer_keeps_the_entry() {
        let (indexer, count) = switchable_indexer(Arc::new(Mutex::new((200, json!({}))))).await;
        let run = start(vec![indexer], false);
        run.changed.notify_one();
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(count.load(SeqCst), 2);
    }

    #[tokio::test]
    async fn a_turn_off_survives_a_failing_listing_check() {
        let (indexer, count) = switchable_indexer(Arc::new(Mutex::new((
            422,
            json!({ "code": "not_published", "message": "m" }),
        ))))
        .await;
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let changed = Arc::new(Notify::new());
        let counter = calls.clone();
        let task = tokio::spawn(run_with(
            client(),
            true,
            vec![indexer],
            public(),
            FAST,
            changed.clone(),
            move || {
                let calls = counter.clone();
                async move {
                    // The start-up read sees listing off; the read on the
                    // change fails; later reads see it off again.
                    if calls.fetch_add(1, SeqCst) == 1 {
                        anyhow::bail!("database busy")
                    }
                    Ok(false)
                }
            },
        ));
        settle().await;
        changed.notify_one();
        settle().await;
        task.abort();
        assert!(calls.load(SeqCst) >= 3, "listing re-read after the failure");
        assert_eq!(count.load(SeqCst), 1, "the removal is still sent");
    }
}
