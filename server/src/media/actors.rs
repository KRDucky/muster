//! One task per key (a community), each running its requests one at a time.
//!
//! A request runs to the end even if its caller stops waiting, so a caller
//! that gives up never leaves it half done. A panicking request answers
//! [`Refused::Failed`] and the actor keeps its state as the panic left it,
//! as the global lock did before: dropping it would end every member's
//! media in the community, while the periodic reconcile repairs a stray
//! leftover. An actor whose state is idle stops; a later request starts a
//! fresh one.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

type Job<S> = Box<dyn for<'a> FnOnce(&'a mut S) -> BoxFuture<'a, ()> + Send>;
type Registry<S> = Arc<Mutex<HashMap<Uuid, mpsc::Sender<Job<S>>>>>;

/// Why a request got no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The key's mailbox is full.
    Busy,
    /// The request panicked.
    Failed,
}

/// The running actors, by key.
pub(crate) struct Actors<S> {
    registry: Registry<S>,
    capacity: usize,
    idle: fn(&S) -> bool,
}

impl<S> Clone for Actors<S> {
    /// Another handle on the same actors.
    fn clone(&self) -> Self {
        Self {
            registry: self.registry.clone(),
            capacity: self.capacity,
            idle: self.idle,
        }
    }
}

impl<S: Default + Send + 'static> Actors<S> {
    /// Actors with `capacity` waiting requests each, stopping once `idle`.
    pub(crate) fn new(capacity: usize, idle: fn(&S) -> bool) -> Self {
        assert!(capacity > 0, "a mailbox needs room");
        Self {
            registry: Arc::default(),
            capacity,
            idle,
        }
    }

    /// Runs `request` on `key`'s state after the requests before it.
    pub(crate) async fn ask<R: Send + 'static>(
        &self,
        key: Uuid,
        request: impl for<'a> FnOnce(&'a mut S) -> BoxFuture<'a, R> + Send + 'static,
    ) -> Result<R, Refused> {
        let (answer, answered) = oneshot::channel();
        let job: Job<S> = Box::new(move |state| {
            Box::pin(async move {
                let _ = answer.send(request(state).await);
            })
        });
        self.send(key, job)?;
        answered.await.map_err(|_| Refused::Failed)
    }

    /// [`Self::ask`], waiting for room in a full mailbox rather than
    /// answering `Busy`. The wait runs in a task of its own, so a caller
    /// that stops waiting never drops the request.
    pub(crate) async fn ask_waiting<R: Send + 'static>(
        &self,
        key: Uuid,
        request: impl for<'a> FnOnce(&'a mut S) -> BoxFuture<'a, R> + Send + 'static,
    ) -> Result<R, Refused> {
        let (answer, answered) = oneshot::channel();
        let job: Job<S> = Box::new(move |state| {
            Box::pin(async move {
                let _ = answer.send(request(state).await);
            })
        });
        let actors = self.clone();
        tokio::spawn(async move { actors.deliver(key, job).await });
        answered.await.map_err(|_| Refused::Failed)
    }

    /// Keys with a running actor.
    pub(crate) fn keys(&self) -> Vec<Uuid> {
        lock(&self.registry).keys().copied().collect()
    }

    /// Queues `job` for `key`, waiting for room while its mailbox is full.
    async fn deliver(&self, key: Uuid, mut job: Job<S>) {
        loop {
            let mailbox = match self.try_send(key, job) {
                Ok(()) => return,
                Err((mailbox, back)) => {
                    job = back;
                    mailbox
                }
            };
            // An actor that stopped meanwhile hands the job back: try again,
            // which starts a fresh one.
            match mailbox.send(job).await {
                Ok(()) => return,
                Err(mpsc::error::SendError(back)) => job = back,
            }
        }
    }

    /// Queues `job` for `key`, starting its actor if none runs. Sent under
    /// the registry lock, which a stopping actor also takes, so no job lands
    /// in a mailbox nobody reads.
    fn send(&self, key: Uuid, job: Job<S>) -> Result<(), Refused> {
        self.try_send(key, job).map_err(|_| Refused::Busy)
    }

    /// [`Self::send`], handing back the full mailbox and the job.
    #[allow(clippy::type_complexity)]
    fn try_send(&self, key: Uuid, mut job: Job<S>) -> Result<(), (mpsc::Sender<Job<S>>, Job<S>)> {
        let mut registry = lock(&self.registry);
        if let Some(mailbox) = registry.get(&key) {
            match mailbox.try_send(job) {
                Ok(()) => return Ok(()),
                Err(mpsc::error::TrySendError::Full(back)) => return Err((mailbox.clone(), back)),
                Err(mpsc::error::TrySendError::Closed(back)) => {
                    registry.remove(&key);
                    job = back;
                }
            }
        }
        let (mailbox, jobs) = mpsc::channel(self.capacity);
        // A fresh mailbox has room (`capacity > 0`).
        if mailbox.try_send(job).is_err() {
            unreachable!("a fresh mailbox has room");
        }
        registry.insert(key, mailbox);
        tokio::spawn(run(self.registry.clone(), key, jobs, self.idle));
        Ok(())
    }
}

