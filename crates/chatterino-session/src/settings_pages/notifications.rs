//! The Live Notifications page's model.
//!
//! Ported from `widgets/settingspages/NotificationPage.cpp`, with the
//! channel list of `controllers/notifications/NotificationController.cpp`
//! (`/notifications/twitch`) and the toast actions of
//! `singletons/Toasts.cpp` (`findStringFromReaction`).

use chatterino_settings::enums::ToastReaction;
use chatterino_settings::{Settings, keys};

use super::table::{Column, ColumnKind, Row};
use super::view::{Item, Layout, Widget};

/// `NotificationController::twitchSetting_`.
pub const TWITCH_CHANNELS: &str = crate::NOTIFIED_CHANNELS;

pub const COLUMNS: [Column; 1] = [Column::new("Twitch channels", ColumnKind::Text, true)];

/// `Toasts::findStringFromReaction` (texts from `CommonTexts.hpp`).
pub fn reaction_text(reaction: ToastReaction) -> &'static str {
    match reaction {
        ToastReaction::OpenInBrowser => "Open stream in browser",
        ToastReaction::OpenInPlayer => "Open player in browser",
        ToastReaction::OpenInStreamlink => "Open in streamlink",
        ToastReaction::DontOpen => "Don't open",
        ToastReaction::OpenInCustomPlayer => "Open in custom player",
    }
}

/// `TWITCH_USER_LOGIN_PATTERN` (`^[a-z0-9]\w{0,24}$`, case-insensitive),
/// checked after trimming like `TrimRegExpValidator`.
pub fn is_valid_login(name: &str) -> bool {
    let name = name.trim();
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.chars().count() <= 25
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A row of the channel table.
pub struct Channel(pub String);

impl Row for Channel {
    fn text(&self, _column: usize) -> String {
        self.0.clone()
    }

    fn set_text(&mut self, _column: usize, value: String) {
        // The validator doesn't accept anything else.
        if is_valid_login(&value) {
            self.0 = value.trim().to_owned();
        }
    }
}

/// `filterItemsRec`: the tab names and checkbox texts (its labels are
/// plain `QLabel`s, which the search doesn't look at).
pub fn filter(query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let q = query.to_lowercase();
    let mut texts = vec![
        "Options",
        "Selected Channels",
        "Flash taskbar",
        "Play sound for selected channels",
        "Play sound for any channel going live",
        "Suppress live notifications on startup",
        "Custom sound",
    ];
    if cfg!(windows) {
        texts.extend([
            "Show notification",
            "Create start menu shortcut (requires restart)",
        ]);
    }
    texts.iter().any(|t| t.to_lowercase().contains(&q))
}

/// The "Options" tab's text above the checkboxes.
pub const OPTIONS_NOTE: &str = "You can be informed when certain channels go live. You must be logged in to receive live notifications.\nYou can be informed in multiple ways:";

/// The "Selected Channels" tab's text above the table.
pub const CHANNELS_NOTE: &str =
    "These are the channels for which you will be informed when they go live:";

/// The channels in the table.
pub fn load_channels(settings: &Settings) -> Vec<Channel> {
    settings
        .get_serde::<Vec<String>>(TWITCH_CHANNELS)
        .into_iter()
        .map(Channel)
        .collect()
}

pub fn store_channels(settings: &mut Settings, rows: &[Channel]) {
    let names: Vec<&str> = rows.iter().map(|c| c.0.as_str()).collect();
    settings.set_serde(TWITCH_CHANNELS, &names);
}

/// `addChannelNotification("channel", Platform::Twitch)`.
pub fn new_channel() -> Channel {
    Channel("channel".to_owned())
}

/// The "Options" tab as setting rows.
pub fn options_layout() -> Vec<Item> {
    let mut l = Layout::default();
    l.description(OPTIONS_NOTE);
    l.add(Widget::checkbox(
        "Flash taskbar",
        &keys::NOTIFICATION_FLASH_TASKBAR,
    ));
    l.add(Widget::checkbox(
        "Play sound for selected channels",
        &keys::NOTIFICATION_PLAY_SOUND,
    ));
    l.add(Widget::checkbox(
        "Play sound for any channel going live",
        &keys::NOTIFICATION_ON_ANY_CHANNEL,
    ));
    l.add(Widget::checkbox(
        "Suppress live notifications on startup",
        &keys::SUPPRESS_INITIAL_LIVE_NOTIFICATION,
    ));
    // Toasts exist on Windows (and with libnotify, which this build doesn't
    // use).
    if cfg!(windows) {
        l.add(Widget::checkbox(
            "Show notification",
            &keys::NOTIFICATION_TOAST,
        ));
        l.add(
            Widget::checkbox(
                "Create start menu shortcut (requires restart)",
                &keys::CREATE_SHORTCUT_FOR_TOASTS,
            )
            .tooltip(
                "When enabled, a shortcut will be created inside your start menu folder if needed by live notifications.\n(On portable mode, this is disabled by default)",
            ),
        );
        l.add(Widget::enum_dropdown(
            "Action when clicking on a notification",
            &keys::OPEN_FROM_TOAST,
            ToastReaction::ALL,
            reaction_text,
        ));
    }
    l.items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_validation_matches_pattern() {
        assert!(is_valid_login("forsen"));
        assert!(is_valid_login(" Pajlada_ "));
        assert!(is_valid_login("1abc"));
        assert!(!is_valid_login("_abc"));
        assert!(!is_valid_login(""));
        assert!(!is_valid_login("a b"));
        assert!(!is_valid_login(&"a".repeat(26)));
        let mut c = Channel("x".to_owned());
        c.set_text(0, "bad name".to_owned());
        assert_eq!(c.0, "x");
        c.set_text(0, " good ".to_owned());
        assert_eq!(c.0, "good");
    }

    #[test]
    fn reaction_texts() {
        assert_eq!(reaction_text(ToastReaction::DontOpen), "Don't open");
        assert!(filter("flash"));
        assert!(!filter("zzz"));
    }
}
