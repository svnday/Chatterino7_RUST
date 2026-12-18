//! The Commands page: custom commands (`commands.json`).
//!
//! Ported from `widgets/settingspages/CommandPage.cpp` and
//! `controllers/commands/CommandModel.cpp`. The page edits a copy of the
//! app's custom commands; the app takes the changes with
//! [`CommandsPage::take_changed`] and writes `commands.json` when the
//! dialog closes with Ok (`CommandController::save`).

use std::collections::HashMap;
use std::path::PathBuf;

use chatterino_core::commands::Command;
use eframe::egui;

use super::table::{Column, ColumnKind, EditableTable, Row, TableOptions, filter_search_results};

const COLUMNS: [Column; 3] = [
    Column::new("Trigger", ColumnKind::Text, false),
    Column::new("Command", ColumnKind::Text, true),
    Column::new("Show In\nMessage Menu", ColumnKind::Check, false),
];
/// `filterElements` searches the trigger and the command.
const SEARCHED: [usize; 2] = [0, 1];

const HELP_URL: &str = "https://chatterino.com/help/commands";

struct CommandRow {
    command: Command,
    duplicate: bool,
}

impl Row for CommandRow {
    fn text(&self, column: usize) -> String {
        match column {
            0 => self.command.name.clone(),
            _ => self.command.func.clone(),
        }
    }
    /// `CommandModel::getItemFromRow` builds a `Command`, which trims.
    fn set_text(&mut self, column: usize, value: String) {
        match column {
            0 => self.command.name = value.trim().to_owned(),
            _ => self.command.func = value.trim().to_owned(),
        }
    }
    fn check(&self, _column: usize) -> bool {
        self.command.show_in_msg_context_menu
    }
    fn set_check(&mut self, _column: usize, value: bool) {
        self.command.show_in_msg_context_menu = value;
    }
    /// `checkCommandDuplicates`: duplicate triggers in yellow.
    fn color(&self, column: usize) -> Option<egui::Color32> {
        (column == 0 && self.duplicate).then_some(egui::Color32::YELLOW)
    }
}

/// `checkCommandDuplicates`: which rows share a trigger with another.
fn duplicates(commands: &[Command]) -> Vec<bool> {
    let mut count: HashMap<&str, usize> = HashMap::new();
    for c in commands {
        *count.entry(c.name.as_str()).or_default() += 1;
    }
    commands
        .iter()
        .map(|c| count[c.name.as_str()] > 1)
        .collect()
}

/// `c1settingsPath`: Chatterino 1's commands file.
fn c1_settings_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("appdata")?;
    Some(
        PathBuf::from(appdata)
            .join("Chatterino")
            .join("Custom")
            .join("Commands.txt"),
    )
}

/// The Chatterino 1 importer: one `trigger command` per line.
pub fn parse_c1_commands(text: &str) -> Vec<Command> {
    text.split(['\r', '\n'])
        .filter(|l| !l.is_empty())
        .filter_map(|line| {
            line.find(' ')
                .map(|i| Command::new(&line[..i], &line[i + 1..]))
        })
        .collect()
}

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
        duplicates(&self.commands)
            .into_iter()
            .zip(&self.commands)
            .map(|(duplicate, command)| CommandRow {
                command: command.clone(),
                duplicate,
            })
            .collect()
    }

    pub fn show(&mut self, ui: &mut egui::Ui, query: &str) {
        let has_duplicates = duplicates(&self.commands).contains(&true);
        egui::Panel::bottom("commands-help")
            .show_separator_line(false)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 4)))
            .show(ui, |ui| {
                let grey = egui::Color32::from_gray(0xbb);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(
                            "{1} => first word     {1+} => first word and after     {{ => {     ",
                        )
                        .color(grey),
                    );
                    ui.hyperlink_to("more info", HELP_URL);
                });
                if has_duplicates {
                    ui.label(
                        egui::RichText::new(
                            "Multiple commands with the same trigger found. Only one of the \
                             commands will work.",
                        )
                        .color(egui::Color32::YELLOW),
                    );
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
            self.commands
                .push(Command::new("/command", "I made a new command HeyGuys"));
            self.changed = true;
        }
        if import && let Some(path) = &self.c1_path {
            match std::fs::read_to_string(path) {
                Ok(text) => {
                    self.commands.extend(parse_c1_commands(&text));
                    self.changed = true;
                }
                Err(err) => self.message = Some(format!("Failed to read settings: {err}")),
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
    fn duplicates_are_flagged() {
        let commands = vec![
            Command::new("/a", "x"),
            Command::new("/b", "y"),
            Command::new("/a", "z"),
        ];
        assert_eq!(duplicates(&commands), [true, false, true]);
    }

    #[test]
    fn imports_chatterino_1_commands() {
        let parsed = parse_c1_commands("/hi  hello there \r\n\r\nnospace\n/bye bye");
        assert_eq!(
            parsed,
            [
                Command::new("/hi", "hello there"),
                Command::new("/bye", "bye")
            ]
        );
    }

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
