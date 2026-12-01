mod admin;
mod admin_web;
mod config;
mod db;
mod health;
mod storage;

use anyhow::{Context, Result};
use axum::{Router, routing::get};
use opendal::Operator;
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::time::Duration;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub storage: Operator,
}

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    let args: Vec<_> = std::env::args().skip(1).collect();
    let create_admin = match args.as_slice() {
        [] => false,
        [command] if command == "create-admin" => true,
        _ => anyhow::bail!("Usage: muster-server [create-admin]"),
    };

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let config = config::Config::from_env()?;

    let db = PgPoolOptions::new()
        .max_connections(10)
        .min_connections(1)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&config.database_url)
        .await
        .context("PostgreSQL connection failed")?;

    tracing::info!("PostgreSQL connection established");

    let instance_id = db::initialize(&db).await?;
    tracing::info!(%instance_id, "Instance identity initialized");

    if create_admin {
        return admin::bootstrap(&db).await;
    }

    let storage = storage::initialize(&config).await?;

    let auth = muster_server::auth::router(db.clone()).await?;
    let admin_web = admin_web::router(db.clone(), instance_id);
    let state = AppState { db, storage };

    let app = Router::new()
        .route("/health/live", get(health::live))
        .route("/health/ready", get(health::ready))
        .with_state(state)
        .merge(auth)
        .merge(admin_web)
        .layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .context("Failed to bind HTTP listener")?;

    tracing::info!(
        address = %config.bind,
        version = env!("CARGO_PKG_VERSION"),
        "Muster server started"
    );

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    tracing::info!("Muster server stopped");

    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("Failed to register SIGTERM handler");

        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = terminate.recv() => {},
        }
    }

    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }

    tracing::info!("Shutdown requested");
}
