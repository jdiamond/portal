/// How background work tells the main loop something happened, so the loop can
/// sleep until it does.
use std::sync::Arc;

use tokio::sync::Notify;
use tokio::sync::mpsc::error::SendError;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::view::StatusUpdate;

/// What wakes an app's main loop. Clones share one wake-up, and so do all the
/// views of an app. A wake-up with nobody waiting is kept for the next wait,
/// so one sent while the loop is busy isn't lost.
#[derive(Debug, Clone, Default)]
pub struct Wake(Arc<Notify>);

impl Wake {
    /// Wake the main loop, for a change that isn't an update.
    pub fn wake(&self) {
        self.0.notify_one();
    }

    /// Wait until something wakes the main loop.
    pub async fn woken(&self) {
        self.0.notified().await;
    }
}

/// The sending end of a view's updates. Sending wakes the main loop, and
/// there's no way to send without doing so.
#[derive(Debug, Clone)]
pub struct UpdateSender {
    updates: UnboundedSender<StatusUpdate>,
    wake: Wake,
}

pub fn channel(wake: &Wake) -> (UpdateSender, UnboundedReceiver<StatusUpdate>) {
    let (updates, rx) = tokio::sync::mpsc::unbounded_channel();
    let wake = wake.clone();
    (UpdateSender { updates, wake }, rx)
}

impl UpdateSender {
    pub fn send(&self, update: StatusUpdate) -> Result<(), SendError<StatusUpdate>> {
        let sent = self.updates.send(update);
        self.wake.wake();
        sent
    }

    /// Wake the main loop for something that isn't an update.
    pub fn wake(&self) {
        self.wake.wake();
    }

    /// Whether the view has stopped listening.
    pub fn is_closed(&self) -> bool {
        self.updates.is_closed()
    }

    /// Resolves once the view stops listening.
    pub async fn closed(&self) {
        self.updates.closed().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn sending_wakes_a_loop_that_isnt_waiting_yet() {
        let wake = Wake::default();
        let (tx, mut rx) = channel(&wake);
        tx.send(StatusUpdate::SourceFinished { error: None })
            .unwrap();

        // The notification was kept, so this doesn't wait.
        tokio::time::timeout(Duration::from_secs(1), wake.woken())
            .await
            .expect("the send woke the loop");
        assert!(rx.try_recv().is_ok());
    }

    #[tokio::test]
    async fn an_apps_wake_is_its_own() {
        let (mine, other) = (Wake::default(), Wake::default());
        let (tx, _rx) = channel(&other);
        tx.send(StatusUpdate::SourceFinished { error: None })
            .unwrap();

        let woke = tokio::time::timeout(Duration::from_millis(100), mine.woken()).await;
        assert!(woke.is_err(), "another app's update woke this one");
    }
}
