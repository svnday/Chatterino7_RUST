//! How background work asks the UI to draw again.

use std::collections::HashSet;
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// Wakes the UI so it picks up new results. Cheap to clone and safe to
/// call from any thread; each renderer supplies its own way to wake.
///
/// It also knows which channels are on screen, when the renderer says so,
/// so that chat arriving in hidden tabs needn't draw anything soon.
#[derive(Clone)]
pub struct Repaint {
    wake: Arc<dyn Fn(Option<Duration>) + Send + Sync>,
    /// Lowercase names of the channels being shown; `None` until a
    /// renderer reports them, which counts every channel as shown.
    shown: Arc<RwLock<Option<HashSet<String>>>>,
}

impl Repaint {
    /// `wake` is called with `None` to draw as soon as possible, or with
    /// the longest time the UI may wait before it draws again.
    pub fn new(wake: impl Fn(Option<Duration>) + Send + Sync + 'static) -> Self {
        Self {
            wake: Arc::new(wake),
            shown: Arc::default(),
        }
    }

    /// Says which channels are on screen now (any letter case), or `None`
    /// if that isn't known, so that all of them count.
    pub fn set_shown_channels(&self, channels: Option<HashSet<String>>) {
        let channels =
            channels.map(|set| set.into_iter().map(|c| c.to_ascii_lowercase()).collect());
        let same = self.shown.read().is_ok_and(|shown| *shown == channels);
        if !same && let Ok(mut shown) = self.shown.write() {
            *shown = channels;
        }
    }

    /// Whether `channel` is on screen, as far as is known.
    pub fn shows_channel(&self, channel: &str) -> bool {
        match self.shown.read().as_deref() {
            Ok(Some(shown)) => shown.contains(&channel.to_ascii_lowercase()),
            _ => true,
        }
    }

    /// A handle that wakes nothing, for tests and headless use.
    pub fn none() -> Self {
        Self::new(|_| {})
    }

    pub fn request_repaint(&self) {
        (self.wake)(None);
    }

    pub fn request_repaint_after(&self, after: Duration) {
        (self.wake)(Some(after));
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

    #[test]
    fn every_channel_counts_as_shown_until_told_otherwise() {
        let repaint = Repaint::none();
        assert!(repaint.shows_channel("forsen"));
        repaint.set_shown_channels(Some(HashSet::from(["Forsen".to_owned()])));
        assert!(repaint.clone().shows_channel("forsen"));
        assert!(repaint.shows_channel("FORSEN"));
        assert!(!repaint.shows_channel("xqc"));
        repaint.set_shown_channels(None);
        assert!(repaint.shows_channel("xqc"));
    }
}
