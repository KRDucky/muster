//! Backend 10: the optional, independent discovery indexer (`muster-indexer`).
//!
//! An indexer is a public directory of Muster instances. It lists an instance
//! only while that instance publishes `/.well-known/muster`, which its
//! administrator turns on (Backend 04); it never federates, relays or stores
//! accounts or content. It runs as its own process with its own database, so
//! instances never depend on one and anyone may operate one.
//!
//! Entry lifecycle:
//!
//! | Event | Effect |
//! | --- | --- |
//! | Anyone submits an address | Manifest fetched now; listed if valid. Resubmitting within 1 minute of the last verification returns the entry without fetching. |
//! | Every 6 hours | Manifest fetched again; details updated. |
//! | Fetch fails | Retried after 10 min, doubling up to 6 h. Hidden from search 3 days after the last success, deleted after 30. |
//! | Manifest returns `404`/`410` (listing turned off) | Deleted at once. |
//! | Operator blocks a host | Its entries and those of its subdomains deleted; submissions refused. |
//!
//! Outbound requests follow the controls in `fetch`.

mod fetch;

pub use fetch::{Origin, is_public};

use anyhow::{Context, Result, bail};
use axum::{
    Router,
    extract::{DefaultBodyLimit, FromRef, State},
    http::StatusCode,
    routing::get,
};
use ipnet::IpNet;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    env,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};
use time::OffsetDateTime;
use tokio::{sync::Semaphore, task::JoinSet};
use tower_http::trace::TraceLayer;
use uuid::Uuid;

use crate::{
    MAX_JSON_BODY_BYTES,
    api::{self, ApiError, ApiResult, ClientIp, Json, Page, PageQuery, Query},
    config::parse_trusted_proxies,
    rate_limit::{FixedWindow, client_bucket},
};
use fetch::FetchError;

/// Submissions per client (IPv4 address or IPv6 /64) per hour.
const SUBMISSIONS_PER_CLIENT: u32 = 10;
const SUBMISSION_WINDOW: Duration = Duration::from_secs(60 * 60);
/// Manifest fetches in flight at once, across submissions and refreshes.
const FETCH_SLOTS: usize = 4;
/// Seconds after a verification during which a resubmission does not fetch.
const RESUBMIT_COOLDOWN: time::Duration = time::Duration::seconds(60);
const REFRESH_TICK: Duration = Duration::from_secs(60);
const REFRESH_BATCH: i64 = 50;
const MAX_FILTER_CHARS: usize = 100;

/// Indexer process settings, read from the environment.
pub struct Config {
    pub bind: SocketAddr,
    pub database_url: String,
    pub trusted_proxies: Vec<IpNet>,
    /// Where to report abuse, published in `GET /api/capabilities`.
    pub contact: Option<String>,
    /// Accept `http://` and private addresses. Development and tests only.
    pub allow_local: bool,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let contact = env::var("MUSTER_INDEXER_CONTACT")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        if contact.as_ref().is_some_and(|value| value.len() > 200) {
            bail!("MUSTER_INDEXER_CONTACT must be at most 200 characters");
        }
        let allow_local = match env::var("MUSTER_INDEXER_ALLOW_LOCAL").as_deref() {
            Err(_) | Ok("" | "false" | "0") => false,
            Ok("true" | "1") => true,
            Ok(other) => bail!("MUSTER_INDEXER_ALLOW_LOCAL must be true or false, not {other}"),
        };
        Ok(Self {
            bind: env::var("MUSTER_INDEXER_BIND")
                .unwrap_or_else(|_| "127.0.0.1:8790".into())
                .parse()
                .context("Invalid MUSTER_INDEXER_BIND")?,
            database_url: env::var("MUSTER_INDEXER_DATABASE_URL")
                .context("MUSTER_INDEXER_DATABASE_URL is required")?,
            trusted_proxies: parse_trusted_proxies(
                &env::var("MUSTER_TRUSTED_PROXIES").unwrap_or_default(),
            )?,
            contact,
            allow_local,
        })
    }
}

/// Shared state for indexer routes and the refresh task.
#[derive(Clone)]
pub struct IndexerState {
    pub db: PgPool,
    client: reqwest::Client,
    allow_local: bool,
    contact: Option<String>,
    trusted_proxies: Arc<[IpNet]>,
    fetch_slots: Arc<Semaphore>,
    submissions: Arc<Mutex<FixedWindow<IpAddr>>>,
}

