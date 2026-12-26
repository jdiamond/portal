//! How background work tells the main loop something happened, so the loop can
//! sleep until it does.

use std::sync::Arc;

use tokio::sync::Notify;
use tokio::sync::mpsc::error::SendError;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::view::StatusUpdate;

/// What wakes an app's main loop. A clone is the same signal, which is how the
/// app shares its own with all its views, and a default one is new. A signal
/// sent with nobody waiting is kept for the next wait, so one sent while the
/// loop is busy isn't lost.
#[derive(Debug, Clone, Default)]
pub struct WakeSignal(Arc<Notify>);

impl WakeSignal {
    /// Wake the main loop.
    pub fn send(&self) {
        self.0.notify_one();
    }

    /// Wait until something wakes the main loop.
    pub async fn wait(&self) {
        self.0.notified().await;
    }
}

/// The sending end of a view's updates. Sending wakes the main loop, and
/// there's no way to send without doing so.
#[derive(Debug, Clone)]
pub struct UpdateSender {
    updates: UnboundedSender<StatusUpdate>,
    wake_signal: WakeSignal,
}

pub fn channel(wake_signal: &WakeSignal) -> (UpdateSender, UnboundedReceiver<StatusUpdate>) {
    let (updates, rx) = tokio::sync::mpsc::unbounded_channel();
    let wake_signal = wake_signal.clone();
    (
        UpdateSender {
            updates,
            wake_signal,
        },
        rx,
    )
}

impl UpdateSender {
    pub fn send(&self, update: StatusUpdate) -> Result<(), SendError<StatusUpdate>> {
        let sent = self.updates.send(update);
        self.wake_signal.send();
        sent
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
        let wake_signal = WakeSignal::default();
        let (tx, mut rx) = channel(&wake_signal);
        tx.send(StatusUpdate::ListFinished { error: None }).unwrap();

        // The notification was kept, so this doesn't wait.
        tokio::time::timeout(Duration::from_secs(1), wake_signal.wait())
            .await
            .expect("the send woke the loop");
        assert!(rx.try_recv().is_ok());
    }

    #[tokio::test]
    async fn an_apps_wake_signal_is_its_own() {
        let (mine, other) = (WakeSignal::default(), WakeSignal::default());
        let (tx, _rx) = channel(&other);
        tx.send(StatusUpdate::ListFinished { error: None }).unwrap();

        let woke = tokio::time::timeout(Duration::from_millis(100), mine.wait()).await;
        assert!(woke.is_err(), "another app's update woke this one");
    }
}
