//! The pinned message banner's state, without any UI.
//!
//! Ported from `widgets/splits/PinnedMessageWidget.cpp` (when the banner
//! shows and hides itself), `util/FormatTime.cpp` (`formatCountdown`) and
//! `HelixMinimalUser::formatted`.

use std::time::{Duration, Instant};

/// `PinnedMessageWidget`'s auto-hide timer.
pub const AUTO_HIDE: Duration = Duration::from_secs(30);

/// `UsernameDisplayMode`, for [`formatted_user`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NameMode {
    Username,
    LocalizedName,
    #[default]
    UsernameAndLocalizedName,
}

/// `HelixMinimalUser::formatted`.
pub fn formatted_user(login: &str, display_name: &str, mode: NameMode) -> String {
    let localized = !display_name.eq_ignore_ascii_case(login);
    match mode {
        NameMode::Username if localized => login.to_owned(),
        NameMode::Username | NameMode::LocalizedName => display_name.to_owned(),
        NameMode::UsernameAndLocalizedName if localized => {
            format!("{login} ({display_name})")
        }
        NameMode::UsernameAndLocalizedName => display_name.to_owned(),
    }
}

/// `formatCountdown`: `m:ss` or `h:mm:ss`, seconds rounded up.
pub fn format_countdown(remaining: Duration) -> String {
    let total = remaining.as_millis().div_ceil(1000);
    let (hours, mins, secs) = (total / 3600, (total % 3600) / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// Whether a split shows its channel's pinned message.
#[derive(Debug, Default, Clone)]
pub struct PinnedBanner {
    /// What the banner was last refreshed for; `None` without a pin.
    pin: Option<String>,
    /// `userToggled_`: `None` until the user toggled the banner, then
    /// whether they opened it.
    user_toggled: Option<bool>,
    visible: bool,
    /// `autoHideTimer_`.
    hide_at: Option<Instant>,
}

impl PinnedBanner {
    /// `refresh`, when the pinned message changed: `pin` names it (its ID,
    /// end time and who pinned it), `None` when nothing is pinned.
    /// Returns whether the banner shows.
    pub fn update(&mut self, pin: Option<&str>, always_show: bool, now: Instant) -> bool {
        if self.pin.as_deref() != pin {
            self.pin = pin.map(str::to_owned);
            if pin.is_some() {
                if self.user_toggled.unwrap_or(true) {
                    self.visible = true;
                }
                self.hide_at =
                    (!always_show && !self.user_toggled.unwrap_or(false)).then(|| now + AUTO_HIDE);
            } else {
                self.user_toggled = None;
                self.visible = false;
                self.hide_at = None;
            }
        }
        if self.hide_at.is_some_and(|at| now >= at) {
            self.hide_at = None;
            if !self.user_toggled.unwrap_or(false) {
                self.visible = false;
            }
        }
        self.visible
    }

    /// `toggleUserPinned`: the header's pin button.
    pub fn toggle(&mut self) {
        self.hide_at = None;
        self.visible = !self.visible;
        self.user_toggled = Some(self.visible);
    }

    /// "Hide for Yourself".
    pub fn hide(&mut self) {
        self.visible = false;
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    /// When [`update`](Self::update) next has something to do.
    pub fn next_change(&self) -> Option<Instant> {
        self.hide_at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_like_cpp() {
        assert_eq!(format_countdown(Duration::from_millis(59_001)), "01:00");
        assert_eq!(format_countdown(Duration::from_secs(61)), "01:01");
        assert_eq!(format_countdown(Duration::from_secs(3600 + 62)), "1:01:02");
        assert_eq!(format_countdown(Duration::ZERO), "00:00");
    }

    #[test]
    fn names_like_cpp() {
        use NameMode::*;
        assert_eq!(formatted_user("pajlada", "Pajlada", Username), "Pajlada");
        assert_eq!(formatted_user("a", "한국어", Username), "a");
        assert_eq!(formatted_user("a", "한국어", LocalizedName), "한국어");
        assert_eq!(
            formatted_user("a", "한국어", UsernameAndLocalizedName),
            "a (한국어)"
        );
        assert_eq!(
            formatted_user("pajlada", "Pajlada", UsernameAndLocalizedName),
            "Pajlada"
        );
    }

    #[test]
    fn hides_after_thirty_seconds() {
        let now = Instant::now();
        let mut banner = PinnedBanner::default();
        assert!(!banner.update(None, false, now));
        assert!(banner.update(Some("a"), false, now));
        assert!(banner.update(Some("a"), false, now + Duration::from_secs(29)));
        assert!(!banner.update(Some("a"), false, now + AUTO_HIDE));
        // A new pin shows again.
        assert!(banner.update(Some("b"), false, now + AUTO_HIDE));
    }

    #[test]
    fn always_show_keeps_it() {
        let now = Instant::now();
        let mut banner = PinnedBanner::default();
        assert!(banner.update(Some("a"), true, now));
        assert!(banner.update(Some("a"), true, now + Duration::from_secs(600)));
        assert_eq!(banner.next_change(), None);
    }

    #[test]
    fn user_toggles_win() {
        let now = Instant::now();
        let mut banner = PinnedBanner::default();
        banner.update(Some("a"), false, now);
        banner.toggle();
        assert!(!banner.visible());
        // Closed by the user: a new pin stays hidden.
        assert!(!banner.update(Some("b"), false, now));
        banner.toggle();
        // Opened by the user: no auto-hide.
        assert!(banner.update(Some("b"), false, now + AUTO_HIDE));
        assert!(banner.update(Some("c"), false, now + AUTO_HIDE * 2));
        // Unpinned: forget the toggle.
        assert!(!banner.update(None, false, now));
        banner.update(Some("d"), false, now);
        assert!(banner.visible());
        banner.hide();
        assert!(!banner.update(Some("d"), false, now));
    }
}
