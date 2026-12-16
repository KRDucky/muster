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

mod bandwidth;
mod moderation;
mod nets;
pub(crate) mod quality;
mod rooms;
mod routing;
mod states;
mod transmit;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::Router;
use futures_util::{FutureExt, future::BoxFuture};
use uuid::Uuid;

use crate::{
    AppState,
    api::ApiError,
    media::{self, Media, actors::Actors},
};

/// The media engine and the state routing keeps beside it.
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
    /// Where each speaker's transmission may be held.
    speaking: Speaking,
    /// Communities whose part of the voice check is still running
    /// (`rooms::reconcile_bounded`).
    pub(crate) checking: std::sync::Mutex<std::collections::HashSet<Uuid>>,
}

/// Where each speaker's transmission is, or is being started, so ending it
/// asks those communities' tasks alone. Noted before a start is sent and
/// again as it records. Every community noted is kept until the speaker's
/// next end, so a slow older start cannot hide a newer one; an entry older
/// than `MAX_HOLD` is dropped, since anything it named has expired.
#[derive(Default)]
pub(crate) struct Speaking(std::sync::Mutex<HashMap<Uuid, HashMap<Uuid, tokio::time::Instant>>>);

impl Speaking {
    fn held(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<Uuid, HashMap<Uuid, tokio::time::Instant>>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Notes that `speaker` may be transmitting in `community`.
    pub(crate) fn note(&self, speaker: Uuid, community: Uuid) {
        let now = tokio::time::Instant::now();
        let mut held = self.held();
        held.retain(|_, places| {
            places.retain(|_, noted| now.duration_since(*noted) <= transmit::MAX_HOLD);
            !places.is_empty()
        });
        held.entry(speaker).or_default().insert(community, now);
    }

    /// Takes every community `speaker` may still be transmitting in,
    /// leaving out any whose hold has expired.
    pub(crate) fn take(&self, speaker: Uuid) -> Vec<Uuid> {
        let now = tokio::time::Instant::now();
        self.held()
            .remove(&speaker)
            .map(|places| {
                places
                    .into_iter()
                    .filter(|(_, noted)| now.duration_since(*noted) <= transmit::MAX_HOLD)
                    .map(|(community, _)| community)
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl Server {
    /// Ends `speaker`'s whisper, broadcast or net transmission, returning
    /// every community it ended one in. Asks only the communities it may be
    /// held in, all at once and waiting for room in each, so an end is never
    /// lost and never waits on another community.
    pub(crate) async fn end_transmission(&self, speaker: Uuid) -> Vec<Uuid> {
        // All at once, so one stuck community holds up no other.
        let asks = self.speaking.take(speaker).into_iter().map(|community| {
            let routes = self.routes.clone();
            async move {
                let answer = routes
                    .ask_waiting(community, move |routes| {
                        async move { routes.end(speaker) }.boxed()
                    })
                    .await;
                matches!(answer, Ok(true)).then_some(community)
            }
        });
        futures_util::future::join_all(asks)
            .await
            .into_iter()
            .flatten()
            .collect()
    }

    /// Notes that `speaker`'s transmission may be held in `community`'s task.
    pub(super) fn record_speaker(&self, speaker: Uuid, community: Uuid) {
        self.speaking.note(speaker, community);
    }

    /// The community `speaker` is transmitting in, if any.
    #[cfg(test)]
    pub(crate) async fn transmitting(&self, speaker: Uuid) -> Option<Uuid> {
        for community in self.routes.keys() {
            let held = self
                .routes
                .ask_waiting(community, move |routes| {
                    async move { routes.current(speaker, community).is_some() }.boxed()
                })
                .await;
            if matches!(held, Ok(true)) {
                return Some(community);
            }
        }
        None
    }

    pub(crate) fn new(media: Arc<Media>) -> Self {
        Self {
            media,
            wake: tokio::sync::Notify::new(),
            routes: Arc::new(Actors::new(media::MAILBOX, routing::Routes::is_idle)),
            queued: Queued::default(),
            speaking: Speaking::default(),
            checking: std::sync::Mutex::default(),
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
/// a request during a pass queues exactly one more. On a full mailbox the
/// pass waits for room, still marked as waiting, so no request is lost.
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
        let answer = actors
            .ask_waiting(community, move |state| {
                queued.take(community);
                pass(state)
            })
            .await;
        if answer.is_err() {
            tracing::error!(%community, "voice routing pass panicked");
        }
    });
}

pub use rooms::{reconcile, reconcile_bounded, reconcile_with, run};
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
        .merge(bandwidth::router())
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

    /// How long a test's check may wait on one community.
    const LIMIT: std::time::Duration = std::time::Duration::from_secs(10);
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

    /// On a full mailbox a pass waits for room, still marked as waiting:
    /// requests meanwhile add nothing, and none is lost.
    #[tokio::test]
    async fn a_resync_on_a_full_mailbox_still_runs() {
        let (actors, queued, key) = (counters(1), Queued::default(), Uuid::now_v7());
        let release = hold(&actors, key).await;
        // Fills the one place left in the mailbox.
        let filler = tokio::spawn({
            let actors = actors.clone();
            async move { actors.ask(key, |_| async {}.boxed()).await }
        });
        settle().await;
        for _ in 0..3 {
            queue_pass(&actors, &queued, key, count);
            settle().await;
        }
        release.send(()).unwrap();
        filler.await.unwrap().unwrap();
        // Let the waiting pass's retry find room before this test reads.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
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

    /// A community whose pass is stuck on its media task (mediasoup slow
    /// to answer) holds up no other community's routing.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_stuck_community_does_not_hold_up_anothers_routing() -> anyhow::Result<()> {
        use std::time::Duration;
        let (state, media) = crate::testkit::with_voice(44500..=44599).await?;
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

    /// A whisper started while a move is being saved ends with the move:
    /// it read where the speaker was, so it cannot outlive their leaving.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_whisper_started_during_a_move_ends() -> anyhow::Result<()> {
        use super::transmit::{Target, start_for};
        let (state, _media) = crate::testkit::with_voice(44600..=44649).await?;
        let seeded = crate::testkit::seed(&state).await?;
        let owner = seeded.owner;
        crate::testkit::api(super::states::join_channel(&state, owner, seeded.a).await)?;
        let armed = crate::pause::arm_in("voice.join.commit", owner);
        let moving = tokio::spawn({
            let state = state.clone();
            async move { super::states::join_channel(&state, owner, seeded.b).await }
        });
        armed.reached.await?;
        let starting = tokio::spawn({
            let state = state.clone();
            async move {
                start_for(
                    &state,
                    owner,
                    Target::Channel {
                        channel_id: seeded.b,
                    },
                )
                .await
            }
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let _ = armed.release.send(());
        crate::testkit::api(moving.await?)?;
        crate::testkit::api(starting.await?)?;
        let server = state.voice.as_ref().expect("voice on");
        assert_eq!(server.transmitting(owner).await, None);
        Ok(())
    }

    /// A move while a whisper start is between its check and recording it
    /// ends the whisper: the start cannot land after the move's end.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_move_during_a_whisper_start_ends_it() -> anyhow::Result<()> {
        use super::transmit::{Target, start_for};
        let (state, _media) = crate::testkit::with_voice(44650..=44699).await?;
        let seeded = crate::testkit::seed(&state).await?;
        let owner = seeded.owner;
        crate::testkit::api(super::states::join_channel(&state, owner, seeded.a).await)?;
        let armed = crate::pause::arm_in("transmit.start.checked", owner);
        let starting = tokio::spawn({
            let state = state.clone();
            async move {
                start_for(
                    &state,
                    owner,
                    Target::Channel {
                        channel_id: seeded.b,
                    },
                )
                .await
            }
        });
        armed.reached.await?;
        let moving = tokio::spawn({
            let state = state.clone();
            async move { super::states::join_channel(&state, owner, seeded.b).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let _ = armed.release.send(());
        crate::testkit::api(starting.await?)?;
        crate::testkit::api(moving.await?)?;
        let server = state.voice.as_ref().expect("voice on");
        assert_eq!(server.transmitting(owner).await, None);
        Ok(())
    }

    /// A transmission held past `MAX_HOLD` is gone at the next read, and a
    /// routing task holding only expired ones may stop.
    #[tokio::test(start_paused = true)]
    async fn an_expired_transmission_is_gone() {
        use super::transmit::{MAX_HOLD, Target};
        let mut routes = super::routing::Routes::default();
        let (speaker, community) = (Uuid::now_v7(), Uuid::now_v7());
        let target = Target::Channel {
            channel_id: Uuid::now_v7(),
        };
        routes.start(speaker, community, target.clone());
        assert_eq!(routes.current(speaker, community), Some(target));
        assert!(!routes.is_idle());
        tokio::time::advance(MAX_HOLD + std::time::Duration::from_secs(1)).await;
        assert!(routes.is_idle());
        assert_eq!(routes.current(speaker, community), None);
    }

    /// A connect that arrives while the 15 s check is deciding who has no
    /// media waits for it, so the check never takes out someone who
    /// connected after it looked.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_connect_waits_for_a_running_check() -> anyhow::Result<()> {
        use std::time::Duration;
        let (state, _media) = crate::testkit::with_voice(44800..=44849).await?;
        let seeded = crate::testkit::seed(&state).await?;
        let (owner, community) = (seeded.owner, seeded.community);
        crate::testkit::api(super::states::join_channel(&state, owner, seeded.a).await)?;
        let armed = crate::pause::arm_in("voice.reconcile.listed", community);
        let checking = tokio::spawn({
            let state = state.clone();
            async move {
                super::reconcile_bounded(&state, Duration::ZERO, LIMIT, Some(&[community])).await
            }
        });
        armed.reached.await?;
        let connecting = tokio::spawn({
            let state = state.clone();
            async move {
                crate::media::open_transport(
                    &state,
                    owner,
                    community,
                    crate::media::Direction::Send,
                    None,
                )
                .await
            }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        let waited = !connecting.is_finished();
        let _ = armed.release.send(());
        checking.await??;
        let _transport = crate::testkit::api(connecting.await?)?;
        assert!(waited, "the connect ran while the check was deciding");
        // It decided before the connect, when the owner had no media.
        let still: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM voice_states WHERE user_id = $1)")
                .bind(owner)
                .fetch_one(&state.db)
                .await?;
        assert!(!still, "the check did not take the owner out");
        Ok(())
    }

    /// Ending a transmission asks only the community it is held in, so a
    /// routing task stuck elsewhere delays no one's join, leave or mute.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn an_end_does_not_wait_on_another_communitys_routing() -> anyhow::Result<()> {
        use super::transmit::{Target, start_for};
        use std::time::Duration;
        let (state, _media) = crate::testkit::with_voice(44850..=44899).await?;
        let seeded = crate::testkit::seed(&state).await?;
        let owner = seeded.owner;
        crate::testkit::api(super::states::join_channel(&state, owner, seeded.a).await)?;
        crate::testkit::api(
            start_for(
                &state,
                owner,
                Target::Channel {
                    channel_id: seeded.b,
                },
            )
            .await,
        )?;
        let server = state.voice.clone().expect("voice on");
        // Another community's routing task, stuck.
        let (release, until) = oneshot::channel::<()>();
        let stuck = tokio::spawn({
            let server = server.clone();
            async move {
                let _ = server
                    .routes
                    .ask(Uuid::now_v7(), move |_| {
                        async move {
                            let _ = until.await;
                        }
                        .boxed()
                    })
                    .await;
            }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let ended =
            tokio::time::timeout(Duration::from_secs(1), server.end_transmission(owner)).await;
        let _ = release.send(());
        stuck.await?;
        assert_eq!(ended.ok(), Some(vec![seeded.community]));
        Ok(())
    }

    /// A busy media task does not let a kicked member keep their media: the
    /// 15 s check waits for room in the community's task rather than
    /// skipping it, and then closes their transports and takes them out.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_busy_community_is_still_checked() -> anyhow::Result<()> {
        use std::time::Duration;
        let (state, media) = crate::testkit::with_voice(44900..=44949).await?;
        let busy = crate::testkit::seed(&state).await?;
        crate::testkit::api(super::states::join_channel(&state, busy.owner, busy.a).await)?;
        let _transport = crate::testkit::api(
            crate::media::open_transport(
                &state,
                busy.owner,
                busy.community,
                crate::media::Direction::Send,
                None,
            )
            .await,
        )?;
        // Kicked (a suspended community lets no one connect), then the
        // community's task is held with a full mailbox, freed a little later.
        sqlx::query("UPDATE communities SET status = 'suspended' WHERE id = $1")
            .bind(busy.community)
            .execute(&state.db)
            .await?;
        let (release, until) = oneshot::channel();
        media.hold(busy.community, until).await;
        let mut waiting = Vec::new();
        for _ in 0..crate::media::MAILBOX + 4 {
            let media = media.clone();
            let community = busy.community;
            waiting.push(tokio::spawn(async move { media.members(community).await }));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let _ = release.send(());
        });
        super::reconcile_bounded(&state, Duration::ZERO, LIMIT, Some(&[busy.community])).await?;
        for task in waiting {
            let _ = task.await;
        }
        assert!(
            media.members(busy.community).await.is_empty(),
            "the kicked member kept their media"
        );
        let still: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM voice_states WHERE user_id = $1)")
                .bind(busy.owner)
                .fetch_one(&state.db)
                .await?;
        assert!(!still, "the kicked member is still in voice");
        Ok(())
    }

    /// Releasing the key always ends the transmission, even for a speaker
    /// who has used up their per-minute calls.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_rate_limited_release_still_ends() -> anyhow::Result<()> {
        use super::transmit::{Target, start_for};
        let (state, _media) = crate::testkit::with_voice(45000..=45049).await?;
        let seeded = crate::testkit::seed(&state).await?;
        let owner = seeded.owner;
        crate::testkit::api(super::states::join_channel(&state, owner, seeded.a).await)?;
        crate::testkit::api(
            start_for(
                &state,
                owner,
                Target::Channel {
                    channel_id: seeded.b,
                },
            )
            .await,
        )?;
        super::transmit::use_up_calls(owner);
        let session = crate::auth::Authenticated {
            user_id: owner,
            session_id: Uuid::now_v7(),
            is_instance_admin: false,
            is_bot: false,
        };
        let stopped = super::transmit::stop(axum::extract::State(state.clone()), session).await;
        assert!(stopped.is_ok(), "the release was refused");
        assert_eq!(
            state
                .voice
                .as_ref()
                .expect("voice on")
                .transmitting(owner)
                .await,
            None
        );
        Ok(())
    }

    /// A take-out that fails for one person goes on to the others.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_failed_take_out_goes_on() -> anyhow::Result<()> {
        use std::time::Duration;
        let (state, _media) = crate::testkit::with_voice(45100..=45149).await?;
        let first = crate::testkit::seed(&state).await?;
        let second = crate::testkit::seed(&state).await?;
        for seeded in [&first, &second] {
            crate::testkit::api(super::states::join_channel(&state, seeded.owner, seeded.a).await)?;
        }
        let _failing = crate::pause::fail_in("voice.take_out", first.owner);
        super::reconcile_bounded(
            &state,
            Duration::ZERO,
            LIMIT,
            Some(&[first.community, second.community]),
        )
        .await?;
        let still: Vec<Uuid> =
            sqlx::query_scalar("SELECT user_id FROM voice_states WHERE user_id = ANY($1)")
                .bind(vec![first.owner, second.owner])
                .fetch_all(&state.db)
                .await?;
        assert_eq!(still, vec![first.owner], "the check stopped at the failure");
        Ok(())
    }

    /// Someone taken out of voice stops transmitting.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_taken_out_speaker_stops_transmitting() -> anyhow::Result<()> {
        use super::transmit::{Target, start_for};
        use std::time::Duration;
        let (state, _media) = crate::testkit::with_voice(45150..=45199).await?;
        let seeded = crate::testkit::seed(&state).await?;
        let owner = seeded.owner;
        crate::testkit::api(super::states::join_channel(&state, owner, seeded.a).await)?;
        crate::testkit::api(
            start_for(
                &state,
                owner,
                Target::Channel {
                    channel_id: seeded.b,
                },
            )
            .await,
        )?;
        super::reconcile_bounded(&state, Duration::ZERO, LIMIT, Some(&[seeded.community])).await?;
        let server = state.voice.as_ref().expect("voice on");
        assert_eq!(server.transmitting(owner).await, None);
        Ok(())
    }

    /// The speaker index keeps every community a speaker may be held in
    /// (so an older start cannot hide a newer one) and forgets entries
    /// once any transmission there must have expired.
    #[tokio::test(start_paused = true)]
    async fn the_speaker_index_keeps_every_community_and_forgets_expired() {
        let speaking = super::Speaking::default();
        let (speaker, a, b, other) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        speaking.note(speaker, b);
        speaking.note(speaker, a);
        let mut held = speaking.take(speaker);
        held.sort();
        let mut both = vec![a, b];
        both.sort();
        assert_eq!(held, both);
        assert!(speaking.take(speaker).is_empty());
        speaking.note(other, a);
        tokio::time::advance(super::transmit::MAX_HOLD + std::time::Duration::from_secs(1)).await;
        speaking.note(speaker, b);
        assert!(speaking.take(other).is_empty(), "an expired entry was kept");
        assert_eq!(speaking.take(speaker), vec![b]);
    }

    /// An end reports every community it ended a transmission in, so each
    /// gets its routing redone.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn an_end_reports_every_community() -> anyhow::Result<()> {
        use super::transmit::Target;
        let (state, _media) = crate::testkit::with_voice(45200..=45249).await?;
        let server = state.voice.clone().expect("voice on");
        let (speaker, a, b) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        for community in [a, b] {
            server.record_speaker(speaker, community);
            let target = Target::Channel {
                channel_id: Uuid::now_v7(),
            };
            let _ = server
                .routes
                .ask(community, move |routes| {
                    async move { routes.start(speaker, community, target) }.boxed()
                })
                .await;
        }
        let mut ended = server.end_transmission(speaker).await;
        ended.sort();
        let mut both = vec![a, b];
        both.sort();
        assert_eq!(ended, both);
        Ok(())
    }

    /// A media task that refuses the check for one community does not stop
    /// it for the others.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_refused_community_does_not_stop_the_check() -> anyhow::Result<()> {
        use std::time::Duration;
        let (state, _media) = crate::testkit::with_voice(45250..=45299).await?;
        let refused = crate::testkit::seed(&state).await?;
        let other = crate::testkit::seed(&state).await?;
        for seeded in [&refused, &other] {
            crate::testkit::api(super::states::join_channel(&state, seeded.owner, seeded.a).await)?;
        }
        let _failing = crate::pause::fail_in("voice.reconcile.community", refused.community);
        super::reconcile_bounded(
            &state,
            Duration::ZERO,
            LIMIT,
            Some(&[refused.community, other.community]),
        )
        .await?;
        let still: Vec<Uuid> =
            sqlx::query_scalar("SELECT user_id FROM voice_states WHERE user_id = ANY($1)")
                .bind(vec![refused.owner, other.owner])
                .fetch_all(&state.db)
                .await?;
        assert_eq!(
            still,
            vec![refused.owner],
            "the check stopped at the refusal"
        );
        Ok(())
    }

    /// Someone no longer in a voice channel stops transmitting at the next
    /// routing pass, so rejoining does not resume an old whisper.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn leaving_a_channel_ends_the_transmission_at_the_next_pass() -> anyhow::Result<()> {
        use super::transmit::{Target, start_for};
        let (state, _media) = crate::testkit::with_voice(45300..=45349).await?;
        let seeded = crate::testkit::seed(&state).await?;
        let owner = seeded.owner;
        crate::testkit::api(super::states::join_channel(&state, owner, seeded.a).await)?;
        crate::testkit::api(
            start_for(
                &state,
                owner,
                Target::Channel {
                    channel_id: seeded.b,
                },
            )
            .await,
        )?;
        // Gone without an end (as a view check takes someone out).
        sqlx::query("DELETE FROM voice_states WHERE user_id = $1")
            .bind(owner)
            .execute(&state.db)
            .await?;
        super::routing::sync(&state, seeded.community).await?;
        let server = state.voice.as_ref().expect("voice on");
        assert_eq!(server.transmitting(owner).await, None);
        Ok(())
    }

