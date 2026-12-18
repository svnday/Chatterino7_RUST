//! The Moderation page: Logs, Moderation buttons, User Timeout Buttons.
//!
//! Ported from `widgets/settingspages/ModerationPage.cpp`, with the list
//! formats of `controllers/logging/ChannelLog.hpp` (`/logging/channels`)
//! and `controllers/moderationactions/ModerationAction.hpp`
//! (`/moderation/actions`).

use std::path::{Path, PathBuf};

use chatterino_settings::{Settings, TimeoutButton, keys};
use eframe::egui;
use serde::{Deserialize, Serialize};

use super::table::{Column, ColumnKind, EditableTable, Row, TableOptions};
use super::view;

#[derive(Default, PartialEq, Eq, Clone, Copy)]
pub enum PageTab {
    #[default]
    Logs,
    ModerationButtons,
    TimeoutButtons,
}

/// `ChannelLog`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelLog {
    #[serde(default)]
    pub channel_name: String,
}

impl Row for ChannelLog {
    fn text(&self, _column: usize) -> String {
        self.channel_name.clone()
    }
    fn set_text(&mut self, _column: usize, value: String) {
        // `ChannelLog` stores names lowercased.
        self.channel_name = value.to_lowercase();
    }
}

/// `ModerationAction`: a command pattern and an optional icon URL.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModerationAction {
    #[serde(default)]
    pub pattern: String,
    #[serde(default)]
    pub icon: String,
}

impl Row for ModerationAction {
    fn text(&self, column: usize) -> String {
        match column {
            0 => self.pattern.clone(),
            // `setFilePathItem`: the file name.
            _ => icon_file_name(&self.icon),
        }
    }
    fn set_text(&mut self, column: usize, value: String) {
        if column == 0 {
            self.pattern = value;
        }
    }
}

