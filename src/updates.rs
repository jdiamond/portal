/// How background work tells the main loop something happened, so the loop can
/// sleep until it does.
use tokio::sync::Notify;
use tokio::sync::mpsc::error::SendError;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::view::StatusUpdate;

/// Notified by every [`UpdateSender`]. A notification with nobody waiting is
/// kept for the next wait, so one sent while the loop is busy isn't lost.
static WAKE: Notify = Notify::const_new();

/// Wake the main loop, for a change that isn't an update.
pub fn wake() {
    WAKE.notify_one();
}

/// Wait until something wakes the main loop.
pub async fn woken() {
    WAKE.notified().await;
}

/// The sending end of a view's updates. Sending wakes the main loop, and
/// there's no way to send without doing so.
#[derive(Debug, Clone)]
pub struct UpdateSender(UnboundedSender<StatusUpdate>);

pub fn channel() -> (UpdateSender, UnboundedReceiver<StatusUpdate>) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    (UpdateSender(tx), rx)
}

impl UpdateSender {
    pub fn send(&self, update: StatusUpdate) -> Result<(), SendError<StatusUpdate>> {
        let sent = self.0.send(update);
        wake();
        sent
    }

    /// Whether the view has stopped listening.
    pub fn is_closed(&self) -> bool {
        self.0.is_closed()
    }

    /// Resolves once the view stops listening.
    pub async fn closed(&self) {
        self.0.closed().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn sending_wakes_a_loop_that_isnt_waiting_yet() {
        let (tx, mut rx) = channel();
        tx.send(StatusUpdate::SourceFinished { error: None })
            .unwrap();

        // The notification was kept, so this doesn't wait.
        tokio::time::timeout(Duration::from_secs(1), woken())
            .await
            .expect("the send woke the loop");
        assert!(rx.try_recv().is_ok());
    }
}
