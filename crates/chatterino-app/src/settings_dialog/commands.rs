//! The Commands page: custom commands (`commands.json`).
//!
//! Ported from `widgets/settingspages/CommandPage.cpp` and
//! `controllers/commands/CommandModel.cpp`. The page edits a copy of the
//! app's custom commands; the app takes the changes with
//! [`CommandsPage::take_changed`] and writes `commands.json` when the
//! dialog closes with Ok (`CommandController::save`).

use std::path::PathBuf;

use chatterino_core::commands::Command;
use eframe::egui;

use super::table::{EditableTable, TableOptions, filter_search_results};
pub use chatterino_session::settings_pages::commands::*;

#[derive(Default)]
pub struct CommandsPage {
    commands: Vec<Command>,
    changed: bool,
    c1_path: Option<PathBuf>,
    table: EditableTable,
    message: Option<String>,
}

impl CommandsPage {
    /// Loads the app's custom commands when the dialog opens.
    pub fn set_commands(&mut self, commands: Vec<Command>) {
        self.commands = commands;
        self.changed = false;
        // "TODO: asyncronously check path" in C++ too.
        self.c1_path = c1_settings_path().filter(|p| p.exists());
    }

    /// The edited commands, once after each change.
    pub fn take_changed(&mut self) -> Option<Vec<Command>> {
        std::mem::take(&mut self.changed).then(|| self.commands.clone())
    }

    pub fn filter(&self, query: &str) -> bool {
        filter_search_results(&self.rows(), query, &SEARCHED)
    }

    fn rows(&self) -> Vec<CommandRow> {
        rows(&self.commands)
    }

    pub fn show(&mut self, ui: &mut egui::Ui, query: &str) {
        let has_duplicates = duplicates(&self.commands).contains(&true);
        egui::Panel::bottom("commands-help")
            .show_separator_line(false)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 4)))
            .show(ui, |ui| {
                let grey = egui::Color32::from_gray(0xbb);
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(HELP_TEXT).color(grey));
                    ui.hyperlink_to("more info", HELP_URL);
                });
                if has_duplicates {
                    ui.label(egui::RichText::new(DUPLICATES_WARNING).color(egui::Color32::YELLOW));
                }
            });

        let mut rows = self.rows();
        let mut import = false;
        let has_c1 = self.c1_path.is_some();
        let mut extra = |ui: &mut egui::Ui| {
            if has_c1 && ui.button("Import commands from Chatterino 1").clicked() {
                import = true;
            }
        };
        let response = self.table.show(
            ui,
            &mut rows,
            TableOptions {
                id: "commands",
                columns: &COLUMNS,
                movable: true,
                show_header: true,
                search: (query, &SEARCHED),
                extra_buttons: Some(&mut extra),
            },
        );
        if response.changed {
            self.commands = rows.into_iter().map(|r| r.command).collect();
            self.changed = true;
        }
        if response.add_pressed {
            self.commands.push(new_command());
            self.changed = true;
        }
        if import && let Some(path) = &self.c1_path {
            match std::fs::read_to_string(path) {
                Ok(text) => {
                    self.commands.extend(parse_c1_commands(&text));
                    self.changed = true;
                }
                Err(err) => self.message = Some(import_error(&err)),
            }
        }
        self.message_window(ui.ctx());
    }

    fn message_window(&mut self, ctx: &egui::Context) {
        let Some(text) = &self.message else {
            return;
        };
        let mut close = false;
        egui::Window::new("Chatterino 1 Importer")
            .id(egui::Id::unique("c1-importer"))
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(text);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.button("OK").clicked();
                });
            });
        if close {
            self.message = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_reports_changes_once() {
        let mut page = CommandsPage::default();
        page.set_commands(vec![Command::new("/a", "b")]);
        assert!(page.take_changed().is_none());
        assert!(page.filter("/A"));
        assert!(page.filter("b"));
        assert!(!page.filter("zzz"));
        page.commands.push(Command::new("/c", "d"));
        page.changed = true;
        assert_eq!(page.take_changed().unwrap().len(), 2);
        assert!(page.take_changed().is_none());
    }
}
