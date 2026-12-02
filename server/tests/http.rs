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