fn icon_file_name(url: &str) -> String {
    url.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// `QUrl::fromLocalFile(path).toString()`.
fn file_url(path: &Path) -> String {
    let p = path.display().to_string().replace('\\', "/");
    if p.starts_with('/') {
        format!("file://{p}")
    } else {
        format!("file:///{p}")
    }
}

/// `shortenString`: cut after `max` characters and add "...".
fn shorten_string(text: &str, max: usize) -> String {
    if text.chars().count() > max {
        format!("{}...", text.chars().take(max).collect::<String>())
    } else {
        text.to_owned()
    }
}

/// `formatSize`.
pub fn format_size(size: u64) -> String {
    const UNITS: [&str; 6] = ["Bytes", "KB", "MB", "GB", "TB", "PB"];
    let mut out = size as f64;
    let mut i = 0;
    while i < UNITS.len() - 1 && out >= 1024.0 {
        out /= 1024.0;
        i += 1;
    }
    format!("{out:.2} {}", UNITS[i])
}

fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// The log timestamp formats offered (`createComboBox` items).
const LOG_TIMESTAMP_FORMATS: [&str; 13] = [
    "Disable",
    "h:mm",
    "hh:mm",
    "h:mm a",
    "hh:mm a",
    "h:mm:ss",
    "hh:mm:ss",
    "h:mm:ss a",
    "hh:mm:ss a",
    "h:mm:ss.zzz",
    "h:mm:ss.zzz a",
    "hh:mm:ss.zzz",
    "hh:mm:ss.zzz a",
];

const UNITS: [&str; 5] = ["s", "m", "h", "d", "w"];

#[derive(Default)]
pub struct ModerationPage {
    pub tab: PageTab,
    logs_table: EditableTable,
    actions_table: EditableTable,
    /// The logs folder size line, computed when the page opens or the
    /// folder changes (`fetchLogDirectorySize`).
    size_label: Option<(String, String)>,
    /// The duration boxes' text, which may be briefly invalid while typing.
    durations: Vec<String>,
}

/// `getPaths().messageLogDirectory`.
fn default_logs_dir() -> Option<PathBuf> {
    chatterino_core::paths::Paths::new(None)
        .ok()
        .map(|p| p.logs)
}

pub fn logs_dir(settings: &Settings) -> Option<PathBuf> {
    let custom = settings.get(&keys::LOG_PATH);
    if custom.is_empty() {
        default_logs_dir()
    } else {
        Some(PathBuf::from(custom))
    }
}

/// `filterItemsRec`: tab names and checkbox texts.
pub fn filter(query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let q = query.to_lowercase();
    [
        "Logs",
        "Moderation buttons",
        "User Timeout Buttons",
        "Enable logging",
        "Use Twitch's timestamps",
        "Only log channels listed below",
        "Store live stream logs as separate files",
    ]
    .iter()
    .any(|t| t.to_lowercase().contains(&q))
}

impl ModerationPage {
    pub fn show(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, PageTab::Logs, "Logs");
            ui.selectable_value(
                &mut self.tab,
                PageTab::ModerationButtons,
                "Moderation buttons",
            );
            ui.selectable_value(
                &mut self.tab,
                PageTab::TimeoutButtons,
                "User Timeout Buttons",
            );
        });
        ui.separator();
        match self.tab {
            PageTab::Logs => self.logs(ui, settings),
            PageTab::ModerationButtons => self.actions(ui, settings),
            PageTab::TimeoutButtons => self.timeouts(ui, settings),
        }
    }

    fn logs(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        let enabled = settings.get(&keys::ENABLE_LOGGING);
        checkbox(
            ui,
            settings,
            "Enable logging",
            &keys::ENABLE_LOGGING,
            true,
            None,
        );

        let dir = logs_dir(settings).unwrap_or_default();
        let dir_text = dir.display().to_string();
        view::rich_label(
            ui,
            &format!(
                "Logs are saved at <a href=\"{}\">{}.</a> They are saved as plain text files per channel, containing the messages with timestamps.",
                file_url(&dir),
                shorten_string(&dir_text, 50)
            ),
            egui::Color32::from_gray(0xbb),
        );

        let mut refresh = false;
        ui.horizontal(|ui| {
            if ui.button("Select log directory ").clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
            {
                settings.set(&keys::LOG_PATH, dir.display().to_string());
                refresh = true;
            }
            ui.add_space(16.0);
            let custom = !settings.get(&keys::LOG_PATH).is_empty();
            if ui.add_enabled(custom, egui::Button::new("Reset")).clicked() {
                settings.set(&keys::LOG_PATH, String::new());
                refresh = true;
            }
        });
        let dir = logs_dir(settings).unwrap_or_default();
        let key = dir.display().to_string();
        if refresh || self.size_label.as_ref().is_none_or(|(k, _)| *k != key) {
            let text = format!(
                "Your logs currently take up {} of space",
                format_size(dir_size(&dir))
            );
            self.size_label = Some((key, text));
        }
        if let Some((_, text)) = &self.size_label {
            ui.label(text);
        }

        ui.horizontal(|ui| {
            ui.label("Log file timestamp format: ");
            let current = settings.get(&keys::LOG_TIMESTAMP_FORMAT);
            egui::ComboBox::from_id_salt("log-timestamp-format")
                .selected_text(current.as_str())
                .show_ui(ui, |ui| {
                    for f in LOG_TIMESTAMP_FORMATS {
                        if ui.selectable_label(current == f, f).clicked() {
                            settings.set(&keys::LOG_TIMESTAMP_FORMAT, f.to_owned());
                        }
                    }
                })
                .response
                .on_hover_text("a = am/pm, zzz = milliseconds");
        });
        checkbox(
            ui,
            settings,
            "Use Twitch's timestamps",
            &keys::TRY_USE_TWITCH_TIMESTAMPS,
            enabled,
            Some(
                "Try to use Twitch's timestamp (the time when the message was received by Twitch's chat server), rather than your computer's local timestamp.\nNote that using this setting can result in out-of-order timestamps in the log files, and that if Twitch's timestamp was unavailable for a message, it will fall back to your computer's local timestamp.",
            ),
        );
        checkbox(
            ui,
            settings,
            "Only log channels listed below",
            &keys::ONLY_LOG_LISTED_CHANNELS,
            enabled,
            None,
        );
        checkbox(
            ui,
            settings,
            "Store live stream logs as separate files",
            &keys::SEPARATELY_STORE_STREAM_LOGS,
            enabled,
            None,
        );

        let mut rows: Vec<ChannelLog> = settings.get_serde(keys::LOGGED_CHANNELS);
        let response = self.logs_table.show(
            ui,
            &mut rows,
            TableOptions {
                id: "logged-channels",
                columns: &[Column::new("Twitch channels", ColumnKind::Text, true)],
                movable: true,
                show_header: true,
                search: ("", &[]),
                extra_buttons: None,
            },
        );
        if response.add_pressed {
            rows.push(ChannelLog {
                channel_name: "channel".to_owned(),
            });
        }
        if response.changed || response.add_pressed {
            settings.set_serde(keys::LOGGED_CHANNELS, &rows);
        }
    }

    fn actions(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        view::rich_label(
            ui,
            "Moderation mode is enabled by clicking the sword button in a channel that you moderate.",
            egui::Color32::from_gray(0xbb),
        );
        ui.add_space(6.0);
        view::rich_label(
            ui,
            "Moderation buttons can be bound to chat commands such as \"/ban {user.name}\", \"/timeout {user.name} 1000\", \"/w someusername !report {user.name} was bad in channel {channel.name}\" or any other custom text commands.",
            egui::Color32::from_gray(0xbb),
        );
        view::rich_label(
            ui,
            "For deleting messages use /delete {msg.id}.",
            egui::Color32::from_gray(0xbb),
        );
        ui.add_space(6.0);
        view::rich_label(
            ui,
            "More information can be found <a href=\"https://wiki.chatterino.com/Moderation/#moderation-mode\">here</a>.",
            egui::Color32::from_gray(0xbb),
        );
        ui.add_space(6.0);

        let mut rows: Vec<ModerationAction> = settings.get_serde(keys::MODERATION_ACTIONS);
        let before = rows.clone();
        let response = self.actions_table.show(
            ui,
            &mut rows,
            TableOptions {
                id: "moderation-actions",
                columns: &[
                    Column::new("Action", ColumnKind::Text, true),
                    Column::new("Icon", ColumnKind::ReadOnly, false),
                ],
                movable: true,
                show_header: true,
                search: ("", &[]),
                extra_buttons: None,
            },
        );
        // Clicking the icon cell picks an image; cancelling clears it.
        if let Some((row, 1)) = response.clicked
            && row < rows.len()
        {
            rows[row].icon = rfd::FileDialog::new()
                .set_title("Open Image")
                .add_filter("Image Files", &["png", "jpg", "jpeg"])
                .pick_file()
                .map(|p| file_url(&p))
                .unwrap_or_default();
        }
        if response.add_pressed {
            rows.push(ModerationAction {
                pattern: "/timeout {user.name} 300".to_owned(),
                icon: String::new(),
            });
        }
        if rows != before {
            settings.set_serde(keys::MODERATION_ACTIONS, &rows);
        }
    }

    fn timeouts(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        ui.vertical_centered(|ui| {
            ui.label(
                "Customize the timeout buttons in the user popup (accessible through clicking a username).\nUse seconds (s), minutes (m), hours (h), days (d) or weeks (w).",
            );
            ui.label("(maximum timeout duration = 2 w)");
        });
        ui.add_space(15.0);

        let mut buttons = settings.get(&keys::TIMEOUT_BUTTONS);
        if self.durations.len() != buttons.len() {
            self.durations = buttons.iter().map(|b| b.amount.to_string()).collect();
        }
        let mut changed = false;
        for (i, button) in buttons.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add_space(40.0);
                ui.label(format!("Button {}: ", i + 1));
                let text = &mut self.durations[i];
                let r = ui.add(
                    egui::TextEdit::singleline(text)
                        .desired_width(30.0)
                        .align(egui::Align2::RIGHT_CENTER),
                );
                if r.changed() {
                    // `QIntValidator(1, 99)`: digits only, up to two.
                    text.retain(|c| c.is_ascii_digit());
                    text.truncate(2);
                }
                let mut unit = button.unit.clone();
                egui::ComboBox::from_id_salt(("timeout-unit", i))
                    .width(40.0)
                    .selected_text(unit.as_str())
                    .show_ui(ui, |ui| {
                        for u in UNITS {
                            ui.selectable_value(&mut unit, u.to_owned(), u);
                        }
                    });
                if r.changed() || unit != button.unit {
                    let duration: i32 = text.parse().unwrap_or(0);
                    if let Some(clamped) = clamp_duration(&unit, duration) {
                        // "safety mechanism for setting days and weeks"
                        *text = clamped.to_string();
                        button.unit = unit;
                        button.amount = clamped;
                    } else {
                        *button = TimeoutButton {
                            unit,
                            amount: duration,
                        };
                    }
                    changed = true;
                }
            });
        }
        if changed {
            settings.set(&keys::TIMEOUT_BUTTONS, buttons);
        }
    }
}

