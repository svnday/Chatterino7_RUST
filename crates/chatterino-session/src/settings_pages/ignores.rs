//! The Ignores page's model.
//!
//! Ported from `widgets/settingspages/IgnoresPage.cpp` and
//! `controllers/ignores/IgnoreModel.cpp`.

use chatterino_core::ignores::IgnorePhrase;
use chatterino_settings::{Settings, keys};

use super::table::{Column, ColumnKind, Row};
use super::view::{Item, Layout, Selected, Widget};

/// `EditableModelView::addRegexHelpLink`.
pub const REGEX_HELP_URL: &str = "https://chatterino.com/help/regex";

pub const COLUMNS: [Column; 5] = [
    Column::new("Pattern", ColumnKind::Text, true),
    Column::new("Regex", ColumnKind::Check, false),
    Column::new("Case-sensitive", ColumnKind::Check, false),
    Column::new("Block", ColumnKind::Check, false),
    Column::new("Replacement", ColumnKind::Text, false),
];

impl Row for IgnorePhrase {
    fn text(&self, column: usize) -> String {
        match column {
            0 => self.pattern.clone(),
            4 => self.replace_with.clone(),
            _ => String::new(),
        }
    }

    fn set_text(&mut self, column: usize, value: String) {
        match column {
            0 => self.pattern = value,
            4 => self.replace_with = value,
            _ => {}
        }
    }

    fn check(&self, column: usize) -> bool {
        match column {
            1 => self.regex,
            2 => self.case_sensitive,
            3 => self.is_block,
            _ => false,
        }
    }

    fn set_check(&mut self, column: usize, value: bool) {
        match column {
            1 => self.regex = value,
            2 => self.case_sensitive = value,
            3 => self.is_block = value,
            _ => {}
        }
    }
}

/// The phrase `addButtonPressed` appends.
pub fn new_phrase() -> IgnorePhrase {
    IgnorePhrase {
        pattern: "my pattern".to_owned(),
        regex: false,
        is_block: false,
        replace_with: IgnorePhrase::default().replace_with,
        case_sensitive: true,
    }
}

pub fn load(settings: &Settings) -> Vec<IgnorePhrase> {
    settings.get_serde(keys::IGNORED_MESSAGES)
}

/// The "Messages" tab's text above the table.
pub const MESSAGES_NOTE: &str = "Ignore messages based certain patterns.";

/// `ShowBlockedUsersMessages` in combo-box order.
pub const SHOW_BLOCKED: [&str; 3] = ["Never", "If you are Moderator", "If you are Broadcaster"];

/// The "Users" tab's text at the top.
pub const USERS_NOTE: &str = "/block <user> in chat blocks a user.\n/unblock <user> in chat unblocks a user.\n\
     You can also click on a user to open the usercard.";

pub fn store(settings: &mut Settings, rows: &[IgnorePhrase]) {
    settings.set_serde(keys::IGNORED_MESSAGES, &rows);
}

/// The "Users" tab's settings as rows; the blocked users list goes below.
pub fn users_layout() -> Vec<Item> {
    let mut l = Layout::default();
    l.description(USERS_NOTE);
    l.add(Widget::checkbox(
        "Enable Twitch blocked users",
        &keys::ENABLE_TWITCH_BLOCKED_USERS,
    ));
    l.add(Widget::dropdown(
        "Show messages from blocked users",
        &SHOW_BLOCKED,
        false,
        |s| {
            Selected::Index(usize::try_from(s.get(&keys::SHOW_BLOCKED_USERS_MESSAGES)).unwrap_or(0))
        },
        |s, args| {
            if let Some(i) = args.index.and_then(|i| i32::try_from(i).ok()) {
                s.set(&keys::SHOW_BLOCKED_USERS_MESSAGES, i);
            }
        },
    ));
    l.description("List of blocked users:");
    l.items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phrases_round_trip_through_settings() {
        let mut settings = Settings::in_memory();
        assert!(load(&settings).is_empty());
        let mut p = new_phrase();
        p.set_check(3, true);
        p.set_text(4, "xD".to_owned());
        settings.set_serde(keys::IGNORED_MESSAGES, &vec![p.clone()]);
        let loaded = load(&settings);
        assert_eq!(loaded, vec![p]);
        assert_eq!(loaded[0].text(0), "my pattern");
        assert!(loaded[0].check(2), "new phrases are case-sensitive");
    }
}