impl IndexerState {
    pub fn new(db: PgPool, config: &Config) -> Result<Self> {
        Ok(Self {
            db,
            client: fetch::client(config.allow_local).context("HTTP client setup failed")?,
            allow_local: config.allow_local,
            contact: config.contact.clone(),
            trusted_proxies: config.trusted_proxies.clone().into(),
            fetch_slots: Arc::new(Semaphore::new(FETCH_SLOTS)),
            submissions: Arc::new(Mutex::new(FixedWindow::new(
                SUBMISSIONS_PER_CLIENT,
                SUBMISSION_WINDOW,
            ))),
        })
    }
}

impl FromRef<IndexerState> for Arc<[IpNet]> {
    fn from_ref(state: &IndexerState) -> Self {
        state.trusted_proxies.clone()
    }
}

/// Applies the indexer's own migrations (`migrations-indexer/`).
pub async fn migrate(db: &PgPool) -> Result<()> {
    sqlx::migrate!("./migrations-indexer")
        .run(db)
        .await
        .context("Indexer database migration failed")
}

/// Builds the indexer's HTTP application.
pub fn app(state: IndexerState) -> Router {
    Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .route("/api/capabilities", get(capabilities))
        .route("/api/v1/directory/instances", get(search).post(register))
        .fallback(api::not_found)
        .method_not_allowed_fallback(api::method_not_allowed)
        .layer(DefaultBodyLimit::max(MAX_JSON_BODY_BYTES))
        .layer(axum::middleware::from_fn(api::default_headers))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn live() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "service": "muster-indexer",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

async fn ready(State(state): State<IndexerState>) -> (StatusCode, Json<Value>) {
    let database = tokio::time::timeout(
        Duration::from_secs(3),
        sqlx::query("SELECT 1").execute(&state.db),
    )
    .await;
    if matches!(database, Ok(Ok(_))) {
        (
            StatusCode::OK,
            Json(json!({ "status": "ready", "database": "ok" })),
        )
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "status": "unavailable", "database": "unavailable" })),
        )
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Capabilities {
    software: &'static str,
    version: &'static str,
    api_versions: [&'static str; 1],
    features: [&'static str; 1],
    contact: Option<String>,
}

async fn capabilities(State(state): State<IndexerState>) -> Json<Capabilities> {
    Json(Capabilities {
        software: "muster-indexer",
        version: env!("CARGO_PKG_VERSION"),
        api_versions: ["v1"],
        features: ["directory"],
        contact: state.contact.clone(),
    })
}

/// Columns read into `Entry`. A macro so queries stay `&'static str` literals.
macro_rules! entry_columns {
    () => {
        "id, lower(name) AS sort_key, origin, instance_id, name, description, language, \
         tags, registration, member_count, software_version, first_seen_at, verified_at"
    };
}

/// SQL condition: the host bound as `$param` is blocked, directly or as a
/// subdomain of a blocked host.
macro_rules! host_blocked {
    ($param:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM blocked_hosts b WHERE ",
            $param,
            " = b.host OR right(",
            $param,
            ", char_length(b.host) + 1) = '.' || b.host)"
        )
    };
}

/// A listed instance as clients see it.
#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Entry {
    #[serde(skip)]
    id: Uuid,
    #[serde(skip)]
    sort_key: String,
    /// The address clients connect to.
    #[serde(rename = "url")]
    origin: String,
    instance_id: Uuid,
    name: String,
    description: String,
    language: String,
    tags: Vec<String>,
    registration: String,
    member_count: Option<i64>,
    #[serde(rename = "version")]
    software_version: String,
    #[serde(with = "time::serde::rfc3339")]
    first_seen_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    verified_at: OffsetDateTime,
}

async fn is_blocked(db: &PgPool, host: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(concat!("SELECT ", host_blocked!("$1")))
        .bind(host)
        .fetch_one(db)
        .await
}

fn blocked() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "host_blocked",
        "This directory does not list instances from this host",
    )
}

#[derive(Deserialize)]
struct Submission {
    url: String,
}

