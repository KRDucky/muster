//! Named points where a test can stop the server mid-request, to put a
//! second request inside a window deterministically. Outside tests every
//! point is empty and compiles away.

#[cfg(not(test))]
#[inline(always)]
pub(crate) async fn point(_name: &'static str) {}

#[cfg(test)]
pub(crate) use armed::{arm, point};

#[cfg(test)]
mod armed {
    use std::collections::HashMap;
    use std::sync::{Mutex, PoisonError};

    use tokio::sync::oneshot;

    type Waiting = (oneshot::Sender<()>, oneshot::Receiver<()>);

    static ARMED: Mutex<Option<HashMap<&'static str, Waiting>>> = Mutex::new(None);

    /// A point a test armed: `reached` resolves when the code gets there,
    /// and the code waits there until `release` is sent (or dropped).
    pub(crate) struct Armed {
        pub(crate) reached: oneshot::Receiver<()>,
        pub(crate) release: oneshot::Sender<()>,
    }

    /// Arms `name` for its next pass only.
    pub(crate) fn arm(name: &'static str) -> Armed {
        let (reached_tx, reached) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        ARMED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .insert(name, (reached_tx, release_rx));
        Armed { reached, release }
    }

    /// Waits here if a test armed `name`; otherwise returns at once.
    pub(crate) async fn point(name: &'static str) {
        let waiting = ARMED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .and_then(|armed| armed.remove(name));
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