fn lock<S>(
    registry: &Registry<S>,
) -> std::sync::MutexGuard<'_, HashMap<Uuid, mpsc::Sender<Job<S>>>> {
    registry.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One key's actor: runs its jobs in order, and stops once its state is idle
/// and nothing waits.
async fn run<S: Default + Send + 'static>(
    registry: Registry<S>,
    key: Uuid,
    mut jobs: mpsc::Receiver<Job<S>>,
    idle: fn(&S) -> bool,
) {
    let mut state = S::default();
    while let Some(mut job) = jobs.recv().await {
        loop {
            // A panic drops the answer: the caller hears `Failed`.
            let _ = AssertUnwindSafe(async { job(&mut state).await })
                .catch_unwind()
                .await;
            if !idle(&state) {
                break;
            }
            let mut running = lock(&registry);
            match jobs.try_recv() {
                Ok(next) => {
                    drop(running);
                    job = next;
                }
                Err(_) => {
                    running.remove(&key);
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn list() -> Actors<Vec<u32>> {
        Actors::new(256, Vec::is_empty)
    }
    fn count(capacity: usize) -> Actors<u32> {
        Actors::new(capacity, |s| *s == 0)
    }

    /// Holds `key`'s actor (counting 1) until the answer is sent; returns
    /// once it holds.
    async fn hold(actors: &Arc<Actors<u32>>, key: Uuid) -> oneshot::Sender<()> {
        let (release, held) = oneshot::channel::<()>();
        let (running, started) = oneshot::channel();
        let actors = actors.clone();
        tokio::spawn(async move {
            actors
                .ask(key, move |n| {
                    async move {
                        *n += 1;
                        let _ = running.send(());
                        let _ = held.await;
                    }
                    .boxed()
                })
                .await
        });
        started.await.unwrap();
        release
    }

    /// Queues `add` on `key` behind what is there, without waiting.
    async fn fill(actors: &Arc<Actors<u32>>, key: Uuid, add: u32) {
        let actors = actors.clone();
        tokio::spawn(async move {
            actors
                .ask(key, move |n| async move { *n += add }.boxed())
                .await
        });
        tokio::task::yield_now().await;
    }

    #[tokio::test]
    async fn ask_waiting_waits_for_room() {
        let actors = Arc::new(count(1));
        let key = Uuid::now_v7();
        let release = hold(&actors, key).await;
        fill(&actors, key, 10).await;
        let asked = tokio::spawn({
            let actors = actors.clone();
            async move { actors.ask_waiting(key, |n| async move { *n }.boxed()).await }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!asked.is_finished(), "waits while the mailbox is full");
        release.send(()).unwrap();
        assert_eq!(asked.await.unwrap(), Ok(11));
    }

    /// A caller that stops waiting for room still has its request run, as
    /// any request runs to the end once asked.
    #[tokio::test]
    async fn a_dropped_ask_waiting_still_runs() {
        let actors = Arc::new(count(1));
        let key = Uuid::now_v7();
        let release = hold(&actors, key).await;
        fill(&actors, key, 10).await;
        let asked = tokio::spawn({
            let actors = actors.clone();
            async move {
                actors
                    .ask_waiting(key, |n| async move { *n += 100 }.boxed())
                    .await
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        asked.abort();
        let _ = asked.await;
        release.send(()).unwrap();
        let seen = actors.ask_waiting(key, |n| async move { *n }.boxed()).await;
        assert_eq!(seen, Ok(111), "the dropped request ran");
    }

    #[tokio::test]
    async fn one_key_runs_in_order() {
        let actors = list();
        let k = Uuid::new_v4();
        let first = actors.ask(k, |s| {
            async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                s.push(1);
            }
            .boxed()
        });
        let second = actors.ask(k, |s| async move { s.push(2) }.boxed());
        let (a, b) = tokio::join!(first, second);
        assert!(a.is_ok() && b.is_ok());
        let state = actors
            .ask(k, |s| async move { s.clone() }.boxed())
            .await
            .unwrap();
        assert_eq!(state, vec![1, 2]);
    }

    #[tokio::test]
    async fn keys_do_not_wait_on_each_other() {
        let actors = std::sync::Arc::new(count(256));
        let (release, held) = oneshot::channel::<()>();
        let a = Uuid::new_v4();
        let blocked = tokio::spawn({
            let actors = actors.clone();
            async move {
                actors
                    .ask(a, |_| {
                        async move {
                            let _ = held.await;
                        }
                        .boxed()
                    })
                    .await
            }
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        let b = actors.ask(Uuid::new_v4(), |_| async move { 7 }.boxed());
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(1), b).await,
            Ok(Ok(7))
        ));
        let _ = release.send(());
        blocked.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_panic_answers_failed_and_keeps_state() {
        let actors = count(256);
        let k = Uuid::new_v4();
        actors
            .ask(k, |s| async move { *s = 5 }.boxed())
            .await
            .unwrap();
        let panicked = actors
            .ask(k, |_| async move { panic!("boom") }.boxed())
            .await;
        assert!(matches!(panicked, Err(Refused::Failed)));
        assert_eq!(
            actors.ask(k, |s| async move { *s }.boxed()).await.unwrap(),
            5
        );
    }

    #[tokio::test]
    async fn an_idle_key_stops_and_starts_fresh() {
        let actors = count(256);
        let k = Uuid::new_v4();
        actors
            .ask(k, |s| async move { *s = 3 }.boxed())
            .await
            .unwrap();
        assert_eq!(actors.keys(), vec![k]);
        actors
            .ask(k, |s| async move { *s = 0 }.boxed())
            .await
            .unwrap();
        // The actor stops right after answering.
        for _ in 0..100 {
            if actors.keys().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(actors.keys().is_empty());
        assert_eq!(
            actors.ask(k, |s| async move { *s }.boxed()).await.unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn a_full_mailbox_is_busy() {
        let actors = std::sync::Arc::new(count(1));
        let k = Uuid::new_v4();
        let (release, held) = oneshot::channel::<()>();
        let running = tokio::spawn({
            let actors = actors.clone();
            async move {
                actors
                    .ask(k, |s| {
                        async move {
                            *s = 1;
                            let _ = held.await;
                        }
                        .boxed()
                    })
                    .await
            }
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        let queued = tokio::spawn({
            let actors = actors.clone();
            async move { actors.ask(k, |_| async move {}.boxed()).await }
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        let refused = actors.ask(k, |_| async move {}.boxed()).await;
        assert!(matches!(refused, Err(Refused::Busy)));
        let _ = release.send(());
        running.await.unwrap().unwrap();
        queued.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_dropped_caller_does_not_cancel_its_job() {
        let actors = count(256);
        let k = Uuid::new_v4();
        actors
            .ask(k, |s| async move { *s = 1 }.boxed())
            .await
            .unwrap();
        let slow = actors.ask(k, |s| {
            async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                *s = 9;
            }
            .boxed()
        });
        let _ = tokio::time::timeout(Duration::from_millis(5), slow).await;
        assert_eq!(
            actors.ask(k, |s| async move { *s }.boxed()).await.unwrap(),
            9
        );
    }
}
