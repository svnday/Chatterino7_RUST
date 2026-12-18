//! How background work asks the UI to draw again.

use std::sync::Arc;
use std::time::Duration;

/// Wakes the UI so it picks up new results. Cheap to clone and safe to
/// call from any thread; each renderer supplies its own way to wake.
#[derive(Clone)]
pub struct Repaint(Arc<dyn Fn(Option<Duration>) + Send + Sync>);

impl Repaint {
    /// `wake` is called with `None` to draw as soon as possible, or with
    /// the longest time the UI may wait before it draws again.
    pub fn new(wake: impl Fn(Option<Duration>) + Send + Sync + 'static) -> Self {
        Self(Arc::new(wake))
    }

    /// A handle that wakes nothing, for tests and headless use.
    pub fn none() -> Self {
        Self::new(|_| {})
    }

    pub fn request_repaint(&self) {
        (self.0)(None);
    }

    pub fn request_repaint_after(&self, after: Duration) {
        (self.0)(Some(after));
    }
}

impl std::fmt::Debug for Repaint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Repaint")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn passes_the_delay_on() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let repaint = {
            let seen = seen.clone();
            Repaint::new(move |after| seen.lock().unwrap().push(after))
        };
        repaint.request_repaint();
        repaint
            .clone()
            .request_repaint_after(Duration::from_secs(2));
        assert_eq!(*seen.lock().unwrap(), [None, Some(Duration::from_secs(2))]);
    }
}
