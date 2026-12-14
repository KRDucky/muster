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

use std::sync::Arc;

use axum::Router;

use crate::{AppState, api::ApiError, media::Media};

/// The media engine and the state routing keeps beside it.
pub(crate) struct Server {
    pub(crate) media: Arc<Media>,
    /// Wakes `rooms::run` early, after a change that may remove someone.
    wake: tokio::sync::Notify,
    /// Held while routing is worked out, so passes do not interleave.
    routing: tokio::sync::Mutex<()>,
    /// Whispers and broadcasts in progress.
    transmissions: transmit::Transmissions,
    /// Background routing passes asked for (`resync`), by community.
    passes: Passes,
}

impl Server {
    pub(crate) fn new(media: Arc<Media>) -> Self {
        Self {
            media,
            wake: tokio::sync::Notify::new(),
            routing: tokio::sync::Mutex::new(()),
            transmissions: transmit::Transmissions::default(),
            passes: Passes::default(),
        }
    }
}

/// Background routing passes, coalesced per community: while one runs,
/// any number of requests queue exactly one more.
#[derive(Clone, Default)]
struct Passes(Arc<std::sync::Mutex<std::collections::HashMap<uuid::Uuid, bool>>>);

impl Passes {
    /// Asks for a pass over `community`: `true` when the caller should run
    /// passes (none is running), else one more is queued.
    fn ask(&self, community: uuid::Uuid) -> bool {
        let mut asked = self.0.lock().expect("passes lock");
        match asked.entry(community) {
            std::collections::hash_map::Entry::Occupied(mut queued) => {
                queued.insert(true);
                false
            }
            std::collections::hash_map::Entry::Vacant(idle) => {
                idle.insert(false);
                true
            }
        }
    }

    /// After a pass over `community`: `true` when another was asked for
    /// meanwhile and must run; otherwise the community is idle again.
    fn again(&self, community: uuid::Uuid) -> bool {
        let mut asked = self.0.lock().expect("passes lock");
        if asked.get(&community) == Some(&true) {
            asked.insert(community, false);
            true
        } else {
            asked.remove(&community);
            false
        }
    }
}

impl Passes {
    /// Asks for a pass over `community`; unless passes run there already,
    /// starts a task that runs `pass` until no more is asked for. Each pass
    /// is a task of its own, so one that panics is logged and the next
    /// still runs; however the task ends, the community is left idle, but
    /// never while a pass of it still runs.
    fn start<P, F>(&self, community: uuid::Uuid, pass: P) -> Option<tokio::task::JoinHandle<()>>
    where
        P: Fn() -> F + Send + 'static,
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        if !self.ask(community) {
            return None;
        }
        let passes = self.clone();
        let mut running = Running {
            idle: Idle(Some((self.clone(), community))),
            pass: None,
        };
        Some(tokio::spawn(async move {
            loop {
                let current = running.pass.insert(tokio::spawn(pass()));
                if let Err(error) = current.await {
                    tracing::error!(%community, %error, "voice routing pass panicked");
                }
                running.pass.take();
                if !passes.again(community) {
                    // `again` left the community idle: a newer task's
                    // mark must stay.
                    running.idle.0.take();
                    break;
                }
            }
        }))
    }
}

/// Leaves a community idle when dropped, unless emptied first.
struct Idle(Option<(Passes, uuid::Uuid)>);

impl Drop for Idle {
    fn drop(&mut self) {
        if let Some((passes, community)) = self.0.take() {
            passes.0.lock().expect("passes lock").remove(&community);
        }
    }
}

/// Owned by a task running passes, with the pass it awaits. Dropped
/// before it finished (cancelled, or the runtime shut down), it aborts
/// that pass and leaves the community idle once the pass has stopped, so
/// no new pass starts beside it.
struct Running {
    idle: Idle,
    pass: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let idle = Idle(self.idle.0.take());
        let Some(pass) = self.pass.take() else {
            return;
        };
        pass.abort();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            // Dropped with the task too, should the runtime be ending.
            runtime.spawn(async move {
                let _ = pass.await;
                drop(idle);
            });
        }
    }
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
    use super::Passes;

    #[test]
    fn passes_coalesce() {
        let passes = Passes::default();
        let (one, two) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
        assert!(passes.ask(one), "idle: run");
        assert!(passes.ask(two), "communities are independent");
        // Asked three times while running: one more pass, not three.
        for _ in 0..3 {
            assert!(!passes.ask(one));
        }
        assert!(passes.again(one));
        assert!(!passes.again(one));
        // Idle again.
        assert!(passes.ask(one));
        assert!(!passes.again(two));
    }

    /// A pass that panics is logged; a request made during it still gets
    /// its pass, and the community is idle afterwards.
    #[tokio::test]
    async fn a_request_during_a_panicking_pass_still_runs() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let passes = Passes::default();
        let one = uuid::Uuid::now_v7();
        let calls = Arc::new(AtomicUsize::new(0));
        let runner = {
            let (asker, calls) = (passes.clone(), calls.clone());
            passes.start(one, move || {
                let (passes, calls) = (asker.clone(), calls.clone());
                async move {
                    if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                        assert!(!passes.ask(one));
                        panic!("pass failed");
                    }
                }
            })
        };
        runner.expect("idle: started").await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2, "the queued request ran");
        assert!(passes.ask(one), "idle again");
    }

    /// Passes cancelled mid-pass leave the community idle, so a later
    /// request still gets its pass, but only once the cancelled pass has
    /// stopped: one busy with work an abort cannot interrupt keeps the
    /// community busy until it is done.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancelled_passes_leave_the_community_idle() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        /// Counts a pass as running until it is dropped.
        struct InFlight(Arc<AtomicUsize>);
        impl Drop for InFlight {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let passes = Passes::default();
        let one = uuid::Uuid::now_v7();
        let started = Arc::new(tokio::sync::Notify::new());
        let (running, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let calls = Arc::new(AtomicUsize::new(0));
        let pass = {
            let (started, running, most) = (started.clone(), running.clone(), most.clone());
            move || {
                let (started, running, most) = (started.clone(), running.clone(), most.clone());
                let first = calls.fetch_add(1, Ordering::SeqCst) == 0;
                async move {
                    let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(now, Ordering::SeqCst);
                    let _in_flight = InFlight(running);
                    started.notify_one();
                    if first {
                        // Work no abort interrupts, as a pass's last poll.
                        std::thread::sleep(std::time::Duration::from_millis(300));
                    }
                    std::future::pending::<()>().await;
                }
            }
        };
        let runner = passes.start(one, pass.clone()).expect("idle: started");
        started.notified().await;
        runner.abort();
        let _ = runner.await;
        // A later request runs, and never beside the cancelled pass.
        let mut again = None;
        for _ in 0..200 {
            again = passes.start(one, pass.clone());
            if again.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let again = again.expect("a later request runs");
        started.notified().await;
        assert_eq!(most.load(Ordering::SeqCst), 1, "two passes ran at once");
        again.abort();
    }
}