/// `POST /api/v1/directory/instances`: verify an instance and list it.
async fn register(
    State(state): State<IndexerState>,
    ClientIp(client): ClientIp,
    Json(input): Json<Submission>,
) -> ApiResult<(StatusCode, Json<Entry>)> {
    let allowed = state
        .submissions
        .lock()
        .is_ok_and(|mut limiter| limiter.hit(client_bucket(client)));
    if !allowed {
        return Err(ApiError::rate_limited());
    }
    let origin = Origin::parse(&input.url, state.allow_local)
        .map_err(|message| ApiError::validation([("url", message)]))?;
    if is_blocked(&state.db, origin.host()).await? {
        return Err(blocked());
    }

    let existing: Option<Entry> = sqlx::query_as(concat!(
        "SELECT ",
        entry_columns!(),
        " FROM directory_entries WHERE origin = $1"
    ))
    .bind(origin.as_str())
    .fetch_optional(&state.db)
    .await?;
    let known = existing.is_some();
    if let Some(entry) = existing
        && entry.verified_at > OffsetDateTime::now_utc() - RESUBMIT_COOLDOWN
    {
        return Ok((StatusCode::OK, Json(entry)));
    }

    let _slot = state
        .fetch_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::unavailable("The directory is busy; try again shortly"))?;
    match fetch::fetch(&state.client, &origin).await {
        Ok(manifest) => {
            let entry = upsert(&state.db, &origin, &manifest)
                .await?
                .ok_or_else(blocked)?;
            let status = if known {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            Ok((status, Json(entry)))
        }
        Err(FetchError::NotPublished) => {
            sqlx::query("DELETE FROM directory_entries WHERE origin = $1")
                .bind(origin.as_str())
                .execute(&state.db)
                .await?;
            Err(ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "not_published",
                "The instance does not publish /.well-known/muster. Its administrator \
                 can turn on public listing in the instance settings.",
            ))
        }
        Err(FetchError::Failed(message)) => Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "verification_failed",
            message,
        )),
    }
}

/// Inserts or refreshes the entry for `origin`. Returns `None` when the host
/// was blocked while the manifest was being fetched.
async fn upsert(
    db: &PgPool,
    origin: &Origin,
    manifest: &fetch::Manifest,
) -> Result<Option<Entry>, sqlx::Error> {
    sqlx::query_as(concat!(
        "INSERT INTO directory_entries (id, origin, host, instance_id, name, description, \
             language, tags, registration, member_count, software_version, verified_at, \
             next_check_at) \
         SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, now(), now() + interval '6 hours' \
         WHERE NOT ",
        host_blocked!("$3"),
        " ON CONFLICT (origin) DO UPDATE SET \
             first_seen_at = CASE WHEN directory_entries.instance_id = EXCLUDED.instance_id \
                 THEN directory_entries.first_seen_at ELSE now() END, \
             instance_id = EXCLUDED.instance_id, name = EXCLUDED.name, \
             description = EXCLUDED.description, language = EXCLUDED.language, \
             tags = EXCLUDED.tags, registration = EXCLUDED.registration, \
             member_count = EXCLUDED.member_count, \
             software_version = EXCLUDED.software_version, verified_at = now(), \
             next_check_at = EXCLUDED.next_check_at, failures = 0, last_error = NULL \
         RETURNING ",
        entry_columns!()
    ))
    .bind(Uuid::now_v7())
    .bind(origin.as_str())
    .bind(origin.host())
    .bind(manifest.instance_id)
    .bind(&manifest.name)
    .bind(&manifest.description)
    .bind(&manifest.language)
    .bind(&manifest.tags)
    .bind(&manifest.registration)
    .bind(manifest.member_count)
    .bind(&manifest.version)
    .fetch_optional(db)
    .await
}

#[derive(Deserialize)]
struct Filters {
    /// Substring of the name or description, case-insensitive.
    q: Option<String>,
    /// `en` matches `en` and `en-GB`; `en-GB` matches only itself.
    language: Option<String>,
    tag: Option<String>,
    registration: Option<String>,
}

