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
use muster_server::{AppState, auth::hash_password, config::Config, db, storage};
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::net::SocketAddr;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::sync::{Mutex, MutexGuard};
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "integration test passphrase";

/// Password hashing is capped at four concurrent workers; running these tests
/// one at a time keeps them from tripping that limit.
async fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::const_new(());
    LOCK.lock().await
}

struct Harness {
    app: Router,
    pool: PgPool,
    instance_id: Uuid,
    users: Vec<Uuid>,
}

impl Harness {
    /// Each test passes its own client address so the login rate limiter
    /// treats the tests as separate peers.
    async fn new(peer: [u8; 4]) -> Self {
        Self::behind(peer, "").await
    }

    /// As `new`, trusting `proxies` (MUSTER_TRUSTED_PROXIES syntax).
    async fn behind(peer: [u8; 4], proxies: &str) -> Self {
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .connect(&std::env::var("DATABASE_URL").expect("DATABASE_URL"))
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
        })
        .await
        .expect("storage");
        let proxies = muster_server::config::parse_trusted_proxies(proxies).unwrap();
        let state = AppState::new(pool.clone(), storage, instance_id, proxies)
            .await
            .expect("state");
        let app = muster_server::app(state).layer(MockConnectInfo(SocketAddr::from((peer, 40000))));
        Self {
            app,
            pool,
            instance_id,
            users: Vec::new(),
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

    async fn cleanup(self) {
        // Instance settings are instance-wide; restore the defaults.
        sqlx::query(
            "UPDATE instance_settings SET registration_policy = 'closed', name = 'Muster',
             description = '', accent_color = NULL, language = 'en', tags = '{}',
             public_listing = false, show_member_count = false",
        )
        .execute(&self.pool)
        .await
        .unwrap();
        sqlx::query(
            "DELETE FROM admin_audit WHERE target_id IN
             (SELECT id FROM instance_invites WHERE created_by = ANY($1))",
        )
        .bind(&self.users)
        .execute(&self.pool)
        .await
        .unwrap();
        sqlx::query("DELETE FROM users WHERE invite_id IN (SELECT id FROM instance_invites WHERE created_by = ANY($1))")
            .bind(&self.users)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM instance_invites WHERE created_by = ANY($1)")
            .bind(&self.users)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM admin_audit WHERE actor_id = ANY($1) OR target_id = ANY($1)")
            .bind(&self.users)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM users WHERE id = ANY($1)")
            .bind(&self.users)
            .execute(&self.pool)
            .await
            .unwrap();
    }
}

fn assert_error(status: StatusCode, body: &Value, expected: StatusCode, code: &str) {
    assert_eq!(status, expected, "{body}");
    assert_eq!(body["code"], code, "{body}");
    assert!(body["message"].as_str().is_some_and(|m| !m.is_empty()));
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
        json!({ "id": id, "username": username, "displayName": username, "isInstanceAdmin": false })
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

    // Closed (the default): nobody can register, invite or not.
    h.set_policy(&token, "closed").await;
    let (_, _, caps) = h.call(Method::GET, "/api/capabilities", None, None).await;
    assert_eq!(caps["registration"], "closed");
    assert!(
        caps["features"]
            .as_array()
            .unwrap()
            .contains(&json!("auth.register"))
    );
    let (status, body) = h
        .register(&next_client(), signup(&unique("reg"), None))
        .await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "registration_closed");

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
    let (status, _, _) = h
        .call(
            Method::PATCH,
            &format!("/api/v1/admin/users/{applicant_id}"),
            Some(&token),
            Some(json!({ "displayName": "Approved", "email": null, "status": "active" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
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
    assert_eq!(manifest["registration"], "closed");
    assert_eq!(manifest["instanceId"], h.instance_id.to_string());

    h.call(
        Method::PUT,
        "/api/v1/admin/instance",
        Some(&token),
        Some(settings(json!({ "showMemberCount": true }))),
    )
    .await;
    let (_, _, manifest) = h.call(Method::GET, "/.well-known/muster", None, None).await;
    assert!(manifest["memberCount"].as_i64().unwrap() >= 2, "{manifest}");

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
