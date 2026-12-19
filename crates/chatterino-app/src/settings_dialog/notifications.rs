//! The Live Notifications page.
//!
//! Ported from `widgets/settingspages/NotificationPage.cpp`, with the
//! channel list of `controllers/notifications/NotificationController.cpp`
//! (`/notifications/twitch`) and the toast actions of
//! `singletons/Toasts.cpp` (`findStringFromReaction`).

use chatterino_settings::enums::ToastReaction;
use chatterino_settings::{Settings, keys};
use eframe::egui;

use super::table::{EditableTable, TableOptions};
pub use chatterino_session::settings_pages::notifications::*;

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
        ui.label(CHANNELS_NOTE);
        let mut rows = load_channels(settings);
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
            rows.push(new_channel());
        }
        if response.changed || response.add_pressed {
            store_channels(settings, &rows);
        }
    }
}

fn options(ui: &mut egui::Ui, settings: &mut Settings) {
    ui.label(OPTIONS_NOTE);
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
