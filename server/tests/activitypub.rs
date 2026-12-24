//! Read-only federation preview HTTP tests, against a dedicated test database.

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderMap, Method, Request, StatusCode, header},
};
use muster_server::{AppState, activitypub::Preview, db};
use serde_json::Value;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;
use uuid::Uuid;

async fn request(app: &Router, method: Method, path: &str) -> (StatusCode, HeaderMap, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header(header::HOST, "untrusted.example")
                .header("x-forwarded-host", "untrusted.example")
                .header(header::CONTENT_TYPE, "application/activity+json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let bytes = to_bytes(body, 8192).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap();
    (parts.status, parts.headers, json)
}

#[tokio::test]
#[ignore = "requires DATABASE_URL on a dedicated test database"]
async fn discovery_requires_explicit_opt_in_and_public_visibility() {
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&std::env::var("DATABASE_URL").unwrap())
        .await
        .unwrap();
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database.ends_with("_test"), "not a test database");
    let instance_id = db::initialize(&pool).await.unwrap();
    let (owner, community) = (Uuid::now_v7(), Uuid::now_v7());
    let username = format!("ap_{}", &owner.simple().to_string()[20..]);
    let old_listing: bool = sqlx::query_scalar("SELECT public_listing FROM instance_settings")
        .fetch_one(&pool)
        .await
        .unwrap();

    let mut tx = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO users (id, username, display_name) VALUES ($1, $2, $2)")
        .bind(owner)
        .bind(username)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO communities (id, name, tag, description, owner_id, recruitment)
         VALUES ($1, 'Preview Guild', 'AP', '<script>private?', $2, 'open')",
    )
    .bind(community)
    .bind(owner)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)")
        .bind(community)
        .bind(owner)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE instance_settings SET public_listing = true")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let storage = opendal::Operator::new(opendal::services::Memory::default()).unwrap();
    let origin = reqwest::Url::parse("https://muster.example").unwrap();
    let state = AppState::new(pool.clone(), storage, instance_id, vec![])
        .await
        .unwrap()
        .with_public_url(Some(origin.clone()));
    let disabled = muster_server::app(state.clone());
    let preview = Preview::parse(Some(&community.to_string()), Some(&origin)).unwrap();
    let enabled = muster_server::app(state.with_activitypub_preview(preview));

    let actor_path = format!("/activitypub/communities/{community}");
    let webfinger_path = format!(
        "/.well-known/webfinger?resource=acct:community-{community}@muster.example"
    );
    let foreign_path = format!("/activitypub/communities/{owner}");
    let outbox_path = format!("{actor_path}/outbox");
    let inbox_path = format!("{actor_path}/inbox");

    let off_actor = request(&disabled, Method::GET, &actor_path).await;
    let off_webfinger = request(&disabled, Method::GET, &webfinger_path).await;
    let actor = request(&enabled, Method::GET, &actor_path).await;
    let foreign = request(&enabled, Method::GET, &foreign_path).await;
    let finger = request(&enabled, Method::GET, &webfinger_path).await;
    let outbox = request(&enabled, Method::GET, &outbox_path).await;
    let inbox = request(&enabled, Method::POST, &inbox_path).await;

    sqlx::query("UPDATE communities SET recruitment = 'closed' WHERE id = $1")
        .bind(community)
        .execute(&pool)
        .await
        .unwrap();
    let closed = request(&enabled, Method::GET, &actor_path).await;
    let closed_finger = request(&enabled, Method::GET, &webfinger_path).await;

    sqlx::query("UPDATE communities SET recruitment = 'open' WHERE id = $1")
        .bind(community)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE instance_settings SET public_listing = false")
        .execute(&pool)
        .await
        .unwrap();
    let unlisted = request(&enabled, Method::GET, &actor_path).await;

    // Restore shared settings and remove fixtures before asserting results.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("UPDATE instance_settings SET public_listing = $1")
        .bind(old_listing)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM communities WHERE id = $1")
        .bind(community)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(owner)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    for (status, _, _) in [
        off_actor,
        off_webfinger,
        foreign,
        closed,
        closed_finger,
        unlisted,
    ] {
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    assert_eq!(actor.0, StatusCode::OK);
    assert_eq!(actor.1[header::CONTENT_TYPE], "application/activity+json");
    assert_eq!(actor.2["id"], format!("https://muster.example{actor_path}"));
    assert_eq!(actor.2["summary"], "&lt;script&gt;private?");
    assert!(actor.2.get("ownerId").is_none());
    assert_eq!(finger.0, StatusCode::OK);
    assert_eq!(finger.1[header::CONTENT_TYPE], "application/jrd+json");
    assert_eq!(finger.2["links"][0]["href"], actor.2["id"]);
    assert_eq!(outbox.0, StatusCode::OK);
    assert_eq!(outbox.2["totalItems"], 0);
    assert_eq!(inbox.0, StatusCode::NOT_IMPLEMENTED);
}