    /// An end asks every community it may be held in at once, so a stuck
    /// one does not hold up ending it in another.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn an_end_does_not_wait_on_a_stuck_community_it_also_asks() -> anyhow::Result<()> {
        use super::transmit::Target;
        use std::time::Duration;
        let (state, _media) = crate::testkit::with_voice(45450..=45499).await?;
        let server = state.voice.clone().expect("voice on");
        let (stuck, live) = (Uuid::now_v7(), Uuid::now_v7());
        // Several speakers, so some are noted with the stuck community
        // first, whatever order the index keeps.
        let speakers: Vec<Uuid> = (0..8).map(|_| Uuid::now_v7()).collect();
        for &speaker in &speakers {
            let target = Target::Channel {
                channel_id: Uuid::now_v7(),
            };
            let _ = server
                .routes
                .ask(live, move |routes| {
                    async move { routes.start(speaker, live, target) }.boxed()
                })
                .await;
            server.record_speaker(speaker, live);
            server.record_speaker(speaker, stuck);
        }
        let (release, until) = oneshot::channel::<()>();
        let holding = tokio::spawn({
            let server = server.clone();
            async move {
                let _ = server
                    .routes
                    .ask(stuck, move |_| {
                        async move {
                            let _ = until.await;
                        }
                        .boxed()
                    })
                    .await;
            }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut ending = Vec::new();
        for &speaker in &speakers {
            let server = server.clone();
            ending.push(tokio::spawn(async move {
                server.end_transmission(speaker).await
            }));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let speaking = speakers.clone();
        let held = server
            .routes
            .ask(live, move |routes| {
                async move {
                    speaking
                        .iter()
                        .filter(|&&speaker| routes.current(speaker, live).is_some())
                        .count()
                }
                .boxed()
            })
            .await;
        let _ = release.send(());
        holding.await?;
        for end in ending {
            let _ = end.await?;
        }
        assert_eq!(held.ok(), Some(0), "an end waited on the stuck community");
        Ok(())
    }

    /// A routing pass, and a whisper start, check everyone from one
    /// snapshot of the community: never member by member.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_pass_decides_from_one_snapshot() -> anyhow::Result<()> {
        use super::transmit::{Target, start_for};
        let (state, media) = crate::testkit::with_voice(43500..=43549).await?;
        let seeded = crate::testkit::seed(&state).await?;
        let owner = seeded.owner;
        crate::testkit::api(super::states::join_channel(&state, owner, seeded.a).await)?;
        // With media, so a check running alongside keeps them in voice.
        let _transport = media
            .create_transport(seeded.community, owner, crate::media::Direction::Recv, None)
            .await;
        let before = crate::permissions::decides(seeded.community);
        crate::testkit::api(
            start_for(
                &state,
                owner,
                Target::Channel {
                    channel_id: seeded.b,
                },
            )
            .await,
        )?;
        super::routing::sync(&state, seeded.community).await?;
        assert_eq!(
            crate::permissions::decides(seeded.community),
            before,
            "checked member by member"
        );
        let server = state.voice.as_ref().expect("voice on");
        assert_eq!(server.transmitting(owner).await, Some(seeded.community));
        Ok(())
    }

    /// A community stuck in the check is given up on after the time
    /// limit, and the others are checked meanwhile, not after it.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_stuck_community_does_not_hold_up_another() -> anyhow::Result<()> {
        use std::time::Duration;
        let (state, _media) = crate::testkit::with_voice(43600..=43649).await?;
        let stuck = crate::testkit::seed(&state).await?;
        let other = crate::testkit::seed(&state).await?;
        for seeded in [&stuck, &other] {
            crate::testkit::api(super::states::join_channel(&state, seeded.owner, seeded.a).await)?;
        }
        // Never released while the check runs.
        let armed = crate::pause::arm_in("voice.reconcile.listed", stuck.community);
        let checked = tokio::time::timeout(
            Duration::from_secs(5),
            super::reconcile_bounded(
                &state,
                Duration::ZERO,
                Duration::from_secs(1),
                Some(&[stuck.community, other.community]),
            ),
        )
        .await;
        let _ = armed.release.send(());
        checked.expect("the check waited on the stuck community")?;
        let still: Vec<Uuid> =
            sqlx::query_scalar("SELECT user_id FROM voice_states WHERE user_id = $1")
                .bind(other.owner)
                .fetch_all(&state.db)
                .await?;
        assert!(still.is_empty(), "the other community was not checked");
        Ok(())
    }

