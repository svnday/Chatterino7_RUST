//! The Nicknames page.
//!
//! Ported from `widgets/settingspages/NicknamesPage.cpp` and
//! `controllers/nicknames/NicknamesModel.cpp`.

use chatterino_settings::Settings;
use chatterino_settings::nicknames::{self, Nickname};
use eframe::egui;

use super::table::{EditableTable, TableOptions};
pub use chatterino_session::settings_pages::nicknames::*;

pub fn show(ui: &mut egui::Ui, table: &mut EditableTable, settings: &mut Settings, query: &str) {
    ui.label(NOTE);
    ui.add_space(6.0);
    let mut rows = nicknames::load(settings);
    let response = table.show(
        ui,
        &mut rows,
        TableOptions {
            id: "nicknames",
            columns: &COLUMNS,
            movable: true,
            show_header: true,
            search: (query, &SEARCHED),
            extra_buttons: None,
        },
    );
    if response.add_pressed {
        rows.push(Nickname::placeholder());
    }
    if response.changed || response.add_pressed {
        nicknames::store(settings, &rows);
    }
}
