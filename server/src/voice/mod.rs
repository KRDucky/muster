//! Voice: who may connect, who is in which channel, and who hears whom
//! (`docs/backend/MEDIA.md`).
//!
//! Media flows through Muster's own engine (`crate::media`, mediasoup run
//! in-process). Members create transports and send their microphone through
//! the media API; they never choose what they receive. `routing` decides,
//! for every microphone, who hears it, and applies that by pausing and
//! resuming the consumers the engine made, paused, for every listener.
//!
//! Members who may no longer connect (kicked, banned, left, lost
//! `voice.connect`, community suspended or deleted) lose their transports
//! through `rooms::run`, at once after a nudge and every few seconds
//! otherwise.
//!
//! Voice is optional. Without the media engine (`MUSTER_MEDIA_LISTEN_IP`)
//! the voice endpoints answer `503`.

mod moderation;
mod nets;
mod rooms;
mod routing;
mod states;
mod transmit;

use std::collections::HashSet;
use std::sync::Arc;

use axum::Router;
use futures_util::future::BoxFuture;
use uuid::Uuid;

use crate::{
    AppState,
    api::ApiError,
    media::{
        self, Media,
        actors::{Actors, Refused},
    },
};

/// The media engine, and each community's routing and transmissions.
pub(crate) struct Server {
    pub(crate) media: Arc<Media>,
    /// Wakes `rooms::run` early, after a change that may remove someone.
    wake: tokio::sync::Notify,
    /// Each community's routing, worked out in a task of its own, so one
    /// community's pass never waits on another's. A pass awaits its own
    /// community's media task; nothing a media task runs awaits this one.
    routes: Arc<Actors<routing::Routes>>,
    /// Communities with a background pass waiting in their task (`resync`).
    queued: Queued,
}

impl Server {
    pub(crate) fn new(media: Arc<Media>) -> Self {
        Self {
            media,
            wake: tokio::sync::Notify::new(),
            routes: Arc::new(Actors::new(media::MAILBOX, routing::Routes::is_idle)),
            queued: Queued::default(),
        }
    }
}

/// Communities with a background pass waiting to run. While one waits,
/// further requests add nothing: it reads the newest state when it runs.
#[derive(Clone, Default)]
struct Queued(Arc<std::sync::Mutex<HashSet<Uuid>>>);

impl Queued {
    /// Marks a pass over `community` as waiting: `false` if one already is.
    fn ask(&self, community: Uuid) -> bool {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(community)
    }

    /// A pass over `community` no longer waits (it starts, or was refused).
    fn take(&self, community: Uuid) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&community);
    }
}

/// Queues `pass` in `community`'s task, unless a pass already waits there;
/// returns at once. A pass marks itself no longer waiting as it starts, so
/// a request during a pass queues exactly one more. A request refused for
/// a full mailbox is logged and forgotten: the next request, or the
/// regular check, runs it.
fn queue_pass<S: Default + Send + 'static>(
    actors: &Arc<Actors<S>>,
    queued: &Queued,
    community: Uuid,
    pass: impl for<'a> FnOnce(&'a mut S) -> BoxFuture<'a, ()> + Send + 'static,
) {
    if !queued.ask(community) {
        return;
    }
    let (actors, queued) = (actors.clone(), queued.clone());
    tokio::spawn(async move {
        let starting = queued.clone();
        let answer = actors
            .ask(community, move |state| {
                starting.take(community);
                pass(state)
            })
            .await;
        match answer {
            Ok(()) => {}
            Err(Refused::Busy) => {
                queued.take(community);
                tracing::warn!(%community, "voice routing busy; the next check retries");
            }
            Err(Refused::Failed) => tracing::error!(%community, "voice routing pass panicked"),
        }
    });
}

pub use rooms::{reconcile, reconcile_with, run};
pub use routing::sync;
pub(crate) use routing::{may_send, resync};