fn escape_like(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for c in value.chars() {
        if matches!(c, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

fn encode_cursor(sort_key: &str, id: Uuid) -> String {
    format!("{id}.{}", hex::encode(sort_key))
}

fn decode_cursor(cursor: &str) -> ApiResult<(String, Uuid)> {
    let invalid = || ApiError::invalid_request("Invalid cursor");
    let (id, key) = cursor.split_once('.').ok_or_else(invalid)?;
    let id = Uuid::parse_str(id).map_err(|_| invalid())?;
    let key = hex::decode(key)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or_else(invalid)?;
    Ok((key, id))
}

/// `GET /api/v1/directory/instances`: listed instances by name, filtered.
async fn search(
    State(state): State<IndexerState>,
    Query(filters): Query<Filters>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Page<Entry>>> {
    let too_long: Vec<_> = [
        ("q", &filters.q),
        ("language", &filters.language),
        ("tag", &filters.tag),
        ("registration", &filters.registration),
    ]
    .into_iter()
    .filter(|(_, value)| {
        value
            .as_ref()
            .is_some_and(|value| value.chars().count() > MAX_FILTER_CHARS)
    })
    .map(|(field, _)| (field, "Must be at most 100 characters"))
    .collect();
    if !too_long.is_empty() {
        return Err(ApiError::validation(too_long));
    }
    let pattern = filters
        .q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(|q| format!("%{}%", escape_like(q)));
    let after = page.cursor.as_deref().map(decode_cursor).transpose()?;
    let (after_key, after_id) = after.unzip();

    let rows: Vec<Entry> = sqlx::query_as(concat!(
        "SELECT ",
        entry_columns!(),
        " FROM directory_entries \
         WHERE verified_at > now() - interval '3 days' \
           AND ($1::text IS NULL OR name ILIKE $1 OR description ILIKE $1) \
           AND ($2::text IS NULL OR language = $2 OR split_part(language, '-', 1) = $2) \
           AND ($3::text IS NULL OR $3 = ANY(tags)) \
           AND ($4::text IS NULL OR registration = $4) \
           AND ($5::text IS NULL OR (lower(name), id) > ($5, $6::uuid)) \
         ORDER BY lower(name), id \
         LIMIT $7"
    ))
    .bind(pattern)
    .bind(filters.language)
    .bind(filters.tag.map(|tag| tag.to_ascii_lowercase()))
    .bind(filters.registration)
    .bind(after_key)
    .bind(after_id)
    .bind(page.fetch_limit())
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Page::from_rows(rows, &page, |entry| {
        encode_cursor(&entry.sort_key, entry.id)
    })))
}

/// Rechecks due entries every minute, for the life of the process.
pub async fn run_refresh(state: IndexerState) {
    let mut tick = tokio::time::interval(REFRESH_TICK);
    loop {
        tick.tick().await;
        match refresh_due(&state).await {
            Ok(0) => {}
            Ok(checked) => tracing::info!(checked, "Directory entries rechecked"),
            Err(error) => tracing::warn!(%error, "Directory refresh failed"),
        }
    }
}

/// Deletes long-unverified entries and rechecks up to one batch of due ones.
/// Returns how many were rechecked.
pub async fn refresh_due(state: &IndexerState) -> Result<usize> {
    sqlx::query("DELETE FROM directory_entries WHERE verified_at < now() - interval '30 days'")
        .execute(&state.db)
        .await?;
    let due: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, origin FROM directory_entries WHERE next_check_at <= now() \
         ORDER BY next_check_at LIMIT $1",
    )
    .bind(REFRESH_BATCH)
    .fetch_all(&state.db)
    .await?;
    let checked = due.len();
    let mut tasks = JoinSet::new();
    for (id, origin) in due {
        let slot = state.fetch_slots.clone().acquire_owned().await?;
        let state = state.clone();
        tasks.spawn(async move {
            let _slot = slot;
            if let Err(error) = recheck(&state, id, &origin).await {
                tracing::warn!(%error, origin, "Directory entry recheck failed");
            }
        });
    }
    while tasks.join_next().await.is_some() {}
    Ok(checked)
}

async fn recheck(state: &IndexerState, id: Uuid, origin: &str) -> Result<(), sqlx::Error> {
    let delete = sqlx::query("DELETE FROM directory_entries WHERE id = $1").bind(id);
    // An address the current settings no longer accept is dropped unfetched.
    let Ok(origin) = Origin::parse(origin, state.allow_local) else {
        delete.execute(&state.db).await?;
        return Ok(());
    };
    match fetch::fetch(&state.client, &origin).await {
        Ok(manifest) => {
            sqlx::query(
                "UPDATE directory_entries SET \
                     first_seen_at = CASE WHEN instance_id = $2 THEN first_seen_at ELSE now() END, \
                     instance_id = $2, name = $3, description = $4, language = $5, tags = $6, \
                     registration = $7, member_count = $8, software_version = $9, \
                     verified_at = now(), next_check_at = now() + interval '6 hours', \
                     failures = 0, last_error = NULL \
                 WHERE id = $1",
            )
            .bind(id)
            .bind(manifest.instance_id)
            .bind(&manifest.name)
            .bind(&manifest.description)
            .bind(&manifest.language)
            .bind(&manifest.tags)
            .bind(&manifest.registration)
            .bind(manifest.member_count)
            .bind(&manifest.version)
            .execute(&state.db)
            .await?;
        }
        Err(FetchError::NotPublished) => {
            delete.execute(&state.db).await?;
        }
        Err(FetchError::Failed(message)) => {
            sqlx::query(
                "UPDATE directory_entries SET failures = failures + 1, last_error = left($2, 200), \
                     next_check_at = now() + least(interval '10 minutes' * power(2, least(failures, 6)), \
                                                   interval '6 hours') \
                 WHERE id = $1",
            )
            .bind(id)
            .bind(message)
            .execute(&state.db)
            .await?;
        }
    }
    Ok(())
}

/// Normalizes a host name or IP address for the blocklist, or `None` when
/// `input` is not one (paths, ports and credentials are refused).
pub fn normalize_host(input: &str) -> Option<String> {
    let input = input.trim();
    if input.is_empty() || input.len() > 253 {
        return None;
    }
    let url = Url::parse(&format!("https://{input}/")).ok()?;
    let host = url.host_str()?;
    (url.as_str() == format!("https://{host}/") && !host.ends_with('.')).then(|| host.to_owned())
}

/// Blocks `host` and its subdomains and deletes their entries. Returns how
/// many entries were deleted.
pub async fn block_host(db: &PgPool, host: &str, reason: &str) -> Result<u64> {
    let host = normalize_host(host).context("Not a host name or IP address")?;
    if reason.chars().count() > 200 {
        bail!("The reason must be at most 200 characters");
    }
    let mut tx = db.begin().await?;
    sqlx::query(
        "INSERT INTO blocked_hosts (host, reason) VALUES ($1, $2) \
         ON CONFLICT (host) DO UPDATE SET reason = EXCLUDED.reason",
    )
    .bind(&host)
    .bind(reason)
    .execute(&mut *tx)
    .await?;
    let removed = sqlx::query(
        "DELETE FROM directory_entries \
         WHERE host = $1 OR right(host, char_length($1) + 1) = '.' || $1",
    )
    .bind(&host)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(removed)
}

/// Lifts a block. Returns whether one existed.
pub async fn unblock_host(db: &PgPool, host: &str) -> Result<bool> {
    let host = normalize_host(host).context("Not a host name or IP address")?;
    let result = sqlx::query("DELETE FROM blocked_hosts WHERE host = $1")
        .bind(host)
        .execute(db)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Blocked hosts with their reasons, by host.
pub async fn blocked_hosts(db: &PgPool) -> Result<Vec<(String, String)>> {
    Ok(
        sqlx::query_as("SELECT host, reason FROM blocked_hosts ORDER BY host")
            .fetch_all(db)
            .await?,
    )
}

/// Deletes the entry for `url`. It may be submitted again; block the host to
/// prevent that. Returns whether an entry existed.
pub async fn remove_entry(db: &PgPool, url: &str) -> Result<bool> {
    let origin = Origin::parse(url, true).map_err(anyhow::Error::msg)?;
    let result = sqlx::query("DELETE FROM directory_entries WHERE origin = $1")
        .bind(origin.as_str())
        .execute(db)
        .await?;
    Ok(result.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_round_trip_and_rejection() {
        let id = Uuid::now_v7();
        let cursor = encode_cursor("heresy gaming. ünïcode", id);
        assert_eq!(
            decode_cursor(&cursor).unwrap(),
            ("heresy gaming. ünïcode".to_owned(), id)
        );
        for bad in [
            "",
            "nodot",
            "not-a-uuid.00",
            &format!("{id}.zz"),
            &format!("{id}.ff"),
        ] {
            assert!(decode_cursor(bad).is_err(), "{bad} is refused");
        }
    }

    #[test]
    fn like_patterns_are_literal() {
        assert_eq!(escape_like(r"100%_off\"), r"100\%\_off\\");
    }

    #[test]
    fn blocklist_hosts() {
        assert_eq!(
            normalize_host(" Evil.Example "),
            Some("evil.example".into())
        );
        assert_eq!(normalize_host("203.0.113.9"), Some("203.0.113.9".into()));
        for bad in [
            "",
            "evil.example/path",
            "evil.example:8443",
            "user@evil.example",
            "evil.example.",
            "https://evil.example",
        ] {
            assert_eq!(normalize_host(bad), None, "{bad} is refused");
        }
    }
}
