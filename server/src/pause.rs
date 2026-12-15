//! Named points where a test can stop the server mid-request, to put a
//! second request inside a window deterministically. Outside tests every
//! point is empty and compiles away.

#[cfg(not(test))]
#[inline(always)]
pub(crate) async fn point(_name: &'static str) {}

/// [`point`] for one key (a community), so a test pauses only its own.
#[cfg(not(test))]
#[inline(always)]
pub(crate) async fn point_in(_name: &'static str, _key: uuid::Uuid) {}

#[cfg(test)]
pub(crate) use armed::{arm, arm_in, point, point_in};

#[cfg(test)]
mod armed {
    use std::collections::HashMap;
    use std::sync::{Mutex, PoisonError};

    use tokio::sync::oneshot;

    use uuid::Uuid;

    type Waiting = (oneshot::Sender<()>, oneshot::Receiver<()>);

    /// A point's name, and the key it is armed for, if any.
    type Point = (&'static str, Option<Uuid>);

    static ARMED: Mutex<Option<HashMap<Point, Waiting>>> = Mutex::new(None);

    /// A point a test armed: `reached` resolves when the code gets there,
    /// and the code waits there until `release` is sent (or dropped).
    pub(crate) struct Armed {
        pub(crate) reached: oneshot::Receiver<()>,
        pub(crate) release: oneshot::Sender<()>,
    }

    /// Arms `name` for its next pass only.
    pub(crate) fn arm(name: &'static str) -> Armed {
        arm_at(name, None)
    }

    /// Arms `name` for its next pass with `key` only (`point_in`).
    pub(crate) fn arm_in(name: &'static str, key: Uuid) -> Armed {
        arm_at(name, Some(key))
    }

    fn arm_at(name: &'static str, key: Option<Uuid>) -> Armed {
        let (reached_tx, reached) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        ARMED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .insert((name, key), (reached_tx, release_rx));
        Armed { reached, release }
    }

    /// Waits here if a test armed `name`; otherwise returns at once.
    pub(crate) async fn point(name: &'static str) {
        wait(name, None).await;
    }

    /// Waits here if a test armed `name` for `key`.
    pub(crate) async fn point_in(name: &'static str, key: Uuid) {
        wait(name, Some(key)).await;
    }

    async fn wait(name: &'static str, key: Option<Uuid>) {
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

    #[tokio::test]
    async fn an_armed_point_waits_until_released() {
        let armed = super::arm("pause.test.armed");
        let task = tokio::spawn(super::point("pause.test.armed"));
        armed.reached.await.expect("reached");
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!task.is_finished());
        armed.release.send(()).expect("waiting");
        task.await.expect("ran");
    }

    #[tokio::test]
    async fn an_unarmed_point_returns_at_once() {
        tokio::time::timeout(Duration::from_secs(1), super::point("pause.test.unarmed"))
            .await
            .expect("returned");
    }
}
