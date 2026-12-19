//! The Moderation page: Logs, Moderation buttons, User Timeout Buttons.
//!
//! Ported from `widgets/settingspages/ModerationPage.cpp`, with the list
//! formats of `controllers/logging/ChannelLog.hpp` (`/logging/channels`)
//! and `controllers/moderationactions/ModerationAction.hpp`
//! (`/moderation/actions`).

use chatterino_settings::{Settings, TimeoutButton, keys};
use eframe::egui;

use super::table::{EditableTable, TableOptions};
use super::view;
pub use chatterino_session::settings_pages::moderation::*;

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
        view::rich_label(ui, &logs_location(&dir), egui::Color32::from_gray(0xbb));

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
            let text = logs_size(&dir);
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
            Some(TWITCH_TIMESTAMPS_TIP),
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

        let mut rows = load_logs(settings);
        let response = self.logs_table.show(
            ui,
            &mut rows,
            TableOptions {
                id: "logged-channels",
                columns: &LOGS_COLUMNS,
                movable: true,
                show_header: true,
                search: ("", &[]),
                extra_buttons: None,
            },
        );
        if response.add_pressed {
            rows.push(new_channel_log());
        }
        if response.changed || response.add_pressed {
            store_logs(settings, &rows);
        }
    }

    fn actions(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        for (i, note) in ACTIONS_NOTES.iter().enumerate() {
            view::rich_label(ui, note, egui::Color32::from_gray(0xbb));
            if i != 1 {
                ui.add_space(6.0);
            }
        }

        let mut rows = load_actions(settings);
        let before = rows.clone();
        let response = self.actions_table.show(
            ui,
            &mut rows,
            TableOptions {
                id: "moderation-actions",
                columns: &ACTIONS_COLUMNS,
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
            rows.push(new_action());
        }
        if rows != before {
            store_actions(settings, &rows);
        }
    }

    fn timeouts(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        ui.vertical_centered(|ui| {
            ui.label(TIMEOUTS_NOTE);
            ui.label(TIMEOUTS_MAX);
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
