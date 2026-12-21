//! HTTP integration tests for the discovery indexer (Backend 11), against
//! real PostgreSQL. The indexer gets its own database, `muster_indexer_test`,
//! next to `DATABASE_URL`, and fetches manifests over real TCP from either the
//! real instance app or a scripted manifest server.
//!
//! Run with `cargo test --locked -- --ignored`.

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{State, connect_info::MockConnectInfo},
    http::{Request, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use muster_server::{
    AppState,
    config::Config as ServerConfig,
    db,
    discovery::{self, Config, IndexerState},
    storage,
};
use reqwest::Url;
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::{Mutex as AsyncMutex, MutexGuard};
use tower::ServiceExt;
use uuid::Uuid;

async fn serial() -> MutexGuard<'static, ()> {
    static LOCK: AsyncMutex<()> = AsyncMutex::const_new(());
    LOCK.lock().await
}

fn instance_database_url() -> String {
    std::env::var("DATABASE_URL").expect("DATABASE_URL")
}

/// Connects to the indexer test database, creating it on first use.
async fn indexer_pool() -> PgPool {
    let instance = PgPoolOptions::new()
        .max_connections(1)
        .connect(&instance_database_url())
        .await
        .expect("instance database");
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = 'muster_indexer_test')",
    )
    .fetch_one(&instance)
    .await
    .unwrap();
    if !exists {
        sqlx::query("CREATE DATABASE muster_indexer_test")
            .execute(&instance)
            .await
            .expect("CREATE DATABASE (needs CREATEDB)");
    }
    instance.close().await;
    let mut url = Url::parse(&instance_database_url()).unwrap();
    url.set_path("/muster_indexer_test");
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(url.as_str())
        .await
        .expect("indexer database");
    discovery::migrate(&pool).await.expect("indexer migrations");
    sqlx::query("TRUNCATE directory_communities, directory_entries, blocked_hosts")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

struct Indexer {
    app: Router,
    state: IndexerState,
    db: PgPool,
}

impl Indexer {
    async fn new(allow_local: bool) -> Self {
        let db = indexer_pool().await;
        let config = Config {
            bind: "127.0.0.1:0".parse().unwrap(),
            database_url: String::new(),
            trusted_proxies: Vec::new(),
            contact: Some("mailto:abuse@directory.example".into()),
            allow_local,
            source_url: muster_server::config::parse_source_url(None).unwrap(),
        };
        let state = IndexerState::new(db.clone(), &config).unwrap();
        let app = discovery::app(state.clone()).layer(MockConnectInfo(SocketAddr::from((
            [198, 51, 100, 20],
            40000,
        ))));
        Self { app, state, db }
    }

    async fn send(&self, request: Request<Body>) -> (StatusCode, Value) {
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    }