/// The C++ resets the box to 14 days or 2 weeks when more is typed.
fn clamp_duration(unit: &str, duration: i32) -> Option<i32> {
    match unit {
        "d" if duration > 14 => Some(14),
        "w" if duration > 2 => Some(2),
        _ => None,
    }
}

fn checkbox(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    label: &str,
    setting: &'static chatterino_settings::Setting<bool>,
    enabled: bool,
    tooltip: Option<&str>,
) {
    let mut value = settings.get(setting);
    let r = ui.add_enabled(enabled, egui::Checkbox::new(&mut value, label));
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
    use serde_json::json;

    #[test]
    fn sizes_and_clamps() {
        assert_eq!(format_size(0), "0.00 Bytes");
        assert_eq!(format_size(1536), "1.50 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.00 MB");
        assert_eq!(clamp_duration("d", 20), Some(14));
        assert_eq!(clamp_duration("w", 3), Some(2));
        assert_eq!(clamp_duration("m", 99), None);
        assert!(filter("store live"));
        assert!(!filter("zzz"));
    }

    #[test]
    fn lists_use_cpp_format() {
        let mut s = Settings::in_memory();
        s.set_raw(
            keys::MODERATION_ACTIONS,
            json!([{"pattern": "/ban {user.name}", "icon": "file:///C:/icons/ban.png"}]),
        );
        let actions: Vec<ModerationAction> = s.get_serde(keys::MODERATION_ACTIONS);
        assert_eq!(actions[0].text(1), "ban.png");
        s.set_raw(keys::LOGGED_CHANNELS, json!([{"channelName": "forsen"}]));
        let logs: Vec<ChannelLog> = s.get_serde(keys::LOGGED_CHANNELS);
        assert_eq!(logs[0].channel_name, "forsen");
        assert_eq!(file_url(Path::new("/home/a.png")), "file:///home/a.png");
    }
}
