//! Named points where a test can stop the server mid-request, to put a
//! second request inside a window deterministically. Each point is keyed (a
//! user or a community), so a test pauses only its own requests. Armed
//! points are process-wide, which is why the DB tests run with
//! `--test-threads=1`. Outside tests every point is empty and compiles away.

#[cfg(not(test))]
#[inline(always)]
pub(crate) async fn point_in(_name: &'static str, _key: uuid::Uuid) {}

/// Whether a test made `name` fail for `key`; never outside tests.
#[cfg(not(test))]
#[inline(always)]
pub(crate) fn fails_in(_name: &'static str, _key: uuid::Uuid) -> bool {
    false
}

#[cfg(test)]
pub(crate) use armed::{arm_in, fail_in, fails_in, point_in};

#[cfg(test)]
mod armed {
    use std::collections::HashMap;
    use std::sync::{Mutex, PoisonError};

    use tokio::sync::oneshot;

    use uuid::Uuid;

    type Waiting = (oneshot::Sender<()>, oneshot::Receiver<()>);

    /// A point's name and the key it is armed for.
    type Point = (&'static str, Uuid);

    static ARMED: Mutex<Option<HashMap<Point, Waiting>>> = Mutex::new(None);

    /// A point a test armed: `reached` resolves when the code gets there,
    /// and the code waits there until `release` is sent (or dropped).
    pub(crate) struct Armed {
        pub(crate) reached: oneshot::Receiver<()>,
        pub(crate) release: oneshot::Sender<()>,
    }

    /// Arms `name` for its next pass with `key` only.
    pub(crate) fn arm_in(name: &'static str, key: Uuid) -> Armed {
        let (reached_tx, reached) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        ARMED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .insert((name, key), (reached_tx, release_rx));
        Armed { reached, release }
    }

    static FAILING: Mutex<Option<std::collections::HashSet<Point>>> = Mutex::new(None);

    /// Makes `name` fail once for `key` (`fails_in`).
    pub(crate) fn fail_in(name: &'static str, key: Uuid) {
        FAILING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(Default::default)
            .insert((name, key));
    }

    /// Whether a test made `name` fail for `key`; true once.
    pub(crate) fn fails_in(name: &'static str, key: Uuid) -> bool {
        FAILING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .is_some_and(|failing| failing.remove(&(name, key)))
    }

    /// Waits here if a test armed `name` for `key`; otherwise returns at
    /// once.
    pub(crate) async fn point_in(name: &'static str, key: Uuid) {
        let waiting = ARMED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .and_then(|armed| armed.remove(&(name, key)));
        if let Some((reached, release)) = waiting {
            let _ = reached.send(());
            let _ = release.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use uuid::Uuid;

    #[tokio::test]
    async fn an_armed_point_waits_until_released() {
        let key = Uuid::now_v7();
        let armed = super::arm_in("pause.test.armed", key);
        let task = tokio::spawn(super::point_in("pause.test.armed", key));
        armed.reached.await.expect("reached");
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!task.is_finished());
        armed.release.send(()).expect("waiting");
        task.await.expect("ran");
    }

    #[tokio::test]
    async fn a_point_with_another_key_returns_at_once() {
        let _armed = super::arm_in("pause.test.other", Uuid::now_v7());
        tokio::time::timeout(
            Duration::from_secs(1),
            super::point_in("pause.test.other", Uuid::now_v7()),
        )
        .await
        .expect("returned");
    }
}
