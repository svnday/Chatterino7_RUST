//! The Live Notifications page.
//!
//! Ported from `widgets/settingspages/NotificationPage.cpp`, with the
//! channel list of `controllers/notifications/NotificationController.cpp`
//! (`/notifications/twitch`) and the toast actions of
//! `singletons/Toasts.cpp` (`findStringFromReaction`).

use chatterino_settings::enums::ToastReaction;
use chatterino_settings::{Settings, keys};
use eframe::egui;

use super::table::{Column, ColumnKind, EditableTable, Row, TableOptions};

/// `NotificationController::twitchSetting_`.
pub const TWITCH_CHANNELS: &str = chatterino_session::NOTIFIED_CHANNELS;

const COLUMNS: [Column; 1] = [Column::new("Twitch channels", ColumnKind::Text, true)];

/// The page's two `QTabWidget` tabs.
#[derive(Default, PartialEq, Eq, Clone, Copy)]
pub enum PageTab {
    #[default]
    Options,
    SelectedChannels,
}

#[derive(Default)]
pub struct NotificationsPage {
    tab: PageTab,
    table: EditableTable,
}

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

struct Channel(String);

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

impl NotificationsPage {
    pub fn show(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, PageTab::Options, "Options");
            ui.selectable_value(
                &mut self.tab,
                PageTab::SelectedChannels,
                "Selected Channels",
            );
        });
        ui.separator();

        // The custom sound row sits below the tabs, as in the C++ layout.
        let bottom = 36.0;
        let height = (ui.available_height() - bottom).max(100.0);
        ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
            ui.set_min_height(height);
            match self.tab {
                PageTab::Options => options(ui, settings),
                PageTab::SelectedChannels => self.channels(ui, settings),
            }
        });

        ui.horizontal(|ui| {
            checkbox(
                ui,
                settings,
                "Custom sound",
                &keys::NOTIFICATION_CUSTOM_SOUND,
                None,
            );
            if ui.button("Select custom sound file").clicked()
                && let Some(file) = rfd::FileDialog::new()
                    .set_title("Open Sound")
                    .add_filter("Audio Files", &["mp3", "wav"])
                    .pick_file()
            {
                settings.set(&keys::NOTIFICATION_PATH_SOUND, file.display().to_string());
            }
        });
    }

    fn channels(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        ui.label("These are the channels for which you will be informed when they go live:");
        let mut rows: Vec<Channel> = settings
            .get_serde::<Vec<String>>(TWITCH_CHANNELS)
            .into_iter()
            .map(Channel)
            .collect();
        let response = self.table.show(
            ui,
            &mut rows,
            TableOptions {
                id: "notification-channels",
                columns: &COLUMNS,
                movable: true,
                show_header: true,
                search: ("", &[]),
                extra_buttons: None,
            },
        );
        if response.add_pressed {
            // `addChannelNotification("channel", Platform::Twitch)`
            rows.push(Channel("channel".to_owned()));
        }
        if response.changed || response.add_pressed {
            let names: Vec<String> = rows.into_iter().map(|c| c.0).collect();
            settings.set_serde(TWITCH_CHANNELS, &names);
        }
    }
}

fn options(ui: &mut egui::Ui, settings: &mut Settings) {
    ui.label(
        "You can be informed when certain channels go live. You must be logged in to receive live notifications.\nYou can be informed in multiple ways:",
    );
    checkbox(
        ui,
        settings,
        "Flash taskbar",
        &keys::NOTIFICATION_FLASH_TASKBAR,
        None,
    );
    checkbox(
        ui,
        settings,
        "Play sound for selected channels",
        &keys::NOTIFICATION_PLAY_SOUND,
        None,
    );
    checkbox(
        ui,
        settings,
        "Play sound for any channel going live",
        &keys::NOTIFICATION_ON_ANY_CHANNEL,
        None,
    );
    checkbox(
        ui,
        settings,
        "Suppress live notifications on startup",
        &keys::SUPPRESS_INITIAL_LIVE_NOTIFICATION,
        None,
    );
    // Toasts exist on Windows (and with libnotify, which this build doesn't
    // use).
    if cfg!(windows) {
        checkbox(
            ui,
            settings,
            "Show notification",
            &keys::NOTIFICATION_TOAST,
            None,
        );
        checkbox(
            ui,
            settings,
            "Create start menu shortcut (requires restart)",
            &keys::CREATE_SHORTCUT_FOR_TOASTS,
            Some(
                "When enabled, a shortcut will be created inside your start menu folder if needed by live notifications.\n(On portable mode, this is disabled by default)",
            ),
        );
        ui.horizontal(|ui| {
            ui.add_space(40.0);
            ui.label("Action when clicking on a notification:  ");
            let current = settings.get(&keys::OPEN_FROM_TOAST);
            egui::ComboBox::from_id_salt("toast-reaction")
                .selected_text(reaction_text(current))
                .show_ui(ui, |ui| {
                    for r in ToastReaction::ALL {
                        if ui
                            .selectable_label(*r == current, reaction_text(*r))
                            .clicked()
                        {
                            settings.set(&keys::OPEN_FROM_TOAST, *r);
                        }
                    }
                });
        });
    }
}

fn checkbox(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    label: &str,
    setting: &'static chatterino_settings::Setting<bool>,
    tooltip: Option<&str>,
) {
    let mut value = settings.get(setting);
    let r = ui.checkbox(&mut value, label);
    let r = match tooltip {
        Some(t) => r.on_hover_text(t),
        None => r,
    };
    if r.changed() {
        settings.set(setting, value);
    }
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
