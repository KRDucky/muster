use anyhow::{Context, Result};
use muster_server::{AppState, bootstrap, config, db, storage};
use sqlx::postgres::PgPoolOptions;
use std::{sync::Arc, time::Duration};
use tracing_subscriber::EnvFilter;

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
        return bootstrap::run(&db).await;
    }

    let storage = storage::initialize(&config).await?;
    tokio::spawn(muster_server::auth::run_session_cleanup(db.clone()));
    tokio::spawn(muster_server::steam::run_cleanup(db.clone()));
    tokio::spawn(muster_server::keys::run_cleanup(db.clone()));
    tokio::spawn(muster_server::notifications::run_cleanup(db.clone()));
    tokio::spawn(muster_server::communities::run_deletion_purge(db.clone()));
    if config.trusted_proxies.is_empty() {
        tracing::info!("No trusted proxies; client addresses are TCP peers");
    } else {
        tracing::info!(proxies = ?config.trusted_proxies, "Trusting X-Forwarded-For from proxies");
    }
    tokio::spawn(muster_server::files::run_cleanup(
        db.clone(),
        storage.clone(),
    ));
    let media = match config.media.clone() {
        Some(settings) => Some(Arc::new(
            muster_server::media::Media::start(settings).await?,
        )),
        None => None,
    };
    let media_died = media.clone();
    let mut state = AppState::new(db, storage, instance_id, config.trusted_proxies.clone())
        .await?
        .with_public_url(config.public_url.clone())
        .with_discord_templates(config.discord_templates.clone())
        .with_calls(config.calls.clone())
        .with_embed_origins(config.embed_origins.clone())
        .with_hls(config.hls.clone())
        .with_web(match &config.web_root {
            Some(root) => {
                let web = muster_server::web::Web::open(root)?;
                tracing::info!(root = %root.display(), "Serving the web client");
                Some(web)
            }
            None => None,
        })
        .with_media(media);
    if config.outbound_allow_local {
        tracing::warn!(
            "MUSTER_OUTBOUND_ALLOW_LOCAL is on: http:// and private addresses can be requested. \
             Use only for development."
        );
        state = state.with_local_outbound()?;
    }
    tokio::spawn(muster_server::webhooks::deliver::run(state.clone()));
    tokio::spawn(muster_server::announce::run(
        state.clone(),
        config.discovery_indexers.clone(),
    ));
    tokio::spawn(muster_server::voice::run(state.clone()));
    let app = muster_server::app(state);

    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .context("Failed to bind HTTP listener")?;

    tracing::info!(
        address = %config.bind,
        version = env!("CARGO_PKG_VERSION"),
        "Muster server started"
    );

    let died = Arc::new(std::sync::atomic::AtomicBool::new(false));
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown({
        let died = died.clone();
        async move {
            tokio::select! {
                () = muster_server::shutdown_signal() => {}
                () = async {
                    match &media_died {
                        Some(media) => media.died().await,
                        None => std::future::pending().await,
                    }
                } => died.store(true, std::sync::atomic::Ordering::SeqCst),
            }
        }
    })
    .await?;

    tracing::info!("Muster server stopped");
    // Exits with an error, so systemd or Docker's restart policy restarts
    // the server with working voice.
    if died.load(std::sync::atomic::Ordering::SeqCst) {
        anyhow::bail!("A media worker died");
    }

    Ok(())
}