    async fn submit(&self, url: &str) -> (StatusCode, Value) {
        self.send(
            Request::post("/api/v1/directory/instances")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "url": url }).to_string()))
                .unwrap(),
        )
        .await
    }

    /// Whether a page on another origin may read this indexer's directory.
    async fn readable_from_other_origins(&self) -> bool {
        let response = self
            .app
            .clone()
            .oneshot(
                Request::get("/api/v1/directory/instances")
                    .header(header::ORIGIN, "https://client.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        response.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            == Some(&header::HeaderValue::from_static("https://client.example"))
    }

    async fn search(&self, query: &str) -> Value {
        let (status, body) = self
            .send(
                Request::get(format!("/api/v1/directory/instances{query}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn listed_urls(&self, query: &str) -> Vec<String> {
        self.search(query).await["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["url"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn sql(&self, statement: &'static str, origin: &str) {
        sqlx::query(statement)
            .bind(origin)
            .execute(&self.db)
            .await
            .unwrap();
    }
}

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    format!("http://{address}")
}

/// The real instance app, served over TCP.
async fn instance() -> (String, PgPool) {
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&instance_database_url())
        .await
        .unwrap();
    let instance_id = db::initialize(&pool).await.unwrap();
    let root = std::env::temp_dir().join(format!("muster-indexer-{}", Uuid::now_v7()));
    let storage = storage::initialize(&ServerConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        database_url: String::new(),
        storage_backend: "fs".into(),
        storage_root: root.to_string_lossy().into_owned(),
        trusted_proxies: Vec::new(),
        public_url: None,
        discord_templates: None,
        discovery_indexers: Vec::new(),
        outbound_allow_local: false,
        media: None,
        calls: Default::default(),
        embed_origins: Default::default(),
        hls: None,
        web_root: None,
        max_audio_kbps: 256,
        source_url: muster_server::config::parse_source_url(None).unwrap(),
    })
    .await
    .unwrap();
    let state = AppState::new(pool.clone(), storage, instance_id, Vec::new())
        .await
        .unwrap();
    (serve(muster_server::app(state)).await, pool)
}

async fn reset_instance_settings(pool: &PgPool) {
    sqlx::query(
        "UPDATE instance_settings SET registration_policy = 'invite', name = 'Muster',
         description = '', accent_color = NULL, language = 'en', tags = '{}',
         public_listing = false, show_member_count = false",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// What the scripted manifest server answers.
#[derive(Clone)]
enum Script {
    Manifest(Value),
    Status(StatusCode),
    Redirect,
    Body(String),
}

#[derive(Clone)]
struct Scripted {
    script: Arc<Mutex<Script>>,
    hits: Arc<AtomicUsize>,
}

async fn scripted_manifest(State(scripted): State<Scripted>) -> Response {
    scripted.hits.fetch_add(1, Ordering::SeqCst);
    let script = scripted.script.lock().unwrap().clone();
    match script {
        Script::Manifest(value) => axum::Json(value).into_response(),
        Script::Status(status) => status.into_response(),
        Script::Redirect => (
            StatusCode::FOUND,
            [(header::LOCATION, "http://169.254.169.254/latest/meta-data/")],
        )
            .into_response(),
        Script::Body(body) => body.into_response(),
    }
}

async fn scripted(script: Script) -> (String, Scripted) {
    let scripted = Scripted {
        script: Arc::new(Mutex::new(script)),
        hits: Arc::new(AtomicUsize::new(0)),
    };
    let app = Router::new()
        .route("/.well-known/muster", get(scripted_manifest))
        .with_state(scripted.clone());
    (serve(app).await, scripted)
}

fn manifest(name: &str) -> Value {
    json!({
        "software": "muster",
        "version": "0.1.0",
        "instanceId": Uuid::now_v7(),
        "name": name,
        "description": "Scripted test instance",
        "language": "en-GB",
        "tags": ["fps", "eu"],
        "registration": "application",
        "capabilities": "/api/capabilities",
        "futureField": { "ignored": true }
    })
}

#[tokio::test]
#[ignore = "requires PostgreSQL via DATABASE_URL"]
async fn lists_only_instances_that_publish_a_manifest() {
    let _guard = serial().await;
    let indexer = Indexer::new(true).await;
    let (url, instance_db) = instance().await;
    reset_instance_settings(&instance_db).await;
    assert!(
        indexer.readable_from_other_origins().await,
        "web clients search indexers"
    );

    // Listing is off by default: nothing to verify.
    let (status, body) = indexer.submit(&format!("{url}/")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["code"], "not_published");

    sqlx::query(
        "UPDATE instance_settings SET public_listing = true, name = 'Indexer Test',
         description = 'Tactical shooters', language = 'pt-BR', tags = '{milsim,eu}',
         registration_policy = 'invite'",
    )
    .execute(&instance_db)
    .await
    .unwrap();
    let instance_id: Uuid = sqlx::query_scalar("SELECT id FROM instance_identity")
        .fetch_one(&instance_db)
        .await
        .unwrap();

    let (status, entry) = indexer.submit(&format!("{url}/")).await;
    assert_eq!(status, StatusCode::CREATED, "{entry}");
    assert_eq!(entry["url"], url.as_str(), "stored as a canonical origin");
    assert_eq!(entry["instanceId"], instance_id.to_string());
    assert_eq!(entry["name"], "Indexer Test");
    assert_eq!(entry["language"], "pt-BR");
    assert_eq!(entry["tags"], json!(["milsim", "eu"]));
    assert_eq!(entry["registration"], "invite");
    assert_eq!(
        entry["memberCount"],
        Value::Null,
        "member count not opted in"
    );
    assert_eq!(entry["version"], env!("CARGO_PKG_VERSION"));
    assert!(entry.get("id").is_none() && entry.get("sortKey").is_none());

    // A quick resubmission answers from the directory without fetching.
    let (status, again) = indexer.submit(&url).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["verifiedAt"], entry["verifiedAt"]);

    // Search and filters.
    assert_eq!(indexer.listed_urls("").await, std::slice::from_ref(&url));
    assert_eq!(
        indexer.listed_urls("?q=TACTICAL").await,
        std::slice::from_ref(&url)
    );
    assert_eq!(
        indexer.listed_urls("?q=indexer%20test").await,
        std::slice::from_ref(&url)
    );
    assert!(
        indexer.listed_urls("?q=%25").await.is_empty(),
        "% is literal"
    );
    assert_eq!(
        indexer.listed_urls("?language=pt").await,
        std::slice::from_ref(&url)
    );
    assert_eq!(
        indexer.listed_urls("?language=pt-BR").await,
        std::slice::from_ref(&url)
    );
    assert!(indexer.listed_urls("?language=en").await.is_empty());
    assert_eq!(
        indexer.listed_urls("?tag=MILSIM").await,
        std::slice::from_ref(&url)
    );
    assert!(indexer.listed_urls("?tag=fps").await.is_empty());
    assert_eq!(
        indexer.listed_urls("?registration=invite").await,
        std::slice::from_ref(&url)
    );
    assert!(indexer.listed_urls("?registration=open").await.is_empty());

    // Opting in to the member count publishes it on the next verification.
    sqlx::query("UPDATE instance_settings SET show_member_count = true")
        .execute(&instance_db)
        .await
        .unwrap();
    indexer
        .sql(
            "UPDATE directory_entries SET next_check_at = now() - interval '1 second'
             WHERE origin = $1",
            &url,
        )
        .await;
    assert_eq!(discovery::refresh_due(&indexer.state).await.unwrap(), 1);
    let listed = indexer.search("").await;
    assert!(listed["items"][0]["memberCount"].as_i64().unwrap() >= 0);

    // Turning listing off removes the entry at the next recheck.
    sqlx::query("UPDATE instance_settings SET public_listing = false")
        .execute(&instance_db)
        .await
        .unwrap();
    indexer
        .sql(
            "UPDATE directory_entries SET next_check_at = now() - interval '1 second'
             WHERE origin = $1",
            &url,
        )
        .await;
    assert_eq!(discovery::refresh_due(&indexer.state).await.unwrap(), 1);
    assert!(indexer.listed_urls("").await.is_empty());

    // Resubmitting after opting out also removes it at once.
    sqlx::query("UPDATE instance_settings SET public_listing = true")
        .execute(&instance_db)
        .await
        .unwrap();
    assert_eq!(indexer.submit(&url).await.0, StatusCode::CREATED);
    sqlx::query("UPDATE instance_settings SET public_listing = false")
        .execute(&instance_db)
        .await
        .unwrap();
    indexer
        .sql(
            "UPDATE directory_entries SET verified_at = now() - interval '2 minutes'
             WHERE origin = $1",
            &url,
        )
        .await;
    let (status, body) = indexer.submit(&url).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["code"], "not_published");
    assert!(indexer.listed_urls("").await.is_empty());

    reset_instance_settings(&instance_db).await;
}

/// Creates a community owned by a fresh account, with one group per game.
async fn community(pool: &PgPool, name: &str, recruitment: &str, games: &[&str]) -> Uuid {
    let (owner, id) = (Uuid::now_v7(), Uuid::now_v7());
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO users (id, username, display_name) VALUES ($1, $2, $2)")
        .bind(owner)
        .bind(format!("idx_{}", &owner.simple().to_string()[16..]))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO communities (id, name, tag, description, owner_id, recruitment)
         VALUES ($1, $2, 'IDX', 'Weekly ops', $3, $4)",
    )
    .bind(id)
    .bind(name)
    .bind(owner)
    .bind(recruitment)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)")
        .bind(id)
        .bind(owner)
        .execute(&mut *tx)
        .await
        .unwrap();
    for game in games {
        sqlx::query(
            "INSERT INTO community_groups (id, community_id, name, game) VALUES ($1, $2, $3, $3)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(game)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    id
}

async fn drop_community(pool: &PgPool, id: Uuid) {
    let owner: Uuid =
        sqlx::query_scalar("DELETE FROM communities WHERE id = $1 RETURNING owner_id")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(owner)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires PostgreSQL via DATABASE_URL"]
async fn lists_recruiting_communities() {
    let _guard = serial().await;
    let indexer = Indexer::new(true).await;
    let (url, instance_db) = instance().await;
    reset_instance_settings(&instance_db).await;
    sqlx::query(
        "UPDATE instance_settings SET public_listing = true, name = 'Community Host',
         language = 'de', tags = '{milsim}', show_member_count = true",
    )
    .execute(&instance_db)
    .await
    .unwrap();
    // Names unique to this run: the instance database is shared with other tests.
    let run = &Uuid::now_v7().simple().to_string()[20..];
    let recruiting = community(
        &instance_db,
        &format!("Zulu {run}"),
        "application",
        &["Arma 3", "DCS World", "Arma 3"],
    )
    .await;
    let closed = community(&instance_db, &format!("Yankee {run}"), "closed", &["Squad"]).await;

    let (status, entry) = indexer.submit(&url).await;
    assert_eq!(status, StatusCode::CREATED, "{entry}");
    assert!(entry["recruitingCommunities"].as_i64().unwrap() >= 1);
    let games: Vec<&str> = entry["games"]
        .as_array()
        .unwrap()
        .iter()
        .map(|game| game.as_str().unwrap())
        .collect();
    assert!(games.contains(&"Arma 3") && games.contains(&"DCS World"));
    assert!(
        !games.contains(&"Squad"),
        "closed communities are not published"
    );

    let communities = |query: String| {
        let indexer = &indexer;
        async move {
            let (status, body) = indexer
                .send(
                    Request::get(format!("/api/v1/directory/communities{query}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["items"].as_array().unwrap().clone()
        }
    };
    let found = communities(format!("?q={run}")).await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0],
        json!({
            "instanceUrl": url,
            "instanceName": "Community Host",
            "communityId": recruiting,
            "name": format!("Zulu {run}"),
            "tag": "IDX",
            "description": "Weekly ops",
            "recruitment": "application",
            "memberCount": 1,
            "games": ["Arma 3", "DCS World"],
        })
    );
    for filter in [
        "&recruitment=application",
        "&game=arma%203",
        "&language=de",
        "&tag=MILSIM",
    ] {
        assert_eq!(
            communities(format!("?q={run}{filter}")).await.len(),
            1,
            "{filter}"
        );
    }
    for filter in [
        "&recruitment=open",
        "&game=Squad",
        "&language=en",
        "&tag=fps",
    ] {
        assert!(
            communities(format!("?q={run}{filter}")).await.is_empty(),
            "{filter}"
        );
    }
    assert_eq!(
        indexer.listed_urls("?game=DCS%20WORLD").await,
        std::slice::from_ref(&url)
    );
    assert!(indexer.listed_urls("?game=Squad").await.is_empty());
    let (status, body) = indexer
        .send(
            Request::get(format!(
                "/api/v1/directory/communities?game={}",
                "x".repeat(101)
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["fields"]["game"].is_string());

    // Closing recruitment drops the community at the next verification.
    sqlx::query("UPDATE communities SET recruitment = 'closed' WHERE id = $1")
        .bind(recruiting)
        .execute(&instance_db)
        .await
        .unwrap();
    indexer
        .sql(
            "UPDATE directory_entries SET next_check_at = now() - interval '1 second'
             WHERE origin = $1",
            &url,
        )
        .await;
    assert_eq!(discovery::refresh_due(&indexer.state).await.unwrap(), 1);
    assert!(communities(format!("?q={run}")).await.is_empty());

    // An entry that stops being verified hides its communities with it.
    sqlx::query("UPDATE communities SET recruitment = 'open' WHERE id = $1")
        .bind(recruiting)
        .execute(&instance_db)
        .await
        .unwrap();
    indexer
        .sql(
            "UPDATE directory_entries SET verified_at = now() - interval '2 minutes'
             WHERE origin = $1",
            &url,
        )
        .await;
    assert_eq!(indexer.submit(&url).await.0, StatusCode::OK);
    assert_eq!(communities(format!("?q={run}")).await.len(), 1);
    indexer
        .sql(
            "UPDATE directory_entries SET verified_at = now() - interval '4 days'
             WHERE origin = $1",
            &url,
        )
        .await;
    assert!(communities(format!("?q={run}")).await.is_empty());

    drop_community(&instance_db, recruiting).await;
    drop_community(&instance_db, closed).await;
    reset_instance_settings(&instance_db).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL via DATABASE_URL"]
async fn refuses_invalid_manifests_and_backs_off_on_failure() {
    let _guard = serial().await;
    let indexer = Indexer::new(true).await;
    let (url, server) = scripted(Script::Manifest(manifest("Scripted"))).await;

    let cases = [
        (
            Script::Manifest(json!({ "software": "mastodon" })),
            "not a Muster manifest",
        ),
        (
            Script::Manifest({
                let mut m = manifest("x");
                m["software"] = json!("other");
                m
            }),
            "field software",
        ),
        (
            Script::Manifest({
                let mut m = manifest("x");
                m["tags"] = json!(["Not A Tag"]);
                m
            }),
            "field tags",
        ),
        (
            Script::Manifest({
                let mut m = manifest("x");
                m["communities"] = json!([{
                    "id": Uuid::now_v7(),
                    "name": "Closed",
                    "tag": "CL",
                    "recruitment": "closed",
                }]);
                m
            }),
            "field communities",
        ),
        (Script::Body("x".repeat(260 * 1024)), "larger than 256 KiB"),
        (Script::Body("not json".into()), "not a Muster manifest"),
        (Script::Redirect, "redirects are not followed"),
        (
            Script::Status(StatusCode::INTERNAL_SERVER_ERROR),
            "returned HTTP 500",
        ),
    ];
    for (script, message) in cases {
        *server.script.lock().unwrap() = script;
        let (status, body) = indexer.submit(&url).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["code"], "verification_failed");
        assert!(
            body["message"].as_str().unwrap().contains(message),
            "{message}: {body}"
        );
    }
    *server.script.lock().unwrap() = Script::Status(StatusCode::GONE);
    assert_eq!(indexer.submit(&url).await.1["code"], "not_published");
    assert!(indexer.listed_urls("").await.is_empty());

    // A valid manifest is listed; a later failure keeps it listed but backs off.
    *server.script.lock().unwrap() = Script::Manifest(manifest("Scripted"));
    assert_eq!(indexer.submit(&url).await.0, StatusCode::CREATED);
    *server.script.lock().unwrap() = Script::Status(StatusCode::SERVICE_UNAVAILABLE);
    for expected_minutes in [10.0, 20.0] {
        indexer
            .sql(
                "UPDATE directory_entries SET next_check_at = now() - interval '1 second'
                 WHERE origin = $1",
                &url,
            )
            .await;
        assert_eq!(discovery::refresh_due(&indexer.state).await.unwrap(), 1);
        let (failures, error, minutes): (i32, String, f64) = sqlx::query_as(
            "SELECT failures, last_error,
                    extract(epoch FROM next_check_at - now())::float8 / 60
             FROM directory_entries WHERE origin = $1",
        )
        .bind(&url)
        .fetch_one(&indexer.db)
        .await
        .unwrap();
        assert_eq!(error, "The manifest request returned HTTP 503");
        assert!(
            (minutes - expected_minutes).abs() < 1.0,
            "retry after {minutes} min, failure {failures}"
        );
    }
    assert_eq!(indexer.listed_urls("").await, std::slice::from_ref(&url));

    // Unverified for three days: hidden. For thirty: deleted.
    indexer
        .sql(
            "UPDATE directory_entries SET verified_at = now() - interval '4 days',
             next_check_at = now() + interval '1 hour' WHERE origin = $1",
            &url,
        )
        .await;
    assert!(indexer.listed_urls("").await.is_empty());
    indexer
        .sql(
            "UPDATE directory_entries SET verified_at = now() - interval '31 days'
             WHERE origin = $1",
            &url,
        )
        .await;
    discovery::refresh_due(&indexer.state).await.unwrap();
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM directory_entries")
        .fetch_one(&indexer.db)
        .await
        .unwrap();
    assert_eq!(remaining, 0);
}

#[tokio::test]
#[ignore = "requires PostgreSQL via DATABASE_URL"]
async fn refuses_addresses_outside_the_public_internet() {
    let _guard = serial().await;
    let indexer = Indexer::new(false).await;
    let (url, server) = scripted(Script::Manifest(manifest("Internal"))).await;
    let port = Url::parse(&url).unwrap().port().unwrap();

    for (input, message) in [
        (url.clone(), "Must start with https://"),
        (
            format!("https://127.0.0.1:{port}"),
            "Must not point to a private or reserved address",
        ),
        (
            format!("https://[::ffff:127.0.0.1]:{port}"),
            "Must not point to a private or reserved address",
        ),
        (
            "https://169.254.169.254".into(),
            "Must not point to a private or reserved address",
        ),
        (
            format!("https://muster.example.org:{port}/admin"),
            "Must be the instance address only, without a path",
        ),
    ] {
        let (status, body) = indexer.submit(&input).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{input}: {body}");
        assert_eq!(body["fields"]["url"], message, "{input}");
    }
    // A name that resolves only to loopback is refused by the resolver.
    let (status, body) = indexer.submit(&format!("https://localhost:{port}")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body["message"],
        "The address does not resolve to a public IP address"
    );
    assert_eq!(server.hits.load(Ordering::SeqCst), 0, "nothing was fetched");

    // Submissions are limited per client, valid or not.
    for _ in 0..4 {
        assert_eq!(indexer.submit("not a url").await.0, StatusCode::BAD_REQUEST);
    }
    let (status, body) = indexer.submit("not a url").await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
}

#[tokio::test]
#[ignore = "requires PostgreSQL via DATABASE_URL"]
async fn operator_blocklist_and_pagination() {
    let _guard = serial().await;
    let indexer = Indexer::new(true).await;
    let (url, server) = scripted(Script::Manifest(manifest("Blocked Later"))).await;
    assert_eq!(indexer.submit(&url).await.0, StatusCode::CREATED);

    // Blocking a host removes its entries and refuses it.
    assert_eq!(
        discovery::block_host(&indexer.db, "127.0.0.1", "test")
            .await
            .unwrap(),
        1
    );
    let hits = server.hits.load(Ordering::SeqCst);
    let (status, body) = indexer.submit(&url).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "host_blocked");
    assert_eq!(
        server.hits.load(Ordering::SeqCst),
        hits,
        "blocked before fetching"
    );
    assert_eq!(
        discovery::blocked_hosts(&indexer.db).await.unwrap(),
        [("127.0.0.1".to_owned(), "test".to_owned())]
    );
    assert!(
        discovery::unblock_host(&indexer.db, "127.0.0.1")
            .await
            .unwrap()
    );
    assert_eq!(indexer.submit(&url).await.0, StatusCode::CREATED);
    assert!(discovery::remove_entry(&indexer.db, &url).await.unwrap());
    assert!(!discovery::remove_entry(&indexer.db, &url).await.unwrap());

    // Entries for other hosts, inserted directly: subdomain blocking and paging.
    for (origin, host, name) in [
        ("https://evil.example", "evil.example", "Bravo"),
        ("https://a.evil.example", "a.evil.example", "alpha"),
        ("https://notevil.example", "notevil.example", "Charlie"),
        ("https://d.example", "d.example", "Alpha"),
    ] {
        sqlx::query(
            "INSERT INTO directory_entries (id, origin, host, instance_id, name, description,
                 language, tags, registration, software_version, verified_at, next_check_at)
             VALUES ($1, $2, $3, $1, $4, '', 'en', '{}', 'open', '0.1.0', now(),
                 now() + interval '6 hours')",
        )
        .bind(Uuid::now_v7())
        .bind(origin)
        .bind(host)
        .bind(name)
        .execute(&indexer.db)
        .await
        .unwrap();
    }
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let query = match &cursor {
            Some(cursor) => format!("?limit=1&cursor={cursor}"),
            None => "?limit=1".into(),
        };
        let page = indexer.search(&query).await;
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        seen.push(items[0]["name"].as_str().unwrap().to_owned());
        match page["nextCursor"].as_str() {
            Some(next) => cursor = Some(next.to_owned()),
            None => break,
        }
    }
    assert_eq!(seen.len(), 4, "every entry exactly once: {seen:?}");
    assert_eq!(seen[2..], ["Bravo", "Charlie"]);
    let (status, _) = indexer
        .send(
            Request::get("/api/v1/directory/instances?cursor=garbage")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    assert_eq!(
        discovery::block_host(&indexer.db, "EVIL.example", "spam")
            .await
            .unwrap(),
        2,
        "the host and its subdomain"
    );
    assert_eq!(
        indexer.listed_urls("").await,
        ["https://d.example", "https://notevil.example"]
    );
    assert!(
        discovery::block_host(&indexer.db, "evil.example/path", "")
            .await
            .is_err()
    );
}

#[tokio::test]
#[ignore = "requires PostgreSQL via DATABASE_URL"]
async fn capabilities_and_probes() {
    let _guard = serial().await;
    let indexer = Indexer::new(false).await;
    let (status, body) = indexer
        .send(
            Request::get("/api/capabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["software"], "muster-indexer");
    assert_eq!(
        body["features"],
        json!(["directory", "directory.communities"])
    );
    assert_eq!(body["contact"], "mailto:abuse@directory.example");
    assert_eq!(body["sourceUrl"], "https://github.com/KRDucky/muster");
    for path in ["/health/live", "/health/ready"] {
        let (status, _) = indexer
            .send(Request::get(path).body(Body::empty()).unwrap())
            .await;
        assert_eq!(status, StatusCode::OK, "{path}");
    }
    let (status, body) = indexer
        .send(
            Request::get("/api/v1/directory/instances?q=".to_owned() + &"x".repeat(101))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, _) = indexer
        .send(
            Request::delete("/api/v1/directory/instances")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}
