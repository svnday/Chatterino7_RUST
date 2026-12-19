//! The Commands page's model: custom commands (`commands.json`).
//!
//! Ported from `widgets/settingspages/CommandPage.cpp` and
//! `controllers/commands/CommandModel.cpp`.

use std::collections::HashMap;
use std::path::PathBuf;

use chatterino_core::commands::Command;

use super::table::{Column, ColumnKind, Row};

pub const COLUMNS: [Column; 3] = [
    Column::new("Trigger", ColumnKind::Text, false),
    Column::new("Command", ColumnKind::Text, true),
    Column::new("Show In\nMessage Menu", ColumnKind::Check, false),
];
/// `filterElements` searches the trigger and the command.
pub const SEARCHED: [usize; 2] = [0, 1];

pub const HELP_URL: &str = "https://chatterino.com/help/commands";

/// A row of the table: a command and whether its trigger is taken twice.
pub struct CommandRow {
    pub command: Command,
    pub duplicate: bool,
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
    fn color(&self, column: usize) -> Option<u32> {
        (column == 0 && self.duplicate).then_some(0xffff00)
    }
}

/// `checkCommandDuplicates`: which rows share a trigger with another.
pub fn duplicates(commands: &[Command]) -> Vec<bool> {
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
pub fn c1_settings_path() -> Option<PathBuf> {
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

/// The table's rows for `commands`.
pub fn rows(commands: &[Command]) -> Vec<CommandRow> {
    duplicates(commands)
        .into_iter()
        .zip(commands)
        .map(|(duplicate, command)| CommandRow {
            command: command.clone(),
            duplicate,
        })
        .collect()
}

/// The row `addButtonPressed` appends.
pub fn new_command() -> Command {
    Command::new("/command", "I made a new command HeyGuys")
}

/// The help line under the table.
pub const HELP_TEXT: &str = "{1} => first word     {1+} => first word and after     {{ => {     ";

/// Shown when two commands share a trigger.
pub const DUPLICATES_WARNING: &str =
    "Multiple commands with the same trigger found. Only one of the commands will work.";

/// The importer's error text.
pub fn import_error(err: &std::io::Error) -> String {
    format!("Failed to read settings: {err}")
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
}
