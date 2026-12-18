//! Pausing a chat view (`ChannelView::pause`, `unpause`, `updatePauses`):
//! while any pause holds, the view keeps showing the messages it had and
//! new ones wait. Times are seconds on any steady clock.

use std::collections::HashMap;

/// `PauseReason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PauseReason {
    /// The pointer moves over the view (`pauseOnHoverDuration`).
    Mouse,
    /// A left press with "Double click to open links" on (200 ms).
    DoubleClick,
    /// The "Pause while holding a key" modifier is held.
    KeyboardModifier,
}

/// How long a click pauses with `linksDoubleClickOnly`, in seconds.
pub const DOUBLE_CLICK_PAUSE: f64 = 0.2;

/// The pauses holding a view, each until a time or (`None`) until it is
/// lifted.
#[derive(Clone, Debug, Default)]
pub struct Pauses {
    pauses: HashMap<PauseReason, Option<f64>>,
}

impl Pauses {
    /// Pauses until `until`, or indefinitely. A timed pause only ever
    /// gets longer, and doesn't shorten an indefinite one.
    pub fn pause(&mut self, reason: PauseReason, until: Option<f64>) {
        match until {
            Some(t) => match self.pauses.get_mut(&reason) {
                None => {
                    self.pauses.insert(reason, Some(t));
                }
                Some(Some(prev)) if *prev < t => *prev = t,
                Some(_) => {}
            },
            None => {
                self.pauses.insert(reason, None);
            }
        }
    }

    pub fn unpause(&mut self, reason: PauseReason) {
        self.pauses.remove(&reason);
    }

    /// Drops pauses that ended by `now` (the pause timer) and returns
    /// whether the view is still paused.
    pub fn update(&mut self, now: f64) -> bool {
        self.pauses.retain(|_, end| end.is_none_or(|e| e > now));
        self.is_paused()
    }

    pub fn is_paused(&self) -> bool {
        !self.pauses.is_empty()
    }

    /// When the next timed pause ends, to wake up then.
    pub fn next_end(&self) -> Option<f64> {
        self.pauses
            .values()
            .flatten()
            .copied()
            .min_by(f64::total_cmp)
    }

    /// `ChannelView::mouseMoveEvent`'s pause on hover: `duration` is the
    /// `pauseOnHoverDuration` setting (seconds; below -0.5 indefinite,
    /// about 0 off).
    pub fn hover(&mut self, duration: f32, now: f64) {
        if duration > 0.001 {
            self.pause(PauseReason::Mouse, Some(now + f64::from(duration)));
        } else if duration < -0.5 {
            self.pause(PauseReason::Mouse, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timed_pauses_end() {
        let mut p = Pauses::default();
        assert!(!p.update(0.0));
        p.pause(PauseReason::DoubleClick, Some(0.2));
        assert!(p.update(0.1));
        assert_eq!(p.next_end(), Some(0.2));
        assert!(!p.update(0.2));
    }

    #[test]
    fn timed_pause_only_grows() {
        let mut p = Pauses::default();
        p.pause(PauseReason::Mouse, Some(2.0));
        p.pause(PauseReason::Mouse, Some(1.0));
        assert!(p.update(1.5));
        p.pause(PauseReason::Mouse, Some(3.0));
        assert!(p.update(2.5));
    }

    #[test]
    fn indefinite_pause_holds_until_lifted() {
        let mut p = Pauses::default();
        p.pause(PauseReason::KeyboardModifier, None);
        p.pause(PauseReason::KeyboardModifier, Some(1.0));
        assert!(p.update(100.0));
        assert_eq!(p.next_end(), None);
        p.unpause(PauseReason::KeyboardModifier);
        assert!(!p.update(100.0));
    }

    #[test]
    fn hover_follows_the_setting() {
        let mut p = Pauses::default();
        p.hover(0.0, 0.0);
        assert!(!p.is_paused());
        p.hover(1.5, 10.0);
        assert!(p.update(11.0));
        assert!(!p.update(11.5));
        p.hover(-1.0, 20.0);
        assert!(p.update(1e9));
    }
}
