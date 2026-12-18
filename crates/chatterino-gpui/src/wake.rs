//! Carries [`Repaint`] requests from any thread to the GPUI thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chatterino_session::Repaint;
use futures_util::future::{Either, select};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// The receiving end: [`Wakes::next`] resolves when the UI should catch up.
pub struct Wakes {
    rx: UnboundedReceiver<Option<Duration>>,
    /// A "now" request is queued and not yet handled; more are dropped.
    pending: Arc<AtomicBool>,
    /// The earliest "no later than" request.
    deadline: Option<Instant>,
}

/// A [`Repaint`] handle and the queue it feeds.
pub fn channel() -> (Repaint, Wakes) {
    let (tx, rx): (UnboundedSender<Option<Duration>>, _) = unbounded_channel();
    let pending = Arc::new(AtomicBool::new(false));
    let repaint = {
        let pending = pending.clone();
        Repaint::new(move |after| {
            if after.is_none() && pending.swap(true, Ordering::AcqRel) {
                return;
            }
            let _ = tx.send(after);
        })
    };
    let wakes = Wakes {
        rx,
        pending,
        deadline: None,
    };
    (repaint, wakes)
}

impl Wakes {
    /// Waits for the next request to draw. `sleep` makes the toolkit's
    /// timer. Returns `false` once every [`Repaint`] handle is gone.
    pub async fn next<T>(&mut self, sleep: impl Fn(Duration) -> T) -> bool
    where
        T: Future<Output = ()> + Unpin,
    {
        loop {
            let request = match self.deadline {
                Some(at) => {
                    let timer = sleep(at.saturating_duration_since(Instant::now()));
                    match select(std::pin::pin!(self.rx.recv()), timer).await {
                        Either::Left((request, _)) => request,
                        Either::Right(_) => break,
                    }
                }
                None => self.rx.recv().await,
            };
            match request {
                None => return false,
                Some(None) => break,
                Some(Some(after)) => {
                    let at = Instant::now() + after;
                    self.deadline = Some(self.deadline.map_or(at, |d| d.min(at)));
                }
            }
        }
        self.deadline = None;
        // Requests from here on queue another round.
        self.pending.store(false, Ordering::Release);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sleep(d: Duration) -> std::pin::Pin<Box<dyn Future<Output = ()>>> {
        Box::pin(tokio::time::sleep(d))
    }

    #[tokio::test(start_paused = true)]
    async fn coalesces_requests_and_keeps_the_earliest_deadline() {
        let (repaint, mut wakes) = channel();
        repaint.request_repaint();
        repaint.request_repaint();
        repaint.request_repaint();
        assert!(wakes.next(sleep).await);
        // The three requests were one round.
        assert!(wakes.rx.try_recv().is_err());

        repaint.request_repaint_after(Duration::from_secs(3600));
        repaint.request_repaint_after(Duration::from_secs(5));
        let start = tokio::time::Instant::now();
        assert!(wakes.next(sleep).await);
        let waited = start.elapsed();
        assert!(waited >= Duration::from_secs(5) && waited < Duration::from_secs(60));

        drop(repaint);
        assert!(!wakes.next(sleep).await);
    }
}