    /// Taking a speaker's communities leaves out those whose hold has
    /// expired, so an end never asks a community with nothing to end.
    #[tokio::test(start_paused = true)]
    async fn take_leaves_out_expired_holds() {
        let speaking = super::Speaking::default();
        let (speaker, community) = (Uuid::now_v7(), Uuid::now_v7());
        speaking.note(speaker, community);
        tokio::time::advance(super::transmit::MAX_HOLD + std::time::Duration::from_secs(1)).await;
        assert!(speaking.take(speaker).is_empty());
    }

    /// A community's check that runs past the time limit still finishes
    /// once it can, ending the transmission of whoever it took out; and
    /// the next check skips that community while it runs, adding nothing.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_timed_out_check_still_finishes() -> anyhow::Result<()> {
        use super::transmit::{Target, start_for};
        use std::time::{Duration, Instant};
        let (state, _media) = crate::testkit::with_voice(43650..=43699).await?;
        let seeded = crate::testkit::seed(&state).await?;
        let owner = seeded.owner;
        crate::testkit::api(super::states::join_channel(&state, owner, seeded.a).await)?;
        crate::testkit::api(
            start_for(
                &state,
                owner,
                Target::Channel {
                    channel_id: seeded.b,
                },
            )
            .await,
        )?;
        let armed = crate::pause::arm_in("voice.reconcile.listed", seeded.community);
        let limit = Duration::from_secs(1);
        super::reconcile_bounded(&state, Duration::ZERO, limit, Some(&[seeded.community])).await?;
        let again = Instant::now();
        super::reconcile_bounded(&state, Duration::ZERO, limit, Some(&[seeded.community])).await?;
        assert!(
            again.elapsed() < limit / 2,
            "the next check waited on the running one"
        );
        let _ = armed.release.send(());
        let server = state.voice.as_ref().expect("voice on");
        let ended = tokio::time::timeout(Duration::from_secs(5), async {
            while server.transmitting(owner).await.is_some() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        assert!(ended.is_ok(), "the timed-out check never ended the whisper");
        Ok(())
    }

    /// A whisper to a member who is not in voice is not ended by a pass:
    /// the snapshot loads whoever a transmission names.
    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL test database"]
    async fn a_whisper_to_someone_out_of_voice_survives_a_pass() -> anyhow::Result<()> {
        use super::transmit::{Target, start_for};
        let (state, media) = crate::testkit::with_voice(43700..=43749).await?;
        let seeded = crate::testkit::seed(&state).await?;
        let owner = seeded.owner;
        let member = Uuid::now_v7();
        let name = format!("w{}", &member.simple().to_string()[13..32]);
        sqlx::query("INSERT INTO users (id, username, display_name) VALUES ($1, $2, $2)")
            .bind(member)
            .bind(&name)
            .execute(&state.db)
            .await?;
        sqlx::query("INSERT INTO community_members (community_id, user_id) VALUES ($1, $2)")
            .bind(seeded.community)
            .bind(member)
            .execute(&state.db)
            .await?;
        crate::testkit::api(super::states::join_channel(&state, owner, seeded.a).await)?;
        // Speaking (so the pass checks their whisper), which also keeps them
        // in voice through a check running alongside.
        use mediasoup::prelude::Transport as _;
        let send = media.plain_transport(seeded.community, owner, None).await?;
        let parameters: mediasoup::prelude::RtpParameters =
            serde_json::from_value(serde_json::json!({
                "codecs": [{
                    "mimeType": "audio/opus", "payloadType": 100, "clockRate": 48000,
                    "channels": 2, "parameters": {}, "rtcpFeedback": []
                }],
                "headerExtensions": [],
                "encodings": [{ "ssrc": 2222 }],
                "rtcp": { "cname": "owner", "reducedSize": true }
            }))?;
        crate::testkit::api(
            media
                .produce(
                    send.id(),
                    owner,
                    crate::media::Source::Microphone,
                    parameters,
                )
                .await,
        )?;
        crate::testkit::api(start_for(&state, owner, Target::User { user_id: member }).await)?;
        let server = state.voice.as_ref().expect("voice on");
        assert_eq!(
            server.transmitting(owner).await,
            Some(seeded.community),
            "not started"
        );
        super::routing::sync(&state, seeded.community).await?;
        assert_eq!(server.transmitting(owner).await, Some(seeded.community));
        Ok(())
    }
}
