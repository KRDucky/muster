//! In-process HTTP tests for the v1 API conventions, against a real PostgreSQL
//! database (`DATABASE_URL`). Run with `cargo test -- --ignored`.
//!
//! Every test removes the accounts and audit rows it creates, because the CI
//! smoke test that runs afterwards expects an empty instance.

use axum::{
    Router,
    body::Body,
    extract::connect_info::MockConnectInfo,
    http::{HeaderMap, Method, Request, StatusCode, header},
};
use mediasoup::prelude::Transport;
use muster_server::{AppState, auth::hash_password, config::Config, db, storage};
use serde_json::{Value, json};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::net::SocketAddr;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::sync::{Mutex, MutexGuard};
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "integration test passphrase";
/// `MUSTER_PUBLIC_URL` of the harness used for Steam sign-in.
const STEAM_TEST_ORIGIN: &str = "https://muster.test";

/// Password hashing is capped at four concurrent workers; running these tests
/// one at a time keeps them from tripping that limit.
///
/// Each test starts from a clean database: one that panicked never cleaned
/// up, so every account, and what hangs off them, is cleared first. (Not
/// per harness: some tests build a second one midway.)
async fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::const_new(());
    let guard = LOCK.lock().await;
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&std::env::var("DATABASE_URL").expect("DATABASE_URL"))
        .await
        .expect("database");
    db::initialize(&pool).await.expect("migrations");
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database.ends_with("_test"), "not a test database");
    let leftovers: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM users")
        .fetch_all(&pool)
        .await
        .unwrap();
    purge(&pool, &leftovers).await;
    pool.close().await;
    guard
}

struct Harness {
    app: Router,
    /// The server state the app was built with, for background work that
    /// tests run directly.
    state: AppState,
    pool: PgPool,
    /// The `application_name` of this harness's connections.
    tag: String,
    instance_id: Uuid,
    users: Vec<Uuid>,
    storage: opendal::Operator,
}

impl Harness {
    /// Each test passes its own client address so the login rate limiter
    /// treats the tests as separate peers.
    async fn new(peer: [u8; 4]) -> Self {
        Self::behind(peer, "").await
    }

    /// As `new`, trusting `proxies` (MUSTER_TRUSTED_PROXIES syntax).
    async fn behind(peer: [u8; 4], proxies: &str) -> Self {
        Self::build(peer, proxies, None).await
    }

    /// As `new`, with `MUSTER_PUBLIC_URL` set to `STEAM_TEST_ORIGIN`.
    async fn with_origin(peer: [u8; 4]) -> Self {
        Self::build_with(peer, "", None, |state| {
            state.with_public_url(Some(reqwest::Url::parse(STEAM_TEST_ORIGIN).unwrap()))
        })
        .await
    }

    /// As `behind`, with Steam sign-in pointed at a stand-in OpenID provider.
    async fn build(peer: [u8; 4], proxies: &str, steam: Option<reqwest::Url>) -> Self {
        Self::build_with(peer, proxies, steam, |state| state).await
    }

    /// As `build`, with `configure` applied to the server state.
    async fn build_with(
        peer: [u8; 4],
        proxies: &str,
        steam: Option<reqwest::Url>,
        configure: impl FnOnce(AppState) -> AppState,
    ) -> Self {
        let tag = format!("muster-test-{}", Uuid::now_v7());
        let options: PgConnectOptions = std::env::var("DATABASE_URL")
            .expect("DATABASE_URL")
            .parse()
            .expect("DATABASE_URL");
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .connect_with(options.application_name(&tag))
            .await
            .expect("database");
        let instance_id = db::initialize(&pool).await.expect("migrations");
        let root = std::env::temp_dir().join(format!("muster-http-{}", Uuid::now_v7()));
        let storage = storage::initialize(&Config {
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
        })
        .await
        .expect("storage");
        let proxies = muster_server::config::parse_trusted_proxies(proxies).unwrap();
        let mut state = AppState::new(pool.clone(), storage.clone(), instance_id, proxies)
            .await
            .expect("state");
        if let Some(endpoint) = steam {
            state = state
                .with_steam_endpoint(endpoint)
                .with_public_url(Some(reqwest::Url::parse(STEAM_TEST_ORIGIN).unwrap()));
        }
        // Most tests make several communities; the one-community rule has
        // tests of its own that turn it back on.
        let state = configure(state.with_single_community(false));
        let app = muster_server::app(state.clone())
            .layer(MockConnectInfo(SocketAddr::from((peer, 40000))));
        Self {
            app,
            state,
            pool,
            tag,
            instance_id,
            users: Vec::new(),
            storage,
        }
    }

    async fn account(&mut self, prefix: &str, admin: bool) -> (Uuid, String) {
        let id = Uuid::now_v7();
        let username = format!("{prefix}_{}", &id.simple().to_string()[20..]);
        sqlx::query(
            "INSERT INTO users (id, username, display_name, is_instance_admin)
             VALUES ($1, $2, $2, $3)",
        )
        .bind(id)
        .bind(&username)
        .bind(admin)
        .execute(&self.pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO user_credentials (user_id, password_hash) VALUES ($1, $2)")
            .bind(id)
            .bind(hash_password(PASSWORD.into()).await.unwrap())
            .execute(&self.pool)
            .await
            .unwrap();
        self.users.push(id);
        (id, username)
    }

    async fn login(&self, username: &str) -> String {
        self.login_as(username, PASSWORD, None).await
    }

    async fn login_as(&self, username: &str, password: &str, agent: Option<&str>) -> String {
        let mut request =
            Request::post("/api/v1/auth/login").header(header::CONTENT_TYPE, "application/json");
        if let Some(agent) = agent {
            request = request.header(header::USER_AGENT, agent);
        }
        let body = json!({ "username": username, "password": password }).to_string();
        let (status, _, body) = self.send(request.body(Body::from(body)).unwrap()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["accessToken"].as_str().unwrap().to_owned()
    }

    /// A login attempt from `forwarded_for` (an X-Forwarded-For value).
    async fn try_login(
        &self,
        username: &str,
        password: &str,
        forwarded_for: Option<&str>,
    ) -> (StatusCode, Value) {
        let mut request =
            Request::post("/api/v1/auth/login").header(header::CONTENT_TYPE, "application/json");
        if let Some(value) = forwarded_for {
            request = request.header("x-forwarded-for", value);
        }
        let body = json!({ "username": username, "password": password }).to_string();
        let (status, _, body) = self.send(request.body(Body::from(body)).unwrap()).await;
        (status, body)
    }

    /// Registers from client address `client` (via X-Forwarded-For; the
    /// harness must trust 127.0.0.0/8). Records created accounts for cleanup.
    async fn register(&mut self, client: &str, body: Value) -> (StatusCode, Value) {
        let request = Request::post("/api/v1/auth/register")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-forwarded-for", client)
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, body) = self.send(request).await;
        if let Some(id) = body["id"].as_str() {
            self.users.push(id.parse().unwrap());
        }
        (status, body)
    }

    async fn set_policy(&self, token: &str, policy: &str) {
        let (status, _, body) = self
            .call(
                Method::PUT,
                "/api/v1/admin/registration",
                Some(token),
                Some(json!({ "policy": policy })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    /// A login carrying an optional second-factor code, from `client`
    /// (via X-Forwarded-For; the harness must trust 127.0.0.0/8).
    async fn login_2fa(
        &self,
        username: &str,
        password: &str,
        code: Option<&str>,
        client: &str,
    ) -> (StatusCode, Value) {
        let body = json!({ "username": username, "password": password, "twoFactorCode": code });
        let request = Request::post("/api/v1/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-forwarded-for", client)
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, body) = self.send(request).await;
        (status, body)
    }

    async fn me_status(&self, token: &str) -> StatusCode {
        self.call(Method::GET, "/api/v1/auth/me", Some(token), None)
            .await
            .0
    }

    async fn call(
        &self,
        method: Method,
        uri: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, HeaderMap, Value) {
        let mut request = Request::builder().method(method).uri(uri);
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let request = match body {
            Some(body) => request
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string())),
            None => request.body(Body::empty()),
        };
        self.send(request.unwrap()).await
    }

    /// As `call`, from client address `client` (via X-Forwarded-For; the
    /// harness must trust 127.0.0.0/8).
    async fn call_from(
        &self,
        client: &str,
        method: Method,
        uri: &str,
        token: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-forwarded-for", client)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let (status, _, body) = self
            .send(request.body(Body::from(body.to_string())).unwrap())
            .await;
        (status, body)
    }

    /// For non-JSON responses such as the admin page.
    async fn call_raw(&self, uri: &str) -> (StatusCode, HeaderMap, String) {
        let response = self
            .app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        (
            status,
            headers,
            String::from_utf8_lossy(&bytes).into_owned(),
        )
    }

    async fn send(&self, request: Request<Body>) -> (StatusCode, HeaderMap, Value) {
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| panic!("non-JSON body: {}", String::from_utf8_lossy(&bytes)))
        };
        (status, headers, body)
    }

    async fn cleanup(mut self) {
        purge(&self.pool, &self.users).await;
        self.users.clear();
    }
}

/// A test that panics midway still removes what it made, so that later tests
/// (those that need a server without communities, say) do not trip over it.
impl Drop for Harness {
    fn drop(&mut self) {
        if self.users.is_empty() || !std::thread::panicking() {
            return;
        }
        let users = std::mem::take(&mut self.users);
        let tag = std::mem::take(&mut self.tag);
        let url = std::env::var("DATABASE_URL").expect("DATABASE_URL");
        // The test's runtime is unwinding: clean up from a runtime of our own.
        let _ = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let pool = PgPoolOptions::new()
                        .max_connections(1)
                        // A lock the panicking test still holds must not hang us.
                        .after_connect(|conn, _| {
                            Box::pin(async move {
                                sqlx::Executor::execute(conn, "SET lock_timeout = '10s'").await?;
                                Ok(())
                            })
                        })
                        .connect(&url)
                        .await
                        .unwrap();
                    // The test's runtime is blocked, so its connections can
                    // hold a transaction open; end them first.
                    sqlx::query(
                        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
                         WHERE application_name = $1",
                    )
                    .bind(&tag)
                    .execute(&pool)
                    .await
                    .unwrap();
                    purge(&pool, &users).await;
                });
        })
        .join();
    }
}

/// Removes `users` and what they made, and restores the instance defaults.
async fn purge(pool: &PgPool, users: &[Uuid]) {
    // Instance settings are instance-wide; restore the defaults.
    sqlx::query(
        "UPDATE instance_settings SET registration_policy = 'invite', name = 'Muster',
         description = '', accent_color = NULL, language = 'en', tags = '{}',
         public_listing = false, show_member_count = false, steam_sign_in = false,
         interconnect_policy = 'disabled'",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("DELETE FROM instance_keys")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "DELETE FROM admin_audit WHERE target_id IN
         (SELECT id FROM instance_invites WHERE created_by = ANY($1))",
    )
    .bind(users)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("DELETE FROM users WHERE invite_id IN (SELECT id FROM instance_invites WHERE created_by = ANY($1))")
        .bind(users)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM instance_invites WHERE created_by = ANY($1)")
        .bind(users)
        .execute(pool)
        .await
        .unwrap();
    // Owners cannot be deleted while they own a community.
    sqlx::query(
        "DELETE FROM admin_audit WHERE target_id IN
         (SELECT id FROM communities WHERE owner_id = ANY($1))",
    )
    .bind(users)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("DELETE FROM communities WHERE owner_id = ANY($1)")
        .bind(users)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM address_bans WHERE created_by = ANY($1)")
        .bind(users)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM admin_audit WHERE actor_id = ANY($1) OR target_id = ANY($1)")
        .bind(users)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE id = ANY($1)")
        .bind(users)
        .execute(pool)
        .await
        .unwrap();
}

fn assert_error(status: StatusCode, body: &Value, expected: StatusCode, code: &str) {
    assert_eq!(status, expected, "{body}");
    assert_eq!(body["code"], code, "{body}");
    assert!(body["message"].as_str().is_some_and(|m| !m.is_empty()));
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn a_test_that_panics_still_cleans_up() {
    let _serial = serial().await;
    let made = Arc::new(std::sync::Mutex::new(None));
    let seen = made.clone();
    let failed = tokio::spawn(async move {
        let mut h = Harness::new([127, 0, 1, 204]).await;
        let (user, name) = h.account("panicky", false).await;
        let token = h.login(&name).await;
        let id = community(&h, &token, "Left Behind").await;
        *seen.lock().unwrap() = Some((user, Uuid::parse_str(&id).unwrap()));
        panic!("a test failing midway");
    })
    .await;
    assert!(failed.unwrap_err().is_panic());
    let (user, id) = made.lock().unwrap().unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&std::env::var("DATABASE_URL").unwrap())
        .await
        .unwrap();
    let left: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM users WHERE id = $1),
                (SELECT count(*) FROM communities WHERE id = $2)",
    )
    .bind(user)
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    if left != (0, 0) {
        purge(&pool, &[user]).await;
    }
    assert_eq!(left, (0, 0));
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn capabilities_and_error_envelope() {
    let _serial = serial().await;
    let h = Harness::new([127, 0, 1, 1]).await;

    let (status, headers, body) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["software"], "muster");
    assert_eq!(body["instanceId"], h.instance_id.to_string());
    assert_eq!(body["apiVersions"], json!(["v1"]));
    assert!(
        body["features"]
            .as_array()
            .unwrap()
            .contains(&json!("auth.password"))
    );
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");

    // Web clients on other origins may use the API (bearer tokens, no cookies).
    let (status, headers, _) = h
        .send(
            Request::options("/api/v1/auth/login")
                .header(header::ORIGIN, "https://client.example")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "content-type")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "https://client.example"
    );
    assert!(!headers.contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS));

    let (status, headers, _) = h.call_raw("/admin").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("default-src 'none'")
    );
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");

    let (status, _, body) = h.call(Method::GET, "/api/v1/nonexistent", None, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    let (status, _, body) = h.call(Method::GET, "/api/v1/auth/login", None, None).await;
    assert_error(
        status,
        &body,
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
    );

    let malformed = Request::post("/api/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{not json"))
        .unwrap();
    let (status, _, body) = h.send(malformed).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");

    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/auth/login",
            None,
            Some(json!({ "username": "x" })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");

    let untyped = Request::post("/api/v1/auth/login")
        .body(Body::from(r#"{"username":"x","password":"y"}"#))
        .unwrap();
    let (status, _, body) = h.send(untyped).await;
    assert_error(
        status,
        &body,
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "unsupported_media_type",
    );

    let oversized = Request::post("/api/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(format!(
            r#"{{"username":"x","password":"{}"}}"#,
            "a".repeat(muster_server::MAX_JSON_BODY_BYTES)
        )))
        .unwrap();
    let (status, _, body) = h.send(oversized).await;
    assert_error(
        status,
        &body,
        StatusCode::PAYLOAD_TOO_LARGE,
        "payload_too_large",
    );

    let (status, _, body) = h.call(Method::GET, "/api/v1/auth/me", None, None).await;
    assert_error(status, &body, StatusCode::UNAUTHORIZED, "unauthorized");
    let (status, _, body) = h
        .call(Method::GET, "/api/v1/auth/me", Some("not-a-token"), None)
        .await;
    assert_error(status, &body, StatusCode::UNAUTHORIZED, "unauthorized");
    let unknown = "0".repeat(64);
    let (status, _, body) = h
        .call(Method::GET, "/api/v1/auth/me", Some(&unknown), None)
        .await;
    assert_error(status, &body, StatusCode::UNAUTHORIZED, "unauthorized");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn login_session_and_logout() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 2]).await;
    let (id, username) = h.account("http_member", false).await;

    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/auth/login",
            None,
            Some(json!({ "username": username, "password": "the wrong passphrase" })),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
    );
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/auth/login",
            None,
            Some(json!({ "username": "no_such_account", "password": PASSWORD })),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
    );

    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/auth/login",
            None,
            Some(json!({ "username": username.to_uppercase(), "password": PASSWORD })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["tokenType"], "Bearer");
    assert_eq!(body["expiresIn"], 604800);
    let token = body["accessToken"].as_str().unwrap().to_owned();

    let (status, _, me) = h
        .call(Method::GET, "/api/v1/auth/me", Some(&token), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        me,
        json!({ "id": id, "username": username, "displayName": username, "isInstanceAdmin": false, "bot": false })
    );

    let (status, _, body) = h
        .call(Method::GET, "/api/v1/admin/users", Some(&token), None)
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    let (status, _, _) = h
        .call(Method::POST, "/api/v1/auth/logout", Some(&token), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, body) = h
        .call(Method::GET, "/api/v1/auth/me", Some(&token), None)
        .await;
    assert_error(status, &body, StatusCode::UNAUTHORIZED, "unauthorized");
    let (status, _, _) = h
        .call(Method::POST, "/api/v1/auth/logout", Some(&token), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "logout is idempotent");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn admin_validation_and_pagination() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 3]).await;
    let (admin_id, admin) = h.account("http_admin", true).await;
    let (member_id, member) = h.account("http_member", false).await;
    let token = h.login(&admin).await;
    let member_token = h.login(&member).await;

    let (status, _, body) = h.call(Method::GET, "/api/v1/admin/users", None, None).await;
    assert_error(status, &body, StatusCode::UNAUTHORIZED, "unauthorized");

    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/admin/users",
            Some(&token),
            Some(
                json!({ "username": "x", "displayName": "", "email": "bad", "password": "short" }),
            ),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    for field in ["username", "displayName", "email", "password"] {
        assert!(body["fields"][field].is_string(), "missing {field}: {body}");
    }

    let tag = &Uuid::now_v7().simple().to_string()[20..];
    for index in 0..3 {
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/admin/users",
                Some(&token),
                Some(json!({
                    "username": format!("page_{tag}_{index}"),
                    "displayName": "Paged",
                    "email": null,
                    "password": PASSWORD,
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        h.users.push(body["id"].as_str().unwrap().parse().unwrap());
    }
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/admin/users",
            Some(&token),
            Some(json!({ "username": format!("page_{tag}_0"), "displayName": "Dup", "email": null, "password": PASSWORD })),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // Walk every page; usernames must arrive strictly ascending with no repeats.
    let mut seen: Vec<String> = Vec::new();
    let mut uri = "/api/v1/admin/users?limit=2".to_owned();
    loop {
        let (status, _, page) = h.call(Method::GET, &uri, Some(&token), None).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let items = page["items"].as_array().unwrap();
        assert!(items.len() <= 2);
        for item in items {
            assert!(
                item.get("display_name").is_none(),
                "snake_case leaked: {item}"
            );
            seen.push(item["username"].as_str().unwrap().to_owned());
        }
        match page["nextCursor"].as_str() {
            Some(cursor) => uri = format!("/api/v1/admin/users?limit=2&cursor={cursor}"),
            None => break,
        }
    }
    assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{seen:?}");
    for name in [admin.clone(), member.clone(), format!("page_{tag}_2")] {
        assert!(seen.contains(&name), "{name} missing from {seen:?}");
    }

    let (status, _, body) = h
        .call(
            Method::GET,
            "/api/v1/admin/users?limit=lots",
            Some(&token),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");

    let (status, _, body) = h
        .call(
            Method::PATCH,
            &format!("/api/v1/admin/users/{admin_id}"),
            Some(&token),
            Some(json!({ "displayName": "Admin", "email": null, "status": "suspended" })),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "admin_protected");
    let (status, _, body) = h
        .call(
            Method::PATCH,
            "/api/v1/admin/users/not-a-uuid",
            Some(&token),
            Some(json!({ "displayName": "X", "email": null, "status": "active" })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    let (status, _, body) = h
        .call(
            Method::PATCH,
            &format!("/api/v1/admin/users/{}", Uuid::now_v7()),
            Some(&token),
            Some(json!({ "displayName": "X", "email": null, "status": "active" })),
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Suspension revokes every existing session of the account.
    let (status, _, _) = h
        .call(
            Method::PATCH,
            &format!("/api/v1/admin/users/{member_id}"),
            Some(&token),
            Some(json!({ "displayName": "Member", "email": null, "status": "suspended" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, body) = h
        .call(Method::GET, "/api/v1/auth/me", Some(&member_token), None)
        .await;
    assert_error(status, &body, StatusCode::UNAUTHORIZED, "unauthorized");

    // Audit log: newest first, RFC 3339 timestamps, cursor walks without repeats.
    let mut entries: Vec<Value> = Vec::new();
    let mut uri = "/api/v1/admin/audit?limit=1".to_owned();
    while entries.len() < 4 {
        let (status, _, page) = h.call(Method::GET, &uri, Some(&token), None).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        entries.extend(page["items"].as_array().unwrap().iter().cloned());
        let Some(cursor) = page["nextCursor"].as_str() else {
            break;
        };
        uri = format!("/api/v1/admin/audit?limit=1&cursor={cursor}");
    }
    let mine: Vec<_> = entries
        .iter()
        .filter(|entry| entry["actorId"] == admin_id.to_string())
        .collect();
    assert_eq!(mine.len(), 4, "{entries:?}");
    assert_eq!(mine[0]["action"], "account.status.suspended");
    assert_eq!(mine[3]["action"], "account.create");
    let times: Vec<_> = mine
        .iter()
        .map(|entry| OffsetDateTime::parse(entry["createdAt"].as_str().unwrap(), &Rfc3339).unwrap())
        .collect();
    assert!(times.windows(2).all(|pair| pair[0] >= pair[1]));

    let (status, _, body) = h
        .call(
            Method::GET,
            "/api/v1/admin/audit?cursor=nonsense",
            Some(&token),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn own_session_management() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 4]).await;
    let (_, member) = h.account("http_member", false).await;
    let (_, other) = h.account("http_other", false).await;
    let a = h.login(&member).await;
    let b = h.login_as(&member, PASSWORD, Some("DeviceB/1.0")).await;
    let other_token = h.login(&other).await;

    let (status, _, body) = h
        .call(Method::GET, "/api/v1/auth/sessions", None, None)
        .await;
    assert_error(status, &body, StatusCode::UNAUTHORIZED, "unauthorized");

    let (status, _, page) = h
        .call(Method::GET, "/api/v1/auth/sessions", Some(&a), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{page}");
    assert_eq!(page["nextCursor"], Value::Null);
    assert_eq!(items.iter().filter(|s| s["current"] == true).count(), 1);
    let device_b = items.iter().find(|s| s["current"] == false).unwrap();
    assert_eq!(device_b["userAgent"], "DeviceB/1.0");
    for field in ["createdAt", "lastUsedAt", "expiresAt"] {
        OffsetDateTime::parse(device_b[field].as_str().unwrap(), &Rfc3339).unwrap();
    }
    let device_b = device_b["id"].as_str().unwrap().to_owned();

    // Another account's session id behaves exactly like a missing one.
    let (_, _, theirs) = h
        .call(
            Method::GET,
            "/api/v1/auth/sessions",
            Some(&other_token),
            None,
        )
        .await;
    let their_id = theirs["items"][0]["id"].as_str().unwrap().to_owned();
    for id in [their_id, Uuid::now_v7().to_string()] {
        let (status, _, body) = h
            .call(
                Method::DELETE,
                &format!("/api/v1/auth/sessions/{id}"),
                Some(&a),
                None,
            )
            .await;
        assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    }
    assert_eq!(h.me_status(&other_token).await, StatusCode::OK);

    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("/api/v1/auth/sessions/{device_b}"),
            Some(&a),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(h.me_status(&b).await, StatusCode::UNAUTHORIZED);
    assert_eq!(h.me_status(&a).await, StatusCode::OK);

    let c = h.login(&member).await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/auth/sessions/revoke-others",
            Some(&a),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(h.me_status(&c).await, StatusCode::UNAUTHORIZED);
    assert_eq!(h.me_status(&a).await, StatusCode::OK);
    assert_eq!(h.me_status(&other_token).await, StatusCode::OK);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn password_change() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 5]).await;
    let (_, member) = h.account("http_member", false).await;
    let current = h.login(&member).await;
    let elsewhere = h.login(&member).await;
    let new_password = "a different integration passphrase";
    let change = |current_password: &str, new: &str| json!({ "currentPassword": current_password, "newPassword": new });

    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/auth/password",
            None,
            Some(change(PASSWORD, new_password)),
        )
        .await;
    assert_error(status, &body, StatusCode::UNAUTHORIZED, "unauthorized");

    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/auth/password",
            Some(&current),
            Some(change(PASSWORD, "short")),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["newPassword"].is_string(), "{body}");

    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/auth/password",
            Some(&current),
            Some(change("not the current passphrase", new_password)),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["currentPassword"].is_string(), "{body}");
    assert_eq!(
        h.me_status(&current).await,
        StatusCode::OK,
        "a wrong guess must not sign out"
    );

    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/auth/password",
            Some(&current),
            Some(change(PASSWORD, new_password)),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(h.me_status(&current).await, StatusCode::OK);
    assert_eq!(h.me_status(&elsewhere).await, StatusCode::UNAUTHORIZED);

    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/auth/login",
            None,
            Some(json!({ "username": member, "password": PASSWORD })),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
    );
    h.login_as(&member, new_password, None).await;

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn admin_password_reset() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 6]).await;
    let (admin_id, admin) = h.account("http_admin", true).await;
    let (other_admin_id, _) = h.account("http_admin2", true).await;
    let (member_id, member) = h.account("http_member", false).await;
    let token = h.login(&admin).await;
    let member_token = h.login(&member).await;
    let reset = |id: Uuid| format!("/api/v1/admin/users/{id}/password");
    let new_password = json!({ "password": "an administrator-set passphrase" });

    let (status, _, body) = h
        .call(
            Method::POST,
            &reset(admin_id),
            Some(&member_token),
            Some(new_password.clone()),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    let (status, _, body) = h
        .call(
            Method::POST,
            &reset(member_id),
            Some(&token),
            Some(json!({ "password": "short" })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["password"].is_string(), "{body}");

    for id in [other_admin_id, admin_id] {
        let (status, _, body) = h
            .call(
                Method::POST,
                &reset(id),
                Some(&token),
                Some(new_password.clone()),
            )
            .await;
        assert_error(status, &body, StatusCode::FORBIDDEN, "admin_protected");
    }
    let (status, _, body) = h
        .call(
            Method::POST,
            &reset(Uuid::now_v7()),
            Some(&token),
            Some(new_password.clone()),
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    let (status, _, body) = h
        .call(
            Method::POST,
            &reset(member_id),
            Some(&token),
            Some(new_password),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(h.me_status(&member_token).await, StatusCode::UNAUTHORIZED);
    h.login_as(&member, "an administrator-set passphrase", None)
        .await;

    let (_, _, audit) = h
        .call(
            Method::GET,
            "/api/v1/admin/audit?limit=1",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(audit["items"][0]["action"], "account.password.reset");
    assert_eq!(audit["items"][0]["targetId"], member_id.to_string());

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn client_address_behind_trusted_proxy() {
    let _serial = serial().await;
    // Without trusted proxies a forged header is ignored.
    let mut direct = Harness::new([127, 0, 1, 7]).await;
    let (_, member) = direct.account("http_member", false).await;
    let (status, body) = direct
        .try_login(&member, PASSWORD, Some("203.0.113.50"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token = body["accessToken"].as_str().unwrap().to_owned();
    let (_, _, page) = direct
        .call(Method::GET, "/api/v1/auth/sessions", Some(&token), None)
        .await;
    assert_eq!(page["items"][0]["ipAddress"], "127.0.1.7", "{page}");
    direct.cleanup().await;

    // Behind a trusted proxy the right-most untrusted hop is the client.
    let mut proxied = Harness::behind([127, 0, 1, 8], "127.0.0.0/8").await;
    let (_, member) = proxied.account("http_member", false).await;
    let (status, body) = proxied
        .try_login(
            &member,
            PASSWORD,
            Some("198.51.100.1, 203.0.113.50, 127.0.0.5"),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token = body["accessToken"].as_str().unwrap().to_owned();
    let (_, _, page) = proxied
        .call(Method::GET, "/api/v1/auth/sessions", Some(&token), None)
        .await;
    assert_eq!(page["items"][0]["ipAddress"], "203.0.113.50", "{page}");
    proxied.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn address_tags_for_admins() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 1, 116], "127.0.0.0/8").await;
    // A network no other test uses, so tags here meet only these accounts.
    let seed = Uuid::now_v7().as_bytes()[15];
    let net = format!("10.116.{seed}");
    let shared = format!("{net}.5");
    let (admin_id, admin) = h.account("http_admin", true).await;
    let (alice_id, alice) = h.account("http_alice", false).await;
    let (bob_id, bob) = h.account("http_bob", false).await;
    let (carol_id, carol) = h.account("http_carol", false).await;
    let mut tokens = Vec::new();
    for (name, address) in [
        (&alice, shared.as_str()),
        (&bob, shared.as_str()),
        (&carol, &format!("{net}.9")),
        (&admin, shared.as_str()),
    ] {
        let (status, body) = h.try_login(name, PASSWORD, Some(address)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        tokens.push(body["accessToken"].as_str().unwrap().to_owned());
    }
    let [alice_token, bob_token, carol_token, token] = tokens.try_into().unwrap();
    let no_address = |body: &Value| {
        let text = body.to_string();
        assert!(!text.contains(&net), "an address leaked: {text}");
        assert!(!text.contains("ipAddress"), "{text}");
    };
    let usernames = |accounts: &Value| {
        let mut names: Vec<String> = accounts
            .as_array()
            .unwrap()
            .iter()
            .map(|account| account["username"].as_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    };
    let sorted = |mut names: Vec<&String>| {
        names.sort();
        names.into_iter().cloned().collect::<Vec<_>>()
    };

    // Members may not look.
    let sessions = format!("/api/v1/admin/users/{alice_id}/sessions");
    let (status, _, body) = h
        .call(Method::GET, &sessions, Some(&alice_token), None)
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, body) = h
        .call(
            Method::GET,
            &format!("/api/v1/admin/users/{}/sessions", Uuid::now_v7()),
            Some(&token),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // A user's sessions show tags and who else uses them, never addresses.
    let (status, _, body) = h.call(Method::GET, &sessions, Some(&token), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    no_address(&body);
    let tag = body["sessions"][0]["addressTag"]
        .as_str()
        .unwrap()
        .to_owned();
    let network = body["sessions"][0]["networkTag"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(tag.len(), 19, "{tag}");
    assert_ne!(tag, network);
    assert_eq!(body["sessions"][0]["family"], "IPv4");
    assert_eq!(body["addresses"][0]["tag"], tag);
    assert_eq!(body["addresses"][0]["sessions"], 1);
    assert_eq!(
        usernames(&body["addresses"][0]["otherAccounts"]),
        sorted(vec![&admin, &bob])
    );

    // Carol is on the same /24 but another address.
    let (_, _, body) = h
        .call(
            Method::GET,
            &format!("/api/v1/admin/users/{carol_id}/sessions"),
            Some(&token),
            None,
        )
        .await;
    assert_ne!(body["addresses"][0]["tag"], tag, "{body}");
    assert_eq!(body["addresses"][0]["networkTag"], network, "{body}");
    assert_eq!(body["addresses"][0]["otherAccounts"], json!([]), "{body}");

    // Shared addresses list the one Alice, Bob and the admin share.
    let (status, _, body) = h
        .call(Method::GET, "/api/v1/admin/addresses", Some(&token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    no_address(&body);
    let entry = body
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["tag"] == tag)
        .unwrap_or_else(|| panic!("{tag} not listed: {body}"));
    assert_eq!(
        usernames(&entry["accounts"]),
        sorted(vec![&admin, &alice, &bob])
    );
    assert_eq!(entry["activeSessions"], 3);
    assert_eq!(entry["networkTag"], network);

    // Look up by address and by network; dashes and case do not matter.
    let lookup = |tag: &str| format!("/api/v1/admin/addresses/{tag}");
    let (status, _, body) = h
        .call(
            Method::GET,
            &lookup(&tag.replace('-', "").to_uppercase()),
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["kind"], "address");
    assert_eq!(body["tag"], tag);
    assert_eq!(body["activeSessions"], 3);
    assert_eq!(
        usernames(&body["accounts"]),
        sorted(vec![&admin, &alice, &bob])
    );
    let (_, _, body) = h
        .call(Method::GET, &lookup(&network), Some(&token), None)
        .await;
    no_address(&body);
    assert_eq!(body["kind"], "network");
    assert_eq!(
        usernames(&body["accounts"]),
        sorted(vec![&admin, &alice, &bob, &carol])
    );
    let (status, _, body) = h
        .call(Method::GET, &lookup("not-a-tag"), Some(&token), None)
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    let (status, _, body) = h
        .call(
            Method::GET,
            &lookup("0000-0000-0000-0000"),
            Some(&token),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Signing out a network: everyone on it but the caller's own session.
    let revoke = format!("/api/v1/admin/addresses/{network}/sessions/revoke");
    let (status, _, body) = h.call(Method::POST, &revoke, Some(&bob_token), None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, body) = h.call(Method::POST, &revoke, Some(&token), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["revoked"], 3);
    for member in [&alice_token, &bob_token, &carol_token] {
        assert_eq!(h.me_status(member).await, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(h.me_status(&token).await, StatusCode::OK);
    let (_, _, audit) = h
        .call(
            Method::GET,
            "/api/v1/admin/audit?limit=3",
            Some(&token),
            None,
        )
        .await;
    let mut targets: Vec<String> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            assert_eq!(entry["action"], "address.sessions.revoke", "{entry}");
            assert_eq!(entry["actorId"], admin_id.to_string());
            entry["targetId"].as_str().unwrap().to_owned()
        })
        .collect();
    targets.sort();
    let mut expected = vec![
        alice_id.to_string(),
        bob_id.to_string(),
        carol_id.to_string(),
    ];
    expected.sort();
    assert_eq!(targets, expected);

    // Revoked sessions still count as seen on the address until cleanup.
    let (_, _, body) = h.call(Method::GET, &lookup(&tag), Some(&token), None).await;
    assert_eq!(body["activeSessions"], 1);

    // Totals count every account on the network, not only the 100 listed.
    let extra: Vec<Uuid> = sqlx::query_scalar(
        "WITH n AS (SELECT network_tag FROM user_sessions WHERE user_id = $1 LIMIT 1),
              u AS (INSERT INTO users (id, username, display_name)
                    SELECT gen_random_uuid(), 'http_many_' || i || '_' || $2,
                           'http_many_' || i
                    FROM generate_series(1, 101) i
                    RETURNING id),
              s AS (INSERT INTO user_sessions (id, user_id, token_hash, expires_at, network_tag)
                    SELECT gen_random_uuid(), u.id, sha256(u.id::text::bytea),
                           now() + interval '1 day', n.network_tag
                    FROM u, n)
         SELECT id FROM u",
    )
    .bind(carol_id)
    .bind(seed.to_string() + &Uuid::now_v7().simple().to_string()[24..])
    .fetch_all(&h.pool)
    .await
    .unwrap();
    h.users.extend(extra.iter().copied());
    let (_, _, body) = h
        .call(Method::GET, &lookup(&network), Some(&token), None)
        .await;
    assert_eq!(body["activeSessions"], 102, "{body}");
    assert_eq!(body["accountCount"], 105, "{body}");
    assert_eq!(body["accounts"].as_array().unwrap().len(), 100);

    // A session stored as an IPv4-mapped IPv6 address is IPv4.
    let mapped = format!("::ffff:{net}.7");
    sqlx::query(
        "INSERT INTO user_sessions (id, user_id, token_hash, expires_at, ip_address,
                                    address_tag, network_tag)
         SELECT gen_random_uuid(), $1, sha256(gen_random_uuid()::text::bytea),
                now() + interval '1 day', $2::inet, $3, network_tag
         FROM user_sessions WHERE user_id = $1 LIMIT 1",
    )
    .bind(extra[0])
    .bind(&mapped)
    .bind(&Uuid::now_v7().as_bytes()[8..])
    .execute(&h.pool)
    .await
    .unwrap();
    let (_, _, body) = h
        .call(
            Method::GET,
            &format!("/api/v1/admin/users/{}/sessions", extra[0]),
            Some(&token),
            None,
        )
        .await;
    no_address(&body);
    let session = body["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| !session["addressTag"].is_null())
        .unwrap_or_else(|| panic!("{body}"));
    assert_eq!(session["family"], "IPv4", "{body}");
    assert_eq!(body["addresses"][0]["family"], "IPv4", "{body}");
    let (_, _, body) = h
        .call(
            Method::GET,
            &lookup(session["addressTag"].as_str().unwrap()),
            Some(&token),
            None,
        )
        .await;
    assert_eq!(body["family"], "IPv4", "{body}");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn address_bans_for_admins() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 1, 117], "127.0.0.0/8").await;
    // Networks no other test uses, so bans here meet only these accounts.
    let seed = Uuid::now_v7().as_bytes()[15];
    let net = format!("10.117.{seed}");
    let home = format!("{net}.5");
    let admin_address = format!("10.118.{seed}.1");
    let (admin_id, admin) = h.account("http_admin", true).await;
    let (_, alice) = h.account("http_alice", false).await;
    let (_, bob) = h.account("http_bob", false).await;
    let token_of = |body: &Value| body["accessToken"].as_str().unwrap().to_owned();
    let (status, body) = h.try_login(&admin, PASSWORD, Some(&admin_address)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token = token_of(&body);
    let (status, body) = h.try_login(&alice, PASSWORD, Some(&home)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let alice_token = token_of(&body);
    let (status, body) = h.try_login(&bob, PASSWORD, Some(&format!("{net}.9"))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let bob_token = token_of(&body);

    let tags_of = |id: Uuid| {
        let h = &h;
        let token = token.clone();
        async move {
            let (status, _, body) = h
                .call(
                    Method::GET,
                    &format!("/api/v1/admin/users/{id}/sessions"),
                    Some(&token),
                    None,
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let session = &body["sessions"][0];
            (
                session["addressTag"].as_str().unwrap().to_owned(),
                session["networkTag"].as_str().unwrap().to_owned(),
            )
        }
    };
    let alice_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username = $1")
        .bind(&alice)
        .fetch_one(&h.pool)
        .await
        .unwrap();
    let (address, network) = tags_of(alice_id).await;
    let (own_address, own_network) = tags_of(admin_id).await;
    let bans = "/api/v1/admin/address-bans";
    let ban = |tag: &str, hours: Option<i32>| json!({ "tag": tag, "reason": "Spam accounts", "expiresInHours": hours });

    // Members may not ban; bad input is refused field by field.
    let (status, body) = h
        .call_from(
            &home,
            Method::POST,
            bans,
            Some(&bob_token),
            ban(&address, None),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, body) = h.call(Method::GET, bans, Some(&bob_token), None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = h
        .call_from(
            &admin_address,
            Method::POST,
            bans,
            Some(&token),
            json!({ "tag": "not-a-tag", "reason": " ", "expiresInHours": 0 }),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    for field in ["tag", "reason", "expiresInHours"] {
        assert!(body["fields"][field].is_string(), "{field}: {body}");
    }
    let (status, body) = h
        .call_from(
            &admin_address,
            Method::POST,
            bans,
            Some(&token),
            ban("0000-0000-0000-0000", None),
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // An administrator cannot ban the address or network they are using.
    for tag in [&own_address, &own_network] {
        let (status, body) = h
            .call_from(
                &admin_address,
                Method::POST,
                bans,
                Some(&token),
                ban(tag, None),
            )
            .await;
        assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    }

    // An address ban signs out that address and refuses sign-in from it.
    let (status, body) = h
        .call_from(
            &admin_address,
            Method::POST,
            bans,
            Some(&token),
            ban(&address, Some(1)),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(
        !body.to_string().contains(&net),
        "an address leaked: {body}"
    );
    assert_eq!(body["tag"], address);
    assert_eq!(body["scope"], "address");
    assert_eq!(body["family"], "IPv4");
    assert_eq!(body["revoked"], 1);
    assert_eq!(body["active"], true);
    assert_eq!(body["hits"], 0);
    assert_eq!(body["createdBy"]["id"], admin_id.to_string());
    assert!(body["expiresAt"].is_string(), "{body}");
    let address_ban = body["id"].as_str().unwrap().to_owned();
    assert_eq!(h.me_status(&alice_token).await, StatusCode::UNAUTHORIZED);
    assert_eq!(h.me_status(&bob_token).await, StatusCode::OK);
    let (status, body) = h
        .call_from(
            &admin_address,
            Method::POST,
            bans,
            Some(&token),
            ban(&address, None),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    for name in [&alice, &bob] {
        let (status, body) = h.try_login(name, PASSWORD, Some(&home)).await;
        assert_error(status, &body, StatusCode::FORBIDDEN, "address_banned");
    }
    let (status, body) = h.try_login(&bob, PASSWORD, Some(&format!("{net}.9"))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    h.set_policy(&token, "open").await;
    let newcomer = unique("banned");
    let (status, body) = h.register(&home, signup(&newcomer, None)).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "address_banned");
    let created: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE username = $1)")
            .bind(&newcomer)
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert!(!created);

    // Each refusal is counted on the ban; counting runs on its own.
    let mut hits = Value::Null;
    for _ in 0..50 {
        let (status, _, body) = h.call(Method::GET, bans, Some(&token), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let listed = body
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == address_ban.as_str())
            .unwrap()
            .clone();
        hits = listed["hits"].clone();
        if hits == 3 {
            assert!(listed["lastHitAt"].is_string(), "{listed}");
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(hits, 3);

    // A network ban covers every address in the /24.
    let (status, body) = h
        .call_from(
            &admin_address,
            Method::POST,
            bans,
            Some(&token),
            ban(&network, None),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["scope"], "network");
    assert_eq!(body["revoked"], 2, "both of bob's sessions: {body}");
    assert!(body["expiresAt"].is_null(), "{body}");
    let network_ban = body["id"].as_str().unwrap().to_owned();
    let (status, body) = h
        .try_login(&bob, PASSWORD, Some(&format!("{net}.77")))
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "address_banned");

    // Lifting: once, by whom, and idempotent.
    let lift = |id: &str| format!("/api/v1/admin/address-bans/{id}/lift");
    let (status, _, body) = h
        .call(Method::POST, &lift(&address_ban), Some(&token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], false);
    assert_eq!(body["liftedBy"]["id"], admin_id.to_string());
    let lifted_at = body["liftedAt"].clone();
    assert!(lifted_at.is_string(), "{body}");
    let (status, _, body) = h
        .call(Method::POST, &lift(&address_ban), Some(&token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["liftedAt"], lifted_at);
    let (status, _, body) = h
        .call(
            Method::POST,
            &lift(&Uuid::now_v7().to_string()),
            Some(&token),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // The network ban still covers the lifted address, until it expires.
    let (status, body) = h.try_login(&alice, PASSWORD, Some(&home)).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "address_banned");
    // A refused sign-in does not spend its second factor.
    let (_, carol) = h.account("http_carol", false).await;
    let (status, body) = h
        .try_login(&carol, PASSWORD, Some(&format!("10.119.{seed}.1")))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, recovery) = enrol(&h, &token_of(&body)).await;
    let (status, body) = h
        .login_2fa(&carol, PASSWORD, Some(&recovery[0]), &home)
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "address_banned");
    sqlx::query("UPDATE address_bans SET expires_at = now() - interval '1 second' WHERE id = $1")
        .bind(network_ban.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, body) = h.try_login(&alice, PASSWORD, Some(&home)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .login_2fa(&carol, PASSWORD, Some(&recovery[0]), &home)
        .await;
    assert_eq!(status, StatusCode::OK, "the code is still unused: {body}");
    let (status, _, body) = h.call(Method::GET, bans, Some(&token), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        !body.to_string().contains(&net),
        "an address leaked: {body}"
    );
    let mine: Vec<&Value> = body
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["id"] == address_ban.as_str() || entry["id"] == network_ban.as_str())
        .collect();
    assert_eq!(mine.len(), 2);
    assert!(mine.iter().all(|entry| entry["active"] == false), "{body}");

    let actions: Vec<(String, i64)> = sqlx::query_as(
        "SELECT action, count(*) FROM admin_audit
         WHERE actor_id = $1 AND action IN ('address.ban', 'address.unban')
         GROUP BY action ORDER BY action",
    )
    .bind(admin_id)
    .fetch_all(&h.pool)
    .await
    .unwrap();
    assert_eq!(
        actions,
        [
            ("address.ban".to_owned(), 2),
            ("address.unban".to_owned(), 1)
        ]
    );
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn credential_rate_limits() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 1, 9], "127.0.0.0/8").await;

    // Per client: ten attempts a minute, counted per address behind the proxy.
    let client_a = Some("203.0.113.10");
    for attempt in 0..10 {
        let (status, body) = h
            .try_login(
                &format!("nobody_{attempt}"),
                "wrong passphrase here",
                client_a,
            )
            .await;
        assert_error(
            status,
            &body,
            StatusCode::UNAUTHORIZED,
            "invalid_credentials",
        );
    }
    let (status, body) = h
        .try_login("nobody_x", "wrong passphrase here", client_a)
        .await;
    assert_error(status, &body, StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    let (status, body) = h
        .try_login("nobody_x", "wrong passphrase here", Some("203.0.113.11"))
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
    );

    // Per account: twenty failures from anywhere block further attempts,
    // even with the right password, until the window ends.
    let (_, member) = h.account("http_target", false).await;
    for attempt in 0..20 {
        let client = format!("198.51.100.{}", attempt / 5);
        let (status, body) = h
            .try_login(&member, "wrong passphrase here", Some(&client))
            .await;
        assert_error(
            status,
            &body,
            StatusCode::UNAUTHORIZED,
            "invalid_credentials",
        );
    }
    let (status, body) = h.try_login(&member, PASSWORD, Some("198.51.100.200")).await;
    assert_error(status, &body, StatusCode::TOO_MANY_REQUESTS, "rate_limited");

    // Other accounts are unaffected.
    let (_, bystander) = h.account("http_bystander", false).await;
    let (status, body) = h
        .try_login(&bystander, PASSWORD, Some("198.51.100.201"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    h.cleanup().await;
}

fn signup(username: &str, invite: Option<&str>) -> Value {
    json!({
        "username": username,
        "displayName": "New Member",
        "email": null,
        "password": PASSWORD,
        "inviteCode": invite,
        "message": "I play on Tuesdays",
    })
}

fn unique(prefix: &str) -> String {
    format!("{prefix}_{}", &Uuid::now_v7().simple().to_string()[20..])
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn registration_policies_and_invites() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 1, 10], "127.0.0.0/8").await;
    let (_, admin) = h.account("http_admin", true).await;
    let (_, member) = h.account("http_member", false).await;
    let token = h.login(&admin).await;
    let member_token = h.login(&member).await;
    let mut client = 0;
    let mut next_client = || {
        client += 1;
        format!("198.51.100.{client}")
    };

    // Invite only is the default; there is no closed policy any more.
    let (_, _, caps) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert_eq!(caps["registration"], "invite");
    assert!(
        caps["features"]
            .as_array()
            .unwrap()
            .contains(&json!("auth.register"))
    );
    let (status, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/admin/registration",
            Some(&token),
            Some(json!({ "policy": "closed" })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");

    // Only administrators manage the policy and invites.
    let (status, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/admin/registration",
            Some(&member_token),
            Some(json!({ "policy": "open" })),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/admin/invites",
            Some(&member_token),
            Some(json!({})),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/admin/registration",
            Some(&token),
            Some(json!({ "policy": "maybe" })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");

    // Invite only.
    h.set_policy(&token, "invite").await;
    let (status, body) = h
        .register(&next_client(), signup(&unique("reg"), None))
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["inviteCode"].is_string(), "{body}");
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/admin/invites",
            Some(&token),
            Some(json!({ "maxUses": 0, "expiresInHours": 0 })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["maxUses"].is_string() && body["fields"]["expiresInHours"].is_string());
    let (status, _, invite) = h
        .call(
            Method::POST,
            "/api/v1/admin/invites",
            Some(&token),
            Some(json!({ "note": "for Kestrel" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{invite}");
    assert_eq!(invite["maxUses"], 1);
    assert_eq!(invite["usable"], true);
    let code = invite["code"].as_str().unwrap().to_owned();
    assert_eq!(code.len(), 32);

    let (status, body) = h
        .register(
            &next_client(),
            signup(&unique("reg"), Some(&"0".repeat(32))),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["inviteCode"].is_string(), "{body}");
    let invited = unique("reg");
    let (status, body) = h
        .register(&next_client(), signup(&invited, Some(&code)))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "active");
    h.login(&invited).await;
    let (status, body) = h
        .register(&next_client(), signup(&unique("reg"), Some(&code)))
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");

    // A failed registration does not use up an invite.
    let (_, _, invite) = h
        .call(
            Method::POST,
            "/api/v1/admin/invites",
            Some(&token),
            Some(json!({ "maxUses": 2 })),
        )
        .await;
    let code = invite["code"].as_str().unwrap().to_owned();
    let (status, body) = h
        .register(&next_client(), signup(&invited, Some(&code)))
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (_, _, page) = h
        .call(Method::GET, "/api/v1/admin/invites", Some(&token), None)
        .await;
    let listed = page["items"].as_array().unwrap();
    assert_eq!(listed[0]["id"], invite["id"]);
    assert_eq!(listed[0]["uses"], 0, "{page}");
    assert!(listed[0].get("code").is_none(), "codes are never listed");
    assert_eq!(listed[1]["usable"], false, "first invite is used up");

    // Revoked invites stop working.
    let invite_id = invite["id"].as_str().unwrap();
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("/api/v1/admin/invites/{invite_id}"),
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = h
        .register(&next_client(), signup(&unique("reg"), Some(&code)))
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, _, body) = h
        .call(
            Method::DELETE,
            &format!("/api/v1/admin/invites/{}", Uuid::now_v7()),
            Some(&token),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Application: pending until an administrator approves.
    h.set_policy(&token, "application").await;
    let applicant = unique("reg");
    let (status, body) = h.register(&next_client(), signup(&applicant, None)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "pending");
    let applicant_id = body["id"].as_str().unwrap().to_owned();
    let (status, body) = h.try_login(&applicant, PASSWORD, None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "account_pending");
    let (status, body) = h.try_login(&applicant, "the wrong passphrase", None).await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
    );
    let (_, _, pending) = h
        .call(
            Method::GET,
            "/api/v1/admin/users?status=pending&limit=100",
            Some(&token),
            None,
        )
        .await;
    let entry = pending["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|account| account["id"] == applicant_id.as_str())
        .unwrap_or_else(|| panic!("applicant missing: {pending}"));
    assert_eq!(entry["applicationMessage"], "I play on Tuesdays");
    let (status, _, body) = h
        .call(
            Method::GET,
            "/api/v1/admin/users?status=weird",
            Some(&token),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    // Editing cannot approve: only Approve admits to the community.
    let (status, _, body) = h
        .call(
            Method::PATCH,
            &format!("/api/v1/admin/users/{applicant_id}"),
            Some(&token),
            Some(json!({ "displayName": "Approved", "email": null, "status": "active" })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert_eq!(body["fields"]["status"], "Use Approve or Deny", "{body}");
    let (status, _, body) = h
        .call(
            Method::PATCH,
            &format!("/api/v1/admin/users/{applicant_id}"),
            Some(&token),
            Some(json!({ "displayName": "Approved", "email": null, "status": "pending" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/users/{applicant_id}/approve"),
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    h.login(&applicant).await;
    let (status, _, body) = h
        .call(
            Method::PATCH,
            &format!("/api/v1/admin/users/{applicant_id}"),
            Some(&token),
            Some(json!({ "displayName": "Approved", "email": null, "status": "pending" })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["status"].is_string(), "{body}");

    // Open: anyone may register; the usual validation applies.
    h.set_policy(&token, "open").await;
    let (status, body) = h
        .register(&next_client(), signup(&unique("reg"), None))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "active");
    let (status, body) = h
        .register(
            &next_client(),
            json!({ "username": "X", "displayName": "", "email": "bad", "password": "short" }),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    for field in ["username", "displayName", "email", "password"] {
        assert!(body["fields"][field].is_string(), "missing {field}: {body}");
    }

    // Five registrations per client per hour.
    let flood = next_client();
    for _ in 0..5 {
        let (status, body) = h.register(&flood, signup(&unique("reg"), None)).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    let (status, body) = h.register(&flood, signup(&unique("reg"), None)).await;
    assert_error(status, &body, StatusCode::TOO_MANY_REQUESTS, "rate_limited");

    let (_, _, audit) = h
        .call(
            Method::GET,
            "/api/v1/admin/audit?limit=100",
            Some(&token),
            None,
        )
        .await;
    let actions: Vec<_> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    for action in [
        "instance.registration.open",
        "invite.create",
        "invite.revoke",
    ] {
        assert!(
            actions.contains(&action),
            "{action} missing from {actions:?}"
        );
    }

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn single_use_invite_is_used_once_under_concurrency() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 1, 11], "127.0.0.0/8").await;
    let (_, admin) = h.account("http_admin", true).await;
    let token = h.login(&admin).await;
    h.set_policy(&token, "invite").await;
    let (_, _, invite) = h
        .call(
            Method::POST,
            "/api/v1/admin/invites",
            Some(&token),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let code = invite["code"].as_str().unwrap().to_owned();

    let request = |client: &str| {
        Request::post("/api/v1/auth/register")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-forwarded-for", client)
            .body(Body::from(signup(&unique("race"), Some(&code)).to_string()))
            .unwrap()
    };
    let (a, b) = tokio::join!(
        h.app.clone().oneshot(request("192.0.2.31")),
        h.app.clone().oneshot(request("192.0.2.32")),
    );
    let statuses = [a.unwrap().status(), b.unwrap().status()];
    assert_eq!(
        statuses
            .iter()
            .filter(|s| **s == StatusCode::CREATED)
            .count(),
        1,
        "{statuses:?}"
    );
    assert!(statuses.contains(&StatusCode::BAD_REQUEST), "{statuses:?}");
    let uses: i32 = sqlx::query_scalar("SELECT uses FROM instance_invites WHERE id = $1::uuid")
        .bind(invite["id"].as_str().unwrap())
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(uses, 1);

    h.cleanup().await;
}

/// The TOTP code for `secret` (base32) at `steps` 30-second steps from now.
fn totp_code(secret: &str, steps: i64) -> String {
    let secret = totp_rs::Secret::try_from_base32(secret).unwrap();
    let totp = totp_rs::Builder::new().with_secret(secret).build().unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    totp.generate((now + steps * 30) as u64).to_string()
}

/// Enrols `token`'s account in TOTP; returns (secret, recovery codes).
async fn enrol(h: &Harness, token: &str) -> (String, Vec<String>) {
    let (status, _, setup) = h
        .call(
            Method::POST,
            "/api/v1/auth/2fa/totp/setup",
            Some(token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{setup}");
    let secret = setup["secret"].as_str().unwrap().to_owned();
    let (status, _, enabled) = h
        .call(
            Method::POST,
            "/api/v1/auth/2fa/totp/enable",
            Some(token),
            Some(json!({ "currentPassword": PASSWORD, "code": totp_code(&secret, 0) })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{enabled}");
    let codes = enabled["recoveryCodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|code| code.as_str().unwrap().to_owned())
        .collect();
    (secret, codes)
}

/// A malformed code is refused without waiting for the account, which
/// another request may hold.
#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn a_malformed_second_factor_does_not_wait_for_the_account() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 2, 205]).await;
    let (id, member) = h.account("malformed", false).await;
    let token = h.login(&member).await;
    enrol(&h, &token).await;
    let mut other = h.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM users WHERE id = $1 FOR UPDATE")
        .bind(id)
        .execute(&mut *other)
        .await
        .unwrap();
    let body = json!({ "username": member, "password": PASSWORD, "twoFactorCode": "not a code" });
    let login = h.send(
        Request::post("/api/v1/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    );
    let answered = tokio::time::timeout(std::time::Duration::from_secs(5), login).await;
    other.rollback().await.unwrap();
    let (status, _, body) = answered.expect("waited for the account lock");
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_second_factor",
    );
    h.cleanup().await;
}

/// Every sign-in locks the account before its TOTP row. Here another
/// transaction holds the account and then wants the TOTP row, as key and
/// Steam sign-in do: a password sign-in that took the TOTP row first would
/// deadlock with it.
#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn password_sign_in_locks_the_account_before_its_second_factor() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 2, 201]).await;
    let (id, member) = h.account("lock_order", false).await;
    let token = h.login(&member).await;
    let (secret, _) = enrol(&h, &token).await;
    sqlx::query("UPDATE user_totp SET last_used_step = NULL WHERE user_id = $1")
        .bind(id)
        .execute(&h.pool)
        .await
        .unwrap();
    let mut other = h.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM users WHERE id = $1 FOR UPDATE")
        .bind(id)
        .execute(&mut *other)
        .await
        .unwrap();
    let body =
        json!({ "username": member, "password": PASSWORD, "twoFactorCode": totp_code(&secret, 0) });
    let login = h.send(
        Request::post("/api/v1/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    );
    let other_path = async {
        // Wait until the sign-in is blocked on a lock.
        for _ in 0..600 {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .fetch_one(&h.pool)
            .await
            .unwrap();
            if waiting > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let taken = sqlx::query("SELECT 1 FROM user_totp WHERE user_id = $1 FOR UPDATE")
            .bind(id)
            .execute(&mut *other)
            .await
            .map(|_| ());
        let _ = other.commit().await;
        taken
    };
    let ((status, _, body), taken) = tokio::join!(login, other_path);
    assert!(taken.is_ok(), "deadlock: {taken:?}");
    assert_eq!(status, StatusCode::OK, "{body}");
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn two_factor_lifecycle() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 1, 12], "127.0.0.0/8").await;
    let (_, member) = h.account("http_member", false).await;
    let current = h.login(&member).await;
    let other = h.login(&member).await;
    let confirm = |code: &str| json!({ "currentPassword": PASSWORD, "code": code });

    let (_, _, status) = h
        .call(Method::GET, "/api/v1/auth/2fa", Some(&current), None)
        .await;
    assert_eq!(
        status,
        json!({ "totpEnabled": false, "recoveryCodesRemaining": 0 })
    );
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/auth/2fa/disable",
            Some(&current),
            Some(confirm("123456")),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    let (status, _, setup) = h
        .call(
            Method::POST,
            "/api/v1/auth/2fa/totp/setup",
            Some(&current),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{setup}");
    let secret = setup["secret"].as_str().unwrap().to_owned();
    let uri = setup["otpauthUri"].as_str().unwrap();
    assert!(
        uri.starts_with("otpauth://totp/")
            && uri.contains(&member)
            && uri.contains("issuer=Muster"),
        "{uri}"
    );

    // Enabling needs the password and a correct code from the new secret.
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/auth/2fa/totp/enable",
            Some(&current),
            Some(json!({ "currentPassword": "not the passphrase", "code": totp_code(&secret, 0) })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["currentPassword"].is_string(), "{body}");
    let unrelated = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/auth/2fa/totp/enable",
            Some(&current),
            Some(confirm(&totp_code(unrelated, 0))),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["code"].is_string(), "{body}");

    let enable_code = totp_code(&secret, 0);
    let (status, _, enabled) = h
        .call(
            Method::POST,
            "/api/v1/auth/2fa/totp/enable",
            Some(&current),
            Some(confirm(&enable_code)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{enabled}");
    let codes: Vec<String> = enabled["recoveryCodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|code| code.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(codes.len(), 10);
    assert!(
        codes
            .iter()
            .all(|code| code.len() == 23 && code.matches('-').count() == 3)
    );
    assert_eq!(
        h.me_status(&other).await,
        StatusCode::UNAUTHORIZED,
        "other sessions signed out"
    );
    assert_eq!(h.me_status(&current).await, StatusCode::OK);
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/auth/2fa/totp/setup",
            Some(&current),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // Sign-in now needs a second factor, but only after the right password.
    let (status, body) = h.login_2fa(&member, PASSWORD, None, "203.0.113.1").await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "second_factor_required",
    );
    let (status, body) = h
        .login_2fa(&member, "not the passphrase", None, "203.0.113.2")
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
    );
    let (status, body) = h
        .login_2fa(&member, PASSWORD, Some(&enable_code), "203.0.113.3")
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_second_factor",
    );
    let next_code = totp_code(&secret, 1);
    let (status, body) = h
        .login_2fa(&member, PASSWORD, Some(&next_code), "203.0.113.4")
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .login_2fa(&member, PASSWORD, Some(&next_code), "203.0.113.5")
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_second_factor",
    );

    // Recovery codes work once, however they are typed.
    let typed = codes[0].replace('-', " ").to_uppercase();
    let (status, body) = h
        .login_2fa(&member, PASSWORD, Some(&typed), "203.0.113.6")
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .login_2fa(&member, PASSWORD, Some(&codes[0]), "203.0.113.7")
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_second_factor",
    );

    // Regenerating replaces every unused code.
    let (status, _, fresh) = h
        .call(
            Method::POST,
            "/api/v1/auth/2fa/recovery-codes",
            Some(&current),
            Some(confirm(&codes[1])),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{fresh}");
    let (status, body) = h
        .login_2fa(&member, PASSWORD, Some(&codes[2]), "203.0.113.8")
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_second_factor",
    );
    let (_, _, status_body) = h
        .call(Method::GET, "/api/v1/auth/2fa", Some(&current), None)
        .await;
    assert_eq!(
        status_body,
        json!({ "totpEnabled": true, "recoveryCodesRemaining": 10 })
    );

    let fresh_code = fresh["recoveryCodes"][0].as_str().unwrap();
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/auth/2fa/disable",
            Some(&current),
            Some(confirm(fresh_code)),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = h.login_2fa(&member, PASSWORD, None, "203.0.113.9").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, _, status_body) = h
        .call(Method::GET, "/api/v1/auth/2fa", Some(&current), None)
        .await;
    assert_eq!(
        status_body,
        json!({ "totpEnabled": false, "recoveryCodesRemaining": 0 })
    );

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn admin_two_factor_reset() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 1, 13], "127.0.0.0/8").await;
    let (admin_id, admin) = h.account("http_admin", true).await;
    let (member_id, member) = h.account("http_member", false).await;
    let token = h.login(&admin).await;
    let member_token = h.login(&member).await;
    enrol(&h, &member_token).await;
    enrol(&h, &token).await;
    let reset = |id: Uuid| format!("/api/v1/admin/users/{id}/2fa/reset");

    let (_, _, page) = h
        .call(
            Method::GET,
            "/api/v1/admin/users?limit=100",
            Some(&token),
            None,
        )
        .await;
    let listed = |page: &Value, id: Uuid| {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id.to_string())
            .unwrap()["twoFactorEnabled"]
            .clone()
    };
    assert_eq!(listed(&page, member_id), true);

    let (status, _, body) = h
        .call(Method::POST, &reset(admin_id), Some(&member_token), None)
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, body) = h
        .call(Method::POST, &reset(admin_id), Some(&token), None)
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "admin_protected");
    let (status, _, body) = h
        .call(Method::POST, &reset(Uuid::now_v7()), Some(&token), None)
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    let (status, _, _) = h
        .call(Method::POST, &reset(member_id), Some(&token), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(h.me_status(&member_token).await, StatusCode::UNAUTHORIZED);
    let (status, body) = h.login_2fa(&member, PASSWORD, None, "203.0.113.20").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h.login_2fa(&admin, PASSWORD, None, "203.0.113.21").await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "second_factor_required",
    );

    let (_, _, page) = h
        .call(
            Method::GET,
            "/api/v1/admin/users?limit=100",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(listed(&page, member_id), false);
    let (_, _, audit) = h
        .call(
            Method::GET,
            "/api/v1/admin/audit?limit=1",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(audit["items"][0]["action"], "account.2fa.reset");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn instance_settings_and_public_manifest() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 14]).await;
    let (_, admin) = h.account("http_admin", true).await;
    let (_, member) = h.account("http_member", false).await;
    let token = h.login(&admin).await;
    let member_token = h.login(&member).await;

    let (_, _, caps) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert_eq!(
        caps["instance"],
        json!({ "name": "Muster", "description": "", "accentColor": null })
    );
    let (status, _, body) = h.call(Method::GET, "/.well-known/muster", None, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    let (status, _, body) = h
        .call(Method::GET, "/api/v1/admin/instance", None, None)
        .await;
    assert_error(status, &body, StatusCode::UNAUTHORIZED, "unauthorized");
    let (status, _, body) = h
        .call(
            Method::GET,
            "/api/v1/admin/instance",
            Some(&member_token),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, defaults) = h
        .call(Method::GET, "/api/v1/admin/instance", Some(&token), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(defaults["publicListing"], false);
    assert_eq!(defaults["language"], "en");

    let settings = |overrides: Value| {
        let mut base = json!({
            "name": "  Heresy Gaming  ",
            "description": "Tactical milsim, EU evenings",
            "accentColor": "#3A7BD5",
            "language": "en-GB",
            "tags": ["MilSim", "arma3"],
            "publicListing": true,
            "showMemberCount": false,
        });
        for (key, value) in overrides.as_object().unwrap() {
            base[key] = value.clone();
        }
        base
    };
    let (status, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/admin/instance",
            Some(&member_token),
            Some(settings(json!({}))),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/admin/instance",
            Some(&token),
            Some(settings(json!({
                "name": " ",
                "accentColor": "blue",
                "language": "English",
                "tags": ["a", "a"],
            }))),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    for field in ["name", "accentColor", "language", "tags"] {
        assert!(body["fields"][field].is_string(), "missing {field}: {body}");
    }
    let (status, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/admin/instance",
            Some(&token),
            Some(json!({ "name": "x" })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");

    let (status, _, saved) = h
        .call(
            Method::PUT,
            "/api/v1/admin/instance",
            Some(&token),
            Some(settings(json!({}))),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["name"], "Heresy Gaming");
    assert_eq!(saved["accentColor"], "#3a7bd5");
    assert_eq!(saved["tags"], json!(["milsim", "arma3"]));

    let (_, _, caps) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert_eq!(caps["instance"]["name"], "Heresy Gaming");
    assert_eq!(caps["instance"]["accentColor"], "#3a7bd5");

    // The manifest publishes only what the administrator chose to make public.
    let (status, headers, manifest) = h.call(Method::GET, "/.well-known/muster", None, None).await;
    assert_eq!(status, StatusCode::OK, "{manifest}");
    assert_eq!(headers[header::CACHE_CONTROL], "public, max-age=300");
    let mut keys: Vec<_> = manifest.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "capabilities",
            "communities",
            "description",
            "instanceId",
            "language",
            "name",
            "registration",
            "software",
            "tags",
            "version"
        ]
    );
    assert_eq!(manifest["registration"], "invite");
    assert_eq!(manifest["instanceId"], h.instance_id.to_string());

    // Recruiting communities are published with their games and size;
    // closed ones are not.
    let unit = community(&h, &member_token, "Manifest Unit").await;
    let published = |manifest: &Value| {
        manifest["communities"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == unit.as_str())
            .cloned()
    };
    assert_eq!(published(&manifest), None, "closed by default");
    for game in ["Squad", "Arma 3"] {
        let (status, _, body) = h
            .call(
                Method::POST,
                &format!("/api/v1/communities/{unit}/groups"),
                Some(&member_token),
                Some(json!({ "name": game, "game": game })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("/api/v1/communities/{unit}/recruitment"),
            Some(&member_token),
            Some(json!({ "recruitment": "open", "applicationQuestions": [] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, _, manifest) = h.call(Method::GET, "/.well-known/muster", None, None).await;
    let entry = published(&manifest).expect("recruiting community published");
    let mut keys: Vec<_> = entry.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "createdAt",
            "description",
            "games",
            "id",
            "memberCount",
            "name",
            "recruitment",
            "tag"
        ],
        "no owner, roles or questions"
    );
    assert_eq!(entry["recruitment"], "open");
    assert_eq!(
        entry["memberCount"],
        Value::Null,
        "member counts follow showMemberCount"
    );
    assert_eq!(entry["games"], json!(["Arma 3", "Squad"]));

    h.call(
        Method::PUT,
        "/api/v1/admin/instance",
        Some(&token),
        Some(settings(json!({ "showMemberCount": true }))),
    )
    .await;
    let (_, _, manifest) = h.call(Method::GET, "/.well-known/muster", None, None).await;
    assert!(manifest["memberCount"].as_i64().unwrap() >= 2, "{manifest}");
    let entry = published(&manifest).expect("still published");
    assert_eq!(entry["memberCount"], 1);
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/communities/{unit}/suspend"),
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, manifest) = h.call(Method::GET, "/.well-known/muster", None, None).await;
    assert_eq!(
        published(&manifest),
        None,
        "suspended communities are hidden"
    );

    h.call(
        Method::PUT,
        "/api/v1/admin/instance",
        Some(&token),
        Some(settings(json!({ "publicListing": false }))),
    )
    .await;
    let (status, _, body) = h.call(Method::GET, "/.well-known/muster", None, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    let (_, _, audit) = h
        .call(
            Method::GET,
            "/api/v1/admin/audit?limit=1",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(audit["items"][0]["action"], "instance.settings.update");
    assert_eq!(audit["items"][0]["targetId"], h.instance_id.to_string());

    h.cleanup().await;
}

/// Creates a community as `token`'s account and returns its id.
async fn community(h: &Harness, token: &str, name: &str) -> String {
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities",
            Some(token),
            Some(json!({ "name": name, "tag": "t1" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body["id"].as_str().unwrap().to_owned()
}

/// Role ids by name, and their positions.
async fn roles(h: &Harness, token: &str, community: &str) -> Vec<(String, String, i64)> {
    let (status, _, body) = h
        .call(
            Method::GET,
            &format!("/api/v1/communities/{community}/roles"),
            Some(token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|role| {
            (
                role["name"].as_str().unwrap().to_owned(),
                role["id"].as_str().unwrap().to_owned(),
                role["position"].as_i64().unwrap(),
            )
        })
        .collect()
}

/// Deletes a new community's preset roles, for tests that build their own.
async fn clear_presets(h: &Harness, token: &str, community: &str) {
    for (name, id, _) in roles(h, token, community).await {
        if name == "everyone" {
            continue;
        }
        let (status, _, body) = h
            .call(
                Method::DELETE,
                &format!("/api/v1/communities/{community}/roles/{id}"),
                Some(token),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }
}

fn role_id(roles: &[(String, String, i64)], name: &str) -> String {
    roles
        .iter()
        .find(|(role, _, _)| role == name)
        .unwrap()
        .1
        .clone()
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn community_roles_hierarchy_and_membership() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 3, 1]).await;
    let (_, owner_name) = h.account("cowner", false).await;
    let (moderator, moderator_name) = h.account("cmod", false).await;
    let (member, member_name) = h.account("cmember", false).await;
    let (_, outsider_name) = h.account("coutsider", false).await;
    let (_, admin_name) = h.account("cadmin", true).await;
    let owner = h.login(&owner_name).await;
    let moderator_token = h.login(&moderator_name).await;
    let member_token = h.login(&member_name).await;
    let outsider = h.login(&outsider_name).await;
    let admin = h.login(&admin_name).await;

    // Creation and validation.
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities",
            Some(&owner),
            Some(json!({ "name": " ", "tag": "toolong" })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["name"].is_string() && body["fields"]["tag"].is_string());
    let (status, _, created) = h
        .call(
            Method::POST,
            "/api/v1/communities",
            Some(&owner),
            Some(json!({ "name": " Heresy Gaming ", "tag": "hgn", "description": "FPS" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["name"], "Heresy Gaming");
    assert_eq!(created["tag"], "HGN");
    assert_eq!(created["isOwner"], true);
    assert_eq!(created["memberCount"], 1);
    assert_eq!(
        created["permissions"],
        json!([
            "community.manage",
            "roles.manage",
            "members.invite",
            "members.kick",
            "members.ban",
            "members.nick",
            "applications.review",
            "audit.view",
            "channels.view",
            "channels.manage",
            "messages.send",
            "messages.react",
            "messages.manage",
            "emotes.manage",
            "documents.edit",
            "events.manage",
            "voice.connect",
            "voice.speak",
            "voice.whisper",
            "voice.broadcast",
            "voice.video",
            "voice.share",
            "voice.moderate",
            "stream.live",
            "net.monitor",
            "net.transmit"
        ])
    );
    let id = created["id"].as_str().unwrap().to_owned();
    let base = format!("/api/v1/communities/{id}");

    // Outsiders, including instance administrators, cannot see it.
    for token in [&outsider, &admin] {
        for path in [
            base.clone(),
            format!("{base}/members"),
            format!("{base}/roles"),
        ] {
            let (status, _, body) = h.call(Method::GET, &path, Some(token), None).await;
            assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
        }
    }
    let (status, _, body) = h
        .call(
            Method::PUT,
            &base,
            Some(&admin),
            Some(json!({ "name": "Taken", "tag": "X" })),
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Invites: two uses, then exhausted.
    let (status, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 2 })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{invite}");
    let code = invite["code"].as_str().unwrap().to_owned();
    // Rejoining while a member does not use the invite.
    for token in [&moderator_token, &moderator_token, &member_token] {
        let (status, _, joined) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(token),
                Some(json!({ "code": code.to_uppercase() })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{joined}");
        assert_eq!(joined["isOwner"], false);
        assert_eq!(
            joined["permissions"],
            json!([
                "channels.view",
                "messages.send",
                "messages.react",
                "voice.connect",
                "voice.speak",
                "voice.video",
                "voice.share",
                "net.monitor",
                "net.transmit"
            ])
        );
    }
    // Two uses are spent; the invite is now invalid for everyone.
    for bad in [
        code.as_str(),
        "not-a-code",
        "00000000000000000000000000000000",
    ] {
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&outsider),
                Some(json!({ "code": bad })),
            )
            .await;
        assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    }
    let (_, _, invites) = h
        .call(Method::GET, &format!("{base}/invites"), Some(&owner), None)
        .await;
    assert_eq!(invites["items"][0]["uses"], 2);
    assert_eq!(invites["items"][0]["usable"], false);
    assert!(
        invites["items"][0].get("code").is_none(),
        "codes are shown once"
    );

    // A new community starts with editable preset roles above the default.
    let (_, _, presets) = h
        .call(Method::GET, &format!("{base}/roles"), Some(&owner), None)
        .await;
    let presets: Vec<_> = presets["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|role| {
            (
                role["name"].as_str().unwrap().to_owned(),
                role["position"].as_i64().unwrap(),
                role["permissions"].clone(),
                role["id"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let all: Vec<_> = presets[0].2.as_array().unwrap().clone();
    assert_eq!(all.len(), 26, "Admin holds every permission");
    assert_eq!(
        presets
            .iter()
            .skip(1)
            .map(|(name, position, permissions, _)| (name.as_str(), *position, permissions.clone()))
            .collect::<Vec<_>>(),
        [
            (
                "Moderator",
                3,
                json!([
                    "members.kick",
                    "members.ban",
                    "members.nick",
                    "applications.review",
                    "audit.view",
                    "messages.manage",
                    "voice.moderate"
                ])
            ),
            (
                "Officer",
                2,
                json!(["applications.review", "documents.edit", "events.manage"])
            ),
            ("Member", 1, json!([])),
            (
                "everyone",
                0,
                json!([
                    "channels.view",
                    "messages.send",
                    "messages.react",
                    "voice.connect",
                    "voice.speak",
                    "voice.video",
                    "voice.share",
                    "net.monitor",
                    "net.transmit"
                ])
            ),
        ]
    );
    assert_eq!((presets[0].0.as_str(), presets[0].1), ("Admin", 4));
    // They are ordinary roles: this test builds its own, so it removes them.
    clear_presets(&h, &owner, &id).await;

    // Roles: unknown permissions are refused; new roles start at position 1.
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner),
            Some(json!({ "name": "Root", "permissions": ["root.everything"] })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    for (name, permissions) in [
        ("Officer", json!(["roles.manage", "members.kick"])),
        ("Recruit", json!([])),
    ] {
        let (status, _, role) = h
            .call(
                Method::POST,
                &format!("{base}/roles"),
                Some(&owner),
                Some(json!({ "name": name, "color": "#3A7BD5", "permissions": permissions })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{role}");
        assert_eq!(role["position"], 1);
        assert_eq!(role["color"], "#3a7bd5");
    }
    let listed = roles(&h, &owner, &id).await;
    let order: Vec<_> = listed
        .iter()
        .map(|(name, _, position)| (name.as_str(), *position))
        .collect();
    assert_eq!(order, [("Officer", 2), ("Recruit", 1), ("everyone", 0)]);
    let officer = role_id(&listed, "Officer");
    let recruit = role_id(&listed, "Recruit");
    let everyone = role_id(&listed, "everyone");

    let assign = |token: &str, user: Uuid, role: &str| {
        let path = format!("{base}/members/{user}/roles/{role}");
        let token = token.to_owned();
        let h = &h;
        async move { h.call(Method::PUT, &path, Some(&token), None).await }
    };
    assert_eq!(
        assign(&owner, moderator, &officer).await.0,
        StatusCode::NO_CONTENT
    );
    let (status, _, body) = assign(&owner, member, &everyone).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // The moderator (Officer, position 2) works strictly below their rank.
    let (status, _, helper) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&moderator_token),
            Some(json!({ "name": "Helper", "permissions": ["members.kick"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{helper}");
    let helper = helper["id"].as_str().unwrap().to_owned();
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&moderator_token),
            Some(json!({ "name": "Auditor", "permissions": ["audit.view"] })),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let positions = roles(&h, &owner, &id).await;
    let order: Vec<_> = positions
        .iter()
        .map(|(name, _, position)| (name.as_str(), *position))
        .collect();
    assert_eq!(
        order,
        [
            ("Officer", 3),
            ("Recruit", 2),
            ("Helper", 1),
            ("everyone", 0)
        ]
    );

    assert_eq!(
        assign(&moderator_token, member, &recruit).await.0,
        StatusCode::NO_CONTENT
    );
    let (status, _, body) = assign(&moderator_token, member, &officer).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    let edit = |token: &str, role: &str, body: Value| {
        let path = format!("{base}/roles/{role}");
        let token = token.to_owned();
        let h = &h;
        async move { h.call(Method::PUT, &path, Some(&token), Some(body)).await }
    };
    // Not its own role, not above it, not a permission it lacks.
    let (status, _, _) = edit(
        &moderator_token,
        &officer,
        json!({ "name": "Boss", "permissions": ["roles.manage", "members.kick"], "position": 3 }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = edit(
        &moderator_token,
        &recruit,
        json!({ "name": "Recruit", "permissions": [], "position": 3 }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = edit(
        &moderator_token,
        &everyone,
        json!({ "name": "everyone", "permissions": ["members.invite", "community.manage"], "position": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, body) = edit(
        &moderator_token,
        &everyone,
        json!({ "name": "everyone", "permissions": ["channels.view"], "position": 1 }),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    // A permitted move: Helper above Recruit.
    let (status, _, moved) = edit(
        &moderator_token,
        &helper,
        json!({ "name": "Helper", "permissions": ["members.kick"], "position": 2 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    let order: Vec<_> = roles(&h, &owner, &id)
        .await
        .into_iter()
        .map(|(name, _, position)| (name, position))
        .collect();
    assert_eq!(
        order,
        [
            ("Officer".to_owned(), 3),
            ("Helper".to_owned(), 2),
            ("Recruit".to_owned(), 1),
            ("everyone".to_owned(), 0)
        ]
    );

    // Revoking a permission the editor lacks is refused too.
    let (status, _, scribe) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner),
            Some(json!({ "name": "Scribe", "permissions": ["audit.view"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let scribe = scribe["id"].as_str().unwrap().to_owned();
    let (status, _, _) = edit(
        &moderator_token,
        &scribe,
        json!({ "name": "Scribe", "permissions": [], "position": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Giving or taking a role needs its permissions, even for yourself.
    let (status, _, _) = assign(&moderator_token, moderator, &scribe).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "no self-escalation");
    assert_eq!(
        assign(&owner, member, &scribe).await.0,
        StatusCode::NO_CONTENT
    );
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/members/{member}/roles/{scribe}"),
            Some(&moderator_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for (token, expected) in [
        (&moderator_token, StatusCode::FORBIDDEN),
        (&owner, StatusCode::NO_CONTENT),
    ] {
        let (status, _, _) = h
            .call(
                Method::DELETE,
                &format!("{base}/roles/{scribe}"),
                Some(token),
                None,
            )
            .await;
        assert_eq!(status, expected, "deleting takes its permissions away");
    }

    // Invites: creators revoke their own while they may invite; anyone with
    // community.manage revokes any.
    // The default role no longer invites; the owner grants it here.
    let (status, _, _) = edit(
        &owner,
        &everyone,
        json!({ "name": "everyone", "permissions": ["members.invite"], "position": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, own_invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&member_token),
            Some(json!({})),
        )
        .await;
    let own_invite = own_invite["id"].as_str().unwrap().to_owned();
    let revoke = |token: &str| {
        let path = format!("{base}/invites/{own_invite}");
        let token = token.to_owned();
        let h = &h;
        async move { h.call(Method::DELETE, &path, Some(&token), None).await.0 }
    };
    assert_eq!(revoke(&moderator_token).await, StatusCode::FORBIDDEN);
    let (status, _, _) = edit(
        &owner,
        &everyone,
        json!({ "name": "everyone", "permissions": [], "position": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(revoke(&member_token).await, StatusCode::FORBIDDEN);
    let (status, _, steward) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner),
            Some(json!({ "name": "Steward", "permissions": ["community.manage"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let steward = steward["id"].as_str().unwrap().to_owned();
    assert_eq!(
        assign(&owner, moderator, &steward).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        revoke(&moderator_token).await,
        StatusCode::NO_CONTENT,
        "community.manage without members.invite"
    );

    // Members without roles.manage, or with it only on the default role,
    // cannot manage roles.
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&member_token),
            Some(json!({ "name": "Mine", "permissions": [] })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = edit(
        &owner,
        &everyone,
        json!({ "name": "everyone", "permissions": ["members.invite", "roles.manage"], "position": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/members/{member}/roles/{recruit}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&member_token),
            Some(json!({ "name": "Mine", "permissions": [] })),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "default-role members outrank nothing"
    );
    let (status, _, _) = assign(&member_token, member, &recruit).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Member list.
    let (_, _, members) = h
        .call(
            Method::GET,
            &format!("{base}/members?limit=2"),
            Some(&member_token),
            None,
        )
        .await;
    assert_eq!(members["items"].as_array().unwrap().len(), 2);
    let cursor = members["nextCursor"].as_str().unwrap().to_owned();
    let (_, _, rest) = h
        .call(
            Method::GET,
            &format!("{base}/members?limit=2&cursor={cursor}"),
            Some(&member_token),
            None,
        )
        .await;
    assert_eq!(rest["items"].as_array().unwrap().len(), 1);
    assert_eq!(rest["nextCursor"], Value::Null);

    // Kicking: below your rank only; never the owner; never yourself.
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/members/{}", Uuid::now_v7()),
            Some(&moderator_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let owner_id = created["ownerId"].as_str().unwrap();
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/members/{owner_id}"),
            Some(&moderator_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Holding members.kick is not enough to act on someone who outranks you.
    assert_eq!(
        assign(&owner, member, &helper).await.0,
        StatusCode::NO_CONTENT
    );
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/members/{moderator}"),
            Some(&member_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = assign(&member_token, moderator, &recruit).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "nor change their roles");
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/members/{moderator}"),
            Some(&moderator_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/members/{member}"),
            Some(&moderator_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = h.call(Method::GET, &base, Some(&member_token), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "kicked members lose access");

    // Audit log: audit.view only.
    let (status, _, _) = h
        .call(
            Method::GET,
            &format!("{base}/audit"),
            Some(&moderator_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, _, audit) = h
        .call(
            Method::GET,
            &format!("{base}/audit?limit=100"),
            Some(&owner),
            None,
        )
        .await;
    let actions: Vec<_> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["action"].as_str().unwrap())
        .collect();
    for action in [
        "community.create",
        "invite.create",
        "member.join",
        "role.create",
        "role.update",
        "member.role.add",
        "member.kick",
    ] {
        assert!(actions.contains(&action), "{action} in {actions:?}");
    }
    assert_eq!(actions.last(), Some(&"community.create"), "newest first");

    // Owner-only actions.
    let (status, _, _) = h
        .call(Method::DELETE, &base, Some(&moderator_token), None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("{base}/owner"),
            Some(&moderator_token),
            Some(json!({ "userId": moderator })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Ownership: transfer to an active member, then the old owner may leave.
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("{base}/owner"),
            Some(&owner),
            Some(json!({ "userId": member })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "no longer a member");
    let (status, _, body) = h
        .call(Method::POST, &format!("{base}/leave"), Some(&owner), None)
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("{base}/owner"),
            Some(&owner),
            Some(json!({ "userId": moderator })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, now) = h
        .call(Method::GET, &base, Some(&moderator_token), None)
        .await;
    assert_eq!(now["isOwner"], true);
    assert_eq!(now["permissions"].as_array().unwrap().len(), 26);
    let (status, _, _) = h
        .call(Method::POST, &format!("{base}/leave"), Some(&owner), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (_, _, mine) = h
        .call(
            Method::GET,
            "/api/v1/communities",
            Some(&moderator_token),
            None,
        )
        .await;
    assert_eq!(mine["items"][0]["id"], id.as_str());
    let (status, _, body) = h
        .call(Method::DELETE, &base, Some(&moderator_token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["deletesAt"].is_string(), "{body}");
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn instance_admin_community_powers_are_minimal() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 3, 2]).await;
    let (owner, owner_name) = h.account("iowner", false).await;
    let (other, other_name) = h.account("iother", false).await;
    let (_, admin_name) = h.account("iadmin", true).await;
    let owner_token = h.login(&owner_name).await;
    let other_token = h.login(&other_name).await;
    let admin = h.login(&admin_name).await;
    let id = community(&h, &owner_token, "Instance Admin Test").await;
    let base = format!("/api/v1/communities/{id}");
    let admin_base = format!("/api/v1/admin/communities/{id}");

    // Listing: metadata for administrators only.
    let (status, _, _) = h
        .call(
            Method::GET,
            "/api/v1/admin/communities",
            Some(&other_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, listed) = h
        .call(
            Method::GET,
            "/api/v1/admin/communities?limit=100",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let entry = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id.as_str())
        .unwrap()
        .clone();
    assert_eq!(entry["ownerUsername"], owner_name.as_str());
    assert_eq!(entry["memberCount"], 1);
    assert_eq!(entry["status"], "active");

    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner_token),
            Some(json!({ "maxUses": 5 })),
        )
        .await;
    let code = invite["code"].as_str().unwrap().to_owned();

    // Suspension: members can look and leave, nobody can act or join.
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("{admin_base}/suspend"),
            Some(&other_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("{admin_base}/suspend"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, shown) = h.call(Method::GET, &base, Some(&owner_token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shown["status"], "suspended");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &base,
            Some(&owner_token),
            Some(json!({ "name": "Renamed", "tag": "R" })),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "community_suspended");
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner_token),
            Some(json!({})),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "community_suspended");
    let (status, _, _) = h
        .call(Method::DELETE, &base, Some(&owner_token), None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&other_token),
            Some(json!({ "code": code })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("{admin_base}/restore"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = h
        .call(
            Method::PUT,
            &base,
            Some(&owner_token),
            Some(json!({ "name": "Renamed", "tag": "R" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Ownership transfer to any active account, which joins if needed.
    sqlx::query("UPDATE users SET status = 'suspended' WHERE id = $1")
        .bind(other)
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("{admin_base}/owner"),
            Some(&admin),
            Some(json!({ "userId": other })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    sqlx::query("UPDATE users SET status = 'active' WHERE id = $1")
        .bind(other)
        .execute(&h.pool)
        .await
        .unwrap();
    let other_token = h.login(&other_name).await;
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("{admin_base}/owner"),
            Some(&admin),
            Some(json!({ "userId": other })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, shown) = h.call(Method::GET, &base, Some(&other_token), None).await;
    assert_eq!(shown["isOwner"], true);
    assert_eq!(shown["memberCount"], 2);
    let (_, _, shown) = h.call(Method::GET, &base, Some(&owner_token), None).await;
    assert_eq!(shown["isOwner"], false);
    assert_eq!(
        shown["permissions"],
        json!([
            "channels.view",
            "messages.send",
            "messages.react",
            "voice.connect",
            "voice.speak",
            "voice.video",
            "voice.share",
            "net.monitor",
            "net.transmit"
        ])
    );

    // The community sees what the instance did; so does the instance log.
    let (_, _, audit) = h
        .call(
            Method::GET,
            &format!("{base}/audit"),
            Some(&other_token),
            None,
        )
        .await;
    let actions: Vec<_> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["action"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        actions[..5],
        [
            "owner.transfer",
            "member.join",
            "community.update",
            "community.restore",
            "community.suspend"
        ]
    );
    let (_, _, log) = h
        .call(
            Method::GET,
            "/api/v1/admin/audit?limit=100",
            Some(&admin),
            None,
        )
        .await;
    let logged: Vec<_> = log["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["targetId"] == id.as_str())
        .map(|entry| entry["action"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        logged,
        [
            "community.owner.transfer",
            "community.restore",
            "community.suspend"
        ]
    );

    // Deletion.
    let (status, _, _) = h
        .call(Method::DELETE, &admin_base, Some(&admin), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = h.call(Method::GET, &base, Some(&other_token), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = h
        .call(Method::DELETE, &admin_base, Some(&admin), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // One account owns at most ten communities.
    for n in 0..10 {
        community(&h, &owner_token, &format!("Owned {n}")).await;
    }
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities",
            Some(&owner_token),
            Some(json!({ "name": "Eleventh", "tag": "E" })),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let _ = owner;
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn join_locks_the_community_before_the_invite() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 3, 3]).await;
    let (_, owner_name) = h.account("lowner", false).await;
    let (_, joiner_name) = h.account("ljoiner", false).await;
    let owner = h.login(&owner_name).await;
    let joiner = h.login(&joiner_name).await;
    let id = community(&h, &owner, "Lock Order").await;
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("/api/v1/communities/{id}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 5 })),
        )
        .await;
    let code = invite["code"].as_str().unwrap().to_owned();
    let invite_id: Uuid = invite["id"].as_str().unwrap().parse().unwrap();
    let community_id: Uuid = id.parse().unwrap();

    // An administrator's suspension is in flight, holding the community row.
    let mut suspension = h.pool.begin().await.unwrap();
    sqlx::query("UPDATE communities SET status = 'suspended' WHERE id = $1")
        .bind(community_id)
        .execute(&mut *suspension)
        .await
        .unwrap();
    let app = h.app.clone();
    let join = tokio::spawn(async move {
        let request = Request::post("/api/v1/communities/join")
            .header(header::AUTHORIZATION, format!("Bearer {joiner}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "code": code }).to_string()))
            .unwrap();
        app.oneshot(request).await.unwrap().status()
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!join.is_finished(), "the join waits for the community row");
    // Waiting for the community, the join holds no lock on the invite, so a
    // revoke (community, then invite) cannot deadlock with it.
    sqlx::query("SELECT 1 FROM community_invites WHERE id = $1 FOR UPDATE NOWAIT")
        .bind(invite_id)
        .execute(&mut *suspension)
        .await
        .expect("invite not locked by the waiting join");
    suspension.commit().await.unwrap();
    assert_eq!(
        join.await.unwrap(),
        StatusCode::NOT_FOUND,
        "the join sees the suspension"
    );
    let members: i64 =
        sqlx::query_scalar("SELECT count(*) FROM community_members WHERE community_id = $1")
            .bind(community_id)
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!(members, 1);
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn groups_channels_and_overrides() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 3, 4]).await;
    let (_, owner_name) = h.account("gowner", false).await;
    let (lead, lead_name) = h.account("glead", false).await;
    let (squaddie, squaddie_name) = h.account("gsquad", false).await;
    let (member, member_name) = h.account("gmember", false).await;
    let owner = h.login(&owner_name).await;
    let lead_token = h.login(&lead_name).await;
    let squad_token = h.login(&squaddie_name).await;
    let member_token = h.login(&member_name).await;
    let id = community(&h, &owner, "Groups").await;
    let base = format!("/api/v1/communities/{id}");
    clear_presets(&h, &owner, &id).await;

    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 3 })),
        )
        .await;
    let code = invite["code"].as_str().unwrap().to_owned();
    for token in [&lead_token, &squad_token, &member_token] {
        let (status, _, _) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(token),
                Some(json!({ "code": code })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let post = |token: &str, path: String, body: Value| {
        let token = token.to_owned();
        let h = &h;
        async move { h.call(Method::POST, &path, Some(&token), Some(body)).await }
    };
    let put = |token: &str, path: String, body: Value| {
        let token = token.to_owned();
        let h = &h;
        async move { h.call(Method::PUT, &path, Some(&token), Some(body)).await }
    };
    let id_of = |body: &Value| body["id"].as_str().unwrap().to_owned();

    // A community-wide Lead role with channels.manage.
    let (_, _, lead_role) = post(
        &owner,
        format!("{base}/roles"),
        json!({ "name": "Lead", "permissions": ["channels.manage"] }),
    )
    .await;
    let lead_role = id_of(&lead_role);
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/members/{lead}/roles/{lead_role}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Groups.
    let (status, _, _) = post(
        &member_token,
        format!("{base}/groups"),
        json!({ "name": "Nope" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, group) = post(
        &lead_token,
        format!("{base}/groups"),
        json!({ "name": "Arma", "game": "Arma 3" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{group}");
    assert_eq!(group["game"], "Arma 3");
    let group = id_of(&group);
    let (_, _, groups) = h
        .call(
            Method::GET,
            &format!("{base}/groups"),
            Some(&member_token),
            None,
        )
        .await;
    assert_eq!(groups["items"].as_array().unwrap().len(), 1);

    // Group roles hold only channel permissions and apply only in their group.
    let (status, _, _) = post(
        &owner,
        format!("{base}/roles"),
        json!({ "name": "Bad", "groupId": group, "permissions": ["members.kick"] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _, _) = post(
        &owner,
        format!("{base}/roles"),
        json!({ "name": "Lost", "groupId": Uuid::now_v7(), "permissions": [] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _, squad_role) = post(
        &owner,
        format!("{base}/roles"),
        json!({ "name": "Squad", "groupId": group, "permissions": ["channels.view"] }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{squad_role}");
    assert_eq!(squad_role["groupId"], group.as_str());
    let squad_role = id_of(&squad_role);
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/members/{squaddie}/roles/{squad_role}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // A group role positioned above the Lead does not raise the squaddie's
    // rank: the Lead still outranks them for member actions.
    let (status, _, moved) = put(
        &owner,
        format!("{base}/roles/{squad_role}"),
        json!({ "name": "Squad", "permissions": ["channels.view"], "position": 2 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    let listed = roles(&h, &owner, &id).await;
    let order: Vec<_> = listed
        .iter()
        .map(|(name, _, position)| (name.as_str(), *position))
        .collect();
    assert_eq!(order, [("Squad", 2), ("Lead", 1), ("everyone", 0)]);

    // Categories and channels.
    let (status, _, general) = post(
        &lead_token,
        format!("{base}/categories"),
        json!({ "name": "General" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let general = id_of(&general);
    let (_, _, ops) = post(
        &lead_token,
        format!("{base}/categories"),
        json!({ "name": "Ops", "groupId": group }),
    )
    .await;
    let ops = id_of(&ops);
    let (status, _, body) = post(
        &lead_token,
        format!("{base}/channels"),
        json!({ "type": "dm", "name": "secret" }),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, _, body) = post(
        &lead_token,
        format!("{base}/channels"),
        json!({ "type": "text", "name": "lobby", "categoryId": ops }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["fields"]["categoryId"].is_string());
    let (status, _, _) = post(
        &member_token,
        format!("{base}/channels"),
        json!({ "type": "text", "name": "mine" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, lobby) = post(
        &lead_token,
        format!("{base}/channels"),
        json!({ "type": "text", "name": " lobby ", "topic": "Say hi", "categoryId": general }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{lobby}");
    assert_eq!(lobby["name"], "lobby");
    assert_eq!(lobby["type"], "text");
    let lobby = id_of(&lobby);
    let (_, _, briefing) = post(
        &lead_token,
        format!("{base}/channels"),
        json!({ "type": "text", "name": "briefing", "groupId": group, "categoryId": ops, "position": 1 }),
    )
    .await;
    let briefing = id_of(&briefing);
    let (_, _, radio) = post(
        &lead_token,
        format!("{base}/channels"),
        json!({ "type": "voice", "name": "radio", "groupId": group, "position": 2 }),
    )
    .await;
    let radio = id_of(&radio);

    let visible = |token: &str| {
        let token = token.to_owned();
        let path = format!("{base}/channels");
        let h = &h;
        async move {
            let (status, _, body) = h.call(Method::GET, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|channel| channel["name"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(visible(&member_token).await, ["lobby", "briefing", "radio"]);

    // Hidden from everyone, shown to the Squad.
    let overrides = |channel: &str| format!("{base}/channels/{channel}/overrides");
    let default_role = {
        let listed = roles(&h, &owner, &id).await;
        role_id(&listed, "everyone")
    };
    let (status, _, body) = put(
        &owner,
        overrides(&briefing),
        json!({ "roleId": default_role, "deny": ["channels.view"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, _) = put(
        &owner,
        overrides(&briefing),
        json!({ "roleId": squad_role, "allow": ["channels.view"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(visible(&member_token).await, ["lobby", "radio"]);
    assert_eq!(
        visible(&lead_token).await,
        ["lobby", "radio"],
        "channels.manage does not see hidden channels"
    );
    assert_eq!(visible(&squad_token).await, ["lobby", "briefing", "radio"]);
    assert_eq!(
        visible(&owner).await,
        ["lobby", "briefing", "radio"],
        "the owner sees all"
    );
    let (status, _, _) = h
        .call(
            Method::GET,
            &format!("{base}/channels/{briefing}"),
            Some(&member_token),
            None,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "hidden channels do not exist"
    );
    let (status, _, _) = put(
        &member_token,
        overrides(&briefing),
        json!({ "roleId": default_role }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = h
        .call(Method::GET, &overrides(&briefing), Some(&lead_token), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, _, listed) = h
        .call(Method::GET, &overrides(&briefing), Some(&owner), None)
        .await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 2);

    // Override rules.
    for (body, field) in [
        (
            json!({ "roleId": default_role, "allow": ["members.kick"] }),
            "allow",
        ),
        (
            json!({ "roleId": default_role, "allow": ["channels.view"], "deny": ["channels.view"] }),
            "deny",
        ),
        (
            json!({ "roleId": default_role, "userId": member }),
            "roleId",
        ),
        (json!({ "allow": ["channels.view"] }), "roleId"),
    ] {
        let (status, _, response) = put(&lead_token, overrides(&lobby), body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
        assert!(response["fields"][field].is_string(), "{response}");
    }
    let owner_id = {
        let (_, _, shown) = h.call(Method::GET, &base, Some(&owner), None).await;
        shown["ownerId"].as_str().unwrap().to_owned()
    };
    for body in [
        json!({ "userId": owner_id, "deny": ["channels.view"] }),
        json!({ "roleId": lead_role, "deny": ["channels.view"] }),
    ] {
        let (status, _, _) = put(&lead_token, overrides(&lobby), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "only subjects you outrank");
    }
    // Delegating channels.manage in one channel, then taking it back.
    let rename = |token: &str| {
        put(
            token,
            format!("{base}/channels/{lobby}"),
            json!({ "name": "lobby", "topic": "Renamed", "categoryId": general }),
        )
    };
    assert_eq!(rename(&member_token).await.0, StatusCode::FORBIDDEN);
    let (status, _, _) = put(
        &lead_token,
        overrides(&lobby),
        json!({ "userId": member, "allow": ["channels.manage"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, renamed) = rename(&member_token).await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["topic"], "Renamed");
    // The delegate cannot pass on what it only holds in that channel elsewhere,
    // nor escalate itself further.
    let (status, _, _) = put(
        &member_token,
        overrides(&radio),
        json!({ "userId": member, "allow": ["channels.manage"] }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = put(&lead_token, overrides(&lobby), json!({ "userId": member })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(rename(&member_token).await.0, StatusCode::FORBIDDEN);

    for body in [
        json!({ "userId": squaddie, "allow": ["channels.manage"] }),
        json!({ "userId": squaddie }),
    ] {
        let (status, _, response) = put(&lead_token, overrides(&lobby), body).await;
        assert_eq!(
            status,
            StatusCode::NO_CONTENT,
            "group roles do not outrank: {response}"
        );
    }

    // A member's own override comes last.
    let (status, _, _) = put(
        &owner,
        overrides(&briefing),
        json!({ "userId": member, "allow": ["channels.view"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(visible(&member_token).await, ["lobby", "briefing", "radio"]);

    // Group overrides reach every channel of the group.
    let group_overrides = format!("{base}/groups/{group}/overrides");
    let (status, _, _) = put(
        &owner,
        group_overrides.clone(),
        json!({ "roleId": default_role, "deny": ["channels.view"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        visible(&squad_token).await,
        ["lobby", "briefing"],
        "briefing re-allows the Squad"
    );
    // The Lead manages the group but can no longer view it, so it cannot
    // grant view there.
    let (status, _, _) = put(
        &lead_token,
        group_overrides.clone(),
        json!({ "userId": member, "allow": ["channels.view"] }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "only what you hold");
    let (status, _, _) = put(
        &owner,
        group_overrides.clone(),
        json!({ "roleId": squad_role, "allow": ["channels.view"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(visible(&squad_token).await, ["lobby", "briefing", "radio"]);
    assert_eq!(visible(&member_token).await, ["lobby", "briefing"]);

    // Editing a channel: the category must be in the channel's group.
    let (status, _, _) = put(
        &owner,
        format!("{base}/channels/{radio}"),
        json!({ "name": "comms", "categoryId": general }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _, comms) = put(
        &owner,
        format!("{base}/channels/{radio}"),
        json!({ "name": "comms", "categoryId": ops, "archived": true, "position": 2 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{comms}");
    assert_eq!(comms["archived"], true);
    assert_eq!(comms["type"], "voice", "type is fixed");

    // Deleting: a category leaves its channels; a group needs its roles gone.
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/categories/{general}"),
            Some(&lead_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, shown) = h
        .call(
            Method::GET,
            &format!("{base}/channels/{lobby}"),
            Some(&member_token),
            None,
        )
        .await;
    assert_eq!(shown["categoryId"], Value::Null);
    let (status, _, body) = h
        .call(
            Method::DELETE,
            &format!("{base}/groups/{group}"),
            Some(&lead_token),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/roles/{squad_role}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // The Lead cannot see the group's channels, so cannot delete them with it.
    let (status, _, body) = h
        .call(
            Method::DELETE,
            &format!("{base}/groups/{group}"),
            Some(&lead_token),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/groups/{group}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        visible(&owner).await,
        ["lobby"],
        "group channels go with it"
    );

    let (_, _, audit) = h
        .call(
            Method::GET,
            &format!("{base}/audit?limit=100"),
            Some(&owner),
            None,
        )
        .await;
    let actions: Vec<_> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["action"].as_str().unwrap())
        .collect();
    for action in [
        "group.create",
        "group.delete",
        "category.create",
        "category.delete",
        "channel.create",
        "channel.update",
        "override.set",
    ] {
        assert!(actions.contains(&action), "{action} in {actions:?}");
    }
    let _ = lead;
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn community_bans() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 3, 5]).await;
    let (_, owner_name) = h.account("bowner", false).await;
    let (moderator, moderator_name) = h.account("bmod", false).await;
    let (member, member_name) = h.account("bmember", false).await;
    let (stranger, stranger_name) = h.account("bstranger", false).await;
    let (_, admin_name) = h.account("badmin", true).await;
    let owner = h.login(&owner_name).await;
    let moderator_token = h.login(&moderator_name).await;
    let member_token = h.login(&member_name).await;
    let stranger_token = h.login(&stranger_name).await;
    let admin = h.login(&admin_name).await;
    let id = community(&h, &owner, "Bans").await;
    let base = format!("/api/v1/communities/{id}");
    let owner_id = {
        let (_, _, shown) = h.call(Method::GET, &base, Some(&owner), None).await;
        shown["ownerId"].as_str().unwrap().to_owned()
    };

    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 10 })),
        )
        .await;
    let code = invite["code"].as_str().unwrap().to_owned();
    let join = |token: &str| {
        let token = token.to_owned();
        let code = code.clone();
        let h = &h;
        async move {
            h.call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": code })),
            )
            .await
        }
    };
    for token in [&moderator_token, &member_token] {
        assert_eq!(join(token).await.0, StatusCode::OK);
    }
    let (_, _, warden) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner),
            Some(json!({ "name": "Warden", "permissions": ["members.ban"] })),
        )
        .await;
    let warden = warden["id"].as_str().unwrap().to_owned();
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/members/{moderator}/roles/{warden}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let ban = |token: &str, user: Value, reason: &str| {
        let token = token.to_owned();
        let body = json!({ "userId": user, "reason": reason });
        let path = format!("{base}/bans");
        let h = &h;
        async move { h.call(Method::POST, &path, Some(&token), Some(body)).await }
    };

    // Only with members.ban, only below your rank, never the owner or yourself.
    assert_eq!(
        ban(&member_token, json!(moderator), "").await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        ban(&moderator_token, json!(owner_id), "").await.0,
        StatusCode::FORBIDDEN
    );
    let (status, _, body) = ban(&moderator_token, json!(moderator), "").await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, _, body) = ban(&moderator_token, json!(member), &"x".repeat(201)).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert_eq!(
        ban(&moderator_token, json!(Uuid::now_v7()), "").await.0,
        StatusCode::NOT_FOUND
    );

    // members.ban held through the default role does not outrank the Warden.
    let everyone = role_id(&roles(&h, &owner, &id).await, "everyone");
    let set_everyone = |permissions: Value| {
        let path = format!("{base}/roles/{everyone}");
        let token = owner.clone();
        let h = &h;
        async move {
            h.call(
                Method::PUT,
                &path,
                Some(&token),
                Some(json!({ "name": "everyone", "permissions": permissions, "position": 0 })),
            )
            .await
            .0
        }
    };
    assert_eq!(
        set_everyone(json!(["members.invite", "channels.view", "members.ban"])).await,
        StatusCode::OK
    );
    assert_eq!(
        ban(&member_token, json!(moderator), "").await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        set_everyone(json!(["members.invite", "channels.view"])).await,
        StatusCode::OK
    );

    // Banning removes the member and blocks rejoining.
    assert_eq!(
        ban(&moderator_token, json!(member), " Griefing ").await.0,
        StatusCode::NO_CONTENT
    );
    let (status, _, _) = h.call(Method::GET, &base, Some(&member_token), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, body) = join(&member_token).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "banned");
    // An unusable code reveals no ban.
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member_token),
            Some(json!({ "code": "0123456789abcdef0123456789abcdef" })),
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (_, _, spent) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({})),
        )
        .await;
    let spent_id = spent["id"].as_str().unwrap().to_owned();
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/invites/{spent_id}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member_token),
            Some(json!({ "code": spent["code"] })),
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Accounts that are not members can be banned pre-emptively.
    assert_eq!(
        ban(&moderator_token, json!(stranger), "").await.0,
        StatusCode::NO_CONTENT
    );
    let (status, _, _) = join(&stranger_token).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Listing, and an instance administrator cannot hand ownership to a banned account.
    let (status, _, _) = h
        .call(
            Method::GET,
            &format!("{base}/bans"),
            Some(&member_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, _, bans) = h
        .call(
            Method::GET,
            &format!("{base}/bans?limit=1"),
            Some(&moderator_token),
            None,
        )
        .await;
    assert_eq!(
        bans["items"][0]["userId"],
        stranger.to_string(),
        "newest first"
    );
    let cursor = bans["nextCursor"].as_str().unwrap().to_owned();
    // Lifting the ban the cursor points at does not end the listing.
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/bans/{stranger}"),
            Some(&moderator_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, rest) = h
        .call(
            Method::GET,
            &format!("{base}/bans?limit=1&cursor={cursor}"),
            Some(&moderator_token),
            None,
        )
        .await;
    assert_eq!(rest["items"][0]["userId"], member.to_string());
    assert_eq!(rest["items"][0]["reason"], "Griefing");
    assert_eq!(rest["items"][0]["bannedBy"], moderator.to_string());
    assert_eq!(rest["nextCursor"], Value::Null);
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/communities/{id}/owner"),
            Some(&admin),
            Some(json!({ "userId": member })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");

    // Lifting a ban lets the account rejoin.
    let unban = |user: Uuid| format!("{base}/bans/{user}");
    let (status, _, _) = h
        .call(Method::DELETE, &unban(member), Some(&member_token), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = h
        .call(Method::DELETE, &unban(member), Some(&moderator_token), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = h
        .call(Method::DELETE, &unban(member), Some(&moderator_token), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(join(&member_token).await.0, StatusCode::OK);

    let (_, _, audit) = h
        .call(
            Method::GET,
            &format!("{base}/audit?limit=100"),
            Some(&owner),
            None,
        )
        .await;
    let actions: Vec<_> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["action"].as_str().unwrap())
        .collect();
    assert_eq!(
        actions
            .iter()
            .filter(|action| **action == "member.ban")
            .count(),
        2
    );
    assert!(actions.contains(&"member.unban"));
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn recruitment_and_applications() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 3, 6]).await;
    let (_, owner_name) = h.account("rowner", false).await;
    let (reviewer, reviewer_name) = h.account("rreview", false).await;
    let (applicant, applicant_name) = h.account("rapply", false).await;
    let (_, other_name) = h.account("rother", false).await;
    let (_, admin_name) = h.account("radmin", true).await;
    let admin = h.login(&admin_name).await;
    let owner = h.login(&owner_name).await;
    let reviewer_token = h.login(&reviewer_name).await;
    let applicant_token = h.login(&applicant_name).await;
    let other_token = h.login(&other_name).await;
    let id = community(&h, &owner, "Recruiting Unit").await;
    let base = format!("/api/v1/communities/{id}");
    let discover = |token: &str, query: &str| {
        let token = token.to_owned();
        let path = format!("/api/v1/communities/discover{query}");
        let h = &h;
        async move {
            let (status, _, body) = h.call(Method::GET, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        }
    };
    let apply = |token: &str, answers: Value| {
        let token = token.to_owned();
        let path = format!("{base}/apply");
        let h = &h;
        async move {
            h.call(
                Method::POST,
                &path,
                Some(&token),
                Some(json!({ "answers": answers })),
            )
            .await
        }
    };
    let set_recruitment = |body: Value| {
        let path = format!("{base}/recruitment");
        let token = owner.clone();
        let h = &h;
        async move { h.call(Method::PUT, &path, Some(&token), Some(body)).await }
    };

    // Closed by default: invisible and impossible to apply to.
    assert!(!discover(&applicant_token, "").await.contains(&id));
    let (status, _, _) = h
        .call(
            Method::GET,
            &format!("/api/v1/communities/discover/{id}"),
            Some(&applicant_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        apply(&applicant_token, json!([])).await.0,
        StatusCode::NOT_FOUND
    );
    let (status, _, _) = h
        .call(Method::GET, "/api/v1/communities/discover", None, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Only community.manage changes recruitment; validation.
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/recruitment"),
            Some(&applicant_token),
            Some(json!({ "recruitment": "open" })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for body in [
        json!({ "recruitment": "everyone" }),
        json!({ "recruitment": "application", "applicationQuestions": [""] }),
        json!({ "recruitment": "application", "applicationQuestions": vec!["Why?"; 11] }),
    ] {
        let (status, _, response) = set_recruitment(body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
    }

    // Open: any account joins directly.
    let (status, _, _) = set_recruitment(json!({ "recruitment": "open" })).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        discover(&other_token, "?q=recruiting%20UNIT")
            .await
            .contains(&id)
    );
    assert!(
        !discover(&other_token, "?q=%25%25").await.contains(&id),
        "% is literal"
    );
    let (status, _, joined) = apply(&other_token, json!([])).await;
    assert_eq!(status, StatusCode::OK, "{joined}");
    assert_eq!(joined["outcome"], "joined");
    assert_eq!(joined["community"]["memberCount"], 2);
    let (status, _, _) = apply(&other_token, json!([])).await;
    assert_eq!(status, StatusCode::CONFLICT, "already a member");

    // Application: answers are required, one pending at a time.
    let (status, _, settings) = set_recruitment(json!({
        "recruitment": "application",
        "applicationQuestions": [" Main game? ", "Timezone?"]
    }))
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        settings["applicationQuestions"],
        json!(["Main game?", "Timezone?"])
    );
    let (_, _, listing) = h
        .call(
            Method::GET,
            &format!("/api/v1/communities/discover/{id}"),
            Some(&applicant_token),
            None,
        )
        .await;
    assert_eq!(listing["recruitment"], "application");
    assert_eq!(
        listing["applicationQuestions"],
        json!(["Main game?", "Timezone?"])
    );
    for answers in [
        json!(["Arma"]),
        json!(["Arma", ""]),
        json!(["Arma", "UTC", "extra"]),
    ] {
        let (status, _, body) = apply(&applicant_token, answers).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    let (status, _, applied) = apply(&applicant_token, json!(["Arma 3", " UTC-6 "])).await;
    assert_eq!(status, StatusCode::CREATED, "{applied}");
    assert_eq!(applied["outcome"], "applied");
    assert_eq!(applied["application"]["status"], "pending");
    assert_eq!(
        applied["application"]["answers"],
        json!(["Arma 3", "UTC-6"])
    );
    let first = applied["application"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        apply(&applicant_token, json!(["Arma 3", "UTC-6"])).await.0,
        StatusCode::CONFLICT
    );
    // Questions changing later does not change a submitted application.
    let (status, _, _) = set_recruitment(json!({
        "recruitment": "application",
        "applicationQuestions": ["Different?"]
    }))
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, mine) = h
        .call(
            Method::GET,
            "/api/v1/applications",
            Some(&applicant_token),
            None,
        )
        .await;
    assert_eq!(
        mine["items"][0]["questions"],
        json!(["Main game?", "Timezone?"])
    );
    let (status, _, _) = h
        .call(Method::GET, &base, Some(&applicant_token), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "not a member yet");

    // Review needs applications.review.
    let (_, _, recruiter) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner),
            Some(json!({ "name": "Recruiter", "permissions": ["applications.review"] })),
        )
        .await;
    let recruiter = recruiter["id"].as_str().unwrap().to_owned();
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({})),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&reviewer_token),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let review = |path: String| format!("{base}/applications{path}");
    let (status, _, _) = h
        .call(
            Method::GET,
            &review(String::new()),
            Some(&reviewer_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/members/{reviewer}/roles/{recruiter}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, pending) = h
        .call(
            Method::GET,
            &review("?status=pending".into()),
            Some(&reviewer_token),
            None,
        )
        .await;
    assert_eq!(pending["items"].as_array().unwrap().len(), 1);
    assert_eq!(pending["items"][0]["username"], applicant_name.as_str());
    let (status, _, _) = h
        .call(
            Method::GET,
            &review("?status=bogus".into()),
            Some(&reviewer_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Deny, then the applicant must wait before applying again.
    let (status, _, _) = h
        .call(
            Method::POST,
            &review(format!("/{first}/deny")),
            Some(&reviewer_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = h
        .call(
            Method::POST,
            &review(format!("/{first}/approve")),
            Some(&reviewer_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "already decided");
    let (status, _, body) = apply(&applicant_token, json!(["Arma 3"])).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    sqlx::query(
        "UPDATE community_applications SET decided_at = now() - interval '25 hours' WHERE id = $1",
    )
    .bind(first.parse::<Uuid>().unwrap())
    .execute(&h.pool)
    .await
    .unwrap();

    // Withdrawing, then applying again and being approved.
    let (_, _, second) = apply(&applicant_token, json!(["Squad"])).await;
    let second = second["application"]["id"].as_str().unwrap().to_owned();
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("/api/v1/applications/{second}"),
            Some(&other_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "only your own");
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("/api/v1/applications/{second}"),
            Some(&applicant_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, third) = apply(&applicant_token, json!(["Squad"])).await;
    let third = third["application"]["id"].as_str().unwrap().to_owned();

    // A ban after applying blocks approval; lifting it allows it.
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("{base}/bans"),
            Some(&owner),
            Some(json!({ "userId": applicant })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = h
        .call(
            Method::POST,
            &review(format!("/{third}/approve")),
            Some(&reviewer_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _, body) = apply(&applicant_token, json!(["Squad"])).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "banned");
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/bans/{applicant}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = h
        .call(
            Method::POST,
            &review(format!("/{third}/approve")),
            Some(&reviewer_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, shown) = h
        .call(Method::GET, &base, Some(&applicant_token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{shown}");

    let (_, _, mine) = h
        .call(
            Method::GET,
            "/api/v1/applications?limit=2",
            Some(&applicant_token),
            None,
        )
        .await;
    let statuses: Vec<_> = mine["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["approved", "withdrawn"]);
    let cursor = mine["nextCursor"].as_str().unwrap().to_owned();
    let (_, _, rest) = h
        .call(
            Method::GET,
            &format!("/api/v1/applications?limit=2&cursor={cursor}"),
            Some(&applicant_token),
            None,
        )
        .await;
    assert_eq!(rest["items"][0]["status"], "denied");
    assert_eq!(rest["nextCursor"], Value::Null);

    let (_, _, audit) = h
        .call(
            Method::GET,
            &format!("{base}/audit?limit=100"),
            Some(&owner),
            None,
        )
        .await;
    let actions: Vec<_> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["action"].as_str().unwrap())
        .collect();
    for action in [
        "recruitment.update",
        "application.deny",
        "application.approve",
        "member.join",
    ] {
        assert!(actions.contains(&action), "{action} in {actions:?}");
    }
    // Suspended communities are not discoverable.
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/communities/{id}/suspend"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!discover(&other_token, "").await.contains(&id));

    h.cleanup().await;
}

// ---- Steam sign-in ----

/// A stand-in for Steam's OpenID provider: confirms assertions whose
/// signature is `good-signature`, and can be made to fail.
#[derive(Clone, Default)]
struct FakeSteam {
    /// Every `check_authentication` body received.
    bodies: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    down: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

async fn fake_steam_check(
    axum::extract::State(steam): axum::extract::State<FakeSteam>,
    body: String,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    steam.bodies.lock().unwrap().push(body.clone());
    if steam.down.load(std::sync::atomic::Ordering::SeqCst) {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    let pairs: std::collections::HashMap<String, String> =
        reqwest::Url::parse(&format!("http://x/?{body}"))
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
    let valid = pairs.get("openid.mode").map(String::as_str) == Some("check_authentication")
        && pairs.get("openid.sig").map(String::as_str) == Some("good-signature");
    format!("ns:http://specs.openid.net/auth/2.0\nis_valid:{valid}\n").into_response()
}

async fn fake_steam() -> (reqwest::Url, FakeSteam) {
    let steam = FakeSteam::default();
    let app = Router::new()
        .route("/openid/login", axum::routing::post(fake_steam_check))
        .with_state(steam.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        reqwest::Url::parse(&format!("http://{address}/openid/login")).unwrap(),
        steam,
    )
}

/// What Steam would redirect the browser to after signing in `steam_id`,
/// for the sign-in address `start` returned.
fn steam_assertion(
    sign_in_url: &str,
    endpoint: &reqwest::Url,
    steam_id: &str,
    sig: &str,
) -> String {
    let url = reqwest::Url::parse(sign_in_url).unwrap();
    let return_to = url
        .query_pairs()
        .find(|(key, _)| key == "openid.return_to")
        .unwrap()
        .1
        .into_owned();
    let claimed = format!("https://steamcommunity.com/openid/id/{steam_id}");
    let mut reply = reqwest::Url::parse(&return_to).unwrap();
    reply
        .query_pairs_mut()
        .append_pair("openid.ns", "http://specs.openid.net/auth/2.0")
        .append_pair("openid.mode", "id_res")
        .append_pair("openid.op_endpoint", endpoint.as_str())
        .append_pair("openid.claimed_id", &claimed)
        .append_pair("openid.identity", &claimed)
        .append_pair("openid.return_to", &return_to)
        .append_pair("openid.response_nonce", "2026-12-03T10:00:00Zunique")
        .append_pair("openid.assoc_handle", "1234567890")
        .append_pair(
            "openid.signed",
            "signed,op_endpoint,claimed_id,identity,return_to,response_nonce,assoc_handle",
        )
        .append_pair("openid.sig", sig);
    reply.query().unwrap().to_owned()
}

impl Harness {
    /// Starts a sign-in from `client` and returns Steam's address.
    async fn steam_start(&self, client: &str) -> String {
        let (status, body) = self
            .call_from(
                client,
                Method::POST,
                "/api/v1/auth/steam/start",
                None,
                json!({ "returnTo": "http://127.0.0.1:53682/steam" }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["url"].as_str().unwrap().to_owned()
    }

    async fn steam_verify(&self, client: &str, assertion: &str) -> (StatusCode, Value) {
        self.call_from(
            client,
            Method::POST,
            "/api/v1/auth/steam/verify",
            None,
            json!({ "assertion": assertion }),
        )
        .await
    }

    /// A full trip through the fake Steam; returns the ticket and `linked`.
    async fn steam_ticket(
        &self,
        client: &str,
        endpoint: &reqwest::Url,
        steam_id: &str,
    ) -> (String, bool) {
        let url = self.steam_start(client).await;
        let (status, body) = self
            .steam_verify(
                client,
                &steam_assertion(&url, endpoint, steam_id, "good-signature"),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        (
            body["ticket"].as_str().unwrap().to_owned(),
            body["linked"].as_bool().unwrap(),
        )
    }
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn steam_sign_in() {
    let _serial = serial().await;
    let (endpoint, steam) = fake_steam().await;
    let mut h = Harness::build([127, 0, 1, 30], "127.0.0.0/8", Some(endpoint.clone())).await;
    let (_, admin) = h.account("steam_admin", true).await;
    let (member_id, member) = h.account("steam_member", false).await;
    let admin_token = h.login(&admin).await;
    let member_token = h.login(&member).await;
    // A SteamID unique to this run.
    let steam_id = format!("7656119{:010}", Uuid::now_v7().as_u128() % 10_000_000_000);
    let other_steam_id = format!(
        "7656119{:010}",
        (Uuid::now_v7().as_u128() + 1) % 10_000_000_000
    );
    let client = |n: u8| format!("127.0.30.{n}");

    // Without MUSTER_PUBLIC_URL, Steam cannot be turned on.
    let mut plain = Harness::new([127, 0, 1, 31]).await;
    let (_, plain_admin) = plain.account("steam_plain", true).await;
    let plain_token = plain.login(&plain_admin).await;
    let (status, _, body) = plain
        .call(
            Method::PUT,
            "/api/v1/admin/sign-in",
            Some(&plain_token),
            Some(json!({ "steam": true })),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    plain.cleanup().await;

    // Off by default.
    let (_, _, caps) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert_eq!(caps["signIn"], json!({ "steam": false, "keys": true }));
    let (status, body) = h
        .call_from(
            &client(1),
            Method::POST,
            "/api/v1/auth/steam/start",
            None,
            json!({ "returnTo": "http://127.0.0.1:53682/steam" }),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::FORBIDDEN,
        "steam_sign_in_disabled",
    );

    // Only instance administrators turn it on, and it is audited.
    let (status, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/admin/sign-in",
            Some(&member_token),
            Some(json!({ "steam": true })),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/admin/sign-in",
            Some(&admin_token),
            Some(json!({ "steam": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, _, caps) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert_eq!(caps["signIn"], json!({ "steam": true, "keys": true }));
    assert!(
        caps["features"]
            .as_array()
            .unwrap()
            .contains(&json!("auth.steam"))
    );
    let (_, _, audit) = h
        .call(
            Method::GET,
            "/api/v1/admin/audit?limit=1",
            Some(&admin_token),
            None,
        )
        .await;
    assert_eq!(audit["items"][0]["action"], "instance.sign_in.update");

    // Only loopback return addresses.
    for bad in [
        "https://evil.example/cb",
        "http://localhost:53682/",
        "http://127.0.0.1/cb",
    ] {
        let (status, body) = h
            .call_from(
                &client(1),
                Method::POST,
                "/api/v1/auth/steam/start",
                None,
                json!({ "returnTo": bad }),
            )
            .await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }

    // Steam's signature is checked by Steam, at the configured endpoint only,
    // and each attempt is checked once. The return address names this
    // server, which clients check so another server cannot relay it.
    let url = h.steam_start(&client(2)).await;
    assert!(url.starts_with(endpoint.as_str()), "{url}");
    let return_to = reqwest::Url::parse(&url)
        .unwrap()
        .query_pairs()
        .find(|(key, _)| key == "openid.return_to")
        .unwrap()
        .1
        .into_owned();
    let named: Vec<(String, String)> = reqwest::Url::parse(&return_to)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect();
    assert_eq!(named[0], ("muster_server".into(), STEAM_TEST_ORIGIN.into()));
    assert_eq!(named[1].0, "muster_state");
    let (status, body) = h
        .steam_verify(
            &client(2),
            &steam_assertion(&url, &endpoint, &steam_id, "forged"),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "steam_verification_failed",
    );
    let last = steam.bodies.lock().unwrap().last().cloned().unwrap();
    assert!(last.contains("openid.mode=check_authentication"), "{last}");
    let (status, body) = h
        .steam_verify(
            &client(2),
            &steam_assertion(&url, &endpoint, &steam_id, "good-signature"),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_steam_ticket",
    );

    // An assertion naming another provider is refused before Steam is asked.
    let url = h.steam_start(&client(3)).await;
    let asked = steam.bodies.lock().unwrap().len();
    let evil = reqwest::Url::parse("https://evil.example/openid/login").unwrap();
    let (status, body) = h
        .steam_verify(
            &client(3),
            &steam_assertion(&url, &evil, &steam_id, "good-signature"),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "steam_verification_failed",
    );
    assert_eq!(steam.bodies.lock().unwrap().len(), asked);

    // Steam unreachable.
    let url = h.steam_start(&client(4)).await;
    steam.down.store(true, std::sync::atomic::Ordering::SeqCst);
    let (status, body) = h
        .steam_verify(
            &client(4),
            &steam_assertion(&url, &endpoint, &steam_id, "good-signature"),
        )
        .await;
    steam.down.store(false, std::sync::atomic::Ordering::SeqCst);
    assert_error(
        status,
        &body,
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
    );

    // Expired attempts are refused.
    let url = h.steam_start(&client(5)).await;
    sqlx::query("UPDATE steam_sign_ins SET expires_at = now() - interval '1 second' WHERE checked_at IS NULL")
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, body) = h
        .steam_verify(
            &client(5),
            &steam_assertion(&url, &endpoint, &steam_id, "good-signature"),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_steam_ticket",
    );

    // A new Steam identity: not linked. A failed use leaves the ticket usable.
    let (ticket, linked) = h.steam_ticket(&client(6), &endpoint, &steam_id).await;
    assert!(!linked);
    let (status, body) = h
        .call_from(
            &client(6),
            Method::POST,
            "/api/v1/auth/steam/login",
            None,
            json!({ "ticket": ticket }),
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "steam_not_linked");
    let register = |ticket: &str, username: &str| json!({ "ticket": ticket, "username": username, "displayName": "Steam Player" });
    let (status, body) = h
        .call_from(
            &client(6),
            Method::POST,
            "/api/v1/auth/steam/register",
            None,
            register(&ticket, "steam_player"),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["inviteCode"].is_string(), "{body}");

    // Registering under an open policy signs in at once, with no password.
    h.set_policy(&admin_token, "open").await;
    let username = format!("steam_{}", &Uuid::now_v7().simple().to_string()[20..]);
    let (status, body) = h
        .call_from(
            &client(6),
            Method::POST,
            "/api/v1/auth/steam/register",
            None,
            register(&ticket, &username),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "active");
    let player: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    h.users.push(player);
    let player_token = body["accessToken"].as_str().unwrap().to_owned();
    let (status, _, me) = h
        .call(Method::GET, "/api/v1/auth/me", Some(&player_token), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["username"], username.as_str());
    let (status, _, identity) = h
        .call(
            Method::GET,
            "/api/v1/account/steam",
            Some(&player_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        identity["steamId"],
        steam_id.as_str(),
        "a string, not a number"
    );
    let (status, body) = h
        .call_from(
            &client(6),
            Method::POST,
            "/api/v1/auth/steam/register",
            None,
            register(&ticket, "steam_again"),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_steam_ticket",
    );
    let (status, _) = h.try_login(&username, PASSWORD, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "no password yet");

    // Steam is the only way in, so it cannot be unlinked.
    let (status, body) = h
        .call_from(
            &client(6),
            Method::POST,
            "/api/v1/account/steam/unlink",
            Some(&player_token),
            json!({ "currentPassword": PASSWORD }),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // Signing in again through Steam.
    let (ticket, linked) = h.steam_ticket(&client(7), &endpoint, &steam_id).await;
    assert!(linked);
    let (status, body) = h
        .call_from(
            &client(7),
            Method::POST,
            "/api/v1/auth/steam/login",
            None,
            json!({ "ticket": ticket }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["accessToken"].is_string());
    let (status, body) = h
        .call_from(
            &client(7),
            Method::POST,
            "/api/v1/auth/steam/register",
            None,
            register(
                &h.steam_ticket(&client(7), &endpoint, &steam_id).await.0,
                "steam_dupe",
            ),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // Recovery: a Steam ticket sets the password and signs out every session.
    let (ticket, _) = h.steam_ticket(&client(8), &endpoint, &steam_id).await;
    let (status, body) = h
        .call_from(
            &client(8),
            Method::POST,
            "/api/v1/auth/steam/password",
            None,
            json!({ "ticket": ticket, "newPassword": "short" }),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = h
        .call_from(
            &client(8),
            Method::POST,
            "/api/v1/auth/steam/password",
            None,
            json!({ "ticket": ticket, "newPassword": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, _) = h
        .call(Method::GET, "/api/v1/auth/me", Some(&player_token), None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "sessions revoked");
    let player_token = h.login(&username).await;

    // Unlinking needs the current password.
    let unlink = |password: Option<&str>| json!({ "currentPassword": password });
    for (password, field) in [
        (None, "currentPassword"),
        (Some("wrong password!"), "currentPassword"),
    ] {
        let (status, body) = h
            .call_from(
                &client(9),
                Method::POST,
                "/api/v1/account/steam/unlink",
                Some(&player_token),
                unlink(password),
            )
            .await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
        assert!(body["fields"][field].is_string());
    }
    let (status, body) = h
        .call_from(
            &client(9),
            Method::POST,
            "/api/v1/account/steam/unlink",
            Some(&player_token),
            unlink(Some(PASSWORD)),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, _) = h
        .call(
            Method::GET,
            "/api/v1/account/steam",
            Some(&player_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Linking Steam to an existing account needs its password.
    let (ticket, linked) = h.steam_ticket(&client(10), &endpoint, &steam_id).await;
    assert!(!linked);
    let link = |ticket: &str, password: Option<&str>| json!({ "ticket": ticket, "currentPassword": password });
    let (status, body) = h
        .call_from(
            &client(10),
            Method::POST,
            "/api/v1/account/steam",
            Some(&member_token),
            link(&ticket, None),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = h
        .call_from(
            &client(10),
            Method::POST,
            "/api/v1/account/steam",
            Some(&member_token),
            link(&ticket, Some(PASSWORD)),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["steamId"], steam_id.as_str());
    let linked_to: Uuid =
        sqlx::query_scalar("SELECT user_id FROM user_steam_identities WHERE steam_id = $1::bigint")
            .bind(&steam_id)
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!(linked_to, member_id);
    // The same Steam account cannot be linked twice.
    let (ticket, _) = h.steam_ticket(&client(11), &endpoint, &steam_id).await;
    let (status, body) = h
        .call_from(
            &client(11),
            Method::POST,
            "/api/v1/account/steam",
            Some(&player_token),
            link(&ticket, Some(PASSWORD)),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // Under an application policy, a Steam registration waits for approval.
    h.set_policy(&admin_token, "application").await;
    let (ticket, _) = h
        .steam_ticket(&client(12), &endpoint, &other_steam_id)
        .await;
    let pending_name = format!("steam_{}", &Uuid::now_v7().simple().to_string()[20..]);
    let (status, body) = h
        .call_from(
            &client(12),
            Method::POST,
            "/api/v1/auth/steam/register",
            None,
            register(&ticket, &pending_name),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "pending");
    assert!(body.get("accessToken").is_none());
    h.users.push(body["id"].as_str().unwrap().parse().unwrap());
    let (ticket, _) = h
        .steam_ticket(&client(13), &endpoint, &other_steam_id)
        .await;
    let (status, body) = h
        .call_from(
            &client(13),
            Method::POST,
            "/api/v1/auth/steam/login",
            None,
            json!({ "ticket": ticket }),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "account_pending");

    // Setting a password with a dead ticket is refused before any password
    // is hashed: with every hashing slot taken, the answer is still about
    // the ticket, not "busy".
    let dead = json!({ "ticket": "0".repeat(32), "newPassword": PASSWORD });
    let slots: Vec<_> = std::iter::from_fn(muster_server::auth::try_hash_slot).collect();
    assert_eq!(slots.len(), 4, "all hashing slots held");
    let (status, body) = h
        .call_from(
            &client(15),
            Method::POST,
            "/api/v1/auth/steam/password",
            None,
            dead.clone(),
        )
        .await;
    drop(slots);
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_steam_ticket",
    );
    // It also counts against the per-client credential limit.
    let mut limited = false;
    for _ in 0..11 {
        let (status, body) = h
            .call_from(
                &client(15),
                Method::POST,
                "/api/v1/auth/steam/password",
                None,
                dead.clone(),
            )
            .await;
        if status == StatusCode::TOO_MANY_REQUESTS {
            limited = true;
            break;
        }
        assert_error(
            status,
            &body,
            StatusCode::UNAUTHORIZED,
            "invalid_steam_ticket",
        );
    }
    assert!(limited, "password route must be rate limited");

    // Turning Steam off stops sign-ins with tickets already issued.
    let (ticket, _) = h.steam_ticket(&client(14), &endpoint, &steam_id).await;
    h.call(
        Method::PUT,
        "/api/v1/admin/sign-in",
        Some(&admin_token),
        Some(json!({ "steam": false })),
    )
    .await;
    let (status, body) = h
        .call_from(
            &client(14),
            Method::POST,
            "/api/v1/auth/steam/login",
            None,
            json!({ "ticket": ticket }),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::FORBIDDEN,
        "steam_sign_in_disabled",
    );

    h.cleanup().await;
}

// ---- Identity keys ----

fn new_signing_key() -> ed25519_dalek::SigningKey {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).unwrap();
    ed25519_dalek::SigningKey::from_bytes(&seed)
}

fn public_key(key: &ed25519_dalek::SigningKey) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes())
}

/// A client's signature over `challenge` for the server at `origin`.
fn sign_challenge(key: &ed25519_dalek::SigningKey, origin: &str, challenge: &str) -> Value {
    use base64::Engine;
    use ed25519_dalek::Signer;
    let signature = key.sign(muster_server::keys::signed_message(origin, challenge).as_bytes());
    json!({
        "publicKey": public_key(key),
        "challenge": challenge,
        "signature": base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(signature.to_bytes()),
    })
}

impl Harness {
    async fn key_challenge(&self, client: &str) -> String {
        let (status, body) = self
            .call_from(
                client,
                Method::POST,
                "/api/v1/auth/key/challenge",
                None,
                json!({}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert_eq!(body["expiresIn"], 120);
        body["challenge"].as_str().unwrap().to_owned()
    }

    /// A fresh challenge signed by `key` for this server.
    async fn key_signed(&self, client: &str, key: &ed25519_dalek::SigningKey) -> Value {
        let challenge = self.key_challenge(client).await;
        sign_challenge(key, STEAM_TEST_ORIGIN, &challenge)
    }
}

/// Merges JSON objects.
fn with(mut base: Value, extra: Value) -> Value {
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn identity_keys() {
    let _serial = serial().await;
    let (endpoint, _steam) = fake_steam().await;
    let mut h = Harness::build([127, 0, 1, 40], "127.0.0.0/8", Some(endpoint.clone())).await;
    let (_, admin) = h.account("keys_admin", true).await;
    let admin_token = h.login(&admin).await;
    // Spread requests over client addresses to stay under the per-client limits.
    let mut next = 0u8;
    let mut client = || {
        next += 1;
        format!("127.0.40.{next}")
    };

    // Without MUSTER_PUBLIC_URL there is no key sign-in.
    let plain = Harness::new([127, 0, 1, 41]).await;
    let (status, _, body) = plain
        .call(
            Method::POST,
            "/api/v1/auth/key/challenge",
            None,
            Some(json!({})),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::FORBIDDEN,
        "key_sign_in_unavailable",
    );
    let (_, _, caps) = plain
        .call(Method::GET, "/api/capabilities", None, None)
        .await;
    assert_eq!(caps["signIn"]["keys"], false);
    plain.cleanup().await;
    let (_, _, caps) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert_eq!(caps["signIn"]["keys"], true);
    assert!(
        caps["features"]
            .as_array()
            .unwrap()
            .contains(&json!("auth.keys"))
    );

    // An unknown key: login says so without spending the challenge, so the
    // same signature can register.
    let key_a = new_signing_key();
    let signed_a = h.key_signed(&client(), &key_a).await;
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/auth/key/login",
            None,
            signed_a.clone(),
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "key_not_registered");
    let username = format!("key_{}", &Uuid::now_v7().simple().to_string()[20..]);
    let register = |signed: &Value, name: &str| {
        with(
            signed.clone(),
            json!({ "username": name, "displayName": "Key Player", "label": "Desktop" }),
        )
    };
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/auth/key/register",
            None,
            register(&signed_a, &username),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["inviteCode"].is_string(), "{body}");
    h.set_policy(&admin_token, "open").await;
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/auth/key/register",
            None,
            register(&signed_a, &username),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "active");
    h.users.push(body["id"].as_str().unwrap().parse().unwrap());
    let token = body["accessToken"].as_str().unwrap().to_owned();
    let (status, _, me) = h
        .call(Method::GET, "/api/v1/auth/me", Some(&token), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["username"], username.as_str());

    // A challenge is spent once, and a signature names this server only.
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/auth/key/login",
            None,
            signed_a.clone(),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_key_challenge",
    );
    let challenge = h.key_challenge(&client()).await;
    let relayed = sign_challenge(&key_a, "https://other.example", &challenge);
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/auth/key/login",
            None,
            relayed,
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_key_signature",
    );
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/auth/key/login",
            None,
            sign_challenge(&new_signing_key(), STEAM_TEST_ORIGIN, &challenge),
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "key_not_registered");
    // Expired challenges are refused.
    let challenge = h.key_challenge(&client()).await;
    sqlx::query(
        "UPDATE key_challenges SET expires_at = now() - interval '1 second' WHERE used_at IS NULL",
    )
    .execute(&h.pool)
    .await
    .unwrap();
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/auth/key/login",
            None,
            sign_challenge(&key_a, STEAM_TEST_ORIGIN, &challenge),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_key_challenge",
    );

    // Signing in, and the key list.
    let signed = h.key_signed(&client(), &key_a).await;
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/auth/key/login",
            None,
            signed,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token = body["accessToken"].as_str().unwrap().to_owned();
    let (_, _, keys) = h
        .call(Method::GET, "/api/v1/account/keys", Some(&token), None)
        .await;
    assert_eq!(keys.as_array().unwrap().len(), 1, "{keys}");
    assert_eq!(keys[0]["publicKey"], public_key(&key_a).as_str());
    assert_eq!(keys[0]["label"], "Desktop");
    assert!(keys[0]["lastUsedAt"].is_string());
    let key_a_id = keys[0]["id"].as_str().unwrap().to_owned();

    // Adding a key needs the new key's signature and a confirmation by an
    // existing one; a session alone is not enough.
    let key_b = new_signing_key();
    let new_b = h.key_signed(&client(), &key_b).await;
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/account/keys",
            Some(&token),
            json!({ "key": new_b, "label": "Laptop" }),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["currentPassword"].is_string());
    // A password on an account without one is a field error, not a 401
    // that would sign the client out.
    for (path, body) in [
        (
            "/api/v1/account/keys",
            json!({ "key": h.key_signed(&client(), &key_b).await, "label": "Laptop", "currentPassword": "guess" }),
        ),
        (
            "/api/v1/auth/password",
            json!({ "currentPassword": "guess", "newPassword": "a new passphrase here" }),
        ),
        (
            "/api/v1/auth/2fa/totp/enable",
            json!({ "currentPassword": "guess", "code": "000000" }),
        ),
    ] {
        let (status, body) = h
            .call_from(&client(), Method::POST, path, Some(&token), body)
            .await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
        assert_eq!(
            body["fields"]["currentPassword"], "This account has no password",
            "{path}"
        );
    }
    let stranger = h.key_signed(&client(), &new_signing_key()).await;
    let new_b = h.key_signed(&client(), &key_b).await;
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/account/keys",
            Some(&token),
            json!({ "key": new_b, "label": "Laptop", "keyProof": stranger }),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let new_b = h.key_signed(&client(), &key_b).await;
    let proof = h.key_signed(&client(), &key_a).await;
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/account/keys",
            Some(&token),
            json!({ "key": new_b, "label": "Laptop", "keyProof": proof }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let key_b_id = body["id"].as_str().unwrap().to_owned();
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/auth/key/login",
            None,
            h.key_signed(&client(), &key_b).await,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Removing keys: confirmed, and never the last way in.
    let remove = |id: &str| format!("/api/v1/account/keys/{id}/remove");
    let proof = h.key_signed(&client(), &key_a).await;
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            &remove(&key_b_id),
            Some(&token),
            json!({ "keyProof": proof }),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let proof = h.key_signed(&client(), &key_a).await;
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            &remove(&key_a_id),
            Some(&token),
            json!({ "keyProof": proof }),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // Steam: link with a key confirmation, then recover with a new key after
    // "losing" the old one.
    h.call(
        Method::PUT,
        "/api/v1/admin/sign-in",
        Some(&admin_token),
        Some(json!({ "steam": true })),
    )
    .await;
    let steam_id = format!("7656119{:010}", Uuid::now_v7().as_u128() % 10_000_000_000);
    let (ticket, _) = h.steam_ticket(&client(), &endpoint, &steam_id).await;
    let proof = h.key_signed(&client(), &key_a).await;
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/account/steam",
            Some(&token),
            json!({ "ticket": ticket, "keyProof": proof }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let key_d = new_signing_key();
    let (ticket, linked) = h.steam_ticket(&client(), &endpoint, &steam_id).await;
    assert!(linked);
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/auth/steam/key",
            None,
            json!({ "ticket": ticket, "key": h.key_signed(&client(), &key_d).await, "label": "New PC" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let recovered = body["accessToken"].as_str().unwrap().to_owned();
    let (_, _, keys) = h
        .call(Method::GET, "/api/v1/account/keys", Some(&recovered), None)
        .await;
    assert_eq!(keys.as_array().unwrap().len(), 2, "{keys}");
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/auth/key/login",
            None,
            h.key_signed(&client(), &key_d).await,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // With keys left, Steam can be unlinked; and with Steam linked, a key
    // could be removed: neither is the last way in.
    let proof = h.key_signed(&client(), &key_d).await;
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/account/steam/unlink",
            Some(&recovered),
            json!({ "keyProof": proof }),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // At most ten keys per account.
    let owner: Uuid = sqlx::query_scalar("SELECT user_id FROM user_keys WHERE id = $1::uuid")
        .bind(&key_a_id)
        .fetch_one(&h.pool)
        .await
        .unwrap();
    for _ in 0..8 {
        sqlx::query("INSERT INTO user_keys (id, user_id, public_key) VALUES ($1, $2, $3)")
            .bind(Uuid::now_v7())
            .bind(owner)
            .bind(new_signing_key().verifying_key().as_bytes().to_vec())
            .execute(&h.pool)
            .await
            .unwrap();
    }
    let proof = h.key_signed(&client(), &key_a).await;
    let new_e = h.key_signed(&client(), &new_signing_key()).await;
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/account/keys",
            Some(&recovered),
            json!({ "key": new_e, "keyProof": proof }),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // Under an application policy, a key registration waits for approval.
    h.set_policy(&admin_token, "application").await;
    let key_p = new_signing_key();
    let pending_name = format!("key_{}", &Uuid::now_v7().simple().to_string()[20..]);
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/auth/key/register",
            None,
            register(&h.key_signed(&client(), &key_p).await, &pending_name),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "pending");
    assert!(body.get("accessToken").is_none());
    h.users.push(body["id"].as_str().unwrap().parse().unwrap());
    let (status, body) = h
        .call_from(
            &client(),
            Method::POST,
            "/api/v1/auth/key/login",
            None,
            h.key_signed(&client(), &key_p).await,
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "account_pending");

    h.cleanup().await;
}

// ---- Realtime ----

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Serves the harness's app over TCP, for WebSocket clients.
async fn serve_app(h: &Harness) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = h.app.clone();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    address
}

async fn socket(address: SocketAddr) -> Socket {
    tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime"))
        .await
        .unwrap()
        .0
}

async fn send_text(socket: &mut Socket, text: String) {
    use futures_util::SinkExt;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(text.into()))
        .await
        .unwrap();
}

/// The next event, skipping pings; panics after five seconds.
async fn next_event(socket: &mut Socket) -> Value {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message;
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), socket.next())
            .await
            .expect("an event within five seconds")
            .expect("socket open")
            .expect("valid frame");
        match frame {
            Message::Text(text) => return serde_json::from_str(&text).unwrap(),
            Message::Ping(_) | Message::Pong(_) => continue,
            other => panic!("expected an event, got {other:?}"),
        }
    }
}

/// Asserts nothing arrives for a short while.
async fn quiet(socket: &mut Socket) {
    use futures_util::StreamExt;
    let got = tokio::time::timeout(std::time::Duration::from_millis(300), socket.next()).await;
    assert!(got.is_err(), "expected no event, got {got:?}");
}

/// Discards whatever is queued, until nothing arrives for a short while.
async fn drain(socket: &mut Socket) {
    use futures_util::StreamExt;
    while let Ok(Some(_)) =
        tokio::time::timeout(std::time::Duration::from_millis(300), socket.next()).await
    {}
}

/// The close code the server ends the connection with.
async fn close_code(socket: &mut Socket) -> u16 {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message;
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), socket.next())
            .await
            .expect("closed within five seconds");
        match frame {
            Some(Ok(Message::Close(Some(close)))) => return close.code.into(),
            Some(Ok(Message::Text(_) | Message::Ping(_) | Message::Pong(_))) => continue,
            other => panic!("expected a close frame, got {other:?}"),
        }
    }
}

/// A signed-in socket, past its `ready` frame.
async fn signed_in_socket(address: SocketAddr, token: &str) -> (Socket, Value) {
    let mut ws = socket(address).await;
    send_text(
        &mut ws,
        json!({ "type": "auth", "token": token }).to_string(),
    )
    .await;
    let ready = next_event(&mut ws).await;
    assert_eq!(ready["type"], "ready", "{ready}");
    (ws, ready)
}

/// A session revoked while its socket waits to join (a media close holds
/// the user's return) is refused with `4001` and gets nothing else.
#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn realtime_revoked_while_waiting_gets_nothing() {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message;
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 120]).await;
    let (user, name) = h.account("rt_wait", false).await;
    let token = h.login(&name).await;
    let address = serve_app(&h).await;
    let (first, _) = signed_in_socket(address, &token).await;
    drop(first);
    // Gone: hold their return, as closing their media does.
    let mut held = None;
    for _ in 0..100 {
        held = h.state.hold_return(user);
        if held.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let held = held.expect("gone");
    let mut ws = socket(address).await;
    send_text(
        &mut ws,
        json!({ "type": "auth", "token": token }).to_string(),
    )
    .await;
    // Authenticated, now waiting to join; then the session is revoked.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    muster_server::auth::revoke_session(&h.pool, &token)
        .await
        .unwrap();
    drop(held);
    let frame = loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next())
            .await
            .expect("a frame within five seconds");
        match frame {
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            other => break other,
        }
    };
    match frame {
        Some(Ok(Message::Close(Some(close)))) => assert_eq!(u16::from(close.code), 4001),
        other => panic!("expected a 4001 close and nothing before it, got {other:?}"),
    }
    h.cleanup().await;
}

/// A revocation wins over events queued before it: once a live socket is
/// closed, not one more event goes out, only the `4001` close. The events
/// and the close are queued before the server's task runs again (one
/// thread), several times over, as the old order was a coin toss.
#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn realtime_revocation_wins_over_queued_events() {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message;
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 121]).await;
    let (user, name) = h.account("rt_queued", false).await;
    let token = h.login(&name).await;
    let address = serve_app(&h).await;
    let events: Vec<Value> = (0..5)
        .map(|n| json!({ "type": "test.event", "n": n }))
        .collect();
    for round in 0..8 {
        let (mut ws, _) = signed_in_socket(address, &token).await;
        h.state.queue_then_close(user, &events);
        let frame = loop {
            let frame = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next())
                .await
                .expect("a frame within five seconds");
            match frame {
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                other => break other,
            }
        };
        match frame {
            Some(Ok(Message::Close(Some(close)))) => {
                assert_eq!(u16::from(close.code), 4001, "round {round}")
            }
            other => panic!("round {round}: expected only a 4001 close, got {other:?}"),
        }
    }
    h.cleanup().await;
}

fn presence_event(user: &Uuid, presence: &str) -> Value {
    json!({ "type": "presence.changed", "userId": user, "presence": presence })
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn realtime_presence() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 50]).await;
    let (_, admin) = h.account("rt_admin", true).await;
    let (alice_id, alice) = h.account("rt_alice", false).await;
    let (bob_id, bob) = h.account("rt_bob", false).await;
    let (carol_id, carol) = h.account("rt_carol", false).await;
    let admin_token = h.login(&admin).await;
    let alice_token = h.login(&alice).await;
    let bob_token = h.login(&bob).await;
    let carol_token = h.login(&carol).await;
    let address = serve_app(&h).await;

    // Alice and Bob share a community; Carol shares none with them.
    let unit = community(&h, &alice_token, "Realtime Unit").await;
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("/api/v1/communities/{unit}/invites"),
            Some(&alice_token),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&bob_token),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Authentication: the first frame, with a valid session.
    let mut ws = socket(address).await;
    send_text(
        &mut ws,
        json!({ "type": "auth", "token": "0".repeat(64) }).to_string(),
    )
    .await;
    assert_eq!(close_code(&mut ws).await, 4001);
    let mut ws = socket(address).await;
    send_text(&mut ws, json!({ "type": "hello" }).to_string()).await;
    assert_eq!(close_code(&mut ws).await, 4001);

    let (mut bob_ws, ready) = signed_in_socket(address, &bob_token).await;
    assert_eq!(ready["userId"], bob_id.to_string());
    assert_eq!(ready["presence"], "online");
    let (mut carol_ws, _) = signed_in_socket(address, &carol_token).await;

    // Alice comes online: Bob is told, Carol is not.
    let (mut alice_ws, _) = signed_in_socket(address, &alice_token).await;
    assert_eq!(
        next_event(&mut bob_ws).await,
        presence_event(&alice_id, "online")
    );
    // Her own `ready` frame already gave her status.
    quiet(&mut alice_ws).await;
    quiet(&mut carol_ws).await;

    // The community's presence, for members only.
    let presence = format!("/api/v1/communities/{unit}/presence");
    let (status, _, body) = h.call(Method::GET, &presence, Some(&bob_token), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut items = body["items"].as_array().unwrap().clone();
    items.sort_by_key(|item| item["userId"].as_str().unwrap().to_owned());
    let mut expected = vec![
        json!({ "userId": alice_id, "presence": "online" }),
        json!({ "userId": bob_id, "presence": "online" }),
    ];
    expected.sort_by_key(|item| item["userId"].as_str().unwrap().to_owned());
    assert_eq!(items, expected);
    let (status, _, body) = h
        .call(Method::GET, &presence, Some(&carol_token), None)
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Changing status.
    let set = |status: &str| json!({ "presence": status });
    let (status, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/presence",
            Some(&alice_token),
            Some(set("dnd")),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        next_event(&mut bob_ws).await,
        presence_event(&alice_id, "dnd")
    );
    assert_eq!(
        next_event(&mut alice_ws).await,
        presence_event(&alice_id, "dnd")
    );
    let (status, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/presence",
            Some(&alice_token),
            Some(set("offline")),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");

    // Invisible: offline to others, kept across restarts, true to herself.
    h.call(
        Method::PUT,
        "/api/v1/presence",
        Some(&alice_token),
        Some(set("invisible")),
    )
    .await;
    assert_eq!(
        next_event(&mut bob_ws).await,
        presence_event(&alice_id, "offline")
    );
    assert_eq!(
        next_event(&mut alice_ws).await,
        presence_event(&alice_id, "invisible")
    );
    let stored: String = sqlx::query_scalar("SELECT presence FROM users WHERE id = $1")
        .bind(alice_id)
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(stored, "invisible");
    let (_, _, body) = h.call(Method::GET, &presence, Some(&bob_token), None).await;
    assert!(
        !body["items"].to_string().contains(&alice_id.to_string()),
        "invisible users are not listed: {body}"
    );
    let (_, _, body) = h
        .call(Method::GET, &presence, Some(&alice_token), None)
        .await;
    assert!(body["items"].to_string().contains("invisible"), "{body}");
    h.call(
        Method::PUT,
        "/api/v1/presence",
        Some(&alice_token),
        Some(set("online")),
    )
    .await;
    assert_eq!(
        next_event(&mut bob_ws).await,
        presence_event(&alice_id, "online")
    );
    assert_eq!(
        next_event(&mut alice_ws).await,
        presence_event(&alice_id, "online")
    );

    // Leaving: offline once the last connection closes.
    drop(alice_ws);
    assert_eq!(
        next_event(&mut bob_ws).await,
        presence_event(&alice_id, "offline")
    );

    // Revoking the session closes its socket at once.
    let (mut alice_ws, _) = signed_in_socket(address, &alice_token).await;
    assert_eq!(
        next_event(&mut bob_ws).await,
        presence_event(&alice_id, "online")
    );
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/auth/logout",
            Some(&alice_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(close_code(&mut alice_ws).await, 4001);
    assert_eq!(
        next_event(&mut bob_ws).await,
        presence_event(&alice_id, "offline")
    );

    // So does suspending the account.
    let (status, _, body) = h
        .call(
            Method::PATCH,
            &format!("/api/v1/admin/users/{carol_id}"),
            Some(&admin_token),
            Some(json!({ "displayName": "Carol", "email": null, "status": "suspended" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(close_code(&mut carol_ws).await, 4001);

    // At most ten connections per account.
    let mut extra = Vec::new();
    for _ in 1..10 {
        extra.push(signed_in_socket(address, &bob_token).await.0);
    }
    let mut ws = socket(address).await;
    send_text(
        &mut ws,
        json!({ "type": "auth", "token": bob_token }).to_string(),
    )
    .await;
    assert_eq!(close_code(&mut ws).await, 4029);

    // An account that stops being active loses its sockets even when no
    // session was revoked (here: a status change made directly).
    sqlx::query("UPDATE users SET status = 'disabled' WHERE id = $1")
        .bind(bob_id)
        .execute(&h.pool)
        .await
        .unwrap();
    assert_eq!(close_code(&mut bob_ws).await, 4001);
    for mut ws in extra {
        assert_eq!(close_code(&mut ws).await, 4001);
    }

    // One address can open 30 connections a minute.
    let mut refused = None;
    for attempt in 0..31 {
        match tokio_tungstenite::connect_async(format!("ws://{address}/api/v1/realtime")).await {
            Ok(_) => {}
            Err(tokio_tungstenite::tungstenite::Error::Http(response)) => {
                refused = Some((attempt, response.status().as_u16()));
                break;
            }
            Err(error) => panic!("unexpected error: {error}"),
        }
    }
    let (_, status) = refused.expect("the limit refuses a connection");
    assert_eq!(status, 429);

    h.cleanup().await;
}

// ---- Messages ----

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn channel_messages() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 60]).await;
    let (_, owner) = h.account("msg_owner", false).await;
    let (member_id, member) = h.account("msg_member", false).await;
    let (_, outsider) = h.account("msg_outsider", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let outsider = h.login(&outsider).await;
    let address = serve_app(&h).await;

    let unit = community(&h, &owner, "Message Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let general = channel("text", "general").await;
    let news = channel("announcement", "news").await;
    let hidden = channel("text", "staff-room").await;
    let voice = channel("voice", "radio").await;

    let (mut owner_ws, _) = signed_in_socket(address, &owner).await;
    let (mut member_ws, _) = signed_in_socket(address, &member).await;
    let (mut outsider_ws, _) = signed_in_socket(address, &outsider).await;
    // Presence of each other, from connecting: not what this test is about.
    let _ = next_event(&mut owner_ws).await;

    let messages = |channel: &str| format!("/api/v1/channels/{channel}/messages");
    let send = |token: &str, channel: &str, body: Value, key: Option<&str>| {
        let (h, token, path) = (&h, token.to_owned(), messages(channel));
        let key = key.map(str::to_owned);
        async move {
            let mut request = Request::builder()
                .method(Method::POST)
                .uri(&path)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json");
            if let Some(key) = key {
                request = request.header("idempotency-key", key);
            }
            let (status, _, body) = h
                .send(request.body(Body::from(body.to_string())).unwrap())
                .await;
            (status, body)
        }
    };

    // Sending: members of the channel hear it, others do not.
    let (status, hello) = send(&member, &general, json!({ "body": "Hello **unit**" }), None).await;
    assert_eq!(status, StatusCode::CREATED, "{hello}");
    assert_eq!(hello["authorId"], member_id.to_string());
    assert_eq!(hello["markup"], "markdown");
    assert_eq!(hello["editedAt"], Value::Null);
    assert_eq!(hello["threadReplyCount"], 0);
    assert_eq!(hello["pinned"], false);
    assert_eq!(hello["reactions"], json!([]));
    let created = json!({ "type": "message.created", "message": hello });
    assert_eq!(next_event(&mut owner_ws).await, created);
    assert_eq!(next_event(&mut member_ws).await, created);
    quiet(&mut outsider_ws).await;
    let hello_id = hello["id"].as_str().unwrap().to_owned();

    // Retries with the same Idempotency-Key return the original.
    let key = Uuid::now_v7().to_string();
    let (status, first) = send(&member, &general, json!({ "body": "once" }), Some(&key)).await;
    assert_eq!(status, StatusCode::CREATED);
    let _ = next_event(&mut member_ws).await;
    let _ = next_event(&mut owner_ws).await;
    let (status, again) = send(&member, &general, json!({ "body": "once" }), Some(&key)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["id"], first["id"]);
    quiet(&mut member_ws).await;
    let (status, body) = send(&member, &news, json!({ "body": "once" }), Some(&key)).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = send(&owner, &news, json!({ "body": "x" }), Some("not-a-uuid")).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");

    // Validation.
    for bad in [
        json!({ "body": "   " }),
        json!({ "body": "x".repeat(4001) }),
        json!({ "body": "bell \u{7}" }),
        json!({ "body": "x", "markup": "html" }),
    ] {
        let (status, body) = send(&member, &general, bad, None).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }
    // Replies stay in their channel, and count on the parent.
    let (status, reply) = send(
        &owner,
        &general,
        json!({ "body": "Welcome", "replyToId": hello_id }),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{reply}");
    assert_eq!(reply["replyToId"], hello_id.as_str());
    let (status, body) = send(
        &owner,
        &hidden,
        json!({ "body": "x", "replyToId": hello_id }),
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    while next_event(&mut member_ws).await["message"]["id"] != reply["id"] {}

    // Announcements need messages.manage; channels without chat refuse.
    let (status, body) = send(&member, &news, json!({ "body": "hi" }), None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = send(&owner, &news, json!({ "body": "Ops tonight" }), None).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = send(&member, &voice, json!({ "body": "hi" }), None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = send(&outsider, &general, json!({ "body": "hi" }), None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Listing: newest first, paginated, for those who can view.
    let (status, _, page) = h
        .call(
            Method::GET,
            &format!("{}?limit=2", messages(&general)),
            Some(&member),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["items"][0]["id"], reply["id"]);
    assert_eq!(page["items"][1]["id"], first["id"]);
    let cursor = page["nextCursor"].as_str().unwrap();
    let (_, _, rest) = h
        .call(
            Method::GET,
            &format!("{}?limit=2&cursor={cursor}", messages(&general)),
            Some(&member),
            None,
        )
        .await;
    assert_eq!(rest["items"][0]["id"], hello_id.as_str());
    assert_eq!(rest["items"][0]["threadReplyCount"], 1);
    assert_eq!(rest["nextCursor"], Value::Null);
    let (status, _, body) = h
        .call(Method::GET, &messages(&general), Some(&outsider), None)
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Editing: the author only.
    drain(&mut owner_ws).await;
    drain(&mut member_ws).await;
    let message = |id: &str| format!("/api/v1/messages/{id}");
    let (status, _, body) = h
        .call(
            Method::PATCH,
            &message(&hello_id),
            Some(&owner),
            Some(json!({ "body": "hijacked" })),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, edited) = h
        .call(
            Method::PATCH,
            &message(&hello_id),
            Some(&member),
            Some(json!({ "body": "Hello unit" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert!(edited["editedAt"].is_string());
    assert_eq!(
        next_event(&mut owner_ws).await,
        json!({ "type": "message.updated", "message": edited })
    );

    // Pinning needs messages.manage.
    let pin = |id: &str| format!("/api/v1/messages/{id}/pin");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &pin(&hello_id),
            Some(&member),
            Some(json!({ "pinned": true })),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, pinned) = h
        .call(
            Method::PUT,
            &pin(&hello_id),
            Some(&owner),
            Some(json!({ "pinned": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{pinned}");
    assert_eq!(pinned["pinned"], true);

    // Deleting: the author, or messages.manage.
    let reply_id = reply["id"].as_str().unwrap();
    let (status, _, body) = h
        .call(Method::DELETE, &message(reply_id), Some(&member), None)
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    drain(&mut member_ws).await;
    drain(&mut owner_ws).await;
    let (status, _, _) = h
        .call(Method::DELETE, &message(&hello_id), Some(&owner), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        next_event(&mut member_ws).await,
        json!({ "type": "message.deleted", "messageId": hello_id, "channelId": general })
    );
    let (_, _, reply_now) = h
        .call(Method::GET, &messages(&general), Some(&member), None)
        .await;
    assert!(!reply_now.to_string().contains(&hello_id));

    // A channel hidden from members: no events, no messages, until a role
    // shows it to them. Event delivery follows the same rules as the API.
    let everyone = role_id(&roles(&h, &owner, &unit).await, "everyone");
    let overrides = format!("{base}/channels/{hidden}/overrides");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &overrides,
            Some(&owner),
            Some(json!({ "roleId": everyone, "deny": ["channels.view"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    drain(&mut owner_ws).await;
    let (status, secret) = send(&owner, &hidden, json!({ "body": "staff only" }), None).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        next_event(&mut owner_ws).await["message"]["id"],
        secret["id"]
    );
    quiet(&mut member_ws).await;
    let (status, _, body) = h
        .call(Method::GET, &messages(&hidden), Some(&member), None)
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (_, _, staff) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner),
            Some(json!({ "name": "Staff", "permissions": [] })),
        )
        .await;
    let staff = staff["id"].as_str().unwrap().to_owned();
    let (status, _, _) = h
        .call(
            Method::PUT,
            &overrides,
            Some(&owner),
            Some(json!({ "roleId": staff, "allow": ["channels.view"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/members/{member_id}/roles/{staff}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, briefing) = send(&owner, &hidden, json!({ "body": "briefing" }), None).await;
    let _ = next_event(&mut owner_ws).await;
    assert_eq!(
        next_event(&mut member_ws).await["message"]["id"],
        briefing["id"]
    );
    let (status, _, _) = h
        .call(Method::GET, &messages(&hidden), Some(&member), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    // The member's own override comes last and wins over the role's allow.
    let (status, _, _) = h
        .call(
            Method::PUT,
            &overrides,
            Some(&owner),
            Some(json!({ "userId": member_id, "deny": ["channels.view"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, after) = send(&owner, &hidden, json!({ "body": "not for you" }), None).await;
    assert_eq!(
        next_event(&mut owner_ws).await["message"]["id"],
        after["id"]
    );
    quiet(&mut member_ws).await;
    let (status, _, _) = h
        .call(Method::GET, &messages(&hidden), Some(&member), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Deleting a channel while one of its messages is edited: the edit
    // waits for the community lock without holding the message, so the
    // deletion completes and the edit finds nothing (no deadlock).
    let (_, _, doomed) = h
        .call(
            Method::POST,
            &format!("{base}/channels"),
            Some(&owner),
            Some(json!({ "type": "text", "name": "doomed" })),
        )
        .await;
    let doomed = doomed["id"].as_str().unwrap().to_owned();
    let (_, last_words) = send(&member, &doomed, json!({ "body": "bye" }), None).await;
    let last_words = last_words["id"].as_str().unwrap().to_owned();
    let unit_id: Uuid = unit.parse().unwrap();
    let doomed_id: Uuid = doomed.parse().unwrap();
    let mut deletion = h.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM communities WHERE id = $1 FOR UPDATE")
        .bind(unit_id)
        .execute(&mut *deletion)
        .await
        .unwrap();
    let last_words_path = message(&last_words);
    let edit = h.call(
        Method::PATCH,
        &last_words_path,
        Some(&member),
        Some(json!({ "body": "edited" })),
    );
    let delete_channel = async move {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        sqlx::query("DELETE FROM channels WHERE id = $1")
            .bind(doomed_id)
            .execute(&mut *deletion)
            .await?;
        deletion.commit().await
    };
    let ((status, _, body), deleted) = tokio::join!(edit, delete_channel);
    deleted.expect("the channel deletion is not aborted");
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Archiving while a send and an edit wait for the community lock: both
    // read the flag after the lock, so both are refused.
    let (_, live) = send(&member, &general, json!({ "body": "before" }), None).await;
    let live_path = message(live["id"].as_str().unwrap());
    let general_id: Uuid = general.parse().unwrap();
    let mut archiving = h.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM communities WHERE id = $1 FOR UPDATE")
        .bind(unit_id)
        .execute(&mut *archiving)
        .await
        .unwrap();
    sqlx::query("UPDATE channels SET archived = true WHERE id = $1")
        .bind(general_id)
        .execute(&mut *archiving)
        .await
        .unwrap();
    let late_send = send(&member, &general, json!({ "body": "too late" }), None);
    let late_edit = h.call(
        Method::PATCH,
        &live_path,
        Some(&member),
        Some(json!({ "body": "too late" })),
    );
    let commit = async move {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        archiving.commit().await
    };
    let ((send_status, send_body), (edit_status, _, edit_body), committed) =
        tokio::join!(late_send, late_edit, commit);
    committed.unwrap();
    assert_error(send_status, &send_body, StatusCode::CONFLICT, "conflict");
    assert_error(edit_status, &edit_body, StatusCode::CONFLICT, "conflict");
    sqlx::query("UPDATE channels SET archived = false WHERE id = $1")
        .bind(general_id)
        .execute(&h.pool)
        .await
        .unwrap();

    // Archived channels take no new messages.
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{general}"),
            Some(&owner),
            Some(json!({ "name": "general", "topic": "", "categoryId": null, "position": 0, "archived": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(&member, &general, json!({ "body": "late" }), None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // At most 20 messages per 10 seconds per account.
    let mut limited = false;
    for n in 0..21 {
        let (status, _) = send(&owner, &news, json!({ "body": format!("spam {n}") }), None).await;
        if status == StatusCode::TOO_MANY_REQUESTS {
            limited = true;
            break;
        }
    }
    assert!(limited, "sending is rate limited");

    h.cleanup().await;
}

/// Every byte of `text` percent-encoded, for a path segment or query value.
fn percent_encoded(text: &str) -> String {
    text.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn message_reactions() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 61]).await;
    let (owner_id, owner) = h.account("react_owner", false).await;
    let (_, member) = h.account("react_member", false).await;
    let (_, outsider) = h.account("react_outsider", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let outsider = h.login(&outsider).await;
    let address = serve_app(&h).await;

    let unit = community(&h, &owner, "Reaction Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, channel) = h
        .call(
            Method::POST,
            &format!("{base}/channels"),
            Some(&owner),
            Some(json!({ "type": "text", "name": "general" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{channel}");
    let general = channel["id"].as_str().unwrap().to_owned();
    let post = |body: &'static str| {
        let (h, owner, general) = (&h, &owner, &general);
        async move {
            let (status, _, message) = h
                .call(
                    Method::POST,
                    &format!("/api/v1/channels/{general}/messages"),
                    Some(owner),
                    Some(json!({ "body": body })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{message}");
            message["id"].as_str().unwrap().parse::<Uuid>().unwrap()
        }
    };
    let react = |method: Method, token: &str, message: Uuid, emoji: &str| {
        let (h, token) = (&h, token.to_owned());
        let path = format!(
            "/api/v1/messages/{message}/reactions/{}",
            percent_encoded(emoji)
        );
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), None).await;
            (status, body)
        }
    };
    let hello = post("hello").await;

    let (mut owner_ws, _) = signed_in_socket(address, &owner).await;
    let (mut member_ws, _) = signed_in_socket(address, &member).await;
    drain(&mut owner_ws).await;
    drain(&mut member_ws).await;

    // Adding: the count is shared, `byMe` is each viewer's own.
    let (status, body) = react(Method::PUT, &member, hello, "🔥").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["reactions"],
        json!([{ "emoji": "🔥", "count": 1, "byMe": true }])
    );
    let event = next_event(&mut member_ws).await;
    assert_eq!(event["type"], "message.updated");
    assert_eq!(event["message"], body);
    let event = next_event(&mut owner_ws).await;
    assert_eq!(
        event["message"]["reactions"],
        json!([{ "emoji": "🔥", "count": 1, "byMe": false }])
    );

    // Adding again changes nothing and says nothing.
    let (status, again) = react(Method::PUT, &member, hello, "🔥").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["reactions"], body["reactions"]);
    quiet(&mut member_ws).await;
    quiet(&mut owner_ws).await;

    // A second reactor; emoji stay in the order they were first added.
    let (status, _) = react(Method::PUT, &owner, hello, "🔥").await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = react(Method::PUT, &owner, hello, "👍🏽").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["reactions"],
        json!([
            { "emoji": "🔥", "count": 2, "byMe": true },
            { "emoji": "👍🏽", "count": 1, "byMe": true },
        ])
    );
    let _ = next_event(&mut member_ws).await;
    let event = next_event(&mut member_ws).await;
    assert_eq!(
        event["message"]["reactions"],
        json!([
            { "emoji": "🔥", "count": 2, "byMe": true },
            { "emoji": "👍🏽", "count": 1, "byMe": false },
        ])
    );
    drain(&mut owner_ws).await;
    let (status, _, page) = h
        .call(
            Method::GET,
            &format!("/api/v1/channels/{general}/messages"),
            Some(&member),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["reactions"], event["message"]["reactions"]);

    // Removing, once.
    let (status, body) = react(Method::DELETE, &member, hello, "🔥").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["reactions"][0],
        json!({ "emoji": "🔥", "count": 1, "byMe": false })
    );
    let _ = next_event(&mut member_ws).await;
    let _ = next_event(&mut owner_ws).await;
    let (status, _) = react(Method::DELETE, &member, hello, "🔥").await;
    assert_eq!(status, StatusCode::OK);
    quiet(&mut member_ws).await;
    quiet(&mut owner_ws).await;

    // One emoji only; hidden messages do not exist.
    for bad in ["o7", "🔥🔥", "🔥 ", "\u{200D}"] {
        let (status, body) = react(Method::PUT, &member, hello, bad).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }
    let (status, body) = react(Method::PUT, &outsider, hello, "🔥").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = react(Method::PUT, &member, Uuid::now_v7(), "🔥").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // At most 20 different emoji; existing ones can still be added.
    let many = post("popular").await;
    for n in 0..20u32 {
        let emoji = char::from_u32(0x1F600 + n).unwrap().to_string();
        sqlx::query(
            "INSERT INTO message_reactions (message_id, user_id, emoji) VALUES ($1, $2, $3)",
        )
        .bind(many)
        .bind(owner_id)
        .bind(emoji)
        .execute(&h.pool)
        .await
        .unwrap();
    }
    let (status, body) = react(Method::PUT, &member, many, "🔥").await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = react(Method::PUT, &member, many, "😀").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["reactions"][0],
        json!({ "emoji": "😀", "count": 2, "byMe": true })
    );

    // Concurrent new emoji cannot pass the limit together.
    for _ in 0..4 {
        let racing = post("race").await;
        for n in 0..19u32 {
            let emoji = char::from_u32(0x1F600 + n).unwrap().to_string();
            sqlx::query(
                "INSERT INTO message_reactions (message_id, user_id, emoji) VALUES ($1, $2, $3)",
            )
            .bind(racing)
            .bind(owner_id)
            .bind(emoji)
            .execute(&h.pool)
            .await
            .unwrap();
        }
        let ((a, _), (b, _)) = tokio::join!(
            react(Method::PUT, &member, racing, "🔥"),
            react(Method::PUT, &owner, racing, "🎉"),
        );
        let mut statuses = [a, b];
        statuses.sort();
        assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
        let kinds: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT emoji) FROM message_reactions WHERE message_id = $1",
        )
        .bind(racing)
        .fetch_one(&h.pool)
        .await
        .unwrap();
        assert_eq!(kinds, 20);
    }
    drain(&mut owner_ws).await;
    drain(&mut member_ws).await;

    // Without messages.react members cannot add, but can still remove theirs.
    let everyone = role_id(&roles(&h, &owner, &unit).await, "everyone");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{general}/overrides"),
            Some(&owner),
            Some(json!({ "roleId": everyone, "deny": ["messages.react"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = react(Method::PUT, &member, hello, "🎉").await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = react(Method::DELETE, &member, many, "😀").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["reactions"][0],
        json!({ "emoji": "😀", "count": 1, "byMe": false })
    );

    // Archived channels take no reactions.
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{general}"),
            Some(&owner),
            Some(json!({ "name": "general", "topic": "", "categoryId": null, "position": 0, "archived": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = react(Method::PUT, &owner, hello, "🎉").await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = react(Method::DELETE, &owner, hello, "🔥").await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    sqlx::query("UPDATE channels SET archived = false WHERE id = $1")
        .bind(general.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();

    // At most 30 reaction changes per 10 seconds per account.
    let mut limited = false;
    for _ in 0..31 {
        let (status, _) = react(Method::DELETE, &member, hello, "🎈").await;
        if status == StatusCode::TOO_MANY_REQUESTS {
            limited = true;
            break;
        }
    }
    assert!(limited, "reacting is rate limited");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn message_search() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 62]).await;
    let (_, owner) = h.account("search_owner", false).await;
    let (_, outsider) = h.account("search_outsider", false).await;
    let owner = h.login(&owner).await;
    let outsider = h.login(&outsider).await;

    let unit = community(&h, &owner, "Search Unit").await;
    let channel = |name: &'static str| {
        let (h, owner, unit) = (&h, &owner, &unit);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("/api/v1/communities/{unit}/channels"),
                    Some(owner),
                    Some(json!({ "type": "text", "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let general = channel("general").await;
    let other = channel("other").await;
    let post = |channel: &str, body: &'static str| {
        let (h, owner, path) = (&h, &owner, format!("/api/v1/channels/{channel}/messages"));
        async move {
            let (status, _, message) = h
                .call(
                    Method::POST,
                    &path,
                    Some(owner),
                    Some(json!({ "body": body })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{message}");
            message["id"].as_str().unwrap().to_owned()
        }
    };
    let tonight = post(&general, "Ops tonight at 2000, bring **comms**").await;
    let raid = post(&general, "Raid on Saturday").await;
    let briefing = post(&general, "ops briefing in voice").await;
    let cafe = post(&general, "Café meetup after").await;
    post(&other, "ops elsewhere").await;

    let search = |token: &str, channel: &str, query: &str, extra: &str| {
        let (h, token) = (&h, token.to_owned());
        let path = format!(
            "/api/v1/channels/{channel}/messages/search?q={}{extra}",
            percent_encoded(query)
        );
        async move {
            let (status, _, body) = h.call(Method::GET, &path, Some(&token), None).await;
            (status, body)
        }
    };
    let ids = |page: &Value| -> Vec<String> {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|message| message["id"].as_str().unwrap().to_owned())
            .collect()
    };

    // Whole words, any case, newest first, only in this channel.
    let (status, page) = search(&owner, &general, "OPS", "").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(ids(&page), [briefing.clone(), tonight.clone()]);
    assert_eq!(page["nextCursor"], Value::Null);
    assert_eq!(
        page["items"][1]["body"],
        "Ops tonight at 2000, bring **comms**"
    );
    // Phrases, exclusions, alternatives, markup and accents.
    for (query, expected) in [
        ("\"ops tonight\"", vec![tonight.clone()]),
        ("ops -briefing", vec![tonight.clone()]),
        ("briefing or saturday", vec![briefing.clone(), raid.clone()]),
        ("comms", vec![tonight.clone()]),
        ("café", vec![cafe.clone()]),
        ("op", vec![]),
    ] {
        let (status, found) = search(&owner, &general, query, "").await;
        assert_eq!(status, StatusCode::OK, "{query}: {found}");
        assert_eq!(ids(&found), expected, "{query}");
    }
    // Any text is a valid query, even search syntax on its own.
    for query in ["it's", "&|!():*\\'", "-", "\"", "or"] {
        let (status, found) = search(&owner, &general, query, "").await;
        assert_eq!(status, StatusCode::OK, "{query}: {found}");
    }

    // Paginated like the message list.
    let (status, first) = search(&owner, &general, "ops", "&limit=1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&first), vec![briefing.clone()]);
    let cursor = first["nextCursor"].as_str().unwrap().to_owned();
    let (status, second) = search(
        &owner,
        &general,
        "ops",
        &format!("&limit=1&cursor={cursor}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&second), vec![tonight]);
    assert_eq!(second["nextCursor"], Value::Null);

    // Validation, and channels the caller cannot view.
    for query in ["", "   ", &"x".repeat(201), "two\nlines"] {
        let (status, body) = search(&owner, &general, query, "").await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }
    let (status, _, body) = h
        .call(
            Method::GET,
            &format!("/api/v1/channels/{general}/messages/search"),
            Some(&owner),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = search(&outsider, &general, "ops", "").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn unread_counts() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 63]).await;
    let (owner_id, owner) = h.account("unread_owner", false).await;
    let (member_id, member) = h.account("unread_member", false).await;
    let (_, outsider) = h.account("unread_outsider", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let outsider = h.login(&outsider).await;
    let address = serve_app(&h).await;

    let unit = community(&h, &owner, "Unread Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let general = channel("text", "general").await;
    let other = channel("text", "other").await;
    let voice = channel("voice", "radio").await;
    let post = |token: &str, channel: &str, body: &'static str| {
        let (h, token, path) = (
            &h,
            token.to_owned(),
            format!("/api/v1/channels/{channel}/messages"),
        );
        async move {
            let (status, _, message) = h
                .call(
                    Method::POST,
                    &path,
                    Some(&token),
                    Some(json!({ "body": body })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{message}");
            message["id"].as_str().unwrap().to_owned()
        }
    };
    let counts = |token: &str| {
        let (h, token, path) = (&h, token.to_owned(), format!("{base}/channels"));
        async move {
            let (status, _, page) = h.call(Method::GET, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|channel| {
                    assert_eq!(channel["mentionCount"], 0);
                    (
                        channel["name"].as_str().unwrap().to_owned(),
                        channel["unreadCount"].as_i64().unwrap(),
                    )
                })
                .collect::<std::collections::HashMap<_, _>>()
        }
    };
    let read = |token: &str, channel: &str, body: Value| {
        let (h, token, path) = (
            &h,
            token.to_owned(),
            format!("/api/v1/channels/{channel}/read"),
        );
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&token), Some(body)).await;
            (status, body)
        }
    };

    // Messages from before joining are not unread.
    let lobby = channel("text", "lobby").await;
    post(&owner, &lobby, "old news").await;
    let before = post(&owner, &general, "before you joined").await;
    post(&owner, &general, "also before you joined").await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let a = post(&owner, &general, "a").await;
    let b = post(&owner, &general, "b").await;
    let c = post(&owner, &general, "c").await;
    post(&owner, &other, "x").await;
    let mine = counts(&member).await;
    assert_eq!(mine["general"], 3);
    assert_eq!(mine["other"], 1);
    assert_eq!(mine["radio"], 0);
    // The author has read their own messages.
    let theirs = counts(&owner).await;
    assert_eq!((theirs["general"], theirs["other"]), (0, 0));
    let (status, _, shown) = h
        .call(
            Method::GET,
            &format!("{base}/channels/{general}"),
            Some(&member),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shown["unreadCount"], 3);

    // Marking read moves forward only, and tells the reader's other devices.
    // Messages from before joining are not positions: marking one read
    // changes nothing.
    let (mut member_ws, _) = signed_in_socket(address, &member).await;
    drain(&mut member_ws).await;
    let (status, _) = read(&member, &general, json!({ "messageId": before })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    quiet(&mut member_ws).await;
    assert_eq!(counts(&member).await["general"], 3);
    let (status, _) = read(&member, &lobby, json!({})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    quiet(&mut member_ws).await;
    assert_eq!(counts(&member).await["lobby"], 0);
    let (status, body) = read(&member, &general, json!({ "messageId": b })).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        next_event(&mut member_ws).await,
        json!({ "type": "channel.read", "channelId": general, "lastReadId": b })
    );
    assert_eq!(counts(&member).await["general"], 1);
    let (status, _) = read(&member, &general, json!({ "messageId": a })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    quiet(&mut member_ws).await;
    assert_eq!(counts(&member).await["general"], 1);
    let (status, _) = read(&member, &general, json!({})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        next_event(&mut member_ws).await,
        json!({ "type": "channel.read", "channelId": general, "lastReadId": c })
    );
    assert_eq!(counts(&member).await["general"], 0);
    let (status, _) = read(&member, &general, json!({})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    quiet(&mut member_ws).await;
    // Channels without messages can be marked read too.
    let (status, _) = read(&member, &voice, json!({})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Writing in a channel marks it read; others' new messages are unread.
    post(&member, &other, "y").await;
    post(&owner, &general, "d").await;
    let mine = counts(&member).await;
    assert_eq!((mine["general"], mine["other"]), (1, 0));
    let theirs = counts(&owner).await;
    assert_eq!((theirs["general"], theirs["other"]), (0, 1));
    let (status, _, updated) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{other}"),
            Some(&owner),
            Some(json!({ "name": "other", "topic": "t", "categoryId": null, "position": 1, "archived": false })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["unreadCount"], 1);
    drain(&mut member_ws).await;

    // Validation and visibility.
    for bad in [
        json!({ "messageId": a }),
        json!({ "messageId": Uuid::now_v7() }),
    ] {
        let (status, body) = read(&member, &other, bad).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }
    let (status, body) = read(&outsider, &general, json!({})).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = read(&member, &Uuid::now_v7().to_string(), json!({})).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Leaving forgets read positions, and after rejoining, what was sent
    // before the new join is not unread.
    assert_eq!(counts(&member).await["general"], 1);
    let positions = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM channel_reads WHERE user_id = $1")
            .bind(member_id)
            .fetch_one(&h.pool)
            .await
            .unwrap()
    };
    assert!(positions().await > 0);
    let (status, _, _) = h
        .call(Method::POST, &format!("{base}/leave"), Some(&member), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(positions().await, 0);
    post(&owner, &general, "while you were away").await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert_eq!(counts(&member).await["general"], 0);
    post(&owner, &general, "welcome back").await;
    assert_eq!(counts(&member).await["general"], 1);

    // Ids come from the application clock: with clocks that disagree, a
    // message from before joining can have a newer id than the member's
    // first post. It still does not count.
    sqlx::query(
        "INSERT INTO messages (id, channel_id, author_id, body, created_at)
         VALUES ($1, $2, $3, 'from a clock ahead', now() - interval '10 days')",
    )
    .bind(Uuid::new_v7(uuid::Timestamp::from_unix(
        uuid::NoContext,
        1_924_992_000,
        0,
    )))
    .bind(lobby.parse::<Uuid>().unwrap())
    .bind(owner_id)
    .execute(&h.pool)
    .await
    .unwrap();
    post(&member, &lobby, "first post").await;
    assert_eq!(counts(&member).await["lobby"], 0);

    // Joining and a message in the same millisecond: the message counts only
    // if it was sent after joining. Message ids come from the application
    // clock, which may be behind the database's: a message sent after
    // joining counts even if its id is from earlier.
    let edge = channel("text", "edge").await;
    let rejoined: String = sqlx::query_scalar(
        "SELECT joined_at::text FROM community_members WHERE community_id = $1 AND user_id <> $2",
    )
    .bind(unit.parse::<Uuid>().unwrap())
    .bind(owner_id)
    .fetch_one(&h.pool)
    .await
    .unwrap();
    let joined = "2030-01-01 00:00:00.000500+00";
    sqlx::query(
        "UPDATE community_members SET joined_at = $2::timestamptz
         WHERE community_id = $1 AND user_id <> $3",
    )
    .bind(unit.parse::<Uuid>().unwrap())
    .bind(joined)
    .bind(owner_id)
    .execute(&h.pool)
    .await
    .unwrap();
    let same_millisecond = uuid::Timestamp::from_unix(uuid::NoContext, 1_893_456_000, 0);
    for sent in [
        "2030-01-01 00:00:00.000400+00",
        "2030-01-01 00:00:00.000600+00",
    ] {
        sqlx::query(
            "INSERT INTO messages (id, channel_id, author_id, body, created_at)
             VALUES ($1, $2, $3, 'edge', $4::timestamptz)",
        )
        .bind(Uuid::new_v7(same_millisecond))
        .bind(edge.parse::<Uuid>().unwrap())
        .bind(owner_id)
        .bind(sent)
        .execute(&h.pool)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO messages (id, channel_id, author_id, body, created_at)
         VALUES ($1, $2, $3, 'skewed', '2030-01-01 00:00:01+00')",
    )
    .bind(Uuid::new_v7(uuid::Timestamp::from_unix(
        uuid::NoContext,
        1_893_456_000 - 120,
        0,
    )))
    .bind(edge.parse::<Uuid>().unwrap())
    .bind(owner_id)
    .execute(&h.pool)
    .await
    .unwrap();
    assert_eq!(counts(&member).await["edge"], 2);
    sqlx::query(
        "UPDATE community_members SET joined_at = $2::timestamptz
         WHERE community_id = $1 AND user_id <> $3",
    )
    .bind(unit.parse::<Uuid>().unwrap())
    .bind(rejoined)
    .bind(owner_id)
    .execute(&h.pool)
    .await
    .unwrap();

    // Counts stop at 1000.
    let ids: Vec<Uuid> = (0..1005).map(|_| Uuid::now_v7()).collect();
    sqlx::query(
        "INSERT INTO messages (id, channel_id, author_id, body)
         SELECT id, $2, $3, 'flood' FROM unnest($1::uuid[]) AS id",
    )
    .bind(&ids)
    .bind(other.parse::<Uuid>().unwrap())
    .bind(owner_id)
    .execute(&h.pool)
    .await
    .unwrap();
    assert_eq!(counts(&member).await["other"], 1000);
    // Only others' messages are unread, however they were written.
    assert_eq!(counts(&owner).await["other"], 1);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn typing_indicators() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 64]).await;
    let (owner_id, owner) = h.account("typing_owner", false).await;
    let (member_id, member) = h.account("typing_member", false).await;
    let (_, outsider) = h.account("typing_outsider", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let outsider = h.login(&outsider).await;
    let address = serve_app(&h).await;

    let unit = community(&h, &owner, "Typing Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let general = channel("text", "general").await;
    let news = channel("announcement", "news").await;
    let voice = channel("voice", "radio").await;
    let old = channel("text", "old").await;
    let typing = |token: &str, channel: &str| {
        let (h, token, path) = (
            &h,
            token.to_owned(),
            format!("/api/v1/channels/{channel}/typing"),
        );
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&token), None).await;
            (status, body)
        }
    };

    let (mut owner_ws, _) = signed_in_socket(address, &owner).await;
    let (mut member_ws, _) = signed_in_socket(address, &member).await;
    let (mut outsider_ws, _) = signed_in_socket(address, &outsider).await;
    drain(&mut owner_ws).await;
    drain(&mut member_ws).await;
    drain(&mut outsider_ws).await;

    // Others who can view the channel hear it; the typist and people
    // outside it do not.
    let (status, body) = typing(&member, &general).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        next_event(&mut owner_ws).await,
        json!({ "type": "typing.started", "channelId": general, "userId": member_id })
    );
    quiet(&mut member_ws).await;
    quiet(&mut outsider_ws).await;
    // Renewing within a few seconds sends nothing new.
    let (status, _) = typing(&member, &general).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    quiet(&mut owner_ws).await;
    let (status, _) = typing(&owner, &general).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        next_event(&mut member_ws).await,
        json!({ "type": "typing.started", "channelId": general, "userId": owner_id })
    );
    quiet(&mut owner_ws).await;

    // Only where the caller may post.
    let (status, body) = typing(&member, &news).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = typing(&member, &voice).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = typing(&outsider, &general).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{old}"),
            Some(&owner),
            Some(json!({ "name": "old", "topic": "", "categoryId": null, "position": 0, "archived": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = typing(&member, &old).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    quiet(&mut owner_ws).await;

    // At most 20 calls per 10 seconds per account.
    let mut limited = false;
    for _ in 0..21 {
        let (status, _) = typing(&member, &general).await;
        if status == StatusCode::TOO_MANY_REQUESTS {
            limited = true;
            break;
        }
    }
    assert!(limited, "typing is rate limited");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn mention_notifications() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 65]).await;
    let (_, owner_name) = h.account("mn_owner", false).await;
    let (member_id, member_name) = h.account("mn_member", false).await;
    let (_, outsider_name) = h.account("mn_outsider", false).await;
    let owner = h.login(&owner_name).await;
    let member = h.login(&member_name).await;
    let outsider = h.login(&outsider_name).await;
    let address = serve_app(&h).await;

    let unit = community(&h, &owner, "Mention Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let channel = |name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": "text", "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let general = channel("general").await;
    let secret = channel("secret").await;
    let everyone = role_id(&roles(&h, &owner, &unit).await, "everyone");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{secret}/overrides"),
            Some(&owner),
            Some(json!({ "roleId": everyone, "deny": ["channels.view"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let post = |channel: &str, body: String| {
        let (h, owner, path) = (&h, &owner, format!("/api/v1/channels/{channel}/messages"));
        async move {
            let (status, _, message) = h
                .call(
                    Method::POST,
                    &path,
                    Some(owner),
                    Some(json!({ "body": body })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{message}");
            message["id"].as_str().unwrap().to_owned()
        }
    };
    let list = |token: &str, query: &str| {
        let (h, token, path) = (
            &h,
            token.to_owned(),
            format!("/api/v1/notifications{query}"),
        );
        async move {
            let (status, _, page) = h.call(Method::GET, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            page
        }
    };
    let channel_counts = |token: &str| {
        let (h, token, path) = (&h, token.to_owned(), format!("{base}/channels"));
        async move {
            let (_, _, page) = h.call(Method::GET, &path, Some(&token), None).await;
            page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| {
                    (
                        c["name"].as_str().unwrap().to_owned(),
                        (
                            c["unreadCount"].as_i64().unwrap(),
                            c["mentionCount"].as_i64().unwrap(),
                        ),
                    )
                })
                .collect::<std::collections::HashMap<_, _>>()
        }
    };

    let (mut owner_ws, _) = signed_in_socket(address, &owner).await;
    let (mut member_ws, _) = signed_in_socket(address, &member).await;
    drain(&mut owner_ws).await;
    drain(&mut member_ws).await;

    // Members who can view the channel are notified, in any case of the
    // name; the author, non-members and unknown names are not.
    let body = format!(
        "ops at 2000 @{} and @{outsider_name} @{owner_name} @nobody_here",
        member_name.to_uppercase()
    );
    let hello = post(&general, body.clone()).await;
    assert_eq!(next_event(&mut member_ws).await["type"], "message.created");
    let event = next_event(&mut member_ws).await;
    assert_eq!(event["type"], "notification.created");
    let notification = &event["notification"];
    assert_eq!(notification["kind"], "mention");
    assert_eq!(
        notification["title"],
        format!("{owner_name} mentioned you in #general")
    );
    assert_eq!(notification["body"], body);
    assert_eq!(notification["read"], false);
    assert_eq!(notification["snoozedUntil"], Value::Null);
    assert_eq!(
        notification["target"],
        json!({ "channelId": general, "messageId": hello })
    );
    assert_eq!(next_event(&mut owner_ws).await["type"], "message.created");
    quiet(&mut owner_ws).await;
    assert_eq!(list(&member, "").await["items"], json!([notification]));
    assert_eq!(list(&owner, "").await["items"], json!([]));
    assert_eq!(list(&outsider, "").await["items"], json!([]));

    // Channels count unread mentions; reading the channel clears them, not
    // the notification.
    assert_eq!(channel_counts(&member).await["general"], (1, 1));
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("/api/v1/channels/{general}/read"),
            Some(&member),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(channel_counts(&member).await["general"], (0, 0));
    assert_eq!(list(&member, "").await["items"][0]["read"], false);
    drain(&mut member_ws).await;

    // Not where the member cannot view.
    post(&secret, format!("@{member_name} in secret")).await;
    quiet(&mut member_ws).await;
    assert_eq!(
        list(&member, "").await["items"].as_array().unwrap().len(),
        1
    );

    // Losing access to the channel hides its notifications, which quote its
    // messages; regaining access shows them again.
    let hide = |deny: Value| {
        let (h, owner, path) = (&h, &owner, format!("{base}/channels/{general}/overrides"));
        async move {
            let (status, _, body) = h
                .call(
                    Method::PUT,
                    &path,
                    Some(owner),
                    Some(json!({ "userId": member_id, "allow": [], "deny": deny })),
                )
                .await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        }
    };
    hide(json!(["channels.view"])).await;
    assert_eq!(list(&member, "").await["items"], json!([]));
    hide(json!([])).await;
    assert_eq!(list(&member, "").await["items"], json!([notification]));

    // Marking read and unread; others' ids are ignored.
    let id = notification["id"].as_str().unwrap().to_owned();
    let mark = |token: &str, body: Value| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    "/api/v1/notifications/read",
                    Some(&token),
                    Some(body),
                )
                .await;
            (status, body)
        }
    };
    let (status, body) = mark(&member, json!({ "ids": [id], "read": true })).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(list(&member, "").await["items"][0]["read"], true);
    let (status, _) = mark(&owner, json!({ "ids": [id], "read": false })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(list(&member, "").await["items"][0]["read"], true);
    let (status, _) = mark(&member, json!({ "ids": [id], "read": false })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(list(&member, "").await["items"][0]["read"], false);
    let too_many: Vec<Uuid> = (0..101).map(|_| Uuid::now_v7()).collect();
    for bad in [
        json!({ "ids": [], "read": true }),
        json!({ "ids": too_many, "read": true }),
    ] {
        let (status, body) = mark(&member, bad).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }

    // Snoozing, up to 30 days ahead; only one's own.
    let snooze = |token: &str, until: Value| {
        let (h, token, path) = (
            &h,
            token.to_owned(),
            format!("/api/v1/notifications/{id}/snooze"),
        );
        async move {
            let (status, _, body) = h
                .call(
                    Method::PUT,
                    &path,
                    Some(&token),
                    Some(json!({ "until": until })),
                )
                .await;
            (status, body)
        }
    };
    let at = |offset: time::Duration| {
        (time::OffsetDateTime::now_utc() + offset)
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap()
    };
    let (status, body) = snooze(&member, json!(at(time::Duration::hours(1)))).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(list(&member, "").await["items"][0]["snoozedUntil"].is_string());
    let (status, _) = snooze(&member, Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        list(&member, "").await["items"][0]["snoozedUntil"],
        Value::Null
    );
    for bad in [
        at(-time::Duration::minutes(1)),
        at(time::Duration::days(31)),
    ] {
        let (status, body) = snooze(&member, json!(bad)).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }
    let (status, body) = snooze(&owner, json!(at(time::Duration::hours(1)))).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Paginated, newest first; deleting the message removes its notification.
    let second = post(&general, format!("again @{member_name}")).await;
    let page = list(&member, "?limit=1").await;
    assert_eq!(page["items"][0]["target"]["messageId"], second);
    let cursor = page["nextCursor"].as_str().unwrap().to_owned();
    let older = list(&member, &format!("?limit=1&cursor={cursor}")).await;
    assert_eq!(older["items"][0]["id"], id);
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("/api/v1/messages/{second}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        list(&member, "").await["items"].as_array().unwrap().len(),
        1
    );

    // Suspended accounts are not notified.
    sqlx::query("UPDATE users SET status = 'suspended' WHERE id = $1")
        .bind(member_id)
        .execute(&h.pool)
        .await
        .unwrap();
    post(&general, format!("while away @{member_name}")).await;
    sqlx::query("UPDATE users SET status = 'active' WHERE id = $1")
        .bind(member_id)
        .execute(&h.pool)
        .await
        .unwrap();
    assert_eq!(
        list(&member, "").await["items"].as_array().unwrap().len(),
        1
    );

    // Old notifications are purged; leaving drops the community's.
    sqlx::query("UPDATE notifications SET created_at = now() - interval '91 days' WHERE id = $1")
        .bind(id.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    post(&general, format!("one more @{member_name}")).await;
    assert_eq!(
        muster_server::notifications::purge(&h.pool).await.unwrap(),
        1
    );
    assert_eq!(
        list(&member, "").await["items"].as_array().unwrap().len(),
        1
    );
    let (status, _, _) = h
        .call(Method::POST, &format!("{base}/leave"), Some(&member), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM notifications WHERE user_id = $1")
        .bind(member_id)
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(left, 0);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn direct_messages() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 66]).await;
    let (alice_id, alice_name) = h.account("dm_alice", false).await;
    let (bob_id, bob_name) = h.account("dm_bob", false).await;
    let (carol_id, carol_name) = h.account("dm_carol", false).await;
    let (dave_id, dave_name) = h.account("dm_dave", false).await;
    let (_, eve_name) = h.account("dm_eve", false).await;
    let alice = h.login(&alice_name).await;
    let bob = h.login(&bob_name).await;
    let carol = h.login(&carol_name).await;
    let dave = h.login(&dave_name).await;
    let eve = h.login(&eve_name).await;
    let address = serve_app(&h).await;

    let unit = community(&h, &alice, "DM Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    for token in [&bob, &dave, &eve] {
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&alice),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, _) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let start = |token: &str, user: Value| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    "/api/v1/direct-channels",
                    Some(&token),
                    Some(json!({ "userId": user })),
                )
                .await;
            (status, body)
        }
    };
    let call = |method: Method, token: &str, path: String, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };

    // Starting: once per pair, from either side.
    let (status, channel) = start(&alice, json!(bob_id)).await;
    assert_eq!(status, StatusCode::CREATED, "{channel}");
    let dm = channel["id"].as_str().unwrap().to_owned();
    assert_eq!(
        channel,
        json!({ "id": dm, "type": "dm", "name": bob_name, "topic": "", "communityId": null,
                "groupId": null, "categoryId": null, "archived": false, "unreadCount": 0,
                "mentionCount": 0, "participantIds": [alice_id, bob_id] })
    );
    let (status, again) = start(&alice, json!(bob_id)).await;
    assert_eq!((status, &again["id"]), (StatusCode::OK, &json!(dm)));
    let (status, theirs) = start(&bob, json!(alice_id)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(theirs["name"], alice_name);
    assert_eq!(theirs["participantIds"], json!([bob_id, alice_id]));

    // Only with people who share a community; not oneself; not unknown ids.
    let (status, body) = start(&alice, json!(carol_id)).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "no_shared_community");
    let (status, body) = start(&carol, json!(alice_id)).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "no_shared_community");
    let (status, body) = start(&alice, json!(alice_id)).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = start(&alice, json!(Uuid::now_v7())).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Members can turn new conversations off; existing ones still open, and
    // they can still start their own.
    let settings = "/api/v1/account/direct-messages".to_owned();
    let (status, body) = call(Method::GET, &dave, settings.clone(), None).await;
    assert_eq!(
        (status, body),
        (StatusCode::OK, json!({ "acceptNew": true }))
    );
    let (status, _) = call(
        Method::PUT,
        &dave,
        settings.clone(),
        Some(json!({ "acceptNew": false })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, body) = call(Method::GET, &dave, settings.clone(), None).await;
    assert_eq!(body, json!({ "acceptNew": false }));
    let (status, body) = start(&alice, json!(dave_id)).await;
    assert_error(
        status,
        &body,
        StatusCode::FORBIDDEN,
        "direct_messages_closed",
    );
    let (status, _) = start(&dave, json!(alice_id)).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = start(&alice, json!(dave_id)).await;
    assert_eq!(status, StatusCode::OK);

    // Messages reach the two participants only; no mention notifications.
    let (mut alice_ws, _) = signed_in_socket(address, &alice).await;
    let (mut bob_ws, _) = signed_in_socket(address, &bob).await;
    let (mut eve_ws, _) = signed_in_socket(address, &eve).await;
    drain(&mut alice_ws).await;
    drain(&mut bob_ws).await;
    drain(&mut eve_ws).await;
    let messages = format!("/api/v1/channels/{dm}/messages");
    let (status, hello) = call(
        Method::POST,
        &alice,
        messages.clone(),
        Some(json!({ "body": format!("hi @{bob_name}, ops tonight?") })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{hello}");
    let hello_id = hello["id"].as_str().unwrap().to_owned();
    assert_eq!(next_event(&mut bob_ws).await["type"], "message.created");
    assert_eq!(next_event(&mut alice_ws).await["type"], "message.created");
    quiet(&mut bob_ws).await;
    quiet(&mut eve_ws).await;
    let (_, page) = call(Method::GET, &bob, "/api/v1/direct-channels".into(), None).await;
    let listed: Vec<&Value> = page["items"].as_array().unwrap().iter().collect();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (
            &listed[0]["id"],
            &listed[0]["unreadCount"],
            &listed[0]["mentionCount"]
        ),
        (&json!(dm), &json!(1), &json!(1))
    );
    let (_, page) = call(Method::GET, &alice, "/api/v1/direct-channels".into(), None).await;
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    let (_, notes) = call(Method::GET, &bob, "/api/v1/notifications".into(), None).await;
    assert_eq!(notes["items"], json!([]));
    // Not in any community's channel list.
    let (_, channels) = call(Method::GET, &alice, format!("{base}/channels"), None).await;
    assert!(
        channels["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["id"] != json!(dm))
    );

    // The other features work for participants; others get 404.
    let (status, page) = call(Method::GET, &bob, messages.clone(), None).await;
    assert_eq!(
        (status, page["items"].as_array().unwrap().len()),
        (StatusCode::OK, 1)
    );
    let (status, found) = call(
        Method::GET,
        &bob,
        format!("/api/v1/channels/{dm}/messages/search?q=ops"),
        None,
    )
    .await;
    assert_eq!(
        (status, &found["items"][0]["id"]),
        (StatusCode::OK, &json!(hello_id))
    );
    let react = format!(
        "/api/v1/messages/{hello_id}/reactions/{}",
        percent_encoded("🔥")
    );
    let (status, _) = call(Method::PUT, &bob, react.clone(), None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        Method::POST,
        &bob,
        format!("/api/v1/channels/{dm}/typing"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(
        Method::POST,
        &bob,
        format!("/api/v1/channels/{dm}/read"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, page) = call(Method::GET, &bob, "/api/v1/direct-channels".into(), None).await;
    assert_eq!(page["items"][0]["unreadCount"], 0);
    drain(&mut alice_ws).await;
    drain(&mut bob_ws).await;
    for (method, path, body) in [
        (Method::GET, messages.clone(), None),
        (
            Method::POST,
            messages.clone(),
            Some(json!({ "body": "let me in" })),
        ),
        (
            Method::GET,
            format!("/api/v1/channels/{dm}/messages/search?q=ops"),
            None,
        ),
        (Method::POST, format!("/api/v1/channels/{dm}/typing"), None),
        (
            Method::POST,
            format!("/api/v1/channels/{dm}/read"),
            Some(json!({})),
        ),
        (Method::PUT, react.clone(), None),
        (
            Method::PATCH,
            format!("/api/v1/messages/{hello_id}"),
            Some(json!({ "body": "x" })),
        ),
        (Method::DELETE, format!("/api/v1/messages/{hello_id}"), None),
    ] {
        let (status, body) = call(method.clone(), &eve, path.clone(), body).await;
        assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    }
    quiet(&mut eve_ws).await;
    // Nobody manages others' messages or pins in a conversation.
    let (status, body) = call(
        Method::DELETE,
        &bob,
        format!("/api/v1/messages/{hello_id}"),
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::PUT,
        &alice,
        format!("/api/v1/messages/{hello_id}/pin"),
        Some(json!({ "pinned": true })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    // No longer sharing a community: readable, not writable. Leaving holds
    // the community lock; a message sent meanwhile waits for it and is then
    // refused, rather than slipping in before the leave commits.
    let mut leaving = h.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM communities WHERE id = $1 FOR UPDATE")
        .bind(unit.parse::<Uuid>().unwrap())
        .execute(&mut *leaving)
        .await
        .unwrap();
    sqlx::query("DELETE FROM community_members WHERE community_id = $1 AND user_id = $2")
        .bind(unit.parse::<Uuid>().unwrap())
        .bind(bob_id)
        .execute(&mut *leaving)
        .await
        .unwrap();
    let ((status, body), ()) = tokio::join!(
        call(
            Method::POST,
            &alice,
            messages.clone(),
            Some(json!({ "body": "racing the leave" })),
        ),
        async {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            leaving.commit().await.unwrap();
        },
    );
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::POST,
        &alice,
        messages.clone(),
        Some(json!({ "body": "still there?" })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::POST,
        &alice,
        format!("/api/v1/channels/{dm}/typing"),
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(Method::PUT, &alice, react.clone(), None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = call(Method::GET, &bob, messages.clone(), None).await;
    assert_eq!(status, StatusCode::OK);
    // Taking one's own reaction back needs only reading, and authors can
    // still delete what they wrote (Ian, 2026-12-04).
    let (status, _) = call(Method::DELETE, &bob, react.clone(), None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = call(
        Method::DELETE,
        &alice,
        format!("/api/v1/messages/{hello_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // At most 10 new conversations per 10 minutes per account (Alice has
    // started one).
    let mut limited = false;
    let mut extra = Vec::new();
    for n in 0..10 {
        let id = Uuid::now_v7();
        extra.push(id);
        sqlx::query("INSERT INTO users (id, username, display_name) VALUES ($1, $2, $2)")
            .bind(id)
            .bind(format!("dm_many{n}_{}", &id.simple().to_string()[20..]))
            .execute(&h.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)")
            .bind(unit.parse::<Uuid>().unwrap())
            .bind(id)
            .execute(&h.pool)
            .await
            .unwrap();
        let (status, body) = start(&alice, json!(id)).await;
        if status == StatusCode::TOO_MANY_REQUESTS {
            limited = true;
            break;
        }
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    assert!(limited, "starting conversations is rate limited");

    // Deleting an account deletes its conversations, and only those.
    let dms = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM channels WHERE type = 'dm'")
            .fetch_one(&h.pool)
            .await
            .unwrap()
    };
    let before = dms().await;
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(dave_id)
        .execute(&h.pool)
        .await
        .unwrap();
    assert_eq!(dms().await, before - 1);
    // Accounts made above without `account` are cleaned up with the rest.
    h.users.extend(extra);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn forum_board_summaries() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 68]).await;
    let (_, owner_name) = h.account("fb_owner", false).await;
    let (_, member_name) = h.account("fb_member", false).await;
    let (_, outsider_name) = h.account("fb_outsider", false).await;
    let owner = h.login(&owner_name).await;
    let member = h.login(&member_name).await;
    let outsider = h.login(&outsider_name).await;

    let unit = community(&h, &owner, "Board Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, category) = h
        .call(
            Method::POST,
            &format!("{base}/categories"),
            Some(&owner),
            Some(json!({ "name": "Officers" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{category}");
    let category = category["id"].as_str().unwrap().to_owned();
    let channel = |kind: &'static str, name: &'static str, category: Option<String>| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name, "categoryId": category })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let help = channel("forum", "help", None).await;
    let empty = channel("forum", "empty", None).await;
    let secret = channel("forum", "secret", Some(category.clone())).await;
    let _general = channel("text", "general", None).await;
    let everyone = role_id(&roles(&h, &owner, &unit).await, "everyone");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/categories/{category}/overrides"),
            Some(&owner),
            Some(json!({ "roleId": everyone, "deny": ["channels.view"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    let post = |token: String, path: String, body: Value| {
        let h = &h;
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&token), Some(body)).await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let threads = format!("/api/v1/channels/{help}/threads");
    let a = post(
        member.clone(),
        threads.clone(),
        json!({ "title": "Thread A", "body": "a" }),
    )
    .await;
    let _b = post(
        member.clone(),
        threads.clone(),
        json!({ "title": "Thread B", "body": "b" }),
    )
    .await;
    for text in ["one", "two"] {
        post(
            owner.clone(),
            format!("/api/v1/threads/{a}/posts"),
            json!({ "body": text }),
        )
        .await;
    }

    let forums = format!("{base}/forums");
    let (status, _, list) = h.call(Method::GET, &forums, Some(&member), None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let ids: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["channelId"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![help.as_str(), empty.as_str()]);
    let first = &list[0];
    assert_eq!(first["threadCount"], 2);
    assert_eq!(first["postCount"], 4);
    assert_eq!(first["archived"], false);
    assert_eq!(first["latestThread"]["id"], a.as_str());
    assert_eq!(first["latestThread"]["title"], "Thread A");
    assert_eq!(
        first["lastActivityAt"],
        first["latestThread"]["lastActivityAt"]
    );
    let second = &list[1];
    assert_eq!(second["threadCount"], 0);
    assert_eq!(second["postCount"], 0);
    assert_eq!(second["lastActivityAt"], Value::Null);
    assert_eq!(second["latestThread"], Value::Null);

    let (status, _, list) = h.call(Method::GET, &forums, Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .any(|f| f["channelId"] == secret.as_str())
    );

    let (status, _, _) = h.call(Method::GET, &forums, Some(&outsider), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{empty}"),
            Some(&owner),
            Some(json!({ "name": "empty", "topic": "", "categoryId": null, "position": 0, "archived": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, _, list) = h.call(Method::GET, &forums, Some(&member), None).await;
    let archived = list
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["channelId"] == empty.as_str())
        .unwrap();
    assert_eq!(archived["archived"], true);
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn forum_threads() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 67]).await;
    let (_, owner_name) = h.account("fo_owner", false).await;
    let (member_id, member) = h.account("fo_member", false).await;
    let (_, outsider) = h.account("fo_outsider", false).await;
    let owner = h.login(&owner_name).await;
    let member = h.login(&member).await;
    let outsider = h.login(&outsider).await;
    let address = serve_app(&h).await;

    let unit = community(&h, &owner, "Forum Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let forum = channel("forum", "help").await;
    let general = channel("text", "general").await;

    let (mut owner_ws, _) = signed_in_socket(address, &owner).await;
    let (mut member_ws, _) = signed_in_socket(address, &member).await;
    let (mut outsider_ws, _) = signed_in_socket(address, &outsider).await;
    // Presence of each other, from connecting: not what this test is about.
    drain(&mut owner_ws).await;
    drain(&mut member_ws).await;

    let threads = |channel: &str| format!("/api/v1/channels/{channel}/threads");
    let posts = |thread: &str| format!("/api/v1/threads/{thread}/posts");
    let post_with_key = |token: &str, path: String, body: Value, key: Option<String>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let mut request = Request::builder()
                .method(Method::POST)
                .uri(&path)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json");
            if let Some(key) = key {
                request = request.header("idempotency-key", key);
            }
            let (status, _, body) = h
                .send(request.body(Body::from(body.to_string())).unwrap())
                .await;
            (status, body)
        }
    };
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };

    // Starting a thread: its opening post shares its id; members of the
    // channel hear both.
    let key = Uuid::now_v7().to_string();
    let (status, guide) = post_with_key(
        &member,
        threads(&forum),
        json!({ "title": "  C2 cargo loadouts ", "tags": [" Guide ", "Cargo"], "body": "Start here" }),
        Some(key.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{guide}");
    let guide_id = guide["id"].as_str().unwrap().to_owned();
    assert_eq!(guide["title"], "C2 cargo loadouts");
    assert_eq!(guide["tags"], json!(["Guide", "Cargo"]));
    assert_eq!(guide["authorId"], member_id.to_string());
    assert_eq!(guide["channelId"], forum.as_str());
    assert_eq!(guide["replyCount"], 0);
    assert_eq!(guide["pinned"], false);
    assert_eq!(guide["locked"], false);
    for ws in [&mut owner_ws, &mut member_ws] {
        assert_eq!(
            next_event(ws).await,
            json!({ "type": "forum.thread.created", "thread": guide })
        );
        let event = next_event(ws).await;
        assert_eq!(event["type"], "message.created");
        assert_eq!(event["message"]["id"], guide_id.as_str());
        assert_eq!(event["message"]["threadId"], guide_id.as_str());
        assert_eq!(event["message"]["body"], "Start here");
    }
    quiet(&mut outsider_ws).await;

    // A retry returns the original thread; the key cannot start another.
    let (status, again) = post_with_key(
        &member,
        threads(&forum),
        json!({ "title": "C2 cargo loadouts", "body": "Start here" }),
        Some(key.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["id"], guide_id.as_str());
    quiet(&mut member_ws).await;

    // Validation.
    for bad in [
        json!({ "title": " ", "body": "x" }),
        json!({ "title": "x".repeat(121), "body": "x" }),
        json!({ "title": "x", "tags": ["a", "b", "c", "d", "e", "f"], "body": "x" }),
        json!({ "title": "x", "tags": ["Bug", "bug"], "body": "x" }),
        json!({ "title": "x", "body": " " }),
        json!({ "title": "x", "body": "x", "markup": "html" }),
    ] {
        let (status, body) = post_with_key(&member, threads(&forum), bad, None).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }
    // Threads only in forums; forums take posts only in threads; hidden
    // from outsiders.
    let (status, body) = call(Method::GET, threads(&general), &member, None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = post_with_key(
        &member,
        threads(&general),
        json!({ "title": "x", "body": "x" }),
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = post_with_key(
        &member,
        format!("/api/v1/channels/{forum}/messages"),
        json!({ "body": "x" }),
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    for path in [
        threads(&forum),
        format!("/api/v1/threads/{guide_id}"),
        posts(&guide_id),
    ] {
        let (status, body) = call(Method::GET, path, &outsider, None).await;
        assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    }
    let (status, body) = post_with_key(
        &outsider,
        threads(&forum),
        json!({ "title": "x", "body": "x" }),
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Replies: in the thread only, mentions notify, activity moves.
    let (status, reply) = post_with_key(
        &member,
        posts(&guide_id),
        json!({ "body": format!("@{owner_name} thoughts?"), "replyToId": guide_id }),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{reply}");
    assert_eq!(reply["threadId"], guide_id.as_str());
    assert_eq!(reply["replyToId"], guide_id.as_str());
    assert_eq!(next_event(&mut owner_ws).await["type"], "message.created");
    let mention = next_event(&mut owner_ws).await;
    assert_eq!(mention["type"], "notification.created");
    assert_eq!(mention["notification"]["target"]["messageId"], reply["id"]);
    assert_eq!(next_event(&mut member_ws).await["type"], "message.created");
    let reply_id = reply["id"].as_str().unwrap().to_owned();
    let (status, chat) = post_with_key(
        &member,
        format!("/api/v1/channels/{general}/messages"),
        json!({ "body": "chat" }),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    drain(&mut owner_ws).await;
    drain(&mut member_ws).await;
    let (status, body) = post_with_key(
        &member,
        posts(&guide_id),
        json!({ "body": "x", "replyToId": chat["id"] }),
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, shown) = call(
        Method::GET,
        format!("/api/v1/threads/{guide_id}"),
        &member,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shown["replyCount"], 1);
    assert!(shown["lastActivityAt"].as_str() > guide["lastActivityAt"].as_str());
    // A retried reply returns the original.
    let key = Uuid::now_v7().to_string();
    let (status, first) = post_with_key(
        &owner,
        posts(&guide_id),
        json!({ "body": "Use the cargo grid" }),
        Some(key.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, again) = post_with_key(
        &owner,
        posts(&guide_id),
        json!({ "body": "Use the cargo grid" }),
        Some(key.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["id"], first["id"]);
    drain(&mut owner_ws).await;
    drain(&mut member_ws).await;

    // Posts: oldest first, the opening post first, in pages.
    let (status, page) = call(
        Method::GET,
        format!("{}?limit=2", posts(&guide_id)),
        &member,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|post| post["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [guide_id.as_str(), reply_id.as_str()]);
    let cursor = page["nextCursor"].as_str().unwrap();
    let (_, page) = call(
        Method::GET,
        format!("{}?limit=2&cursor={cursor}", posts(&guide_id)),
        &member,
        None,
    )
    .await;
    assert_eq!(page["items"][0]["id"], first["id"]);
    assert_eq!(page["nextCursor"], Value::Null);

    // The list: pinned first, then most recently active, in pages.
    let start = |title: &'static str| {
        let (post_with_key, member, path) = (&post_with_key, &member, threads(&forum));
        async move {
            let (status, body) =
                post_with_key(member, path, json!({ "title": title, "body": "x" }), None).await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let older = start("Bug: quantum spool desync").await;
    let newer = start("Meetup").await;
    drain(&mut owner_ws).await;
    drain(&mut member_ws).await;
    // Replies and keys stay in their thread.
    let (status, body) = post_with_key(
        &member,
        posts(&guide_id),
        json!({ "body": "x", "replyToId": older }),
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = post_with_key(
        &owner,
        posts(&older),
        json!({ "body": "Use the cargo grid" }),
        Some(key.clone()),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = post_with_key(
        &owner,
        threads(&forum),
        json!({ "title": "x", "body": "Use the cargo grid" }),
        Some(key.clone()),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(
        Method::PATCH,
        format!("/api/v1/threads/{older}"),
        &member,
        Some(json!({ "pinned": true })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, pinned) = call(
        Method::PATCH,
        format!("/api/v1/threads/{older}"),
        &owner,
        Some(json!({ "pinned": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{pinned}");
    assert_eq!(pinned["pinned"], true);
    assert_eq!(pinned["title"], "Bug: quantum spool desync");
    let updated = json!({ "type": "forum.thread.updated", "thread": pinned });
    assert_eq!(next_event(&mut member_ws).await, updated);
    assert_eq!(next_event(&mut owner_ws).await, updated);
    let mut order = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let path = match &cursor {
            Some(cursor) => format!("{}?limit=1&cursor={cursor}", threads(&forum)),
            None => format!("{}?limit=1", threads(&forum)),
        };
        let (status, page) = call(Method::GET, path, &member, None).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        order.push(page["items"][0]["id"].as_str().unwrap().to_owned());
        match page["nextCursor"].as_str() {
            Some(next) => cursor = Some(next.to_owned()),
            None => break,
        }
    }
    assert_eq!(order, [older.clone(), newer.clone(), guide_id.clone()]);
    let (status, body) = call(
        Method::GET,
        format!("{}?cursor=garbage", threads(&forum)),
        &member,
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");

    // Authors retitle and retag their own threads, not others'.
    let (status, retitled) = call(
        Method::PATCH,
        format!("/api/v1/threads/{guide_id}"),
        &member,
        Some(json!({ "title": "C2 loadouts", "tags": ["Guide"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{retitled}");
    assert_eq!(retitled["title"], "C2 loadouts");
    assert_eq!(retitled["tags"], json!(["Guide"]));
    assert_eq!(retitled["replyCount"], 2);
    let (status, body) = call(
        Method::PATCH,
        format!("/api/v1/threads/{guide_id}"),
        &member,
        Some(json!({ "tags": ["a", "A"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, mine) = post_with_key(
        &owner,
        threads(&forum),
        json!({ "title": "Owner thread", "body": "x" }),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let mine = mine["id"].as_str().unwrap().to_owned();
    // A reply whose transaction began before the latest activity (it waited
    // for the thread's lock) does not move the thread back.
    let later: OffsetDateTime = sqlx::query_scalar(
        "UPDATE forum_threads SET last_activity_at = now() + interval '1 hour'
         WHERE id = $1 RETURNING last_activity_at",
    )
    .bind(Uuid::parse_str(&mine).unwrap())
    .fetch_one(&h.pool)
    .await
    .unwrap();
    let (status, _) = post_with_key(&owner, posts(&mine), json!({ "body": "Late" }), None).await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, shown) = call(
        Method::GET,
        format!("/api/v1/threads/{mine}"),
        &member,
        None,
    )
    .await;
    assert_eq!(
        OffsetDateTime::parse(shown["lastActivityAt"].as_str().unwrap(), &Rfc3339).unwrap(),
        later
    );
    drain(&mut owner_ws).await;
    drain(&mut member_ws).await;
    let (status, body) = call(
        Method::PATCH,
        format!("/api/v1/threads/{mine}"),
        &member,
        Some(json!({ "title": "Mine now" })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    drain(&mut owner_ws).await;
    drain(&mut member_ws).await;

    // Locked threads take replies only from moderators; posts stay
    // editable, and a retry of a reply from before the lock still answers.
    let before_lock = Uuid::now_v7().to_string();
    let (status, early) = post_with_key(
        &member,
        posts(&guide_id),
        json!({ "body": "just in time" }),
        Some(before_lock.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, locked) = call(
        Method::PATCH,
        format!("/api/v1/threads/{guide_id}"),
        &owner,
        Some(json!({ "locked": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(locked["locked"], true);
    let (status, body) =
        post_with_key(&member, posts(&guide_id), json!({ "body": "x" }), None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, again) = post_with_key(
        &member,
        posts(&guide_id),
        json!({ "body": "just in time" }),
        Some(before_lock),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["id"], early["id"]);
    let (status, _) =
        post_with_key(&owner, posts(&guide_id), json!({ "body": "Locked." }), None).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, edited) = call(
        Method::PATCH,
        format!("/api/v1/messages/{reply_id}"),
        &member,
        Some(json!({ "body": "edited" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert_eq!(edited["threadId"], guide_id.as_str());
    let (status, unlocked) = call(
        Method::PATCH,
        format!("/api/v1/threads/{guide_id}"),
        &owner,
        Some(json!({ "locked": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(unlocked["locked"], false);
    let (status, _) =
        post_with_key(&member, posts(&guide_id), json!({ "body": "open" }), None).await;
    assert_eq!(status, StatusCode::CREATED);
    drain(&mut owner_ws).await;
    drain(&mut member_ws).await;

    // The opening post goes with its thread only; replies go alone.
    let (status, body) = call(
        Method::DELETE,
        format!("/api/v1/messages/{guide_id}"),
        &owner,
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, _) = call(
        Method::DELETE,
        format!("/api/v1/messages/{reply_id}"),
        &member,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    drain(&mut owner_ws).await;
    drain(&mut member_ws).await;

    // Deleting threads: the author or a moderator, posts included.
    let (status, body) = call(
        Method::DELETE,
        format!("/api/v1/threads/{mine}"),
        &member,
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = call(
        Method::DELETE,
        format!("/api/v1/threads/{guide_id}"),
        &member,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let deleted =
        json!({ "type": "forum.thread.deleted", "threadId": guide_id, "channelId": forum });
    assert_eq!(next_event(&mut owner_ws).await, deleted);
    assert_eq!(next_event(&mut member_ws).await, deleted);
    quiet(&mut outsider_ws).await;
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM messages WHERE thread_id = $1")
        .bind(Uuid::parse_str(&guide_id).unwrap())
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
    let (status, body) = call(
        Method::GET,
        format!("/api/v1/threads/{guide_id}"),
        &member,
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, _) = call(
        Method::DELETE,
        format!("/api/v1/threads/{newer}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Without messages.send: no threads, replies or retitling.
    let everyone = role_id(&roles(&h, &owner, &unit).await, "everyone");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{forum}/overrides"),
            Some(&owner),
            Some(json!({ "roleId": everyone, "deny": ["messages.send"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = post_with_key(
        &member,
        threads(&forum),
        json!({ "title": "x", "body": "x" }),
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = post_with_key(&member, posts(&older), json!({ "body": "x" }), None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::PATCH,
        format!("/api/v1/threads/{older}"),
        &member,
        Some(json!({ "title": "x" })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    // Archived forums take no new threads, replies or changes.
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{forum}"),
            Some(&owner),
            Some(json!({ "name": "help", "topic": "", "categoryId": null, "position": 0, "archived": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = post_with_key(
        &owner,
        threads(&forum),
        json!({ "title": "x", "body": "x" }),
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = post_with_key(&owner, posts(&older), json!({ "body": "x" }), None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(
        Method::PATCH,
        format!("/api/v1/threads/{older}"),
        &owner,
        Some(json!({ "title": "x" })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    h.cleanup().await;
}

/// A response's status, headers and raw body.
async fn fetch(h: &Harness, request: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
    let response = h.app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, headers, bytes.to_vec())
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn message_attachments() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 68]).await;
    let (_, admin) = h.account("fa_admin", true).await;
    let (_, owner) = h.account("fa_owner", false).await;
    let (_, member) = h.account("fa_member", false).await;
    let (_, outsider) = h.account("fa_outsider", false).await;
    let admin = h.login(&admin).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let outsider = h.login(&outsider).await;
    let (_, _, before) = h
        .call(Method::GET, "/api/v1/admin/storage", Some(&admin), None)
        .await;

    let unit = community(&h, &owner, "Attachment Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, general) = h
        .call(
            Method::POST,
            &format!("{base}/channels"),
            Some(&owner),
            Some(json!({ "type": "text", "name": "general" })),
        )
        .await;
    let general = general["id"].as_str().unwrap().to_owned();

    let upload = |token: &str, channel: &str, name: &str, bytes: Vec<u8>, length: bool| {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(format!(
                "/api/v1/channels/{channel}/files?name={}",
                percent_encoded(name)
            ))
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "image/png");
        if length {
            request = request.header(header::CONTENT_LENGTH, bytes.len());
        }
        let request = request.body(Body::from(bytes)).unwrap();
        let h = &h;
        async move {
            let (status, _, body) = h.send(request).await;
            (status, body)
        }
    };
    let download = |token: &str, path: &str, range: Option<&str>| {
        let mut request = Request::builder()
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {token}"));
        if let Some(range) = range {
            request = request.header(header::RANGE, range);
        }
        fetch(&h, request.body(Body::empty()).unwrap())
    };
    let send = |token: &str, channel: &str, body: Value| {
        let (h, token, path) = (
            &h,
            token.to_owned(),
            format!("/api/v1/channels/{channel}/messages"),
        );
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&token), Some(body)).await;
            (status, body)
        }
    };

    // Uploading: the type comes from the bytes, not the client.
    let png: Vec<u8> = [b"\x89PNG\r\n\x1a\n".as_slice(), &[7; 100]].concat();
    let (status, shot) = upload(&member, &general, "hangar shot.png", png.clone(), true).await;
    assert_eq!(status, StatusCode::CREATED, "{shot}");
    assert_eq!(shot["name"], "hangar shot.png");
    assert_eq!(shot["sizeBytes"], 108);
    assert_eq!(shot["kind"], "image");
    let url = shot["url"].as_str().unwrap().to_owned();
    assert_eq!(
        url,
        format!("/api/v1/files/{}", shot["id"].as_str().unwrap())
    );
    let (status, svg) = upload(
        &member,
        &general,
        "logo.svg",
        b"<svg xmlns='http://www.w3.org/2000/svg'><script/></svg>".to_vec(),
        false,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(svg["kind"], "file");

    // Before sending: the uploader only.
    let (status, headers, bytes) = download(&member, &url, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, png);
    assert_eq!(headers[header::CONTENT_TYPE], "image/png");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(
        headers[header::CONTENT_SECURITY_POLICY],
        "default-src 'none'; sandbox"
    );
    assert_eq!(
        headers[header::CONTENT_DISPOSITION],
        "inline; filename*=UTF-8''hangar%20shot.png"
    );
    for token in [&owner, &outsider] {
        let (status, _, _) = download(token, &url, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    // Sending: with or without text; the channel's readers can download.
    let (status, message) = send(
        &member,
        &general,
        json!({ "attachmentIds": [svg["id"], shot["id"]] }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{message}");
    assert_eq!(message["body"], "");
    assert_eq!(message["attachments"], json!([svg, shot]));
    let (status, _, page) = h
        .call(
            Method::GET,
            &format!("/api/v1/channels/{general}/messages"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["attachments"], json!([svg, shot]));
    let (status, headers, bytes) = download(&owner, &url, Some("bytes=0-3")).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(bytes, &png[..4]);
    assert_eq!(headers[header::CONTENT_RANGE], "bytes 0-3/108");
    let (status, headers, _) = download(&owner, &url, Some("bytes=500-")).await;
    assert_eq!(status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(headers[header::CONTENT_RANGE], "bytes */108");
    // Not shown inline unless it is an image or a video.
    let (status, headers, _) = download(&owner, svg["url"].as_str().unwrap(), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "application/octet-stream");
    assert_eq!(
        headers[header::CONTENT_DISPOSITION],
        "attachment; filename*=UTF-8''logo.svg"
    );
    let (status, _, _) = download(&outsider, &url, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // An upload goes with one message, from its uploader, in its channel.
    let (status, body) = send(&member, &general, json!({ "attachmentIds": [shot["id"]] })).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (_, other) = upload(&member, &general, "other.png", png.clone(), true).await;
    let (status, body) = send(&owner, &general, json!({ "attachmentIds": [other["id"]] })).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let mut too_many = Vec::new();
    for _ in 0..11 {
        let (status, file) = upload(&member, &general, "dot", vec![b'.'], true).await;
        assert_eq!(status, StatusCode::CREATED, "{file}");
        too_many.push(file["id"].clone());
    }
    let (status, body) = send(&member, &general, json!({ "attachmentIds": too_many })).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = send(&member, &general, json!({ "body": " " })).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = upload(&member, &general, " ", png.clone(), true).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = upload(&member, &general, "empty.png", Vec::new(), false).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = upload(&outsider, &general, "x.png", png.clone(), true).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    // Only where one may post: not in another channel, an archived one, or
    // without messages.send.
    let make = |name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (_, _, channel) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": "text", "name": name })),
                )
                .await;
            channel["id"].as_str().unwrap().to_owned()
        }
    };
    let elsewhere = make("elsewhere").await;
    let (status, body) = send(
        &member,
        &elsewhere,
        json!({ "attachmentIds": [other["id"]] }),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let quiet = make("quiet").await;
    let everyone = role_id(&roles(&h, &owner, &unit).await, "everyone");
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{quiet}/overrides"),
            Some(&owner),
            Some(json!({ "roleId": everyone, "deny": ["messages.send"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = upload(&member, &quiet, "x.png", png.clone(), true).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{elsewhere}"),
            Some(&owner),
            Some(json!({ "name": "elsewhere", "topic": "", "categoryId": null, "position": 0, "archived": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = upload(&owner, &elsewhere, "x.png", png.clone(), true).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // Limits: per file, separately for direct messages, and per community.
    let (status, _, body) = h
        .call(Method::GET, "/api/v1/admin/storage", Some(&owner), None)
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/admin/storage",
            Some(&admin),
            Some(json!({ "maxUploadBytes": 0, "maxDirectUploadBytes": 1, "communityStorageBytes": -1 })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert_eq!(body["fields"].as_object().unwrap().len(), 2);
    let set = |limits: Value| {
        let (h, admin) = (&h, &admin);
        async move {
            let (status, _, body) = h
                .call(
                    Method::PUT,
                    "/api/v1/admin/storage",
                    Some(admin),
                    Some(limits),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    };
    set(json!({ "maxUploadBytes": 100, "maxDirectUploadBytes": 200, "communityStorageBytes": 1_000_000 })).await;
    // A declared length over the limit is refused before reading the body.
    let request = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/v1/channels/{general}/files?name=huge"))
        .header(header::AUTHORIZATION, format!("Bearer {member}"))
        .header(header::CONTENT_LENGTH, "1000000000")
        .body(Body::from(vec![b'.']))
        .unwrap();
    let (status, _, body) = h.send(request).await;
    assert_error(
        status,
        &body,
        StatusCode::PAYLOAD_TOO_LARGE,
        "file_too_large",
    );
    for length in [true, false] {
        let (status, body) = upload(&member, &general, "big.png", png.clone(), length).await;
        assert_error(
            status,
            &body,
            StatusCode::PAYLOAD_TOO_LARGE,
            "file_too_large",
        );
    }
    let (status, _, dm) = h
        .call(
            Method::POST,
            "/api/v1/direct-channels",
            Some(&member),
            Some(json!({ "userId": h.users[1] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{dm}");
    let dm = dm["id"].as_str().unwrap().to_owned();
    let (status, direct) = upload(&member, &dm, "dm.png", png.clone(), false).await;
    assert_eq!(status, StatusCode::CREATED, "{direct}");
    let (status, message) = send(
        &member,
        &dm,
        json!({ "body": "for you", "attachmentIds": [direct["id"]] }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{message}");
    let (status, _, bytes) = download(&owner, direct["url"].as_str().unwrap(), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, png);
    let (status, _, _) = download(&admin, direct["url"].as_str().unwrap(), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _, storage) = h
        .call(Method::GET, &format!("{base}/storage"), Some(&member), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    // The two sent files and the unsent ones; direct messages do not count.
    let used = 108 + 55 + 108 + 11;
    assert_eq!(
        storage,
        json!({ "usedBytes": used, "quotaBytes": 1_000_000, "maxUploadBytes": 100 })
    );
    let (status, _, body) = h
        .call(
            Method::GET,
            &format!("{base}/storage"),
            Some(&outsider),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    set(json!({ "maxUploadBytes": 1000, "maxDirectUploadBytes": 1000, "communityStorageBytes": used + 50 })).await;
    let queued = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM file_deletions")
            .fetch_one(&h.pool)
            .await
            .unwrap()
    };
    let before_full = queued().await;
    for length in [true, false] {
        let (status, body) = upload(&member, &general, "full.png", png.clone(), length).await;
        assert_error(status, &body, StatusCode::CONFLICT, "storage_full");
    }
    // Refused before reading (with a length) stores nothing; refused after
    // storing, the object is queued for deletion in case removing it fails.
    assert_eq!(queued().await, before_full + 1);
    let (status, _) = upload(&member, &dm, "dm.png", png.clone(), true).await;
    assert_eq!(status, StatusCode::CREATED);

    // Deleting a message deletes its files; unsent uploads expire after a
    // day. The cleanup removes their bytes.
    let message_id = page["items"][0]["id"].as_str().unwrap().to_owned();
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("/api/v1/messages/{message_id}"),
            Some(&member),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = download(&member, &url, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let other_id = Uuid::parse_str(other["id"].as_str().unwrap()).unwrap();
    sqlx::query(
        "UPDATE files SET created_at = now() - interval '25 hours'
         WHERE community_id = $1 AND message_id IS NULL",
    )
    .bind(Uuid::parse_str(&unit).unwrap())
    .execute(&h.pool)
    .await
    .unwrap();
    let shot_id = Uuid::parse_str(shot["id"].as_str().unwrap()).unwrap();
    for id in [shot_id, other_id] {
        assert!(h.storage.exists(&format!("objects/{id}")).await.unwrap());
    }
    muster_server::files::purge(&h.pool, &h.storage)
        .await
        .unwrap();
    for id in [shot_id, other_id] {
        assert!(!h.storage.exists(&format!("objects/{id}")).await.unwrap());
    }
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM file_deletions")
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(queued, 0);
    let (_, _, storage) = h
        .call(Method::GET, &format!("{base}/storage"), Some(&member), None)
        .await;
    assert_eq!(storage["usedBytes"], 0);

    // Put the instance's limits back for the other tests.
    set(before).await;
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn community_emotes() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 69]).await;
    let (_, owner) = h.account("em_owner", false).await;
    let (_, member) = h.account("em_member", false).await;
    let (_, outsider) = h.account("em_outsider", false).await;
    let (_, admin) = h.account("em_admin", true).await;
    let admin = h.login(&admin).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let outsider = h.login(&outsider).await;

    let unit = community(&h, &owner, "Emote Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let add = |token: &str, name: &str, bytes: Vec<u8>| {
        let request = Request::builder()
            .method(Method::POST)
            .uri(format!("{base}/emotes?name={}", percent_encoded(name)))
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_LENGTH, bytes.len())
            .body(Body::from(bytes))
            .unwrap();
        let h = &h;
        async move {
            let (status, _, body) = h.send(request).await;
            (status, body)
        }
    };
    let get = |token: &str, path: String| {
        let request = Request::builder()
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        fetch(&h, request)
    };
    let png: Vec<u8> = [b"\x89PNG\r\n\x1a\n".as_slice(), &[1; 40]].concat();
    let gif: Vec<u8> = [b"GIF89a".as_slice(), &[2; 20]].concat();

    // Adding: emotes.manage only; images only.
    let (status, o7) = add(&owner, "o7", png.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{o7}");
    assert_eq!(o7["name"], "o7");
    assert_eq!(o7["communityId"], unit.as_str());
    assert_eq!(o7["animated"], false);
    let o7_url = o7["url"].as_str().unwrap().to_owned();
    assert_eq!(
        o7_url,
        format!("/api/v1/emotes/{}", o7["id"].as_str().unwrap())
    );
    let (status, gg) = add(&owner, "gg", gif.clone()).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(gg["animated"], true);
    let (status, body) = add(&member, "mine", png.clone()).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = add(&outsider, "mine", png.clone()).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    for bad in ["x", "has space", "colon:", &"x".repeat(33)] {
        let (status, body) = add(&owner, bad, png.clone()).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }
    let (status, body) = add(&owner, "O7", png.clone()).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    // Refused before reading the image.
    let (status, body) = add(&owner, "O7", b"<svg/>".to_vec()).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = add(&owner, "logo", b"<svg/>".to_vec()).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let mut big = png.clone();
    big.resize(256 * 1024 + 1, 0);
    let (status, body) = add(&owner, "big", big).await;
    assert_error(
        status,
        &body,
        StatusCode::PAYLOAD_TOO_LARGE,
        "file_too_large",
    );

    // Members list and download them; nobody else sees them.
    let (status, _, list) = h
        .call(Method::GET, &format!("{base}/emotes"), Some(&member), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list, json!([gg, o7]));
    let (status, headers, bytes) = get(&member, o7_url.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, png);
    assert_eq!(headers[header::CONTENT_TYPE], "image/png");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    let (status, _, _) = get(&outsider, o7_url.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, body) = h
        .call(
            Method::GET,
            &format!("{base}/emotes"),
            Some(&outsider),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    // They count against the community's storage.
    let (_, _, storage) = h
        .call(Method::GET, &format!("{base}/storage"), Some(&member), None)
        .await;
    assert_eq!(storage["usedBytes"], png.len() + gif.len());
    let (_, _, limits) = h
        .call(Method::GET, "/api/v1/admin/storage", Some(&admin), None)
        .await;
    let mut full = limits.clone();
    full["communityStorageBytes"] = storage["usedBytes"].clone();
    let (status, _, _) = h
        .call(
            Method::PUT,
            "/api/v1/admin/storage",
            Some(&admin),
            Some(full),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = add(&owner, "full", png.clone()).await;
    assert_error(status, &body, StatusCode::CONFLICT, "storage_full");
    let (status, _, _) = h
        .call(
            Method::PUT,
            "/api/v1/admin/storage",
            Some(&admin),
            Some(limits),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Renaming.
    let rename = |token: &str, id: &Value, name: &str| {
        let (h, token, path, name) = (
            &h,
            token.to_owned(),
            format!("/api/v1/emotes/{}", id.as_str().unwrap()),
            name.to_owned(),
        );
        async move {
            let (status, _, body) = h
                .call(
                    Method::PATCH,
                    &path,
                    Some(&token),
                    Some(json!({ "name": name })),
                )
                .await;
            (status, body)
        }
    };
    let (status, renamed) = rename(&owner, &o7["id"], "salute").await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["name"], "salute");
    let (status, body) = rename(&owner, &o7["id"], "GG").await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = rename(&owner, &o7["id"], "no way").await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = rename(&member, &o7["id"], "mine").await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, body) = h
        .call(
            Method::DELETE,
            &format!("/api/v1/emotes/{}", o7["id"].as_str().unwrap()),
            Some(&member),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = rename(&outsider, &o7["id"], "mine").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // emotes.manage can be granted like any community permission.
    let (status, _, role) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner),
            Some(json!({ "name": "Artists", "permissions": ["emotes.manage"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{role}");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!(
                "{base}/members/{}/roles/{}",
                h.users[1],
                role["id"].as_str().unwrap()
            ),
            Some(&owner),
            None,
        )
        .await;
    assert!(status.is_success(), "{status} {body}");
    let (status, mine) = add(&member, "mine", png.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{mine}");

    // Deleting; the image goes with the file cleanup.
    let delete = |token: &str, id: &Value| {
        let (h, token, path) = (
            &h,
            token.to_owned(),
            format!("/api/v1/emotes/{}", id.as_str().unwrap()),
        );
        async move { h.call(Method::DELETE, &path, Some(&token), None).await.0 }
    };
    assert_eq!(delete(&outsider, &gg["id"]).await, StatusCode::NOT_FOUND);
    assert_eq!(delete(&member, &gg["id"]).await, StatusCode::NO_CONTENT);
    let (status, _, _) = get(&owner, gg["url"].as_str().unwrap().to_owned()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let gg_key = format!("objects/{}", gg["id"].as_str().unwrap());
    assert!(h.storage.exists(&gg_key).await.unwrap());
    muster_server::files::purge(&h.pool, &h.storage)
        .await
        .unwrap();
    assert!(!h.storage.exists(&gg_key).await.unwrap());

    let (_, _, audit) = h
        .call(
            Method::GET,
            &format!("{base}/audit?limit=100"),
            Some(&owner),
            None,
        )
        .await;
    let actions: Vec<&str> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["action"].as_str().unwrap())
        .filter(|action| action.starts_with("emote."))
        .collect();
    assert_eq!(
        actions,
        [
            "emote.delete",
            "emote.create",
            "emote.rename",
            "emote.create",
            "emote.create"
        ]
    );

    h.cleanup().await;
}

/// A save whose write fails stores nothing, so it uses up nothing.
#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn a_failed_document_save_uses_up_nothing() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 2, 204]).await;
    let (_, owner) = h.account("df_owner", false).await;
    let owner = h.login(&owner).await;
    let unit = community(&h, &owner, "Failing Docs").await;
    let (status, _, wiki) = h
        .call(
            Method::POST,
            &format!("/api/v1/communities/{unit}/channels"),
            Some(&owner),
            Some(json!({ "type": "documents", "name": "wiki" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{wiki}");
    let (status, _, made) = h
        .call(
            Method::POST,
            &format!(
                "/api/v1/channels/{}/documents",
                wiki["id"].as_str().unwrap()
            ),
            Some(&owner),
            Some(json!({ "title": "Orders", "markdown": "v0" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let content = format!("/api/v1/documents/{}/content", made["id"].as_str().unwrap());
    // The database refuses revisions with this note: at the insert, or
    // only at commit.
    sqlx::query(
        "CREATE OR REPLACE FUNCTION test_refuse_revision() RETURNS trigger
         LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'refused by the test'; END $$",
    )
    .execute(&h.pool)
    .await
    .unwrap();
    let triggers = [
        "CREATE TRIGGER test_refuse_revision BEFORE INSERT ON document_revisions
         FOR EACH ROW WHEN (NEW.note = 'refuse me') EXECUTE FUNCTION test_refuse_revision()",
        "CREATE CONSTRAINT TRIGGER test_refuse_revision AFTER INSERT ON document_revisions
         DEFERRABLE INITIALLY DEFERRED
         FOR EACH ROW WHEN (NEW.note = 'refuse me') EXECUTE FUNCTION test_refuse_revision()",
    ];
    for attempt in 0..70 {
        if attempt % 35 == 0 {
            for statement in [
                "DROP TRIGGER IF EXISTS test_refuse_revision ON document_revisions",
                triggers[attempt / 35],
            ] {
                sqlx::query(statement).execute(&h.pool).await.unwrap();
            }
        }
        let (status, _, body) = h
            .call(
                Method::PUT,
                &content,
                Some(&owner),
                Some(json!({ "markdown": format!("v{attempt}x"), "baseRevision": 1, "note": "refuse me" })),
            )
            .await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    }
    for statement in [
        "DROP TRIGGER test_refuse_revision ON document_revisions",
        "DROP FUNCTION test_refuse_revision()",
    ] {
        sqlx::query(statement).execute(&h.pool).await.unwrap();
    }
    let (status, _, body) = h
        .call(
            Method::PUT,
            &content,
            Some(&owner),
            Some(json!({ "markdown": "v1", "baseRevision": 1 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["revision"], 2);
    h.cleanup().await;
}

/// Saves sent at once cannot together store more than the limit.
#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn concurrent_document_saves_keep_to_the_limit() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 2, 206]).await;
    let (_, owner) = h.account("dc_owner", false).await;
    let owner = h.login(&owner).await;
    let unit = community(&h, &owner, "Busy Docs").await;
    let (status, _, wiki) = h
        .call(
            Method::POST,
            &format!("/api/v1/communities/{unit}/channels"),
            Some(&owner),
            Some(json!({ "type": "documents", "name": "wiki" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{wiki}");
    let mut contents = Vec::new();
    for n in 0..40 {
        let (status, _, made) = h
            .call(
                Method::POST,
                &format!(
                    "/api/v1/channels/{}/documents",
                    wiki["id"].as_str().unwrap()
                ),
                Some(&owner),
                Some(json!({ "title": format!("Doc {n}"), "markdown": "v0" })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        contents.push(format!(
            "/api/v1/documents/{}/content",
            made["id"].as_str().unwrap()
        ));
    }
    // Each revision takes a while to store, so the saves overlap.
    for statement in [
        "CREATE OR REPLACE FUNCTION test_slow_revision() RETURNS trigger
         LANGUAGE plpgsql AS $$ BEGIN PERFORM pg_sleep(0.05); RETURN NEW; END $$",
        "CREATE TRIGGER test_slow_revision BEFORE INSERT ON document_revisions
         FOR EACH ROW EXECUTE FUNCTION test_slow_revision()",
    ] {
        sqlx::query(statement).execute(&h.pool).await.unwrap();
    }
    let saves = contents.iter().map(|content| {
        h.call(
            Method::PUT,
            content,
            Some(&owner),
            Some(json!({ "markdown": "v1", "baseRevision": 1 })),
        )
    });
    let statuses: Vec<StatusCode> = futures_util::future::join_all(saves)
        .await
        .into_iter()
        .map(|(status, _, _)| status)
        .collect();
    for statement in [
        "DROP TRIGGER test_slow_revision ON document_revisions",
        "DROP FUNCTION test_slow_revision()",
    ] {
        sqlx::query(statement).execute(&h.pool).await.unwrap();
    }
    let stored = statuses.iter().filter(|s| **s == StatusCode::OK).count();
    let refused = statuses
        .iter()
        .filter(|s| **s == StatusCode::TOO_MANY_REQUESTS)
        .count();
    assert_eq!((stored, refused), (30, 10), "{statuses:?}");
    h.cleanup().await;
}

/// Each stored revision is a full copy, so saving and restoring are
/// limited per account; what stores nothing does not count.
#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn document_revisions_are_limited() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 2, 203]).await;
    let (_, owner) = h.account("dl_owner", false).await;
    let (_, reader) = h.account("dl_reader", false).await;
    let owner = h.login(&owner).await;
    let reader = h.login(&reader).await;
    let unit = community(&h, &owner, "Limited Docs").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&reader),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, wiki) = h
        .call(
            Method::POST,
            &format!("{base}/channels"),
            Some(&owner),
            Some(json!({ "type": "documents", "name": "wiki" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{wiki}");
    let (status, _, made) = h
        .call(
            Method::POST,
            &format!(
                "/api/v1/channels/{}/documents",
                wiki["id"].as_str().unwrap()
            ),
            Some(&owner),
            Some(json!({ "title": "Orders", "markdown": "v0" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let document = format!("/api/v1/documents/{}", made["id"].as_str().unwrap());
    // Published, so the reader sees it and is refused as a non-editor.
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("{document}/publish"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let save = |token: &str, markdown: String, base: i64| {
        let (h, token, path) = (&h, token.to_owned(), format!("{document}/content"));
        async move {
            let (status, _, body) = h
                .call(
                    Method::PUT,
                    &path,
                    Some(&token),
                    Some(json!({ "markdown": markdown, "baseRevision": base })),
                )
                .await;
            (status, body)
        }
    };
    let restore = |revision: i64| {
        let (h, owner, path) = (
            &h,
            owner.clone(),
            format!("{document}/revisions/{revision}/restore"),
        );
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&owner), None).await;
            (status, body)
        }
    };
    // Unchanged saves and restores, stale saves and refused saves store
    // nothing and use up nothing.
    for _ in 0..40 {
        let (status, body) = save(&owner, "v0".into(), 1).await;
        assert_eq!(body["revision"], 1, "{status} {body}");
        let (status, body) = restore(1).await;
        assert_eq!(body["revision"], 1, "{status} {body}");
        let (status, body) = save(&owner, "stale".into(), 0).await;
        assert_error(status, &body, StatusCode::CONFLICT, "revision_conflict");
        let (status, body) = save(&reader, "mine".into(), 1).await;
        assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    }
    // Stored revisions, by saving or restoring, are limited.
    let mut revision = 1;
    let (status, body) = loop {
        let (status, body) = if revision % 2 == 0 {
            restore(1).await
        } else {
            save(&owner, format!("v{revision}"), revision).await
        };
        if status != StatusCode::OK || revision == 100 {
            break (status, body);
        }
        revision += 1;
        assert_eq!(body["revision"], revision, "{body}");
    };
    assert_error(status, &body, StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    assert_eq!(revision, 31, "30 revisions a minute");
    // Revision 2 is not the current text, so restoring it would store one.
    let (status, body) = restore(2).await;
    assert_error(status, &body, StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn channel_documents() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 70]).await;
    let (_, owner) = h.account("dc_owner", false).await;
    let (editor_id, editor) = h.account("dc_editor", false).await;
    let (_, reader) = h.account("dc_reader", false).await;
    let (_, outsider) = h.account("dc_outsider", false).await;
    let owner = h.login(&owner).await;
    let editor = h.login(&editor).await;
    let reader = h.login(&reader).await;
    let outsider = h.login(&outsider).await;

    let unit = community(&h, &owner, "Docs Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    for token in [&editor, &reader] {
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, _) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let wiki = channel("documents", "wiki").await;
    let other_wiki = channel("documents", "other").await;
    let general = channel("text", "general").await;
    let (status, _, role) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner),
            Some(json!({ "name": "Editors", "permissions": ["documents.edit"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{role}");
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!(
                "{base}/members/{editor_id}/roles/{}",
                role["id"].as_str().unwrap()
            ),
            Some(&owner),
            None,
        )
        .await;
    assert!(status.is_success());

    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let docs = |channel: &str| format!("/api/v1/channels/{channel}/documents");
    let doc = |id: &Value| format!("/api/v1/documents/{}", id.as_str().unwrap());

    // Editors create drafts; nobody else sees them.
    let (status, body) = call(
        Method::POST,
        docs(&wiki),
        &reader,
        Some(json!({ "title": "Mine" })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, handbook) = call(
        Method::POST,
        docs(&wiki),
        &editor,
        Some(json!({ "title": " Handbook ", "markdown": "# Hi" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{handbook}");
    assert_eq!(handbook["title"], "Handbook");
    assert_eq!(handbook["status"], "draft");
    assert_eq!(handbook["revision"], 1);
    assert_eq!(handbook["spaceId"], wiki.as_str());
    assert_eq!(handbook["parentId"], Value::Null);
    let (status, ops) = call(
        Method::POST,
        docs(&wiki),
        &editor,
        Some(json!({ "title": "Ops", "parentId": handbook["id"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ops}");
    assert_eq!(ops["parentId"], handbook["id"]);
    let (_, list) = call(Method::GET, docs(&wiki), &reader, None).await;
    assert_eq!(list, json!([]));
    let (status, body) = call(Method::GET, doc(&handbook["id"]), &reader, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = call(
        Method::GET,
        format!("{}/content", doc(&handbook["id"])),
        &reader,
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (_, list) = call(Method::GET, docs(&wiki), &editor, None).await;
    assert_eq!(list.as_array().unwrap().len(), 2);
    let (status, body) = call(Method::GET, docs(&general), &reader, None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(Method::GET, docs(&wiki), &outsider, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    for bad in [
        json!({ "title": " " }),
        json!({ "title": "x".repeat(121) }),
        json!({ "title": "x", "parentId": Uuid::now_v7() }),
    ] {
        let (status, body) = call(Method::POST, docs(&wiki), &editor, Some(bad)).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }
    let (status, body) = call(
        Method::POST,
        docs(&other_wiki),
        &editor,
        Some(json!({ "title": "x", "parentId": handbook["id"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");

    // Publishing: a published page under a draft shows at the top level.
    let (status, published) = call(
        Method::POST,
        format!("{}/publish", doc(&ops["id"])),
        &editor,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{published}");
    assert_eq!(published["status"], "published");
    let (status, body) = call(
        Method::POST,
        format!("{}/publish", doc(&handbook["id"])),
        &reader,
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (_, list) = call(Method::GET, docs(&wiki), &reader, None).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], ops["id"]);
    assert_eq!(list[0]["parentId"], Value::Null);
    call(
        Method::POST,
        format!("{}/publish", doc(&handbook["id"])),
        &editor,
        None,
    )
    .await;
    let (_, list) = call(Method::GET, docs(&wiki), &reader, None).await;
    let titles: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|node| node["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Handbook", "Ops"]);
    assert_eq!(list[1]["parentId"], handbook["id"]);

    // Saving needs the revision it was based on.
    let content = format!("{}/content", doc(&handbook["id"]));
    let (status, current) = call(Method::GET, content.clone(), &reader, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        current,
        json!({ "id": handbook["id"], "markdown": "# Hi", "revision": 1 })
    );
    let (status, saved) = call(
        Method::PUT,
        content.clone(),
        &editor,
        Some(json!({ "markdown": "# Hello", "baseRevision": 1, "note": "Greeting" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["revision"], 2);
    let (status, body) = call(
        Method::PUT,
        content.clone(),
        &owner,
        Some(json!({ "markdown": "# Lost", "baseRevision": 1 })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "revision_conflict");
    let (status, body) = call(
        Method::PUT,
        content.clone(),
        &reader,
        Some(json!({ "markdown": "# Mine", "baseRevision": 2 })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::PUT,
        content.clone(),
        &editor,
        Some(json!({ "markdown": "x", "baseRevision": 2, "note": "a\nb" })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    // Saving what is already there stores nothing.
    let (status, body) = call(
        Method::PUT,
        content.clone(),
        &editor,
        Some(json!({ "markdown": "# Hello", "baseRevision": 2 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["revision"], 2, "{body}");

    // History: newest first, in pages; restoring adds a revision.
    let revisions = format!("{}/revisions", doc(&handbook["id"]));
    let (status, page) = call(Method::GET, format!("{revisions}?limit=1"), &reader, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["revision"], 2);
    assert_eq!(page["items"][0]["note"], "Greeting");
    assert_eq!(page["items"][0]["authorId"], editor_id.to_string());
    let cursor = page["nextCursor"].as_str().unwrap().to_owned();
    let (_, page) = call(
        Method::GET,
        format!("{revisions}?limit=1&cursor={cursor}"),
        &reader,
        None,
    )
    .await;
    assert_eq!(page["items"][0]["revision"], 1);
    assert_eq!(page["nextCursor"], Value::Null);
    let (status, first) = call(Method::GET, format!("{revisions}/1"), &reader, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["markdown"], "# Hi");
    let (status, body) = call(Method::GET, format!("{revisions}/9"), &reader, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = call(
        Method::POST,
        format!("{revisions}/1/restore"),
        &reader,
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, restored) = call(
        Method::POST,
        format!("{revisions}/1/restore"),
        &editor,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{restored}");
    assert_eq!(restored["revision"], 3);
    assert_eq!(restored["markdown"], "# Hi");
    let (_, page) = call(Method::GET, revisions.clone(), &reader, None).await;
    assert_eq!(page["items"][0]["note"], "Restored revision 1");
    assert_eq!(page["items"].as_array().unwrap().len(), 3);

    // A reader racing an unpublish waits for it, then sees nothing.
    let handbook_id = Uuid::parse_str(handbook["id"].as_str().unwrap()).unwrap();
    let mut unpublishing = h.pool.begin().await.unwrap();
    sqlx::query("UPDATE documents SET status = 'draft' WHERE id = $1")
        .bind(handbook_id)
        .execute(&mut *unpublishing)
        .await
        .unwrap();
    let ((status, body), ()) =
        tokio::join!(call(Method::GET, content.clone(), &reader, None), async {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            unpublishing.commit().await.unwrap();
        });
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    call(
        Method::POST,
        format!("{}/publish", doc(&handbook["id"])),
        &editor,
        None,
    )
    .await;

    // Moving: within the channel, never below itself.
    let (status, body) = call(
        Method::PATCH,
        doc(&handbook["id"]),
        &editor,
        Some(json!({ "parentId": ops["id"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = call(
        Method::PATCH,
        doc(&handbook["id"]),
        &editor,
        Some(json!({ "parentId": handbook["id"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, moved) = call(
        Method::PATCH,
        doc(&ops["id"]),
        &editor,
        Some(json!({ "parentId": null, "title": "Operations" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(moved["parentId"], Value::Null);
    assert_eq!(moved["title"], "Operations");
    let (status, kept) = call(
        Method::PATCH,
        doc(&ops["id"]),
        &editor,
        Some(json!({ "title": "Ops" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(kept["parentId"], Value::Null, "an absent parentId keeps it");
    call(
        Method::PATCH,
        doc(&ops["id"]),
        &editor,
        Some(json!({ "parentId": handbook["id"] })),
    )
    .await;
    // Moves take turns, so racing ones cannot make a loop: with C under A,
    // moving A under B while B moves under C waits, then sees the loop.
    let (_, a) = call(
        Method::POST,
        docs(&wiki),
        &editor,
        Some(json!({ "title": "A" })),
    )
    .await;
    let (_, b) = call(
        Method::POST,
        docs(&wiki),
        &editor,
        Some(json!({ "title": "B" })),
    )
    .await;
    let (_, c) = call(
        Method::POST,
        docs(&wiki),
        &editor,
        Some(json!({ "title": "C", "parentId": a["id"] })),
    )
    .await;
    let mut moving = h.pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('documents:' || $1::text, 0))")
        .bind(Uuid::parse_str(&wiki).unwrap())
        .execute(&mut *moving)
        .await
        .unwrap();
    sqlx::query("UPDATE documents SET parent_id = $1 WHERE id = $2")
        .bind(Uuid::parse_str(c["id"].as_str().unwrap()).unwrap())
        .bind(Uuid::parse_str(b["id"].as_str().unwrap()).unwrap())
        .execute(&mut *moving)
        .await
        .unwrap();
    let ((status, body), ()) = tokio::join!(
        call(
            Method::PATCH,
            doc(&a["id"]),
            &editor,
            Some(json!({ "parentId": b["id"] }))
        ),
        async {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            moving.commit().await.unwrap();
        }
    );
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = call(
        Method::PATCH,
        doc(&ops["id"]),
        &editor,
        Some(json!({ "status": "hidden" })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = call(
        Method::PATCH,
        doc(&ops["id"]),
        &reader,
        Some(json!({ "title": "Mine" })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    // Comments: with messages.send, on documents one can see.
    let comments = format!("{}/comments", doc(&handbook["id"]));
    let (status, note) = call(
        Method::POST,
        comments.clone(),
        &reader,
        Some(json!({ "anchor": "intro", "body": "Typo here" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{note}");
    assert_eq!(note["anchor"], "intro");
    let (status, reply) = call(
        Method::POST,
        comments.clone(),
        &editor,
        Some(json!({ "body": "Fixed" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = call(
        Method::POST,
        comments.clone(),
        &reader,
        Some(json!({ "body": " " })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = call(
        Method::POST,
        comments.clone(),
        &outsider,
        Some(json!({ "body": "hi" })),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (_, page) = call(Method::GET, comments.clone(), &reader, None).await;
    assert_eq!(page["items"], json!([note, reply]));
    let comment = |id: &Value| format!("/api/v1/document-comments/{}", id.as_str().unwrap());
    let (status, edited) = call(
        Method::PUT,
        comment(&note["id"]),
        &reader,
        Some(json!({ "body": "Typo in the intro" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(edited["body"], "Typo in the intro");
    let (status, body) = call(
        Method::PUT,
        comment(&note["id"]),
        &editor,
        Some(json!({ "body": "Mine now" })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(Method::DELETE, comment(&reply["id"]), &reader, None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = call(Method::DELETE, comment(&note["id"]), &editor, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, kept) = call(
        Method::POST,
        comments.clone(),
        &reader,
        Some(json!({ "body": "Second thought" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    // Without messages.send, no commenting or editing; deleting one's own
    // comment stays possible, as for messages.
    let everyone = role_id(&roles(&h, &owner, &unit).await, "everyone");
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{wiki}/overrides"),
            Some(&owner),
            Some(json!({ "roleId": everyone, "deny": ["messages.send"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(
        Method::POST,
        comments.clone(),
        &reader,
        Some(json!({ "body": "hi" })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::PUT,
        comment(&kept["id"]),
        &reader,
        Some(json!({ "body": "Changed" })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = call(Method::DELETE, comment(&kept["id"]), &reader, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Unpublishing hides it again.
    call(
        Method::PATCH,
        doc(&ops["id"]),
        &editor,
        Some(json!({ "status": "draft" })),
    )
    .await;
    let (status, body) = call(Method::GET, doc(&ops["id"]), &reader, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Archived channels take no changes.
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{wiki}"),
            Some(&owner),
            Some(json!({ "name": "wiki", "topic": "", "categoryId": null, "position": 0, "archived": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = call(
        Method::PUT,
        content.clone(),
        &editor,
        Some(json!({ "markdown": "x", "baseRevision": 3 })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(
        Method::POST,
        docs(&wiki),
        &editor,
        Some(json!({ "title": "x" })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    let (status, body) = call(Method::DELETE, doc(&handbook["id"]), &editor, None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(Method::DELETE, comment(&reply["id"]), &editor, None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{wiki}"),
            Some(&owner),
            Some(json!({ "name": "wiki", "topic": "", "categoryId": null, "position": 0, "archived": false })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Deleting takes the documents below it.
    let (status, body) = call(Method::DELETE, doc(&handbook["id"]), &reader, None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = call(Method::DELETE, doc(&handbook["id"]), &editor, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(Method::GET, doc(&ops["id"]), &editor, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn channel_pages() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 71]).await;
    let (_, owner) = h.account("pg_owner", false).await;
    let (member_id, member) = h.account("pg_member", false).await;
    let (_, outsider) = h.account("pg_outsider", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let outsider = h.login(&outsider).await;

    let unit = community(&h, &owner, "Pages Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let welcome = channel("welcome", "welcome").await;
    let rules = channel("rules", "rules").await;
    let general = channel("text", "general").await;
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let page = |channel: &str| format!("/api/v1/channels/{channel}/page");

    // An unwritten page is empty, at revision 0.
    let (status, empty) = call(Method::GET, page(&welcome), &member, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        empty,
        json!({ "id": welcome, "markdown": "", "revision": 0, "updatedAt": null })
    );
    let (status, body) = call(Method::GET, page(&welcome), &outsider, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = call(Method::GET, page(&general), &member, None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // channels.manage writes it; saves name the revision they build on.
    let (status, body) = call(
        Method::PUT,
        page(&welcome),
        &member,
        Some(json!({ "markdown": "Hi", "baseRevision": 0 })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, written) = call(
        Method::PUT,
        page(&welcome),
        &owner,
        Some(json!({ "markdown": "# Welcome aboard", "baseRevision": 0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{written}");
    assert_eq!(written["revision"], 1);
    assert_eq!(written["markdown"], "# Welcome aboard");
    assert!(written["updatedAt"].is_string());
    let (status, body) = call(
        Method::PUT,
        page(&welcome),
        &owner,
        Some(json!({ "markdown": "Lost", "baseRevision": 0 })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "revision_conflict");
    let (status, body) = call(
        Method::PUT,
        page(&welcome),
        &owner,
        Some(json!({ "markdown": "bell\u{7}", "baseRevision": 1 })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (_, read) = call(Method::GET, page(&welcome), &member, None).await;
    assert_eq!(read["markdown"], "# Welcome aboard");

    // Rules: accepting is recorded per revision.
    let (status, body) = call(
        Method::POST,
        format!("{}/accept", page(&rules)),
        &member,
        Some(json!({ "revision": 0 })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    call(
        Method::PUT,
        page(&rules),
        &owner,
        Some(json!({ "markdown": "1. Be decent", "baseRevision": 0 })),
    )
    .await;
    let (_, unread) = call(Method::GET, page(&rules), &member, None).await;
    assert_eq!(unread["acceptedRevision"], Value::Null);
    assert!(unread.as_object().unwrap().contains_key("acceptedRevision"));
    let (status, body) = call(
        Method::POST,
        format!("{}/accept", page(&rules)),
        &member,
        Some(json!({ "revision": 5 })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "revision_conflict");
    let (status, accepted) = call(
        Method::POST,
        format!("{}/accept", page(&rules)),
        &member,
        Some(json!({ "revision": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    assert_eq!(accepted["acceptedRevision"], 1);
    let (status, body) = call(
        Method::POST,
        format!("{}/accept", page(&welcome)),
        &member,
        Some(json!({ "revision": 1 })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    // New rules: the old acceptance shows, for the client to ask again.
    call(
        Method::PUT,
        page(&rules),
        &owner,
        Some(json!({ "markdown": "1. Be decent\n2. No spam", "baseRevision": 1 })),
    )
    .await;
    let (_, changed) = call(Method::GET, page(&rules), &member, None).await;
    assert_eq!(changed["revision"], 2);
    assert_eq!(changed["acceptedRevision"], 1);

    // Moderators see current members' acceptances.
    let acceptances = format!("{}/acceptances", page(&rules));
    let (status, body) = call(Method::GET, acceptances.clone(), &member, None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, list) = call(Method::GET, acceptances.clone(), &owner, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert_eq!(list["items"][0]["userId"], member_id.to_string());
    assert_eq!(list["items"][0]["revision"], 1);
    let (status, _) = call(Method::POST, format!("{base}/leave"), &member, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, list) = call(Method::GET, acceptances.clone(), &owner, None).await;
    assert_eq!(list["items"], json!([]));

    // Archived channels keep their page, and acceptances, as they are.
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{rules}"),
            Some(&owner),
            Some(json!({ "name": "rules", "topic": "", "categoryId": null, "position": 0, "archived": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = call(
        Method::POST,
        format!("{}/accept", page(&rules)),
        &owner,
        Some(json!({ "revision": 2 })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{welcome}"),
            Some(&owner),
            Some(json!({ "name": "welcome", "topic": "", "categoryId": null, "position": 0, "archived": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = call(
        Method::PUT,
        page(&welcome),
        &owner,
        Some(json!({ "markdown": "x", "baseRevision": 1 })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn blog_posts() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 72]).await;
    let (_, owner) = h.account("bl_owner", false).await;
    let (_, reader) = h.account("bl_reader", false).await;
    let (_, outsider) = h.account("bl_outsider", false).await;
    let owner = h.login(&owner).await;
    let reader = h.login(&reader).await;
    let outsider = h.login(&outsider).await;

    let unit = community(&h, &owner, "Blog Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&reader),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let blog = channel("blog", "news").await;
    let wiki = channel("documents", "wiki").await;
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let docs = format!("/api/v1/channels/{blog}/documents");
    let posts = format!("/api/v1/channels/{blog}/posts");
    let doc = |id: &Value| format!("/api/v1/documents/{}", id.as_str().unwrap());
    let write = |title: &'static str| {
        let (call, owner, docs) = (&call, &owner, docs.clone());
        async move {
            let (status, post) = call(
                Method::POST,
                docs,
                owner,
                Some(json!({ "title": title, "markdown": "Words" })),
            )
            .await;
            assert_eq!(status, StatusCode::CREATED, "{post}");
            assert_eq!(post["publishedAt"], Value::Null);
            post
        }
    };
    let publish = |id: &Value| {
        let (call, owner, path) = (&call, &owner, format!("{}/publish", doc(id)));
        async move {
            let (status, node) = call(Method::POST, path, owner, None).await;
            assert_eq!(status, StatusCode::OK, "{node}");
            node
        }
    };

    // Posts: published ones, newest first; drafts stay out.
    let first = write("Patch notes").await;
    let first_published = publish(&first["id"]).await;
    assert!(first_published["publishedAt"].is_string());
    let second = write("Event recap").await;
    publish(&second["id"]).await;
    write("Draft").await;
    let (status, page) = call(Method::GET, posts.clone(), &reader, None).await;
    assert_eq!(status, StatusCode::OK);
    let titles: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|post| post["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Event recap", "Patch notes"]);
    let (_, page) = call(Method::GET, format!("{posts}?limit=1"), &reader, None).await;
    assert_eq!(page["items"][0]["id"], second["id"]);
    let cursor = page["nextCursor"].as_str().unwrap().to_owned();
    let (_, page) = call(
        Method::GET,
        format!("{posts}?limit=1&cursor={cursor}"),
        &reader,
        None,
    )
    .await;
    assert_eq!(page["items"][0]["id"], first["id"]);
    assert_eq!(page["nextCursor"], Value::Null);
    let (status, body) = call(Method::GET, format!("{posts}?cursor=nope"), &reader, None).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");

    // Unpublishing hides a post; publishing it again keeps its date.
    call(
        Method::PATCH,
        doc(&first["id"]),
        &owner,
        Some(json!({ "status": "draft" })),
    )
    .await;
    let (_, page) = call(Method::GET, posts.clone(), &reader, None).await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    let again = publish(&first["id"]).await;
    assert_eq!(again["publishedAt"], first_published["publishedAt"]);
    let (_, page) = call(Method::GET, posts.clone(), &reader, None).await;
    assert_eq!(page["items"][0]["id"], second["id"]);

    // Posts are not nested.
    let (status, body) = call(
        Method::POST,
        docs.clone(),
        &owner,
        Some(json!({ "title": "Child", "parentId": first["id"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = call(
        Method::PATCH,
        doc(&second["id"]),
        &owner,
        Some(json!({ "parentId": first["id"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");

    // Readers comment as on any document; posts only exist in blogs.
    let (status, _) = call(
        Method::POST,
        format!("{}/comments", doc(&second["id"])),
        &reader,
        Some(json!({ "body": "Nice" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = call(
        Method::GET,
        format!("/api/v1/channels/{wiki}/posts"),
        &reader,
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(Method::GET, posts.clone(), &outsider, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn media_gallery() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 73]).await;
    let (_, owner) = h.account("md_owner", false).await;
    let (member_id, member) = h.account("md_member", false).await;
    let (_, outsider) = h.account("md_outsider", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let outsider = h.login(&outsider).await;

    let unit = community(&h, &owner, "Media Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let media = channel("media", "screenshots").await;
    let general = channel("text", "general").await;
    let upload = |channel: &str, name: &str, bytes: Vec<u8>| {
        let request = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/channels/{channel}/files?name={name}"))
            .header(header::AUTHORIZATION, format!("Bearer {member}"))
            .body(Body::from(bytes))
            .unwrap();
        let h = &h;
        async move {
            let (status, _, body) = h.send(request).await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].clone()
        }
    };
    let send = |channel: &str, body: Value| {
        let (h, member, path) = (&h, &member, format!("/api/v1/channels/{channel}/messages"));
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(member), Some(body)).await;
            (status, body)
        }
    };
    let png = || [b"\x89PNG\r\n\x1a\n".as_slice(), &[1; 10]].concat();
    let webm = || [b"\x1a\x45\xdf\xa3".as_slice(), &[2; 10]].concat();

    // Media posts carry images or videos, nothing else.
    let (status, body) = send(&media, json!({ "body": "just words" })).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let svg = upload(&media, "logo.svg", b"<svg/>".to_vec()).await;
    let shot = upload(&media, "shot.png", png()).await;
    let (status, body) = send(&media, json!({ "attachmentIds": [shot, svg] })).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, first) = send(&media, json!({ "body": "Hangar", "attachmentIds": [shot] })).await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    let clip = upload(&media, "clip.webm", webm()).await;
    let second_shot = upload(&media, "shot2.png", png()).await;
    let (status, second) = send(&media, json!({ "attachmentIds": [second_shot, clip] })).await;
    assert_eq!(status, StatusCode::CREATED, "{second}");
    let _unsent = upload(&media, "unsent.png", png()).await;
    // Text channels still take anything.
    let (status, _) = send(&general, json!({ "body": "hi" })).await;
    assert_eq!(status, StatusCode::CREATED);

    // The gallery: sent images and videos, newest first.
    let gallery = format!("/api/v1/channels/{media}/media");
    let (status, _, page) = h.call(Method::GET, &gallery, Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let ids: Vec<&Value> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["id"])
        .collect();
    assert_eq!(ids, [&second_shot, &clip, &shot]);
    assert_eq!(page["items"][1]["kind"], "video");
    assert_eq!(page["items"][1]["messageId"], second["id"]);
    assert_eq!(page["items"][1]["authorId"], member_id.to_string());
    assert_eq!(
        page["items"][2]["url"],
        format!("/api/v1/files/{}", shot.as_str().unwrap())
    );
    let (_, _, videos) = h
        .call(
            Method::GET,
            &format!("{gallery}?kind=video"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(videos["items"].as_array().unwrap().len(), 1);
    assert_eq!(videos["items"][0]["id"], clip);
    let (_, _, page) = h
        .call(
            Method::GET,
            &format!("{gallery}?limit=2"),
            Some(&owner),
            None,
        )
        .await;
    let cursor = page["nextCursor"].as_str().unwrap().to_owned();
    let (_, _, page) = h
        .call(
            Method::GET,
            &format!("{gallery}?limit=2&cursor={cursor}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(page["items"][0]["id"], shot);
    assert_eq!(page["nextCursor"], Value::Null);
    let (status, _, body) = h
        .call(
            Method::GET,
            &format!("{gallery}?kind=file"),
            Some(&owner),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, _, body) = h
        .call(
            Method::GET,
            &format!("/api/v1/channels/{general}/media"),
            Some(&owner),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, _, body) = h.call(Method::GET, &gallery, Some(&outsider), None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    h.cleanup().await;
}

/// Occurrences are generated from the listed window, not from the event's
/// start: an old daily event costs the same as a new one.
#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn event_occurrences_scale_with_the_window() {
    let _serial = serial().await;
    let h = Harness::new([127, 0, 2, 202]).await;
    let local = |starts: &'static str,
                 tz: &'static str,
                 frequency: &'static str,
                 step: i32,
                 from: &'static str,
                 to: &'static str| {
        let pool = h.pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT to_char(at AT TIME ZONE $2, 'YYYY-MM-DD HH24:MI')
                 FROM muster_event_occurrences($1::timestamptz, $2, $3, $4, NULL, NULL, 60,
                                               $5::timestamptz, $6::timestamptz) AS at",
            )
            .bind(starts)
            .bind(tz)
            .bind(frequency)
            .bind(step)
            .bind(from)
            .bind(to)
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };
    // Exactly the occurrences in the window, in local time across daylight
    // saving, which starts in Chicago in that week.
    assert_eq!(
        local(
            "1900-01-01 18:00 America/Chicago",
            "America/Chicago",
            "daily",
            1,
            "2199-03-07T12:00:00Z",
            "2199-03-14T12:00:00Z"
        )
        .await,
        [
            "2199-03-07 18:00",
            "2199-03-08 18:00",
            "2199-03-09 18:00",
            "2199-03-10 18:00",
            "2199-03-11 18:00",
            "2199-03-12 18:00",
            "2199-03-13 18:00",
        ]
    );
    assert_eq!(
        local(
            "1900-01-02 09:00 UTC",
            "UTC",
            "weekly",
            2,
            "2199-06-01T00:00:00Z",
            "2199-07-01T00:00:00Z"
        )
        .await
        .len(),
        2
    );
    // Monthly on the 31st falls on the last day of shorter months.
    assert_eq!(
        local(
            "1900-01-31 18:00 America/Chicago",
            "America/Chicago",
            "monthly",
            1,
            "2199-02-01T12:00:00Z",
            "2199-05-01T12:00:00Z"
        )
        .await,
        ["2199-02-28 18:00", "2199-03-31 18:00", "2199-04-30 18:00"]
    );
    // Fifty daily series from year 1 listed in year 9000: generating from
    // each start would take millions of rows, far past the timeout.
    let mut tx = h.pool.begin().await.unwrap();
    sqlx::query("SET LOCAL statement_timeout = '2s'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM generate_series(1, 50) AS n,
             muster_event_occurrences('0001-01-01T18:00:00Z'::timestamptz + n * interval '1 minute',
                                      'America/Chicago', 'daily', 1, NULL, NULL, 60,
                                      '9000-01-01T00:00:00Z', '9000-01-08T00:00:00Z')",
    )
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(count, 50 * 7);
    tx.rollback().await.unwrap();
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn calendar_events() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 74]).await;
    let (_, owner) = h.account("ev_owner", false).await;
    let (_, host) = h.account("ev_host", false).await;
    let (planner_id, planner) = h.account("ev_planner", false).await;
    let (_, outsider) = h.account("ev_outsider", false).await;
    let owner = h.login(&owner).await;
    let host = h.login(&host).await;
    let planner = h.login(&planner).await;
    let outsider = h.login(&outsider).await;

    let unit = community(&h, &owner, "Events Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    for token in [&host, &planner] {
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, _) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let ops = channel("calendar", "ops").await;
    let secret = channel("calendar", "staff").await;
    let general = channel("text", "general").await;
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let events_in = |channel: &str| format!("/api/v1/channels/{channel}/events");
    let event = |id: &Value| format!("/api/v1/events/{}", id.as_str().unwrap());
    let list = |token: &str, from: &str, to: &str, channel: Option<&str>| {
        let mut path = format!("/api/v1/events?from={from}&to={to}");
        if let Some(channel) = channel {
            path.push_str(&format!("&channel={channel}"));
        }
        call(Method::GET, path, token, None)
    };
    let starts = |page: &Value| -> Vec<String> {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["occurrenceStart"].as_str().unwrap().to_owned())
            .collect()
    };
    let training = json!({
        "title": " CQB training ",
        "description": "Room clearing drills.",
        "location": "Platoon Net",
        "start": "2026-10-23T19:00:00-05:00",
        "durationMinutes": 120,
        "timeZone": "America/Chicago",
        "recurrence": { "frequency": "weekly" },
        "participantLimit": 16
    });

    // Members create events in calendar channels and host them.
    let (status, weekly) = call(Method::POST, events_in(&ops), &host, Some(training.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "{weekly}");
    assert_eq!(weekly["title"], "CQB training");
    assert_eq!(weekly["communityId"], unit.as_str());
    assert_eq!(weekly["channelId"], ops.as_str());
    assert_eq!(weekly["start"], "2026-10-24T00:00:00Z");
    assert_eq!(
        weekly["recurrence"],
        json!({ "frequency": "weekly", "interval": 1, "until": null, "count": null })
    );
    // Not in other channel types, nor for outsiders.
    let (status, body) = call(
        Method::POST,
        events_in(&general),
        &host,
        Some(training.clone()),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(
        Method::POST,
        events_in(&ops),
        &outsider,
        Some(training.clone()),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Every field is checked, the time zone against PostgreSQL's database.
    let (status, body) = call(
        Method::POST,
        events_in(&ops),
        &host,
        Some(json!({
            "title": "   ",
            "start": "2026-10-23T19:00:00Z",
            "durationMinutes": 0,
            "timeZone": "Mars/Olympus_Mons",
            "location": "a\nb",
            "participantLimit": 0,
            "recurrence": { "frequency": "yearly", "interval": 0, "until": "2026-10-01T00:00:00Z", "count": 0 }
        })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    for field in [
        "title",
        "durationMinutes",
        "timeZone",
        "location",
        "participantLimit",
        "recurrence",
        "recurrence.frequency",
        "recurrence.interval",
        "recurrence.until",
        "recurrence.count",
    ] {
        assert!(body["fields"][field].is_string(), "{field}: {body}");
    }
    let (status, body) = call(
        Method::POST,
        events_in(&ops),
        &host,
        Some(json!({
            "title": "Long", "start": "2026-10-23T19:00:00Z", "durationMinutes": 10081,
            "timeZone": "UTC", "description": "x".repeat(4001),
            "recurrence": { "frequency": "daily", "interval": 100, "count": 1001 }
        })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    for field in [
        "durationMinutes",
        "description",
        "recurrence.interval",
        "recurrence.count",
    ] {
        assert!(body["fields"][field].is_string(), "{field}: {body}");
    }
    // Dates stay between 1900 and 2199.
    for (start, until) in [
        ("0002-01-01T00:00:00Z", "2026-12-01T00:00:00Z"),
        ("9989-01-01T00:00:00Z", "9999-12-01T00:00:00Z"),
        ("2199-12-31T00:00:00Z", "2200-01-02T00:00:00Z"),
    ] {
        let (status, body) = call(
            Method::POST,
            events_in(&ops),
            &host,
            Some(json!({
                "title": "Far", "start": start, "durationMinutes": 60, "timeZone": "UTC",
                "recurrence": { "frequency": "daily", "until": until }
            })),
        )
        .await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
        let field = if start.starts_with("2199") {
            "recurrence.until"
        } else {
            "start"
        };
        assert_eq!(
            body["fields"][field], "Between 1900 and 2199",
            "{start}: {body}"
        );
    }
    // Only a change of the dates checks their range: an event stored before
    // the range existed can still be renamed.
    let (status, old) = call(
        Method::POST,
        events_in(&ops),
        &host,
        Some(json!({ "title": "Old", "start": "1950-01-01T00:00:00Z", "durationMinutes": 60, "timeZone": "UTC" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{old}");
    let old_id: Uuid = old["id"].as_str().unwrap().parse().unwrap();
    sqlx::query("UPDATE events SET starts_at = '1850-01-01T00:00:00Z' WHERE id = $1")
        .bind(old_id)
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, body) = call(
        Method::PATCH,
        event(&old["id"]),
        &host,
        Some(json!({ "title": "Older" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(
        Method::PATCH,
        event(&old["id"]),
        &host,
        Some(json!({ "start": "1850-01-02T00:00:00Z" })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    // Stopping repetition sets no date, so it is not range-checked either.
    let (status, body) = call(
        Method::PATCH,
        event(&old["id"]),
        &host,
        Some(json!({ "recurrence": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "stopping repetition: {body}");
    let (status, _) = call(Method::DELETE, event(&old["id"]), &host, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Weekly at 19:00 Chicago time, before and after daylight saving ends.
    let (status, page) = list(
        &planner,
        "2026-10-20T00:00:00Z",
        "2026-11-20T00:00:00Z",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(
        starts(&page),
        [
            "2026-10-24T00:00:00Z",
            "2026-10-31T00:00:00Z",
            "2026-11-07T01:00:00Z",
            "2026-11-14T01:00:00Z",
        ]
    );
    assert_eq!(page["truncated"], false);
    assert_eq!(page["items"][0]["occurrenceEnd"], "2026-10-24T02:00:00Z");
    assert_eq!(page["items"][1]["id"], weekly["id"]);
    // An occurrence already running at the window's start is included.
    let (_, page) = list(
        &planner,
        "2026-10-31T01:00:00Z",
        "2026-11-01T00:00:00Z",
        None,
    )
    .await;
    assert_eq!(starts(&page), ["2026-10-31T00:00:00Z"]);
    let (_, page) = list(
        &planner,
        "2026-10-31T02:00:00Z",
        "2026-11-01T00:00:00Z",
        None,
    )
    .await;
    assert_eq!(starts(&page), Vec::<String>::new());

    // Series far from their start, ended by `until`, are expanded from the
    // rule: nothing before the window is skipped.
    let (status, daily) = call(
        Method::POST,
        events_in(&ops),
        &host,
        Some(json!({
            "title": "Standup", "start": "2024-01-01T09:00:00Z", "durationMinutes": 30, "timeZone": "UTC",
            "recurrence": { "frequency": "daily", "until": "2026-03-02T09:00:00Z" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{daily}");
    let (status, monthly) = call(
        Method::POST,
        events_in(&ops),
        &host,
        Some(json!({
            "title": "Payday raid", "start": "2020-01-31T20:00:00Z", "durationMinutes": 60, "timeZone": "UTC",
            "recurrence": { "frequency": "monthly" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{monthly}");
    let (_, page) = list(
        &planner,
        "2026-02-28T00:00:00Z",
        "2026-03-05T00:00:00Z",
        Some(&ops),
    )
    .await;
    assert_eq!(
        starts(&page),
        [
            "2026-02-28T09:00:00Z",
            "2026-02-28T20:00:00Z",
            "2026-03-01T09:00:00Z",
            "2026-03-02T09:00:00Z",
        ]
    );
    // Occurrences longer than the repeat overlap; all running ones count.
    let (status, marathon) = call(
        Method::POST,
        events_in(&ops),
        &host,
        Some(json!({
            "title": "Server event", "start": "2026-01-01T00:00:00Z", "durationMinutes": 4320, "timeZone": "UTC",
            "recurrence": { "frequency": "daily", "count": 10 }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{marathon}");
    let (_, page) = list(
        &planner,
        "2026-01-04T12:00:00Z",
        "2026-01-04T13:00:00Z",
        Some(&ops),
    )
    .await;
    assert_eq!(
        starts(&page),
        [
            "2026-01-02T00:00:00Z",
            "2026-01-03T00:00:00Z",
            "2026-01-04T00:00:00Z"
        ]
    );
    for id in [&daily["id"], &monthly["id"], &marathon["id"]] {
        let (status, _) = call(Method::DELETE, event(id), &host, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }

    // Windows are bounded.
    for (from, to) in [
        ("2026-10-20T00:00:00Z", "2026-10-20T00:00:00Z"),
        ("2026-10-20T00:00:00Z", "2027-02-01T00:00:00Z"),
    ] {
        let (status, body) = list(&planner, from, to, None).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }
    let (_, page) = list(
        &planner,
        "2026-10-20T00:00:00Z",
        "2027-01-28T00:00:00Z",
        None,
    )
    .await;
    assert_eq!(starts(&page).len(), 14);

    // Personal events are the owner's alone; listings merge them in.
    let (status, mine) = call(
        Method::POST,
        "/api/v1/events".to_owned(),
        &planner,
        Some(json!({
            "title": "Dentist", "start": "2026-10-26T15:00:00Z", "durationMinutes": 60,
            "timeZone": "UTC", "recurrence": { "frequency": "monthly", "count": 2 }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{mine}");
    assert_eq!(mine["channelId"], Value::Null);
    assert_eq!(mine["communityId"], Value::Null);
    let (_, page) = list(
        &planner,
        "2026-10-20T00:00:00Z",
        "2027-01-20T00:00:00Z",
        None,
    )
    .await;
    let dentist: Vec<&Value> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["id"] == mine["id"])
        .map(|item| &item["occurrenceStart"])
        .collect();
    assert_eq!(dentist, ["2026-10-26T15:00:00Z", "2026-11-26T15:00:00Z"]);
    let (_, page) = list(&host, "2026-10-20T00:00:00Z", "2027-01-20T00:00:00Z", None).await;
    assert!(
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["id"] != mine["id"])
    );
    let (status, body) = call(Method::GET, event(&mine["id"]), &host, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = call(Method::DELETE, event(&mine["id"]), &host, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    // One channel only, without personal events.
    let (status, page) = list(
        &planner,
        "2026-10-20T00:00:00Z",
        "2026-11-20T00:00:00Z",
        Some(&ops),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(starts(&page).len(), 4);
    let (status, body) = list(
        &planner,
        "2026-10-20T00:00:00Z",
        "2026-11-20T00:00:00Z",
        Some(&general),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = list(
        &outsider,
        "2026-10-20T00:00:00Z",
        "2026-11-20T00:00:00Z",
        Some(&ops),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (_, page) = list(
        &outsider,
        "2026-10-20T00:00:00Z",
        "2026-11-20T00:00:00Z",
        None,
    )
    .await;
    assert_eq!(page["items"], json!([]));

    // Hidden calendars drop out of listings for those who cannot see them.
    let (status, staff_event) = call(
        Method::POST,
        events_in(&secret),
        &owner,
        Some(json!({ "title": "Staff meeting", "start": "2026-10-25T18:00:00Z", "durationMinutes": 60, "timeZone": "UTC" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let default_role = {
        let listed = roles(&h, &owner, &unit).await;
        role_id(&listed, "everyone")
    };
    let (status, body) = call(
        Method::PUT,
        format!("{base}/channels/{secret}/overrides"),
        &owner,
        Some(json!({ "roleId": default_role, "deny": ["channels.view"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let has = |page: &Value, id: &Value| {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| &item["id"] == id)
    };
    let (_, page) = list(
        &planner,
        "2026-10-20T00:00:00Z",
        "2026-11-20T00:00:00Z",
        None,
    )
    .await;
    assert!(!has(&page, &staff_event["id"]));
    assert!(has(&page, &weekly["id"]));
    let (_, page) = list(&owner, "2026-10-20T00:00:00Z", "2026-11-20T00:00:00Z", None).await;
    assert!(has(&page, &staff_event["id"]));
    let (status, body) = call(Method::GET, event(&staff_event["id"]), &planner, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Creating needs messages.send in the calendar channel.
    let (status, body) = call(
        Method::PUT,
        format!("{base}/channels/{ops}/overrides"),
        &owner,
        Some(json!({ "roleId": default_role, "deny": ["messages.send"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = call(Method::POST, events_in(&ops), &host, Some(training.clone())).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = call(
        Method::PUT,
        format!("{base}/channels/{ops}/overrides"),
        &owner,
        Some(json!({ "roleId": default_role })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // The host edits their event; other members cannot.
    let (status, body) = call(
        Method::PATCH,
        event(&weekly["id"]),
        &planner,
        Some(json!({ "title": "Mine now" })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(Method::DELETE, event(&weekly["id"]), &planner, None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, changed) = call(
        Method::PATCH,
        event(&weekly["id"]),
        &host,
        Some(json!({
            "title": "CQB night", "location": "", "recurrence": { "frequency": "weekly", "interval": 2, "count": 3 },
            "participantLimit": null
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["title"], "CQB night");
    assert_eq!(changed["location"], "");
    assert_eq!(changed["description"], "Room clearing drills.");
    assert_eq!(changed["participantLimit"], Value::Null);
    assert_eq!(changed["recurrence"]["interval"], 2);
    let (_, page) = list(
        &planner,
        "2026-10-20T00:00:00Z",
        "2027-01-20T00:00:00Z",
        Some(&ops),
    )
    .await;
    assert_eq!(
        starts(&page),
        [
            "2026-10-24T00:00:00Z",
            "2026-11-07T01:00:00Z",
            "2026-11-21T01:00:00Z"
        ]
    );
    // A change is validated as a whole.
    let (status, body) = call(
        Method::PATCH,
        event(&weekly["id"]),
        &host,
        Some(json!({ "start": "2027-01-01T00:00:00Z", "recurrence": { "frequency": "daily", "until": "2026-12-01T00:00:00Z" } })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["recurrence.until"].is_string(), "{body}");
    let (status, changed) = call(
        Method::PATCH,
        event(&weekly["id"]),
        &host,
        Some(json!({ "recurrence": null, "timeZone": "Europe/Berlin" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(changed["recurrence"], Value::Null);
    assert_eq!(changed["timeZone"], "Europe/Berlin");
    let (status, shown) = call(Method::GET, event(&weekly["id"]), &planner, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shown["title"], "CQB night");

    // events.manage edits and deletes anyone's; deleting someone else's is audited.
    let (status, role) = call(
        Method::POST,
        format!("{base}/roles"),
        &owner,
        Some(json!({ "name": "Planners", "permissions": ["events.manage"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{role}");
    let (status, _) = call(
        Method::PUT,
        format!(
            "{base}/members/{planner_id}/roles/{}",
            role["id"].as_str().unwrap()
        ),
        &owner,
        None,
    )
    .await;
    assert!(status.is_success());
    let (status, _) = call(
        Method::PATCH,
        event(&weekly["id"]),
        &planner,
        Some(json!({ "description": "Moved by planning." })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Archived calendars are read-only.
    sqlx::query("UPDATE channels SET archived = true WHERE id = $1")
        .bind(ops.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, body) = call(Method::POST, events_in(&ops), &host, Some(training.clone())).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(
        Method::PATCH,
        event(&weekly["id"]),
        &host,
        Some(json!({ "title": "x" })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(Method::DELETE, event(&weekly["id"]), &planner, None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, _) = call(Method::GET, event(&weekly["id"]), &host, None).await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query("UPDATE channels SET archived = false WHERE id = $1")
        .bind(ops.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();

    let (status, _) = call(Method::DELETE, event(&weekly["id"]), &planner, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(Method::GET, event(&weekly["id"]), &host, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let audited: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM community_audit WHERE community_id = $1 AND target_id = $2",
    )
    .bind(unit.parse::<Uuid>().unwrap())
    .bind(weekly["id"].as_str().unwrap().parse::<Uuid>().unwrap())
    .fetch_all(&h.pool)
    .await
    .unwrap();
    assert_eq!(audited, ["event.delete"]);
    // A host deleting their own event is not audited.
    let (status, own) = call(Method::POST, events_in(&ops), &host, Some(training.clone())).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = call(Method::DELETE, event(&own["id"]), &host, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let audited: i64 =
        sqlx::query_scalar("SELECT count(*) FROM community_audit WHERE target_id = $1")
            .bind(own["id"].as_str().unwrap().parse::<Uuid>().unwrap())
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!(audited, 0);
    // At most 1000 personal events per account.
    sqlx::query(
        "INSERT INTO events (id, owner_id, host_id, title, starts_at, duration_minutes, time_zone)
         SELECT gen_random_uuid(), $1, $1, 'Filler', now(), 30, 'UTC' FROM generate_series(1, 998)",
    )
    .bind(planner_id)
    .execute(&h.pool)
    .await
    .unwrap();
    let personal = json!({ "title": "One more", "start": "2026-10-26T15:00:00Z", "durationMinutes": 60, "timeZone": "UTC" });
    let (status, _) = call(
        Method::POST,
        "/api/v1/events".to_owned(),
        &planner,
        Some(personal.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = call(
        Method::POST,
        "/api/v1/events".to_owned(),
        &planner,
        Some(personal),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // The owner of a personal event changes and deletes it.
    let (status, _) = call(
        Method::PATCH,
        event(&mine["id"]),
        &planner,
        Some(json!({ "title": "Dentist (moved)" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(Method::DELETE, event(&mine["id"]), &planner, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn event_rsvps() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 75]).await;
    let (_, owner) = h.account("rv_owner", false).await;
    let owner = h.login(&owner).await;
    let mut members = Vec::new();
    for name in ["rv_ann", "rv_ben", "rv_cat", "rv_dan"] {
        let (id, account) = h.account(name, false).await;
        members.push((id.to_string(), h.login(&account).await));
    }
    let (_, outsider) = h.account("rv_outsider", false).await;
    let outsider = h.login(&outsider).await;
    let unit = community(&h, &owner, "RSVP Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    for (_, token) in &members {
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, _) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let (_, _, ops) = h
        .call(
            Method::POST,
            &format!("{base}/channels"),
            Some(&owner),
            Some(json!({ "type": "calendar", "name": "ops" })),
        )
        .await;
    let ops = ops["id"].as_str().unwrap().to_owned();
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let (ann, ben, cat, dan) = (&members[0].1, &members[1].1, &members[2].1, &members[3].1);
    let (status, op) = call(
        Method::POST,
        format!("/api/v1/channels/{ops}/events"),
        &owner,
        Some(json!({
            "title": "Op Anvil", "start": "2030-01-05T18:00:00Z", "durationMinutes": 120,
            "timeZone": "UTC", "recurrence": { "frequency": "weekly" }, "participantLimit": 2
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{op}");
    let rsvp = format!("/api/v1/events/{}/rsvp", op["id"].as_str().unwrap());
    let roster_of = |at: &str| {
        format!(
            "/api/v1/events/{}/rsvps?occurrence={at}",
            op["id"].as_str().unwrap()
        )
    };
    let first = "2030-01-05T18:00:00Z";
    let answer = |token: &str, status: Value| {
        call(
            Method::PUT,
            rsvp.clone(),
            token,
            Some(json!({ "occurrence": first, "status": status })),
        )
    };
    let id_of = |token: &str| members.iter().find(|(_, t)| t == token).unwrap().0.clone();
    let roster = || async {
        let (status, body) = call(Method::GET, roster_of(first), &owner, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    };
    let ids = |tokens: &[&String]| -> Value {
        json!(tokens.iter().map(|t| id_of(t)).collect::<Vec<_>>())
    };
    let summary = |token: &str| {
        let path = "/api/v1/events?from=2030-01-05T00:00:00Z&to=2030-01-06T00:00:00Z".to_owned();
        let call = &call;
        let token = token.to_owned();
        async move {
            let (status, page) = call(Method::GET, path, &token, None).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            page["items"][0].clone()
        }
    };
    let event_notes = |token: &str| {
        let call = &call;
        let token = token.to_owned();
        async move {
            let (_, notes) = call(Method::GET, "/api/v1/notifications".into(), &token, None).await;
            notes["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|n| n["kind"] == "event")
                .cloned()
                .collect::<Vec<_>>()
        }
    };

    // Two places: the third and fourth `going` wait in line.
    let (status, body) = answer(ann, json!("going")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "occurrence": first, "myRsvp": "going", "myWaitlistPosition": null })
    );
    answer(ben, json!("going")).await;
    let (_, body) = answer(cat, json!("going")).await;
    assert_eq!(body["myRsvp"], "waitlisted");
    assert_eq!(body["myWaitlistPosition"], 1);
    let (_, body) = answer(dan, json!("going")).await;
    assert_eq!(body["myWaitlistPosition"], 2);
    let item = summary(cat).await;
    assert_eq!(item["goingCount"], 2);
    assert_eq!(item["waitlistCount"], 2);
    assert_eq!(item["maybeCount"], 0);
    assert_eq!(item["myRsvp"], "waitlisted");
    assert_eq!(item["myWaitlistPosition"], 1);
    let item = summary(&owner).await;
    assert_eq!(item["myRsvp"], Value::Null);
    assert_eq!(item["myWaitlistPosition"], Value::Null);
    let body = roster().await;
    assert_eq!(body["going"], ids(&[ann, ben]));
    assert_eq!(body["waitlist"], ids(&[cat, dan]));
    // Other occurrences are separate.
    let (_, page) = call(
        Method::GET,
        "/api/v1/events?from=2030-01-12T00:00:00Z&to=2030-01-13T00:00:00Z".into(),
        ann,
        None,
    )
    .await;
    assert_eq!(page["items"][0]["goingCount"], 0);
    assert_eq!(page["items"][0]["myRsvp"], Value::Null);

    // Choosing going again keeps one's place.
    let (_, body) = answer(ann, json!("going")).await;
    assert_eq!(body["myRsvp"], "going");
    assert!(event_notes(cat).await.is_empty());

    // A place frees up: the next in line gets it and is told.
    let (_, body) = answer(ben, json!("declined")).await;
    assert_eq!(body["myRsvp"], "declined");
    let notes = event_notes(cat).await;
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0]["title"], "You're going: Op Anvil");
    assert_eq!(notes[0]["target"]["eventId"], op["id"]);
    assert_eq!(notes[0]["target"]["occurrence"], first);
    assert_eq!(notes[0]["target"]["channelId"], ops.as_str());
    assert!(event_notes(dan).await.is_empty());
    assert!(event_notes(ben).await.is_empty());
    assert_eq!(summary(dan).await["myWaitlistPosition"], 1);
    // Rejoining goes to the back of the line.
    let (_, body) = answer(ben, json!("going")).await;
    assert_eq!(body["myRsvp"], "waitlisted");
    assert_eq!(body["myWaitlistPosition"], 2);
    let item = summary(ben).await;
    assert_eq!(item["myRsvp"], "waitlisted");
    assert_eq!(item["myWaitlistPosition"], 2);
    let (_, body) = answer(ann, json!("maybe")).await;
    assert_eq!(body["myRsvp"], "maybe");
    assert_eq!(event_notes(dan).await.len(), 1);
    let body = roster().await;
    assert_eq!(body["going"], ids(&[cat, dan]));
    assert_eq!(body["waitlist"], ids(&[ben]));
    assert_eq!(body["maybe"], ids(&[ann]));
    assert_eq!(summary(ann).await["maybeCount"], 1);
    // Withdrawing removes the answer.
    let (_, body) = answer(ann, Value::Null).await;
    assert_eq!(body["myRsvp"], Value::Null);
    assert_eq!(roster().await["maybe"], json!([]));

    // Raising the limit promotes the waitlist; lowering it sends the last
    // in back to wait. Ben also waits at two later weeks: one change tells
    // him once, not once per occurrence.
    let later_weeks = ["2030-01-12T18:00:00Z", "2030-01-19T18:00:00Z"];
    let answer_at = |token: &str, at: &str, status: Value| {
        call(
            Method::PUT,
            rsvp.clone(),
            token,
            Some(json!({ "occurrence": at, "status": status })),
        )
    };
    for at in later_weeks {
        for token in [ann, cat, ben] {
            let (status, body) = answer_at(token, at, json!("going")).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    }
    let event_path = format!("/api/v1/events/{}", op["id"].as_str().unwrap());
    let (status, _) = call(
        Method::PATCH,
        event_path.clone(),
        &owner,
        Some(json!({ "participantLimit": 3 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(event_notes(ben).await.len(), 1, "one note for one change");
    for at in later_weeks {
        for token in [ann, cat, ben] {
            let (status, body) = answer_at(token, at, Value::Null).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    }
    assert_eq!(roster().await["going"], ids(&[cat, dan, ben]));
    let (status, _) = call(
        Method::PATCH,
        event_path.clone(),
        &owner,
        Some(json!({ "participantLimit": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(roster().await["waitlist"], ids(&[dan, ben]));
    let (status, _) = call(
        Method::PATCH,
        event_path.clone(),
        &owner,
        Some(json!({ "participantLimit": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(roster().await["going"], ids(&[cat, dan, ben]));
    assert_eq!(event_notes(dan).await.len(), 2);
    assert_eq!(event_notes(ben).await.len(), 2);
    assert_eq!(event_notes(cat).await.len(), 1);
    // A change that keeps the occurrence keeps the answers; leaving the
    // community drops them.
    let (status, _) = call(
        Method::PATCH,
        event_path.clone(),
        &owner,
        Some(json!({ "title": "Op Anvil II" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(roster().await["going"], ids(&[cat, dan, ben]));
    let (status, _) = call(Method::POST, format!("{base}/leave"), dan, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(roster().await["going"], ids(&[cat, ben]));
    // Moving the schedule drops answers to occurrences that no longer exist,
    // even where a new occurrence is running at the old start.
    let (status, _) = call(
        Method::PATCH,
        event_path.clone(),
        &owner,
        Some(json!({ "start": "2030-01-05T17:30:00Z" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(roster().await["going"], json!([]));

    // Racing for the last place: whoever is told `going` is on the roster.
    // Both wait on the community lock, the first having started well
    // before the second; then either may take the event lock first.
    let (status, _) = call(
        Method::PATCH,
        event_path.clone(),
        &owner,
        Some(json!({ "participantLimit": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let event_id: Uuid = op["id"].as_str().unwrap().parse().unwrap();
    let unit_id: Uuid = unit.parse().unwrap();
    for (week, next) in [
        "2030-02-02T17:30:00Z",
        "2030-02-09T17:30:00Z",
        "2030-02-16T17:30:00Z",
        "2030-02-23T17:30:00Z",
        "2030-03-02T17:30:00Z",
        "2030-03-09T17:30:00Z",
    ]
    .into_iter()
    .enumerate()
    {
        let race = |token: &str| {
            call(
                Method::PUT,
                rsvp.clone(),
                token,
                Some(json!({ "occurrence": next, "status": "going" })),
            )
        };
        let (first, second) = if week % 2 == 0 {
            (cat, ben)
        } else {
            (ben, cat)
        };
        let mut holding = h.pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM communities WHERE id = $1 FOR UPDATE")
            .bind(unit_id)
            .execute(&mut *holding)
            .await
            .unwrap();
        let late = async {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            race(second).await
        };
        let release = async {
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            holding.commit().await.unwrap();
        };
        let ((_, first_answer), (_, second_answer), ()) = tokio::join!(race(first), late, release);
        let (_, line) = call(
            Method::GET,
            format!("/api/v1/events/{event_id}/rsvps?occurrence={next}"),
            &owner,
            None,
        )
        .await;
        let winner = if first_answer["myRsvp"] == "going" {
            first
        } else {
            second
        };
        let loser = if winner == first { second } else { first };
        assert_eq!(
            line["going"],
            ids(&[winner]),
            "{first_answer} {second_answer}"
        );
        assert_eq!(line["waitlist"], ids(&[loser]));
    }

    // Answers to occurrences that have ended are history: limit changes
    // promote nobody there.
    let (status, _) = call(
        Method::PATCH,
        event_path.clone(),
        &owner,
        Some(json!({ "start": "2020-01-04T17:30:00Z", "recurrence": { "frequency": "weekly", "count": 1 } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query(
        "INSERT INTO event_rsvps (event_id, occurrence, user_id, status, going_since)
         VALUES ($1, '2020-01-04T17:30:00Z', $2, 'going', now() - interval '1 day'),
                ($1, '2020-01-04T17:30:00Z', $3, 'going', now())",
    )
    .bind(event_id)
    .bind(members[2].0.parse::<Uuid>().unwrap())
    .bind(members[1].0.parse::<Uuid>().unwrap())
    .execute(&h.pool)
    .await
    .unwrap();
    let ben_notes = event_notes(ben).await.len();
    let (status, _) = call(
        Method::PATCH,
        event_path.clone(),
        &owner,
        Some(json!({ "participantLimit": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(event_notes(ben).await.len(), ben_notes);
    let (status, _) = call(
        Method::PATCH,
        event_path.clone(),
        &owner,
        Some(json!({ "start": "2030-01-05T17:30:00Z", "participantLimit": 1, "recurrence": { "frequency": "weekly" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Answers are checked.
    let (status, body) = call(
        Method::PUT,
        rsvp.clone(),
        ann,
        Some(json!({ "occurrence": "2030-01-12T17:30:00Z", "status": "attending" })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["status"].is_string(), "{body}");
    let (status, body) = answer(ann, json!("going")).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["occurrence"].is_string());
    let (status, body) = call(
        Method::PUT,
        rsvp.clone(),
        ann,
        Some(json!({ "occurrence": "2030-01-12T17:30:00Z", "status": "going" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(
        Method::PUT,
        rsvp.clone(),
        &outsider,
        Some(json!({ "occurrence": "2030-01-12T17:30:00Z", "status": "going" })),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = call(Method::GET, roster_of(first), &outsider, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    // Over occurrences and personal events take none.
    let (_, past) = call(
        Method::POST,
        format!("/api/v1/channels/{ops}/events"),
        &owner,
        Some(json!({ "title": "Old op", "start": "2020-01-01T18:00:00Z", "durationMinutes": 60, "timeZone": "UTC" })),
    )
    .await;
    let (status, body) = call(
        Method::PUT,
        format!("/api/v1/events/{}/rsvp", past["id"].as_str().unwrap()),
        ann,
        Some(json!({ "occurrence": "2020-01-01T18:00:00Z", "status": "going" })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (_, personal) = call(
        Method::POST,
        "/api/v1/events".into(),
        ann,
        Some(json!({ "title": "Mine", "start": "2030-01-01T18:00:00Z", "durationMinutes": 60, "timeZone": "UTC" })),
    )
    .await;
    let personal_id = personal["id"].as_str().unwrap();
    let (status, body) = call(
        Method::PUT,
        format!("/api/v1/events/{personal_id}/rsvp"),
        ann,
        Some(json!({ "occurrence": "2030-01-01T18:00:00Z", "status": "going" })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(
        Method::GET,
        format!("/api/v1/events/{personal_id}/rsvps?occurrence=2030-01-01T18:00:00Z"),
        ann,
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    // Whoever can no longer see the calendar keeps a place they are
    // promoted to but is not told: the note would show the event's title.
    let later = "2030-01-19T17:30:00Z";
    for token in [ben, cat] {
        let (status, body) = call(
            Method::PUT,
            rsvp.clone(),
            token,
            Some(json!({ "occurrence": later, "status": "going" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{ops}/overrides"),
            Some(&owner),
            Some(json!({ "userId": id_of(cat), "deny": ["channels.view"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    // Listing hides notes about hidden channels; the live push does not,
    // so count what was stored.
    let stored = || {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM notifications WHERE user_id = $1 AND kind = 'event'",
        )
        .bind(id_of(cat).parse::<Uuid>().unwrap())
        .fetch_one(&h.pool)
    };
    let cat_notes = stored().await.unwrap();
    let (status, _) = call(
        Method::PUT,
        rsvp.clone(),
        ben,
        Some(json!({ "occurrence": later, "status": "declined" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, line) = call(Method::GET, roster_of(later), &owner, None).await;
    assert_eq!(line["going"], ids(&[cat]));
    assert_eq!(stored().await.unwrap(), cat_notes);
    // Archived calendars take no answers.
    sqlx::query("UPDATE channels SET archived = true WHERE id = $1")
        .bind(ops.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, body) = call(
        Method::PUT,
        rsvp.clone(),
        ben,
        Some(json!({ "occurrence": "2030-01-12T17:30:00Z", "status": "going" })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn malformed_paths_and_queries_use_the_error_shape() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 76]).await;
    let (_, account) = h.account("shape_user", false).await;
    let token = h.login(&account).await;
    for path in [
        "/api/v1/notifications?limit=many",
        "/api/v1/notifications/not-a-uuid/snooze",
        "/api/v1/documents/not-a-uuid",
        "/api/v1/channels/not-a-uuid/documents",
        "/api/v1/channels/not-a-uuid/page",
        "/api/v1/channels/not-a-uuid/messages",
        "/api/v1/channels/00000000-0000-0000-0000-000000000000/messages?limit=many",
        "/api/v1/channels/not-a-uuid/media",
        "/api/v1/channels/not-a-uuid/threads",
        "/api/v1/threads/not-a-uuid/posts",
        "/api/v1/direct-channels?limit=many",
        "/api/v1/files/not-a-uuid",
        "/api/v1/emotes/not-a-uuid",
        "/api/v1/communities/not-a-uuid/emotes",
        "/api/v1/communities/not-a-uuid/presence",
        "/api/v1/account/keys/not-a-uuid/remove",
        "/api/v1/events/not-a-uuid",
        "/api/v1/events?from=yesterday&to=today",
    ] {
        let method = if path.ends_with("/snooze") {
            Method::PUT
        } else if path.ends_with("/remove") {
            Method::POST
        } else {
            Method::GET
        };
        let (status, _, body) = h.call(method, path, Some(&token), None).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    }
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn channel_polls() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 77]).await;
    let (_, owner) = h.account("pl_owner", false).await;
    let (_, author) = h.account("pl_author", false).await;
    let (voter_id, voter) = h.account("pl_voter", false).await;
    let (_, outsider) = h.account("pl_outsider", false).await;
    let owner = h.login(&owner).await;
    let author = h.login(&author).await;
    let voter = h.login(&voter).await;
    let outsider = h.login(&outsider).await;
    let unit = community(&h, &owner, "Poll Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    for token in [&author, &voter] {
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, _) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let votes = channel("poll", "votes").await;
    let general = channel("text", "general").await;
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let polls_in = |channel: &str| format!("/api/v1/channels/{channel}/polls");
    let poll = |id: &Value| format!("/api/v1/polls/{}", id.as_str().unwrap());
    let counts = |poll: &Value| -> Vec<i64> {
        poll["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|option| option["votes"].as_i64().unwrap())
            .collect()
    };

    // Members create polls in poll channels only.
    let (status, map) = call(
        Method::POST,
        polls_in(&votes),
        &author,
        Some(
            json!({ "question": " Next op map? ", "options": [" Everon ", "Arland", "Kolguyev"] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{map}");
    assert_eq!(map["question"], "Next op map?");
    assert_eq!(map["options"][0], json!({ "label": "Everon", "votes": 0 }));
    assert_eq!(map["myVote"], Value::Null);
    assert_eq!(map["closed"], false);
    assert_eq!(map["closesAt"], Value::Null);
    assert_eq!(map["totalVotes"], 0);
    let (status, body) = call(
        Method::POST,
        polls_in(&general),
        &author,
        Some(json!({ "question": "?", "options": ["a", "b"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(
        Method::POST,
        polls_in(&votes),
        &outsider,
        Some(json!({ "question": "?", "options": ["a", "b"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    for (input, field) in [
        (json!({ "question": "", "options": ["a", "b"] }), "question"),
        (
            json!({ "question": "x".repeat(301), "options": ["a", "b"] }),
            "question",
        ),
        (json!({ "question": "?", "options": ["only"] }), "options"),
        (json!({ "question": "?", "options": ["a", "A"] }), "options"),
        (json!({ "question": "?", "options": ["a", ""] }), "options"),
        (
            json!({ "question": "?", "options": ["a", "x".repeat(101)] }),
            "options",
        ),
        (
            json!({ "question": "?", "options": ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11"] }),
            "options",
        ),
        (
            json!({ "question": "?", "options": ["a", "b"], "closesAt": "2020-01-01T00:00:00Z" }),
            "closesAt",
        ),
        (
            json!({ "question": "?", "options": ["a", "b"], "closesAt": "2099-01-01T00:00:00Z" }),
            "closesAt",
        ),
    ] {
        let (status, body) = call(Method::POST, polls_in(&votes), &author, Some(input)).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
        assert!(body["fields"][field].is_string(), "{field}: {body}");
    }

    // Creating needs messages.send in the channel.
    let default_role = {
        let listed = roles(&h, &owner, &unit).await;
        role_id(&listed, "everyone")
    };
    let overrides = format!("{base}/channels/{votes}/overrides");
    let (status, body) = call(
        Method::PUT,
        overrides.clone(),
        &owner,
        Some(json!({ "roleId": default_role, "deny": ["messages.send"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = call(
        Method::POST,
        polls_in(&votes),
        &author,
        Some(json!({ "question": "?", "options": ["a", "b"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = call(
        Method::PUT,
        overrides,
        &owner,
        Some(json!({ "roleId": default_role })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Votes are counted; each member has one, which they can change or withdraw.
    let vote = |token: &str, option: Value| {
        call(
            Method::PUT,
            format!("{}/vote", poll(&map["id"])),
            token,
            Some(json!({ "option": option })),
        )
    };
    let (status, body) = vote(&voter, json!(1)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(counts(&body), [0, 1, 0]);
    assert_eq!(body["myVote"], 1);
    let (_, body) = vote(&owner, json!(1)).await;
    assert_eq!(counts(&body), [0, 2, 0]);
    let (_, body) = vote(&voter, json!(2)).await;
    assert_eq!(counts(&body), [0, 1, 1]);
    assert_eq!(body["totalVotes"], 2);
    let (_, body) = call(Method::GET, poll(&map["id"]), &author, None).await;
    assert_eq!(counts(&body), [0, 1, 1]);
    assert_eq!(body["myVote"], Value::Null);
    // Leaving out the option is an error, not a withdrawal.
    let (status, body) = call(
        Method::PUT,
        format!("{}/vote", poll(&map["id"])),
        &owner,
        Some(json!({})),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    let (_, body) = call(Method::GET, poll(&map["id"]), &owner, None).await;
    assert_eq!(body["myVote"], 1);
    let (_, body) = vote(&owner, Value::Null).await;
    assert_eq!(counts(&body), [0, 0, 1]);
    assert_eq!(body["myVote"], Value::Null);
    for bad in [json!(3), json!(-1)] {
        let (status, body) = vote(&voter, bad).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }
    let (status, body) = vote(&outsider, json!(0)).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Listed newest first, with the caller's vote.
    let (_, later) = call(
        Method::POST,
        polls_in(&votes),
        &voter,
        Some(json!({ "question": "Start time?", "options": ["19:00", "20:00"], "closesAt": "2099-01-01T00:00:00Z" })),
    )
    .await;
    assert_eq!(later["code"], "validation_failed");
    let closes = (time::OffsetDateTime::now_utc() + time::Duration::days(7))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let (status, later) = call(
        Method::POST,
        polls_in(&votes),
        &voter,
        Some(
            json!({ "question": "Start time?", "options": ["19:00", "20:00"], "closesAt": closes }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{later}");
    let (status, page) = call(
        Method::GET,
        format!("{}?limit=1", polls_in(&votes)),
        &voter,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["id"], later["id"]);
    let cursor = page["nextCursor"].as_str().unwrap().to_owned();
    let (_, page) = call(
        Method::GET,
        format!("{}?cursor={cursor}", polls_in(&votes)),
        &voter,
        None,
    )
    .await;
    assert_eq!(page["items"][0]["id"], map["id"]);
    assert_eq!(page["items"][0]["myVote"], 2);
    assert_eq!(page["nextCursor"], Value::Null);
    let (status, body) = call(Method::GET, polls_in(&votes), &outsider, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Only the author or messages.manage closes or deletes.
    let (status, body) = call(
        Method::POST,
        format!("{}/close", poll(&map["id"])),
        &voter,
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(Method::DELETE, poll(&map["id"]), &voter, None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, closed) = call(
        Method::POST,
        format!("{}/close", poll(&map["id"])),
        &author,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{closed}");
    assert_eq!(closed["closed"], true);
    assert_eq!(counts(&closed), [0, 0, 1]);
    let (status, body) = vote(&voter, json!(0)).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = vote(&voter, Value::Null).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, again) = call(
        Method::POST,
        format!("{}/close", poll(&map["id"])),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["closed"], true);
    // Polls past closesAt are closed too.
    sqlx::query("UPDATE polls SET closes_at = now() - interval '1 second' WHERE id = $1")
        .bind(later["id"].as_str().unwrap().parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, body) = call(
        Method::PUT,
        format!("{}/vote", poll(&later["id"])),
        &author,
        Some(json!({ "option": 0 })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (_, body) = call(Method::GET, poll(&later["id"]), &author, None).await;
    assert_eq!(body["closed"], true);

    // A vote waiting while a close commits sees the poll closed.
    let (_, racing) = call(
        Method::POST,
        polls_in(&votes),
        &author,
        Some(json!({ "question": "Race?", "options": ["a", "b"] })),
    )
    .await;
    let racing_id: Uuid = racing["id"].as_str().unwrap().parse().unwrap();
    let mut closing = h.pool.begin().await.unwrap();
    sqlx::query("UPDATE polls SET closed_at = now() WHERE id = $1")
        .bind(racing_id)
        .execute(&mut *closing)
        .await
        .unwrap();
    let commit = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        closing.commit().await.unwrap();
    };
    let ((status, body), ()) = tokio::join!(
        call(
            Method::PUT,
            format!("{}/vote", poll(&racing["id"])),
            &voter,
            Some(json!({ "option": 0 })),
        ),
        commit
    );
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let counted: i64 = sqlx::query_scalar("SELECT count(*) FROM poll_votes WHERE poll_id = $1")
        .bind(racing_id)
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(counted, 0);

    // Archived channels are read-only.
    sqlx::query("UPDATE channels SET archived = true WHERE id = $1")
        .bind(votes.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    for (method, path) in [
        (Method::POST, format!("{}/close", poll(&later["id"]))),
        (Method::DELETE, poll(&later["id"])),
    ] {
        let (status, body) = call(method, path, &voter, None).await;
        assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    }
    let (status, body) = call(
        Method::POST,
        polls_in(&votes),
        &author,
        Some(json!({ "question": "?", "options": ["a", "b"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    sqlx::query("UPDATE channels SET archived = false WHERE id = $1")
        .bind(votes.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    let (_, open_poll) = call(
        Method::POST,
        polls_in(&votes),
        &author,
        Some(json!({ "question": "Open?", "options": ["a", "b"] })),
    )
    .await;
    sqlx::query("UPDATE channels SET archived = true WHERE id = $1")
        .bind(votes.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, body) = call(
        Method::PUT,
        format!("{}/vote", poll(&open_poll["id"])),
        &voter,
        Some(json!({ "option": 0 })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    sqlx::query("UPDATE channels SET archived = false WHERE id = $1")
        .bind(votes.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();

    // The author deletes their own; messages.manage deletes anyone's, audited.
    let (status, _) = call(Method::DELETE, poll(&later["id"]), &voter, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(Method::DELETE, poll(&map["id"]), &owner, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(Method::GET, poll(&map["id"]), &author, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let audited: Vec<(String, Option<Uuid>)> = sqlx::query_as(
        "SELECT action, target_id FROM community_audit WHERE action = 'poll.delete' AND community_id = $1",
    )
    .bind(unit.parse::<Uuid>().unwrap())
    .fetch_all(&h.pool)
    .await
    .unwrap();
    assert_eq!(
        audited,
        [(
            "poll.delete".to_owned(),
            Some(map["id"].as_str().unwrap().parse().unwrap())
        )]
    );
    let _ = voter_id;

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn task_lists() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 78]).await;
    let (_, owner) = h.account("tk_owner", false).await;
    let (lead_id, lead) = h.account("tk_lead", false).await;
    let (grunt_id, grunt) = h.account("tk_grunt", false).await;
    let (outsider_id, outsider) = h.account("tk_outsider", false).await;
    let owner = h.login(&owner).await;
    let lead = h.login(&lead).await;
    let grunt = h.login(&grunt).await;
    let outsider = h.login(&outsider).await;
    let unit = community(&h, &owner, "Task Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    for token in [&lead, &grunt] {
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, _) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let todo = channel("list", "todo").await;
    let staff = channel("list", "staff").await;
    let general = channel("text", "general").await;
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let tasks_in = |channel: &str| format!("/api/v1/channels/{channel}/tasks");
    let task = |id: &Value| format!("/api/v1/tasks/{}", id.as_str().unwrap());
    let titles = |page: &Value| -> Vec<String> {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["title"].as_str().unwrap().to_owned())
            .collect()
    };
    let task_notes = |token: &str| {
        let call = &call;
        let token = token.to_owned();
        async move {
            let (_, notes) = call(Method::GET, "/api/v1/notifications".into(), &token, None).await;
            notes["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|n| n["kind"] == "task")
                .cloned()
                .collect::<Vec<_>>()
        }
    };

    // Members add tasks to list channels; assignees hear about it.
    let (status, ammo) = call(
        Method::POST,
        tasks_in(&todo),
        &lead,
        Some(json!({ "title": " Restock ammo ", "assigneeId": grunt_id, "due": "2030-01-10", "priority": "medium" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ammo}");
    assert_eq!(ammo["title"], "Restock ammo");
    assert_eq!(ammo["assigneeId"], grunt_id.to_string());
    assert_eq!(ammo["creatorId"], lead_id.to_string());
    assert_eq!(ammo["due"], "2030-01-10");
    assert_eq!(ammo["priority"], "medium");
    assert_eq!(ammo["done"], false);
    assert_eq!(ammo["doneAt"], Value::Null);
    let notes = task_notes(&grunt).await;
    assert_eq!(notes.len(), 1);
    let title = notes[0]["title"].as_str().unwrap();
    assert!(
        title.starts_with("tk_lead") && title.ends_with(" assigned you a task in #todo"),
        "{title}"
    );
    assert_eq!(notes[0]["body"], "Restock ammo");
    assert_eq!(notes[0]["target"]["taskId"], ammo["id"]);
    assert_eq!(notes[0]["target"]["channelId"], todo.as_str());
    let (status, mine) = call(
        Method::POST,
        tasks_in(&todo),
        &lead,
        Some(json!({ "title": "Write briefing", "assigneeId": lead_id })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(mine["priority"], "medium");
    assert!(task_notes(&lead).await.is_empty());
    let (_, later) = call(
        Method::POST,
        tasks_in(&todo),
        &grunt,
        Some(json!({ "title": "Clean hangar", "due": "2030-02-01", "priority": "low" })),
    )
    .await;
    let (_, soon) = call(
        Method::POST,
        tasks_in(&todo),
        &grunt,
        Some(json!({ "title": "Fuel run", "due": "2030-01-10", "priority": "high" })),
    )
    .await;
    // Not elsewhere, not by outsiders, and fields are checked.
    let (status, body) = call(
        Method::POST,
        tasks_in(&general),
        &lead,
        Some(json!({ "title": "x" })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(
        Method::POST,
        tasks_in(&todo),
        &outsider,
        Some(json!({ "title": "x" })),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    for (input, field) in [
        (json!({ "title": "  " }), "title"),
        (json!({ "title": "x".repeat(201) }), "title"),
        (json!({ "title": "x", "priority": "urgent" }), "priority"),
        (
            json!({ "title": "x", "assigneeId": outsider_id }),
            "assigneeId",
        ),
    ] {
        let (status, body) = call(Method::POST, tasks_in(&todo), &lead, Some(input)).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
        assert!(body["fields"][field].is_string(), "{field}: {body}");
    }
    let (status, body) = call(
        Method::POST,
        tasks_in(&todo),
        &lead,
        Some(json!({ "title": "x", "due": "tomorrow" })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");

    // The list: open first, then by due day (none last), priority, age.
    let (status, page) = call(Method::GET, tasks_in(&todo), &grunt, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        titles(&page),
        ["Fuel run", "Restock ammo", "Clean hangar", "Write briefing"]
    );
    let (status, body) = call(Method::GET, tasks_in(&todo), &outsider, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Anyone who may post edits, completes and reassigns.
    let (status, done) = call(
        Method::PATCH,
        task(&soon["id"]),
        &lead,
        Some(json!({ "done": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["done"], true);
    assert!(done["doneAt"].is_string());
    assert_eq!(done["due"], "2030-01-10");
    assert_eq!(done["assigneeId"], Value::Null);
    let (_, again) = call(
        Method::PATCH,
        task(&soon["id"]),
        &lead,
        Some(json!({ "done": true })),
    )
    .await;
    assert_eq!(again["doneAt"], done["doneAt"]);
    let (_, page) = call(Method::GET, tasks_in(&todo), &grunt, None).await;
    assert_eq!(titles(&page).last().unwrap(), "Fuel run");
    let (_, reopened) = call(
        Method::PATCH,
        task(&soon["id"]),
        &lead,
        Some(json!({ "done": false })),
    )
    .await;
    assert_eq!(reopened["done"], false);
    assert_eq!(reopened["doneAt"], Value::Null);
    let (status, changed) = call(
        Method::PATCH,
        task(&later["id"]),
        &lead,
        Some(json!({ "title": "Clean the hangar", "due": null, "priority": "high", "assigneeId": grunt_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["title"], "Clean the hangar");
    assert_eq!(changed["due"], Value::Null);
    assert_eq!(changed["priority"], "high");
    assert_eq!(task_notes(&grunt).await.len(), 2);
    // Re-assigning the same person, or other fields only, notifies nobody.
    let (_, _) = call(
        Method::PATCH,
        task(&later["id"]),
        &lead,
        Some(json!({ "assigneeId": grunt_id })),
    )
    .await;
    let (_, kept) = call(
        Method::PATCH,
        task(&later["id"]),
        &lead,
        Some(json!({ "priority": "low" })),
    )
    .await;
    assert_eq!(kept["assigneeId"], grunt_id.to_string());
    assert_eq!(kept["title"], "Clean the hangar");
    assert_eq!(task_notes(&grunt).await.len(), 2);
    let (_, unassigned) = call(
        Method::PATCH,
        task(&later["id"]),
        &lead,
        Some(json!({ "assigneeId": null })),
    )
    .await;
    assert_eq!(unassigned["assigneeId"], Value::Null);
    for (input, field) in [
        (json!({ "title": "" }), "title"),
        (json!({ "priority": "now" }), "priority"),
        (json!({ "assigneeId": outsider_id }), "assigneeId"),
    ] {
        let (status, body) = call(Method::PATCH, task(&later["id"]), &lead, Some(input)).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
        assert!(body["fields"][field].is_string(), "{field}: {body}");
    }
    let (status, body) = call(
        Method::PATCH,
        task(&later["id"]),
        &outsider,
        Some(json!({ "done": true })),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    // Without messages.send, a member may look but not change.
    let default_role = {
        let listed = roles(&h, &owner, &unit).await;
        role_id(&listed, "everyone")
    };
    let overrides = format!("{base}/channels/{todo}/overrides");
    let (status, _) = call(
        Method::PUT,
        overrides.clone(),
        &owner,
        Some(json!({ "roleId": default_role, "deny": ["messages.send"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(
        Method::PATCH,
        task(&later["id"]),
        &grunt,
        Some(json!({ "done": true })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::POST,
        tasks_in(&todo),
        &grunt,
        Some(json!({ "title": "x" })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = call(Method::GET, tasks_in(&todo), &grunt, None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        Method::PUT,
        overrides,
        &owner,
        Some(json!({ "roleId": default_role })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // My tasks: personal ones and those assigned to me where I can look.
    let (status, personal) = call(
        Method::POST,
        "/api/v1/tasks".into(),
        &grunt,
        Some(json!({ "title": "Buy headset", "assigneeId": grunt_id })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{personal}");
    assert_eq!(personal["channelId"], Value::Null);
    let (status, body) = call(
        Method::POST,
        "/api/v1/tasks".into(),
        &grunt,
        Some(json!({ "title": "x", "assigneeId": lead_id })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (_, hidden) = call(
        Method::POST,
        tasks_in(&staff),
        &owner,
        Some(json!({ "title": "Staff only", "assigneeId": grunt_id })),
    )
    .await;
    let (status, page) = call(Method::GET, "/api/v1/tasks".into(), &grunt, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(titles(&page), ["Restock ammo", "Buy headset", "Staff only"]);
    let (status, body) = call(
        Method::PUT,
        format!("{base}/channels/{staff}/overrides"),
        &owner,
        Some(json!({ "roleId": default_role, "deny": ["channels.view"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (_, page) = call(Method::GET, "/api/v1/tasks".into(), &grunt, None).await;
    assert_eq!(titles(&page), ["Restock ammo", "Buy headset"]);
    let (_, _) = call(
        Method::PATCH,
        task(&ammo["id"]),
        &grunt,
        Some(json!({ "done": true })),
    )
    .await;
    let (_, page) = call(Method::GET, "/api/v1/tasks?done=false".into(), &grunt, None).await;
    assert_eq!(titles(&page), ["Buy headset"]);
    let (_, page) = call(Method::GET, "/api/v1/tasks?done=true".into(), &grunt, None).await;
    assert_eq!(titles(&page), ["Restock ammo"]);
    let (_, page) = call(Method::GET, "/api/v1/tasks".into(), &lead, None).await;
    assert_eq!(titles(&page), ["Write briefing"]);
    // Personal tasks are their owner's alone.
    for (method, body) in [
        (Method::PATCH, Some(json!({ "done": true }))),
        (Method::DELETE, None),
    ] {
        let (status, body) = call(method, task(&personal["id"]), &lead, body).await;
        assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    }
    let (status, body) = call(
        Method::PATCH,
        task(&personal["id"]),
        &grunt,
        Some(json!({ "assigneeId": lead_id })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, changed) = call(
        Method::PATCH,
        task(&personal["id"]),
        &grunt,
        Some(json!({ "assigneeId": null, "due": "2030-03-01" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(changed["due"], "2030-03-01");

    // Archived lists are read-only.
    sqlx::query("UPDATE channels SET archived = true WHERE id = $1")
        .bind(todo.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, body) = call(
        Method::POST,
        tasks_in(&todo),
        &lead,
        Some(json!({ "title": "x" })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(
        Method::PATCH,
        task(&ammo["id"]),
        &lead,
        Some(json!({ "done": false })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(Method::DELETE, task(&mine["id"]), &lead, None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    sqlx::query("UPDATE channels SET archived = false WHERE id = $1")
        .bind(todo.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();

    // The creator or messages.manage deletes; someone else's is audited.
    let (status, body) = call(Method::DELETE, task(&ammo["id"]), &grunt, None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = call(Method::DELETE, task(&soon["id"]), &grunt, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(Method::DELETE, task(&ammo["id"]), &owner, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let audited: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM community_audit WHERE community_id = $1 AND action = 'task.delete'",
    )
    .bind(unit.parse::<Uuid>().unwrap())
    .fetch_all(&h.pool)
    .await
    .unwrap();
    assert_eq!(audited, ["task.delete"]);
    let (status, _) = call(Method::DELETE, task(&personal["id"]), &grunt, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Leaving the community unassigns the member.
    let (status, _) = call(
        Method::PATCH,
        task(&later["id"]),
        &lead,
        Some(json!({ "assigneeId": grunt_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(Method::POST, format!("{base}/leave"), &grunt, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, page) = call(Method::GET, tasks_in(&todo), &lead, None).await;
    let cleaned = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == later["id"])
        .unwrap()
        .clone();
    assert_eq!(cleaned["assigneeId"], Value::Null);
    let _ = hidden;

    // At most 1000 tasks per list.
    sqlx::query(
        "INSERT INTO tasks (id, channel_id, title) SELECT gen_random_uuid(), $1, 'Filler'
         FROM generate_series(1, 1000 - (SELECT count(*) FROM tasks WHERE channel_id = $1)::int - 1)",
    )
    .bind(todo.parse::<Uuid>().unwrap())
    .execute(&h.pool)
    .await
    .unwrap();
    let (status, _) = call(
        Method::POST,
        tasks_in(&todo),
        &lead,
        Some(json!({ "title": "Last" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = call(
        Method::POST,
        tasks_in(&todo),
        &lead,
        Some(json!({ "title": "One too many" })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn channel_forms() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 79]).await;
    let (_, owner) = h.account("fm_owner", false).await;
    let (applicant_id, applicant) = h.account("fm_applicant", false).await;
    let (_, other) = h.account("fm_other", false).await;
    let (_, outsider) = h.account("fm_outsider", false).await;
    let owner = h.login(&owner).await;
    let applicant = h.login(&applicant).await;
    let other = h.login(&other).await;
    let outsider = h.login(&outsider).await;
    let unit = community(&h, &owner, "Form Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    for token in [&applicant, &other] {
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, _) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let officers = channel("application", "officers").await;
    let signup = channel("form", "signup").await;
    let general = channel("text", "general").await;
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let form = |channel: &str| format!("/api/v1/channels/{channel}/form");
    let responses = |channel: &str| format!("/api/v1/channels/{channel}/form/responses");
    let questions = json!({
        "title": " Officer application ",
        "description": "Tell us about yourself.",
        "fields": [
            { "id": "name", "label": " In-game name ", "kind": "text", "required": true, "minLength": 2 },
            { "id": "why", "label": "Why you?", "kind": "textarea", "help": "A few lines." },
            { "id": "mic", "label": "Microphone?", "kind": "choice", "required": true, "options": [" Yes ", "No"] }
        ]
    });

    // No form until one is saved; channels.manage saves it.
    let (status, body) = call(Method::GET, form(&officers), &applicant, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = call(
        Method::PUT,
        form(&officers),
        &applicant,
        Some(questions.clone()),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(Method::PUT, form(&general), &owner, Some(questions.clone())).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(
        Method::PUT,
        form(&officers),
        &owner,
        Some(json!({
            "title": "",
            "description": "x".repeat(2001),
            "fields": [
                { "id": "Bad Id", "label": "a", "kind": "text" },
                { "id": "dup", "label": "", "kind": "number" },
                { "id": "dup", "label": "b", "kind": "choice", "options": ["only"], "minLength": 1 },
                { "id": "c", "label": "c", "kind": "text", "options": ["a", "b"], "minLength": 201, "help": "h".repeat(301) },
                { "id": "d", "label": "d", "kind": "choice", "options": ["a", "A ", "a"] }
            ]
        })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    for key in [
        "title",
        "description",
        "fields[0].id",
        "fields[1].label",
        "fields[1].kind",
        "fields[2].id",
        "fields[2].options",
        "fields[2].minLength",
        "fields[3].options",
        "fields[3].minLength",
        "fields[3].help",
        "fields[4].options",
    ] {
        assert!(body["fields"][key].is_string(), "{key}: {body}");
    }
    let (status, body) = call(
        Method::PUT,
        form(&officers),
        &owner,
        Some(json!({ "title": "Empty", "fields": [] })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["fields"].is_string());
    let (status, saved) = call(
        Method::PUT,
        form(&officers),
        &owner,
        Some(questions.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["title"], "Officer application");
    assert_eq!(saved["kind"], "application");
    assert_eq!(saved["fields"][0]["label"], "In-game name");
    assert_eq!(saved["fields"][2]["options"], json!(["Yes", "No"]));
    assert_eq!(saved["fields"][0].get("options"), None);
    let (status, shown) = call(Method::GET, form(&officers), &applicant, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shown["id"], officers.as_str());
    assert_eq!(shown["myResponse"], Value::Null);
    assert_eq!(shown["myStatus"], Value::Null);
    assert_eq!(shown["responseCount"], 0);
    assert_eq!(shown["fields"], saved["fields"]);
    let (status, body) = call(Method::GET, form(&officers), &outsider, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Answers are checked on the server, each problem named.
    let (status, body) = call(
        Method::POST,
        responses(&officers),
        &applicant,
        Some(json!({ "answers": { "name": "K", "mic": "Maybe", "extra": "x" } })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    for key in ["answers.name", "answers.mic", "answers.extra"] {
        assert!(body["fields"][key].is_string(), "{key}: {body}");
    }
    let (status, body) = call(
        Method::POST,
        responses(&officers),
        &applicant,
        Some(json!({ "answers": { "name": "Two\nlines", "mic": "Yes" } })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, mine) = call(
        Method::POST,
        responses(&officers),
        &applicant,
        Some(json!({ "answers": { "name": " Kestrel ", "why": "  ", "mic": "Yes" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    assert_eq!(
        mine["myResponse"],
        json!({ "name": "Kestrel", "mic": "Yes" })
    );
    assert_eq!(mine["myStatus"], "pending");
    assert_eq!(mine["responseCount"], 1);
    // Updating replaces the answers; there is still one response.
    let (_, mine) = call(
        Method::POST,
        responses(&officers),
        &applicant,
        Some(json!({ "answers": { "name": "Kestrel", "why": "Led squads for years.", "mic": "No" } })),
    )
    .await;
    assert_eq!(mine["myResponse"]["mic"], "No");
    assert_eq!(mine["responseCount"], 1);
    let (status, _) = call(
        Method::POST,
        responses(&officers),
        &other,
        Some(json!({ "answers": { "name": "Rook", "mic": "Yes" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = call(
        Method::POST,
        responses(&officers),
        &outsider,
        Some(json!({ "answers": { "name": "Spy", "mic": "Yes" } })),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Reviewers read the responses, oldest first; members cannot.
    let (status, body) = call(Method::GET, responses(&officers), &applicant, None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, page) = call(
        Method::GET,
        format!("{}?limit=1", responses(&officers)),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let first = page["items"][0].clone();
    assert_eq!(first["userId"], applicant_id.to_string());
    assert_eq!(first["answers"]["why"], "Led squads for years.");
    assert_eq!(first["status"], "pending");
    let cursor = page["nextCursor"].as_str().unwrap().to_owned();
    let (_, page) = call(
        Method::GET,
        format!("{}?cursor={cursor}", responses(&officers)),
        &owner,
        None,
    )
    .await;
    assert_eq!(page["items"][0]["answers"]["name"], "Rook");
    assert_eq!(page["nextCursor"], Value::Null);
    // Editing the form leaves answered fields as they were.
    let mut edited = questions.clone();
    edited["fields"].as_array_mut().unwrap().remove(1);
    let (status, _) = call(Method::PUT, form(&officers), &owner, Some(edited)).await;
    assert_eq!(status, StatusCode::OK);
    let (_, page) = call(Method::GET, responses(&officers), &owner, None).await;
    assert_eq!(page["items"][0]["fields"].as_array().unwrap().len(), 3);
    let (_, shown) = call(Method::GET, form(&officers), &applicant, None).await;
    assert_eq!(shown["fields"].as_array().unwrap().len(), 2);

    // Approving or denying is for channels.manage, once.
    let decide = |id: &Value, verdict: &str, token: &str| {
        call(
            Method::POST,
            format!("/api/v1/form-responses/{}/{verdict}", id.as_str().unwrap()),
            token,
            None,
        )
    };
    let (status, body) = decide(&first["id"], "approve", &applicant).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, decided) = decide(&first["id"], "approve", &owner).await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(decided["status"], "approved");
    assert!(decided["reviewerId"].is_string());
    assert!(decided["reviewedAt"].is_string());
    let (status, body) = decide(&first["id"], "deny", &owner).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(
        Method::POST,
        responses(&officers),
        &applicant,
        Some(json!({ "answers": { "name": "Kestrel", "mic": "Yes" } })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (_, shown) = call(Method::GET, form(&officers), &applicant, None).await;
    assert_eq!(shown["myStatus"], "approved");
    let (_, page) = call(Method::GET, responses(&officers), &owner, None).await;
    let (status, denied) = decide(&page["items"][1]["id"], "deny", &owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(denied["status"], "denied");
    let audited: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM community_audit WHERE community_id = $1 AND action LIKE 'form.%' ORDER BY id",
    )
    .bind(unit.parse::<Uuid>().unwrap())
    .fetch_all(&h.pool)
    .await
    .unwrap();
    assert_eq!(audited, ["form.approve", "form.deny"]);

    // An update waiting while a decision commits sees it decided.
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&outsider),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        Method::POST,
        responses(&officers),
        &outsider,
        Some(json!({ "answers": { "name": "Vesper", "mic": "Yes" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut deciding = h.pool.begin().await.unwrap();
    sqlx::query(
        "UPDATE form_responses SET status = 'approved' WHERE channel_id = $1
           AND user_id = (SELECT id FROM users WHERE username LIKE 'fm_outsider%')",
    )
    .bind(officers.parse::<Uuid>().unwrap())
    .execute(&mut *deciding)
    .await
    .unwrap();
    let commit = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        deciding.commit().await.unwrap();
    };
    let ((status, body), ()) = tokio::join!(
        call(
            Method::POST,
            responses(&officers),
            &outsider,
            Some(json!({ "answers": { "name": "Changed", "mic": "No" } })),
        ),
        commit
    );
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let kept: String = sqlx::query_scalar(
        "SELECT answers->>'name' FROM form_responses WHERE channel_id = $1
           AND user_id = (SELECT id FROM users WHERE username LIKE 'fm_outsider%')",
    )
    .bind(officers.parse::<Uuid>().unwrap())
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert_eq!(kept, "Vesper");

    // Form channels take responses without review.
    let (status, _) = call(Method::PUT, form(&signup), &owner, Some(questions.clone())).await;
    assert_eq!(status, StatusCode::OK);
    let (_, signed) = call(
        Method::POST,
        responses(&signup),
        &applicant,
        Some(json!({ "answers": { "name": "Kestrel", "mic": "Yes" } })),
    )
    .await;
    assert_eq!(signed["kind"], "form");
    assert_eq!(signed["myStatus"], "submitted");
    let (_, page) = call(Method::GET, responses(&signup), &owner, None).await;
    let (status, body) = decide(&page["items"][0]["id"], "approve", &owner).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // Archived channels are read-only.
    sqlx::query("UPDATE channels SET archived = true WHERE id = $1")
        .bind(signup.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, body) = call(
        Method::POST,
        responses(&signup),
        &other,
        Some(json!({ "answers": { "name": "Rook", "mic": "Yes" } })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(Method::PUT, form(&signup), &owner, Some(questions.clone())).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, _) = call(Method::GET, form(&signup), &other, None).await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query("UPDATE channels SET archived = true WHERE id = $1")
        .bind(officers.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE form_responses SET status = 'pending' WHERE id = $1")
        .bind(
            page["items"][0]["id"]
                .as_str()
                .unwrap()
                .parse::<Uuid>()
                .unwrap(),
        )
        .execute(&h.pool)
        .await
        .unwrap();
    let (_, page) = call(Method::GET, responses(&officers), &owner, None).await;
    sqlx::query("UPDATE form_responses SET status = 'pending' WHERE id = $1")
        .bind(
            page["items"][1]["id"]
                .as_str()
                .unwrap()
                .parse::<Uuid>()
                .unwrap(),
        )
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, body) = decide(&page["items"][1]["id"], "approve", &owner).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn event_ics_export() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 80]).await;
    let (_, owner) = h.account("ix_owner", false).await;
    let (_, member) = h.account("ix_member", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let unit = community(&h, &owner, "Ics Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, ops) = h
        .call(
            Method::POST,
            &format!("{base}/channels"),
            Some(&owner),
            Some(json!({ "type": "calendar", "name": "ops" })),
        )
        .await;
    let ops = ops["id"].as_str().unwrap().to_owned();
    let (status, _, op) = h
        .call(
            Method::POST,
            &format!("/api/v1/channels/{ops}/events"),
            Some(&owner),
            Some(json!({
                "title": "CQB training, night", "description": "Bring NODs.\nComms on Platoon Net.",
                "location": "Range 2", "start": "2026-10-23T19:00:00-05:00", "durationMinutes": 90,
                "timeZone": "America/Chicago", "recurrence": { "frequency": "weekly", "count": 6 }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{op}");
    let (_, _, mine) = h
        .call(
            Method::POST,
            "/api/v1/events",
            Some(&owner),
            Some(json!({ "title": "Dentist", "start": "2026-11-02T15:00:00Z", "durationMinutes": 60, "timeZone": "UTC" })),
        )
        .await;
    let export = |token: &str, ids: String| {
        let request = Request::builder()
            .uri(format!("/api/v1/events.ics?ids={ids}"))
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        let app = h.app.clone();
        async move {
            let response = app.oneshot(request).await.unwrap();
            let status = response.status();
            let headers = response.headers().clone();
            let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                .await
                .unwrap();
            (status, headers, String::from_utf8(bytes.to_vec()).unwrap())
        }
    };
    let id = |event: &Value| event["id"].as_str().unwrap().to_owned();

    let (status, headers, text) = export(&owner, format!("{},{}", id(&op), id(&mine))).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        headers[header::CONTENT_TYPE],
        "text/calendar; charset=utf-8"
    );
    assert!(
        headers[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("attachment")
    );
    let unfolded = text.replace("\r\n ", "");
    assert!(unfolded.starts_with("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n"));
    assert_eq!(unfolded.matches("BEGIN:VEVENT").count(), 2);
    assert!(unfolded.contains("DTSTART;TZID=America/Chicago:20261023T190000\r\n"));
    assert!(unfolded.contains("RRULE:FREQ=WEEKLY;INTERVAL=1;COUNT=6\r\n"));
    assert!(unfolded.contains("DURATION:PT90M\r\n"));
    assert!(unfolded.contains("SUMMARY:CQB training\\, night\r\n"));
    assert!(unfolded.contains("DESCRIPTION:Bring NODs.\\nComms on Platoon Net.\r\n"));
    assert!(unfolded.contains("LOCATION:Range 2\r\n"));
    assert!(unfolded.contains(&format!("UID:{}@", id(&op))));
    assert!(unfolded.contains("DTSTART;TZID=UTC:20261102T150000\r\n"));
    // Each zone used is defined once, with its offset changes.
    assert_eq!(unfolded.matches("BEGIN:VTIMEZONE").count(), 2);
    assert!(unfolded.contains("BEGIN:VTIMEZONE\r\nTZID:America/Chicago\r\n"));
    assert!(unfolded.contains("BEGIN:VTIMEZONE\r\nTZID:UTC\r\n"));
    // Chicago's yearly daylight saving repeats without end, so repeats
    // beyond the scanned span keep their local time.
    assert!(unfolded.contains(
        "BEGIN:STANDARD\r\nDTSTART:20261101T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU\r\nTZOFFSETFROM:-0500\r\nTZOFFSETTO:-0600\r\nEND:STANDARD\r\n"
    ));
    assert!(unfolded.contains(
        "BEGIN:DAYLIGHT\r\nDTSTART:20270314T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU\r\nTZOFFSETFROM:-0600\r\nTZOFFSETTO:-0500\r\nEND:DAYLIGHT\r\n"
    ));
    let chicago = unfolded
        .split("TZID:America/Chicago\r\n")
        .nth(1)
        .unwrap()
        .split("END:VTIMEZONE")
        .next()
        .unwrap();
    assert_eq!(chicago.matches("BEGIN:").count(), 3, "{chicago}");
    let utc_zone = unfolded
        .split("TZID:UTC\r\n")
        .nth(1)
        .unwrap()
        .split("END:VTIMEZONE")
        .next()
        .unwrap();
    assert_eq!(utc_zone.matches("BEGIN:").count(), 1, "{utc_zone}");
    assert!(unfolded.find("END:VTIMEZONE").unwrap() < unfolded.find("BEGIN:VEVENT").unwrap());
    // An offset change off the 15-minute grid keeps its exact moment:
    // Monrovia moved from -0:44:30 to UTC at 00:44:30 UTC on 1972-01-07.
    let (status, _, monrovia) = h
        .call(
            Method::POST,
            "/api/v1/events",
            Some(&owner),
            Some(json!({ "title": "Old net", "start": "1971-12-20T12:00:00Z", "durationMinutes": 30, "timeZone": "Africa/Monrovia" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{monrovia}");
    let (_, _, old) = export(&owner, id(&monrovia)).await;
    assert!(
        old.replace("\r\n ", "")
            .contains("DTSTART:19720107T000000\r\nTZOFFSETFROM:-004430\r\nTZOFFSETTO:+0000\r\n"),
        "{old}"
    );
    // Each line ends in CRLF and fits 75 octets.
    for line in text.split("\r\n") {
        assert!(line.len() <= 75, "{line}");
    }
    // Duplicates collapse.
    let (_, _, text) = export(&owner, format!("{0},{0}", id(&op))).await;
    assert_eq!(text.matches("BEGIN:VEVENT").count(), 1);
    // Events in the same zone share one VTIMEZONE.
    let (_, _, briefing) = h
        .call(
            Method::POST,
            &format!("/api/v1/channels/{ops}/events"),
            Some(&owner),
            Some(json!({ "title": "Briefing", "start": "2026-12-01T18:00:00-06:00", "durationMinutes": 30, "timeZone": "America/Chicago" })),
        )
        .await;
    let (_, _, text) = export(&owner, format!("{},{}", id(&op), id(&briefing))).await;
    assert_eq!(text.matches("BEGIN:VEVENT").count(), 2);
    assert_eq!(text.matches("BEGIN:VTIMEZONE").count(), 1);

    // Members export what they can see; someone else's personal event, or
    // an unknown id, makes the whole export 404.
    let (status, _, text) = export(&member, id(&op)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(text.contains("SUMMARY:CQB"));
    for ids in [
        format!("{},{}", id(&op), id(&mine)),
        "00000000-0000-0000-0000-000000000000".to_owned(),
    ] {
        let (status, _, body) = export(&member, ids).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["code"], "not_found");
    }
    // Ids are checked.
    for ids in [
        "nope".to_owned(),
        vec![id(&op); 1]
            .into_iter()
            .chain((0..100).map(|_| Uuid::now_v7().to_string()))
            .collect::<Vec<_>>()
            .join(","),
    ] {
        let (status, _, body) = export(&owner, ids).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["code"], "validation_failed");
    }
    let (status, _, _) = h
        .call(Method::GET, "/api/v1/events.ics?ids=x", None, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn availability_grid() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 81]).await;
    let (_, owner) = h.account("av_owner", false).await;
    let (ann_id, ann) = h.account("av_ann", false).await;
    let (ben_id, ben) = h.account("av_ben", false).await;
    let (_, outsider) = h.account("av_outsider", false).await;
    let owner = h.login(&owner).await;
    let ann = h.login(&ann).await;
    let ben = h.login(&ben).await;
    let outsider = h.login(&outsider).await;
    let unit = community(&h, &owner, "Availability Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    for token in [&ann, &ben] {
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, _) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let plan = channel("scheduling", "plan").await;
    let general = channel("text", "general").await;
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let path = |channel: &str| format!("/api/v1/channels/{channel}/availability");
    let now = OffsetDateTime::now_utc();
    let next = now
        .replace_minute(0)
        .unwrap()
        .replace_second(0)
        .unwrap()
        .replace_nanosecond(0)
        .unwrap()
        + time::Duration::hours(1);
    let hour = |n: i64| (next + time::Duration::hours(n)).format(&Rfc3339).unwrap();
    let mark = |token: &str, hours: Vec<String>, available: bool| {
        call(
            Method::PUT,
            path(&plan),
            token,
            Some(json!({ "hours": hours, "available": available })),
        )
    };
    let window = format!(
        "{}?from={}&to={}",
        path(&plan),
        hour(0),
        (next + time::Duration::days(7)).format(&Rfc3339).unwrap()
    );
    let grid = |token: &str| {
        let (call, window, token) = (&call, window.clone(), token.to_owned());
        async move {
            let (status, body) = call(Method::GET, window, &token, None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body
        }
    };
    let counts = |grid: &Value| -> Vec<(String, i64, bool)> {
        grid["slots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|slot| {
                (
                    slot["hour"].as_str().unwrap().to_owned(),
                    slot["availableCount"].as_i64().unwrap(),
                    slot["mine"].as_bool().unwrap(),
                )
            })
            .collect()
    };
    let utc = |n: i64| {
        (next + time::Duration::hours(n))
            .to_offset(time::UtcOffset::UTC)
            .format(&Rfc3339)
            .unwrap()
    };

    // Members mark their free hours; everyone sees the counts.
    let (status, body) = mark(&ann, vec![hour(0), hour(1), hour(2)], true).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _) = mark(&ben, vec![hour(1), hour(2), hour(1)], true).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = mark(&ann, vec![hour(0)], true).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let seen = grid(&ann).await;
    assert_eq!(seen["memberCount"], 3);
    assert_eq!(
        counts(&seen),
        [(utc(0), 1, true), (utc(1), 2, true), (utc(2), 2, true)]
    );
    assert_eq!(
        counts(&grid(&owner).await),
        [(utc(0), 1, false), (utc(1), 2, false), (utc(2), 2, false)]
    );
    // Unmarking removes only the caller's hours.
    let (status, _) = mark(&ann, vec![hour(1)], false).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        counts(&grid(&ben).await),
        [(utc(0), 1, false), (utc(1), 1, true), (utc(2), 2, true)]
    );

    // Hours are checked.
    let many: Vec<String> = (0..169).map(hour).collect();
    for hours in [
        vec![],
        many,
        vec![
            (next + time::Duration::minutes(30))
                .format(&Rfc3339)
                .unwrap(),
        ],
        vec![(next + time::Duration::days(91)).format(&Rfc3339).unwrap()],
        vec![(next - time::Duration::days(2)).format(&Rfc3339).unwrap()],
    ] {
        let (status, body) = mark(&ann, hours, true).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }
    let (status, body) = call(
        Method::PUT,
        path(&plan),
        &ann,
        Some(json!({ "hours": ["tonight"], "available": true })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    // Windows are bounded.
    for (from, to) in [(hour(5), hour(5)), (hour(0), hour(24 * 32))] {
        let (status, body) = call(
            Method::GET,
            format!("{}?from={from}&to={to}", path(&plan)),
            &ann,
            None,
        )
        .await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }
    // Scheduling channels only, and members only.
    let (status, body) = call(
        Method::PUT,
        path(&general),
        &ann,
        Some(json!({ "hours": [hour(0)], "available": true })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = mark(&outsider, vec![hour(0)], true).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = call(Method::GET, window.clone(), &outsider, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Members who can no longer see the channel are not counted.
    let (status, body) = call(
        Method::PUT,
        format!("{base}/channels/{plan}/overrides"),
        &owner,
        Some(json!({ "userId": ben_id, "deny": ["channels.view"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let seen = grid(&ann).await;
    assert_eq!(seen["memberCount"], 2);
    assert_eq!(counts(&seen), [(utc(0), 1, true), (utc(2), 1, true)]);
    let (status, _) = call(
        Method::PUT,
        format!("{base}/channels/{plan}/overrides"),
        &owner,
        Some(json!({ "userId": ben_id })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(grid(&ann).await["memberCount"], 3);

    // Archived channels keep their grid but take no changes.
    sqlx::query("UPDATE channels SET archived = true WHERE id = $1")
        .bind(plan.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, body) = mark(&ann, vec![hour(3)], true).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    assert_eq!(counts(&grid(&ann).await).len(), 3);
    sqlx::query("UPDATE channels SET archived = false WHERE id = $1")
        .bind(plan.parse::<Uuid>().unwrap())
        .execute(&h.pool)
        .await
        .unwrap();

    // Old marks go when their owner next changes theirs.
    sqlx::query(
        "INSERT INTO availability (channel_id, user_id, hour)
         VALUES ($1, $2, date_trunc('hour', now() - interval '40 days', 'UTC')),
                ($1, $2, date_trunc('hour', now() - interval '20 days', 'UTC'))",
    )
    .bind(plan.parse::<Uuid>().unwrap())
    .bind(ann_id)
    .execute(&h.pool)
    .await
    .unwrap();
    let (status, _) = mark(&ann, vec![hour(4)], true).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let old: i64 =
        sqlx::query_scalar("SELECT count(*) FROM availability WHERE user_id = $1 AND hour < now()")
            .bind(ann_id)
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!(old, 1);
    // A narrower window holds only its own hours.
    let (status, narrow) = call(
        Method::GET,
        format!("{}?from={}&to={}", path(&plan), hour(3), hour(5)),
        &ann,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(counts(&narrow), [(utc(4), 1, true)]);

    // Leaving the community drops the member's marks.
    let (status, _) = call(Method::POST, format!("{base}/leave"), &ben, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM availability WHERE user_id = $1")
        .bind(ben_id)
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(left, 0);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn levels_and_xp() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 82]).await;
    let (owner_id, owner) = h.account("lv_owner", false).await;
    let (member_id, member) = h.account("lv_member", false).await;
    let (outsider_id, outsider) = h.account("lv_outsider", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let outsider = h.login(&outsider).await;
    let unit = community(&h, &owner, "Level Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let channel = |kind: &'static str, name: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let general = channel("text", "general").await;
    let forum = channel("forum", "help").await;
    let wiki = channel("documents", "wiki").await;
    let ops = channel("calendar", "ops").await;
    let levels = format!("{base}/levels");
    let board = format!("{base}/levels/members");
    let xp = |token: &str| {
        let fetch = call(Method::GET, levels.clone(), token, None);
        async move {
            let (status, body) = fetch.await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["me"]["xp"].as_i64().unwrap()
        }
    };
    let say = |token: &str| {
        call(
            Method::POST,
            format!("/api/v1/channels/{general}/messages"),
            token,
            Some(json!({ "body": "o7" })),
        )
    };
    // Lets the next activity earn XP again, as if a minute had passed.
    let wait_a_minute = |user: Uuid| {
        let pool = h.pool.clone();
        async move {
            sqlx::query(
                "UPDATE member_xp SET activity_at = activity_at - interval '61 seconds'
                 WHERE user_id = $1",
            )
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        }
    };

    // Off by default: settings show, nothing is earned, no leaderboard.
    let (status, body) = call(Method::GET, levels.clone(), &member, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "enabled": false, "rewards": [],
                "me": { "xp": 0, "level": 0, "levelXp": 0, "nextLevelXp": 100 } })
    );
    let (status, _) = say(&member).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(xp(&member).await, 0);
    let (status, body) = call(Method::GET, board.clone(), &member, None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = call(Method::GET, levels.clone(), &outsider, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Settings: community.manage; rewards also take what assigning takes.
    let role = |name: &'static str, permissions: Value| {
        let fetch = call(
            Method::POST,
            format!("{base}/roles"),
            &owner,
            Some(json!({ "name": name, "permissions": permissions })),
        );
        async move {
            let (status, body) = fetch.await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let veteran = role("Veteran", json!([])).await;
    let sergeant = role("Sergeant", json!(["roles.manage"])).await;
    let admin = role("Admin", json!(["community.manage"])).await;
    let default_role = roles(&h, &owner, &unit)
        .await
        .into_iter()
        .find(|(_, _, position)| *position == 0)
        .unwrap()
        .1;
    let settings =
        |rewards: Value, enabled: bool| json!({ "enabled": enabled, "rewards": rewards });
    let (status, body) = call(
        Method::PUT,
        levels.clone(),
        &member,
        Some(settings(json!([]), true)),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    for (rewards, field) in [
        (
            json!([{ "level": 0, "roleId": veteran }]),
            "rewards.0.level",
        ),
        (
            json!([{ "level": 1001, "roleId": veteran }]),
            "rewards.0.level",
        ),
        (
            json!([{ "level": 2, "roleId": veteran }, { "level": 2, "roleId": veteran }]),
            "rewards.1",
        ),
        (
            json!([{ "level": 1, "roleId": Uuid::now_v7() }]),
            "rewards.0.roleId",
        ),
        (
            json!([{ "level": 1, "roleId": default_role }]),
            "rewards.0.roleId",
        ),
        (
            Value::Array(
                (1..=51)
                    .map(|level| json!({ "level": level, "roleId": veteran }))
                    .collect(),
            ),
            "rewards",
        ),
    ] {
        let (status, body) = call(
            Method::PUT,
            levels.clone(),
            &owner,
            Some(settings(rewards, true)),
        )
        .await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
        assert!(body["fields"][field].is_string(), "{body}");
    }
    let rewards = json!([{ "level": 1, "roleId": veteran }, { "level": 5, "roleId": sergeant }]);
    let (status, body) = call(
        Method::PUT,
        levels.clone(),
        &owner,
        Some(settings(rewards.clone(), true)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], true);
    assert_eq!(body["rewards"], rewards);
    // An admin without roles.manage may switch levels and keep the rewards,
    // but not change them.
    let (status, _) = call(
        Method::PUT,
        format!("{base}/members/{member_id}/roles/{admin}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(
        Method::PUT,
        levels.clone(),
        &member,
        Some(settings(json!([{ "level": 1, "roleId": veteran }]), true)),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::PUT,
        levels.clone(),
        &member,
        Some(settings(json!([{ "level": 2, "roleId": admin }, { "level": 1, "roleId": veteran }, { "level": 5, "roleId": sergeant }]), true)),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::PUT,
        levels.clone(),
        &member,
        Some(settings(rewards.clone(), true)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // A reward for a role below theirs still needs roles.manage...
    let recruit = role("Recruit", json!([])).await;
    let positions = roles(&h, &owner, &unit).await;
    let position = |id: &str| positions.iter().find(|r| r.1 == id).unwrap().2;
    assert!(position(&recruit) < position(&admin) && position(&admin) < position(&veteran));
    let with_recruit = json!([
        { "level": 1, "roleId": veteran },
        { "level": 5, "roleId": sergeant },
        { "level": 3, "roleId": recruit }
    ]);
    let (status, body) = call(
        Method::PUT,
        levels.clone(),
        &member,
        Some(settings(with_recruit.clone(), true)),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::PUT,
        format!("{base}/roles/{admin}"),
        &owner,
        Some(json!({ "name": "Admin", "permissions": ["community.manage", "roles.manage"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(
        Method::PUT,
        levels.clone(),
        &member,
        Some(settings(with_recruit.clone(), true)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // ...and one for a role above theirs is refused even with it.
    let mut above = with_recruit.clone();
    above
        .as_array_mut()
        .unwrap()
        .push(json!({ "level": 2, "roleId": veteran }));
    let (status, body) = call(
        Method::PUT,
        levels.clone(),
        &member,
        Some(settings(above, true)),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::PUT,
        levels.clone(),
        &owner,
        Some(settings(rewards.clone(), true)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/members/{member_id}/roles/{admin}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Activity earns 10 XP, at most once a minute.
    let (status, _) = say(&member).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(xp(&member).await, 10);
    let (status, _) = say(&member).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(xp(&member).await, 10);
    wait_a_minute(member_id).await;
    let (status, body) = call(
        Method::POST,
        format!("/api/v1/channels/{forum}/threads"),
        &member,
        Some(json!({ "title": "Loadouts", "body": "Start here" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(xp(&member).await, 20);
    wait_a_minute(member_id).await;
    let thread = body;
    let (status, body) = call(
        Method::POST,
        format!("/api/v1/threads/{}/posts", thread["id"].as_str().unwrap()),
        &member,
        Some(json!({ "body": "And here" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(xp(&member).await, 30);
    // Documents: creating, saving and commenting.
    let (status, doc) = call(
        Method::POST,
        format!("/api/v1/channels/{wiki}/documents"),
        &owner,
        Some(json!({ "title": "SOP", "markdown": "# SOP" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{doc}");
    assert_eq!(xp(&owner).await, 10);
    let doc = format!("/api/v1/documents/{}", doc["id"].as_str().unwrap());
    wait_a_minute(owner_id).await;
    let (status, body) = call(
        Method::PUT,
        format!("{doc}/content"),
        &owner,
        Some(json!({ "markdown": "# SOP v2", "baseRevision": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(xp(&owner).await, 20);
    wait_a_minute(owner_id).await;
    let (status, body) = call(
        Method::POST,
        format!("{doc}/comments"),
        &owner,
        Some(json!({ "body": "Reviewed" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(xp(&owner).await, 30);

    // Attendance: the host marks members who attended a started occurrence.
    let (status, drill) = call(
        Method::POST,
        format!("/api/v1/channels/{ops}/events"),
        &owner,
        Some(
            json!({ "title": "Drill", "start": "2026-01-01T18:00:00Z", "durationMinutes": 60,
                     "timeZone": "UTC", "recurrence": { "frequency": "weekly" } }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{drill}");
    let attendance = format!(
        "/api/v1/events/{}/attendance",
        drill["id"].as_str().unwrap()
    );
    let mark = |token: &str, occurrence: &str, user: &Uuid, attended: bool| {
        call(
            Method::PUT,
            attendance.clone(),
            token,
            Some(json!({ "occurrence": occurrence, "userId": user, "attended": attended })),
        )
    };
    let (first, second) = ("2026-01-01T18:00:00Z", "2026-01-08T18:00:00Z");
    let (status, body) = mark(&member, first, &member_id, true).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = mark(&owner, "2026-01-02T18:00:00Z", &member_id, true).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["occurrence"].is_string(), "{body}");
    let (status, body) = mark(&owner, "2027-01-07T18:00:00Z", &member_id, true).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = mark(&owner, first, &outsider_id, true).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["userId"].is_string(), "{body}");
    let (status, _) = mark(&owner, first, &member_id, true).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(xp(&member).await, 80);
    // Attendance does not restart the activity minute.
    let (status, _) = say(&member).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(xp(&member).await, 80);
    // Marking again earns nothing more.
    let (status, _) = mark(&owner, first, &member_id, true).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(xp(&member).await, 80);
    let (status, body) = call(
        Method::GET,
        format!("{attendance}?occurrence={first}"),
        &member,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "occurrence": first, "userIds": [member_id.to_string()] })
    );
    // Reaching level 1 grants its reward, once.
    let member_roles = || {
        let fetch = call(Method::GET, format!("{base}/members"), &owner, None);
        let member_id = member_id.to_string();
        async move {
            let (_, body) = fetch.await;
            body["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["userId"] == member_id.as_str())
                .unwrap()["roleIds"]
                .clone()
        }
    };
    assert_eq!(member_roles().await, json!([]));
    let (status, _) = mark(&owner, second, &member_id, true).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(Method::GET, levels.clone(), &member, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["me"],
        json!({ "xp": 130, "level": 1, "levelXp": 100, "nextLevelXp": 400 })
    );
    assert_eq!(member_roles().await, json!([veteran]));
    let rewarded = || {
        let (pool, unit) = (h.pool.clone(), Uuid::parse_str(&unit).unwrap());
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM community_audit
                 WHERE community_id = $1 AND action = 'member.level.reward'",
            )
            .bind(unit)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(rewarded().await, 1);
    // Unmarking takes the XP back; the reward stays.
    let (status, _) = mark(&owner, second, &member_id, false).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(xp(&member).await, 80);
    assert_eq!(member_roles().await, json!([veteran]));
    // A moderator's removal sticks until the level is reached again.
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/members/{member_id}/roles/{veteran}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    wait_a_minute(member_id).await;
    let (status, _) = say(&member).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(xp(&member).await, 90);
    assert_eq!(member_roles().await, json!([]));
    // Personal events have no attendance.
    let (_, personal) = call(
        Method::POST,
        "/api/v1/events".to_owned(),
        &owner,
        Some(json!({ "title": "Dentist", "start": "2026-01-01T15:00:00Z", "durationMinutes": 60, "timeZone": "UTC" })),
    )
    .await;
    let (status, body) = call(
        Method::PUT,
        format!(
            "/api/v1/events/{}/attendance",
            personal["id"].as_str().unwrap()
        ),
        &owner,
        Some(json!({ "occurrence": "2026-01-01T15:00:00Z", "userId": owner_id, "attended": true })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // Members whose XP went back to nothing are left off the leaderboard.
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&outsider),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = mark(&owner, first, &outsider_id, true).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(xp(&outsider).await, 50);
    let (status, _) = mark(&owner, first, &outsider_id, false).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(xp(&outsider).await, 0);

    // The leaderboard: most XP first, in pages.
    let (status, page) = call(Method::GET, format!("{board}?limit=1"), &member, None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["items"][0]["userId"], member_id.to_string());
    assert_eq!(page["items"][0]["rank"], 1);
    assert_eq!(page["items"][0]["xp"], 90);
    assert_eq!(page["items"][0]["level"], 0);
    assert!(
        page["items"][0]["username"]
            .as_str()
            .unwrap()
            .starts_with("lv_member")
    );
    let cursor = page["nextCursor"].as_str().unwrap();
    let (status, page) = call(
        Method::GET,
        format!("{board}?limit=1&cursor={cursor}"),
        &member,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["items"][0]["userId"], owner_id.to_string());
    assert_eq!(page["items"][0]["rank"], 2);
    assert_eq!(page["nextCursor"], Value::Null);
    let (status, body) = call(Method::GET, format!("{board}?cursor=nope"), &member, None).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");

    // Switched off: nothing is earned, and unmarking what earned nothing
    // takes nothing.
    let (status, _) = call(
        Method::PUT,
        levels.clone(),
        &owner,
        Some(settings(rewards.clone(), false)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    wait_a_minute(member_id).await;
    let (status, _) = say(&member).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = mark(&owner, second, &member_id, true).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(
        Method::PUT,
        levels.clone(),
        &owner,
        Some(settings(rewards.clone(), true)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = mark(&owner, second, &member_id, false).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(xp(&member).await, 90);

    // Reaching level 2 does not grant level 1's reward again.
    sqlx::query("UPDATE member_xp SET xp = 395 WHERE user_id = $1")
        .bind(member_id)
        .execute(&h.pool)
        .await
        .unwrap();
    wait_a_minute(member_id).await;
    let (status, _) = say(&member).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(xp(&member).await, 405);
    assert_eq!(member_roles().await, json!([]));
    let (_, page) = call(Method::GET, board.clone(), &member, None).await;
    assert_eq!(page["items"][0]["level"], 2);
    // Nothing was granted, so nothing more is audited.
    assert_eq!(rewarded().await, 1);
    let audited: Vec<(String, i64)> = sqlx::query_as(
        "SELECT action, count(*) FROM community_audit
         WHERE community_id = $1 AND action IN ('levels.update', 'member.level.reward')
         GROUP BY action ORDER BY action",
    )
    .bind(Uuid::parse_str(&unit).unwrap())
    .fetch_all(&h.pool)
    .await
    .unwrap();
    assert_eq!(
        audited,
        [
            ("levels.update".to_owned(), 6),
            ("member.level.reward".to_owned(), 1)
        ]
    );

    // Deleting a role drops its rewards; leaving forgets XP and attendance.
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/roles/{sergeant}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, body) = call(Method::GET, levels.clone(), &owner, None).await;
    assert_eq!(body["rewards"], json!([{ "level": 1, "roleId": veteran }]));
    let (status, _) = call(Method::POST, format!("{base}/leave"), &member, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let left: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM member_xp WHERE user_id = $1),
                (SELECT count(*) FROM event_attendance WHERE user_id = $1)",
    )
    .bind(member_id)
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert_eq!(left, (0, 0));

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn community_deletion_grace() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 83]).await;
    let (_, owner) = h.account("del_owner", false).await;
    let (_, member) = h.account("del_member", false).await;
    let (_, outsider) = h.account("del_outsider", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let outsider = h.login(&outsider).await;
    let id = community(&h, &owner, "Doomed Unit").await;
    // The instance manifest lists recruiting communities too.
    sqlx::query("UPDATE instance_settings SET public_listing = true")
        .execute(&h.pool)
        .await
        .unwrap();
    let base = format!("/api/v1/communities/{id}");
    let invite = |uses: i64| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    &format!("{base}/invites"),
                    Some(owner),
                    Some(json!({ "maxUses": uses })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["code"].as_str().unwrap().to_owned()
        }
    };
    let code = invite(1).await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": code })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let late_code = invite(5).await;
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/recruitment"),
            Some(&owner),
            Some(json!({ "recruitment": "open", "applicationQuestions": [] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let listed = |token: String| {
        let h = &h;
        let id = id.clone();
        async move {
            let (_, _, body) = h
                .call(
                    Method::GET,
                    "/api/v1/communities/discover",
                    Some(&token),
                    None,
                )
                .await;
            let (status, _, manifest) =
                h.call(Method::GET, "/.well-known/muster", None, None).await;
            assert_eq!(status, StatusCode::OK, "{manifest}");
            let in_manifest = manifest["communities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["id"] == id.as_str());
            let in_discovery = body["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["id"] == id.as_str());
            assert_eq!(in_manifest, in_discovery, "{manifest}");
            in_discovery
        }
    };
    assert!(listed(outsider.clone()).await);
    let (_, _, shown) = h.call(Method::GET, &base, Some(&member), None).await;
    assert_eq!(shown["deletesAt"], Value::Null);

    // Only the owner deletes; it starts a seven-day grace period.
    let (status, _, body) = h.call(Method::DELETE, &base, Some(&member), None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let before = OffsetDateTime::now_utc();
    let (status, _, body) = h.call(Method::DELETE, &base, Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let deletes_at = OffsetDateTime::parse(body["deletesAt"].as_str().unwrap(), &Rfc3339).unwrap();
    let grace = deletes_at - before;
    assert!(
        grace > time::Duration::days(7) - time::Duration::minutes(1)
            && grace <= time::Duration::days(7) + time::Duration::minutes(1),
        "{grace}"
    );

    // Meanwhile members still see it and can leave, but nothing changes,
    // nobody joins, and discovery hides it.
    let (status, _, shown) = h.call(Method::GET, &base, Some(&member), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shown["deletesAt"], body["deletesAt"]);
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("{base}/channels"),
            Some(&owner),
            Some(json!({ "type": "text", "name": "last-words" })),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "community_deleting");
    let (status, _, body) = h.call(Method::DELETE, &base, Some(&owner), None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "community_deleting");
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&outsider),
            Some(json!({ "code": late_code })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!listed(outsider.clone()).await);
    let (status, _, _) = h
        .call(
            Method::GET,
            &format!("/api/v1/communities/discover/{id}"),
            Some(&outsider),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("{base}/apply"),
            Some(&outsider),
            Some(json!({ "answers": [] })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // The owner can restore it; nobody else can.
    let restore = format!("{base}/restore");
    let (status, _, body) = h.call(Method::POST, &restore, Some(&member), None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, body) = h.call(Method::POST, &restore, Some(&outsider), None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, _, body) = h.call(Method::POST, &restore, Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["deletesAt"], Value::Null);
    let (status, _, body) = h.call(Method::POST, &restore, Some(&owner), None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    assert!(listed(outsider.clone()).await);
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&outsider),
            Some(json!({ "code": late_code })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, audit) = h
        .call(Method::GET, &format!("{base}/audit"), Some(&owner), None)
        .await;
    let actions: Vec<_> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["action"].as_str().unwrap().to_owned())
        .collect();
    assert!(
        actions.contains(&"community.delete".to_owned()),
        "{actions:?}"
    );
    assert!(
        actions.contains(&"community.undelete".to_owned()),
        "{actions:?}"
    );

    // The purge removes only communities whose grace has ended.
    let (status, _, _) = h.call(Method::DELETE, &base, Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK);
    let spared = community(&h, &owner, "Spared Unit").await;
    assert_eq!(
        muster_server::communities::purge_deleted(&h.pool)
            .await
            .unwrap(),
        0
    );
    sqlx::query(
        "UPDATE communities SET deleting_at = deleting_at - interval '7 days 1 second'
         WHERE id = $1",
    )
    .bind(Uuid::parse_str(&id).unwrap())
    .execute(&h.pool)
    .await
    .unwrap();
    // Once the grace has ended the owner can no longer restore it, even
    // before the purge runs.
    let (status, _, body) = h.call(Method::POST, &restore, Some(&owner), None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    assert_eq!(
        muster_server::communities::purge_deleted(&h.pool)
            .await
            .unwrap(),
        1
    );
    let (status, _, _) = h.call(Method::GET, &base, Some(&owner), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = h
        .call(
            Method::GET,
            &format!("/api/v1/communities/{spared}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    sqlx::query("UPDATE instance_settings SET public_listing = false")
        .execute(&h.pool)
        .await
        .unwrap();
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn role_and_channel_cloning() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 84]).await;
    let (_, owner) = h.account("clone_owner", false).await;
    let (officer_id, officer) = h.account("clone_officer", false).await;
    let owner = h.login(&owner).await;
    let officer = h.login(&officer).await;
    let id = community(&h, &owner, "Clone Unit").await;
    let base = format!("/api/v1/communities/{id}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&officer),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let (status, squad) = call(
        Method::POST,
        format!("{base}/roles"),
        &owner,
        Some(json!({ "name": "Squad", "color": "#3a7bd5", "permissions": ["messages.manage"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{squad}");
    let squad = squad["id"].as_str().unwrap().to_owned();
    let (status, ops) = call(
        Method::POST,
        format!("{base}/channels"),
        &owner,
        Some(json!({ "type": "calendar", "name": "ops", "topic": "Weekly ops", "position": 3 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ops}");
    let ops = ops["id"].as_str().unwrap().to_owned();
    let everyone = role_id(&roles(&h, &owner, &id).await, "everyone");
    for (role, body) in [
        (
            &everyone,
            json!({ "roleId": everyone, "deny": ["channels.view"] }),
        ),
        (
            &squad,
            json!({ "roleId": squad, "allow": ["channels.view"] }),
        ),
    ] {
        let (status, body) = call(
            Method::PUT,
            format!("{base}/channels/{ops}/overrides"),
            &owner,
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{role}: {body}");
    }
    let (status, body) = call(
        Method::PUT,
        format!("{base}/channels/{ops}/overrides"),
        &owner,
        Some(json!({ "userId": officer_id, "allow": ["messages.send"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let overrides_of = |channel: String| {
        let fetch = call(
            Method::GET,
            format!("{base}/channels/{channel}/overrides"),
            &owner,
            None,
        );
        async move {
            let (status, body) = fetch.await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let mut items: Vec<Value> = body["items"].as_array().unwrap().clone();
            items.sort_by_key(|o| o.to_string());
            items
        }
    };

    // A role copy keeps colour, permissions and overrides, under a new name.
    let (status, copy) = call(
        Method::POST,
        format!("{base}/roles/{squad}/clone"),
        &owner,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{copy}");
    assert_eq!(copy["name"], "Squad copy");
    assert_eq!(copy["color"], "#3a7bd5");
    assert_eq!(copy["permissions"], json!(["messages.manage"]));
    assert_eq!(copy["position"], 1);
    assert_eq!(copy["memberCount"], 0);
    assert_ne!(copy["id"], squad.as_str());
    let copy_id = copy["id"].as_str().unwrap().to_owned();
    let overrides = overrides_of(ops.clone()).await;
    assert!(
        overrides
            .iter()
            .any(|o| o["roleId"] == copy_id.as_str() && o["allow"] == json!(["channels.view"])),
        "{overrides:?}"
    );
    let (status, named) = call(
        Method::POST,
        format!("{base}/roles/{squad}/clone"),
        &owner,
        Some(json!({ "name": "  Fireteam  " })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{named}");
    assert_eq!(named["name"], "Fireteam");
    let long = "X".repeat(40);
    let (status, long_role) = call(
        Method::POST,
        format!("{base}/roles"),
        &owner,
        Some(json!({ "name": long })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, cut) = call(
        Method::POST,
        format!("{base}/roles/{}/clone", long_role["id"].as_str().unwrap()),
        &owner,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{cut}");
    assert_eq!(cut["name"], format!("{} copy", "X".repeat(35)));
    for (body, field) in [
        (json!({ "name": "" }), "name"),
        (json!({ "name": "y".repeat(41) }), "name"),
    ] {
        let (status, body) = call(
            Method::POST,
            format!("{base}/roles/{squad}/clone"),
            &owner,
            Some(body),
        )
        .await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
        assert!(body["fields"][field].is_string(), "{body}");
    }
    let (status, body) = call(
        Method::POST,
        format!("{base}/roles/{}/clone", Uuid::now_v7()),
        &owner,
        Some(json!({})),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Cloning needs what creating needs, and channels.manage for overrides.
    let (status, manager) = call(
        Method::POST,
        format!("{base}/roles"),
        &owner,
        Some(json!({ "name": "Manager", "permissions": ["roles.manage", "messages.manage"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let manager = manager["id"].as_str().unwrap().to_owned();
    let (status, _) = call(
        Method::PUT,
        format!("{base}/members/{officer_id}/roles/{manager}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(
        Method::POST,
        format!("{base}/roles/{squad}/clone"),
        &officer,
        Some(json!({})),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, plain) = call(
        Method::POST,
        format!("{base}/roles"),
        &owner,
        Some(json!({ "name": "Plain", "permissions": ["messages.manage"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = call(
        Method::POST,
        format!("{base}/roles/{}/clone", plain["id"].as_str().unwrap()),
        &officer,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, admin) = call(
        Method::POST,
        format!("{base}/roles"),
        &owner,
        Some(json!({ "name": "Boss", "permissions": ["members.ban"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = call(
        Method::POST,
        format!("{base}/roles/{}/clone", admin["id"].as_str().unwrap()),
        &officer,
        Some(json!({})),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    // A channel copy keeps its settings and overrides, not its content.
    // Hidden channels do not exist for the caller; visible ones need
    // channels.manage.
    let (status, body) = call(
        Method::POST,
        format!("{base}/channels/{ops}/clone"),
        &officer,
        Some(json!({})),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, lobby) = call(
        Method::POST,
        format!("{base}/channels"),
        &owner,
        Some(json!({ "type": "text", "name": "lobby" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = call(
        Method::POST,
        format!("{base}/channels/{}/clone", lobby["id"].as_str().unwrap()),
        &officer,
        Some(json!({})),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::PUT,
        format!("{base}/channels/{ops}"),
        &owner,
        Some(json!({ "name": "ops", "topic": "Weekly ops", "position": 3, "archived": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, ops_copy) = call(
        Method::POST,
        format!("{base}/channels/{ops}/clone"),
        &owner,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ops_copy}");
    assert_eq!(ops_copy["name"], "ops copy");
    assert_eq!(ops_copy["type"], "calendar");
    assert_eq!(ops_copy["topic"], "Weekly ops");
    assert_eq!(ops_copy["position"], 3);
    assert_eq!(ops_copy["archived"], false);
    let copy_channel = ops_copy["id"].as_str().unwrap().to_owned();
    let original = overrides_of(ops.clone()).await;
    let copied = overrides_of(copy_channel.clone()).await;
    assert_eq!(original, copied);
    assert_eq!(copied.len(), 5, "{copied:?}");
    let (status, named) = call(
        Method::POST,
        format!("{base}/channels/{ops}/clone"),
        &owner,
        Some(json!({ "name": "ops-b" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{named}");
    assert_eq!(named["name"], "ops-b");
    let (status, body) = call(
        Method::POST,
        format!("{base}/channels/{ops}/clone"),
        &owner,
        Some(json!({ "name": "a\nb" })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = call(
        Method::POST,
        format!("{base}/channels/{ops}/clone"),
        &owner,
        Some(json!({ "topic": "x" })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");

    // A copy never carries an override the copier could not set there
    // themselves, and channel managers of just those channels may copy.
    let lobby = lobby["id"].as_str().unwrap().to_owned();
    let new_role = |name: &'static str, permissions: Value| {
        let fetch = call(
            Method::POST,
            format!("{base}/roles"),
            &owner,
            Some(json!({ "name": name, "permissions": permissions })),
        );
        async move {
            let (status, body) = fetch.await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let set_override = |channel: &str, body: Value| {
        call(
            Method::PUT,
            format!("{base}/channels/{channel}/overrides"),
            &owner,
            Some(body),
        )
    };
    let pinner = new_role("Pinner", json!([])).await;
    let reader = new_role("Reader", json!([])).await;
    let deputy = new_role("Deputy", json!(["roles.manage", "channels.manage"])).await;
    let (status, _) = set_override(
        &lobby,
        json!({ "roleId": pinner, "allow": ["documents.edit"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = set_override(
        &lobby,
        json!({ "roleId": reader, "allow": ["messages.send"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let assign = |role: &str, method: Method| {
        call(
            method,
            format!("{base}/members/{officer_id}/roles/{role}"),
            &owner,
            None,
        )
    };
    let (status, _) = assign(&manager, Method::DELETE).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = assign(&deputy, Method::PUT).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let clone_role = |role: &str| {
        call(
            Method::POST,
            format!("{base}/roles/{role}/clone"),
            &officer,
            Some(json!({})),
        )
    };
    let (status, body) = clone_role(&pinner).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = clone_role(&reader).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    // channels.manage on the lobby alone is enough to copy the lobby's
    // overrides.
    let scoped = new_role("Scoped", json!(["roles.manage"])).await;
    let (status, _) = assign(&deputy, Method::DELETE).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = assign(&scoped, Method::PUT).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = set_override(
        &lobby,
        json!({ "userId": officer_id, "allow": ["channels.manage"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = clone_role(&reader).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = clone_role(&squad).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    // Copying the lobby would copy the Pinner's documents.edit.
    let (status, body) = call(
        Method::POST,
        format!("{base}/channels/{lobby}/clone"),
        &officer,
        Some(json!({})),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = set_override(&lobby, json!({ "roleId": pinner })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // Nor may it copy an override for a role above the copier's.
    let (status, body) = call(
        Method::POST,
        format!("{base}/channels/{lobby}/clone"),
        &officer,
        Some(json!({})),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    // A channel whose overrides are all the copier's to set copies fine.
    let (status, quiet) = call(
        Method::POST,
        format!("{base}/channels"),
        &owner,
        Some(json!({ "type": "text", "name": "quiet" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let quiet = quiet["id"].as_str().unwrap().to_owned();
    let (status, _) = set_override(
        &quiet,
        json!({ "userId": officer_id, "allow": ["channels.manage"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(
        Method::POST,
        format!("{base}/channels/{quiet}/clone"),
        &officer,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // Audited.
    let (_, audit) = call(Method::GET, format!("{base}/audit"), &owner, None).await;
    let actions: Vec<&str> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["action"].as_str().unwrap())
        .collect();
    assert!(
        actions.contains(&"role.clone") && actions.contains(&"channel.clone"),
        "{actions:?}"
    );

    h.cleanup().await;
}

/// A Discord server template like the ones Discord serves: @everyone is
/// role 0, roles lowest first, categories as type-4 channels.
fn discord_template() -> Value {
    json!({
        "code": "AbC123",
        "name": "Milsim",
        "serialized_source_guild": {
            "name": "Milsim",
            "roles": [
                { "id": 0, "name": "@everyone", "color": 0, "permissions": "1024" },
                { "id": 1, "name": "Recruit", "color": 0, "permissions": "3072" },
                { "id": 2, "name": "Officer", "color": 3_447_003, "permissions": 2_048 },
                { "id": 3, "name": "Command\u{7}Staff", "color": 15_158_332, "permissions": "8" }
            ],
            "channels": [
                { "id": 10, "type": 4, "name": "Operations", "position": 0, "parent_id": null,
                  "permission_overwrites": [
                      { "id": 1, "type": 0, "allow": "0", "deny": "1024" },
                      { "id": 2, "type": 0, "allow": "64", "deny": "0" },
                      { "id": 2, "type": 1, "allow": "1024", "deny": "0" }
                  ] },
                { "id": 11, "type": 0, "name": "briefing", "topic": "Orders\nfor tonight",
                  "position": 1, "parent_id": 10,
                  "permission_overwrites": [
                      { "id": 0, "type": 0, "allow": "0", "deny": "2048" },
                      { "id": 2, "type": 0, "allow": "2048", "deny": "0" },
                      { "id": 1, "type": 1, "allow": "2048", "deny": "0" }
                  ] },
                { "id": 12, "type": 2, "name": "Command Net", "position": 2, "parent_id": 10,
                  "permission_overwrites": [
                      { "id": 0, "type": 0, "allow": "0", "deny": "1024" },
                      { "id": 3, "type": 0, "allow": "1024", "deny": "0" },
                      { "id": 1, "type": 0, "allow": "2080", "deny": "2048" }
                  ] },
                { "id": 13, "type": 15, "name": "after-action", "position": 3, "parent_id": null },
                { "id": 14, "type": 14, "name": "directory", "position": 4, "parent_id": null }
            ]
        }
    })
}

/// A stand-in for Discord's template API: `AbC123` exists, anything else is
/// unknown, `Broken` answers with an error.
async fn fake_discord() -> (reqwest::Url, Arc<AtomicUsize>) {
    static FETCHES: std::sync::OnceLock<Arc<AtomicUsize>> = std::sync::OnceLock::new();
    let fetches = FETCHES.get_or_init(Arc::default).clone();
    async fn template(request: axum::extract::Request) -> axum::response::Response {
        FETCHES.get().unwrap().fetch_add(1, Ordering::SeqCst);
        use axum::response::IntoResponse;
        let code = request
            .uri()
            .path()
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        match code.as_str() {
            "AbC123" => axum::Json(discord_template()).into_response(),
            "Broken" => StatusCode::BAD_GATEWAY.into_response(),
            "Garbage" => "not json".into_response(),
            "Huge" => {
                let mut huge = discord_template();
                huge["description"] = json!("x".repeat(1 << 20));
                axum::Json(huge).into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }
    let app = Router::new().route("/templates/{code}", axum::routing::get(template));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        reqwest::Url::parse(&format!("http://{address}/templates/")).unwrap(),
        fetches,
    )
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn discord_template_import() {
    let _serial = serial().await;
    let (endpoint, fetches) = fake_discord().await;
    let private_endpoint = endpoint.clone();
    let mut h = Harness::build_with([127, 0, 1, 85], "", None, |state| {
        state
            .with_discord_templates(Some(endpoint))
            .with_local_outbound()
            .unwrap()
    })
    .await;
    let (_, owner) = h.account("dt_owner", false).await;
    let (member_id, member) = h.account("dt_member", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let id = community(&h, &owner, "Import Unit").await;
    // The template brings its own roles, some named like the presets.
    clear_presets(&h, &owner, &id).await;
    let base = format!("/api/v1/communities/{id}");
    let import = format!("{base}/import/discord");
    let call = |token: &str, body: Value| {
        let (h, token, import) = (&h, token.to_owned(), import.clone());
        async move {
            let (status, _, body) = h
                .call(Method::POST, &import, Some(&token), Some(body))
                .await;
            (status, body)
        }
    };
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Bad input.
    for (body, field) in [
        (json!({}), "url"),
        (
            json!({ "url": "https://discord.new/AbC123", "template": {} }),
            "url",
        ),
        (
            json!({ "url": "https://evil.example/template/AbC123" }),
            "url",
        ),
        (json!({ "url": "https://discord.new/Missing" }), "url"),
        (json!({ "url": "https://discord.new/Garbage" }), "url"),
        (json!({ "url": "https://discord.new/Huge" }), "url"),
        (json!({ "template": { "name": "no guild" } }), "template"),
    ] {
        let (status, body) = call(&owner, body).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
        assert!(body["fields"][field].is_string(), "{field}: {body}");
    }
    let (status, body) = call(&owner, json!({ "url": "https://discord.new/Broken" })).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    // Members without roles.manage and channels.manage cannot import, and
    // do not make the server fetch anything.
    let fetched = fetches.load(Ordering::SeqCst);
    let (status, body) = call(&member, json!({ "url": "https://discord.new/AbC123" })).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    assert_eq!(fetches.load(Ordering::SeqCst), fetched);
    let (status, body) = call(&member, json!({ "template": discord_template() })).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, roles_only) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner),
            Some(json!({ "name": "Clerk", "permissions": ["roles.manage", "channels.manage", "messages.send", "channels.view"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{roles_only}");
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!(
                "{base}/members/{member_id}/roles/{}",
                roles_only["id"].as_str().unwrap()
            ),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // The template carries administrator, which the clerk does not hold.
    let (status, body) = call(&member, json!({ "template": discord_template() })).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    // roles.manage alone is not enough, even for a template without
    // permissions.
    let plain = json!({ "serialized_source_guild": {
        "roles": [{ "id": 5, "name": "Guest", "permissions": "0" }],
        "channels": [{ "id": 6, "type": 0, "name": "hello" }]
    } });
    let (status, _, renamed) = h
        .call(
            Method::PUT,
            &format!("{base}/roles/{}", roles_only["id"].as_str().unwrap()),
            Some(&owner),
            Some(json!({ "name": "Clerk", "permissions": ["roles.manage", "messages.send", "channels.view"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    let (status, body) = call(&member, json!({ "template": plain.clone() })).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    // With channels.manage back, an overwrite holding permissions no override
    // can (Manage Server) does not stop the import; they are dropped.
    let (status, _, renamed) = h
        .call(
            Method::PUT,
            &format!("{base}/roles/{}", roles_only["id"].as_str().unwrap()),
            Some(&owner),
            Some(json!({ "name": "Clerk", "permissions": ["roles.manage", "channels.manage", "messages.send", "channels.view"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    // Category overwrites count too: the clerk cannot grant messages.manage.
    let mut managing = plain.clone();
    managing["serialized_source_guild"]["channels"] = json!([{
        "id": 7, "type": 4, "name": "Staff",
        "permission_overwrites": [{ "id": 5, "type": 0, "allow": "8192", "deny": "0" }]
    }]);
    let (status, body) = call(&member, json!({ "template": managing })).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let mut odd = plain.clone();
    odd["serialized_source_guild"]["channels"][0]["permission_overwrites"] =
        json!([{ "id": 5, "type": 0, "allow": "2080", "deny": "0" }]);
    let (status, body) = call(&member, json!({ "template": odd })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "categories": 0, "channels": 1, "roles": 1 }));
    async fn role_count(h: &Harness, owner: &str, id: &str) -> usize {
        roles(h, owner, id).await.len()
    }
    let before = role_count(&h, &owner, &id).await;

    // A fetched template is converted.
    let (status, body) = call(&owner, json!({ "url": "https://discord.new/AbC123" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "categories": 1, "channels": 3, "roles": 3 }));
    assert_eq!(role_count(&h, &owner, &id).await, before + 3);
    let (_, _, listed) = h
        .call(Method::GET, &format!("{base}/roles"), Some(&owner), None)
        .await;
    let items = listed["items"].as_array().unwrap();
    let by_name = |name: &str| {
        items
            .iter()
            .find(|r| r["name"] == name)
            .unwrap_or_else(|| panic!("{name} in {listed}"))
            .clone()
    };
    let command = by_name("CommandStaff");
    let officer = by_name("Officer");
    let recruit = by_name("Recruit");
    let (_, _, catalog) = h
        .call(Method::GET, "/api/v1/permissions", Some(&owner), None)
        .await;
    assert_eq!(
        command["permissions"].as_array().unwrap().len(),
        catalog.as_array().unwrap().len(),
        "Administrator becomes every permission"
    );
    assert_eq!(command["color"], "#e74c3c");
    assert_eq!(officer["permissions"], json!(["messages.send"]));
    assert_eq!(officer["color"], "#3498db");
    assert_eq!(
        recruit["permissions"],
        json!(["channels.view", "messages.send"])
    );
    assert_eq!(recruit["color"], Value::Null);
    let rank = |role: &Value| role["position"].as_i64().unwrap();
    assert!(rank(&command) > rank(&officer) && rank(&officer) > rank(&recruit));
    assert_eq!(rank(&recruit), 1);
    let (_, _, categories) = h
        .call(
            Method::GET,
            &format!("{base}/categories"),
            Some(&owner),
            None,
        )
        .await;
    let operations = categories["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "Operations")
        .unwrap()["id"]
        .clone();
    let (_, _, channels) = h
        .call(Method::GET, &format!("{base}/channels"), Some(&owner), None)
        .await;
    let channel = |name: &str| {
        channels["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("{name} in {channels}"))
            .clone()
    };
    let briefing = channel("briefing");
    assert_eq!(briefing["type"], "text");
    assert_eq!(briefing["topic"], "Orders\nfor tonight");
    assert_eq!(briefing["categoryId"], operations);
    assert_eq!(channel("Command Net")["type"], "voice");
    assert_eq!(channel("after-action")["type"], "forum");
    assert_eq!(channel("after-action")["categoryId"], Value::Null);
    assert!(
        !channels["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "directory")
    );
    // Role overwrites become overrides; member overwrites and permissions
    // that are not channel-scoped are dropped.
    let overrides_of = |channel: &Value| {
        let path = format!(
            "{base}/channels/{}/overrides",
            channel["id"].as_str().unwrap()
        );
        let (h, owner) = (&h, owner.clone());
        async move {
            let (_, _, body) = h.call(Method::GET, &path, Some(&owner), None).await;
            let mut items = body["items"].as_array().unwrap().clone();
            items.sort_by_key(|o| o["roleId"].to_string());
            items
        }
    };
    let everyone = role_id(&roles(&h, &owner, &id).await, "everyone");
    let mut expected = vec![
        json!({ "roleId": everyone, "userId": null, "allow": [], "deny": ["messages.send"] }),
        json!({ "roleId": officer["id"], "userId": null, "allow": ["messages.send"], "deny": [] }),
    ];
    expected.sort_by_key(|o| o["roleId"].to_string());
    assert_eq!(overrides_of(&briefing).await, expected);
    let mut expected = vec![
        json!({ "roleId": everyone, "userId": null, "allow": [], "deny": ["channels.view"] }),
        json!({ "roleId": command["id"], "userId": null, "allow": ["channels.view"], "deny": [] }),
        // Deny wins; Manage Server is not a channel permission.
        json!({ "roleId": recruit["id"], "userId": null, "allow": [], "deny": ["messages.send"] }),
    ];
    expected.sort_by_key(|o| o["roleId"].to_string());
    assert_eq!(overrides_of(&channel("Command Net")).await, expected);
    // A category's role overwrites become category overrides.
    let (_, _, body) = h
        .call(
            Method::GET,
            &format!(
                "{base}/categories/{}/overrides",
                operations.as_str().unwrap()
            ),
            Some(&owner),
            None,
        )
        .await;
    let mut listed = body["items"].as_array().unwrap().clone();
    listed.sort_by_key(|o| o["roleId"].to_string());
    let mut expected = vec![
        json!({ "roleId": recruit["id"], "userId": null, "allow": [], "deny": ["channels.view"] }),
        json!({ "roleId": officer["id"], "userId": null, "allow": ["messages.react"], "deny": [] }),
    ];
    expected.sort_by_key(|o| o["roleId"].to_string());
    assert_eq!(listed, expected);
    // The default role keeps its own permissions.
    let (_, _, listed) = h
        .call(Method::GET, &format!("{base}/roles"), Some(&owner), None)
        .await;
    let default_role = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["isDefault"] == true)
        .unwrap()
        .clone();
    assert_eq!(
        default_role["permissions"],
        json!([
            "channels.view",
            "messages.send",
            "messages.react",
            "voice.connect",
            "voice.speak",
            "voice.video",
            "voice.share",
            "net.monitor",
            "net.transmit"
        ])
    );

    // A pasted template works the same way; large ones are accepted.
    let mut big = discord_template();
    big["description"] = json!("x".repeat(20_000));
    let (status, body) = call(&owner, json!({ "template": big })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["roles"], 3);
    let (_, _, audit) = h
        .call(Method::GET, &format!("{base}/audit"), Some(&owner), None)
        .await;
    let imports = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["action"] == "community.import")
        .count();
    assert_eq!(imports, 3);

    // Two overwrites for one role in one channel merge into one override;
    // a permission both allowed and denied stays denied.
    let mut twice = discord_template();
    twice["serialized_source_guild"]["roles"] =
        json!([{ "id": 1, "name": "Twice", "color": 0, "permissions": "0" }]);
    twice["serialized_source_guild"]["channels"] = json!([{
        "id": 20, "type": 0, "name": "twice", "position": 0, "parent_id": null,
        "permission_overwrites": [
            { "id": 1, "type": 0, "allow": "1024", "deny": "0" },
            { "id": 1, "type": 0, "allow": "2048", "deny": "1024" }
        ]
    }]);
    let (status, body) = call(&owner, json!({ "template": twice })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, _, channels) = h
        .call(Method::GET, &format!("{base}/channels"), Some(&owner), None)
        .await;
    let twice = channels["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "twice")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_, _, listed) = h
        .call(
            Method::GET,
            &format!("{base}/channels/{twice}/overrides"),
            Some(&owner),
            None,
        )
        .await;
    let listed = listed["items"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["allow"], json!(["messages.send"]));
    assert_eq!(listed[0]["deny"], json!(["channels.view"]));

    // Past a limit, nothing is created.
    let before = role_count(&h, &owner, &id).await;
    for (list, entry) in [
        ("roles", json!({ "name": "R", "permissions": "0" })),
        ("channels", json!({ "type": 4, "name": "C" })),
        ("channels", json!({ "type": 0, "name": "c" })),
    ] {
        let mut huge = discord_template();
        let many: Vec<Value> = (0..510)
            .map(|n| {
                let mut item = entry.clone();
                item["id"] = json!(n + 100);
                item
            })
            .collect();
        huge["serialized_source_guild"][list] = json!(many);
        let (status, body) = call(&owner, json!({ "template": huge })).await;
        assert_error(status, &body, StatusCode::CONFLICT, "conflict");
        assert_eq!(role_count(&h, &owner, &id).await, before);
    }
    h.cleanup().await;

    // With fetching turned off, links are refused and pasting still works.
    let mut h = Harness::build_with([127, 0, 1, 86], "", None, |state| {
        state.with_discord_templates(None)
    })
    .await;
    let (_, owner) = h.account("dt_offline", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Offline Unit").await;
    let import = format!("/api/v1/communities/{id}/import/discord");
    let (status, _, body) = h
        .call(
            Method::POST,
            &import,
            Some(&owner),
            Some(json!({ "url": "https://discord.new/AbC123" })),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, _, body) = h
        .call(
            Method::POST,
            &import,
            Some(&owner),
            Some(json!({ "template": discord_template() })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    h.cleanup().await;

    // Fetches go through the shared outbound client: an endpoint on a private
    // address is not contacted unless local addresses are allowed.
    let mut h = Harness::build_with([127, 0, 1, 89], "", None, |state| {
        state.with_discord_templates(Some(private_endpoint))
    })
    .await;
    let (_, owner) = h.account("dt_private", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Private Unit").await;
    let fetched = fetches.load(Ordering::SeqCst);
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/communities/{id}/import/discord"),
            Some(&owner),
            Some(json!({ "url": "https://discord.new/AbC123" })),
        )
        .await;
    assert_error(
        status,
        &body,
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
    );
    assert_eq!(fetches.load(Ordering::SeqCst), fetched);
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn category_overrides() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 88]).await;
    let (_, owner) = h.account("cat_owner", false).await;
    let (member_id, member) = h.account("cat_member", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let id = community(&h, &owner, "Category Unit").await;
    clear_presets(&h, &owner, &id).await;
    let base = format!("/api/v1/communities/{id}");
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let (_, invite) = call(
        Method::POST,
        format!("{base}/invites"),
        &owner,
        Some(json!({ "maxUses": 1 })),
    )
    .await;
    let (status, _) = call(
        Method::POST,
        "/api/v1/communities/join".into(),
        &member,
        Some(json!({ "code": invite["code"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, command) = call(
        Method::POST,
        format!("{base}/categories"),
        &owner,
        Some(json!({ "name": "Command" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{command}");
    let command = command["id"].as_str().unwrap().to_owned();
    let channel = |name: &'static str, category: Option<&str>| {
        let body = json!({ "type": "text", "name": name, "categoryId": category });
        let fetch = call(Method::POST, format!("{base}/channels"), &owner, Some(body));
        async move {
            let (status, body) = fetch.await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let orders = channel("orders", Some(&command)).await;
    let briefing = channel("briefing", Some(&command)).await;
    let lobby = channel("lobby", None).await;
    let (status, duties) = call(
        Method::POST,
        format!("{base}/channels"),
        &owner,
        Some(json!({ "type": "list", "name": "duties", "categoryId": command })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{duties}");
    let (status, task) = call(
        Method::POST,
        format!("/api/v1/channels/{}/tasks", duties["id"].as_str().unwrap()),
        &owner,
        Some(json!({ "title": "Guard duty", "assigneeId": member_id })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
    let my_tasks = |h: &Harness| {
        let fetch = call(Method::GET, "/api/v1/tasks".into(), &member, None);
        let _ = h;
        async move {
            let (_, body) = fetch.await;
            body["items"].as_array().unwrap().len()
        }
    };
    assert_eq!(my_tasks(&h).await, 1);
    let visible = |token: &str| {
        let fetch = call(Method::GET, format!("{base}/channels"), token, None);
        async move {
            let (_, body) = fetch.await;
            let mut names: Vec<String> = body["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["name"].as_str().unwrap().to_owned())
                .collect();
            names.sort();
            names
        }
    };
    assert_eq!(
        visible(&member).await,
        ["briefing", "duties", "lobby", "orders"]
    );
    let overrides = format!("{base}/categories/{command}/overrides");
    let username: String = sqlx::query_scalar("SELECT username FROM users WHERE id = $1")
        .bind(member_id)
        .fetch_one(&h.pool)
        .await
        .unwrap();
    let everyone = role_id(&roles(&h, &owner, &id).await, "everyone");

    // Only channel managers set them, and only with channel permissions.
    let (status, body) = call(
        Method::PUT,
        overrides.clone(),
        &member,
        Some(json!({ "roleId": everyone, "deny": ["channels.view"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::PUT,
        overrides.clone(),
        &owner,
        Some(json!({ "roleId": everyone, "deny": ["community.manage"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = call(
        Method::GET,
        format!("{base}/categories/{}/overrides", Uuid::now_v7()),
        &owner,
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Hidden in the category: its channels disappear for the member, others stay.
    let (status, _) = call(
        Method::PUT,
        overrides.clone(),
        &owner,
        Some(json!({ "roleId": everyone, "deny": ["channels.view"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, listed) = call(Method::GET, overrides.clone(), &owner, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        listed["items"],
        json!([{ "roleId": everyone, "userId": null, "allow": [], "deny": ["channels.view"] }])
    );
    assert_eq!(visible(&member).await, ["lobby"]);
    // Lists across channels leave out the category's channels too.
    assert_eq!(my_tasks(&h).await, 0);
    let (status, body) = call(
        Method::GET,
        format!("{base}/channels/{orders}"),
        &member,
        None,
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    // Mentions there reach only members who can see it.
    let (status, _) = call(
        Method::POST,
        format!("/api/v1/channels/{orders}/messages"),
        &owner,
        Some(json!({ "body": format!("@{username} hold") })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let mentions = |h: &Harness| {
        let pool = h.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM notifications WHERE user_id = $1 AND kind = 'mention'",
            )
            .bind(member_id)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(mentions(&h).await, 0);

    // A channel override re-allows one channel; a role override in the
    // category re-allows its channels for that role.
    let (status, _) = call(
        Method::PUT,
        format!("{base}/channels/{briefing}/overrides"),
        &owner,
        Some(json!({ "roleId": everyone, "allow": ["channels.view"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(visible(&member).await, ["briefing", "lobby"]);
    assert_eq!(my_tasks(&h).await, 0);
    let (status, staff) = call(
        Method::POST,
        format!("{base}/roles"),
        &owner,
        Some(json!({ "name": "Staff" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let staff = staff["id"].as_str().unwrap().to_owned();
    let (status, _) = call(
        Method::PUT,
        overrides.clone(),
        &owner,
        Some(json!({ "roleId": staff, "allow": ["channels.view"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(
        Method::PUT,
        format!("{base}/members/{member_id}/roles/{staff}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        visible(&member).await,
        ["briefing", "duties", "lobby", "orders"]
    );
    assert_eq!(my_tasks(&h).await, 1);
    let (status, _) = call(
        Method::POST,
        format!("/api/v1/channels/{orders}/messages"),
        &owner,
        Some(json!({ "body": format!("@{username} now") })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(mentions(&h).await, 1);
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/members/{member_id}/roles/{staff}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Copying a role with a category override needs channels.manage in
    // that category.
    let (status, deputy) = call(
        Method::POST,
        format!("{base}/roles"),
        &owner,
        Some(json!({ "name": "Deputy", "permissions": ["roles.manage"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let deputy = deputy["id"].as_str().unwrap().to_owned();
    let (status, _) = call(
        Method::PUT,
        format!("{base}/members/{member_id}/roles/{deputy}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(
        Method::POST,
        format!("{base}/roles/{staff}/clone"),
        &member,
        Some(json!({})),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/members/{member_id}/roles/{deputy}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Copying a role copies its category overrides.
    let (status, copy) = call(
        Method::POST,
        format!("{base}/roles/{staff}/clone"),
        &owner,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{copy}");
    let (_, listed) = call(Method::GET, overrides.clone(), &owner, None).await;
    assert!(
        listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["roleId"] == copy["id"] && o["allow"] == json!(["channels.view"])),
        "{listed}"
    );

    // Moving a channel out of the category takes it out of reach of the
    // category's overrides.
    let (status, body) = call(
        Method::PUT,
        format!("{base}/channels/{orders}"),
        &owner,
        Some(json!({ "name": "orders", "categoryId": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(visible(&member).await, ["briefing", "lobby", "orders"]);

    // Deleting the category drops its overrides.
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/categories/{command}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let left: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM permission_overrides
         WHERE community_id = $1 AND category_id IS NOT NULL",
    )
    .bind(Uuid::parse_str(&id).unwrap())
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert_eq!(left, 0);
    let _ = lobby;
    h.cleanup().await;
}

/// A category a channel manager cannot see does not exist for them. One
/// whose overrides they could not set or clear they cannot delete, or move
/// channels into or out of, though they may add new channels to it. Deleting
/// a group needs seeing and managing each of its categories and channels.
#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn category_overrides_bind_channel_managers() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 201]).await;
    let (_, owner) = h.account("catg_owner", false).await;
    let (_, admin) = h.account("catg_admin", true).await;
    let admin = h.login(&admin).await;
    let (mod_id, moderator) = h.account("catg_mod", false).await;
    let owner = h.login(&owner).await;
    let moderator = h.login(&moderator).await;
    let id = community(&h, &owner, "Category Guard").await;
    clear_presets(&h, &owner, &id).await;
    let base = format!("/api/v1/communities/{id}");
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let (_, invite) = call(
        Method::POST,
        format!("{base}/invites"),
        &owner,
        Some(json!({ "maxUses": 1 })),
    )
    .await;
    let (status, _) = call(
        Method::POST,
        "/api/v1/communities/join".into(),
        &moderator,
        Some(json!({ "code": invite["code"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, mods) = call(
        Method::POST,
        format!("{base}/roles"),
        &owner,
        Some(json!({ "name": "Mods", "permissions": ["channels.manage", "messages.manage"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{mods}");
    let mods = mods["id"].as_str().unwrap().to_owned();
    let (status, _) = call(
        Method::PUT,
        format!("{base}/members/{mod_id}/roles/{mods}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let everyone = role_id(&roles(&h, &owner, &id).await, "everyone");
    let (status, staff) = call(
        Method::POST,
        format!("{base}/categories"),
        &owner,
        Some(json!({ "name": "Staff" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{staff}");
    let staff = staff["id"].as_str().unwrap().to_owned();
    let channel = |name: &'static str, category: Option<&str>| {
        let body = json!({ "type": "text", "name": name, "categoryId": category });
        let fetch = call(Method::POST, format!("{base}/channels"), &owner, Some(body));
        async move {
            let (status, body) = fetch.await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let desk = channel("desk", Some(&staff)).await;
    let lobby = channel("lobby", None).await;
    // Staff is hidden from everyone; its desk channel is shown again.
    let (status, _) = call(
        Method::PUT,
        format!("{base}/categories/{staff}/overrides"),
        &owner,
        Some(json!({ "roleId": everyone, "deny": ["channels.view"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(
        Method::PUT,
        format!("{base}/channels/{desk}/overrides"),
        &owner,
        Some(json!({ "roleId": everyone, "allow": ["channels.view"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let category_overrides = |category: &str| {
        let pool = h.pool.clone();
        let category = Uuid::parse_str(category).unwrap();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM permission_overrides WHERE category_id = $1",
            )
            .bind(category)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };

    // A category hidden from the moderator does not exist for them, as a
    // hidden channel does not: no renaming, deleting, or putting channels in.
    for (method, path, body) in [
        (
            Method::PUT,
            format!("{base}/categories/{staff}"),
            Some(json!({ "name": "Renamed" })),
        ),
        (Method::DELETE, format!("{base}/categories/{staff}"), None),
        (
            Method::POST,
            format!("{base}/channels"),
            Some(json!({ "type": "text", "name": "sneak", "categoryId": staff })),
        ),
        (
            Method::PUT,
            format!("{base}/channels/{lobby}"),
            Some(json!({ "name": "lobby", "categoryId": staff })),
        ),
        // Desk is shown to everyone, its category is not.
        (
            Method::POST,
            format!("{base}/channels/{desk}/clone"),
            Some(json!({})),
        ),
        (
            Method::PUT,
            format!("{base}/channels/{desk}"),
            Some(json!({ "name": "desk", "categoryId": null })),
        ),
    ] {
        let (status, body) = call(method, path.clone(), &moderator, body).await;
        assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    }
    assert_eq!(category_overrides(&staff).await, 1);
    // Nor is it listed for them.
    let listed = |token: &str| {
        let fetch = call(Method::GET, format!("{base}/categories"), token, None);
        async move {
            let (status, body) = fetch.await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["name"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        }
    };
    assert!(!listed(&moderator).await.contains(&"Staff".to_owned()));
    assert!(listed(&owner).await.contains(&"Staff".to_owned()));

    // Guarded is visible, but its override touches a permission the moderator
    // lacks, so they could not set or clear it.
    let (status, guarded) = call(
        Method::POST,
        format!("{base}/categories"),
        &owner,
        Some(json!({ "name": "Guarded" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{guarded}");
    let guarded = guarded["id"].as_str().unwrap().to_owned();
    let (status, _) = call(
        Method::PUT,
        format!("{base}/categories/{guarded}/overrides"),
        &owner,
        Some(json!({ "roleId": everyone, "deny": ["voice.moderate"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let post = channel("post", Some(&guarded)).await;
    // Deleting it would drop the override; moving an existing channel in or
    // out would apply or remove it there.
    for (method, path, body) in [
        (Method::DELETE, format!("{base}/categories/{guarded}"), None),
        (
            Method::PUT,
            format!("{base}/channels/{lobby}"),
            Some(json!({ "name": "lobby", "categoryId": guarded })),
        ),
        (
            Method::PUT,
            format!("{base}/channels/{post}"),
            Some(json!({ "name": "post", "categoryId": null })),
        ),
    ] {
        let (status, body) = call(method, path.clone(), &moderator, body).await;
        assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    }
    assert_eq!(category_overrides(&guarded).await, 1);
    // A new channel there exposes nothing: creating, copying, renaming and
    // editing in place are fine.
    let (status, body) = call(
        Method::POST,
        format!("{base}/channels"),
        &moderator,
        Some(json!({ "type": "text", "name": "fresh", "categoryId": guarded })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = call(
        Method::POST,
        format!("{base}/channels/{post}/clone"),
        &moderator,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = call(
        Method::PUT,
        format!("{base}/channels/{post}"),
        &moderator,
        Some(json!({ "name": "front-post", "categoryId": guarded })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(
        Method::PUT,
        format!("{base}/categories/{guarded}"),
        &moderator,
        Some(json!({ "name": "Still Guarded" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // A category whose overrides the moderator could set is theirs to use.
    let (status, open) = call(
        Method::POST,
        format!("{base}/categories"),
        &moderator,
        Some(json!({ "name": "Open" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{open}");
    let open = open["id"].as_str().unwrap().to_owned();
    let (status, _) = call(
        Method::PUT,
        format!("{base}/categories/{open}/overrides"),
        &moderator,
        Some(json!({ "roleId": everyone, "allow": ["messages.manage"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(
        Method::PUT,
        format!("{base}/channels/{lobby}"),
        &moderator,
        Some(json!({ "name": "lobby", "categoryId": open })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(
        Method::DELETE,
        format!("{base}/categories/{open}"),
        &moderator,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // Where a visible category takes channels.manage away, renaming it is
    // refused.
    let (status, _) = call(
        Method::PUT,
        format!("{base}/categories/{guarded}/overrides"),
        &owner,
        Some(json!({ "roleId": mods, "deny": ["channels.manage"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(
        Method::PUT,
        format!("{base}/categories/{guarded}"),
        &moderator,
        Some(json!({ "name": "Renamed" })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    // Deleting a group deletes its categories and channels: the moderator
    // must see and manage each of them.
    let group = |name: &'static str| {
        let fetch = call(
            Method::POST,
            format!("{base}/groups"),
            &owner,
            Some(json!({ "name": name })),
        );
        async move {
            let (status, body) = fetch.await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let in_group = |kind: &'static str, group: &str, mut body: Value| {
        body["groupId"] = json!(group);
        let fetch = call(Method::POST, format!("{base}/{kind}"), &owner, Some(body));
        async move {
            let (status, body) = fetch.await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let delete_group = |group: &str| {
        call(
            Method::DELETE,
            format!("{base}/groups/{group}"),
            &moderator,
            None,
        )
    };
    let hidden_group = group("Hidden Ops").await;
    let vault = in_group("categories", &hidden_group, json!({ "name": "Vault" })).await;
    in_group(
        "channels",
        &hidden_group,
        json!({ "type": "text", "name": "plans", "categoryId": vault }),
    )
    .await;
    let (status, _) = call(
        Method::PUT,
        format!("{base}/categories/{vault}/overrides"),
        &owner,
        Some(json!({ "roleId": everyone, "deny": ["channels.view"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = delete_group(&hidden_group).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let locked_group = group("Locked Ops").await;
    let locked = in_group(
        "channels",
        &locked_group,
        json!({ "type": "text", "name": "locked" }),
    )
    .await;
    let (status, _) = call(
        Method::PUT,
        format!("{base}/channels/{locked}/overrides"),
        &owner,
        Some(json!({ "roleId": mods, "deny": ["channels.manage"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = delete_group(&locked_group).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let groups_left: i64 =
        sqlx::query_scalar("SELECT count(*) FROM community_groups WHERE id = ANY($1)")
            .bind(
                [&hidden_group, &locked_group]
                    .map(|group| Uuid::parse_str(group).unwrap())
                    .to_vec(),
            )
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!(groups_left, 2);
    let open_group = group("Open Ops").await;
    in_group("categories", &open_group, json!({ "name": "Desk" })).await;
    in_group(
        "channels",
        &open_group,
        json!({ "type": "text", "name": "chatter" }),
    )
    .await;
    let (status, body) = delete_group(&open_group).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // While the community is suspended, the lock is what a member learns,
    // the same for a hidden category as for one that does not exist.
    let (status, _) = call(
        Method::POST,
        format!("/api/v1/admin/communities/{id}/suspend"),
        &admin,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    for category in [staff.clone(), Uuid::now_v7().to_string()] {
        let (status, body) = call(
            Method::PUT,
            format!("{base}/categories/{category}"),
            &moderator,
            Some(json!({ "name": "Renamed" })),
        )
        .await;
        assert_error(status, &body, StatusCode::FORBIDDEN, "community_suspended");
    }
    h.cleanup().await;
}

/// Deleting a group deletes only the categories and channels it checked: one
/// attached to the group meanwhile (here by a trigger, standing in for a
/// writer that skips the community lock) makes it refuse, deleting nothing.
#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn group_delete_refuses_places_it_did_not_check() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 205]).await;
    let (_, owner) = h.account("gdel_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Group Race").await;
    let base = format!("/api/v1/communities/{id}");
    let made = |path: String, body: Value| {
        let (h, owner) = (&h, owner.clone());
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&owner), Some(body)).await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            Uuid::parse_str(body["id"].as_str().unwrap()).unwrap()
        }
    };
    let group = made(format!("{base}/groups"), json!({ "name": "Racing" })).await;
    made(
        format!("{base}/channels"),
        json!({ "type": "text", "name": "group-race-bait", "groupId": group }),
    )
    .await;
    // When the bait is deleted, a channel nobody checked joins the group.
    for statement in [
        "DROP TRIGGER IF EXISTS muster_test_sneak ON channels",
        "CREATE OR REPLACE FUNCTION muster_test_sneak() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             INSERT INTO channels (id, community_id, group_id, type, name)
             VALUES (gen_random_uuid(), OLD.community_id, OLD.group_id, 'text', 'sneak');
             RETURN OLD;
         END $$",
        "CREATE TRIGGER muster_test_sneak BEFORE DELETE ON channels FOR EACH ROW
         WHEN (OLD.name = 'group-race-bait') EXECUTE FUNCTION muster_test_sneak()",
    ] {
        sqlx::query(statement).execute(&h.pool).await.unwrap();
    }
    let (status, _, body) = h
        .call(
            Method::DELETE,
            &format!("{base}/groups/{group}"),
            Some(&owner),
            None,
        )
        .await;
    for statement in [
        "DROP TRIGGER muster_test_sneak ON channels",
        "DROP FUNCTION muster_test_sneak()",
    ] {
        sqlx::query(statement).execute(&h.pool).await.unwrap();
    }
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let left: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM community_groups WHERE id = $1),
                (SELECT count(*) FROM channels WHERE group_id = $1)",
    )
    .bind(group)
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert_eq!(
        left,
        (1, 1),
        "the group and its bait survive, the sneak is rolled back"
    );
    // Without interference it deletes as before.
    let (status, _, body) = h
        .call(
            Method::DELETE,
            &format!("{base}/groups/{group}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // A channel moved out of the group after the check stays.
    let group = made(format!("{base}/groups"), json!({ "name": "Leaving" })).await;
    made(
        format!("{base}/categories"),
        json!({ "name": "group-race-hall", "groupId": group }),
    )
    .await;
    let leaver = made(
        format!("{base}/channels"),
        json!({ "type": "text", "name": "group-race-leaver", "groupId": group }),
    )
    .await;
    for statement in [
        "DROP TRIGGER IF EXISTS muster_test_leave ON channel_categories",
        "CREATE OR REPLACE FUNCTION muster_test_leave() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             UPDATE channels SET group_id = NULL WHERE name = 'group-race-leaver';
             RETURN OLD;
         END $$",
        "CREATE TRIGGER muster_test_leave BEFORE DELETE ON channel_categories FOR EACH ROW
         WHEN (OLD.name = 'group-race-hall') EXECUTE FUNCTION muster_test_leave()",
    ] {
        sqlx::query(statement).execute(&h.pool).await.unwrap();
    }
    let (status, _, body) = h
        .call(
            Method::DELETE,
            &format!("{base}/groups/{group}"),
            Some(&owner),
            None,
        )
        .await;
    for statement in [
        "DROP TRIGGER muster_test_leave ON channel_categories",
        "DROP FUNCTION muster_test_leave()",
    ] {
        sqlx::query(statement).execute(&h.pool).await.unwrap();
    }
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM channels WHERE id = $1")
        .bind(leaver)
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(
        kept, 1,
        "the channel that left the group is not deleted with it"
    );
    h.cleanup().await;
}

/// Reads that only need membership take the community's shared lock, so
/// they do not queue behind a message being sent (which holds it shared).
#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn view_reads_share_the_community_lock() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 203]).await;
    let (_, owner) = h.account("vshare_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Shared Reads").await;
    let base = format!("/api/v1/communities/{id}");
    let (status, _, channel) = h
        .call(
            Method::POST,
            &format!("{base}/channels"),
            Some(&owner),
            Some(json!({ "type": "text", "name": "general" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{channel}");
    let channel = channel["id"].as_str().unwrap();
    let mut held = h.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM communities WHERE id = $1 FOR SHARE")
        .bind(Uuid::parse_str(&id).unwrap())
        .execute(&mut *held)
        .await
        .unwrap();
    for path in [
        base.clone(),
        format!("{base}/categories"),
        format!("{base}/channels"),
        format!("{base}/channels/{channel}"),
        format!("{base}/members"),
        format!("{base}/groups"),
        format!("{base}/roles"),
        format!("{base}/levels"),
        format!("{base}/levels/members"),
        format!("{base}/forums"),
        format!("{base}/streams"),
        format!("{base}/presence"),
    ] {
        let answered = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            h.call(Method::GET, &path, Some(&owner), None),
        )
        .await;
        let (status, _, body) = answered.unwrap_or_else(|_| panic!("{path} waited for the lock"));
        assert!(
            status == StatusCode::OK || status == StatusCode::CONFLICT,
            "{path}: {status} {body}"
        );
    }
    held.rollback().await.unwrap();
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn community_nicknames() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 87]).await;
    let (owner_id, owner) = h.account("nick_owner", false).await;
    let (mod_id, moderator) = h.account("nick_mod", false).await;
    let (member_id, member) = h.account("nick_member", false).await;
    let (outsider_id, outsider) = h.account("nick_out", false).await;
    let (rookie_id, rookie) = h.account("nick_rookie", false).await;
    let rookie = h.login(&rookie).await;
    let owner = h.login(&owner).await;
    let moderator = h.login(&moderator).await;
    let member = h.login(&member).await;
    let outsider = h.login(&outsider).await;
    let id = community(&h, &owner, "Nick Unit").await;
    let base = format!("/api/v1/communities/{id}");
    for token in [&moderator, &member, &rookie] {
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, _) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let moderator_role = role_id(&roles(&h, &owner, &id).await, "Moderator");
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/members/{mod_id}/roles/{moderator_role}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let set = |token: &str, user: Uuid, nickname: Value| {
        let (h, token) = (&h, token.to_owned());
        let path = format!("{base}/members/{user}/nickname");
        async move {
            let (status, _, body) = h
                .call(
                    Method::PUT,
                    &path,
                    Some(&token),
                    Some(json!({ "nickname": nickname })),
                )
                .await;
            (status, body)
        }
    };
    let nickname_of = |user: Uuid| {
        let (h, owner, base) = (&h, owner.clone(), base.clone());
        async move {
            let (_, _, body) = h
                .call(Method::GET, &format!("{base}/members"), Some(&owner), None)
                .await;
            body["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["userId"] == user.to_string())
                .unwrap()["nickname"]
                .clone()
        }
    };
    assert_eq!(nickname_of(member_id).await, Value::Null);

    // Members name themselves; blank clears.
    let (status, _) = set(&member, member_id, json!("  Ghost 1-1  ")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(nickname_of(member_id).await, "Ghost 1-1");
    for bad in [json!("x".repeat(33)), json!("a\nb")] {
        let (status, body) = set(&member, member_id, bad).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
        assert!(body["fields"]["nickname"].is_string(), "{body}");
    }
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/members/{member_id}/nickname"),
            Some(&member),
            Some(json!({})),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    let (status, _) = set(&member, member_id, json!("x".repeat(32))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = set(&member, member_id, json!("   ")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(nickname_of(member_id).await, Value::Null);
    let (status, _) = set(&member, member_id, json!("Ghost")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Others' nicknames need members.nick and a higher rank.
    let (status, body) = set(&member, mod_id, json!("Boss")).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, senior) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner),
            Some(json!({ "name": "Senior" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!(
                "{base}/members/{member_id}/roles/{}",
                senior["id"].as_str().unwrap()
            ),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = set(&member, rookie_id, json!("Newbie")).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = set(&moderator, rookie_id, json!("Newbie")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(nickname_of(rookie_id).await, "Newbie");
    let (status, _) = set(&moderator, member_id, Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(nickname_of(member_id).await, Value::Null);
    let (status, body) = set(&moderator, owner_id, json!("Chief")).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _) = set(&owner, mod_id, json!("Top")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(nickname_of(mod_id).await, "Top");
    let (status, body) = set(&owner, outsider_id, json!("Who")).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = set(&outsider, outsider_id, json!("Me")).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (_, _, audit) = h
        .call(Method::GET, &format!("{base}/audit"), Some(&owner), None)
        .await;
    let nicknamed = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["action"] == "member.nickname")
        .count();
    assert_eq!(nicknamed, 7);

    // Leaving forgets it.
    let (status, _) = set(&member, member_id, json!("Ghost")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = h
        .call(Method::POST, &format!("{base}/leave"), Some(&member), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(nickname_of(member_id).await, Value::Null);

    h.cleanup().await;
}

// Interconnect 1.1: the instance signing key (docs/backend/INTERCONNECT.md §5).

async fn instance_key_count(pool: &PgPool, status: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM instance_keys WHERE status = $1")
        .bind(status)
        .fetch_one(pool)
        .await
        .unwrap()
}

fn decode32(value: &Value) -> [u8; 32] {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    URL_SAFE_NO_PAD
        .decode(value.as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap()
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn interconnect_enable_needs_public_url() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 4, 1]).await;
    let (_, admin) = h.account("ic_admin", true).await;
    let token = h.login(&admin).await;

    let (status, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/admin/interconnect",
            Some(&token),
            Some(json!({ "policy": "approved" })),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "public_url_required");
    let (status, _, body) = h
        .call(
            Method::GET,
            "/api/v1/admin/interconnect",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["policy"], "disabled");
    assert_eq!(body["publicUrl"], Value::Null);
    assert_eq!(body["keys"], json!([]));
    assert_eq!(instance_key_count(&h.pool, "active").await, 0);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn interconnect_enable_creates_one_key_and_reuses_it() {
    let _serial = serial().await;
    let mut h = Harness::with_origin([127, 0, 4, 2]).await;
    let (_, admin) = h.account("ic_admin", true).await;
    let token = h.login(&admin).await;
    let put = |policy: &'static str| {
        h.call(
            Method::PUT,
            "/api/v1/admin/interconnect",
            Some(&token),
            Some(json!({ "policy": policy })),
        )
    };

    let (status, _, body) = put("sideways").await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["policy"].is_string(), "{body}");

    let (status, _, enabled) = put("approved").await;
    assert_eq!(status, StatusCode::OK, "{enabled}");
    assert_eq!(enabled["policy"], "approved");
    assert_eq!(enabled["publicUrl"], STEAM_TEST_ORIGIN);
    let keys = enabled["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0]["status"], "active");
    assert_eq!(keys[0]["algorithm"], "ed25519");
    assert_eq!(keys[0]["continuity"], Value::Null);
    decode32(&keys[0]["publicKey"]);
    let first = keys[0]["id"].clone();

    let (status, _, disabled) = put("disabled").await;
    assert_eq!(status, StatusCode::OK, "{disabled}");
    assert_eq!(disabled["policy"], "disabled");
    let (_, _, again) = put("approved").await;
    assert_eq!(again["keys"].as_array().unwrap().len(), 1);
    assert_eq!(again["keys"][0]["id"], first);
    assert_eq!(instance_key_count(&h.pool, "active").await, 1);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn interconnect_concurrent_enable_one_key() {
    let _serial = serial().await;
    let mut h = Harness::with_origin([127, 0, 4, 3]).await;
    let (_, admin) = h.account("ic_admin", true).await;
    let token = h.login(&admin).await;
    let enable = || {
        h.call(
            Method::PUT,
            "/api/v1/admin/interconnect",
            Some(&token),
            Some(json!({ "policy": "approved" })),
        )
    };
    let ((a, _, _), (b, _, _)) = tokio::join!(enable(), enable());
    assert_eq!((a, b), (StatusCode::OK, StatusCode::OK));
    assert_eq!(instance_key_count(&h.pool, "active").await, 1);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn interconnect_rotate_scheduled_and_compromised() {
    let _serial = serial().await;
    let mut h = Harness::with_origin([127, 0, 4, 4]).await;
    let (_, admin) = h.account("ic_admin", true).await;
    let token = h.login(&admin).await;
    let (_, _, enabled) = h
        .call(
            Method::PUT,
            "/api/v1/admin/interconnect",
            Some(&token),
            Some(json!({ "policy": "approved" })),
        )
        .await;
    let first = enabled["keys"][0].clone();
    let rotate = |compromised: bool| {
        h.call(
            Method::POST,
            "/api/v1/admin/interconnect/keys/rotate",
            Some(&token),
            Some(json!({ "compromised": compromised })),
        )
    };

    let (status, _, rotated) = rotate(false).await;
    assert_eq!(status, StatusCode::OK, "{rotated}");
    let keys = rotated["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 2, "{rotated}");
    let (new, old) = (&keys[0], &keys[1]);
    assert_eq!(new["status"], "active");
    assert_eq!(old["id"], first["id"]);
    assert_eq!(old["status"], "retiring");
    let retires = OffsetDateTime::parse(old["retiresAt"].as_str().unwrap(), &Rfc3339).unwrap();
    let overlap = retires - OffsetDateTime::now_utc();
    assert!(overlap > time::Duration::days(6) && overlap <= time::Duration::days(7));
    assert_eq!(new["continuity"]["previousKeyId"], first["id"]);
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let signature: [u8; 64] = URL_SAFE_NO_PAD
        .decode(new["continuity"]["signature"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    assert!(muster_server::interconnect::keys::verify_continuity(
        h.instance_id,
        &decode32(&first["publicKey"]),
        first["id"].as_str().unwrap().parse().unwrap(),
        new["id"].as_str().unwrap().parse().unwrap(),
        &decode32(&new["publicKey"]),
        &signature,
    ));

    let (status, _, after) = rotate(true).await;
    assert_eq!(status, StatusCode::OK, "{after}");
    let keys = after["keys"].as_array().unwrap();
    assert_eq!(keys[0]["status"], "active");
    assert_eq!(keys[0]["continuity"], Value::Null);
    // A compromise usually means a leaked database dump, which holds every
    // key: the retiring key goes too, so only the new key is published.
    assert_eq!(keys.len(), 1, "{after}");
    assert_eq!(instance_key_count(&h.pool, "revoked").await, 2);
    assert_eq!(instance_key_count(&h.pool, "retiring").await, 0);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn interconnect_rotate_while_disabled() {
    let _serial = serial().await;
    let mut h = Harness::with_origin([127, 0, 4, 5]).await;
    let (_, admin) = h.account("ic_admin", true).await;
    let token = h.login(&admin).await;
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/admin/interconnect/keys/rotate",
            Some(&token),
            Some(json!({ "compromised": false })),
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "interconnect_disabled");
    assert_eq!(instance_key_count(&h.pool, "active").await, 0);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn interconnect_admin_only() {
    let _serial = serial().await;
    let mut h = Harness::with_origin([127, 0, 4, 6]).await;
    let (_, member) = h.account("ic_member", false).await;
    let member_token = h.login(&member).await;
    for (method, path, body) in [
        (Method::GET, "/api/v1/admin/interconnect", None),
        (
            Method::PUT,
            "/api/v1/admin/interconnect",
            Some(json!({ "policy": "approved" })),
        ),
        (
            Method::POST,
            "/api/v1/admin/interconnect/keys/rotate",
            Some(json!({ "compromised": false })),
        ),
    ] {
        let (status, _, response) = h.call(method.clone(), path, None, body.clone()).await;
        assert_error(status, &response, StatusCode::UNAUTHORIZED, "unauthorized");
        let (status, _, response) = h.call(method, path, Some(&member_token), body).await;
        assert_error(status, &response, StatusCode::FORBIDDEN, "forbidden");
    }
    assert_eq!(instance_key_count(&h.pool, "active").await, 0);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn interconnect_never_returns_private_key_and_audits() {
    let _serial = serial().await;
    let mut h = Harness::with_origin([127, 0, 4, 7]).await;
    let (admin_id, admin) = h.account("ic_admin", true).await;
    let token = h.login(&admin).await;
    let mut bodies = Vec::new();
    let (_, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/admin/interconnect",
            Some(&token),
            Some(json!({ "policy": "approved" })),
        )
        .await;
    bodies.push(body);
    let (_, _, body) = h
        .call(
            Method::POST,
            "/api/v1/admin/interconnect/keys/rotate",
            Some(&token),
            Some(json!({ "compromised": false })),
        )
        .await;
    bodies.push(body);
    let (_, _, body) = h
        .call(
            Method::GET,
            "/api/v1/admin/interconnect",
            Some(&token),
            None,
        )
        .await;
    bodies.push(body);
    let (_, _, body) = h
        .call(Method::GET, "/.well-known/muster-interconnect", None, None)
        .await;
    bodies.push(body);

    use base64::{
        Engine,
        engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    };
    let privates: Vec<Vec<u8>> = sqlx::query_scalar("SELECT private_key FROM instance_keys")
        .fetch_all(&h.pool)
        .await
        .unwrap();
    assert_eq!(privates.len(), 2);
    for body in &bodies {
        let text = body.to_string();
        for private in &privates {
            assert!(!text.contains(&URL_SAFE_NO_PAD.encode(private)), "{text}");
            assert!(
                !text.contains(STANDARD.encode(private).trim_end_matches('=')),
                "{text}"
            );
        }
    }

    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM admin_audit WHERE actor_id = $1 AND target_id = $2 ORDER BY id",
    )
    .bind(admin_id)
    .bind(h.instance_id)
    .fetch_all(&h.pool)
    .await
    .unwrap();
    assert_eq!(
        actions,
        ["interconnect.policy.update", "interconnect.key.rotate"]
    );

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn interconnect_document_follows_the_policy() {
    let _serial = serial().await;
    let mut h = Harness::with_origin([127, 0, 4, 8]).await;
    let (_, admin) = h.account("ic_admin", true).await;
    let token = h.login(&admin).await;

    let (_, _, caps) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert!(
        caps["features"]
            .as_array()
            .unwrap()
            .contains(&json!("interconnect.identity")),
        "{caps}"
    );

    let (status, _, body) = h
        .call(Method::GET, "/.well-known/muster-interconnect", None, None)
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    h.call(
        Method::PUT,
        "/api/v1/admin/interconnect",
        Some(&token),
        Some(json!({ "policy": "approved" })),
    )
    .await;
    let (status, headers, document) = h
        .call(Method::GET, "/.well-known/muster-interconnect", None, None)
        .await;
    assert_eq!(status, StatusCode::OK, "{document}");
    // Never cached: a revoked key must stop being served at once.
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(document["software"], "muster");
    assert_eq!(document["interconnect"]["versions"], json!(["1"]));
    assert_eq!(document["instanceId"], h.instance_id.to_string());
    assert_eq!(document["origin"], STEAM_TEST_ORIGIN);
    assert_eq!(document["policy"], "approved");
    let keys = document["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 1);
    decode32(&keys[0]["publicKey"]);

    // Being peerable never lists the instance in directories.
    let (status, _, body) = h.call(Method::GET, "/.well-known/muster", None, None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // A retiring key drops out once its overlap has passed.
    h.call(
        Method::POST,
        "/api/v1/admin/interconnect/keys/rotate",
        Some(&token),
        Some(json!({ "compromised": false })),
    )
    .await;
    let (_, _, document) = h
        .call(Method::GET, "/.well-known/muster-interconnect", None, None)
        .await;
    assert_eq!(document["keys"].as_array().unwrap().len(), 2);
    sqlx::query("UPDATE instance_keys SET retires_at = now() - interval '1 second' WHERE status = 'retiring'")
        .execute(&h.pool)
        .await
        .unwrap();
    let (_, _, document) = h
        .call(Method::GET, "/.well-known/muster-interconnect", None, None)
        .await;
    let keys = document["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0]["status"], "active");

    // Turning it off hides the document again but keeps the key.
    h.call(
        Method::PUT,
        "/api/v1/admin/interconnect",
        Some(&token),
        Some(json!({ "policy": "disabled" })),
    )
    .await;
    let (status, _, body) = h
        .call(Method::GET, "/.well-known/muster-interconnect", None, None)
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    assert_eq!(instance_key_count(&h.pool, "active").await, 1);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn incoming_webhooks() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 90]).await;
    let (_, owner) = h.account("wh_owner", false).await;
    let (member_id, member) = h.account("wh_member", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let id = community(&h, &owner, "Webhook Unit").await;
    let base = format!("/api/v1/communities/{id}");
    let call = |method: Method, path: String, token: Option<&str>, body: Option<Value>| {
        let (h, token) = (&h, token.map(str::to_owned));
        async move {
            let (status, _, body) = h.call(method, &path, token.as_deref(), body).await;
            (status, body)
        }
    };
    let (_, invite) = call(
        Method::POST,
        format!("{base}/invites"),
        Some(&owner),
        Some(json!({ "maxUses": 1 })),
    )
    .await;
    let (status, _) = call(
        Method::POST,
        "/api/v1/communities/join".into(),
        Some(&member),
        Some(json!({ "code": invite["code"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let channel = |kind: &'static str, name: &'static str| {
        let body = json!({ "type": kind, "name": name });
        let fetch = call(
            Method::POST,
            format!("{base}/channels"),
            Some(&owner),
            Some(body),
        );
        async move {
            let (status, body) = fetch.await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let alerts = channel("text", "alerts").await;
    let radio = channel("voice", "radio").await;
    let hooks = format!("/api/v1/channels/{alerts}/webhooks");
    let (_, capabilities) = call(Method::GET, "/api/capabilities".into(), None, None).await;
    assert!(
        capabilities["features"]
            .as_array()
            .unwrap()
            .contains(&json!("webhooks.incoming"))
    );

    // Managing needs channels.manage there.
    let (status, body) = call(
        Method::POST,
        hooks.clone(),
        Some(&member),
        Some(json!({ "name": "Arma" })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(Method::GET, hooks.clone(), Some(&member), None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = call(
        Method::POST,
        hooks.clone(),
        Some(&owner),
        Some(json!({ "name": " " })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = call(
        Method::POST,
        format!("/api/v1/channels/{radio}/webhooks"),
        Some(&owner),
        Some(json!({ "name": "Radio" })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, created) = call(
        Method::POST,
        hooks.clone(),
        Some(&owner),
        Some(json!({ "name": "Server Monitor" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let hook = created["id"].as_str().unwrap().to_owned();
    let token = created["token"].as_str().unwrap().to_owned();
    assert_eq!(token.len(), 32);
    assert_eq!(created["path"], format!("/api/v1/webhooks/{hook}/{token}"));
    assert_eq!(created["channelId"], alerts);
    let (status, listed) = call(Method::GET, hooks.clone(), Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);
    assert_eq!(listed["items"][0]["name"], "Server Monitor");
    assert!(listed["items"][0].get("token").is_none(), "{listed}");

    // Posting needs only the address. Discord's field names work, and
    // fields Muster does not know are ignored.
    let post = |path: String, body: Value| call(Method::POST, path, None, Some(body));
    let path = format!("/api/v1/webhooks/{hook}/{token}");
    let username: String = sqlx::query_scalar("SELECT username FROM users WHERE id = $1")
        .bind(member_id)
        .fetch_one(&h.pool)
        .await
        .unwrap();
    let (status, message) = post(
        path.clone(),
        json!({
            "content": format!("Server restarted @{username}"),
            "username": "Arma 3",
            "embeds": [{ "title": "ignored" }],
            "avatar_url": "https://example.org/a.png"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{message}");
    assert_eq!(message["authorId"], Value::Null);
    assert_eq!(message["webhook"], json!({ "id": hook, "name": "Arma 3" }));
    assert_eq!(message["channelId"], alerts);
    let first = message["id"].as_str().unwrap().to_owned();
    // Webhook posts notify nobody of mentions.
    let mentions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM notifications WHERE user_id = $1 AND kind = 'mention'",
    )
    .bind(member_id)
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert_eq!(mentions, 0);
    let (status, message) = post(path.clone(), json!({ "body": "All clear" })).await;
    assert_eq!(status, StatusCode::CREATED, "{message}");
    assert_eq!(message["webhook"]["name"], "Server Monitor");
    for body in [
        json!({ "body": "" }),
        json!({ "embeds": [] }),
        json!({ "body": "x", "markup": "html" }),
        json!({ "body": "x", "username": "a\nb" }),
    ] {
        let (status, error) = post(path.clone(), body).await;
        assert_error(status, &error, StatusCode::BAD_REQUEST, "validation_failed");
    }
    for wrong in [
        format!("/api/v1/webhooks/{hook}/{}", "0".repeat(32)),
        format!("/api/v1/webhooks/{hook}/short"),
        format!("/api/v1/webhooks/{}/{token}", Uuid::now_v7()),
    ] {
        let (status, error) = post(wrong, json!({ "body": "x" })).await;
        assert_error(status, &error, StatusCode::NOT_FOUND, "not_found");
    }

    // Members read webhook posts like any other; nobody can edit them.
    let (_, page) = call(
        Method::GET,
        format!("/api/v1/channels/{alerts}/messages"),
        Some(&member),
        None,
    )
    .await;
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[1]["webhook"]["name"], "Arma 3");
    let (status, _) = call(
        Method::PATCH,
        format!("/api/v1/messages/{first}"),
        Some(&owner),
        Some(json!({ "body": "edited" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Renaming keeps earlier posts' names; a new token retires the old one.
    let (status, renamed) = call(
        Method::PATCH,
        format!("/api/v1/webhooks/{hook}"),
        Some(&owner),
        Some(json!({ "name": "Monitor" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["name"], "Monitor");
    let (status, renewed) = call(
        Method::POST,
        format!("/api/v1/webhooks/{hook}/token"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renewed}");
    let (status, _) = post(path.clone(), json!({ "body": "old token" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let new_path = renewed["path"].as_str().unwrap().to_owned();
    let (status, message) = post(new_path.clone(), json!({ "body": "new token" })).await;
    assert_eq!(status, StatusCode::CREATED, "{message}");
    assert_eq!(message["webhook"]["name"], "Monitor");
    let (status, _) = call(
        Method::PATCH,
        format!("/api/v1/webhooks/{hook}"),
        Some(&member),
        Some(json!({ "name": "Mine" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // At most 30 posts a minute per webhook.
    let mut limited = false;
    for n in 0..31 {
        let (status, _) = post(new_path.clone(), json!({ "body": format!("tick {n}") })).await;
        if status == StatusCode::TOO_MANY_REQUESTS {
            limited = true;
            break;
        }
        assert_eq!(status, StatusCode::CREATED);
    }
    assert!(limited);

    // Archived channels take no posts.
    let (status, body) = call(
        Method::PUT,
        format!("{base}/channels/{alerts}"),
        Some(&owner),
        Some(json!({ "name": "alerts", "topic": "", "categoryId": null, "position": 0, "archived": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let second = channel("text", "status").await;
    let (_, other) = call(
        Method::POST,
        format!("/api/v1/channels/{second}/webhooks"),
        Some(&owner),
        Some(json!({ "name": "Status" })),
    )
    .await;
    let (status, _) = call(
        Method::PUT,
        format!("{base}/channels/{second}"),
        Some(&owner),
        Some(json!({ "name": "status", "topic": "", "categoryId": null, "position": 0, "archived": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = post(
        other["path"].as_str().unwrap().to_owned(),
        json!({ "body": "late" }),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // At most 10 per channel.
    for n in 1..10 {
        let (status, _) = call(
            Method::POST,
            format!("/api/v1/channels/{second}/webhooks"),
            Some(&owner),
            Some(json!({ "name": format!("Hook {n}") })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let (status, body) = call(
        Method::POST,
        format!("/api/v1/channels/{second}/webhooks"),
        Some(&owner),
        Some(json!({ "name": "Eleventh" })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // Deleting keeps the posts under the name they had.
    let (status, _) = call(
        Method::DELETE,
        format!("/api/v1/webhooks/{hook}"),
        Some(&owner),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = post(new_path, json!({ "body": "gone" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, page) = call(
        Method::GET,
        format!("/api/v1/channels/{alerts}/messages?limit=100"),
        Some(&member),
        None,
    )
    .await;
    let oldest = page["items"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(oldest["webhook"], json!({ "id": null, "name": "Arma 3" }));

    // Nothing is posted while the community is being deleted.
    let third = channel("text", "ops").await;
    let (_, hook) = call(
        Method::POST,
        format!("/api/v1/channels/{third}/webhooks"),
        Some(&owner),
        Some(json!({ "name": "Ops" })),
    )
    .await;
    let hook_path = hook["path"].as_str().unwrap().to_owned();
    let (status, _) = post(hook_path.clone(), json!({ "body": "before" })).await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, audit) = call(Method::GET, format!("{base}/audit"), Some(&owner), None).await;
    let (status, body) = call(Method::DELETE, base.clone(), Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = post(hook_path, json!({ "body": "after" })).await;
    assert_error(status, &body, StatusCode::CONFLICT, "community_deleting");

    let actions: Vec<&str> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["action"].as_str())
        .collect();
    for action in [
        "webhook.create",
        "webhook.update",
        "webhook.token",
        "webhook.delete",
    ] {
        assert!(actions.contains(&action), "{action} in {actions:?}");
    }
    h.cleanup().await;
}

/// A webhook receiver: records each request's headers and body, and answers
/// with the status in `status`.
#[derive(Clone, Default)]
struct Receiver {
    requests: Arc<std::sync::Mutex<Vec<(HeaderMap, String)>>>,
    status: Arc<std::sync::atomic::AtomicU16>,
}

impl Receiver {
    async fn start() -> (Self, String) {
        let receiver = Receiver::default();
        receiver.status.store(200, Ordering::SeqCst);
        async fn hook(
            axum::extract::State(receiver): axum::extract::State<Receiver>,
            headers: HeaderMap,
            body: String,
        ) -> StatusCode {
            receiver.requests.lock().unwrap().push((headers, body));
            StatusCode::from_u16(receiver.status.load(Ordering::SeqCst)).unwrap()
        }
        let app = Router::new()
            .route("/hook", axum::routing::post(hook))
            .with_state(receiver.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (receiver, format!("http://{address}/hook"))
    }

    fn take(&self) -> Vec<(HeaderMap, Value, String)> {
        self.requests
            .lock()
            .unwrap()
            .drain(..)
            .map(|(headers, body)| {
                let parsed = serde_json::from_str(&body).unwrap();
                (headers, parsed, body)
            })
            .collect()
    }
}

/// Whether `headers` carry a valid Standard Webhooks signature of `body`
/// under `secret` (`whsec_…`).
fn signed_by(headers: &HeaderMap, body: &str, secret: &str) -> bool {
    use base64::Engine;
    let key = base64::engine::general_purpose::STANDARD
        .decode(secret.strip_prefix("whsec_").unwrap())
        .unwrap();
    let header = |name: &str| headers.get(name).unwrap().to_str().unwrap().to_owned();
    let timestamp: i64 = header("webhook-timestamp").parse().unwrap();
    let now = OffsetDateTime::now_utc().unix_timestamp();
    (now - timestamp).abs() < 300
        && header("webhook-signature")
            == muster_server::webhooks::signing::signature(
                &key,
                &header("webhook-id"),
                timestamp,
                body.as_bytes(),
            )
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn outgoing_webhooks() {
    use muster_server::webhooks::deliver::{MAX_ATTEMPTS, deliver_due, purge};
    let _serial = serial().await;
    // Delivery is instance-wide: start without webhooks a failed run left.
    let pool = PgPoolOptions::new()
        .connect(&std::env::var("DATABASE_URL").unwrap())
        .await
        .unwrap();
    sqlx::query("DELETE FROM outgoing_webhooks")
        .execute(&pool)
        .await
        .unwrap();
    let (receiver, hook_url) = Receiver::start().await;
    let mut h = Harness::build_with([127, 0, 1, 91], "", None, |state| {
        state.with_local_outbound().unwrap()
    })
    .await;
    let (_, owner) = h.account("ow_owner", false).await;
    let (member_id, member) = h.account("ow_member", false).await;
    let (joiner_id, joiner) = h.account("ow_joiner", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let joiner = h.login(&joiner).await;
    let id = community(&h, &owner, "Outgoing Unit").await;
    let base = format!("/api/v1/communities/{id}");
    let hooks = format!("{base}/outgoing-webhooks");
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let join = |token: &str| {
        let token = token.to_owned();
        let (h, base, owner) = (&h, base.clone(), owner.clone());
        async move {
            let (_, _, invite) = h
                .call(
                    Method::POST,
                    &format!("{base}/invites"),
                    Some(&owner),
                    Some(json!({ "maxUses": 1 })),
                )
                .await;
            let (status, _, body) = h
                .call(
                    Method::POST,
                    "/api/v1/communities/join",
                    Some(&token),
                    Some(json!({ "code": invite["code"] })),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    };
    join(&member).await;
    let (_, _, capabilities) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert!(
        capabilities["features"]
            .as_array()
            .unwrap()
            .contains(&json!("webhooks.outgoing"))
    );

    // Managing needs community.manage; addresses and events are checked.
    let (status, body) = call(Method::GET, hooks.clone(), &member, None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    for (body, field) in [
        (
            json!({ "url": "ftp://hooks.example.org/", "events": ["member.joined"] }),
            "url",
        ),
        (
            json!({ "url": "not a url", "events": ["member.joined"] }),
            "url",
        ),
        (
            json!({ "url": format!("https://h.example/{}", "x".repeat(500)), "events": ["member.joined"] }),
            "url",
        ),
        (json!({ "url": hook_url, "events": [] }), "events"),
        (
            json!({ "url": hook_url, "events": ["message.created"] }),
            "events",
        ),
        (
            json!({ "url": hook_url, "events": ["webhook.test"] }),
            "events",
        ),
        (json!({ "events": ["member.joined"] }), "url"),
    ] {
        let (status, error) = call(Method::POST, hooks.clone(), &owner, Some(body)).await;
        assert_error(status, &error, StatusCode::BAD_REQUEST, "validation_failed");
        assert!(error["fields"][field].is_string(), "{field}: {error}");
    }
    let (status, created) = call(
        Method::POST,
        hooks.clone(),
        &owner,
        Some(
            json!({ "url": hook_url, "events": ["member.left", "member.joined", "member.joined"] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let webhook = created["id"].as_str().unwrap().to_owned();
    let secret = created["secret"].as_str().unwrap().to_owned();
    assert!(secret.starts_with("whsec_"));
    assert_eq!(created["events"], json!(["member.joined", "member.left"]));
    let (_, listed) = call(Method::GET, hooks.clone(), &owner, None).await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);
    assert!(listed["items"][0].get("secret").is_none(), "{listed}");

    // A join is delivered once, signed, as a versioned envelope.
    join(&joiner).await;
    assert_eq!(deliver_due(&h.state).await.unwrap(), 1);
    let delivered = receiver.take();
    assert_eq!(delivered.len(), 1);
    let (headers, envelope, raw) = &delivered[0];
    assert!(signed_by(headers, raw, &secret));
    assert_eq!(headers["content-type"], "application/json");
    assert_eq!(headers["webhook-id"], envelope["id"].as_str().unwrap());
    assert_eq!(envelope["type"], "member.joined");
    assert_eq!(envelope["version"], 1);
    assert_eq!(envelope["instanceId"], h.instance_id.to_string());
    assert_eq!(envelope["communityId"], id);
    assert_eq!(
        envelope["resource"],
        json!({ "kind": "member", "id": joiner_id })
    );
    assert_eq!(envelope["data"]["userId"], joiner_id.to_string());
    assert_eq!(envelope["data"]["via"], "invite");
    assert!(
        envelope["data"]["username"]
            .as_str()
            .unwrap()
            .starts_with("ow_joiner_")
    );
    assert_eq!(deliver_due(&h.state).await.unwrap(), 0);
    let log = format!("{hooks}/{webhook}/deliveries");
    let (_, entries) = call(Method::GET, log.clone(), &owner, None).await;
    assert_eq!(entries["items"][0]["status"], "delivered");
    assert_eq!(entries["items"][0]["attempts"], 1);
    assert_eq!(entries["items"][0]["lastStatus"], 200);
    assert_eq!(entries["items"][0]["type"], "member.joined");

    // A receiver that fails gets the same event, with the same id, until the
    // attempts run out; retries back off.
    receiver.status.store(500, Ordering::SeqCst);
    let (status, _) = call(Method::POST, format!("{base}/leave"), &joiner, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let pool = h.pool.clone();
    let community_id = Uuid::parse_str(&id).unwrap();
    let due_in = || {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, f64>(
                "SELECT extract(epoch FROM next_attempt_at - now())::float8
                 FROM webhook_deliveries d JOIN outbox_events e ON e.id = d.event_id
                 WHERE e.type = 'member.left' AND e.community_id = $1",
            )
            .bind(community_id)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let mut ids = Vec::new();
    for attempt in 1..=MAX_ATTEMPTS {
        assert_eq!(deliver_due(&h.state).await.unwrap(), 1, "attempt {attempt}");
        let requests = receiver.take();
        assert_eq!(requests.len(), 1);
        assert!(signed_by(&requests[0].0, &requests[0].2, &secret));
        assert_eq!(requests[0].1["data"]["reason"], "left");
        ids.push(requests[0].0["webhook-id"].to_str().unwrap().to_owned());
        if attempt == 1 {
            let wait = due_in().await;
            assert!((23.0..=37.0).contains(&wait), "first retry in {wait} s");
        }
        if attempt == 2 {
            let wait = due_in().await;
            assert!((47.0..=73.0).contains(&wait), "second retry in {wait} s");
        }
        assert_eq!(deliver_due(&h.state).await.unwrap(), 0, "not due yet");
        sqlx::query("UPDATE webhook_deliveries SET next_attempt_at = now()")
            .execute(&h.pool)
            .await
            .unwrap();
    }
    ids.dedup();
    assert_eq!(ids.len(), 1, "every attempt carries the event's id");
    assert_eq!(deliver_due(&h.state).await.unwrap(), 0, "failed for good");
    let (_, entries) = call(Method::GET, log.clone(), &owner, None).await;
    let failed = &entries["items"][0];
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["attempts"], MAX_ATTEMPTS);
    assert_eq!(failed["lastStatus"], 500);
    assert_eq!(failed["lastError"], "The receiver answered HTTP 500");

    // Test pings go to the one webhook; a new secret signs what follows.
    receiver.status.store(204, Ordering::SeqCst);
    let (status, renewed) = call(
        Method::POST,
        format!("{hooks}/{webhook}/secret"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renewed}");
    let new_secret = renewed["secret"].as_str().unwrap().to_owned();
    assert_ne!(new_secret, secret);
    let (status, bystander) = call(
        Method::POST,
        hooks.clone(),
        &owner,
        Some(json!({ "url": hook_url, "events": ["member.joined"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{bystander}");
    let (status, _) = call(
        Method::POST,
        format!("{hooks}/{webhook}/test"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(
        deliver_due(&h.state).await.unwrap(),
        1,
        "only the webhook asked"
    );
    let (status, _) = call(
        Method::DELETE,
        format!("{hooks}/{}", bystander["id"].as_str().unwrap()),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let pinged = receiver.take();
    assert_eq!(pinged[0].1["type"], "webhook.test");
    assert_eq!(
        pinged[0].1["resource"],
        json!({ "kind": "webhook", "id": webhook })
    );
    assert!(signed_by(&pinged[0].0, &pinged[0].2, &new_secret));
    assert!(!signed_by(&pinged[0].0, &pinged[0].2, &secret));

    // Only subscribed events are queued.
    let (status, updated) = call(
        Method::PATCH,
        format!("{hooks}/{webhook}"),
        &owner,
        Some(json!({ "events": ["member.left"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["url"], hook_url);
    join(&joiner).await;
    assert_eq!(deliver_due(&h.state).await.unwrap(), 0);
    let (status, body) = call(
        Method::PATCH,
        format!("{hooks}/{webhook}"),
        &owner,
        Some(json!({ "url": "https://127.0.0.1:1/x" })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "local addresses are allowed here: {body}"
    );
    let (status, body) = call(
        Method::PATCH,
        format!("{hooks}/{}", Uuid::now_v7()),
        &owner,
        Some(json!({ "events": ["member.left"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    // Another community's webhook is not found through this one.
    let other = community(&h, &owner, "Other Unit").await;
    let elsewhere = format!("/api/v1/communities/{other}/outgoing-webhooks/{webhook}");
    for (method, path) in [
        (Method::PATCH, elsewhere.clone()),
        (Method::DELETE, elsewhere.clone()),
        (Method::POST, format!("{elsewhere}/test")),
        (Method::POST, format!("{elsewhere}/secret")),
        (Method::GET, format!("{elsewhere}/deliveries")),
    ] {
        let body = (method == Method::PATCH).then(|| json!({ "events": ["member.left"] }));
        let (status, error) = call(method, path, &owner, body).await;
        assert_error(status, &error, StatusCode::NOT_FOUND, "not_found");
    }

    // Kicks and bans are departures too.
    let (status, _) = call(
        Method::PATCH,
        format!("{hooks}/{webhook}"),
        &owner,
        Some(json!({ "url": hook_url })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        Method::POST,
        format!("{base}/bans"),
        &owner,
        Some(json!({ "userId": joiner_id, "reason": "test" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(deliver_due(&h.state).await.unwrap(), 1);
    assert_eq!(receiver.take()[0].1["data"]["reason"], "banned");

    // Old finished events are purged; pending ones stay.
    let (status, _) = call(
        Method::POST,
        format!("{hooks}/{webhook}/test"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    sqlx::query(
        "UPDATE outbox_events SET created_at = now() - interval '8 days' WHERE community_id = $1",
    )
    .bind(Uuid::parse_str(&id).unwrap())
    .execute(&h.pool)
    .await
    .unwrap();
    assert!(purge(&h.state).await.unwrap() >= 4);
    let (_, entries) = call(Method::GET, log.clone(), &owner, None).await;
    let left = entries["items"].as_array().unwrap();
    assert_eq!(left.len(), 1, "{entries}");
    assert_eq!(left[0]["type"], "webhook.test");
    assert_eq!(left[0]["status"], "pending");
    assert_eq!(deliver_due(&h.state).await.unwrap(), 1);
    receiver.take();

    // At most 10 per community; deleting drops undelivered events.
    for n in 1..10 {
        let (status, _) = call(
            Method::POST,
            hooks.clone(),
            &owner,
            Some(json!({ "url": format!("{hook_url}?n={n}"), "events": ["member.left"] })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let (status, body) = call(
        Method::POST,
        hooks.clone(),
        &owner,
        Some(json!({ "url": hook_url, "events": ["member.left"] })),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/members/{member_id}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let reason: String = sqlx::query_scalar(
        "SELECT envelope -> 'data' ->> 'reason' FROM outbox_events
         WHERE type = 'member.left' ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert_eq!(reason, "kicked");
    let pending: i64 =
        sqlx::query_scalar("SELECT count(*) FROM webhook_deliveries WHERE status = 'pending'")
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!(pending, 10);
    let (status, _) = call(Method::DELETE, format!("{hooks}/{webhook}"), &owner, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let pending: i64 =
        sqlx::query_scalar("SELECT count(*) FROM webhook_deliveries WHERE status = 'pending'")
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!(pending, 9);
    let (_, audit) = call(Method::GET, format!("{base}/audit"), &owner, None).await;
    let actions: Vec<&str> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["action"].as_str())
        .collect();
    for action in [
        "outgoing_webhook.create",
        "outgoing_webhook.update",
        "outgoing_webhook.secret",
        "outgoing_webhook.delete",
    ] {
        assert!(actions.contains(&action), "{action} in {actions:?}");
    }
    sqlx::query("DELETE FROM outgoing_webhooks WHERE community_id = $1")
        .bind(Uuid::parse_str(&id).unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    h.cleanup().await;

    // Without local addresses allowed, private targets are refused when set,
    // and names that resolve to them are refused when delivering.
    let mut h = Harness::new([127, 0, 1, 92]).await;
    let (_, owner) = h.account("ow_public", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Public Unit").await;
    let hooks = format!("/api/v1/communities/{id}/outgoing-webhooks");
    let (status, _, body) = h
        .call(
            Method::POST,
            &hooks,
            Some(&owner),
            Some(json!({ "url": "https://127.0.0.1/hook", "events": ["member.left"] })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, _, created) = h
        .call(
            Method::POST,
            &hooks,
            Some(&owner),
            Some(json!({ "url": "https://localhost/hook", "events": ["member.left"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let webhook = created["id"].as_str().unwrap();
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("{hooks}/{webhook}/test"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(deliver_due(&h.state).await.unwrap(), 1);
    let (_, _, entries) = h
        .call(
            Method::GET,
            &format!("{hooks}/{webhook}/deliveries"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(entries["items"][0]["status"], "pending");
    assert_eq!(entries["items"][0]["lastStatus"], Value::Null);
    assert_eq!(
        entries["items"][0]["lastError"],
        "The address does not resolve to a public IP address"
    );
    assert!(receiver.take().is_empty());
    // An IP literal stored while local addresses were allowed is refused
    // when delivering: the client never resolves literals, so this check is
    // the only one.
    sqlx::query("UPDATE outgoing_webhooks SET url = $2 WHERE id = $1")
        .bind(Uuid::parse_str(webhook).unwrap())
        .bind(hook_url.replace("http://", "https://"))
        .execute(&h.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE webhook_deliveries SET next_attempt_at = now()")
        .execute(&h.pool)
        .await
        .unwrap();
    assert_eq!(deliver_due(&h.state).await.unwrap(), 1);
    let (_, _, entries) = h
        .call(
            Method::GET,
            &format!("{hooks}/{webhook}/deliveries"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(
        entries["items"][0]["lastError"],
        "The address does not resolve to a public IP address"
    );
    assert_eq!(entries["items"][0]["attempts"], 2);
    assert!(receiver.take().is_empty());
    sqlx::query("DELETE FROM outgoing_webhooks WHERE community_id = $1")
        .bind(Uuid::parse_str(&id).unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn bot_accounts() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 93]).await;
    let (owner_id, owner) = h.account("bt_owner", false).await;
    let (other_id, other) = h.account("bt_other", false).await;
    let (_, admin) = h.account("bt_admin", true).await;
    let admin = h.login(&admin).await;
    let owner = h.login(&owner).await;
    let other = h.login(&other).await;
    let id = community(&h, &owner, "Bot Unit").await;
    let base = format!("/api/v1/communities/{id}");
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let name = format!("bt_bot_{}", &Uuid::now_v7().simple().to_string()[24..]);

    // People create bots; the token is shown once.
    for (body, field) in [
        (json!({ "username": "x", "displayName": "Bot" }), "username"),
        (
            json!({ "username": name, "displayName": " " }),
            "displayName",
        ),
    ] {
        let (status, error) = call(Method::POST, "/api/v1/bots".into(), &owner, Some(body)).await;
        assert_error(status, &error, StatusCode::BAD_REQUEST, "validation_failed");
        assert!(error["fields"][field].is_string(), "{field}: {error}");
    }
    let (status, created) = call(
        Method::POST,
        "/api/v1/bots".into(),
        &owner,
        Some(json!({ "username": name.to_uppercase(), "displayName": "Quartermaster" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["username"], name);
    let bot_id = created["id"].as_str().unwrap().to_owned();
    let bot = created["token"].as_str().unwrap().to_owned();
    assert_eq!(bot.len(), 64);
    let (status, error) = call(
        Method::POST,
        "/api/v1/bots".into(),
        &other,
        Some(json!({ "username": name, "displayName": "Copy" })),
    )
    .await;
    assert_error(status, &error, StatusCode::BAD_REQUEST, "validation_failed");
    let (_, mine) = call(Method::GET, "/api/v1/bots".into(), &owner, None).await;
    assert_eq!(mine["items"].as_array().unwrap().len(), 1);
    assert!(mine["items"][0].get("token").is_none());
    let (_, theirs) = call(Method::GET, "/api/v1/bots".into(), &other, None).await;
    assert!(theirs["items"].as_array().unwrap().is_empty());
    let (status, me) = call(Method::GET, "/api/v1/auth/me".into(), &bot, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["bot"], true);
    let (_, me) = call(Method::GET, "/api/v1/auth/me".into(), &owner, None).await;
    assert_eq!(me["bot"], false);
    // Nobody signs in as a bot.
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/auth/login",
            None,
            Some(json!({ "username": name, "password": PASSWORD })),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Bots stay out of account and identity routes, and cannot create,
    // join or apply to communities.
    let (_, invite) = call(
        Method::POST,
        format!("{base}/invites"),
        &owner,
        Some(json!({ "maxUses": 2 })),
    )
    .await;
    for (method, path, body) in [
        (Method::GET, "/api/v1/auth/sessions".to_owned(), None),
        (
            Method::POST,
            "/api/v1/auth/password".into(),
            Some(json!({ "currentPassword": "x", "newPassword": "y" })),
        ),
        (Method::GET, "/api/v1/auth/2fa".into(), None),
        (Method::GET, "/api/v1/account/keys".into(), None),
        (Method::GET, "/api/v1/account/steam".into(), None),
        (Method::GET, "/api/v1/bots".into(), None),
        (
            Method::POST,
            "/api/v1/bots".into(),
            Some(json!({ "username": "bt_child", "displayName": "Child" })),
        ),
        (Method::POST, format!("/api/v1/bots/{bot_id}/token"), None),
        (
            Method::POST,
            "/api/v1/communities".into(),
            Some(json!({ "name": "Bot Land", "tag": "BOT" })),
        ),
        (
            Method::POST,
            "/api/v1/communities/join".into(),
            Some(json!({ "code": invite["code"] })),
        ),
        (
            Method::POST,
            format!("{base}/apply"),
            Some(json!({ "answers": [] })),
        ),
        (
            Method::POST,
            format!("{base}/bots"),
            Some(json!({ "botId": bot_id })),
        ),
    ] {
        let (status, error) = call(method, path.clone(), &bot, body).await;
        assert_error(status, &error, StatusCode::FORBIDDEN, "bot_not_allowed");
    }

    // The owner adds the bot where they hold community.manage; others
    // cannot add it, nor can the owner where they do not manage.
    let (status, _) = call(
        Method::POST,
        "/api/v1/communities/join".into(),
        &other,
        Some(json!({ "code": invite["code"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, error) = call(
        Method::POST,
        format!("{base}/bots"),
        &other,
        Some(json!({ "botId": bot_id })),
    )
    .await;
    assert_error(status, &error, StatusCode::FORBIDDEN, "forbidden");
    let elsewhere = community(&h, &other, "Elsewhere Unit").await;
    let (_, invite2) = call(
        Method::POST,
        format!("/api/v1/communities/{elsewhere}/invites"),
        &other,
        Some(json!({ "maxUses": 1 })),
    )
    .await;
    let (status, _) = call(
        Method::POST,
        "/api/v1/communities/join".into(),
        &owner,
        Some(json!({ "code": invite2["code"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, error) = call(
        Method::POST,
        format!("/api/v1/communities/{elsewhere}/bots"),
        &owner,
        Some(json!({ "botId": bot_id })),
    )
    .await;
    assert_error(status, &error, StatusCode::FORBIDDEN, "forbidden");
    let (status, error) = call(
        Method::POST,
        format!("/api/v1/communities/{elsewhere}/bots"),
        &other,
        Some(json!({ "botId": bot_id })),
    )
    .await;
    assert_error(status, &error, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, hook) = call(
        Method::POST,
        format!("{base}/outgoing-webhooks"),
        &owner,
        Some(json!({ "url": "https://hooks.example.org/x", "events": ["member.joined"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{hook}");
    let (status, body) = call(
        Method::POST,
        format!("{base}/bots"),
        &owner,
        Some(json!({ "botId": bot_id })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    // Outgoing webhooks hear that a bot joined.
    let via: String = sqlx::query_scalar(
        "SELECT envelope -> 'data' ->> 'via' FROM outbox_events
         WHERE type = 'member.joined' AND community_id = $1 AND envelope -> 'resource' ->> 'id' = $2",
    )
    .bind(Uuid::parse_str(&id).unwrap())
    .bind(&bot_id)
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert_eq!(via, "bot");
    sqlx::query("DELETE FROM outgoing_webhooks WHERE id = $1")
        .bind(Uuid::parse_str(hook["id"].as_str().unwrap()).unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, _) = call(
        Method::POST,
        format!("{base}/bots"),
        &owner,
        Some(json!({ "botId": bot_id })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "adding again changes nothing"
    );
    let (_, members) = call(Method::GET, format!("{base}/members"), &owner, None).await;
    let listed: Vec<(String, bool)> = members["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["userId"].as_str().unwrap().to_owned(),
                m["bot"].as_bool().unwrap(),
            )
        })
        .collect();
    assert!(listed.contains(&(bot_id.clone(), true)));
    assert!(listed.contains(&(owner_id.to_string(), false)));

    // A bot never owns a community.
    let (status, error) = call(
        Method::POST,
        format!("{base}/owner"),
        &owner,
        Some(json!({ "userId": bot_id })),
    )
    .await;
    assert_error(status, &error, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, error) = call(
        Method::POST,
        format!("/api/v1/admin/communities/{id}/owner"),
        &admin,
        Some(json!({ "userId": bot_id })),
    )
    .await;
    assert_error(status, &error, StatusCode::BAD_REQUEST, "validation_failed");

    // In the community a bot is a member like others: roles, messages, and
    // the audit log says a bot acted.
    let (status, role) = call(
        Method::POST,
        format!("{base}/roles"),
        &owner,
        Some(json!({ "name": "Automation", "permissions": ["roles.manage", "channels.view", "messages.send"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{role}");
    let (status, _) = call(
        Method::PUT,
        format!(
            "{base}/members/{bot_id}/roles/{}",
            role["id"].as_str().unwrap()
        ),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, made) = call(
        Method::POST,
        format!("{base}/roles"),
        &bot,
        Some(json!({ "name": "Recruit", "permissions": ["channels.view"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let (_, channel) = call(
        Method::POST,
        format!("{base}/channels"),
        &owner,
        Some(json!({ "type": "text", "name": "ops" })),
    )
    .await;
    let channel = channel["id"].as_str().unwrap().to_owned();
    let (status, message) = call(
        Method::POST,
        format!("/api/v1/channels/{channel}/messages"),
        &bot,
        Some(json!({ "body": "Supply drop at 2100" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{message}");
    assert_eq!(message["authorId"], bot_id);
    let (_, audit) = call(Method::GET, format!("{base}/audit"), &owner, None).await;
    let entries = audit["items"].as_array().unwrap();
    let kind_of = |action: &str| {
        entries
            .iter()
            .find(|e| e["action"] == action)
            .unwrap_or_else(|| panic!("{action} in {audit}"))["actorKind"]
            .clone()
    };
    assert_eq!(kind_of("bot.add"), "user");
    assert_eq!(kind_of("role.create"), "bot");

    // Bots use the realtime socket; a new token closes it and retires the
    // old one. Others cannot touch the bot.
    let address = serve_app(&h).await;
    let (mut ws, ready) = signed_in_socket(address, &bot).await;
    assert_eq!(ready["userId"], bot_id, "{ready}");
    for (method, path) in [
        (Method::PATCH, format!("/api/v1/bots/{bot_id}")),
        (Method::DELETE, format!("/api/v1/bots/{bot_id}")),
        (Method::POST, format!("/api/v1/bots/{bot_id}/token")),
    ] {
        let body = (method == Method::PATCH).then(|| json!({ "displayName": "Mine" }));
        let (status, error) = call(method, path, &other, body).await;
        assert_error(status, &error, StatusCode::NOT_FOUND, "not_found");
    }
    let (status, renamed) = call(
        Method::PATCH,
        format!("/api/v1/bots/{bot_id}"),
        &owner,
        Some(json!({ "displayName": "Logistics" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["displayName"], "Logistics");
    let (status, renewed) = call(
        Method::POST,
        format!("/api/v1/bots/{bot_id}/token"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renewed}");
    assert_eq!(close_code(&mut ws).await, 4001);
    let (status, _) = call(Method::GET, "/api/v1/auth/me".into(), &bot, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let bot = renewed["token"].as_str().unwrap().to_owned();
    let (status, _) = call(Method::GET, "/api/v1/auth/me".into(), &bot, None).await;
    assert_eq!(status, StatusCode::OK);

    // A bot stops working while its owner is suspended.
    for (state, expected) in [
        ("suspended", StatusCode::UNAUTHORIZED),
        ("active", StatusCode::OK),
    ] {
        sqlx::query("UPDATE users SET status = $2 WHERE id = $1")
            .bind(owner_id)
            .bind(state)
            .execute(&h.pool)
            .await
            .unwrap();
        let (status, _) = call(Method::GET, "/api/v1/auth/me".into(), &bot, None).await;
        assert_eq!(status, expected, "owner {state}");
    }

    // Banned bots cannot be added back.
    let (status, _) = call(
        Method::POST,
        format!("{base}/bans"),
        &owner,
        Some(json!({ "userId": bot_id, "reason": "test" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, error) = call(
        Method::POST,
        format!("{base}/bots"),
        &owner,
        Some(json!({ "botId": bot_id })),
    )
    .await;
    assert_error(status, &error, StatusCode::FORBIDDEN, "banned");

    // Deleting a bot ends its token; its messages stay without an author.
    let (status, _) = call(
        Method::DELETE,
        format!("/api/v1/bots/{bot_id}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(Method::GET, "/api/v1/auth/me".into(), &bot, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (_, page) = call(
        Method::GET,
        format!("/api/v1/channels/{channel}/messages"),
        &owner,
        None,
    )
    .await;
    assert_eq!(page["items"][0]["authorId"], Value::Null);

    // At most 10 bots each.
    for n in 0..10 {
        let (status, body) = call(
            Method::POST,
            "/api/v1/bots".into(),
            &other,
            Some(json!({ "username": format!("{name}_{n}"), "displayName": "Bot" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    let (status, error) = call(
        Method::POST,
        "/api/v1/bots".into(),
        &other,
        Some(json!({ "username": format!("{name}_x"), "displayName": "Bot" })),
    )
    .await;
    assert_error(status, &error, StatusCode::CONFLICT, "conflict");
    let _ = other_id;
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn automations() {
    use muster_server::{automations::run_due, webhooks::deliver::deliver_due};
    let _serial = serial().await;
    let (receiver, hook_url) = Receiver::start().await;
    let mut h = Harness::build_with([127, 0, 1, 94], "", None, |state| {
        state.with_local_outbound().unwrap()
    })
    .await;
    // Runs are instance-wide: start without what a failed run left.
    for query in ["DELETE FROM automations", "DELETE FROM outgoing_webhooks"] {
        sqlx::query(query).execute(&h.pool).await.unwrap();
    }
    let (_, owner) = h.account("au_owner", false).await;
    let (officer_id, officer) = h.account("au_officer", false).await;
    let (member_id, member) = h.account("au_member", false).await;
    let (late_id, late) = h.account("au_late", false).await;
    let owner = h.login(&owner).await;
    let officer = h.login(&officer).await;
    let member = h.login(&member).await;
    let late = h.login(&late).await;
    let id = community(&h, &owner, "Automation Unit").await;
    clear_presets(&h, &owner, &id).await;
    let base = format!("/api/v1/communities/{id}");
    let autos = format!("{base}/automations");
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let join = |token: &str| {
        let (h, base, owner, token) = (&h, base.clone(), owner.clone(), token.to_owned());
        async move {
            let (_, _, invite) = h
                .call(
                    Method::POST,
                    &format!("{base}/invites"),
                    Some(&owner),
                    Some(json!({ "maxUses": 1 })),
                )
                .await;
            let (status, _, body) = h
                .call(
                    Method::POST,
                    "/api/v1/communities/join",
                    Some(&token),
                    Some(json!({ "code": invite["code"] })),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    };
    let make = |path: String, body: Value| {
        let call = &call;
        let owner = owner.clone();
        async move {
            let (status, made) = call(Method::POST, path, &owner, Some(body)).await;
            assert_eq!(status, StatusCode::CREATED, "{made}");
            made["id"].as_str().unwrap().to_owned()
        }
    };
    let role = |name: &'static str, permissions: Value| {
        make(
            format!("{base}/roles"),
            json!({ "name": name, "permissions": permissions }),
        )
    };
    let channel = |kind: &'static str, name: &'static str| {
        make(
            format!("{base}/channels"),
            json!({ "type": kind, "name": name }),
        )
    };
    let roles_of = |user: Uuid| {
        let pool = h.pool.clone();
        async move {
            sqlx::query_scalar::<_, Uuid>(
                "SELECT role_id FROM community_member_roles WHERE user_id = $1",
            )
            .bind(user)
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };
    // New roles start at the bottom, so roles made first outrank the
    // others: command above the officers, the officers above the rest.
    let command = role("Command", json!(["channels.view"])).await;
    let officers = role(
        "Officers",
        json!([
            "community.manage",
            "roles.manage",
            "channels.view",
            "messages.send"
        ]),
    )
    .await;
    let recruit = role("Recruit", json!(["channels.view"])).await;
    let verified = role("Verified", json!(["channels.view"])).await;
    let squad = role("Squad", json!(["channels.view"])).await;
    let welcome = channel("text", "welcome").await;
    let ops = channel("text", "ops").await;
    let news = channel("announcement", "news").await;
    let radio = channel("voice", "radio").await;
    let rules = channel("rules", "rules").await;
    let hook = make(
        format!("{base}/outgoing-webhooks"),
        json!({ "url": hook_url, "events": ["member.left"] }),
    )
    .await;
    join(&officer).await;
    let (status, _) = call(
        Method::PUT,
        format!("{base}/members/{officer_id}/roles/{officers}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Managing needs community.manage; triggers and actions are checked,
    // and so is the creator's own authority over the action.
    join(&member).await;
    let (status, body) = call(Method::GET, autos.clone(), &member, None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (_, others) = ((), community(&h, &owner, "Other Automation Unit").await);
    let (_, other_rules) = call(
        Method::POST,
        format!("/api/v1/communities/{others}/channels"),
        &owner,
        Some(json!({ "type": "rules", "name": "rules" })),
    )
    .await;
    let default_role = role_id(&roles(&h, &owner, &id).await, "everyone");
    let joined = json!({ "type": "member.joined" });
    for (body, field) in [
        (
            json!({ "name": " ", "trigger": joined, "action": { "type": "role.assign", "roleId": recruit } }),
            "name",
        ),
        (
            json!({ "name": "x", "trigger": { "type": "message.created", "words": [] }, "action": { "type": "role.assign", "roleId": recruit } }),
            "trigger.words",
        ),
        (
            json!({ "name": "x", "trigger": { "type": "message.created", "words": ["!!"] }, "action": { "type": "role.assign", "roleId": recruit } }),
            "trigger.words",
        ),
        (
            json!({ "name": "x", "trigger": { "type": "message.created", "words": ["a"], "channelId": radio }, "action": { "type": "role.assign", "roleId": recruit } }),
            "trigger.channelId",
        ),
        (
            json!({ "name": "x", "trigger": { "type": "rules.accepted", "channelId": welcome }, "action": { "type": "role.assign", "roleId": recruit } }),
            "trigger.channelId",
        ),
        (
            json!({ "name": "x", "trigger": { "type": "rules.accepted", "channelId": other_rules["id"] }, "action": { "type": "role.assign", "roleId": recruit } }),
            "trigger.channelId",
        ),
        (
            json!({ "name": "x", "trigger": joined, "action": { "type": "role.assign", "roleId": default_role } }),
            "action.roleId",
        ),
        (
            json!({ "name": "x", "trigger": joined, "action": { "type": "role.assign", "roleId": Uuid::now_v7() } }),
            "action.roleId",
        ),
        (
            json!({ "name": "x", "trigger": joined, "action": { "type": "message.post", "channelId": radio, "body": "hi" } }),
            "action.channelId",
        ),
        (
            json!({ "name": "x", "trigger": joined, "action": { "type": "message.post", "channelId": welcome, "body": " " } }),
            "action.body",
        ),
        (
            json!({ "name": "x", "trigger": joined, "action": { "type": "webhook.send", "webhookId": Uuid::now_v7() } }),
            "action.webhookId",
        ),
    ] {
        let (status, error) = call(Method::POST, autos.clone(), &owner, Some(body)).await;
        assert_error(status, &error, StatusCode::BAD_REQUEST, "validation_failed");
        assert!(error["fields"][field].is_string(), "{field}: {error}");
    }
    // The officer cannot hand out a role at or above their own.
    let (status, error) = call(
        Method::POST,
        autos.clone(),
        &officer,
        Some(json!({ "name": "Promote", "trigger": joined, "action": { "type": "role.assign", "roleId": officers } })),
    )
    .await;
    assert_error(status, &error, StatusCode::FORBIDDEN, "forbidden");
    // Nor post where they may not post themselves.
    let (status, error) = call(
        Method::POST,
        autos.clone(),
        &officer,
        Some(json!({ "name": "News", "trigger": joined,
                     "action": { "type": "message.post", "channelId": news, "body": "hi" } })),
    )
    .await;
    assert_error(status, &error, StatusCode::FORBIDDEN, "forbidden");

    // Joining assigns a role and posts a welcome under the automation's
    // name; a message with the words goes to the webhook. Automation posts
    // trigger nothing.
    let assign = make(
        autos.clone(),
        json!({ "name": "Recruits", "trigger": joined, "action": { "type": "role.assign", "roleId": recruit } }),
    )
    .await;
    let greet = make(
        autos.clone(),
        json!({ "name": "Greeter", "trigger": joined,
                "action": { "type": "message.post", "channelId": welcome, "body": "Welcome {member}!" } }),
    )
    .await;
    let medic = make(
        autos.clone(),
        json!({ "name": "Medic", "trigger": { "type": "message.created", "words": ["need a medic", "welcome"] },
                "action": { "type": "webhook.send", "webhookId": hook } }),
    )
    .await;
    let (_, listed) = call(Method::GET, autos.clone(), &owner, None).await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 3);
    assert_eq!(
        listed["items"][2]["trigger"],
        json!({ "type": "message.created", "channelId": null, "words": ["need a medic", "welcome"] })
    );
    assert_eq!(listed["items"][0]["enabled"], true);
    join(&late).await;
    assert!(
        roles_of(late_id).await.is_empty(),
        "runs happen after commit"
    );
    assert_eq!(run_due(&h.state).await.unwrap(), 2);
    assert_eq!(
        roles_of(late_id).await,
        vec![Uuid::parse_str(&recruit).unwrap()]
    );
    let (_, page) = call(
        Method::GET,
        format!("/api/v1/channels/{welcome}/messages"),
        &member,
        None,
    )
    .await;
    let post = &page["items"][0];
    let late_name: String = sqlx::query_scalar("SELECT username FROM users WHERE id = $1")
        .bind(late_id)
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(post["body"], format!("Welcome @{late_name}!"));
    assert_eq!(post["authorId"], Value::Null);
    assert_eq!(
        post["automation"],
        json!({ "id": greet, "name": "Greeter" })
    );
    assert_eq!(post["webhook"], Value::Null);
    assert_eq!(
        run_due(&h.state).await.unwrap(),
        0,
        "the welcome triggered nothing"
    );
    let (_, audit) = call(Method::GET, format!("{base}/audit"), &owner, None).await;
    let by_automation = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "member.role.add" && e["targetId"] == late_id.to_string())
        .unwrap()
        .clone();
    assert_eq!(by_automation["actorKind"], "automation");
    let (_, runs) = call(Method::GET, format!("{autos}/{assign}/runs"), &owner, None).await;
    assert_eq!(runs["items"][0]["status"], "done");
    assert_eq!(runs["items"][0]["type"], "member.joined");

    for (text, expected) in [("Need a MEDIC at grid 042!", 1), ("medical supplies", 0)] {
        let (status, _) = call(
            Method::POST,
            format!("/api/v1/channels/{welcome}/messages"),
            &member,
            Some(json!({ "body": text })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(run_due(&h.state).await.unwrap(), expected, "{text}");
    }
    assert_eq!(deliver_due(&h.state).await.unwrap(), 1);
    let sent = receiver.take();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1["type"], "message.created");
    assert_eq!(sent[0].1["data"]["body"], "Need a MEDIC at grid 042!");
    assert_eq!(sent[0].1["data"]["authorId"], member_id.to_string());
    let _ = medic;
    // A trigger limited to one channel ignores the others.
    make(
        autos.clone(),
        json!({ "name": "Ops contact", "trigger": { "type": "message.created", "words": ["contact"], "channelId": ops },
                "action": { "type": "webhook.send", "webhookId": hook } }),
    )
    .await;
    for (place, expected) in [(&welcome, 0), (&ops, 1)] {
        let (status, _) = call(
            Method::POST,
            format!("/api/v1/channels/{place}/messages"),
            &member,
            Some(json!({ "body": "contact front" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(run_due(&h.state).await.unwrap(), expected);
    }
    assert_eq!(deliver_due(&h.state).await.unwrap(), 1);
    receiver.take();

    // Forum posts count too: the post that opens a thread, and replies.
    let forum = channel("forum", "requests").await;
    let (status, thread) = call(
        Method::POST,
        format!("/api/v1/channels/{forum}/threads"),
        &member,
        Some(json!({ "title": "Casualty", "body": "need a medic by the bridge" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{thread}");
    assert_eq!(run_due(&h.state).await.unwrap(), 1, "the opening post");
    let (status, _) = call(
        Method::POST,
        format!("/api/v1/threads/{}/posts", thread["id"].as_str().unwrap()),
        &member,
        Some(json!({ "body": "still need a medic" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(run_due(&h.state).await.unwrap(), 1, "the reply");
    assert_eq!(deliver_due(&h.state).await.unwrap(), 2);
    let forwarded = receiver.take();
    assert_eq!(forwarded[0].1["data"]["threadId"], thread["id"]);
    assert_eq!(forwarded[0].1["data"]["channelId"], forum);

    // An automation never acts on what its creator cannot see: an event in
    // a hidden channel is skipped, and hidden channels cannot be chosen.
    let staff = channel("text", "staff").await;
    let (status, body) = call(
        Method::PUT,
        format!("{base}/channels/{staff}/overrides"),
        &owner,
        Some(json!({ "roleId": default_role, "deny": ["channels.view"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, error) = call(
        Method::POST,
        autos.clone(),
        &officer,
        Some(json!({ "name": "Spy", "trigger": { "type": "message.created", "words": ["secret"], "channelId": staff },
                     "action": { "type": "webhook.send", "webhookId": hook } })),
    )
    .await;
    assert_error(status, &error, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, spy) = call(
        Method::POST,
        autos.clone(),
        &officer,
        Some(
            json!({ "name": "Spy", "trigger": { "type": "message.created", "words": ["secret"] },
                     "action": { "type": "webhook.send", "webhookId": hook } }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{spy}");
    let spy = spy["id"].as_str().unwrap().to_owned();
    for (place, text) in [(&staff, "secret plans"), (&welcome, "no secret here")] {
        let (status, _) = call(
            Method::POST,
            format!("/api/v1/channels/{place}/messages"),
            &owner,
            Some(json!({ "body": text })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(run_due(&h.state).await.unwrap(), 1);
    }
    let (_, runs) = call(Method::GET, format!("{autos}/{spy}/runs"), &owner, None).await;
    assert_eq!(runs["items"][0]["status"], "done");
    assert_eq!(runs["items"][1]["status"], "skipped");
    assert_eq!(
        runs["items"][1]["error"],
        "Its creator cannot see the channel this happened in"
    );
    assert_eq!(deliver_due(&h.state).await.unwrap(), 1);
    let forwarded = receiver.take();
    assert_eq!(forwarded.len(), 1);
    assert_eq!(forwarded[0].1["data"]["body"], "no secret here");
    let (status, _) = call(Method::DELETE, format!("{autos}/{spy}"), &owner, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Old events are purged, but not while a run is pending.
    let (status, _) = call(
        Method::POST,
        format!("/api/v1/channels/{ops}/messages"),
        &member,
        Some(json!({ "body": "contact again" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    sqlx::query(
        "UPDATE outbox_events SET created_at = now() - interval '8 days' WHERE community_id = $1",
    )
    .bind(Uuid::parse_str(&id).unwrap())
    .execute(&h.pool)
    .await
    .unwrap();
    muster_server::webhooks::deliver::purge(&h.state)
        .await
        .unwrap();
    assert_eq!(
        run_due(&h.state).await.unwrap(),
        1,
        "the pending run survived"
    );
    assert_eq!(deliver_due(&h.state).await.unwrap(), 1);
    receiver.take();

    // Accepting the rules can trigger too.
    let (status, saved) = call(
        Method::PUT,
        format!("/api/v1/channels/{rules}/page"),
        &owner,
        Some(json!({ "markdown": "Be excellent", "baseRevision": 0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    make(
        autos.clone(),
        json!({ "name": "Verify", "trigger": { "type": "rules.accepted", "channelId": rules },
                "action": { "type": "role.assign", "roleId": verified } }),
    )
    .await;
    let (status, _) = call(
        Method::POST,
        format!("/api/v1/channels/{rules}/page/accept"),
        &member,
        Some(json!({ "revision": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(run_due(&h.state).await.unwrap(), 1);
    assert!(
        roles_of(member_id)
            .await
            .contains(&Uuid::parse_str(&verified).unwrap())
    );
    // Accepting the same revision again triggers nothing.
    let (status, _) = call(
        Method::POST,
        format!("/api/v1/channels/{rules}/page/accept"),
        &member,
        Some(json!({ "revision": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        run_due(&h.state).await.unwrap(),
        0,
        "a re-accept is not an event"
    );

    // An automation acts on its creator's authority: when they lose it, it
    // pauses and says why; a manager can turn it back on as their own.
    let squads = {
        let (status, made) = call(
            Method::POST,
            autos.clone(),
            &officer,
            Some(json!({ "name": "Squads", "trigger": joined, "action": { "type": "role.assign", "roleId": squad } })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        assert_eq!(made["createdBy"], officer_id.to_string());
        made["id"].as_str().unwrap().to_owned()
    };
    let (status, alerts) = call(
        Method::POST,
        autos.clone(),
        &officer,
        Some(json!({ "name": "Alerts", "trigger": joined, "action": { "type": "webhook.send", "webhookId": hook } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{alerts}");
    let alerts = alerts["id"].as_str().unwrap().to_owned();
    for automation in [&assign, &greet] {
        let (status, _) = call(
            Method::PATCH,
            format!("{autos}/{automation}"),
            &owner,
            Some(json!({ "enabled": false })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    let show = |automation: String| {
        let (call, autos, owner) = (&call, autos.clone(), owner.clone());
        async move {
            let (_, shown) = call(Method::GET, autos, &owner, None).await;
            shown["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["id"] == automation)
                .unwrap()
                .clone()
        }
    };
    // A role the creator could not hand out any more pauses it.
    let squad_with = |permissions: Value| {
        call(
            Method::PUT,
            format!("{base}/roles/{squad}"),
            &owner,
            Some(json!({ "name": "Squad", "permissions": permissions })),
        )
    };
    let (status, body) = squad_with(json!(["channels.view", "members.ban"])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = call(Method::POST, format!("{base}/leave"), &late, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    receiver.take();
    join(&late).await;
    assert_eq!(
        run_due(&h.state).await.unwrap(),
        2,
        "turned-off automations are not queued"
    );
    assert!(
        !roles_of(late_id)
            .await
            .contains(&Uuid::parse_str(&squad).unwrap())
    );
    assert_eq!(
        show(squads.clone()).await["pausedReason"],
        "Its creator can no longer assign this role"
    );
    assert_eq!(
        deliver_due(&h.state).await.unwrap(),
        2,
        "the departure and the alert"
    );
    receiver.take();
    let (status, body) = squad_with(json!(["channels.view"])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(
        Method::PATCH,
        format!("{autos}/{squads}"),
        &officer,
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // An event about a member who outranks the creator fails for that
    // member only; the automation keeps running.
    let (status, ranked) = call(
        Method::POST,
        autos.clone(),
        &officer,
        Some(
            json!({ "name": "Rules squad", "trigger": { "type": "rules.accepted" },
                     "action": { "type": "role.assign", "roleId": squad } }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ranked}");
    let ranked = ranked["id"].as_str().unwrap().to_owned();
    let (status, _) = call(
        Method::PUT,
        format!("{base}/members/{member_id}/roles/{command}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, saved) = call(
        Method::PUT,
        format!("/api/v1/channels/{rules}/page"),
        &owner,
        Some(json!({ "markdown": "Be excellent, always", "baseRevision": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, _) = call(
        Method::POST,
        format!("/api/v1/channels/{rules}/page/accept"),
        &member,
        Some(json!({ "revision": 2 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(run_due(&h.state).await.unwrap(), 2);
    let (_, runs) = call(Method::GET, format!("{autos}/{ranked}/runs"), &owner, None).await;
    assert_eq!(runs["items"][0]["status"], "failed");
    assert_eq!(
        runs["items"][0]["error"],
        "The member ranks too high for its creator"
    );
    assert_eq!(show(ranked.clone()).await["enabled"], true);
    let (status, _) = call(Method::DELETE, format!("{autos}/{ranked}"), &owner, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/members/{member_id}/roles/{command}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // Losing their role pauses everything the officer made.
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/members/{officer_id}/roles/{officers}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(Method::POST, format!("{base}/leave"), &late, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    receiver.take();
    join(&late).await;
    assert_eq!(run_due(&h.state).await.unwrap(), 2);
    assert_eq!(
        show(alerts.clone()).await["pausedReason"],
        "Its creator can no longer manage this community's webhooks"
    );
    assert_eq!(
        deliver_due(&h.state).await.unwrap(),
        1,
        "the departure, but no alert"
    );
    assert!(
        !roles_of(late_id)
            .await
            .contains(&Uuid::parse_str(&squad).unwrap())
    );
    let (_, shown) = call(Method::GET, autos.clone(), &owner, None).await;
    let squads_now = shown["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == squads)
        .unwrap()
        .clone();
    assert_eq!(squads_now["enabled"], false);
    assert_eq!(
        squads_now["pausedReason"],
        "Its creator can no longer assign roles here"
    );
    let (_, runs) = call(Method::GET, format!("{autos}/{squads}/runs"), &owner, None).await;
    assert_eq!(runs["items"][0]["status"], "skipped");
    let (status, resumed) = call(
        Method::PATCH,
        format!("{autos}/{squads}"),
        &owner,
        Some(json!({ "enabled": true, "name": "Squad assignment" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resumed}");
    assert_eq!(resumed["enabled"], true);
    assert_eq!(resumed["pausedReason"], Value::Null);
    assert_eq!(resumed["name"], "Squad assignment");
    assert!(resumed["createdBy"] != officer_id.to_string());
    let (status, _) = call(Method::POST, format!("{base}/leave"), &late, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    join(&late).await;
    assert_eq!(run_due(&h.state).await.unwrap(), 1);
    assert!(
        roles_of(late_id)
            .await
            .contains(&Uuid::parse_str(&squad).unwrap())
    );

    // A deleted role pauses its automation at the next run.
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/roles/{squad}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(Method::POST, format!("{base}/leave"), &late, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    join(&late).await;
    assert_eq!(run_due(&h.state).await.unwrap(), 1);
    let (_, shown) = call(Method::GET, autos.clone(), &owner, None).await;
    let squads_now = shown["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == squads)
        .unwrap()
        .clone();
    assert_eq!(squads_now["pausedReason"], "Its role was deleted");

    // Another community's automation is not found here; deleting keeps the
    // automation's posts under its name.
    let elsewhere = format!("/api/v1/communities/{others}/automations/{greet}");
    for (method, path) in [
        (Method::PATCH, elsewhere.clone()),
        (Method::DELETE, elsewhere.clone()),
        (Method::GET, format!("{elsewhere}/runs")),
    ] {
        let body = (method == Method::PATCH).then(|| json!({ "enabled": true }));
        let (status, error) = call(method, path, &owner, body).await;
        assert_error(status, &error, StatusCode::NOT_FOUND, "not_found");
    }
    let (status, _) = call(Method::DELETE, format!("{autos}/{greet}"), &owner, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, page) = call(
        Method::GET,
        format!("/api/v1/channels/{welcome}/messages?limit=100"),
        &member,
        None,
    )
    .await;
    let oldest = page["items"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        oldest["automation"],
        json!({ "id": null, "name": "Greeter" })
    );
    let (_, audit) = call(Method::GET, format!("{base}/audit"), &owner, None).await;
    let actions: Vec<&str> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["action"].as_str())
        .collect();
    for action in [
        "automation.create",
        "automation.update",
        "automation.delete",
    ] {
        assert!(actions.contains(&action), "{action} in {actions:?}");
    }
    let (_, _, capabilities) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert!(
        capabilities["features"]
            .as_array()
            .unwrap()
            .contains(&json!("automations"))
    );
    for query in ["DELETE FROM automations", "DELETE FROM outgoing_webhooks"] {
        sqlx::query(query).execute(&h.pool).await.unwrap();
    }
    h.cleanup().await;
}

/// A run locks the community before its automation, in the order the
/// routes that edit or delete automations take, so the two never deadlock.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn automation_runs_lock_the_community_first() {
    use muster_server::automations::run_due;
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 1, 95]).await;
    sqlx::query("DELETE FROM automations")
        .execute(&h.pool)
        .await
        .unwrap();
    let (_, owner) = h.account("al_owner", false).await;
    let (_, member) = h.account("al_member", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let id = community(&h, &owner, "Lock Unit").await;
    let base = format!("/api/v1/communities/{id}");
    let (_, _, role) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner),
            Some(json!({ "name": "Recruit", "permissions": ["channels.view"] })),
        )
        .await;
    let (status, _, automation) = h
        .call(
            Method::POST,
            &format!("{base}/automations"),
            Some(&owner),
            Some(
                json!({ "name": "Recruits", "trigger": { "type": "member.joined" },
                         "action": { "type": "role.assign", "roleId": role["id"] } }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{automation}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // An edit holds the community, as its permission check does...
    let community_id = Uuid::parse_str(&id).unwrap();
    let mut edit = h.pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM communities WHERE id = $1 FOR UPDATE")
        .bind(community_id)
        .execute(&mut *edit)
        .await
        .unwrap();
    // ...while a run starts, and waits.
    let state = h.state.clone();
    let run = tokio::spawn(async move { run_due(&state).await });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!run.is_finished());
    // The edit can still change the automation: the run holds nothing of it.
    sqlx::query("SET LOCAL lock_timeout = '3s'")
        .execute(&mut *edit)
        .await
        .unwrap();
    sqlx::query("UPDATE automations SET name = 'Renamed' WHERE id = $1")
        .bind(Uuid::parse_str(automation["id"].as_str().unwrap()).unwrap())
        .execute(&mut *edit)
        .await
        .expect("the edit is not blocked by the run");
    edit.commit().await.unwrap();
    assert_eq!(run.await.unwrap().unwrap(), 1);
    // ...and then runs to the end, with no deadlock to abort it.
    let (status, error): (String, Option<String>) =
        sqlx::query_as("SELECT status, error FROM automation_runs WHERE automation_id = $1")
            .bind(Uuid::parse_str(automation["id"].as_str().unwrap()).unwrap())
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!((status.as_str(), error), ("done", None));
    sqlx::query("DELETE FROM automations WHERE community_id = $1")
        .bind(community_id)
        .execute(&h.pool)
        .await
        .unwrap();
    h.cleanup().await;
}

/// UDP ports the tests' media engines use.
const TEST_RTC_PORTS: std::ops::RangeInclusive<u16> = 45200..=45999;

/// A media engine for voice tests, with members connected to it directly
/// over plain RTP, as clients would over WebRTC: `connect` gives a member a
/// receiving transport, `publish` a microphone, and `hears` asks the engine
/// whose consumers run for them.
struct Rig {
    media: Arc<muster_server::media::Media>,
    /// Members the rig connected, to report which the server removed.
    connected: std::sync::Mutex<std::collections::BTreeSet<(String, String)>>,
    /// Each publishing member's sending transport.
    sending: std::sync::Mutex<std::collections::BTreeMap<(String, String), String>>,
}

impl Rig {
    async fn start() -> Self {
        let settings = muster_server::media::Settings::new(
            "127.0.0.1".parse().unwrap(),
            None,
            TEST_RTC_PORTS,
            1,
        )
        .unwrap();
        Self {
            media: Arc::new(muster_server::media::Media::start(settings).await.unwrap()),
            connected: Default::default(),
            sending: Default::default(),
        }
    }

    /// Gives each of `users` a receiving transport in `community`, sending
    /// to a discard port.
    async fn connect(&self, community: &str, users: impl IntoIterator<Item = Uuid>) {
        let id = Uuid::parse_str(community).unwrap();
        for user in users {
            drop(
                self.media
                    .plain_transport(id, user, Some("127.0.0.1:9".parse().unwrap()))
                    .await
                    .unwrap(),
            );
            self.connected
                .lock()
                .unwrap()
                .insert((community.to_owned(), user.to_string()));
        }
    }

    /// Gives each of `users` a microphone in `community`.
    async fn publish(&self, community: &str, users: impl IntoIterator<Item = Uuid>) {
        use muster_server::media::Source;
        let id = Uuid::parse_str(community).unwrap();
        for user in users {
            let transport = self.media.plain_transport(id, user, None).await.unwrap();
            let parameters = serde_json::from_value(opus_parameters(1111)).unwrap();
            self.media
                .produce(
                    Transport::id(&transport),
                    user,
                    Source::Microphone,
                    parameters,
                )
                .await
                .unwrap();
            self.sending.lock().unwrap().insert(
                (community.to_owned(), user.to_string()),
                Transport::id(&transport).to_string(),
            );
            self.connected
                .lock()
                .unwrap()
                .insert((community.to_owned(), user.to_string()));
        }
    }

    /// Closes `user`'s microphone in `community`, as a client stopping it.
    async fn unpublish(&self, community: &str, user: Uuid) {
        let transport = self
            .sending
            .lock()
            .unwrap()
            .remove(&(community.to_owned(), user.to_string()))
            .unwrap();
        self.media
            .close_transport(transport.parse().unwrap(), user)
            .await
            .unwrap();
    }

    /// The speakers `user` hears in `community`, as sorted ids.
    async fn hears(&self, community: &str, user: &Uuid) -> Vec<String> {
        let id = Uuid::parse_str(community).unwrap();
        let mut heard: Vec<String> = self
            .media
            .hearing(id, *user)
            .await
            .iter()
            .map(Uuid::to_string)
            .collect();
        heard.sort();
        heard
    }

    /// Which of `users` hear `speaker` in `community`, sorted.
    async fn audience(
        &self,
        community: &str,
        speaker: Uuid,
        users: impl IntoIterator<Item = Uuid>,
    ) -> Vec<Uuid> {
        let mut heard = Vec::new();
        for user in users {
            if self
                .hears(community, &user)
                .await
                .contains(&speaker.to_string())
            {
                heard.push(user);
            }
        }
        heard.sort();
        heard
    }

    /// The (community, user) pairs the rig connected that the server has
    /// disconnected since the last call, sorted.
    async fn take_removed(&self) -> Vec<(String, String)> {
        let connected: Vec<_> = self.connected.lock().unwrap().iter().cloned().collect();
        let mut removed = Vec::new();
        for (community, user) in connected {
            let members = self
                .media
                .members(Uuid::parse_str(&community).unwrap())
                .await;
            if !members.contains(&Uuid::parse_str(&user).unwrap()) {
                self.connected
                    .lock()
                    .unwrap()
                    .remove(&(community.clone(), user.clone()));
                removed.push((community, user));
            }
        }
        removed
    }
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_removes_who_may_not_connect() {
    use muster_server::voice;
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 97], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (_, admin) = h.account("vr_admin", true).await;
    let admin = h.login(&admin).await;
    let (owner_id, owner) = h.account("vr_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Voice Removal").await;
    let base = format!("/api/v1/communities/{id}");
    let mut people = Vec::new();
    for name in [
        "vr_member",
        "vr_kicked",
        "vr_leaver",
        "vr_demoted",
        "vr_banned",
    ] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [member, kicked, leaver, demoted, banned] = [0, 1, 2, 3, 4].map(|i| people[i].clone());
    let (stranger, _) = h.account("vr_stranger", false).await;
    let ghost = Uuid::now_v7();
    let members = [owner_id, member.0, kicked.0, leaver.0, demoted.0, banned.0];

    // Everyone with media may connect: nobody is removed.
    rig.connect(&id, members).await;
    assert_eq!(voice::reconcile(&h.state).await.unwrap(), 0);
    assert!(rig.take_removed().await.is_empty());
    // Media for someone who was never a member, and for a community that
    // does not exist.
    rig.connect(&id, [stranger]).await;
    rig.connect(&ghost.to_string(), [owner_id]).await;

    // Kicked, left, lost voice.connect, never a member, or in a community
    // that is gone: disconnected.
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/members/{}", kicked.0),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("{base}/leave"),
            Some(&leaver.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, voice_role) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner),
            Some(json!({ "name": "Voice", "permissions": ["voice.connect"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{voice_role}");
    for user in [member.0, banned.0] {
        let (status, _, body) = h
            .call(
                Method::PUT,
                &format!(
                    "{base}/members/{user}/roles/{}",
                    voice_role["id"].as_str().unwrap()
                ),
                Some(&owner),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }
    let everyone = role_id(&roles(&h, &owner, &id).await, "everyone");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/roles/{everyone}"),
            Some(&owner),
            Some(json!({
                "name": "everyone",
                "permissions": ["members.invite", "channels.view", "messages.send"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(voice::reconcile(&h.state).await.unwrap(), 5);
    let mut expected = vec![
        (id.clone(), kicked.0.to_string()),
        (id.clone(), leaver.0.to_string()),
        (id.clone(), demoted.0.to_string()),
        (id.clone(), stranger.to_string()),
        (ghost.to_string(), owner_id.to_string()),
    ];
    expected.sort();
    assert_eq!(rig.take_removed().await, expected);
    assert_eq!(voice::reconcile(&h.state).await.unwrap(), 0);

    // While running, a ban or a suspension removes people without waiting
    // for the next regular pass.
    let task = tokio::spawn(voice::run(h.state.clone()));
    let removed_soon = |expected: Vec<(String, String)>| {
        let rig = &rig;
        async move {
            let mut seen = Vec::new();
            for _ in 0..50 {
                seen.extend(rig.take_removed().await);
                seen.sort();
                if seen == expected {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            panic!("removed {seen:?}, expected {expected:?}");
        }
    };
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("{base}/bans"),
            Some(&owner),
            Some(json!({ "userId": banned.0, "reason": "" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    removed_soon(vec![(id.clone(), banned.0.to_string())]).await;
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/communities/{id}/suspend"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let mut expected = vec![
        (id.clone(), owner_id.to_string()),
        (id.clone(), member.0.to_string()),
    ];
    expected.sort();
    removed_soon(expected).await;
    task.abort();
    h.cleanup().await;
}

/// A client that goes away without leaving (sleep, crash, lost network)
/// loses its media once its last realtime socket has been gone a short
/// while; a page reload, whose new socket comes in time, keeps it.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_media_ends_with_the_last_socket() {
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 118], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (owner_id, owner) = h.account("vls_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Voice Last Socket").await;
    let community_id = Uuid::parse_str(&id).unwrap();
    let address = serve_app(&h).await;
    let in_media = || {
        let media = rig.media.clone();
        async move { media.members(community_id).await.contains(&owner_id) }
    };
    // Past the server's grace for a new socket.
    let wait = || tokio::time::sleep(std::time::Duration::from_secs(12));

    // A reload: the old socket closes and a new one comes at once.
    let (first, _) = signed_in_socket(address, &owner).await;
    rig.connect(&id, [owner_id]).await;
    drop(first);
    let (second, _) = signed_in_socket(address, &owner).await;
    wait().await;
    assert!(in_media().await, "a reload keeps media");

    // Gone for good: media closes.
    drop(second);
    wait().await;
    assert!(!in_media().await, "media outlives the client");
    h.cleanup().await;
}

/// A transport whose client sent its DTLS parameters but never completed
/// ICE is closed after a while; one created and not yet connected (a
/// listener nobody speaks to yet, mediasoup-client connecting lazily) is
/// kept.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_closes_transports_ice_never_connects() {
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 119], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (_, owner) = h.account("vice_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Voice ICE").await;
    let post = |path: &str, body: Value| {
        let (h, token, path) = (&h, owner.clone(), path.to_owned());
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&token), Some(body)).await;
            (status, body)
        }
    };
    let (status, rtp) = post("/api/v1/media/capabilities", json!({ "communityId": id })).await;
    assert_eq!(status, StatusCode::OK, "{rtp}");
    let (status, recv) = post(
        "/api/v1/media/transports",
        json!({ "communityId": id, "direction": "recv", "rtpCapabilities": rtp }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{recv}");
    let (status, send) = post(
        "/api/v1/media/transports",
        json!({ "communityId": id, "direction": "send" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{send}");
    let send_path = format!("/api/v1/media/transports/{}", send["id"].as_str().unwrap());
    let recv_path = format!("/api/v1/media/transports/{}", recv["id"].as_str().unwrap());
    let dtls = json!({
        "dtlsParameters": {
            "role": "client",
            "fingerprints": [{ "algorithm": "sha-256", "value":
                "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99" }]
        }
    });
    let (status, body) = post(&format!("{send_path}/connect"), dtls).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    // Past the server's ICE grace (15 seconds).
    tokio::time::sleep(std::time::Duration::from_secs(17)).await;
    let (status, _, _) = h.call(Method::DELETE, &recv_path, Some(&owner), None).await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "an unconnected transport is kept"
    );
    let (status, _, _) = h.call(Method::DELETE, &send_path, Some(&owner), None).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a connect without ICE is closed"
    );
    h.cleanup().await;
}

/// The next `voice.*` event on `socket`, skipping others (presence).
async fn next_voice_event(socket: &mut Socket) -> Value {
    loop {
        let event = next_event(socket).await;
        if event["type"]
            .as_str()
            .is_some_and(|kind| kind.starts_with("voice."))
        {
            return event;
        }
    }
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_channels() {
    use muster_server::voice;
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 98], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (owner_id, owner) = h.account("vch_owner", false).await;
    let (member_id, member) = h.account("vch_member", false).await;
    let (_, stranger) = h.account("vch_stranger", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let stranger = h.login(&stranger).await;
    let id = community(&h, &owner, "Voice Channels").await;
    let base = format!("/api/v1/communities/{id}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let channel = |kind: &'static str, name: &'static str| {
        let (h, base, owner) = (&h, base.clone(), owner.clone());
        async move {
            let (status, _, made) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(&owner),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{made}");
            made["id"].as_str().unwrap().to_owned()
        }
    };
    let alpha = channel("voice", "Alpha").await;
    let bravo = channel("voice", "Bravo").await;
    let hidden = channel("voice", "Command").await;
    let general = channel("text", "general").await;
    let everyone = role_id(&roles(&h, &owner, &id).await, "everyone");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{hidden}/overrides"),
            Some(&owner),
            Some(json!({ "roleId": everyone, "deny": ["channels.view"] })),
        )
        .await;
    assert!(status.is_success(), "{body}");
    let join = |token: &str, channel: &str| {
        let (h, token, path) = (
            &h,
            token.to_owned(),
            format!("/api/v1/voice/channels/{channel}/join"),
        );
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&token), None).await;
            (status, body)
        }
    };
    let states = |token: &str| {
        let (h, token, path) = (
            &h,
            token.to_owned(),
            format!("/api/v1/voice/communities/{id}/states"),
        );
        async move {
            let (status, _, body) = h.call(Method::GET, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|state| {
                    (
                        state["userId"].as_str().unwrap().to_owned(),
                        state["channelId"].as_str().unwrap().to_owned(),
                    )
                })
                .collect::<Vec<_>>()
        }
    };
    let address = serve_app(&h).await;
    let (mut owner_ws, _) = signed_in_socket(address, &owner).await;
    let (mut member_ws, _) = signed_in_socket(address, &member).await;

    // Only voice channels the caller can view, in their own communities.
    let (status, body) = join(&member, &general).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    for channel in [hidden.clone(), Uuid::now_v7().to_string()] {
        let (status, body) = join(&member, &channel).await;
        assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    }
    let (status, body) = join(&stranger, &alpha).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, _, body) = h
        .call(
            Method::GET,
            &format!("/api/v1/voice/communities/{id}/states"),
            Some(&stranger),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Joining announces it to those who can view the channel; joining
    // another channel moves you.
    let (status, joined) = join(&member, &alpha).await;
    assert_eq!(status, StatusCode::OK, "{joined}");
    assert_eq!(joined["userId"], member_id.to_string());
    assert_eq!(joined["channelId"], alpha);
    assert_eq!(joined["communityId"], id);
    let event = json!({
        "type": "voice.joined", "communityId": id, "channelId": alpha, "userId": member_id,
        "muted": false, "deafened": false
    });
    assert_eq!(next_voice_event(&mut owner_ws).await, event);
    assert_eq!(next_voice_event(&mut member_ws).await, event);
    let (status, _) = join(&member, &bravo).await;
    assert_eq!(status, StatusCode::OK);
    for ws in [&mut owner_ws, &mut member_ws] {
        assert_eq!(
            next_voice_event(ws).await,
            json!({ "type": "voice.left", "communityId": id, "channelId": alpha, "userId": member_id })
        );
        assert_eq!(
            next_voice_event(ws).await,
            json!({ "type": "voice.joined", "communityId": id, "channelId": bravo, "userId": member_id, "muted": false, "deafened": false })
        );
    }

    // A channel the member cannot view: they neither see it listed nor
    // hear of it.
    let (status, _) = join(&owner, &hidden).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        next_voice_event(&mut owner_ws).await,
        json!({ "type": "voice.joined", "communityId": id, "channelId": hidden, "userId": owner_id, "muted": false, "deafened": false })
    );
    let mut all = vec![
        (member_id.to_string(), bravo.clone()),
        (owner_id.to_string(), hidden.clone()),
    ];
    let mut listed = states(&owner).await;
    listed.sort();
    all.sort();
    assert_eq!(listed, all);
    assert_eq!(
        states(&member).await,
        vec![(member_id.to_string(), bravo.clone())]
    );

    // Leaving announces it; leaving again changes nothing.
    let (status, _, _) = h
        .call(Method::POST, "/api/v1/voice/leave", Some(&member), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let event = json!({
        "type": "voice.left", "communityId": id, "channelId": bravo, "userId": member_id
    });
    // The member's next voice event is this one: the owner's join of the
    // hidden channel was never sent to them.
    assert_eq!(next_voice_event(&mut member_ws).await, event);
    assert_eq!(next_voice_event(&mut owner_ws).await, event);
    let (status, _, _) = h
        .call(Method::POST, "/api/v1/voice/leave", Some(&member), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Someone in a channel but not in the community's voice room is taken
    // out, after the grace for connecting.
    let (status, _) = join(&member, &alpha).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        next_voice_event(&mut owner_ws).await["type"],
        "voice.joined"
    );
    rig.connect(&id, [owner_id]).await;
    voice::reconcile(&h.state).await.unwrap();
    assert_eq!(states(&owner).await.len(), 2, "still within the grace");
    // With media, past the grace: stays in the channel.
    rig.connect(&id, [member_id]).await;
    voice::reconcile_with(&h.state, std::time::Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(states(&owner).await.len(), 2, "connected");
    // Their media gone: out of the channel.
    assert!(
        rig.media
            .close_member(Uuid::parse_str(&id).unwrap(), member_id)
            .await
    );
    rig.take_removed().await;
    voice::reconcile_with(&h.state, std::time::Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(
        next_voice_event(&mut owner_ws).await,
        json!({ "type": "voice.left", "communityId": id, "channelId": alpha, "userId": member_id })
    );
    assert_eq!(
        states(&owner).await,
        vec![(owner_id.to_string(), hidden.clone())]
    );
    assert!(rig.take_removed().await.is_empty());
    drop(owner_ws);
    drop(member_ws);
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_routing() {
    use muster_server::voice;
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 99], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (owner_id, owner) = h.account("vro_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Voice Routing").await;
    let base = format!("/api/v1/communities/{id}");
    let mut people = vec![(owner_id, owner.clone())];
    for name in ["vro_alice", "vro_bob", "vro_carol"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [owner, alice, bob, carol] = [0, 1, 2, 3].map(|i| people[i].clone());
    let voice_channel = |name: &'static str| {
        let (h, base, token) = (&h, base.clone(), owner.1.clone());
        async move {
            let (status, _, made) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(&token),
                    Some(json!({ "type": "voice", "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{made}");
            made["id"].as_str().unwrap().to_owned()
        }
    };
    let alpha = voice_channel("Alpha").await;
    let bravo = voice_channel("Bravo").await;
    rig.connect(&id, people.iter().map(|(user, _)| *user)).await;
    rig.publish(&id, people.iter().map(|(user, _)| *user)).await;
    let join = |who: &(Uuid, String), channel: &str| {
        let (h, token, path) = (
            &h,
            who.1.clone(),
            format!("/api/v1/voice/channels/{channel}/join"),
        );
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    };
    let names = |users: &[&Uuid]| {
        let mut names: Vec<String> = users.iter().map(|user| user.to_string()).collect();
        names.sort();
        names
    };
    let sync = || async {
        voice::sync(&h.state, Uuid::parse_str(&id).unwrap())
            .await
            .unwrap()
    };

    // Everyone in a channel hears the others there who may speak, and no
    // one else; cameras are never routed.
    join(&owner, &alpha).await;
    join(&alice, &alpha).await;
    join(&bob, &alpha).await;
    join(&carol, &bravo).await;
    sync().await;
    assert_eq!(rig.hears(&id, &owner.0).await, names(&[&alice.0, &bob.0]));
    assert_eq!(rig.hears(&id, &alice.0).await, names(&[&owner.0, &bob.0]));
    assert_eq!(rig.hears(&id, &bob.0).await, names(&[&owner.0, &alice.0]));
    assert!(rig.hears(&id, &carol.0).await.is_empty());

    // Without voice.speak in a channel, nobody there hears you; you still
    // hear them.
    let (status, _, muted) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner.1),
            Some(json!({ "name": "Muted", "permissions": [] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{muted}");
    let muted = muted["id"].as_str().unwrap().to_owned();
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/members/{}/roles/{muted}", bob.0),
            Some(&owner.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{alpha}/overrides"),
            Some(&owner.1),
            Some(json!({ "roleId": muted, "deny": ["voice.speak"] })),
        )
        .await;
    assert!(status.is_success(), "{body}");
    sync().await;
    assert_eq!(rig.hears(&id, &owner.0).await, names(&[&alice.0]));
    assert_eq!(rig.hears(&id, &alice.0).await, names(&[&owner.0]));
    assert_eq!(rig.hears(&id, &bob.0).await, names(&[&owner.0, &alice.0]));

    // Moving and leaving re-route. (That each listener's consumers are
    // paused before any is resumed is shown with real media by
    // media::tests::route_pauses_before_resuming.)
    join(&carol, &alpha).await;
    sync().await;
    assert_eq!(rig.hears(&id, &carol.0).await, names(&[&owner.0, &alice.0]));
    assert_eq!(rig.hears(&id, &owner.0).await, names(&[&alice.0, &carol.0]));
    let (status, _, _) = h
        .call(Method::POST, "/api/v1/voice/leave", Some(&alice.1), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    sync().await;
    assert!(rig.hears(&id, &alice.0).await.is_empty());
    assert_eq!(rig.hears(&id, &owner.0).await, names(&[&carol.0]));
    assert_eq!(rig.hears(&id, &carol.0).await, names(&[&owner.0]));

    // Carol stops her microphone: nobody hears her, and the next pass
    // forgets the consumers of it.
    rig.unpublish(&id, carol.0).await;
    sync().await;
    assert!(rig.hears(&id, &owner.0).await.is_empty());
    let community_id = Uuid::parse_str(&id).unwrap();
    assert!(
        rig.media
            .consumers(community_id, owner.0)
            .await
            .iter()
            .all(|(speaker, _, _, _)| *speaker != carol.0)
    );
    // A new microphone gets new consumers, and routes as before.
    rig.publish(&id, [carol.0]).await;
    sync().await;
    assert_eq!(rig.hears(&id, &owner.0).await, names(&[&carol.0]));
    // Losing sight of the channel: out of it, and hearing no one there.
    let (status, _, blind) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner.1),
            Some(json!({ "name": "Blind", "permissions": [] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{blind}");
    let blind = blind["id"].as_str().unwrap().to_owned();
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/members/{}/roles/{blind}", carol.0),
            Some(&owner.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{alpha}/overrides"),
            Some(&owner.1),
            Some(json!({ "roleId": blind, "deny": ["channels.view"] })),
        )
        .await;
    assert!(status.is_success(), "{body}");
    sync().await;
    assert!(rig.hears(&id, &carol.0).await.is_empty());
    assert!(rig.hears(&id, &owner.0).await.is_empty());
    let (_, _, listed) = h
        .call(
            Method::GET,
            &format!("/api/v1/voice/communities/{id}/states"),
            Some(&owner.1),
            None,
        )
        .await;
    let mut in_channels: Vec<String> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|state| state["userId"].as_str().unwrap().to_owned())
        .collect();
    in_channels.sort();
    // Bob, muted, is still there; Carol is not.
    assert_eq!(in_channels, names(&[&owner.0, &bob.0]));

    // While running, a permission change re-routes without waiting for the
    // next regular pass: giving Bob his voice back lets the owner hear him.
    let task = tokio::spawn(voice::run(h.state.clone()));
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(rig.hears(&id, &owner.0).await.is_empty());
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{alpha}/overrides"),
            Some(&owner.1),
            Some(json!({ "roleId": muted, "deny": [] })),
        )
        .await;
    assert!(status.is_success(), "{body}");
    for _ in 0..30 {
        if !rig.hears(&id, &owner.0).await.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    task.abort();
    assert_eq!(rig.hears(&id, &owner.0).await, names(&[&bob.0]));

    // Taking it away again: the owner stops hearing him.
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{alpha}/overrides"),
            Some(&owner.1),
            Some(json!({ "roleId": muted, "deny": ["voice.speak"] })),
        )
        .await;
    assert!(status.is_success(), "{body}");
    sync().await;
    assert!(rig.hears(&id, &owner.0).await.is_empty());
    assert!(rig.take_removed().await.is_empty());
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_follows_automation_roles() {
    use muster_server::{automations::run_due, voice};
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 101], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    // Runs are instance-wide: start without what a failed run left.
    sqlx::query("DELETE FROM automations")
        .execute(&h.pool)
        .await
        .unwrap();
    let (owner_id, owner) = h.account("vau_owner", false).await;
    let (recruit_id, recruit) = h.account("vau_recruit", false).await;
    let owner = h.login(&owner).await;
    let recruit = h.login(&recruit).await;
    let id = community(&h, &owner, "Voice Automation").await;
    let base = format!("/api/v1/communities/{id}");
    // Members may not speak until an automation gives them a role that may.
    let everyone = role_id(&roles(&h, &owner, &id).await, "everyone");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/roles/{everyone}"),
            Some(&owner),
            Some(json!({
                "name": "everyone",
                "permissions": ["members.invite", "channels.view", "messages.send", "voice.connect"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, role) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner),
            Some(json!({ "name": "Speaker", "permissions": ["voice.speak"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{role}");
    let (status, _, automation) = h
        .call(
            Method::POST,
            &format!("{base}/automations"),
            Some(&owner),
            Some(
                json!({ "name": "Speakers", "trigger": { "type": "member.joined" },
                         "action": { "type": "role.assign", "roleId": role["id"] } }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{automation}");
    let (_, _, channel) = h
        .call(
            Method::POST,
            &format!("{base}/channels"),
            Some(&owner),
            Some(json!({ "type": "voice", "name": "Ops" })),
        )
        .await;
    let channel = channel["id"].as_str().unwrap().to_owned();
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&recruit),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for token in [&owner, &recruit] {
        let (status, _, body) = h
            .call(
                Method::POST,
                &format!("/api/v1/voice/channels/{channel}/join"),
                Some(token),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    rig.connect(&id, [owner_id, recruit_id]).await;
    rig.publish(&id, [recruit_id]).await;
    let task = tokio::spawn(voice::run(h.state.clone()));
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(
        rig.hears(&id, &owner_id).await.is_empty(),
        "not a speaker yet"
    );

    // The automation gives the role; routing follows without waiting for
    // the next regular pass.
    assert_eq!(run_due(&h.state).await.unwrap(), 1);
    for _ in 0..30 {
        if !rig.hears(&id, &owner_id).await.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    task.abort();
    assert_eq!(
        rig.hears(&id, &owner_id).await,
        vec![recruit_id.to_string()]
    );
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_whisper_and_broadcast() {
    use muster_server::voice;
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 102], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (owner_id, owner) = h.account("vwh_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Voice Whisper").await;
    let base = format!("/api/v1/communities/{id}");
    let mut people = vec![(owner_id, owner.clone())];
    for name in ["vwh_alice", "vwh_bob", "vwh_carol", "vwh_dave"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [owner, alice, bob, carol, dave] = [0, 1, 2, 3, 4].map(|i| people[i].clone());
    let post = |path: String, body: Value| {
        let (h, token) = (&h, owner.1.clone());
        async move {
            let (status, _, made) = h.call(Method::POST, &path, Some(&token), Some(body)).await;
            assert_eq!(status, StatusCode::CREATED, "{made}");
            made["id"].as_str().unwrap().to_owned()
        }
    };
    let platoon = post(format!("{base}/groups"), json!({ "name": "Platoon" })).await;
    let command = post(
        format!("{base}/channels"),
        json!({ "type": "voice", "name": "Command" }),
    )
    .await;
    let squad_a = post(
        format!("{base}/channels"),
        json!({ "type": "voice", "name": "Squad A", "groupId": platoon }),
    )
    .await;
    let squad_b = post(
        format!("{base}/channels"),
        json!({ "type": "voice", "name": "Squad B", "groupId": platoon }),
    )
    .await;
    let text = post(
        format!("{base}/channels"),
        json!({ "type": "text", "name": "orders" }),
    )
    .await;
    let medic = post(
        format!("{base}/roles"),
        json!({ "name": "Medic", "permissions": [] }),
    )
    .await;
    let commander = post(
        format!("{base}/roles"),
        json!({ "name": "Commander", "permissions": ["voice.whisper", "voice.broadcast"] }),
    )
    .await;
    let give = |user: Uuid, role: String| {
        let (h, base, token) = (&h, base.clone(), owner.1.clone());
        async move {
            let (status, _, body) = h
                .call(
                    Method::PUT,
                    &format!("{base}/members/{user}/roles/{role}"),
                    Some(&token),
                    None,
                )
                .await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        }
    };
    give(carol.0, medic.clone()).await;
    give(alice.0, commander.clone()).await;
    for (who, channel) in [
        (&owner, &command),
        (&alice, &command),
        (&bob, &squad_a),
        (&carol, &squad_b),
    ] {
        let (status, _, body) = h
            .call(
                Method::POST,
                &format!("/api/v1/voice/channels/{channel}/join"),
                Some(&who.1),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    rig.connect(&id, people.iter().map(|(user, _)| *user)).await;
    rig.publish(&id, people.iter().map(|(user, _)| *user)).await;
    let community_id = Uuid::parse_str(&id).unwrap();
    let sync = || async { voice::sync(&h.state, community_id).await.unwrap() };
    let transmit = |who: &(Uuid, String), target: Value| {
        let (h, token) = (&h, who.1.clone());
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    "/api/v1/voice/transmit",
                    Some(&token),
                    Some(json!({ "target": target })),
                )
                .await;
            (status, body)
        }
    };
    // Who hears the owner, of everyone else.
    let hearing_owner = || rig.audience(&id, owner.0, [alice.0, bob.0, carol.0, dave.0]);
    let sorted = |mut users: Vec<Uuid>| {
        users.sort();
        users
    };

    // In their own channel, everyone there hears them.
    sync().await;
    assert_eq!(hearing_owner().await, vec![alice.0]);

    // A whisper reaches only its target, wherever they are; the speaker's
    // own channel no longer hears them.
    let (status, body) = transmit(&owner, json!({ "type": "user", "userId": bob.0 })).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    sync().await;
    assert_eq!(hearing_owner().await, vec![bob.0]);
    // A listener in one channel hears another channel's whisper without
    // joining it, and still hears their own channel.
    let (status, _) = transmit(&owner, json!({ "type": "channel", "channelId": squad_b })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    sync().await;
    assert_eq!(hearing_owner().await, vec![carol.0]);
    let (status, _) = transmit(
        &owner,
        json!({ "type": "channels", "channelIds": [squad_a, squad_b] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    sync().await;
    assert_eq!(hearing_owner().await, sorted(vec![bob.0, carol.0]));
    let (status, _) = transmit(&owner, json!({ "type": "role", "roleId": medic })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    sync().await;
    assert_eq!(hearing_owner().await, vec![carol.0]);
    // Commander broadcast: every voice channel of the group.
    let (status, _) = transmit(&owner, json!({ "type": "broadcast", "groupId": platoon })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    sync().await;
    assert_eq!(hearing_owner().await, sorted(vec![bob.0, carol.0]));
    // Dave is in no voice channel: a whisper to him reaches no one.
    let (status, _) = transmit(&owner, json!({ "type": "user", "userId": dave.0 })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    sync().await;
    assert!(hearing_owner().await.is_empty());

    // Releasing the key: back to their own channel.
    let (status, _, _) = h
        .call(
            Method::DELETE,
            "/api/v1/voice/transmit",
            Some(&owner.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    sync().await;
    assert_eq!(hearing_owner().await, vec![alice.0]);

    // Refusals: no voice.whisper where you are, a target out of reach, a
    // bad target, or not in voice at all.
    let (status, body) = transmit(&bob, json!({ "type": "user", "userId": carol.0 })).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    for target in [
        json!({ "type": "channel", "channelId": text }),
        json!({ "type": "channel", "channelId": Uuid::now_v7() }),
        json!({ "type": "user", "userId": Uuid::now_v7() }),
        json!({ "type": "role", "roleId": Uuid::now_v7() }),
        json!({ "type": "broadcast", "groupId": Uuid::now_v7() }),
    ] {
        let (status, body) = transmit(&owner, target.clone()).await;
        assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    }
    let (status, body) = transmit(&owner, json!({ "type": "channels", "channelIds": [] })).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    let (status, _) = transmit(&owner, json!({ "type": "everyone" })).await;
    assert!(status.is_client_error());
    let (status, body) = transmit(&dave, json!({ "type": "user", "userId": bob.0 })).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // Losing the right mid-whisper ends it: Alice's whisper to Bob stops,
    // and her own channel hears her again.
    let (status, body) = transmit(&alice, json!({ "type": "user", "userId": bob.0 })).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    sync().await;
    assert!(rig.hears(&id, &bob.0).await.contains(&alice.0.to_string()));
    assert!(
        !rig.hears(&id, &owner.0)
            .await
            .contains(&alice.0.to_string())
    );
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/members/{}/roles/{commander}", alice.0),
            Some(&owner.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    sync().await;
    assert!(!rig.hears(&id, &bob.0).await.contains(&alice.0.to_string()));
    assert!(
        rig.hears(&id, &owner.0)
            .await
            .contains(&alice.0.to_string())
    );

    // Moving ends a whisper too.
    let (status, _) = transmit(&owner, json!({ "type": "user", "userId": carol.0 })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("/api/v1/voice/channels/{squad_a}/join"),
            Some(&owner.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    sync().await;
    assert_eq!(hearing_owner().await, vec![bob.0]);
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_radio_nets() {
    use muster_server::voice;
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 103], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (owner_id, owner) = h.account("vnet_owner", false).await;
    let owner = h.login(&owner).await;
    let (_, stranger) = h.account("vnet_stranger", false).await;
    let stranger = h.login(&stranger).await;
    let id = community(&h, &owner, "Voice Nets").await;
    let base = format!("/api/v1/communities/{id}");
    let mut people = vec![(owner_id, owner.clone())];
    for name in ["vnet_alice", "vnet_bob", "vnet_carol", "vnet_dave"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [owner, alice, bob, carol, dave] = [0, 1, 2, 3, 4].map(|i| people[i].clone());
    let post = |path: String, body: Value| {
        let (h, token) = (&h, owner.1.clone());
        async move {
            let (status, _, made) = h.call(Method::POST, &path, Some(&token), Some(body)).await;
            assert_eq!(status, StatusCode::CREATED, "{made}");
            made["id"].as_str().unwrap().to_owned()
        }
    };
    let channel = |kind: &'static str, name: &'static str| {
        post(
            format!("{base}/channels"),
            json!({ "type": kind, "name": name }),
        )
    };
    let command = channel("voice", "Command").await;
    let squad_a = channel("voice", "Squad A").await;
    let squad_b = channel("voice", "Squad B").await;
    let net_1 = channel("net", "Net 1").await;
    let net_2 = channel("net", "Net 2").await;
    let command_net = channel("net", "Command Net").await;
    let everyone = role_id(&roles(&h, &owner.1, &id).await, "everyone");
    let override_on = |channel: String, role: String, deny: Value| {
        let (h, base, token) = (&h, base.clone(), owner.1.clone());
        async move {
            let (status, _, body) = h
                .call(
                    Method::PUT,
                    &format!("{base}/channels/{channel}/overrides"),
                    Some(&token),
                    Some(json!({ "roleId": role, "deny": deny })),
                )
                .await;
            assert!(status.is_success(), "{body}");
        }
    };
    override_on(
        command_net.clone(),
        everyone.clone(),
        json!(["channels.view"]),
    )
    .await;
    for (who, channel) in [
        (&owner, &command),
        (&alice, &squad_a),
        (&bob, &squad_b),
        (&carol, &squad_b),
    ] {
        let (status, _, body) = h
            .call(
                Method::POST,
                &format!("/api/v1/voice/channels/{channel}/join"),
                Some(&who.1),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let monitor = |who: &(Uuid, String), net: &str, method: Method| {
        let (h, token, path) = (
            &h,
            who.1.clone(),
            format!("/api/v1/voice/nets/{net}/monitor"),
        );
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), None).await;
            (status, body)
        }
    };
    for (who, net) in [
        (&alice, &net_1),
        (&bob, &net_1),
        (&dave, &net_1),
        (&carol, &net_2),
    ] {
        let (status, body) = monitor(who, net, Method::PUT).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }
    // Twice is fine.
    let (status, _) = monitor(&alice, &net_1, Method::PUT).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    rig.connect(&id, people.iter().map(|(user, _)| *user)).await;
    rig.publish(&id, people.iter().map(|(user, _)| *user)).await;
    let community_id = Uuid::parse_str(&id).unwrap();
    let sync = || async { voice::sync(&h.state, community_id).await.unwrap() };
    let transmit = |who: &(Uuid, String), net: &str| {
        let (h, token, net) = (&h, who.1.clone(), net.to_owned());
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    "/api/v1/voice/transmit",
                    Some(&token),
                    Some(json!({ "target": { "type": "net", "netId": net } })),
                )
                .await;
            (status, body)
        }
    };
    let hearing =
        |speaker: &Uuid| rig.audience(&id, *speaker, [owner.0, alice.0, bob.0, carol.0, dave.0]);
    let sorted = |mut users: Vec<Uuid>| {
        users.sort();
        users
    };

    // On a net: everyone monitoring it and in voice hears, from any channel;
    // Dave monitors but is not in voice.
    let (status, body) = transmit(&owner, &net_1).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    sync().await;
    assert_eq!(hearing(&owner.0).await, sorted(vec![alice.0, bob.0]));
    // Bob on the net: his squad-mate Carol does not hear it (she monitors
    // another net); Alice does.
    let (status, _) = transmit(&bob, &net_1).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    sync().await;
    assert_eq!(hearing(&bob.0).await, vec![alice.0]);
    let (status, _) = transmit(&carol, &net_2).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    sync().await;
    assert!(hearing(&carol.0).await.is_empty(), "nobody else on net 2");

    // Losing net.monitor mid-transmission: Bob stops hearing net 1.
    let (status, _, quiet) = h
        .call(
            Method::POST,
            &format!("{base}/roles"),
            Some(&owner.1),
            Some(json!({ "name": "Radio silence", "permissions": [] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{quiet}");
    let quiet = quiet["id"].as_str().unwrap().to_owned();
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/members/{}/roles/{quiet}", bob.0),
            Some(&owner.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    override_on(net_1.clone(), quiet.clone(), json!(["net.monitor"])).await;
    sync().await;
    assert_eq!(hearing(&owner.0).await, vec![alice.0]);

    // Without net.transmit on a net, no transmitting on it.
    override_on(net_2.clone(), everyone.clone(), json!(["net.transmit"])).await;
    let (status, body) = transmit(&carol, &net_2).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    sync().await;
    assert!(
        rig.hears(&id, &bob.0).await.contains(&carol.0.to_string()),
        "Carol is back in her own channel"
    );

    // Only nets one can see: not a voice channel, a hidden net, or another
    // community's.
    for (who, net) in [(&alice, squad_a.as_str()), (&alice, command_net.as_str())] {
        let (status, body) = monitor(who, net, Method::PUT).await;
        assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
        let (status, body) = transmit(who, net).await;
        assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    }
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("/api/v1/voice/nets/{net_1}/monitor"),
            Some(&stranger),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    // Nets are not joined.
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/voice/channels/{net_1}/join"),
            Some(&alice.1),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");

    // Listing and leaving a net.
    let (status, _, listed) = h
        .call(
            Method::GET,
            "/api/v1/voice/nets/monitoring",
            Some(&alice.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        listed,
        json!({ "items": [{ "communityId": id, "netId": net_1 }] })
    );
    let (status, _) = monitor(&alice, &net_1, Method::DELETE).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = monitor(&alice, &net_1, Method::DELETE).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = transmit(&owner, &net_1).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    sync().await;
    assert!(hearing(&owner.0).await.is_empty());
    h.cleanup().await;
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let at = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[at]
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_moderation() {
    use muster_server::voice;
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 105], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (owner_id, owner) = h.account("vmo_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Voice Moderation").await;
    let base = format!("/api/v1/communities/{id}");
    let mut people = vec![(owner_id, owner.clone())];
    for name in ["vmo_mod", "vmo_alice", "vmo_bob", "vmo_carol"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [owner, moderator, alice, bob, carol] = [0, 1, 2, 3, 4].map(|i| people[i].clone());
    let all_roles = roles(&h, &owner.1, &id).await;
    let (moderator_role, everyone_role) = (
        role_id(&all_roles, "Moderator"),
        role_id(&all_roles, "everyone"),
    );
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/members/{}/roles/{moderator_role}", moderator.0),
            Some(&owner.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let channel = |kind: &'static str, name: &'static str| {
        let (h, base, token) = (&h, base.clone(), owner.1.clone());
        async move {
            let (status, _, made) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(&token),
                    Some(json!({ "type": kind, "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{made}");
            made["id"].as_str().unwrap().to_owned()
        }
    };
    let alpha = channel("voice", "Alpha").await;
    let bravo = channel("voice", "Bravo").await;
    let hidden = channel("voice", "Hidden").await;
    let chat = channel("text", "Chat").await;
    rig.connect(&id, people.iter().map(|(user, _)| *user)).await;
    rig.publish(&id, people.iter().map(|(user, _)| *user)).await;
    let join = |who: &(Uuid, String), channel: &str| {
        let (h, token, path) = (
            &h,
            who.1.clone(),
            format!("/api/v1/voice/channels/{channel}/join"),
        );
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    };
    let names = |users: &[&Uuid]| {
        let mut names: Vec<String> = users.iter().map(|user| user.to_string()).collect();
        names.sort();
        names
    };
    let sync = || async {
        voice::sync(&h.state, Uuid::parse_str(&id).unwrap())
            .await
            .unwrap()
    };
    let member = |user: Uuid| format!("/api/v1/voice/communities/{id}/members/{user}");
    let moderate = |who: &(Uuid, String), body: Value, user: Uuid| {
        let (h, token, path) = (&h, who.1.clone(), member(user));
        async move { h.call(Method::PATCH, &path, Some(&token), Some(body)).await }
    };
    let move_to = |who: &(Uuid, String), user: Uuid, channel: &str| {
        let (h, token, path) = (&h, who.1.clone(), format!("{}/move", member(user)));
        let body = json!({ "channelId": channel });
        async move { h.call(Method::POST, &path, Some(&token), Some(body)).await }
    };
    let state_of = |user: Uuid| {
        let (h, token) = (&h, owner.1.clone());
        let path = format!("/api/v1/voice/communities/{id}/states");
        async move {
            let (status, _, body) = h.call(Method::GET, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["userId"] == user.to_string())
                .cloned()
        }
    };

    join(&moderator, &alpha).await;
    join(&alice, &alpha).await;
    join(&bob, &alpha).await;
    join(&carol, &bravo).await;
    sync().await;
    assert_eq!(
        rig.hears(&id, &alice.0).await,
        names(&[&moderator.0, &bob.0])
    );

    // Muting needs voice.moderate.
    let (status, _, body) = moderate(&alice, json!({ "muted": true }), bob.0).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, body) = moderate(&moderator, json!({}), bob.0).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // Nobody outranks the owner.
    let (status, _, body) = moderate(&moderator, json!({ "muted": true }), owner.0).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // A server-muted member is heard by nobody, and still hears.
    let (status, _, body) = moderate(&moderator, json!({ "muted": true }), bob.0).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "userId": bob.0, "muted": true, "deafened": false })
    );
    sync().await;
    assert_eq!(rig.hears(&id, &alice.0).await, names(&[&moderator.0]));
    assert_eq!(rig.hears(&id, &moderator.0).await, names(&[&alice.0]));
    assert_eq!(
        rig.hears(&id, &bob.0).await,
        names(&[&moderator.0, &alice.0])
    );
    let bob_state = state_of(bob.0).await.unwrap();
    assert_eq!(
        (bob_state["muted"].clone(), bob_state["deafened"].clone()),
        (json!(true), json!(false))
    );
    // Nor can they whisper or use a net around it.
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/voice/transmit",
            Some(&bob.1),
            Some(json!({ "target": { "type": "channel", "channelId": bravo } })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    // The mute outlasts leaving and rejoining voice.
    let (status, _, _) = h
        .call(Method::POST, "/api/v1/voice/leave", Some(&bob.1), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    join(&bob, &alpha).await;
    sync().await;
    assert_eq!(rig.hears(&id, &alice.0).await, names(&[&moderator.0]));

    // A deafened member hears nobody, and is still heard.
    let (status, _, body) = moderate(&moderator, json!({ "deafened": true }), alice.0).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    sync().await;
    assert!(rig.hears(&id, &alice.0).await.is_empty());
    assert_eq!(rig.hears(&id, &moderator.0).await, names(&[&alice.0]));

    // Clearing them restores routing; each field is independent.
    let (status, _, body) = moderate(&moderator, json!({ "muted": false }), bob.0).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, body) = moderate(&moderator, json!({ "deafened": false }), alice.0).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "userId": alice.0, "muted": false, "deafened": false })
    );
    sync().await;
    assert_eq!(
        rig.hears(&id, &alice.0).await,
        names(&[&moderator.0, &bob.0])
    );

    // Moving: to voice channels only, that the member could join.
    let (status, _, body) = move_to(&alice, bob.0, &bravo).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, body) = move_to(&moderator, bob.0, &chat).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, _, body) = move_to(&moderator, owner.0, &bravo).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    for (role, deny, allow) in [
        (&everyone_role, json!(["channels.view"]), json!([])),
        (&moderator_role, json!([]), json!(["channels.view"])),
    ] {
        let (status, _, body) = h
            .call(
                Method::PUT,
                &format!("{base}/channels/{hidden}/overrides"),
                Some(&owner.1),
                Some(json!({ "roleId": role, "deny": deny, "allow": allow })),
            )
            .await;
        assert!(status.is_success(), "{body}");
    }
    let (status, _, body) = move_to(&moderator, bob.0, &hidden).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, _, body) = move_to(&moderator, bob.0, &bravo).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["channelId"], bravo);
    sync().await;
    assert_eq!(rig.hears(&id, &alice.0).await, names(&[&moderator.0]));
    assert_eq!(rig.hears(&id, &carol.0).await, names(&[&bob.0]));
    assert_eq!(state_of(bob.0).await.unwrap()["channelId"], bravo);

    // voice.moderate is per channel: denied in Bravo, they cannot act there.
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{bravo}/overrides"),
            Some(&owner.1),
            Some(json!({ "roleId": moderator_role, "deny": ["voice.moderate"] })),
        )
        .await;
    assert!(status.is_success(), "{body}");
    let (status, _, body) = move_to(&moderator, bob.0, &alpha).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    // Nor move anyone into it.
    let (status, _, body) = move_to(&moderator, alice.0, &bravo).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, body) = moderate(&moderator, json!({ "muted": true }), carol.0).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // A member who moves while a moderator acts is checked where they end
    // up: here Alice moves into Bravo, where the moderator may not mute,
    // after the request has read where she was but before it holds the
    // community lock (an in-flight join holds it shared, as here).
    let mut join_tx = h.state.db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM communities WHERE id = $1 FOR SHARE")
        .bind(Uuid::parse_str(&id).unwrap())
        .execute(&mut *join_tx)
        .await
        .unwrap();
    let race = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        sqlx::query(
            "UPDATE voice_states SET channel_id = $2, joined_at = now() WHERE user_id = $1",
        )
        .bind(alice.0)
        .bind(Uuid::parse_str(&bravo).unwrap())
        .execute(&mut *join_tx)
        .await
        .unwrap();
        join_tx.commit().await.unwrap();
    };
    let ((status, _, body), ()) = tokio::join!(
        moderate(&moderator, json!({ "muted": true }), alice.0),
        race
    );
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, _, body) = moderate(&moderator, json!({ "muted": true }), alice.0).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(state_of(alice.0).await.unwrap()["muted"], false);
    join(&alice, &alpha).await;

    // Disconnecting takes a member out of voice; again is a no-op.
    let disconnect = |who: &(Uuid, String), user: Uuid| {
        let (h, token, path) = (&h, who.1.clone(), format!("{}/disconnect", member(user)));
        async move { h.call(Method::POST, &path, Some(&token), None).await.0 }
    };
    assert_eq!(disconnect(&alice, bob.0).await, StatusCode::FORBIDDEN);
    assert_eq!(disconnect(&owner, carol.0).await, StatusCode::NO_CONTENT);
    assert!(state_of(carol.0).await.is_none());
    assert_eq!(disconnect(&owner, carol.0).await, StatusCode::NO_CONTENT);
    sync().await;
    assert!(rig.hears(&id, &bob.0).await.is_empty());

    // Every action is in the audit log.
    let (_, _, audit) = h
        .call(
            Method::GET,
            &format!("{base}/audit?limit=100"),
            Some(&owner.1),
            None,
        )
        .await;
    let actions: Vec<_> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["action"].as_str().unwrap())
        .collect();
    for action in [
        "voice.mute",
        "voice.unmute",
        "voice.deafen",
        "voice.undeafen",
        "voice.move",
        "voice.disconnect",
    ] {
        assert!(actions.contains(&action), "{action} in {actions:?}");
    }

    // Mute and deafen go with the membership.
    let (status, _, body) = moderate(&owner, json!({ "muted": true }), alice.0).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/members/{}", alice.0),
            Some(&owner.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM voice_moderation WHERE user_id = $1")
        .bind(alice.0)
        .fetch_one(&h.state.db)
        .await
        .unwrap();
    assert_eq!(left, 0);
    h.cleanup().await;
}

/// One packet received: when, and the sender's own sequence number, which
/// it puts at the end of each payload (the SFU rewrites the header's).
type Arrival = (std::time::Instant, u16);

/// RTP packets with `ssrc` arriving on `socket`, by arrival time, until
/// the task is aborted. Others (mediasoup's probes, RTCP) are skipped.
fn arrivals(
    socket: tokio::net::UdpSocket,
    ssrc: u32,
) -> (
    Arc<std::sync::Mutex<Vec<Arrival>>>,
    tokio::task::JoinHandle<()>,
) {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let task = tokio::spawn({
        let seen = seen.clone();
        async move {
            let mut buffer = [0_u8; 1500];
            while let Ok(len) = socket.recv(&mut buffer).await {
                if len >= 14 && buffer[8..12] == ssrc.to_be_bytes() {
                    // Without any padding (its length is the last byte).
                    let padding = if buffer[0] & 0x20 != 0 {
                        usize::from(buffer[len - 1])
                    } else {
                        0
                    };
                    let end = len - padding;
                    let seq = u16::from_be_bytes([buffer[end - 2], buffer[end - 1]]);
                    seen.lock().unwrap().push((std::time::Instant::now(), seq));
                }
            }
        }
    });
    (seen, task)
}

/// The proof of concept's measurement, on Muster's own media engine with
/// real Opus RTP: how long a push-to-talk whisper takes to reach its
/// target, how long its release takes to cut the target off and give the
/// speaker's channel back, and that nobody else ever receives a packet of
/// it. `MUSTER_TEST_ROUNDS` (default 20) and `MUSTER_TEST_HOLD_MS` (300)
/// shape it. Prints the results.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_measure_routing() {
    use muster_server::{media::Source, voice};
    use std::time::{Duration, Instant};
    let rounds: usize = std::env::var("MUSTER_TEST_ROUNDS")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(20);
    assert!(rounds > 0, "MUSTER_TEST_ROUNDS must be at least 1");
    // How long the key is held, and released, in each round.
    let hold = Duration::from_millis(
        std::env::var("MUSTER_TEST_HOLD_MS")
            .ok()
            .and_then(|hold| hold.parse().ok())
            .unwrap_or(300),
    );
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 104], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;

    let (commander, owner) = h.account("vm_commander", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Voice Measure").await;
    let community_id = Uuid::parse_str(&id).unwrap();
    let base = format!("/api/v1/communities/{id}");
    let mut people = Vec::new();
    for name in ["vm_staff", "vm_alpha", "vm_bravo"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [staff, alpha, bravo] = [0, 1, 2].map(|i| people[i].clone());
    let make = |name: &'static str| {
        let (h, base, owner) = (&h, base.clone(), owner.clone());
        async move {
            let (_, _, made) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(&owner),
                    Some(json!({ "type": "voice", "name": name })),
                )
                .await;
            made["id"].as_str().unwrap().to_owned()
        }
    };
    let command = make("Command").await;
    let squad_a = make("Squad A").await;
    let squad_b = make("Squad B").await;
    for (token, channel) in [
        (&owner, &command),
        (&staff.1, &command),
        (&alpha.1, &squad_a),
        (&bravo.1, &squad_b),
    ] {
        let (status, _, body) = h
            .call(
                Method::POST,
                &format!("/api/v1/voice/channels/{channel}/join"),
                Some(token),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    // Listeners receive on their own UDP sockets; the commander sends a
    // steady 20 ms Opus stream.
    let ip: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    let mut sockets = Vec::new();
    for user in [staff.0, alpha.0, bravo.0] {
        let socket = tokio::net::UdpSocket::bind((ip, 0)).await.unwrap();
        drop(
            rig.media
                .plain_transport(community_id, user, Some(socket.local_addr().unwrap()))
                .await
                .unwrap(),
        );
        sockets.push(socket);
    }
    let started = Instant::now();
    let send = rig
        .media
        .plain_transport(community_id, commander, None)
        .await
        .unwrap();
    let target = std::net::SocketAddr::new(ip, send.tuple().local_port());
    rig.media
        .produce(
            Transport::id(&send),
            commander,
            Source::Microphone,
            serde_json::from_value(opus_parameters(1111)).unwrap(),
        )
        .await
        .unwrap();
    voice::sync(&h.state, community_id).await.unwrap();
    let sender = tokio::spawn(async move {
        let socket = tokio::net::UdpSocket::bind((ip, 0)).await.unwrap();
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        let mut seq = 0_u16;
        loop {
            tick.tick().await;
            seq = seq.wrapping_add(1);
            let mut packet = vec![0x80, 111];
            packet.extend_from_slice(&seq.to_be_bytes());
            packet.extend_from_slice(&(u32::from(seq) * 960).to_be_bytes());
            packet.extend_from_slice(&1111_u32.to_be_bytes());
            packet.extend_from_slice(&[0xf8, 0xff, 0xfe]);
            packet.extend_from_slice(&seq.to_be_bytes());
            socket.send_to(&packet, target).await.unwrap();
        }
    });
    // Every listener has a consumer of the commander, even bravo, whose is
    // never resumed.
    let mut tasks = Vec::new();
    let mut heard = Vec::new();
    for (user, socket) in [staff.0, alpha.0, bravo.0].into_iter().zip(sockets) {
        let consumers = rig.media.consumers(community_id, user).await;
        let (_, _, consumer, _) = consumers
            .iter()
            .find(|(speaker, _, _, _)| *speaker == commander)
            .expect("a consumer of the commander");
        let ssrc = consumer.rtp_parameters.encodings[0].ssrc.unwrap();
        let (seen, task) = arrivals(socket, ssrc);
        heard.push(seen);
        tasks.push(task);
    }
    let [in_command, in_alpha, in_bravo] = [0, 1, 2].map(|i| heard[i].clone());
    let first_after = |seen: &Arc<std::sync::Mutex<Vec<Arrival>>>, after: Instant| {
        seen.lock()
            .unwrap()
            .iter()
            .copied()
            .find(|(at, _)| *at >= after)
    };
    let wait_for = |seen: Arc<std::sync::Mutex<Vec<Arrival>>>, after: Instant| async move {
        for _ in 0..500 {
            if let Some(arrival) = first_after(&seen, after) {
                return arrival;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("nothing received");
    };
    let (first, _) = wait_for(in_command.clone(), started).await;
    eprintln!(
        "transport to heard in own channel (produce, route, first packet): {} ms",
        (first - started).as_millis()
    );

    let mut press = Vec::new();
    let mut release = Vec::new();
    let mut cut = Vec::new();
    for _ in 0..rounds {
        // Key down: whisper to Alpha.
        let t0 = Instant::now();
        let (status, _, _) = h
            .call(
                Method::POST,
                "/api/v1/voice/transmit",
                Some(&owner),
                Some(json!({ "target": { "type": "user", "userId": alpha.0 } })),
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (at, _) = wait_for(in_alpha.clone(), t0).await;
        press.push((at - t0).as_secs_f64() * 1000.0);
        tokio::time::sleep(hold).await;
        // The Command channel was cut off for the whisper.
        let quiet = Instant::now() - hold / 2;
        assert!(
            first_after(&in_command, quiet).is_none(),
            "Command heard a whisper"
        );
        // Key up: back to the Command channel; Alpha stops.
        let t1 = Instant::now();
        let (status, _, _) = h
            .call(Method::DELETE, "/api/v1/voice/transmit", Some(&owner), None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (back, resumed_at) = wait_for(in_command.clone(), t1).await;
        release.push((back - t1).as_secs_f64() * 1000.0);
        tokio::time::sleep(hold).await;
        // Alpha is cut before the channel resumes, however long that took
        // or however late a packet is read: by the sender's own numbering,
        // the last packet Alpha got was sent before the first one the
        // channel got again; and nothing reached Alpha since.
        let (last, cut_at) = in_alpha.lock().unwrap().last().copied().unwrap();
        assert!(
            (resumed_at.wrapping_sub(cut_at) as i16) > 0
                && first_after(&in_alpha, Instant::now() - hold / 2).is_none(),
            "Alpha still hears after release (packet {cut_at}; the channel resumed at {resumed_at})"
        );
        cut.push(last.saturating_duration_since(t1).as_secs_f64() * 1000.0);
    }
    sender.abort();
    for task in tasks {
        task.abort();
    }

    // Bravo was never the target: not one packet, not even briefly.
    assert!(
        in_bravo.lock().unwrap().is_empty(),
        "a whisper leaked to Bravo"
    );
    for (name, samples) in [
        ("key down → whisper target receiving", &mut press),
        ("key up → own channel receiving again", &mut release),
        ("key up → whisper target's last packet", &mut cut),
    ] {
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "{name}: n={} p50={:.0} ms p95={:.0} ms max={:.0} ms",
            samples.len(),
            percentile(samples, 0.5),
            percentile(samples, 0.95),
            samples[samples.len() - 1],
        );
    }
    h.cleanup().await;
}

/// Opus RTP parameters as a browser's mediasoup-client sends them, with an
/// empty CNAME as Chrome leaves it.
/// VP8 for a plain RTP sender: a camera or screen in tests.
fn vp8_parameters(ssrc: u32) -> Value {
    json!({
        "mid": "1",
        "codecs": [{
            "mimeType": "video/VP8", "payloadType": 96, "clockRate": 90000,
            "parameters": {},
            "rtcpFeedback": [{ "type": "nack", "parameter": "" }]
        }],
        "headerExtensions": [],
        "encodings": [{ "ssrc": ssrc }],
        "rtcp": { "cname": "", "reducedSize": true }
    })
}

fn opus_parameters(ssrc: u32) -> Value {
    json!({
        "mid": "0",
        "codecs": [{
            "mimeType": "audio/opus", "payloadType": 111, "clockRate": 48000, "channels": 2,
            "parameters": { "minptime": 10, "useinbandfec": 1 },
            "rtcpFeedback": [{ "type": "transport-cc", "parameter": "" }]
        }],
        "headerExtensions": [],
        "encodings": [{ "ssrc": ssrc, "dtx": false }],
        "rtcp": { "cname": "", "reducedSize": true }
    })
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn media_signalling() {
    use muster_server::media::{self, Media, Settings};
    let _serial = serial().await;

    // Off: not advertised, reported off, and the endpoints refuse.
    let off = Harness::new([127, 0, 4, 20]).await;
    let (_, _, caps) = off.call(Method::GET, "/api/capabilities", None, None).await;
    assert!(
        !caps["features"]
            .as_array()
            .unwrap()
            .contains(&json!("media.webrtc"))
    );
    let (_, _, ready) = off.call(Method::GET, "/health/ready", None, None).await;
    assert_eq!(ready["media"], "off");
    let (status, _, body) = off
        .call(
            Method::DELETE,
            &format!("/api/v1/media/transports/{}", Uuid::now_v7()),
            None,
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::UNAUTHORIZED, "unauthorized");
    off.cleanup().await;

    let settings = Settings::new("127.0.0.1".parse().unwrap(), None, 45100..=45199, 1).unwrap();
    let media = Arc::new(Media::start(settings).await.unwrap());
    let engine = media.clone();
    let mut h = Harness::build_with([127, 0, 4, 21], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (_, owner) = h.account("md_owner", false).await;
    let (member_id, member) = h.account("md_member", false).await;
    let (_, stranger) = h.account("md_stranger", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let stranger = h.login(&stranger).await;
    let id = community(&h, &owner, "Media Unit").await;
    let base = format!("/api/v1/communities/{id}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let post = |token: &str, path: String, body: Value| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&token), Some(body)).await;
            (status, body)
        }
    };

    let (_, _, caps) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert!(
        caps["features"]
            .as_array()
            .unwrap()
            .contains(&json!("media.webrtc"))
    );
    let (_, _, ready) = h.call(Method::GET, "/health/ready", None, None).await;
    assert_eq!(ready["media"], "ok");
    // OBS ingest is the owner's opt-in, off here.
    assert!(
        !caps["features"]
            .as_array()
            .unwrap()
            .contains(&json!("media.whip"))
    );
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/media/communities/{id}/ingest"),
            Some(&member),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "ingest_disabled");

    // The router's capabilities, with Opus asking for in-band FEC and the
    // video codecs to come.
    let (status, rtp) = post(
        &member,
        "/api/v1/media/capabilities".into(),
        json!({ "communityId": id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rtp}");
    let mimes: Vec<&str> = rtp["codecs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|codec| codec["mimeType"].as_str())
        .collect();
    for mime in ["audio/opus", "video/VP8", "video/H264", "video/AV1"] {
        assert!(mimes.contains(&mime), "{mime} in {mimes:?}");
    }
    let opus = rtp["codecs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|codec| codec["mimeType"] == "audio/opus")
        .unwrap();
    assert_eq!(opus["parameters"]["useinbandfec"], 1);

    // Strangers and unknown communities look the same.
    for community in [id.clone(), Uuid::now_v7().to_string()] {
        for (path, body) in [
            ("capabilities", json!({ "communityId": community })),
            (
                "transports",
                json!({ "communityId": community, "direction": "send" }),
            ),
        ] {
            let (status, body) = post(&stranger, format!("/api/v1/media/{path}"), body).await;
            assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
        }
    }

    // Transports: a receiving one needs the client's capabilities, a
    // sending one takes none.
    let transports = "/api/v1/media/transports".to_string();
    let (status, body) = post(
        &member,
        transports.clone(),
        json!({ "communityId": id, "direction": "recv" }),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, body) = post(
        &member,
        transports.clone(),
        json!({ "communityId": id, "direction": "send", "rtpCapabilities": rtp }),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, recv) = post(
        &member,
        transports.clone(),
        json!({ "communityId": id, "direction": "recv", "rtpCapabilities": rtp }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{recv}");
    let (status, send) = post(
        &member,
        transports.clone(),
        json!({ "communityId": id, "direction": "send" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{send}");
    assert_eq!(send["direction"], "send");
    let candidate = &send["iceCandidates"][0];
    assert_eq!(candidate["address"], "127.0.0.1");
    assert!((45100..=45199).contains(&candidate["port"].as_u64().unwrap()));
    assert!(send["iceParameters"]["usernameFragment"].is_string());
    assert!(
        !send["dtlsParameters"]["fingerprints"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let send_path = format!("{transports}/{}", send["id"].as_str().unwrap());
    let recv_path = format!("{transports}/{}", recv["id"].as_str().unwrap());

    // Only the microphone, as audio, on a sending transport, once.
    let produce =
        |token: &str, path: &str, body: Value| post(token, format!("{path}/produce"), body);
    let (status, body) = produce(
        &member,
        &send_path,
        json!({ "kind": "video", "source": "microphone", "rtpParameters": opus_parameters(1) }),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, _) = produce(
        &member,
        &send_path,
        json!({ "kind": "video", "source": "hologram", "rtpParameters": opus_parameters(1) }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // H.264 is one stream: mediasoup cannot switch its simulcast layers.
    let (status, body) = produce(
        &member,
        &send_path,
        json!({ "kind": "video", "source": "camera", "rtpParameters": {
            "mid": "1",
            "codecs": [{
                "mimeType": "video/H264", "payloadType": 108, "clockRate": 90000,
                "parameters": { "packetization-mode": 1, "profile-level-id": "42e01f" },
                "rtcpFeedback": []
            }],
            "headerExtensions": [],
            "encodings": [{ "rid": "q" }, { "rid": "h" }, { "rid": "f" }],
            "rtcp": { "cname": "", "reducedSize": true }
        } }),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body.to_string().contains("simulcast is VP8"), "{body}");
    let (status, body) = produce(
        &member,
        &recv_path,
        json!({ "kind": "audio", "source": "microphone", "rtpParameters": opus_parameters(1) }),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, body) = produce(
        &member,
        &send_path,
        json!({ "kind": "audio", "source": "microphone", "rtpParameters": { "codecs": [] } }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, produced) = produce(
        &member,
        &send_path,
        json!({ "kind": "audio", "source": "microphone", "rtpParameters": opus_parameters(1) }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{produced}");
    assert!(produced["id"].is_string());
    let (status, body) = produce(
        &member,
        &send_path,
        json!({ "kind": "audio", "source": "microphone", "rtpParameters": opus_parameters(2) }),
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // DTLS parameters are taken once.
    let dtls = json!({
        "dtlsParameters": {
            "role": "client",
            "fingerprints": [{ "algorithm": "sha-256", "value":
                "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99" }]
        }
    });
    let (status, body) = post(&member, format!("{send_path}/connect"), dtls.clone()).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = post(&member, format!("{send_path}/connect"), dtls.clone()).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "media_rejected");

    // Another member's transports look absent.
    let (status, body) = post(&owner, format!("{recv_path}/connect"), dtls.clone()).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = produce(
        &owner,
        &send_path,
        json!({ "kind": "audio", "source": "microphone", "rtpParameters": opus_parameters(3) }),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, _, body) = h.call(Method::DELETE, &recv_path, Some(&owner), None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Without voice.connect, a member can neither connect nor produce.
    let everyone = role_id(&roles(&h, &owner, &id).await, "everyone");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/roles/{everyone}"),
            Some(&owner),
            Some(json!({
                "name": "everyone",
                "permissions": ["members.invite", "channels.view", "messages.send"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = post(&member, format!("{recv_path}/connect"), dtls).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = post(
        &member,
        transports.clone(),
        json!({ "communityId": id, "direction": "send" }),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    // Closing: once.
    let (status, _, _) = h
        .call(Method::DELETE, &recv_path, Some(&member), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, body) = h
        .call(Method::DELETE, &recv_path, Some(&member), None)
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Transports already made do not outlive the right to connect: the
    // check closes the member's sending transport, and only theirs.
    let owners_transport = post(
        &owner,
        transports.clone(),
        json!({ "communityId": id, "direction": "send" }),
    )
    .await;
    assert_eq!(
        owners_transport.0,
        StatusCode::CREATED,
        "{}",
        owners_transport.1
    );
    assert_eq!(media::revoke(&h.state).await.unwrap(), 1);
    let (status, _, body) = h
        .call(Method::DELETE, &send_path, Some(&member), None)
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    assert_eq!(media::revoke(&h.state).await.unwrap(), 0);
    let owners_path = format!(
        "/api/v1/media/transports/{}",
        owners_transport.1["id"].as_str().unwrap()
    );

    // While running, a kick closes them at once.
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/roles/{everyone}"),
            Some(&owner),
            Some(json!({
                "name": "everyone",
                "permissions": ["members.invite", "channels.view", "messages.send", "voice.connect"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = post(
        &member,
        transports.clone(),
        json!({ "communityId": id, "direction": "send" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let kicked_path = format!("/api/v1/media/transports/{}", body["id"].as_str().unwrap());
    let task = tokio::spawn(muster_server::voice::run(h.state.clone()));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/members/{member_id}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // Watched without checking: well inside the regular 15 s interval.
    let community_id = Uuid::parse_str(&id).unwrap();
    let mut closed = false;
    for _ in 0..30 {
        if !engine.members(community_id).await.contains(&member_id) {
            closed = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    task.abort();
    assert!(closed, "the kicked member's transport stayed open");
    let (status, _, body) = h
        .call(Method::DELETE, &kicked_path, Some(&member), None)
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, _, _) = h
        .call(Method::DELETE, &owners_path, Some(&owner), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    h.cleanup().await;
}

/// Consumers reveal no one in a channel their listener cannot see (Graphify
/// on #86): a listener is given, ahead of time, consumers only of speakers
/// in channels they can view, gets a whisperer's consumer when the whisper
/// first reaches them (and keeps it), and loses a consumer that never ran
/// once its speaker moves out of sight.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_consumers_follow_visibility() {
    use muster_server::voice;
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 106], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (owner_id, owner) = h.account("vcv_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Voice Visibility").await;
    let base = format!("/api/v1/communities/{id}");
    let mut people = vec![(owner_id, owner.clone())];
    for name in ["vcv_alice", "vcv_bob"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [owner, alice, bob] = [0, 1, 2].map(|i| people[i].clone());
    let channel = |name: &str| {
        let (h, base, token) = (&h, base.clone(), owner.1.clone());
        let name = name.to_owned();
        async move {
            let (status, _, made) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(&token),
                    Some(json!({ "type": "voice", "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{made}");
            made["id"].as_str().unwrap().to_owned()
        }
    };
    let lobby = channel("Lobby").await;
    let hidden = channel("Staff").await;
    // Staff is hidden from everyone but Alice (and the owner).
    let everyone = role_id(&roles(&h, &owner.1, &id).await, "everyone");
    for change in [
        json!({ "roleId": everyone, "deny": ["channels.view"] }),
        json!({ "userId": alice.0, "allow": ["channels.view"] }),
    ] {
        let (status, _, body) = h
            .call(
                Method::PUT,
                &format!("{base}/channels/{hidden}/overrides"),
                Some(&owner.1),
                Some(change),
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }
    let join = |who: &(Uuid, String), channel: &str| {
        let (h, token) = (&h, who.1.clone());
        let path = format!("/api/v1/voice/channels/{channel}/join");
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    };
    join(&owner, &hidden).await;
    join(&alice, &hidden).await;
    join(&bob, &lobby).await;
    rig.connect(&id, people.iter().map(|(user, _)| *user)).await;
    rig.publish(&id, people.iter().map(|(user, _)| *user)).await;
    let community_id = Uuid::parse_str(&id).unwrap();
    let sync = || async { voice::sync(&h.state, community_id).await.unwrap() };
    // Whose microphone each listener has a consumer of, as the reconnect
    // endpoint would list them.
    let consumers_of = |listener: Uuid| {
        let media = rig.media.clone();
        async move {
            let mut speakers: Vec<Uuid> = media
                .consumers(community_id, listener)
                .await
                .into_iter()
                .map(|(speaker, _, _, _)| speaker)
                .collect();
            speakers.sort();
            speakers
        }
    };
    let sorted = |mut users: Vec<Uuid>| {
        users.sort();
        users
    };
    sync().await;

    // Bob cannot see Staff: nothing of the owner's or Alice's microphone.
    assert!(consumers_of(bob.0).await.is_empty());
    // Those who can see where a speaker is have their consumer ready.
    assert_eq!(consumers_of(owner.0).await, sorted(vec![alice.0, bob.0]));
    assert_eq!(consumers_of(alice.0).await, sorted(vec![owner.0, bob.0]));

    // A whisper from the owner reaches Bob: his consumer is made and runs.
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/voice/transmit",
            Some(&owner.1),
            Some(json!({ "target": { "type": "user", "userId": bob.0 } })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    sync().await;
    assert_eq!(consumers_of(bob.0).await, vec![owner.0]);
    assert_eq!(rig.hears(&id, &bob.0).await, vec![owner.0.to_string()]);

    // Released: Bob keeps the consumer, paused, for the next whisper.
    let (status, _, _) = h
        .call(
            Method::DELETE,
            "/api/v1/voice/transmit",
            Some(&owner.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    sync().await;
    assert_eq!(consumers_of(bob.0).await, vec![owner.0]);
    assert!(rig.hears(&id, &bob.0).await.is_empty());

    // Alice may not speak in the Lobby, but there she is in Bob's sight:
    // her consumer is made for him, and never runs.
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{lobby}/overrides"),
            Some(&owner.1),
            Some(json!({ "userId": alice.0, "deny": ["voice.speak"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    join(&alice, &lobby).await;
    sync().await;
    assert_eq!(consumers_of(bob.0).await, sorted(vec![owner.0, alice.0]));
    assert!(rig.hears(&id, &bob.0).await.is_empty());
    // Back out of his sight: a consumer that never ran is closed.
    join(&alice, &hidden).await;
    sync().await;
    assert_eq!(consumers_of(bob.0).await, vec![owner.0]);
    h.cleanup().await;
}

/// Deleting a category or a group, moving or deleting a channel, and handing
/// over ownership reach voice at once, not at the next regular pass.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_follows_structure_changes_at_once() {
    use muster_server::voice;
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 202], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (_, admin) = h.account("vsc_admin", true).await;
    let admin = h.login(&admin).await;
    let (owner_id, owner) = h.account("vsc_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Voice Structure").await;
    let base = format!("/api/v1/communities/{id}");
    let mut people = vec![(owner_id, owner.clone())];
    for name in ["vsc_alice", "vsc_bob"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [owner, alice, bob] = [0, 1, 2].map(|i| people[i].clone());
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let made = |path: String, body: Value| {
        let fetch = call(Method::POST, path, &owner.1, Some(body));
        async move {
            let (status, body) = fetch.await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body["id"].as_str().unwrap().to_owned()
        }
    };
    let everyone = role_id(&roles(&h, &owner.1, &id).await, "everyone");
    let hide = |category: String| {
        let fetch = call(
            Method::PUT,
            format!("{base}/categories/{category}/overrides"),
            &owner.1,
            Some(json!({ "roleId": everyone, "deny": ["channels.view"] })),
        );
        async move { assert_eq!(fetch.await.0, StatusCode::NO_CONTENT) }
    };
    let hidden = made(format!("{base}/categories"), json!({ "name": "Hidden" })).await;
    hide(hidden.clone()).await;
    let lobby = made(
        format!("{base}/channels"),
        json!({ "type": "voice", "name": "Lobby" }),
    )
    .await;
    let ops = made(
        format!("{base}/channels"),
        json!({ "type": "voice", "name": "Ops", "categoryId": hidden }),
    )
    .await;
    let (status, _) = call(
        Method::PUT,
        format!("{base}/channels/{ops}/overrides"),
        &owner.1,
        Some(json!({ "userId": alice.0, "allow": ["channels.view"] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let group = made(format!("{base}/groups"), json!({ "name": "Squad" })).await;
    let squad = made(
        format!("{base}/channels"),
        json!({ "type": "voice", "name": "Squad", "groupId": group }),
    )
    .await;
    let join = |who: &(Uuid, String), channel: &str| {
        let fetch = call(
            Method::POST,
            format!("/api/v1/voice/channels/{channel}/join"),
            &who.1,
            None,
        );
        async move {
            let (status, body) = fetch.await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    };
    join(&owner, &squad).await;
    join(&alice, &ops).await;
    join(&bob, &lobby).await;
    rig.connect(&id, people.iter().map(|(user, _)| *user)).await;
    rig.publish(&id, people.iter().map(|(user, _)| *user)).await;
    let community_id = Uuid::parse_str(&id).unwrap();
    let consumers_of = |listener: Uuid| {
        let media = rig.media.clone();
        async move {
            let mut speakers: Vec<Uuid> = media
                .consumers(community_id, listener)
                .await
                .into_iter()
                .map(|(speaker, _, _, _)| speaker)
                .collect();
            speakers.sort();
            speakers
        }
    };
    let sorted = |mut users: Vec<Uuid>| {
        users.sort();
        users
    };
    // Well inside the regular pass (15 s).
    let soon = |listener: Uuid, expected: Vec<Uuid>| {
        let consumers_of = &consumers_of;
        async move {
            let mut seen = Vec::new();
            for _ in 0..30 {
                seen = consumers_of(listener).await;
                if seen == expected {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            panic!("{listener} consumes {seen:?}, expected {expected:?}");
        }
    };
    let task = tokio::spawn(voice::run(h.state.clone()));
    soon(bob.0, vec![owner.0]).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    // Deleting the category shows Ops, and Alice in it, to Bob.
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/categories/{hidden}"),
        &owner.1,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    soon(bob.0, sorted(vec![owner.0, alice.0])).await;

    // Deleting the group takes Squad, and the owner, out of voice.
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/groups/{group}"),
        &owner.1,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    soon(bob.0, vec![alice.0]).await;

    // Moving Ops into a hidden category hides Alice from Bob again.
    let again = made(format!("{base}/categories"), json!({ "name": "Again" })).await;
    hide(again.clone()).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let (status, body) = call(
        Method::PUT,
        format!("{base}/channels/{ops}"),
        &owner.1,
        Some(json!({ "name": "Ops", "categoryId": again })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    soon(bob.0, vec![]).await;

    // Deleting Lobby takes Bob out of voice: Alice stops receiving him.
    soon(alice.0, vec![bob.0]).await;
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/channels/{lobby}"),
        &owner.1,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    soon(alice.0, vec![]).await;

    // Handing over ownership disconnects a previous owner without
    // voice.connect: by the owner, then by an instance administrator.
    let voice_role = made(
        format!("{base}/roles"),
        json!({ "name": "Voice", "permissions": ["voice.connect"] }),
    )
    .await;
    for user in [alice.0, bob.0] {
        let (status, _) = call(
            Method::PUT,
            format!("{base}/members/{user}/roles/{voice_role}"),
            &owner.1,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }
    let (status, body) = call(
        Method::PUT,
        format!("{base}/roles/{everyone}"),
        &owner.1,
        Some(json!({ "name": "everyone", "permissions": ["channels.view"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(rig.take_removed().await.is_empty());
    let removed_soon = |expected: Uuid| {
        let rig = &rig;
        let expected = vec![(id.clone(), expected.to_string())];
        async move {
            let mut seen = Vec::new();
            for _ in 0..30 {
                seen.extend(rig.take_removed().await);
                if seen == expected {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            panic!("removed {seen:?}, expected {expected:?}");
        }
    };
    let (status, body) = call(
        Method::POST,
        format!("{base}/owner"),
        &owner.1,
        Some(json!({ "userId": alice.0 })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    removed_soon(owner.0).await;
    let (status, _) = call(
        Method::DELETE,
        format!("{base}/members/{}/roles/{voice_role}", alice.0),
        &alice.1,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let (status, body) = call(
        Method::POST,
        format!("/api/v1/admin/communities/{id}/owner"),
        &admin,
        Some(json!({ "userId": bob.0 })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    removed_soon(alice.0).await;
    task.abort();
    h.cleanup().await;
}

/// Cameras and screen shares: sending one needs `voice.video` or
/// `voice.share` in the sender's voice channel, checked when it starts and
/// on every routing pass; the others in that channel receive it, nobody
/// else does; and a sender can stop it.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_video_follows_channel() {
    use muster_server::media::Source;
    use muster_server::voice;
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 107], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (owner_id, owner) = h.account("vvf_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Voice Video").await;
    let base = format!("/api/v1/communities/{id}");
    let mut people = vec![(owner_id, owner.clone())];
    for name in ["vvf_alice", "vvf_bob", "vvf_carol"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [owner, alice, bob, carol] = [0, 1, 2, 3].map(|i| people[i].clone());
    let channel = |name: &str| {
        let (h, base, token) = (&h, base.clone(), owner.1.clone());
        let name = name.to_owned();
        async move {
            let (status, _, made) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(&token),
                    Some(json!({ "type": "voice", "name": name })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{made}");
            made["id"].as_str().unwrap().to_owned()
        }
    };
    let lobby = channel("Lobby").await;
    let side = channel("Side").await;
    let set = |channel: &str, change: Value| {
        let (h, token) = (&h, owner.1.clone());
        let path = format!("{base}/channels/{channel}/overrides");
        async move {
            let (status, _, body) = h.call(Method::PUT, &path, Some(&token), Some(change)).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        }
    };
    // Bob may not turn on a camera in the Lobby.
    set(&lobby, json!({ "userId": bob.0, "deny": ["voice.video"] })).await;
    let join = |who: &(Uuid, String), channel: &str| {
        let (h, token) = (&h, who.1.clone());
        let path = format!("/api/v1/voice/channels/{channel}/join");
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    };
    for who in [&owner, &alice, &bob] {
        join(who, &lobby).await;
    }
    rig.connect(&id, people.iter().map(|(user, _)| *user)).await;
    rig.publish(&id, people.iter().map(|(user, _)| *user)).await;
    let community_id = Uuid::parse_str(&id).unwrap();
    let sync = || async { voice::sync(&h.state, community_id).await.unwrap() };
    // Starts `source` on `who`'s sending transport through the API.
    let produce = |who: &(Uuid, String), source: &str, ssrc: u32| {
        let (h, token) = (&h, who.1.clone());
        let transport = rig.sending.lock().unwrap()[&(id.clone(), who.0.to_string())].clone();
        let (kind, mut parameters) = match source {
            "screenAudio" => ("audio", opus_parameters(ssrc)),
            _ => ("video", vp8_parameters(ssrc)),
        };
        // A MID of its own on the transport.
        parameters["mid"] = json!(ssrc.to_string());
        let body = json!({ "kind": kind, "source": source, "rtpParameters": parameters });
        async move {
            h.call(
                Method::POST,
                &format!("/api/v1/media/transports/{transport}/produce"),
                Some(&token),
                Some(body),
            )
            .await
        }
    };
    let receiving = |listener: Uuid| {
        let media = rig.media.clone();
        async move { media.receiving(community_id, listener).await }
    };
    let senders = || {
        let media = rig.media.clone();
        async move {
            let mut sent = media.senders(community_id).await;
            sent.retain(|(_, source)| *source != Source::Microphone);
            sent.sort();
            sent
        }
    };

    // Refused: Bob without `voice.video`, Carol outside any voice channel.
    let (status, _, body) = produce(&bob, "camera", 3001).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, body) = produce(&carol, "camera", 3002).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    // A kind that does not match its source.
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!(
                "/api/v1/media/transports/{}/produce",
                rig.sending.lock().unwrap()[&(id.clone(), alice.0.to_string())]
            ),
            Some(&alice.1),
            Some(json!({ "kind": "audio", "source": "camera", "rtpParameters": opus_parameters(3003) })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(senders().await.is_empty());

    // Alice's camera: the others in the Lobby see it, Carol in Side does
    // not, and has no consumer of it at all.
    join(&carol, &side).await;
    let (status, _, body) = produce(&alice, "camera", 3004).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    sync().await;
    assert_eq!(senders().await, vec![(alice.0, Source::Camera)]);
    for listener in [owner.0, bob.0] {
        assert!(
            receiving(listener)
                .await
                .contains(&(alice.0, Source::Camera)),
            "{listener}"
        );
    }
    assert!(
        rig.media
            .consumers(community_id, carol.0)
            .await
            .iter()
            .all(|(sender, source, _, _)| !(*sender == alice.0 && *source == Source::Camera))
    );
    // One camera at a time.
    let (status, _, _) = produce(&alice, "camera", 3005).await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Bob picks the layers of his consumer of it; it is not Alice's to pick.
    let (_, _, bobs, _) = rig
        .media
        .consumers(community_id, bob.0)
        .await
        .into_iter()
        .find(|(sender, source, _, _)| *sender == alice.0 && *source == Source::Camera)
        .unwrap();
    let path = format!("/api/v1/media/consumers/{}/layers", bobs.id);
    let lowest = json!({ "spatialLayer": 0, "temporalLayer": 0 });
    let (status, _, body) = h
        .call(Method::POST, &path, Some(&alice.1), Some(lowest.clone()))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, _, body) = h
        .call(Method::POST, &path, Some(&bob.1), Some(lowest))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, _) = h
        .call(
            Method::POST,
            &path,
            Some(&bob.1),
            Some(json!({ "spatialLayer": -1 })),
        )
        .await;
    assert!(status.is_client_error(), "{status}");

    // Her screen and its sound; Carol sees them once she joins the Lobby,
    // and stops when she leaves for Side again.
    let (status, _, screen) = produce(&alice, "screen", 3006).await;
    assert_eq!(status, StatusCode::CREATED, "{screen}");
    let (status, _, body) = produce(&alice, "screenAudio", 3007).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    sync().await;
    assert!(
        !receiving(carol.0)
            .await
            .contains(&(alice.0, Source::Screen))
    );
    join(&carol, &lobby).await;
    sync().await;
    let carol_gets = receiving(carol.0).await;
    for source in [Source::Camera, Source::Screen, Source::ScreenAudio] {
        assert!(carol_gets.contains(&(alice.0, source)), "{carol_gets:?}");
    }
    join(&carol, &side).await;
    sync().await;
    assert!(
        receiving(carol.0)
            .await
            .iter()
            .all(|(sender, _)| *sender != alice.0)
    );

    // Only the sender can stop it; then nobody receives it.
    let screen = screen["id"].as_str().unwrap().to_owned();
    let path = format!("/api/v1/media/producers/{screen}");
    let (status, _, _) = h.call(Method::DELETE, &path, Some(&bob.1), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = h.call(Method::DELETE, &path, Some(&alice.1), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    sync().await;
    assert_eq!(
        senders().await,
        vec![(alice.0, Source::Camera), (alice.0, Source::ScreenAudio)]
    );
    assert!(
        !receiving(owner.0)
            .await
            .contains(&(alice.0, Source::Screen))
    );

    // Losing `voice.video` takes her camera down on the next pass; her
    // microphone and screen sound stay.
    set(
        &lobby,
        json!({ "userId": alice.0, "deny": ["voice.video"] }),
    )
    .await;
    sync().await;
    assert_eq!(senders().await, vec![(alice.0, Source::ScreenAudio)]);
    let owner_gets = receiving(owner.0).await;
    assert!(
        !owner_gets.contains(&(alice.0, Source::Camera)),
        "{owner_gets:?}"
    );
    assert!(
        owner_gets.contains(&(alice.0, Source::ScreenAudio)),
        "{owner_gets:?}"
    );

    // Screen sound is speech by other means: denied `voice.speak`, she is
    // not heard through it either.
    set(
        &lobby,
        json!({ "userId": alice.0, "deny": ["voice.video", "voice.speak"] }),
    )
    .await;
    sync().await;
    let owner_gets = receiving(owner.0).await;
    assert!(
        !owner_gets.contains(&(alice.0, Source::ScreenAudio)),
        "{owner_gets:?}"
    );
    h.cleanup().await;
}

/// Stream channels: joined like voice channels, to watch. Only who has
/// `stream.live` there is seen and heard, by everyone in it; the others
/// there may send no camera or screen and are not heard. Losing
/// `stream.live` takes the stream down on the next pass.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn stream_channels() {
    use muster_server::media::Source;
    use muster_server::voice;
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 110], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (_, owner) = h.account("stc_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Stream Channels").await;
    let base = format!("/api/v1/communities/{id}");
    let mut people = Vec::new();
    for name in ["stc_alice", "stc_bob", "stc_carol"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [alice, bob, carol] = [0, 1, 2].map(|i| people[i].clone());
    let channel = |kind: &str, name: &str| {
        let (h, base, token) = (&h, base.clone(), owner.clone());
        let body = json!({ "type": kind, "name": name });
        async move {
            let (status, _, made) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(&token),
                    Some(body),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{made}");
            made["id"].as_str().unwrap().to_owned()
        }
    };
    let stage = channel("stream", "Stage").await;
    let lobby = channel("voice", "Lobby").await;
    let text = channel("text", "Chat").await;
    let set = |change: Value| {
        let (h, token) = (&h, owner.clone());
        let path = format!("{base}/channels/{stage}/overrides");
        async move {
            let (status, _, body) = h.call(Method::PUT, &path, Some(&token), Some(change)).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        }
    };
    // Nobody is live by default: the default role lacks `stream.live`.
    set(json!({ "userId": alice.0, "allow": ["stream.live"] })).await;
    let join = |who: &(Uuid, String), channel: &str| {
        let (h, token) = (&h, who.1.clone());
        let path = format!("/api/v1/voice/channels/{channel}/join");
        async move { h.call(Method::POST, &path, Some(&token), None).await }
    };
    let (status, _, body) = join(&bob, &text).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    for (who, channel) in [(&alice, &stage), (&bob, &stage), (&carol, &lobby)] {
        let (status, _, body) = join(who, channel).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let users: Vec<Uuid> = people.iter().map(|(user, _)| *user).collect();
    rig.connect(&id, users.clone()).await;
    rig.publish(&id, users.clone()).await;
    let community_id = Uuid::parse_str(&id).unwrap();
    let sync = || async { voice::sync(&h.state, community_id).await.unwrap() };
    let produce = |who: &(Uuid, String), source: &str, ssrc: u32| {
        let (h, token) = (&h, who.1.clone());
        let transport = rig.sending.lock().unwrap()[&(id.clone(), who.0.to_string())].clone();
        let (kind, mut parameters) = match source {
            "screenAudio" => ("audio", opus_parameters(ssrc)),
            _ => ("video", vp8_parameters(ssrc)),
        };
        parameters["mid"] = json!(ssrc.to_string());
        let body = json!({ "kind": kind, "source": source, "rtpParameters": parameters });
        async move {
            h.call(
                Method::POST,
                &format!("/api/v1/media/transports/{transport}/produce"),
                Some(&token),
                Some(body),
            )
            .await
        }
    };
    let receiving = |listener: Uuid| {
        let media = rig.media.clone();
        async move { media.receiving(community_id, listener).await }
    };

    // Bob, watching, may not send a camera or screen there, though he has
    // `voice.video` and `voice.share`; in the Lobby Carol may.
    for source in ["camera", "screen", "screenAudio"] {
        let (status, _, body) = produce(&bob, source, 4001).await;
        assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    }
    let (status, _, body) = produce(&carol, "camera", 4002).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // Alice goes live: Bob sees and hears her; she does not hear him, and
    // Carol, in the Lobby, gets none of it.
    for (source, ssrc) in [("camera", 4003), ("screen", 4004), ("screenAudio", 4005)] {
        let (status, _, body) = produce(&alice, source, ssrc).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    sync().await;
    let bob_gets = receiving(bob.0).await;
    for source in [Source::Camera, Source::Screen, Source::ScreenAudio] {
        assert!(bob_gets.contains(&(alice.0, source)), "{bob_gets:?}");
    }
    assert_eq!(rig.audience(&id, alice.0, users.clone()).await, vec![bob.0]);
    assert!(rig.audience(&id, bob.0, users.clone()).await.is_empty());
    assert!(
        receiving(carol.0)
            .await
            .iter()
            .all(|(sender, _)| *sender != alice.0)
    );
    assert!(
        receiving(alice.0)
            .await
            .iter()
            .all(|(sender, _)| *sender != carol.0)
    );

    // Carol moves in to watch: she sees Alice, and her camera, which a
    // viewer may not send, is taken down.
    let (status, _, body) = join(&carol, &stage).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    sync().await;
    assert!(
        receiving(carol.0)
            .await
            .contains(&(alice.0, Source::Screen))
    );
    let mut sent = rig.media.senders(community_id).await;
    sent.retain(|(_, source)| *source != Source::Microphone);
    sent.sort();
    let mut live = vec![
        (alice.0, Source::Camera),
        (alice.0, Source::Screen),
        (alice.0, Source::ScreenAudio),
    ];
    live.sort();
    assert_eq!(sent, live);

    // Without `stream.live` Alice is taken down on the next pass and heard
    // by nobody.
    set(json!({ "userId": alice.0, "deny": ["stream.live"] })).await;
    sync().await;
    assert!(
        rig.media
            .senders(community_id)
            .await
            .iter()
            .all(|(_, source)| *source == Source::Microphone)
    );
    assert!(rig.audience(&id, alice.0, users.clone()).await.is_empty());
    h.cleanup().await;
}

/// An offer as FFmpeg 8.1's WHIP muxer sends it (Opus, H.264 with RTX).
const WHIP_OFFER: &str = include_str!("fixtures/whip/ffmpeg-8.1.sdp");

/// Posts a WHIP request: `body` as `content_type`, `key` as bearer token.
/// Status, headers and the body as text.
async fn whip(
    h: &Harness,
    method: Method,
    uri: &str,
    key: Option<&str>,
    content_type: &str,
    body: &str,
) -> (StatusCode, HeaderMap, String) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, content_type);
    if let Some(key) = key {
        request = request.header(header::AUTHORIZATION, format!("Bearer {key}"));
    }
    let response = h
        .app
        .clone()
        .oneshot(request.body(Body::from(body.to_owned())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

/// OBS ingest over WHIP (MEDIA.md §12): a member's stream key starts their
/// screen share, with its sound, in their voice channel, which the others
/// there receive; it needs `voice.share` there (checked again on every
/// routing pass), cannot run beside a screen shared from the app, and ends
/// at its resource's `DELETE`, a new key, or the key's removal.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn whip_ingest_is_a_screen_share() {
    use muster_server::media::{Media, Settings, Source};
    use muster_server::voice;
    let _serial = serial().await;
    let settings = Settings::new("127.0.0.1".parse().unwrap(), None, TEST_RTC_PORTS, 1)
        .unwrap()
        .with_obs_ingest(true);
    let media = Arc::new(Media::start(settings).await.unwrap());
    let engine = media.clone();
    let mut h = Harness::build_with([127, 0, 1, 108], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (_, caps) = {
        let (status, _, caps) = h.call(Method::GET, "/api/capabilities", None, None).await;
        (status, caps)
    };
    assert!(
        caps["features"]
            .as_array()
            .unwrap()
            .contains(&json!("media.whip"))
    );
    let (owner_id, owner) = h.account("whip_owner", false).await;
    let owner = h.login(&owner).await;
    let (_, stranger) = h.account("whip_stranger", false).await;
    let stranger = h.login(&stranger).await;
    let id = community(&h, &owner, "Whip Ingest").await;
    let community_id = Uuid::parse_str(&id).unwrap();
    let base = format!("/api/v1/communities/{id}");
    let mut people = vec![(owner_id, owner.clone())];
    for name in ["whip_alice", "whip_bob"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [owner, alice, bob] = [0, 1, 2].map(|i| people[i].clone());
    let (status, _, lobby) = h
        .call(
            Method::POST,
            &format!("{base}/channels"),
            Some(&owner.1),
            Some(json!({ "type": "voice", "name": "Lobby" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{lobby}");
    let lobby = lobby["id"].as_str().unwrap().to_owned();
    let overrides = format!("{base}/channels/{lobby}/overrides");
    // Bob watches from the Lobby over a receiving transport.
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/voice/channels/{lobby}/join"),
            Some(&bob.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    drop(
        engine
            .plain_transport(community_id, bob.0, Some("127.0.0.1:9".parse().unwrap()))
            .await
            .unwrap(),
    );
    let sync = || async { voice::sync(&h.state, community_id).await.unwrap() };
    let senders = || {
        let engine = engine.clone();
        async move {
            let mut sent = engine.senders(community_id).await;
            sent.sort();
            sent
        }
    };
    let keys = format!("/api/v1/media/communities/{id}/ingest");
    let new_key = || {
        let (h, keys, token) = (&h, keys.clone(), alice.1.clone());
        async move {
            let (status, _, body) = h.call(Method::POST, &keys, Some(&token), None).await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            assert_eq!(body["url"], "/api/v1/media/whip");
            body["streamKey"].as_str().unwrap().to_owned()
        }
    };
    let publish = |key: &str| {
        let (h, key) = (&h, key.to_owned());
        async move {
            whip(
                h,
                Method::POST,
                "/api/v1/media/whip",
                Some(&key),
                "application/sdp",
                WHIP_OFFER,
            )
            .await
        }
    };

    // Keys are for members only.
    let (status, _, _) = h.call(Method::POST, &keys, Some(&stranger), None).await;
    assert!(status.is_client_error(), "{status}");
    let (status, _, _) = h.call(Method::POST, &keys, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let key = new_key().await;
    assert_eq!(key.len(), 64);

    // Refused: an unknown key, no key, not SDP, unreadable SDP, and Alice
    // outside any voice channel.
    let unknown = "0".repeat(64);
    assert_eq!(publish(&unknown).await.0, StatusCode::UNAUTHORIZED);
    let (status, ..) = whip(
        &h,
        Method::POST,
        "/api/v1/media/whip",
        None,
        "application/sdp",
        WHIP_OFFER,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, ..) = whip(
        &h,
        Method::POST,
        "/api/v1/media/whip",
        Some(&key),
        "application/json",
        WHIP_OFFER,
    )
    .await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let (status, ..) = whip(
        &h,
        Method::POST,
        "/api/v1/media/whip",
        Some(&key),
        "application/sdp",
        "v=0\r\n",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // Offers past the usual 8 KiB body limit are read, up to 16 KiB (this
    // one gets as far as Alice being outside voice); larger ones are 413.
    let padded = |size: usize| {
        let mut offer = WHIP_OFFER.to_owned();
        while offer.len() < size {
            offer.push_str("a=x-padding:0123456789abcdef0123456789abcdef\r\n");
        }
        offer
    };
    for (size, expected) in [
        (12 * 1024, StatusCode::CONFLICT),
        (20 * 1024, StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        let (status, _, body) = whip(
            &h,
            Method::POST,
            "/api/v1/media/whip",
            Some(&key),
            "application/sdp",
            &padded(size),
        )
        .await;
        assert_eq!(status, expected, "{size}: {body}");
    }
    let (status, _, body) = publish(&key).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(senders().await.is_empty());

    // In the Lobby: her stream is her screen and its sound, and Bob gets
    // both.
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/voice/channels/{lobby}/join"),
            Some(&alice.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, headers, answer) = publish(&key).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    assert_eq!(headers[header::CONTENT_TYPE], "application/sdp");
    let location = headers[header::LOCATION].to_str().unwrap().to_owned();
    assert!(location.starts_with("/api/v1/media/whip/"), "{location}");
    assert!(answer.contains("a=setup:active\r\n"), "{answer}");
    assert!(answer.contains("a=ice-lite\r\n"), "{answer}");
    sync().await;
    assert_eq!(
        senders().await,
        vec![(alice.0, Source::Screen), (alice.0, Source::ScreenAudio)]
    );
    let bob_gets = engine.receiving(community_id, bob.0).await;
    for source in [Source::Screen, Source::ScreenAudio] {
        assert!(bob_gets.contains(&(alice.0, source)), "{bob_gets:?}");
    }

    // A screen from the app cannot start beside it.
    let app = engine
        .plain_transport(community_id, alice.0, None)
        .await
        .unwrap();
    let mut screen = vp8_parameters(3101);
    screen["mid"] = json!("app");
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/media/transports/{}/produce", Transport::id(&app)),
            Some(&alice.1),
            Some(json!({ "kind": "video", "source": "screen", "rtpParameters": screen })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    drop(app);

    // No trickle ICE: the answer has every candidate.
    let (status, ..) = whip(
        &h,
        Method::PATCH,
        &location,
        Some(&key),
        "application/trickle-ice-sdpfrag",
        "",
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);

    // Someone else's key cannot end it; hers can, once.
    let (status, ..) = whip(
        &h,
        Method::DELETE,
        &location,
        Some(&unknown),
        "application/sdp",
        "",
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, ..) = whip(
        &h,
        Method::DELETE,
        &location,
        Some(&key),
        "application/sdp",
        "",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, ..) = whip(
        &h,
        Method::DELETE,
        &location,
        Some(&key),
        "application/sdp",
        "",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    sync().await;
    assert!(senders().await.is_empty());
    assert!(
        engine
            .receiving(community_id, bob.0)
            .await
            .iter()
            .all(|(sender, _)| *sender != alice.0)
    );

    // Losing `voice.share` takes it down on the next routing pass, and a
    // new stream is refused until it is back.
    let (status, ..) = publish(&key).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _, body) = h
        .call(
            Method::PUT,
            &overrides,
            Some(&owner.1),
            Some(json!({ "userId": alice.0, "deny": ["voice.share"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    sync().await;
    assert!(senders().await.is_empty());
    let (status, _, body) = publish(&key).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &overrides,
            Some(&owner.1),
            Some(json!({ "userId": alice.0, "deny": [] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // A new key ends the stream sent with the old one, which stops working.
    let (status, ..) = publish(&key).await;
    assert_eq!(status, StatusCode::CREATED);
    let renewed = new_key().await;
    assert_ne!(renewed, key);
    assert!(senders().await.is_empty());
    assert_eq!(publish(&key).await.0, StatusCode::UNAUTHORIZED);
    // Publishing again replaces a running stream.
    let (status, headers, _) = publish(&renewed).await;
    assert_eq!(status, StatusCode::CREATED);
    let first = headers[header::LOCATION].to_str().unwrap().to_owned();
    let (status, headers, _) = publish(&renewed).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_ne!(headers[header::LOCATION], first.as_str());
    assert_eq!(senders().await.len(), 2);
    let (status, ..) = whip(
        &h,
        Method::DELETE,
        &first,
        Some(&renewed),
        "application/sdp",
        "",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the replaced stream is gone");
    // A new offer the engine refuses (one SSRC in both sections) leaves
    // the running stream going.
    let clash = WHIP_OFFER.replace("879687757", "879687758");
    let (status, _, body) = whip(
        &h,
        Method::POST,
        "/api/v1/media/whip",
        Some(&renewed),
        "application/sdp",
        &clash,
    )
    .await;
    assert!(status.is_client_error(), "{status}: {body}");
    assert_eq!(senders().await.len(), 2, "the running stream goes on");

    // A suspended account's key stops working.
    sqlx::query("UPDATE users SET status = 'suspended' WHERE id = $1")
        .bind(alice.0)
        .execute(&h.pool)
        .await
        .unwrap();
    assert_eq!(publish(&renewed).await.0, StatusCode::UNAUTHORIZED);
    sqlx::query("UPDATE users SET status = 'active' WHERE id = $1")
        .bind(alice.0)
        .execute(&h.pool)
        .await
        .unwrap();

    // Removing the key ends the stream too.
    let (status, _, _) = h.call(Method::DELETE, &keys, Some(&alice.1), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(senders().await.is_empty());
    assert_eq!(publish(&renewed).await.0, StatusCode::UNAUTHORIZED);
    let (status, _, _) = h.call(Method::DELETE, &keys, Some(&alice.1), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    h.cleanup().await;
}

/// Where an RTP packet's payload starts (after CSRCs and a header
/// extension), or `None` for RTCP and runts.
fn rtp_payload(packet: &[u8]) -> Option<&[u8]> {
    if packet.len() < 12 || (200..=206).contains(&packet[1]) {
        return None;
    }
    let mut offset = 12 + 4 * usize::from(packet[0] & 0x0f);
    if packet[0] & 0x10 != 0 {
        let words = u16::from_be_bytes([*packet.get(offset + 2)?, *packet.get(offset + 3)?]);
        offset += 4 + 4 * usize::from(words);
    }
    packet.get(offset..)
}

/// H.264 NAL unit types an RTP payload carries (single, STAP-A or the
/// start of an FU-A).
fn h264_nal_types(payload: &[u8]) -> Vec<u8> {
    let Some(&first) = payload.first() else {
        return Vec::new();
    };
    match first & 0x1f {
        24 => {
            let mut types = Vec::new();
            let mut rest = &payload[1..];
            while rest.len() > 2 {
                let size = usize::from(u16::from_be_bytes([rest[0], rest[1]]));
                if let Some(&nal) = rest.get(2) {
                    types.push(nal & 0x1f);
                }
                rest = rest.get(2 + size..).unwrap_or_default();
            }
            types
        }
        28 if payload.get(1).is_some_and(|fu| fu & 0x80 != 0) => vec![payload[1] & 0x1f],
        28 => Vec::new(),
        other => vec![other],
    }
}

/// End to end with a real WHIP client, named by `MUSTER_TEST_WHIP_CLIENT`
/// and run as `<client> <url> <stream key>`: it must stream H.264 video
/// and Opus for about eight seconds, then `DELETE` its resource. A member
/// watching in the same voice channel receives both, the video starting
/// with H.264 parameter sets and a key frame, and the `DELETE` ends the
/// stream. CI has no such client, so there the test only reports that it
/// did not run; MEDIA.md §12 has the local runs and the clients used.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL) and MUSTER_TEST_WHIP_CLIENT"]
async fn whip_client_reaches_viewers() {
    use muster_server::media::{Media, Settings, Source};
    use muster_server::voice;
    use std::collections::HashMap;
    use std::future::IntoFuture;
    use std::time::Duration;
    let Ok(client) = std::env::var("MUSTER_TEST_WHIP_CLIENT") else {
        eprintln!("whip_client_reaches_viewers did not run: MUSTER_TEST_WHIP_CLIENT is not set");
        return;
    };
    let _serial = serial().await;
    let settings = Settings::new("127.0.0.1".parse().unwrap(), None, TEST_RTC_PORTS, 1)
        .unwrap()
        .with_obs_ingest(true);
    let media = Arc::new(Media::start(settings).await.unwrap());
    let engine = media.clone();
    let mut h = Harness::build_with([127, 0, 1, 109], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (owner_id, owner) = h.account("whipc_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Whip Client").await;
    let community_id = Uuid::parse_str(&id).unwrap();
    let base = format!("/api/v1/communities/{id}");
    let (bob, bob_token) = h.account("whipc_bob", false).await;
    let bob_token = h.login(&bob_token).await;
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&bob_token),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, lobby) = h
        .call(
            Method::POST,
            &format!("{base}/channels"),
            Some(&owner),
            Some(json!({ "type": "voice", "name": "Lobby" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{lobby}");
    let lobby = lobby["id"].as_str().unwrap().to_owned();
    for token in [&owner, &bob_token] {
        let (status, _, body) = h
            .call(
                Method::POST,
                &format!("/api/v1/voice/channels/{lobby}/join"),
                Some(token),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let viewer = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    drop(
        engine
            .plain_transport(community_id, bob, Some(viewer.local_addr().unwrap()))
            .await
            .unwrap(),
    );
    let (status, _, key) = h
        .call(
            Method::POST,
            &format!("/api/v1/media/communities/{id}/ingest"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{key}");
    let key = key["streamKey"].as_str().unwrap().to_owned();

    // The API on a real socket, for the client.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(
        axum::serve(
            listener,
            h.app
                .clone()
                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .into_future(),
    );
    let client = tokio::process::Command::new(client)
        .arg(format!("http://{address}/api/v1/media/whip"))
        .arg(&key)
        .kill_on_drop(true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();

    let senders = || {
        let engine = engine.clone();
        async move {
            let mut sent = engine.senders(community_id).await;
            sent.sort();
            sent
        }
    };
    let started = tokio::time::Instant::now();
    while senders().await.is_empty() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the client never published"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        senders().await,
        vec![(owner_id, Source::Screen), (owner_id, Source::ScreenAudio)]
    );
    voice::sync(&h.state, community_id).await.unwrap();
    let mut ssrcs = HashMap::new();
    for (sender, source, consumed, _) in engine.consumers(community_id, bob).await {
        assert_eq!(sender, owner_id);
        let ssrc = consumed.rtp_parameters.encodings[0].ssrc.unwrap();
        ssrcs.insert(ssrc, source);
    }
    assert_eq!(ssrcs.len(), 2, "{ssrcs:?}");

    // Three seconds of what Bob receives.
    let mut packets: HashMap<Source, usize> = HashMap::new();
    let mut nal_types = std::collections::BTreeSet::new();
    let mut buffer = [0u8; 2048];
    let until = tokio::time::Instant::now() + Duration::from_secs(3);
    while let Ok(Ok(size)) = tokio::time::timeout_at(until, viewer.recv(&mut buffer)).await {
        let packet = &buffer[..size];
        let Some(payload) = rtp_payload(packet) else {
            continue;
        };
        let ssrc = u32::from_be_bytes(packet[8..12].try_into().unwrap());
        if let Some(&source) = ssrcs.get(&ssrc) {
            *packets.entry(source).or_default() += 1;
            if source == Source::Screen {
                nal_types.extend(h264_nal_types(payload));
            }
        }
    }
    // The client sends DELETE when it finishes, which ends the stream.
    let output = tokio::time::timeout(Duration::from_secs(30), client.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    eprintln!(
        "client: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let video = packets.get(&Source::Screen).copied().unwrap_or_default();
    let audio = packets
        .get(&Source::ScreenAudio)
        .copied()
        .unwrap_or_default();
    eprintln!(
        "whip_client_reaches_viewers: in 3 s, {video} video and {audio} audio packets, NAL types {nal_types:?}"
    );
    // Video flowing (at least 20 packets a second, as the lowest simulcast
    // stream at 30 frames a second gives), and 50 Opus packets a second.
    assert!(video >= 60, "{video} video packets");
    assert!(audio >= 120, "{audio} audio packets");
    for nal in [5, 7, 8] {
        assert!(nal_types.contains(&nal), "NAL type {nal} in {nal_types:?}");
    }
    assert!(output.status.success(), "the client failed");
    // At once after a DELETE; a client that vanished without one is noticed
    // when ICE consent lapses (30 seconds) or its DTLS session closes.
    let stopped = tokio::time::Instant::now();
    while !senders().await.is_empty() {
        assert!(
            stopped.elapsed() < Duration::from_secs(40),
            "the stream outlived its client"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    eprintln!(
        "whip_client_reaches_viewers: ended {:?} after the client",
        stopped.elapsed()
    );
    server.abort();
    h.cleanup().await;
}

/// The next `call.*` event on `socket`.
async fn next_call_event(socket: &mut Socket) -> Value {
    loop {
        let event = next_event(socket).await;
        if event["type"]
            .as_str()
            .is_some_and(|kind| kind.starts_with("call."))
        {
            return event;
        }
    }
}

/// Private 1:1 calls (MEDIA.md §14): ringing, answering, relaying the
/// peers' signalling and TURN credentials only to the call's participants,
/// and ending on a hang-up, a decline or a participant losing the right to
/// message the other.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn private_calls() {
    let _serial = serial().await;
    let settings = muster_server::calls::Settings::from_env(|name| match name {
        "MUSTER_STUN_URLS" => Some("stun:turn.example.org:3478".into()),
        "MUSTER_TURN_URLS" => Some("turn:turn.example.org:3478".into()),
        "MUSTER_TURN_SECRET" => Some("0123456789abcdef".into()),
        _ => None,
    })
    .unwrap();
    let mut h = Harness::build_with([127, 0, 1, 111], "", None, move |state| {
        state.with_calls(settings)
    })
    .await;
    let (_, _, capabilities) = h.call(Method::GET, "/api/capabilities", None, None).await;
    for feature in ["calls", "calls.turn"] {
        assert!(
            capabilities["features"]
                .as_array()
                .unwrap()
                .contains(&json!(feature)),
            "{feature}"
        );
    }
    let (_, owner) = h.account("pc_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Private Calls").await;
    let base = format!("/api/v1/communities/{id}");
    let mut people = Vec::new();
    for name in ["pc_alice", "pc_bob", "pc_carol"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [alice, bob, carol] = [0, 1, 2].map(|i| people[i].clone());
    let (status, _, dm) = h
        .call(
            Method::POST,
            "/api/v1/direct-channels",
            Some(&alice.1),
            Some(json!({ "userId": bob.0 })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{dm}");
    let dm = dm["id"].as_str().unwrap().to_owned();
    let address = serve_app(&h).await;
    // Carol first, so Alice's and Bob's presence announcements always
    // reach her (an announcement goes to whoever is connected when it is
    // looked up); she takes both before checking she hears no call.
    let (mut carol_ws, _) = signed_in_socket(address, &carol.1).await;
    let (mut alice_ws, _) = signed_in_socket(address, &alice.1).await;
    let (mut bob_ws, _) = signed_in_socket(address, &bob.1).await;
    let mut online = vec![
        next_event(&mut carol_ws).await,
        next_event(&mut carol_ws).await,
    ];
    online.sort_by_key(|event| event["userId"].as_str().map(str::to_owned));
    let mut expected = vec![
        presence_event(&alice.0, "online"),
        presence_event(&bob.0, "online"),
    ];
    expected.sort_by_key(|event| event["userId"].as_str().map(str::to_owned));
    assert_eq!(online, expected);

    // Only the conversation's participants can call in it.
    let ring = format!("/api/v1/direct-channels/{dm}/call");
    let (status, _, body) = h.call(Method::POST, &ring, Some(&carol.1), None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/direct-channels/{}/call", Uuid::now_v7()),
            Some(&alice.1),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Alice calls Bob; both of them hear it ring, Carol nothing.
    let (status, _, call) = h.call(Method::POST, &ring, Some(&alice.1), None).await;
    assert_eq!(status, StatusCode::CREATED, "{call}");
    assert_eq!(call["state"], "ringing");
    assert_eq!(call["callerId"], json!(alice.0));
    assert_eq!(call["calleeId"], json!(bob.0));
    let call_id = call["id"].as_str().unwrap().to_owned();
    for socket in [&mut alice_ws, &mut bob_ws] {
        let event = next_call_event(socket).await;
        assert_eq!(event["type"], "call.ringing");
        assert_eq!(event["call"]["id"], json!(call_id));
    }
    quiet(&mut carol_ws).await;
    let calls = format!("/api/v1/calls/{call_id}");
    let signal = |who: &(Uuid, String), data: Value| {
        let (h, token, path) = (&h, who.1.clone(), format!("{calls}/signal"));
        async move {
            h.call(
                Method::POST,
                &path,
                Some(&token),
                Some(json!({ "data": data })),
            )
            .await
        }
    };
    // Nothing is relayed before Bob answers, and only Bob answers.
    let (status, _, body) = signal(&alice, json!({ "type": "offer", "sdp": "v=0" })).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let accept = format!("{calls}/accept");
    let (status, _, body) = h.call(Method::POST, &accept, Some(&alice.1), None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let (status, _, body) = h.call(Method::POST, &accept, Some(&carol.1), None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // TURN credentials for the call's participants only.
    let ice = format!("{calls}/ice-servers");
    let (status, _, body) = h.call(Method::GET, &ice, Some(&carol.1), None).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, _, servers) = h.call(Method::GET, &ice, Some(&alice.1), None).await;
    assert_eq!(status, StatusCode::OK, "{servers}");
    assert_eq!(
        servers["iceServers"][0],
        json!({ "urls": ["stun:turn.example.org:3478"] })
    );
    let turn = &servers["iceServers"][1];
    assert_eq!(turn["urls"], json!(["turn:turn.example.org:3478"]));
    let username = turn["username"].as_str().unwrap();
    assert!(username.ends_with(&format!(":{}", alice.0)), "{username}");
    assert!(!turn["credential"].as_str().unwrap().is_empty());
    assert!(servers["expiresAt"].is_string());
    // Relay only by default, hiding each one's address from the other; Bob
    // turns it off for himself, which leaves Alice's as it is.
    assert_eq!(servers["iceTransportPolicy"], "relay");
    let (_, _, mine) = h
        .call(Method::GET, "/api/v1/account/calls", Some(&bob.1), None)
        .await;
    assert_eq!(mine, json!({ "relayOnly": true }));
    let (status, _, _) = h
        .call(
            Method::PUT,
            "/api/v1/account/calls",
            Some(&bob.1),
            Some(json!({ "relayOnly": false })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, body) = h
        .call(
            Method::PUT,
            "/api/v1/account/calls",
            Some(&bob.1),
            Some(json!({ "relayOnly": false, "other": 1 })),
        )
        .await;
    assert!(status.is_client_error(), "{body}");
    let (_, _, mine) = h
        .call(Method::GET, "/api/v1/account/calls", Some(&bob.1), None)
        .await;
    assert_eq!(mine, json!({ "relayOnly": false }));
    let (_, _, his) = h.call(Method::GET, &ice, Some(&bob.1), None).await;
    assert_eq!(his["iceTransportPolicy"], "all");
    let (_, _, hers) = h.call(Method::GET, &ice, Some(&alice.1), None).await;
    assert_eq!(hers["iceTransportPolicy"], "relay");

    // Bob answers; they trade an offer and an answer through the server.
    let (status, _, answered) = h.call(Method::POST, &accept, Some(&bob.1), None).await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    assert_eq!(answered["state"], "active");
    for socket in [&mut alice_ws, &mut bob_ws] {
        assert_eq!(next_call_event(socket).await["type"], "call.accepted");
    }
    let offer = json!({ "type": "offer", "sdp": "v=0\r\n" });
    let (status, _, body) = signal(&alice, offer.clone()).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let relayed = next_call_event(&mut bob_ws).await;
    assert_eq!(
        relayed,
        json!({ "type": "call.signal", "callId": call_id, "from": alice.0, "data": offer })
    );
    let (status, _, _) = signal(
        &bob,
        json!({ "candidate": "candidate:1 1 udp 1 192.0.2.1 9 typ host" }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(next_call_event(&mut alice_ws).await["from"], json!(bob.0));
    // Larger than the usual JSON limit is fine, up to 16 KiB of data.
    let (status, _, body) = signal(&alice, json!({ "sdp": "x".repeat(12 * 1024) })).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    next_call_event(&mut bob_ws).await;
    for refused in [
        json!("not an object"),
        json!({ "sdp": "x".repeat(16 * 1024) }),
    ] {
        let (status, _, body) = signal(&alice, refused).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    }
    let (status, _, body) = signal(&alice, json!({ "sdp": "x".repeat(20 * 1024) })).await;
    assert_error(
        status,
        &body,
        StatusCode::PAYLOAD_TOO_LARGE,
        "payload_too_large",
    );
    let (status, _, body) = signal(&carol, json!({})).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    quiet(&mut carol_ws).await;
    let (_, _, listed) = h
        .call(Method::GET, "/api/v1/calls", Some(&bob.1), None)
        .await;
    assert_eq!(listed["items"][0]["id"], json!(call_id));
    let (_, _, listed) = h
        .call(Method::GET, "/api/v1/calls", Some(&carol.1), None)
        .await;
    assert_eq!(listed["items"], json!([]));

    // Bob hangs up: both are told, and it is gone.
    let (status, _, _) = h.call(Method::DELETE, &calls, Some(&carol.1), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = h.call(Method::DELETE, &calls, Some(&bob.1), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    for socket in [&mut alice_ws, &mut bob_ws] {
        let event = next_call_event(socket).await;
        assert_eq!(
            (event["type"].as_str(), event["reason"].as_str()),
            (Some("call.ended"), Some("ended"))
        );
    }
    let (status, _, _) = h.call(Method::DELETE, &calls, Some(&alice.1), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Bob declines the next; a third replaces a ringing one.
    let (_, _, second) = h.call(Method::POST, &ring, Some(&alice.1), None).await;
    let (_, _, third) = h.call(Method::POST, &ring, Some(&bob.1), None).await;
    let second = second["id"].as_str().unwrap().to_owned();
    let third = third["id"].as_str().unwrap().to_owned();
    let mut seen = Vec::new();
    for _ in 0..3 {
        let event = next_call_event(&mut alice_ws).await;
        seen.push((
            event["type"].as_str().unwrap().to_owned(),
            event["reason"].clone(),
        ));
    }
    assert_eq!(
        seen,
        vec![
            ("call.ringing".to_owned(), Value::Null),
            ("call.ended".to_owned(), json!("replaced")),
            ("call.ringing".to_owned(), Value::Null),
        ]
    );
    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("/api/v1/calls/{second}/accept"),
            Some(&bob.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("/api/v1/calls/{third}"),
            Some(&alice.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    drain(&mut bob_ws).await;
    let event = next_call_event(&mut alice_ws).await;
    assert_eq!(event["reason"], "declined");

    // Once Bob may no longer message Alice (he left their only shared
    // community), the call ends at its next request and no new one rings.
    let (_, _, fourth) = h.call(Method::POST, &ring, Some(&alice.1), None).await;
    let fourth = fourth["id"].as_str().unwrap().to_owned();
    drain(&mut alice_ws).await;
    let (status, _, body) = h
        .call(Method::POST, &format!("{base}/leave"), Some(&bob.1), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, body) = h
        .call(
            Method::GET,
            &format!("/api/v1/calls/{fourth}/ice-servers"),
            Some(&alice.1),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let event = next_call_event(&mut alice_ws).await;
    assert_eq!(event["type"], "call.ended");
    let (status, _, body) = h.call(Method::POST, &ring, Some(&alice.1), None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    h.cleanup().await;
}

/// End to end with two real peers (MEDIA.md §14): `MUSTER_TEST_CALL_CLIENT`
/// (`voice-bench/video/call_client.mjs` locally) runs `<client> <base url>
/// <alice token> <bob token> <channel id>`: two headless Chromium peers call
/// each other through this server's call API, connect only through the
/// TURN relay at `MUSTER_TEST_TURN_URL` (a coturn started with
/// `use-auth-secret` and `MUSTER_TEST_TURN_SECRET`) with the credentials the
/// server hands out, and Bob receives Alice's video and sound. CI has
/// neither, so there the test only reports that it did not run.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL), MUSTER_TEST_CALL_CLIENT and a TURN server"]
async fn private_call_connects() {
    let (Ok(client), Ok(turn), Ok(secret)) = (
        std::env::var("MUSTER_TEST_CALL_CLIENT"),
        std::env::var("MUSTER_TEST_TURN_URL"),
        std::env::var("MUSTER_TEST_TURN_SECRET"),
    ) else {
        eprintln!(
            "private_call_connects did not run: MUSTER_TEST_CALL_CLIENT, MUSTER_TEST_TURN_URL \
             and MUSTER_TEST_TURN_SECRET are not all set"
        );
        return;
    };
    let _serial = serial().await;
    let settings = muster_server::calls::Settings::from_env(|name| match name {
        "MUSTER_TURN_URLS" => Some(turn.clone()),
        "MUSTER_TURN_SECRET" => Some(secret.clone()),
        _ => None,
    })
    .unwrap();
    let mut h = Harness::build_with([127, 0, 1, 112], "", None, move |state| {
        state.with_calls(settings)
    })
    .await;
    let (_, owner) = h.account("pcc_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Call End To End").await;
    let mut people = Vec::new();
    for name in ["pcc_alice", "pcc_bob"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("/api/v1/communities/{id}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let (status, _, dm) = h
        .call(
            Method::POST,
            "/api/v1/direct-channels",
            Some(&people[0].1),
            Some(json!({ "userId": people[1].0 })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{dm}");
    let address = serve_app(&h).await;
    let output = tokio::process::Command::new(&client)
        .arg(format!("http://{address}"))
        .arg(&people[0].1)
        .arg(&people[1].1)
        .arg(dm["id"].as_str().unwrap())
        .kill_on_drop(true)
        .output()
        .await
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    eprintln!("{stdout}{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "the call client failed");
    let mut lines = stdout.lines().filter(|line| line.starts_with('{'));
    let result: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    assert_eq!(result["connectionState"], "connected");
    // Relay only, as both accounts ask by default.
    assert_eq!(result["policies"], json!(["relay", "relay"]));
    assert_eq!(result["localCandidate"]["candidateType"], "relay");
    assert_eq!(result["remoteCandidate"]["candidateType"], "relay");
    assert!(
        result["videoFramesDecoded"].as_u64().unwrap() >= 30,
        "{result}"
    );
    assert!(result["audioPackets"].as_u64().unwrap() >= 100, "{result}");
    let ended: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    assert_eq!(ended["ended"], "ended");
    h.cleanup().await;
}

/// Live streams in stream channels (MEDIA.md §15): external players only
/// from allowed origins, set by members with `stream.live`, listed with the
/// members live through the server to those who can view the channel, and
/// dropped from the list when the streamer loses `stream.live`.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn streams_and_embeds() {
    use muster_server::voice;
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 113], "", None, move |state| {
        state.with_media(Some(media)).with_embed_origins(
            muster_server::streams::EmbedOrigins::parse(Some("https://watch.example.org")).unwrap(),
        )
    })
    .await;
    let (_, owner) = h.account("sae_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Streams And Embeds").await;
    let base = format!("/api/v1/communities/{id}");
    let mut people = Vec::new();
    for name in ["sae_alice", "sae_bob", "sae_carol"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [alice, bob, carol] = [0, 1, 2].map(|i| people[i].clone());
    let channel = |kind: &str, name: &str| {
        let (h, base, token) = (&h, base.clone(), owner.clone());
        let body = json!({ "type": kind, "name": name });
        async move {
            let (status, _, made) = h
                .call(
                    Method::POST,
                    &format!("{base}/channels"),
                    Some(&token),
                    Some(body),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{made}");
            made["id"].as_str().unwrap().to_owned()
        }
    };
    let stage = channel("stream", "Stage").await;
    let text = channel("text", "Chat").await;
    let set = |change: Value| {
        let (h, token) = (&h, owner.clone());
        let path = format!("{base}/channels/{stage}/overrides");
        async move {
            let (status, _, body) = h.call(Method::PUT, &path, Some(&token), Some(change)).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        }
    };
    set(json!({ "userId": alice.0, "allow": ["stream.live"] })).await;
    set(json!({ "userId": carol.0, "deny": ["channels.view"] })).await;

    // Without MediaMTX there is no broadcasting.
    let broadcast = format!("/api/v1/channels/{stage}/broadcast");
    let (status, _, body) = h.call(Method::GET, &broadcast, Some(&bob.1), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "broadcast": false, "available": false }));
    let (status, _, body) = h.call(Method::PUT, &broadcast, Some(&owner), None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");

    // The allowed origins: the platforms' players and the owner's Owncast.
    let (status, _, origins) = h
        .call(
            Method::GET,
            "/api/v1/streams/embed-origins",
            Some(&bob.1),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{origins}");
    for (origin, provider) in [
        ("https://player.twitch.tv", "twitch"),
        ("https://www.youtube-nocookie.com", "youtube"),
        ("https://player.kick.com", "kick"),
        ("https://watch.example.org", "owncast"),
    ] {
        assert!(
            origins["items"]
                .as_array()
                .unwrap()
                .contains(&json!({ "origin": origin, "provider": provider })),
            "{origin}"
        );
    }

    let external = |who: &(Uuid, String), channel: &str, url: &str, title: &str| {
        let (h, token) = (&h, who.1.clone());
        let path = format!("/api/v1/channels/{channel}/external-stream");
        let body = json!({ "embedUrl": url, "title": title });
        async move { h.call(Method::PUT, &path, Some(&token), Some(body)).await }
    };
    let twitch = "https://player.twitch.tv/?channel=muster&parent=muster.example";
    // Refused: a player not on the list, an empty title, a text channel,
    // Bob without `stream.live`, Carol who cannot see the channel.
    for url in [
        "https://www.youtube.com/embed/abc",
        "http://player.twitch.tv/?channel=muster",
        "https://evil.example/player",
    ] {
        let (status, _, body) = external(&alice, &stage, url, "Live").await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }
    let (status, _, body) = external(&alice, &stage, twitch, "  ").await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, _, body) = external(&alice, &text, twitch, "Live").await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    let (status, _, body) = external(&bob, &stage, twitch, "Live").await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, body) = external(&carol, &stage, twitch, "Live").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    // Alice goes live on Twitch; a second one replaces it.
    let (status, _, first) = external(&alice, &stage, twitch, "First").await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["provider"], "twitch");
    assert_eq!(first["method"], "external");
    assert_eq!(first["publicOnProvider"], true);
    assert_eq!(first["embedUrl"], twitch);
    let owncast = "https://watch.example.org/embed/video";
    let (status, _, stream) = external(&alice, &stage, owncast, "Speedrun").await;
    assert_eq!(status, StatusCode::OK, "{stream}");
    assert_eq!(stream["provider"], "owncast");
    let streams = |who: &(Uuid, String)| {
        let (h, token, path) = (&h, who.1.clone(), format!("{base}/streams"));
        async move {
            let (status, _, body) = h.call(Method::GET, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["items"].as_array().unwrap().clone()
        }
    };
    let seen = streams(&bob).await;
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0]["title"], "Speedrun");
    assert_eq!(seen[0]["broadcasterId"], json!(alice.0));
    // Carol cannot see the channel, so not its streams either.
    assert!(streams(&carol).await.is_empty());
    // A stream whose origin is no longer allowed (as if the owner took it
    // off `MUSTER_EMBED_ORIGINS`) is not listed.
    sqlx::query(
        "INSERT INTO external_streams (id, channel_id, community_id, user_id, embed_url, title)
         VALUES ($1, $2, $3, $4, 'https://removed.example.org/embed/video', 'Gone')",
    )
    .bind(Uuid::now_v7())
    .bind(Uuid::parse_str(&stage).unwrap())
    .bind(Uuid::parse_str(&id).unwrap())
    .bind(bob.0)
    .execute(&h.pool)
    .await
    .unwrap();
    set(json!({ "userId": bob.0, "allow": ["stream.live"] })).await;
    assert_eq!(streams(&bob).await.len(), 1);
    set(json!({ "userId": bob.0, "allow": [] })).await;

    // Alice also goes live through the server; Bob watching makes one viewer.
    let join = |who: &(Uuid, String)| {
        let (h, token) = (&h, who.1.clone());
        let path = format!("/api/v1/voice/channels/{stage}/join");
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    };
    join(&alice).await;
    join(&bob).await;
    rig.connect(&id, [alice.0, bob.0]).await;
    rig.publish(&id, [alice.0]).await;
    let transport = rig.sending.lock().unwrap()[&(id.clone(), alice.0.to_string())].clone();
    let mut parameters = vp8_parameters(5001);
    parameters["mid"] = json!("5001");
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/media/transports/{transport}/produce"),
            Some(&alice.1),
            Some(json!({ "kind": "video", "source": "screen", "rtpParameters": parameters })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let community_id = Uuid::parse_str(&id).unwrap();
    voice::sync(&h.state, community_id).await.unwrap();
    let seen = streams(&bob).await;
    let relay = seen
        .iter()
        .find(|stream| stream["method"] == "relay")
        .expect("the relayed stream");
    assert_eq!(relay["broadcasterId"], json!(alice.0));
    assert_eq!(relay["title"], "Stage");
    assert_eq!(relay["viewerCount"], 1);
    assert_eq!(relay["publicOnProvider"], false);
    assert_eq!(seen.len(), 2);

    // Without `stream.live` neither is listed any more.
    set(json!({ "userId": alice.0, "deny": ["stream.live"] })).await;
    voice::sync(&h.state, community_id).await.unwrap();
    assert!(streams(&bob).await.is_empty());
    set(json!({ "userId": alice.0, "allow": ["stream.live"] })).await;
    assert_eq!(streams(&bob).await.len(), 1);

    // Only someone with `channels.manage` takes another's stream off; then
    // Alice has none to end.
    let other = format!("/api/v1/channels/{stage}/external-streams/{}", alice.0);
    let (status, _, body) = h.call(Method::DELETE, &other, Some(&bob.1), None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, _) = h.call(Method::DELETE, &other, Some(&owner), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let own = format!("/api/v1/channels/{stage}/external-stream");
    let (status, _, _) = h.call(Method::DELETE, &own, Some(&alice.1), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Leaving the community takes her external stream with her.
    let (status, _, body) = external(&alice, &stage, twitch, "Again").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, body) = h
        .call(Method::POST, &format!("{base}/leave"), Some(&alice.1), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM external_streams WHERE user_id = $1")
        .bind(alice.0)
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
    h.cleanup().await;
}

/// HLS broadcast (MEDIA.md §17): only `channels.manage` turns it on, only
/// in a stream channel; a broadcast channel refuses video other than
/// H.264. With `MUSTER_TEST_MEDIAMTX_RTSP` (MediaMTX's RTSP address with a
/// publishing account), `MUSTER_TEST_MEDIAMTX_HLS` (its HLS address) and
/// `MUSTER_TEST_H264_CLIENT` (a command sending H.264 RTP, payload type
/// 102, SSRC 4242, to 127.0.0.1 at the port it is given), a member live
/// there reaches MediaMTX and an HLS playlist with segments comes out,
/// which ends (within 3 s) when the channel stops broadcasting. Without them, MediaMTX
/// is unreachable and the stream lists no HLS address.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL); MediaMTX optional"]
async fn hls_broadcast() {
    use muster_server::voice;
    use std::time::{Duration, Instant};
    let e2e = match (
        std::env::var("MUSTER_TEST_MEDIAMTX_RTSP"),
        std::env::var("MUSTER_TEST_MEDIAMTX_HLS"),
        std::env::var("MUSTER_TEST_H264_CLIENT"),
    ) {
        (Ok(rtsp), Ok(hls), Ok(client)) => Some((rtsp, hls, client)),
        _ => {
            eprintln!("hls_broadcast: MediaMTX not set, so no HLS comes out");
            None
        }
    };
    let settings = match &e2e {
        Some((rtsp, hls, _)) => muster_server::hls::Settings::new(rtsp, hls),
        None => muster_server::hls::Settings::new("rtsp://127.0.0.1:9", "https://live.example.org"),
    }
    .unwrap();
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 1, 114], "", None, move |state| {
        state.with_media(Some(media)).with_hls(Some(settings))
    })
    .await;
    let (_, owner) = h.account("hls_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "HLS Broadcast").await;
    let community_id = Uuid::parse_str(&id).unwrap();
    let base = format!("/api/v1/communities/{id}");
    let mut people = Vec::new();
    for name in ["hls_alice", "hls_bob"] {
        let (user, token) = h.account(name, false).await;
        let token = h.login(&token).await;
        let (_, _, invite) = h
            .call(
                Method::POST,
                &format!("{base}/invites"),
                Some(&owner),
                Some(json!({ "maxUses": 1 })),
            )
            .await;
        let (status, _, body) = h
            .call(
                Method::POST,
                "/api/v1/communities/join",
                Some(&token),
                Some(json!({ "code": invite["code"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        people.push((user, token));
    }
    let [alice, bob] = [0, 1].map(|i| people[i].clone());
    let mut made = Vec::new();
    for (kind, name) in [("stream", "Stage"), ("text", "Chat"), ("voice", "Squad")] {
        let (status, _, channel) = h
            .call(
                Method::POST,
                &format!("{base}/channels"),
                Some(&owner),
                Some(json!({ "type": kind, "name": name })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{channel}");
        made.push(channel["id"].as_str().unwrap().to_owned());
    }
    let (stage, text, squad) = (made[0].clone(), made[1].clone(), made[2].clone());
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{stage}/overrides"),
            Some(&owner),
            Some(json!({ "userId": alice.0, "allow": ["stream.live", "voice.whisper"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("{base}/channels/{squad}/overrides"),
            Some(&owner),
            Some(json!({ "userId": alice.0, "allow": ["voice.share", "voice.whisper"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // Turning it on: stream channels only, `channels.manage` only.
    let broadcast = format!("/api/v1/channels/{stage}/broadcast");
    let (status, _, body) = h.call(Method::PUT, &broadcast, Some(&bob.1), None).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("/api/v1/channels/{text}/broadcast"),
            Some(&owner),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    let (status, _, body) = h.call(Method::PUT, &broadcast, Some(&owner), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, body) = h.call(Method::GET, &broadcast, Some(&bob.1), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "broadcast": true, "available": true }));
    let (_, _, capabilities) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert!(
        capabilities["features"]
            .as_array()
            .unwrap()
            .contains(&json!("streams.hls")),
        "{capabilities}"
    );

    // Alice goes live there: VP8 is refused, H.264 taken.
    for who in [&alice, &bob] {
        let (status, _, body) = h
            .call(
                Method::POST,
                &format!("/api/v1/voice/channels/{stage}/join"),
                Some(&who.1),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    rig.connect(&id, [bob.0]).await;
    let send = rig
        .media
        .plain_transport(community_id, alice.0, None)
        .await
        .unwrap();
    let produce = format!("/api/v1/media/transports/{}/produce", Transport::id(&send));
    let (status, _, body) = h
        .call(
            Method::POST,
            &produce,
            Some(&alice.1),
            Some(json!({ "kind": "video", "source": "screen", "rtpParameters": vp8_parameters(4242) })),
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "invalid_request");
    assert!(
        body["message"].as_str().unwrap().contains("H.264"),
        "{body}"
    );
    let h264 = json!({
        "mid": "1",
        "codecs": [{
            "mimeType": "video/H264", "payloadType": 102, "clockRate": 90000,
            "parameters": {
                "packetization-mode": 1, "profile-level-id": "42e01f",
                "level-asymmetry-allowed": 1
            },
            "rtcpFeedback": [{ "type": "nack", "parameter": "" }]
        }],
        "headerExtensions": [],
        "encodings": [{ "ssrc": 4242 }],
        "rtcp": { "cname": "alice", "reducedSize": true }
    });
    let (status, _, body) = h
        .call(
            Method::POST,
            &produce,
            Some(&alice.1),
            Some(json!({ "kind": "video", "source": "screen", "rtpParameters": h264 })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    // Her microphone too: heard there, so it goes with the screen.
    let (status, _, body) = h
        .call(
            Method::POST,
            &produce,
            Some(&alice.1),
            Some(json!({ "kind": "audio", "source": "microphone", "rtpParameters": opus_parameters(4243) })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    voice::sync(&h.state, community_id).await.unwrap();
    let hls_url = || {
        let (h, token, path) = (&h, bob.1.clone(), format!("{base}/streams"));
        async move {
            let (status, _, body) = h.call(Method::GET, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let relay = body["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["method"] == "relay")
                .cloned()
                .expect("Alice is live");
            relay["hlsUrl"].as_str().map(str::to_owned)
        }
    };

    // Her microphone goes with the screen: the channel hears it.
    use muster_server::media::Source;
    let carried = || async {
        h.state
            .hls()
            .unwrap()
            .sources_of(community_id, alice.0)
            .await
    };
    assert_eq!(
        carried().await,
        Some((Source::Screen, Some(Source::Microphone)))
    );
    // Whispers are for squads and nets, never stream channels: nobody
    // transmits from one, so no whisper reaches a broadcast's audience ...
    let transmit = |target: Value| {
        let (h, token) = (&h, alice.1.clone());
        async move {
            h.call(
                Method::POST,
                "/api/v1/voice/transmit",
                Some(&token),
                Some(json!({ "target": target })),
            )
            .await
        }
    };
    let to_bob = json!({ "type": "user", "userId": bob.0 });
    let (status, _, body) = transmit(to_bob.clone()).await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    let join = |channel: &str| {
        let (h, token) = (&h, alice.1.clone());
        let path = format!("/api/v1/voice/channels/{channel}/join");
        async move {
            let (status, _, body) = h.call(Method::POST, &path, Some(&token), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    };
    // ... nobody in one hears a whisper from a squad ...
    join(&squad).await;
    voice::sync(&h.state, community_id).await.unwrap();
    let (status, _, body) = transmit(to_bob).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    voice::sync(&h.state, community_id).await.unwrap();
    assert!(rig.audience(&id, alice.0, [bob.0]).await.is_empty());
    // ... and moving into one ends the whisper: back on the stage, the
    // channel hears her again, and so does the broadcast.
    join(&stage).await;
    voice::sync(&h.state, community_id).await.unwrap();
    assert_eq!(rig.audience(&id, alice.0, [bob.0]).await, [bob.0]);
    assert_eq!(
        carried().await,
        Some((Source::Screen, Some(Source::Microphone)))
    );

    if let Some((_, _, client)) = &e2e {
        // One socket sends both to Muster, as a client would: FFmpeg's
        // video, relayed, and 20 ms Opus frames.
        let relay = Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let target: std::net::SocketAddr = format!("127.0.0.1:{}", send.tuple().local_port())
            .parse()
            .unwrap();
        let relaying = tokio::spawn({
            let relay = relay.clone();
            async move {
                let mut buffer = [0_u8; 1500];
                let mut tick = tokio::time::interval(Duration::from_millis(20));
                let mut seq = 0_u16;
                loop {
                    tokio::select! {
                        got = relay.recv(&mut buffer) => {
                            let Ok(len) = got else { break };
                            let _ = relay.send_to(&buffer[..len], target).await;
                        }
                        _ = tick.tick() => {
                            seq = seq.wrapping_add(1);
                            let mut packet = vec![0x80, 111];
                            packet.extend_from_slice(&seq.to_be_bytes());
                            packet.extend_from_slice(&(u32::from(seq) * 960).to_be_bytes());
                            packet.extend_from_slice(&4243_u32.to_be_bytes());
                            packet.extend_from_slice(&[0xf8, 0xff, 0xfe]);
                            let _ = relay.send_to(&packet, target).await;
                        }
                    }
                }
            }
        });
        let mut sender = tokio::process::Command::new(client)
            .arg(relay.local_addr().unwrap().port().to_string())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let http = reqwest::Client::new();
        let deadline = Instant::now() + Duration::from_secs(40);
        let mut found = None;
        // The broadcast starts in the background; MediaMTX's playlist
        // appears once it has segments.
        while Instant::now() < deadline && found.is_none() {
            voice::sync(&h.state, community_id).await.unwrap();
            if let Some(url) = hls_url().await {
                let playlist = http.get(&url).send().await.unwrap();
                if playlist.status() == reqwest::StatusCode::OK {
                    let text = playlist.text().await.unwrap();
                    // The multivariant playlist names the video playlist,
                    // which lists segments once there are some.
                    if let Some(variant) = text
                        .lines()
                        .find(|line| !line.starts_with('#') && !line.is_empty())
                    {
                        let media_url = reqwest::Url::parse(&url).unwrap().join(variant).unwrap();
                        let media = http.get(media_url).send().await.unwrap();
                        if media.status() == reqwest::StatusCode::OK {
                            let listed = media.text().await.unwrap();
                            if listed.contains("#EXTINF") {
                                found = Some((url, text, listed));
                            }
                        }
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let (url, multivariant, listed) = found.expect("an HLS playlist with segments");
        assert!(url.contains("/muster/"), "{url}");
        assert!(multivariant.contains("avc1"), "H.264 in {multivariant}");
        assert!(multivariant.contains("opus"), "Opus in {multivariant}");
        println!(
            "{}",
            json!({ "hlsUrl": url, "segments": listed.matches("#EXTINF").count() })
        );
        // Turned off, the broadcast ends and its playlist goes.
        let (status, _, _) = h.call(Method::DELETE, &broadcast, Some(&owner), None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        voice::sync(&h.state, community_id).await.unwrap();
        assert_eq!(hls_url().await, None);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let status = http.get(&url).send().await.unwrap().status();
            if status == reqwest::StatusCode::NOT_FOUND {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the playlist outlived the broadcast: {status}"
            );
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        sender.kill().await.ok();
        relaying.abort();
    } else {
        // MediaMTX unreachable: the stream is listed, without HLS.
        tokio::time::sleep(Duration::from_millis(500)).await;
        voice::sync(&h.state, community_id).await.unwrap();
        assert_eq!(hls_url().await, None);
        let (status, _, _) = h.call(Method::DELETE, &broadcast, Some(&owner), None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }
    h.cleanup().await;
}

/// `MUSTER_WEB_ROOT`: the web client on every path the API does not take,
/// client routes getting `index.html`, hashed assets cached for a year, and
/// the API, missing assets and paths outside the directory still `404`.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn serves_the_web_client() {
    let _serial = serial().await;
    let root = std::env::temp_dir().join(format!("muster-web-{}", Uuid::now_v7()));
    std::fs::create_dir_all(root.join("assets")).unwrap();
    std::fs::write(
        root.join("index.html"),
        "<!doctype html><title>Muster</title>",
    )
    .unwrap();
    std::fs::write(root.join("assets/app-1a2b.js"), "console.log(1)").unwrap();
    let web = muster_server::web::Web::open(&root).unwrap();
    let h = Harness::build_with([127, 0, 1, 115], "", None, move |state| {
        state.with_web(Some(web))
    })
    .await;

    for path in ["/", "/channels/abc", "/c/one/two"] {
        let (status, headers, body) = h.call_raw(path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(body.contains("<title>Muster</title>"), "{path}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-cache", "{path}");
        assert!(
            headers[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        let csp = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(csp.contains("script-src 'self'"), "{csp}");
        assert!(csp.contains("frame-src https://player.twitch.tv"), "{csp}");
        assert!(csp.contains("frame-ancestors 'none'"), "{csp}");
    }
    // A new build shows on the next load, client routes included.
    std::fs::write(
        root.join("index.html"),
        "<!doctype html><title>Rebuilt</title>",
    )
    .unwrap();
    for path in ["/", "/channels/abc"] {
        let (status, _, body) = h.call_raw(path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(body.contains("<title>Rebuilt</title>"), "{path}: {body}");
    }
    let (status, headers, body) = h.call_raw("/assets/app-1a2b.js").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "console.log(1)");
    assert_eq!(
        headers[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    assert!(!headers.contains_key(header::CONTENT_SECURITY_POLICY));

    // Missing files with an extension, the API and escapes stay JSON 404s.
    for path in [
        "/assets/gone.js",
        "/favicon.ico",
        "/api/v1/nothing-here",
        "/api",
    ] {
        let (status, _, body) = h.call(Method::GET, path, None, None).await;
        assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    }
    // Nothing outside the directory is reachable.
    let secret = format!("secret-{}.txt", Uuid::now_v7());
    std::fs::write(root.parent().unwrap().join(&secret), "not for you").unwrap();
    for path in [
        format!("/../{secret}"),
        format!("/assets/../../{secret}"),
        format!("/%2e%2e/{secret}"),
        format!("/assets/%2e%2e/%2e%2e/{secret}"),
    ] {
        let (status, _, body) = h.call_raw(&path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert!(!body.contains("not for you"), "{path}");
    }
    std::fs::remove_file(root.parent().unwrap().join(&secret)).unwrap();
    let (status, _, body) = h.call(Method::POST, "/channels/abc", None, None).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED, "{body}");
    // The API is unchanged.
    let (status, _, body) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // A directory without index.html is refused at startup.
    std::fs::remove_file(root.join("index.html")).unwrap();
    assert!(muster_server::web::Web::open(&root).is_err());
    std::fs::remove_dir_all(&root).unwrap();
    h.cleanup().await;
}

/// A fake discovery indexer recording the body of each submission.
async fn fake_announce_indexer() -> (reqwest::Url, Arc<std::sync::Mutex<Vec<Value>>>) {
    let seen: Arc<std::sync::Mutex<Vec<Value>>> = Arc::default();
    let record = seen.clone();
    let app = Router::new().route(
        "/api/v1/directory/instances",
        axum::routing::post(
            move |muster_server::api::Json(body): muster_server::api::Json<Value>| {
                let record = record.clone();
                async move {
                    record.lock().unwrap().push(body);
                    StatusCode::CREATED
                }
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        reqwest::Url::parse(&format!("http://{address}")).unwrap(),
        seen,
    )
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn announces_when_public_listing_changes() {
    let _serial = serial().await;
    let (indexer, seen) = fake_announce_indexer().await;
    let mut h = Harness::build_with([127, 0, 1, 86], "", None, |state| {
        state
            .with_public_url(Some(
                reqwest::Url::parse("https://muster.example.org").unwrap(),
            ))
            .with_local_outbound()
            .unwrap()
    })
    .await;
    let hour = std::time::Duration::from_secs(3600);
    let announcer = tokio::spawn(muster_server::announce::run_timed(
        h.state.clone(),
        vec![indexer],
        muster_server::announce::Timing {
            first: std::time::Duration::from_millis(10),
            every: hour,
            retry: hour,
            recheck: hour,
        },
    ));
    let (_, admin) = h.account("announce_admin", true).await;
    let token = h.login(&admin).await;
    let settle = || tokio::time::sleep(std::time::Duration::from_millis(300));
    settle().await;
    assert!(seen.lock().unwrap().is_empty(), "not listed at start");

    let settings = |name: &str, listed: bool| {
        json!({
            "name": name, "description": "", "accentColor": null, "language": "en",
            "tags": [], "publicListing": listed, "showMemberCount": false,
        })
    };
    let put = |body: Value| {
        h.call(
            Method::PUT,
            "/api/v1/admin/instance",
            Some(&token),
            Some(body),
        )
    };
    let (status, _, body) = put(settings("Muster", true)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    settle().await;
    assert_eq!(
        *seen.lock().unwrap(),
        [json!({ "url": "https://muster.example.org" })]
    );

    let (status, _, _) = put(settings("Renamed", true)).await;
    assert_eq!(status, StatusCode::OK);
    settle().await;
    assert_eq!(
        seen.lock().unwrap().len(),
        1,
        "a rename alone announces nothing"
    );

    let (status, _, _) = put(settings("Renamed", false)).await;
    assert_eq!(status, StatusCode::OK);
    settle().await;
    assert_eq!(
        seen.lock().unwrap().len(),
        2,
        "turning listing off tells the indexer"
    );

    announcer.abort();
    h.cleanup().await;
}

/// Creates a community invite and returns its code and id.
async fn community_invite(
    h: &Harness,
    token: &str,
    community: &str,
    max_uses: i64,
) -> (String, Uuid) {
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/communities/{community}/invites"),
            Some(token),
            Some(json!({ "maxUses": max_uses })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    (
        body["code"].as_str().unwrap().to_owned(),
        body["id"].as_str().unwrap().parse().unwrap(),
    )
}

async fn is_member(h: &Harness, community: &str, user: &str) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM community_members WHERE community_id = $1 AND user_id = $2)",
    )
    .bind(community.parse::<Uuid>().unwrap())
    .bind(user.parse::<Uuid>().unwrap())
    .fetch_one(&h.pool)
    .await
    .unwrap()
}

async fn invite_uses(h: &Harness, invite: Uuid) -> i32 {
    sqlx::query_scalar("SELECT uses FROM community_invites WHERE id = $1")
        .bind(invite)
        .fetch_one(&h.pool)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn community_invite_registers_an_active_member() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 9, 1], "127.0.0.0/8").await;
    let (_, admin) = h.account("ci_admin", true).await;
    let token = h.login(&admin).await;
    let id = community(&h, &token, "Invite Wing").await;
    let (code, invite) = community_invite(&h, &token, &id, 10).await;
    for (n, policy) in ["invite", "application", "open"].into_iter().enumerate() {
        h.set_policy(&token, policy).await;
        let name = unique("ci_new");
        let (status, body) = h
            .register(&format!("127.0.9.{}", 10 + n), signup(&name, Some(&code)))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{policy}: {body}");
        assert_eq!(body["status"], "active", "{policy}: {body}");
        assert_eq!(body["joinedCommunityId"], id.as_str(), "{policy}: {body}");
        assert!(
            is_member(&h, &id, body["id"].as_str().unwrap()).await,
            "{policy}"
        );
        assert_eq!(invite_uses(&h, invite).await, n as i32 + 1);
        h.login(&name).await;
    }
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn a_fresh_server_lets_community_invites_in() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 9, 2], "127.0.0.0/8").await;
    // A new instance starts invite only: an invite always gets in.
    let default: String = sqlx::query_scalar(
        "SELECT column_default FROM information_schema.columns
         WHERE table_name = 'instance_settings' AND column_name = 'registration_policy'",
    )
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert!(default.contains("'invite'"), "{default}");
    let (_, admin) = h.account("ci_admin", true).await;
    let token = h.login(&admin).await;
    let id = community(&h, &token, "Fresh Wing").await;
    let (code, invite) = community_invite(&h, &token, &id, 10).await;
    let (status, body) = h
        .register("127.0.9.20", signup(&unique("ci_new"), Some(&code)))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "active", "{body}");
    assert_eq!(body["joinedCommunityId"], id.as_str(), "{body}");
    assert!(is_member(&h, &id, body["id"].as_str().unwrap()).await);
    assert_eq!(invite_uses(&h, invite).await, 1);
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn unusable_community_invite_creates_no_account() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 9, 3], "127.0.0.0/8").await;
    let (_, admin) = h.account("ci_admin", true).await;
    let token = h.login(&admin).await;
    h.set_policy(&token, "application").await;
    let cases = [
        (
            "revoked",
            "UPDATE community_invites SET revoked_at = now() WHERE id = $1",
            false,
        ),
        (
            "expired",
            "UPDATE community_invites SET created_at = now() - interval '2 minutes', expires_at = now() - interval '1 minute' WHERE id = $1",
            false,
        ),
        (
            "used up",
            "UPDATE community_invites SET uses = max_uses WHERE id = $1",
            false,
        ),
        (
            "suspended",
            "UPDATE communities SET status = 'suspended' WHERE id = (SELECT community_id FROM community_invites WHERE id = $1)",
            true,
        ),
        (
            "deleting",
            "UPDATE communities SET deleting_at = now() WHERE id = (SELECT community_id FROM community_invites WHERE id = $1)",
            true,
        ),
    ];
    for (n, (case, sql, _)) in cases.into_iter().enumerate() {
        let id = community(&h, &token, &format!("Unusable {n}")).await;
        let (code, invite) = community_invite(&h, &token, &id, 10).await;
        sqlx::query(sql)
            .bind(invite)
            .execute(&h.pool)
            .await
            .unwrap();
        let name = unique("ci_bad");
        let (status, body) = h
            .register(&format!("127.0.9.{}", 30 + n), signup(&name, Some(&code)))
            .await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
        assert!(
            body.to_string()
                .contains("Invalid, expired or already used up"),
            "{case}: {body}"
        );
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE username = $1)")
                .bind(&name)
                .fetch_one(&h.pool)
                .await
                .unwrap();
        assert!(!exists, "{case}: no account");
    }
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn last_community_invite_use_goes_to_one_registration() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 9, 4], "127.0.0.0/8").await;
    let (_, admin) = h.account("ci_admin", true).await;
    let token = h.login(&admin).await;
    h.set_policy(&token, "application").await;
    let id = community(&h, &token, "Last Seat").await;
    let (code, invite) = community_invite(&h, &token, &id, 1).await;
    let send = |client: &'static str, name: String| {
        let app = h.app.clone();
        let body = signup(&name, Some(&code));
        async move {
            let request = Request::post("/api/v1/auth/register")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-forwarded-for", client)
                .body(Body::from(body.to_string()))
                .unwrap();
            let response = app.oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        }
    };
    let (a, b) = tokio::join!(
        send("127.0.9.40", unique("ci_race")),
        send("127.0.9.41", unique("ci_race"))
    );
    for (_, body) in [&a, &b] {
        if let Some(id) = body["id"].as_str() {
            h.users.push(id.parse().unwrap());
        }
    }
    let created = [a.0, b.0]
        .iter()
        .filter(|s| **s == StatusCode::CREATED)
        .count();
    assert_eq!(created, 1, "{a:?} {b:?}");
    let refused = if a.0 == StatusCode::CREATED { &b } else { &a };
    assert_error(
        refused.0,
        &refused.1,
        StatusCode::BAD_REQUEST,
        "validation_failed",
    );
    assert_eq!(invite_uses(&h, invite).await, 1);
    let members: i64 =
        sqlx::query_scalar("SELECT count(*) FROM community_members WHERE community_id = $1")
            .bind(id.parse::<Uuid>().unwrap())
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!(members, 2, "owner and one newcomer");
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn invite_preview_names_the_community() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 9, 5]).await;
    let (_, admin) = h.account("pv_admin", true).await;
    let token = h.login(&admin).await;
    h.set_policy(&token, "application").await;
    let id = community(&h, &token, "Preview Wing").await;
    let (code, invite) = community_invite(&h, &token, &id, 3).await;

    let (status, _, body) = h
        .call(Method::GET, &format!("/api/v1/invites/{code}"), None, None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["communityName"], "Preview Wing");
    assert_eq!(body["communityTag"], "T1");
    assert!(body["serverName"].is_string(), "{body}");
    assert_eq!(body["registration"], "application");
    assert_eq!(body["usable"], true);

    sqlx::query("UPDATE community_invites SET revoked_at = now() WHERE id = $1")
        .bind(invite)
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, _, body) = h
        .call(Method::GET, &format!("/api/v1/invites/{code}"), None, None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["usable"], false);

    let unknown = Uuid::now_v7().simple().to_string();
    let (status, _, body) = h
        .call(
            Method::GET,
            &format!("/api/v1/invites/{unknown}"),
            None,
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, _, _) = h
        .call(Method::GET, "/api/v1/invites/not-a-code", None, None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    h.cleanup().await;
}

async fn create_community(h: &Harness, token: &str, name: &str) -> (StatusCode, Value) {
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities",
            Some(token),
            Some(json!({ "name": name, "tag": "one" })),
        )
        .await;
    (status, body)
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn one_community_per_server_made_by_an_admin() {
    let _serial = serial().await;
    let mut h =
        Harness::build_with([127, 0, 9, 6], "", None, |s| s.with_single_community(true)).await;
    let (_, admin) = h.account("one_admin", true).await;
    let (_, member) = h.account("one_member", false).await;
    let admin = h.login(&admin).await;
    let member = h.login(&member).await;

    let (status, _, body) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["singleCommunity"], true, "{body}");
    assert_eq!(body["hasCommunity"], false, "{body}");

    let (status, body) = create_community(&h, &member, "Not Yours").await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = create_community(&h, &admin, "The Wing").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["id"].as_str().unwrap().to_owned();
    let (status, body) = create_community(&h, &admin, "Second Wing").await;
    assert_error(status, &body, StatusCode::CONFLICT, "community_exists");
    assert_eq!(body["message"], "This server already has its community");

    let (status, _, _) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/communities/{id}/suspend"),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = create_community(&h, &admin, "Second Wing").await;
    assert_error(status, &body, StatusCode::CONFLICT, "community_exists");

    let (_, _, body) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert_eq!(body["hasCommunity"], true, "{body}");
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn first_community_is_created_once_under_concurrency() {
    let _serial = serial().await;
    let mut h =
        Harness::build_with([127, 0, 9, 7], "", None, |s| s.with_single_community(true)).await;
    let (_, a) = h.account("race_a", true).await;
    let (_, b) = h.account("race_b", true).await;
    let a = h.login(&a).await;
    let b = h.login(&b).await;
    let send = |token: String, name: &'static str| {
        let app = h.app.clone();
        async move {
            let request = Request::post("/api/v1/communities")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "name": name, "tag": "r" }).to_string()))
                .unwrap();
            app.oneshot(request).await.unwrap().status()
        }
    };
    let (x, y) = tokio::join!(send(a, "Race A"), send(b, "Race B"));
    let mut statuses = [x, y];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::CREATED, StatusCode::CONFLICT]);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM communities")
        .fetch_one(&h.pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn new_members_cannot_make_invites_by_default() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 9, 8]).await;
    let (_, owner) = h.account("trust_owner", false).await;
    let (_, member) = h.account("trust_member", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let id = community(&h, &owner, "Trust Wing").await;
    let permissions: Vec<String> = sqlx::query_scalar(
        "SELECT permissions FROM community_roles WHERE community_id = $1 AND is_default",
    )
    .bind(id.parse::<Uuid>().unwrap())
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert!(
        !permissions.contains(&"members.invite".to_owned()),
        "{permissions:?}"
    );
    let (code, _) = community_invite(&h, &owner, &id, 2).await;
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": code })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/communities/{id}/invites"),
            Some(&member),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    h.cleanup().await;
}

/// Registers a pending account under the `application` policy.
async fn pending_account(h: &mut Harness, client: &str) -> (String, String) {
    let name = unique("pend");
    let (status, body) = h.register(client, signup(&name, None)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "pending");
    (body["id"].as_str().unwrap().to_owned(), name)
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn approving_a_pending_account_admits_them() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 9, 9], "127.0.0.0/8").await;
    let (_, admin) = h.account("ap_admin", true).await;
    let token = h.login(&admin).await;
    h.set_policy(&token, "application").await;
    let id = community(&h, &token, "Approval Wing").await;
    let (user, name) = pending_account(&mut h, "127.0.9.50").await;

    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/users/{user}/approve"),
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "active");
    assert_eq!(body["joinedCommunityId"], id.as_str());
    assert!(is_member(&h, &id, &user).await);
    h.login(&name).await;

    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/users/{user}/approve"),
            Some(&token),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn approval_without_one_community_only_activates() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 9, 10], "127.0.0.0/8").await;
    let (_, admin) = h.account("ap_admin", true).await;
    let token = h.login(&admin).await;
    h.set_policy(&token, "application").await;

    let (user, _) = pending_account(&mut h, "127.0.9.60").await;
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/users/{user}/approve"),
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "active");
    assert!(body.get("joinedCommunityId").is_none(), "{body}");

    let a = community(&h, &token, "Wing A").await;
    let b = community(&h, &token, "Wing B").await;
    let (user, _) = pending_account(&mut h, "127.0.9.61").await;
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/users/{user}/approve"),
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("joinedCommunityId").is_none(), "{body}");
    assert!(!is_member(&h, &a, &user).await && !is_member(&h, &b, &user).await);
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn deny_disables_a_pending_account() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 9, 11], "127.0.0.0/8").await;
    let (_, admin) = h.account("ap_admin", true).await;
    let (member, _) = h.account("ap_member", false).await;
    let token = h.login(&admin).await;
    h.set_policy(&token, "application").await;
    let (user, name) = pending_account(&mut h, "127.0.9.70").await;

    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/users/{user}/deny"),
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "disabled");
    let (status, body) = h.try_login(&name, PASSWORD, None).await;
    assert_error(
        status,
        &body,
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
    );
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/users/{user}/deny"),
            Some(&token),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    // Only pending accounts are approved or denied.
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/users/{member}/approve"),
            Some(&token),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::CONFLICT, "conflict");
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn admin_page_has_approve_buttons() {
    let _serial = serial().await;
    let h = Harness::new([127, 0, 9, 12]).await;
    let (status, _, script) = h.call_raw("/admin/app.js").await;
    assert_eq!(status, StatusCode::OK);
    assert!(script.contains("/approve"), "approve wired");
    assert!(script.contains("/deny"), "deny wired");
    assert!(
        script.contains("Their account is disabled."),
        "deny confirm copy"
    );
    let (_, _, page) = h.call_raw("/admin").await;
    assert!(
        page.contains("id=\"show-pending\""),
        "pending count opens the list"
    );
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn single_use_invite_still_opens_its_community_after_sign_up() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 9, 13], "127.0.0.0/8").await;
    let (_, admin) = h.account("su_admin", true).await;
    let token = h.login(&admin).await;
    h.set_policy(&token, "application").await;
    let id = community(&h, &token, "Single Use").await;
    let (code, _) = community_invite(&h, &token, &id, 1).await;
    let name = unique("su_new");
    let (status, body) = h.register("127.0.9.80", signup(&name, Some(&code))).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let newcomer = h.login(&name).await;
    // The client joins with the same code after signing in: a member gets
    // their community back even though the code is now used up.
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&newcomer),
            Some(json!({ "code": code })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["id"], id.as_str());
    // Someone else still finds the used-up code unusable.
    let (_, other) = h.account("su_other", false).await;
    let other = h.login(&other).await;
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&other),
            Some(json!({ "code": code })),
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn invites_stop_working_when_their_maker_loses_the_permission() {
    let _serial = serial().await;
    let mut h = Harness::behind([127, 0, 9, 14], "127.0.0.0/8").await;
    let (_, admin) = h.account("lp_admin", true).await;
    let (_, member) = h.account("lp_member", false).await;
    let (_, joiner) = h.account("lp_joiner", false).await;
    let token = h.login(&admin).await;
    let member = h.login(&member).await;
    let joiner = h.login(&joiner).await;
    h.set_policy(&token, "application").await;
    let id = community(&h, &token, "Trust Lost").await;
    let set_default = |permissions: Value| {
        let h = &h;
        let token = token.clone();
        let id = id.clone();
        async move {
            sqlx::query("UPDATE community_roles SET permissions = ARRAY(SELECT jsonb_array_elements_text($2)) WHERE community_id = $1 AND is_default")
                .bind(id.parse::<Uuid>().unwrap())
                .bind(permissions)
                .execute(&h.pool)
                .await
                .unwrap();
            let _ = token;
        }
    };
    set_default(json!(["members.invite", "channels.view"])).await;
    let (owner_code, _) = community_invite(&h, &token, &id, 5).await;
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": owner_code })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (code, _) = community_invite(&h, &member, &id, 5).await;
    set_default(json!(["channels.view"])).await;

    let (status, body) = h
        .register("127.0.9.90", signup(&unique("lp_new"), Some(&code)))
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    let (status, _, body) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&joiner),
            Some(json!({ "code": code })),
        )
        .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (_, _, body) = h
        .call(Method::GET, &format!("/api/v1/invites/{code}"), None, None)
        .await;
    assert_eq!(body["usable"], false, "{body}");
    // The owner's own invite keeps working.
    let (status, body) = h
        .register("127.0.9.91", signup(&unique("lp_new"), Some(&owner_code)))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    h.cleanup().await;
}

/// Joining by approved application or by being handed the community records
/// the join like every other way in: the `member.join` audit entry and the
/// `member.joined` webhook.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn every_way_in_records_the_join() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 9, 80]).await;
    let (_, owner_name) = h.account("jowner", false).await;
    let (applicant, applicant_name) = h.account("japply", false).await;
    let (heir, _) = h.account("jheir", false).await;
    let (_, admin_name) = h.account("jadmin", true).await;
    let owner = h.login(&owner_name).await;
    let applicant_token = h.login(&applicant_name).await;
    let admin = h.login(&admin_name).await;
    let id = community(&h, &owner, "Joining Unit").await;
    let base = format!("/api/v1/communities/{id}");
    let community_id = Uuid::parse_str(&id).unwrap();
    let (status, _, hook) = h
        .call(
            Method::POST,
            &format!("{base}/outgoing-webhooks"),
            Some(&owner),
            Some(json!({ "url": "https://hooks.example.org/j", "events": ["member.joined"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{hook}");
    let joined = |user: Uuid| {
        let pool = h.pool.clone();
        async move {
            let audited: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM community_audit
                 WHERE community_id = $1 AND actor_id = $2 AND action = 'member.join'",
            )
            .bind(community_id)
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
            let via: Option<String> = sqlx::query_scalar(
                "SELECT envelope -> 'data' ->> 'via' FROM outbox_events
                 WHERE type = 'member.joined' AND community_id = $1
                   AND envelope -> 'resource' ->> 'id' = $2",
            )
            .bind(community_id)
            .bind(user.to_string())
            .fetch_optional(&pool)
            .await
            .unwrap();
            (audited, via)
        }
    };

    // An approved application.
    let (status, _, _) = h
        .call(
            Method::PUT,
            &format!("{base}/recruitment"),
            Some(&owner),
            Some(json!({ "recruitment": "application", "applicationQuestions": ["Why?"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, applied) = h
        .call(
            Method::POST,
            &format!("{base}/apply"),
            Some(&applicant_token),
            Some(json!({ "answers": ["Because"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{applied}");
    let application = applied["application"]["id"].as_str().unwrap();
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("{base}/applications/{application}/approve"),
            Some(&owner),
            None,
        )
        .await;
    assert!(status.is_success(), "{status} {body}");
    assert_eq!(joined(applicant).await, (1, Some("application".to_owned())));

    // Handed the community by an instance administrator, not yet a member.
    let (status, _, body) = h
        .call(
            Method::POST,
            &format!("/api/v1/admin/communities/{id}/owner"),
            Some(&admin),
            Some(json!({ "userId": heir })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(joined(heir).await, (1, Some("transfer".to_owned())));

    sqlx::query("DELETE FROM outgoing_webhooks WHERE id = $1")
        .bind(Uuid::parse_str(hook["id"].as_str().unwrap()).unwrap())
        .execute(&h.pool)
        .await
        .unwrap();
    h.cleanup().await;
}

/// A community can start as one of the server's kinds: its categories and
/// channels in order, staff-only channels restricted, nothing else.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn starter_kinds_lay_out_new_communities() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 9, 81]).await;
    let (_, owner_name) = h.account("kowner", true).await;
    let (member, member_name) = h.account("kmember", false).await;
    let (moderator, moderator_name) = h.account("kmod", false).await;
    let owner = h.login(&owner_name).await;
    let member_token = h.login(&member_name).await;
    let moderator_token = h.login(&moderator_name).await;
    let items = |body: &Value| -> Vec<Value> {
        body.get("items")
            .and_then(Value::as_array)
            .or_else(|| body.as_array())
            .cloned()
            .unwrap()
    };

    let (status, _, kinds) = h
        .call(Method::GET, "/api/v1/communities/kinds", Some(&owner), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{kinds}");
    let kinds = items(&kinds);
    let ids: Vec<_> = kinds.iter().map(|k| k["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["milsim", "clan", "friends", "creator", "blank"]);
    let milsim = &kinds[0];
    assert_eq!(milsim["name"], "Milsim unit");
    let categories: Vec<_> = milsim["categories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(categories, ["Information", "Operations", "Voice"]);
    assert_eq!(
        milsim["categories"][2]["channels"],
        json!([
            { "type": "net", "name": "command net" },
            { "type": "voice", "name": "alpha squad" },
            { "type": "voice", "name": "bravo squad" }
        ])
    );
    assert_eq!(kinds[4]["categories"], json!([]));

    let create = |kind: Option<&str>| {
        let mut body = json!({ "name": "Kind Unit", "tag": "KU" });
        if let Some(kind) = kind {
            body["kind"] = json!(kind);
        }
        h.call(
            Method::POST,
            "/api/v1/communities",
            Some(&owner),
            Some(body),
        )
    };
    let (status, _, body) = create(Some("nope")).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["kind"].is_string(), "{body}");

    let (status, _, created) = create(Some("milsim")).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["id"].as_str().unwrap().to_owned();
    let community = Uuid::parse_str(&id).unwrap();
    let base = format!("/api/v1/communities/{id}");
    let (_, _, cats) = h
        .call(
            Method::GET,
            &format!("{base}/categories"),
            Some(&owner),
            None,
        )
        .await;
    let mut cats = items(&cats);
    cats.sort_by_key(|c| c["position"].as_i64().unwrap());
    let cat_names: Vec<_> = cats.iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(cat_names, ["Information", "Operations", "Voice"]);
    let (_, _, channels) = h
        .call(Method::GET, &format!("{base}/channels"), Some(&owner), None)
        .await;
    let channels = items(&channels);
    let mut laid: Vec<(usize, i64, String, String)> = channels
        .iter()
        .map(|c| {
            assert!(c["groupId"].is_null(), "{c}");
            let cat = cats
                .iter()
                .position(|k| k["id"] == c["categoryId"])
                .expect("every starter channel has a category");
            (
                cat,
                c["position"].as_i64().unwrap(),
                c["type"].as_str().unwrap().to_owned(),
                c["name"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    laid.sort();
    let laid: Vec<_> = laid
        .iter()
        .map(|(_, _, t, n)| (t.as_str(), n.as_str()))
        .collect();
    assert_eq!(
        laid,
        [
            ("announcement", "announcements"),
            ("rules", "rules"),
            ("application", "applications"),
            ("calendar", "operations"),
            ("documents", "briefings"),
            ("text", "general"),
            ("net", "command net"),
            ("voice", "alpha squad"),
            ("voice", "bravo squad"),
        ]
    );
    let channel_id = |name: &str| {
        channels
            .iter()
            .find(|c| c["name"] == name)
            .map(|c| Uuid::parse_str(c["id"].as_str().unwrap()).unwrap())
            .unwrap()
    };
    let overrides = |channel: Uuid| {
        let pool = h.pool.clone();
        async move {
            let mut rows: Vec<(String, Vec<String>, Vec<String>)> = sqlx::query_as(
                "SELECT r.name, o.allow, o.deny FROM permission_overrides o
                 JOIN community_roles r ON r.id = o.role_id WHERE o.channel_id = $1",
            )
            .bind(channel)
            .fetch_all(&pool)
            .await
            .unwrap();
            rows.sort();
            rows
        }
    };
    let staff = |perm: &str| {
        let p = vec![perm.to_owned()];
        vec![
            ("Admin".to_owned(), p.clone(), vec![]),
            ("Moderator".to_owned(), p.clone(), vec![]),
            ("Officer".to_owned(), p.clone(), vec![]),
            ("everyone".to_owned(), vec![], p),
        ]
    };
    assert_eq!(
        overrides(channel_id("operations")).await,
        staff("messages.send")
    );
    assert_eq!(
        overrides(channel_id("command net")).await,
        staff("net.transmit")
    );
    assert_eq!(overrides(channel_id("general")).await, vec![]);
    let creates: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM community_audit WHERE community_id = $1 AND action = 'channel.create'",
    )
    .bind(community)
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert_eq!(creates, 0);

    // A member cannot schedule operations; a moderator can.
    for user in [member, moderator] {
        sqlx::query("INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)")
            .bind(community)
            .bind(user)
            .execute(&h.pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "INSERT INTO community_member_roles (community_id, user_id, role_id)
         SELECT $1, $2, id FROM community_roles WHERE community_id = $1 AND name = 'Moderator'",
    )
    .bind(community)
    .bind(moderator)
    .execute(&h.pool)
    .await
    .unwrap();
    let event = json!({
        "title": "Op Anvil", "start": "2030-01-05T18:00:00Z", "durationMinutes": 120,
        "timeZone": "UTC"
    });
    let events = format!("/api/v1/channels/{}/events", channel_id("operations"));
    let (status, _, body) = h
        .call(
            Method::POST,
            &events,
            Some(&member_token),
            Some(event.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, body) = h
        .call(Method::POST, &events, Some(&moderator_token), Some(event))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // No kind: today's empty community.
    sqlx::query("DELETE FROM communities WHERE id = $1")
        .bind(community)
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, _, created) = create(None).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let (_, _, channels) = h
        .call(
            Method::GET,
            &format!(
                "/api/v1/communities/{}/channels",
                created["id"].as_str().unwrap()
            ),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(items(&channels).len(), 0);
    h.cleanup().await;
}

/// Owners and admins give the community and its groups their own icons;
/// members see them.
#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn community_and_group_icons() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 9, 82]).await;
    let (_, owner_name) = h.account("iowner", false).await;
    let (member, member_name) = h.account("imember", false).await;
    let owner = h.login(&owner_name).await;
    let member_token = h.login(&member_name).await;
    let id = community(&h, &owner, "Icon Wing").await;
    let base = format!("/api/v1/communities/{id}");
    let community_id = Uuid::parse_str(&id).unwrap();
    sqlx::query("INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)")
        .bind(community_id)
        .bind(member)
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, _, group) = h
        .call(
            Method::POST,
            &format!("{base}/groups"),
            Some(&owner),
            Some(json!({ "name": "Arma 3", "game": "Arma 3" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{group}");
    let group_id = group["id"].as_str().unwrap().to_owned();
    let png: Vec<u8> = [b"\x89PNG\r\n\x1a\n".as_slice(), &[7; 100]].concat();
    let put = |token: &str, path: String, bytes: Vec<u8>| {
        let request = Request::builder()
            .method(Method::PUT)
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "image/png")
            .header(header::CONTENT_LENGTH, bytes.len())
            .body(Body::from(bytes))
            .unwrap();
        let h = &h;
        async move {
            let (status, _, body) = h.send(request).await;
            (status, body)
        }
    };
    let icon_rows = |group: Option<Uuid>| {
        let pool = h.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM icons WHERE community_id = $1 AND group_id IS NOT DISTINCT FROM $2",
            )
            .bind(community_id)
            .bind(group)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };

    let (status, _) = put(&member_token, format!("{base}/icon"), png.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, first) = put(&owner, format!("{base}/icon"), png.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let first_id = first["iconId"].as_str().unwrap().to_owned();
    let (_, _, shown) = h.call(Method::GET, &base, Some(&member_token), None).await;
    assert_eq!(shown["iconId"], first_id.as_str());
    let request = Request::builder()
        .uri(format!("/api/v1/icons/{first_id}"))
        .header(header::AUTHORIZATION, format!("Bearer {member_token}"))
        .body(Body::empty())
        .unwrap();
    let response = h.app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");

    // Replacing keeps one icon and queues the old one's bytes for deletion.
    let (status, second) = put(&owner, format!("{base}/icon"), png.clone()).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_ne!(second["iconId"], first_id.as_str());
    assert_eq!(icon_rows(None).await, 1);
    let queued: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM file_deletions WHERE id = $1)")
            .bind(Uuid::parse_str(&first_id).unwrap())
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert!(queued);

    // With the quota exactly full, a same-size replacement still fits: the old icon's bytes go.
    let quota: i64 = sqlx::query_scalar("SELECT community_storage_bytes FROM instance_settings")
        .fetch_one(&h.pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE instance_settings SET community_storage_bytes =
           (SELECT COALESCE(sum(size_bytes), 0) FROM icons WHERE community_id = $1)",
    )
    .bind(community_id)
    .execute(&h.pool)
    .await
    .unwrap();
    let (status, third) = put(&owner, format!("{base}/icon"), png.clone()).await;
    sqlx::query("UPDATE instance_settings SET community_storage_bytes = $1")
        .bind(quota)
        .execute(&h.pool)
        .await
        .unwrap();
    assert_eq!(status, StatusCode::OK, "{third}");

    let (status, body) = put(
        &owner,
        format!("{base}/icon"),
        b"not an image at all".to_vec(),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["body"].is_string(), "{body}");

    // A group's icon, gone with the group.
    let (status, icon) = put(
        &owner,
        format!("{base}/groups/{group_id}/icon"),
        png.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{icon}");
    let (_, _, groups) = h
        .call(Method::GET, &format!("{base}/groups"), Some(&owner), None)
        .await;
    let listed = groups["items"]
        .as_array()
        .or_else(|| groups.as_array())
        .unwrap()
        .iter()
        .find(|g| g["id"] == group_id.as_str())
        .cloned()
        .unwrap();
    assert_eq!(listed["iconId"], icon["iconId"]);
    let group_uuid = Uuid::parse_str(&group_id).unwrap();
    assert_eq!(icon_rows(Some(group_uuid)).await, 1);
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("{base}/groups/{group_id}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(icon_rows(Some(group_uuid)).await, 0);

    // Removing frees space, so it works even when the community is over its quota.
    let quota: i64 = sqlx::query_scalar("SELECT community_storage_bytes FROM instance_settings")
        .fetch_one(&h.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE instance_settings SET community_storage_bytes = 1")
        .execute(&h.pool)
        .await
        .unwrap();
    let (status, _, body) = h
        .call(Method::DELETE, &format!("{base}/icon"), Some(&owner), None)
        .await;
    sqlx::query("UPDATE instance_settings SET community_storage_bytes = $1")
        .bind(quota)
        .execute(&h.pool)
        .await
        .unwrap();
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (_, _, shown) = h.call(Method::GET, &base, Some(&owner), None).await;
    assert!(shown["iconId"].is_null(), "{shown}");
    let (status, _, _) = h
        .call(Method::DELETE, &format!("{base}/icon"), Some(&owner), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM community_audit WHERE community_id = $1 AND action LIKE '%icon%'",
    )
    .bind(community_id)
    .fetch_all(&h.pool)
    .await
    .unwrap();
    for action in [
        "community.icon.update",
        "community.icon.remove",
        "group.icon.update",
    ] {
        assert!(
            actions.iter().any(|a| a == action),
            "{action} in {actions:?}"
        );
    }
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn document_order() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 9, 83]).await;
    let (_, owner) = h.account("do_owner", false).await;
    let (_, member) = h.account("do_member", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let unit = community(&h, &owner, "Order Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, wiki) = h
        .call(
            Method::POST,
            &format!("{base}/channels"),
            Some(&owner),
            Some(json!({ "type": "documents", "name": "wiki" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{wiki}");
    let docs = format!(
        "/api/v1/channels/{}/documents",
        wiki["id"].as_str().unwrap()
    );
    let call = |method: Method, path: String, token: &str, body: Option<Value>| {
        let (h, token) = (&h, token.to_owned());
        async move {
            let (status, _, body) = h.call(method, &path, Some(&token), body).await;
            (status, body)
        }
    };
    let doc = |id: &Value| format!("/api/v1/documents/{}", id.as_str().unwrap());
    // The list is flat; clients group it by parent, keeping its order.
    let titles = |list: &Value| -> Vec<String> {
        list.as_array()
            .unwrap()
            .iter()
            .filter(|n| n["parentId"].is_null())
            .map(|n| n["title"].as_str().unwrap().to_owned())
            .collect()
    };

    // New pages go to the bottom of their level, not alphabetical.
    let mut made = Vec::new();
    for title in ["Zeta", "Alpha", "Mid"] {
        let (status, node) = call(
            Method::POST,
            docs.clone(),
            &owner,
            Some(json!({ "title": title })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{node}");
        made.push(node);
    }
    let [zeta, alpha, mid] = [made[0].clone(), made[1].clone(), made[2].clone()];
    assert_eq!(
        [&zeta["position"], &alpha["position"], &mid["position"]],
        [&json!(0), &json!(1), &json!(2)]
    );
    let (_, list) = call(Method::GET, docs.clone(), &owner, None).await;
    assert_eq!(titles(&list), ["Zeta", "Alpha", "Mid"]);
    let (status, child) = call(
        Method::POST,
        docs.clone(),
        &owner,
        Some(json!({ "title": "Child", "parentId": alpha["id"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{child}");
    assert_eq!(child["position"], 0);

    // Editors reorder.
    for (node, position) in [(&mid, 0), (&zeta, 1), (&alpha, 2)] {
        let (status, body) = call(
            Method::PATCH,
            doc(&node["id"]),
            &owner,
            Some(json!({ "position": position })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["position"], position);
    }
    let (_, list) = call(Method::GET, docs.clone(), &owner, None).await;
    assert_eq!(titles(&list), ["Mid", "Zeta", "Alpha"]);

    // A page moved to another level goes to its bottom.
    let (status, moved) = call(
        Method::PATCH,
        doc(&child["id"]),
        &owner,
        Some(json!({ "parentId": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(moved["position"], 3);
    let (_, list) = call(Method::GET, docs.clone(), &owner, None).await;
    assert_eq!(titles(&list), ["Mid", "Zeta", "Alpha", "Child"]);

    let (status, body) = call(
        Method::PATCH,
        doc(&mid["id"]),
        &owner,
        Some(json!({ "position": -1 })),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["position"].is_string(), "{body}");
    // Readers (and non-editors) see only published pages.
    for node in [&alpha, &mid] {
        let (status, body) = call(
            Method::POST,
            format!("{}/publish", doc(&node["id"])),
            &owner,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, body) = call(
        Method::PATCH,
        doc(&mid["id"]),
        &member,
        Some(json!({ "position": 0 })),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    let (_, list) = call(Method::GET, docs.clone(), &member, None).await;
    assert_eq!(titles(&list), ["Mid", "Alpha"]);
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn community_voice_quality() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 9, 84]).await;
    let (_, owner) = h.account("vq_owner", false).await;
    let (_, member) = h.account("vq_member", false).await;
    let owner = h.login(&owner).await;
    let member = h.login(&member).await;
    let unit = community(&h, &owner, "Quality Unit").await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (_, _, body) = h.call(Method::GET, &base, Some(&owner), None).await;
    assert_eq!(body["voiceQuality"], "standard", "{body}");
    let put = |token: &str, body: Value| {
        let (h, base, token) = (&h, &base, token.to_owned());
        async move {
            let (status, _, body) = h.call(Method::PUT, base, Some(&token), Some(body)).await;
            (status, body)
        }
    };
    let (status, body) = put(
        &owner,
        json!({ "name": "Quality Unit", "tag": "t1", "voiceQuality": "studio" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["voiceQuality"], "studio");
    // An app that doesn't know the setting keeps it.
    let (status, body) = put(&owner, json!({ "name": "Quality Unit", "tag": "t1" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["voiceQuality"], "studio");
    let (_, _, body) = h.call(Method::GET, &base, Some(&member), None).await;
    assert_eq!(body["voiceQuality"], "studio");

    let (status, body) = put(
        &owner,
        json!({ "name": "Quality Unit", "tag": "t1", "voiceQuality": "ultra" }),
    )
    .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["voiceQuality"].is_string(), "{body}");
    let (status, body) = put(
        &member,
        json!({ "name": "Quality Unit", "tag": "t1", "voiceQuality": "low" }),
    )
    .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn channel_voice_quality() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 9, 85]).await;
    let (_, owner) = h.account("cvq_owner", false).await;
    let owner = h.login(&owner).await;
    let unit = community(&h, &owner, "Channel Quality").await;
    let base = format!("/api/v1/communities/{unit}/channels");
    let make = |kind: &'static str| {
        let (h, owner, base) = (&h, &owner, &base);
        async move {
            let (status, _, body) = h
                .call(
                    Method::POST,
                    base,
                    Some(owner),
                    Some(json!({ "type": kind, "name": kind })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            body
        }
    };
    let voice = make("voice").await;
    let stream = make("stream").await;
    let text = make("text").await;
    assert_eq!(stream["voiceQuality"], Value::Null, "{stream}");
    let put = |channel: &Value, extra: Value| {
        let (h, owner) = (&h, &owner);
        let path = format!("{base}/{}", channel["id"].as_str().unwrap());
        let mut body = json!({ "name": channel["name"], "topic": "" });
        for (k, v) in extra.as_object().unwrap() {
            body[k] = v.clone();
        }
        async move {
            let (status, _, body) = h.call(Method::PUT, &path, Some(owner), Some(body)).await;
            (status, body)
        }
    };
    let (status, body) = put(&voice, json!({ "voiceQuality": "low" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["voiceQuality"], "low");
    // An app that doesn't know the setting keeps it.
    let (status, body) = put(&voice, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["voiceQuality"], "low");
    let (status, body) = put(&voice, json!({ "voiceQuality": null })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["voiceQuality"], Value::Null);
    let (status, body) = put(&voice, json!({ "voiceQuality": "loud" })).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["voiceQuality"].is_string(), "{body}");
    let (status, body) = put(&text, json!({ "voiceQuality": "low" })).await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    assert!(body["fields"]["voiceQuality"].is_string(), "{body}");
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn capabilities_publish_the_audio_ceiling() {
    let _serial = serial().await;
    let h = Harness::new([127, 0, 9, 86]).await;
    let (status, _, body) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["limits"]["maxAudioKbps"], 256, "{body}");
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DATABASE_URL)"]
async fn voice_join_reports_the_audio_limit() {
    let _serial = serial().await;
    let rig = Rig::start().await;
    let media = rig.media.clone();
    let mut h = Harness::build_with([127, 0, 9, 87], "", None, move |state| {
        state.with_media(Some(media))
    })
    .await;
    let (_, owner) = h.account("vjl_owner", false).await;
    let owner = h.login(&owner).await;
    let id = community(&h, &owner, "Voice Limit").await;
    let (status, _, channel) = h
        .call(
            Method::POST,
            &format!("/api/v1/communities/{id}/channels"),
            Some(&owner),
            Some(json!({ "type": "voice", "name": "ops" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{channel}");
    let (status, _, joined) = h
        .call(
            Method::POST,
            &format!(
                "/api/v1/voice/channels/{}/join",
                channel["id"].as_str().unwrap()
            ),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{joined}");
    assert_eq!(joined["audio"], json!({ "maxKbps": 64, "stereo": false }));
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn bandwidth_test() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 9, 88]).await;
    let (_, owner) = h.account("bw_owner", false).await;
    let owner = h.login(&owner).await;
    let path = "/api/v1/voice/bandwidth-test";
    let upload = |token: Option<&str>, size: usize| {
        let mut request = Request::builder().method(Method::POST).uri(path);
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let request = request
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::from(vec![7_u8; size]))
            .unwrap();
        let h = &h;
        async move {
            let (status, _, body) = h.send(request).await;
            (status, body)
        }
    };

    let (status, body) = upload(Some(&owner), 100_000).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["bytes"], 100_000);
    assert!(body["micros"].as_u64().is_some(), "{body}");
    let (status, _) = upload(Some(&owner), 300_000).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    let (status, _, body) = h.call(Method::GET, path, Some(&owner), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _) = upload(None, 10).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = h.call(Method::GET, path, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 40 uploads a minute: two so far, then 38 more, then refused.
    for _ in 0..38 {
        let (status, body) = upload(Some(&owner), 10).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, body) = upload(Some(&owner), 10).await;
    assert_error(status, &body, StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    h.cleanup().await;
}

/// A community with an owner, a member and one forum channel, for the
/// classic-forum tests: `(owner, member, community, forum)`, tokens first.
async fn forum_unit(h: &mut Harness, prefix: &str) -> (String, String, String, String) {
    let (_, owner_name) = h.account(&format!("{prefix}_owner"), false).await;
    let (_, member_name) = h.account(&format!("{prefix}_member"), false).await;
    let owner = h.login(&owner_name).await;
    let member = h.login(&member_name).await;
    let unit = community(h, &owner, &format!("{prefix} unit")).await;
    let base = format!("/api/v1/communities/{unit}");
    let (_, _, invite) = h
        .call(
            Method::POST,
            &format!("{base}/invites"),
            Some(&owner),
            Some(json!({ "maxUses": 1 })),
        )
        .await;
    let (status, _, _) = h
        .call(
            Method::POST,
            "/api/v1/communities/join",
            Some(&member),
            Some(json!({ "code": invite["code"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, forum) = h
        .call(
            Method::POST,
            &format!("{base}/channels"),
            Some(&owner),
            Some(json!({ "type": "forum", "name": "help" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{forum}");
    let forum = forum["id"].as_str().unwrap().to_owned();
    (owner, member, unit, forum)
}

/// Starts a topic in `forum` as `token`; returns its id.
async fn start_topic(h: &Harness, token: &str, forum: &str, title: &str) -> String {
    let (status, _, thread) = h
        .call(
            Method::POST,
            &format!("/api/v1/channels/{forum}/threads"),
            Some(token),
            Some(json!({ "title": title, "body": format!("{title} body") })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{thread}");
    thread["id"].as_str().unwrap().to_owned()
}

/// Replies to `thread` as `token`: `(status, post)`.
async fn reply_to(h: &Harness, token: &str, thread: &str, body: &str) -> (StatusCode, Value) {
    let (status, _, post) = h
        .call(
            Method::POST,
            &format!("/api/v1/threads/{thread}/posts"),
            Some(token),
            Some(json!({ "body": body })),
        )
        .await;
    (status, post)
}

/// The post numbers of `thread`'s first page of posts, in order.
async fn post_numbers(h: &Harness, token: &str, thread: &str) -> Vec<i64> {
    let (status, _, page) = h
        .call(
            Method::GET,
            &format!("/api/v1/threads/{thread}/posts"),
            Some(token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|post| post["postNumber"].as_i64().expect("postNumber"))
        .collect()
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn forum_post_numbers() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 9, 89]).await;
    let (owner, member, _, forum) = forum_unit(&mut h, "fpn").await;
    let topic = start_topic(&h, &owner, &forum, "Numbers").await;
    let (status, second) = reply_to(&h, &member, &topic, "two").await;
    assert_eq!(status, StatusCode::CREATED, "{second}");
    assert_eq!(second["postNumber"], 2);
    let (status, _) = reply_to(&h, &member, &topic, "three").await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(post_numbers(&h, &member, &topic).await, [1, 2, 3]);

    // Deleting #2 leaves a gap: numbers are never reused or shifted.
    let (status, _, _) = h
        .call(
            Method::DELETE,
            &format!("/api/v1/messages/{}", second["id"].as_str().unwrap()),
            Some(&member),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, fourth) = reply_to(&h, &member, &topic, "four").await;
    assert_eq!(fourth["postNumber"], 4);
    assert_eq!(post_numbers(&h, &member, &topic).await, [1, 3, 4]);

    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn concurrent_replies_get_distinct_numbers() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 9, 90]).await;
    let (owner, member, _, forum) = forum_unit(&mut h, "fcr").await;
    let topic = start_topic(&h, &owner, &forum, "Race").await;
    let replies = (0..8).map(|i| {
        let token = if i % 2 == 0 { &owner } else { &member };
        let (h, topic) = (&h, &topic);
        async move { reply_to(h, token, topic, &format!("reply {i}")).await }
    });
    let mut numbers: Vec<i64> = futures_util::future::join_all(replies)
        .await
        .into_iter()
        .map(|(status, post)| {
            assert_eq!(status, StatusCode::CREATED, "{post}");
            post["postNumber"].as_i64().unwrap()
        })
        .collect();
    numbers.sort_unstable();
    assert_eq!(numbers, (2..=9).collect::<Vec<_>>());

    // A refused reply (locked topic) takes no number.
    let (status, _, _) = h
        .call(
            Method::PATCH,
            &format!("/api/v1/threads/{topic}"),
            Some(&owner),
            Some(json!({ "locked": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = reply_to(&h, &member, &topic, "too late").await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, moderator) = reply_to(&h, &owner, &topic, "closing note").await;
    assert_eq!(status, StatusCode::CREATED, "{moderator}");
    assert_eq!(moderator["postNumber"], 10);
    h.cleanup().await;
}

/// Adds replies #from..=#to to `thread` straight in the database, by
/// `author`, one second apart, so paging tests stay under the send limit.
async fn seed_replies(h: &Harness, thread: &str, author: Uuid, from: i32, to: i32) {
    let thread = Uuid::parse_str(thread).unwrap();
    for number in from..=to {
        sqlx::query(
            "INSERT INTO messages (id, channel_id, thread_id, author_id, body, post_number, created_at)
             SELECT $1, channel_id, id, $2, $3, $4, now() + make_interval(secs => $4)
             FROM forum_threads WHERE id = $5",
        )
        .bind(Uuid::now_v7())
        .bind(author)
        .bind(format!("reply {number}"))
        .bind(number)
        .bind(thread)
        .execute(&h.pool)
        .await
        .unwrap();
    }
    sqlx::query("UPDATE forum_threads SET last_post_number = $2 WHERE id = $1")
        .bind(thread)
        .bind(to)
        .execute(&h.pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn forum_pages() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 9, 91]).await;
    let (owner, member, _, forum) = forum_unit(&mut h, "fpg").await;
    let mut topics = Vec::new();
    for i in 0..30 {
        let token = if i < 15 { &owner } else { &member };
        topics.push(start_topic(&h, token, &forum, &format!("Topic {i:02}")).await);
    }
    // Topic 00 is pinned; the rest are ordered by activity, newest first.
    let (status, _, _) = h
        .call(
            Method::PATCH,
            &format!("/api/v1/threads/{}", topics[0]),
            Some(&owner),
            Some(json!({ "pinned": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let page = |n: &str| {
        let (h, member, forum) = (&h, &member, &forum);
        let path = format!("/api/v1/channels/{forum}/threads?page={n}");
        async move {
            let (status, _, body) = h.call(Method::GET, &path, Some(member), None).await;
            (status, body)
        }
    };
    let (status, first) = page("1").await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["items"].as_array().unwrap().len(), 25);
    assert_eq!(
        (
            first["page"].clone(),
            first["pageCount"].clone(),
            first["total"].clone()
        ),
        (json!(1), json!(2), json!(30))
    );
    assert_eq!(first["items"][0]["id"], topics[0].as_str());
    assert_eq!(first["items"][0]["pinned"], true);
    assert_eq!(first["items"][1]["title"], "Topic 29");
    let (_, second) = page("2").await;
    assert_eq!(second["items"].as_array().unwrap().len(), 5);
    let (_, beyond) = page("3").await;
    assert_eq!(beyond["items"], json!([]));
    assert_eq!(beyond["pageCount"], 2);
    for bad in ["0", "x"] {
        let (status, body) = page(bad).await;
        assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");
    }

    // A card: preview, last post, who replied.
    let (status, _, heading) = h
        .call(
            Method::POST,
            &format!("/api/v1/channels/{forum}/threads"),
            Some(&owner),
            Some(json!({ "title": "Heading", "body": "## Hello\n\nworld" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{heading}");
    let long = "word ".repeat(40);
    let (_, _, lengthy) = h
        .call(
            Method::POST,
            &format!("/api/v1/channels/{forum}/threads"),
            Some(&member),
            Some(json!({ "title": "Lengthy", "body": long })),
        )
        .await;
    let heading_id = heading["id"].as_str().unwrap();
    let (status, _) = reply_to(&h, &member, heading_id, "first reply").await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = reply_to(&h, &owner, heading_id, "second reply").await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, first) = page("1").await;
    let card = |id: &str| {
        first["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == id)
            .cloned()
            .unwrap()
    };
    let heading = card(heading_id);
    assert_eq!(heading["preview"], "Hello");
    assert_eq!(heading["lastPostNumber"], 3);
    assert_eq!(heading["replierCount"], 2);
    let owner_id = h.users[h.users.len() - 2];
    let member_id = h.users[h.users.len() - 1];
    assert_eq!(heading["lastPosterId"], owner_id.to_string());
    assert_eq!(
        heading["recentRepliers"],
        json!([owner_id.to_string(), member_id.to_string()])
    );
    let preview = card(lengthy["id"].as_str().unwrap())["preview"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(preview.chars().count(), 140, "{preview}");
    assert!(preview.ends_with('…'));
    h.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL test database"]
async fn forum_post_pages_and_locator() {
    let _serial = serial().await;
    let mut h = Harness::new([127, 0, 9, 92]).await;
    let (owner, member, unit, forum) = forum_unit(&mut h, "fpl").await;
    let member_id = h.users[h.users.len() - 1];
    // Another community, whose forum posts must not count.
    let (elsewhere_owner, _, _, elsewhere_forum) = forum_unit(&mut h, "fpx").await;
    let topic = start_topic(&h, &owner, &forum, "Long one").await;
    seed_replies(&h, &topic, member_id, 2, 45).await;
    let page = |n: u32| {
        let (h, member, topic) = (&h, &member, &topic);
        let path = format!("/api/v1/threads/{topic}/posts?page={n}");
        async move {
            let (status, _, body) = h.call(Method::GET, &path, Some(member), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body
        }
    };
    let sizes: Vec<usize> = [page(1).await, page(2).await, page(3).await]
        .iter()
        .map(|p| p["items"].as_array().unwrap().len())
        .collect();
    assert_eq!(sizes, [20, 20, 5]);
    let third = page(3).await;
    assert_eq!(
        (third["pageCount"].clone(), third["total"].clone()),
        (json!(3), json!(45))
    );
    assert_eq!(third["items"][0]["postNumber"], 41);

    // Author stats count forum posts across this community's forums only.
    let (_, _, other_forum) = h
        .call(
            Method::POST,
            &format!("/api/v1/communities/{unit}/channels"),
            Some(&owner),
            Some(json!({ "type": "forum", "name": "other" })),
        )
        .await;
    let other_forum = other_forum["id"].as_str().unwrap().to_owned();
    start_topic(&h, &member, &other_forum, "Elsewhere").await;
    let elsewhere = start_topic(&h, &elsewhere_owner, &elsewhere_forum, "Not here").await;
    seed_replies(&h, &elsewhere, member_id, 2, 4).await;
    let first = page(1).await;
    let stats = &first["authors"][member_id.to_string()];
    assert_eq!(stats["postCount"], 45, "{first}");
    assert!(stats["joinedAt"].is_string());

    // The locator: #41 is on page 3.
    let post41 = third["items"][0]["id"].as_str().unwrap().to_owned();
    let locate = |token: &str, id: &str| {
        let (h, path) = (&h, format!("/api/v1/forum-posts/{id}"));
        let token = token.to_owned();
        async move {
            let (status, _, body) = h.call(Method::GET, &path, Some(&token), None).await;
            (status, body)
        }
    };
    let (status, found) = locate(&member, &post41).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(
        found,
        json!({ "threadId": topic, "channelId": forum, "postNumber": 41, "page": 3 })
    );
    let (status, _, body) = h
        .call(
            Method::GET,
            &format!("/api/v1/threads/{topic}/posts?page=0"),
            Some(&member),
            None,
        )
        .await;
    assert_error(status, &body, StatusCode::BAD_REQUEST, "validation_failed");

    // Hidden forums and chat messages are not found.
    let everyone = role_id(&roles(&h, &owner, &unit).await, "everyone");
    let (status, _, body) = h
        .call(
            Method::PUT,
            &format!("/api/v1/communities/{unit}/channels/{other_forum}/overrides"),
            Some(&owner),
            Some(json!({ "roleId": everyone, "deny": ["channels.view"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let hidden = start_topic(&h, &owner, &other_forum, "Officers only").await;
    let (status, body) = locate(&member, &hidden).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, _) = locate(&owner, &hidden).await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, general) = h
        .call(
            Method::POST,
            &format!("/api/v1/communities/{unit}/channels"),
            Some(&owner),
            Some(json!({ "type": "text", "name": "general" })),
        )
        .await;
    let (_, _, chat) = h
        .call(
            Method::POST,
            &format!(
                "/api/v1/channels/{}/messages",
                general["id"].as_str().unwrap()
            ),
            Some(&owner),
            Some(json!({ "body": "hi" })),
        )
        .await;
    let (status, body) = locate(&owner, chat["id"].as_str().unwrap()).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    h.cleanup().await;
}
