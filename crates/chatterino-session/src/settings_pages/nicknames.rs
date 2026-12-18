//! The Nicknames page's table model.
//!
//! Ported from `widgets/settingspages/NicknamesPage.cpp` and
//! `controllers/nicknames/NicknamesModel.cpp`.

use chatterino_settings::Settings;
use chatterino_settings::nicknames::{self, Nickname};

use super::table::{Column, ColumnKind, Row};

/// The text above the table.
pub const NOTE: &str = "Nicknames do not work with features such as user highlights and filters.\n\
     With those features you will still need to use the user's original name.";

pub const COLUMNS: [Column; 4] = [
    Column::new("Username", ColumnKind::Text, true),
    Column::new("Nickname", ColumnKind::Text, true),
    Column::new("Enable regex", ColumnKind::Check, false),
    Column::new("Case-sensitive", ColumnKind::Check, false),
];

/// `NicknamesPage::filterElements` searches the first two columns.
pub const SEARCHED: [usize; 2] = [0, 1];

impl Row for Nickname {
    fn text(&self, column: usize) -> String {
        match column {
            0 => self.name.clone(),
            1 => self.replace.clone(),
            _ => String::new(),
        }
    }

    fn set_text(&mut self, column: usize, value: String) {
        match column {
            // `getItemFromRow` trims the username.
            0 => self.name = value.trim().to_owned(),
            1 => self.replace = value,
            _ => {}
        }
    }

    fn check(&self, column: usize) -> bool {
        match column {
            2 => self.is_regex,
            3 => self.is_case_sensitive,
            _ => false,
        }
    }

    fn set_check(&mut self, column: usize, value: bool) {
        match column {
            2 => self.is_regex = value,
            3 => self.is_case_sensitive = value,
            _ => {}
        }
    }
}

/// Whether the page has rows matching `query`.
pub fn filter(settings: &Settings, query: &str) -> bool {
    super::table::filter_search_results(&nicknames::load(settings), query, &SEARCHED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn username_is_trimmed_and_search_uses_two_columns() {
        let mut n = Nickname::placeholder();
        n.set_text(0, "  forsen ".to_owned());
        assert_eq!(n.name, "forsen");
        let mut settings = Settings::in_memory();
        assert!(filter(&settings, ""));
        nicknames::store(&mut settings, &[n]);
        assert!(filter(&settings, "NICK"));
        assert!(!filter(&settings, "regex"));
    }
}
