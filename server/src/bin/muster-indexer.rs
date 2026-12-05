//! `muster-indexer`: the optional discovery indexer (Backend 11). Serves the
//! directory API, or runs one operator command against its database.

use anyhow::{Context, Result};
use muster_server::discovery::{self, Config, IndexerState};
use sqlx::postgres::PgPoolOptions;
use std::time::Duration;
use tracing_subscriber::EnvFilter;

const USAGE: &str =
    "Usage: muster-indexer [block <host> [reason] | unblock <host> | blocked | remove <url>]";

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    let args: Vec<String> = std::env::args().skip(1).collect();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let config = Config::from_env()?;
    let db = PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&config.database_url)
        .await
        .context("PostgreSQL connection failed")?;
    discovery::migrate(&db).await?;

    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => serve(db, config).await,
        ["block", host, reason @ ..] => {
            let removed = discovery::block_host(&db, host, &reason.join(" ")).await?;
            println!("Blocked {host}; removed {removed} listed instance(s).");
            Ok(())
        }
        ["unblock", host] => {
            if discovery::unblock_host(&db, host).await? {
                println!("Unblocked {host}.");
            } else {
                println!("{host} was not blocked.");
            }
            Ok(())
        }
        ["blocked"] => {
            for (host, reason) in discovery::blocked_hosts(&db).await? {
                println!("{host}\t{reason}");
            }
            Ok(())
        }
        ["remove", url] => {
            if discovery::remove_entry(&db, url).await? {
                println!("Removed {url}. Block its host to stop it being submitted again.");
            } else {
                println!("{url} was not listed.");
            }
            Ok(())
        }
        _ => anyhow::bail!(USAGE),
    }
}

async fn serve(db: sqlx::PgPool, config: Config) -> Result<()> {
    if config.allow_local {
        tracing::warn!(
            "MUSTER_INDEXER_ALLOW_LOCAL is on: http:// and private addresses are accepted. \
             Use only for development."
        );
    }
    let state = IndexerState::new(db, &config)?;
    tokio::spawn(discovery::run_refresh(state.clone()));
    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .context("Failed to bind HTTP listener")?;
    tracing::info!(
        address = %config.bind,
        version = env!("CARGO_PKG_VERSION"),
        "Muster indexer started"
    );
    axum::serve(
        listener,
        discovery::app(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(muster_server::shutdown_signal())
    .await?;
    tracing::info!("Muster indexer stopped");
    Ok(())
}