/// Asks for members who may no longer connect to be removed now rather
/// than at the next regular pass. Call after committing such a change.
pub(crate) fn nudge(state: &AppState) {
    if let Some(server) = &state.voice {
        server.wake.notify_one();
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .merge(states::router())
        .merge(transmit::router())
        .merge(nets::router())
        .merge(moderation::router())
}

pub(crate) fn voice_unavailable() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "voice_unavailable",
        "This server has no media engine configured",
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use futures_util::{FutureExt, future::BoxFuture};
    use tokio::sync::oneshot;
    use uuid::Uuid;

    use super::{Queued, queue_pass};
    use crate::media::actors::{Actors, Refused};

    fn counters(capacity: usize) -> Arc<Actors<u32>> {
        Arc::new(Actors::new(capacity, |_| false))
    }

    fn count(passes: &mut u32) -> BoxFuture<'_, ()> {
        async move { *passes += 1 }.boxed()
    }

    /// Lets the tasks `queue_pass` spawned queue their passes.
    async fn settle() {
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
    }

    /// Passes run on `key`, once everything queued before has run.
    async fn passes(actors: &Arc<Actors<u32>>, key: Uuid) -> u32 {
        loop {
            match actors
                .ask(key, |passes| async move { *passes }.boxed())
                .await
            {
                Ok(passes) => return passes,
                Err(Refused::Busy) => tokio::task::yield_now().await,
                Err(Refused::Failed) => panic!("refused"),
            }
        }
    }

    /// Holds `key`'s task until the answer is sent; returns once it holds.
    async fn hold(actors: &Arc<Actors<u32>>, key: Uuid) -> oneshot::Sender<()> {
        let (release, until) = oneshot::channel::<()>();
        let (running, started) = oneshot::channel();
        let actors = actors.clone();
        tokio::spawn(async move {
            actors
                .ask(key, move |_| {
                    async move {
                        let _ = running.send(());
                        let _ = until.await;
                    }
                    .boxed()
                })
                .await
        });
        started.await.expect("held");
        release
    }

    #[tokio::test]
    async fn resyncs_while_one_waits_run_one_pass() {
        let (actors, queued, key) = (counters(8), Queued::default(), Uuid::now_v7());
        let release = hold(&actors, key).await;
        for _ in 0..3 {
            queue_pass(&actors, &queued, key, count);
        }
        settle().await;
        release.send(()).unwrap();
        assert_eq!(passes(&actors, key).await, 1);
    }

    #[tokio::test]
    async fn a_resync_during_a_pass_runs_one_more() {
        let (actors, queued, key) = (counters(8), Queued::default(), Uuid::now_v7());
        let (go, wait) = oneshot::channel::<()>();
        let (running, started) = oneshot::channel();
        queue_pass(&actors, &queued, key, move |passes| {
            async move {
                *passes += 1;
                let _ = running.send(());
                let _ = wait.await;
            }
            .boxed()
        });
        started.await.unwrap();
        for _ in 0..3 {
            queue_pass(&actors, &queued, key, count);
        }
        settle().await;
        go.send(()).unwrap();
        assert_eq!(passes(&actors, key).await, 2);
    }

    #[tokio::test]
    async fn a_refused_resync_is_forgotten() {
        let (actors, queued, key) = (counters(1), Queued::default(), Uuid::now_v7());
        let release = hold(&actors, key).await;
        // Fills the one place left in the mailbox.
        let filler = tokio::spawn({
            let actors = actors.clone();
            async move { actors.ask(key, |_| async {}.boxed()).await }
        });
        settle().await;
        queue_pass(&actors, &queued, key, count);
        settle().await;
        release.send(()).unwrap();
        filler.await.unwrap().unwrap();
        queue_pass(&actors, &queued, key, count);
        settle().await;
        assert_eq!(passes(&actors, key).await, 1);
    }

    #[tokio::test]
    async fn a_panicking_pass_leaves_the_next_to_run() {
        let (actors, queued, key) = (counters(8), Queued::default(), Uuid::now_v7());
        queue_pass(&actors, &queued, key, |_| {
            async { panic!("pass failed") }.boxed()
        });
        settle().await;
        queue_pass(&actors, &queued, key, count);
        settle().await;
        assert_eq!(passes(&actors, key).await, 1);
    }

    /// A server with voice on, against the test database.
    async fn with_voice(
        ports: std::ops::RangeInclusive<u16>,
    ) -> anyhow::Result<(crate::AppState, Arc<crate::media::Media>)> {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect(&std::env::var("DATABASE_URL")?)
            .await?;
        sqlx::migrate!("./migrations").run(&pool).await?;
        let ip: std::net::IpAddr = "127.0.0.1".parse()?;
        let media = Arc::new(
            crate::media::Media::start(crate::media::Settings::new(ip, None, ports, 1)?).await?,
        );
        let storage = opendal::Operator::new(opendal::services::Memory::default())?;
        let state = crate::AppState::new(pool, storage, uuid::Uuid::now_v7(), vec![])
            .await?
            .with_media(Some(media.clone()));
        Ok((state, media))
    }

    /// Starting or ending a whisper never waits on a pass stuck on its
    /// community's media task (the calls are not async: the handler goes
    /// on), and both take effect once the pass is done.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn whispers_never_wait_on_a_stuck_pass() -> anyhow::Result<()> {
        use std::time::Duration;
        let (state, media) = with_voice(44600..=44699).await?;
        let (a, speaker) = (Uuid::now_v7(), Uuid::now_v7());
        let (release, until) = oneshot::channel();
        media.hold(a, until).await;
        let stuck = tokio::spawn({
            let state = state.clone();
            async move { super::sync(&state, a).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let target = super::transmit::Target::User { user_id: speaker };
        super::transmit::start_transmission(&state, a, speaker, target.clone());
        let server = state.voice.clone().expect("voice on");
        let current = move |server: Arc<super::Server>| async move {
            server
                .routes
                .ask_waiting(a, move |routes| {
                    async move { routes.current(speaker) }.boxed()
                })
                .await
                .expect("answered")
        };
        release.send(()).expect("still held");
        stuck.await??;
        assert_eq!(current(server.clone()).await, Some(target), "started");
        super::transmit::end_transmission(&state, a, speaker);
        assert_eq!(current(server).await, None, "ended");
        Ok(())
    }

    /// A community whose pass is stuck on its media task (mediasoup slow
    /// to answer) holds up no other community's routing.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_stuck_community_does_not_hold_up_anothers_routing() -> anyhow::Result<()> {
        use std::time::Duration;
        let (state, media) = with_voice(44500..=44599).await?;
        let (a, b) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
        let (release, until) = tokio::sync::oneshot::channel();
        media.hold(a, until).await;
        let stuck = tokio::spawn({
            let state = state.clone();
            async move { super::sync(&state, a).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let other = tokio::time::timeout(Duration::from_secs(1), super::sync(&state, b)).await;
        release.send(()).expect("still held");
        stuck.await??;
        assert!(other.is_ok(), "B's routing waited on A's");
        other??;
        Ok(())
    }
}
