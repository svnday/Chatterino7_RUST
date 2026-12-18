//! The Ignores page's model.
//!
//! Ported from `widgets/settingspages/IgnoresPage.cpp` and
//! `controllers/ignores/IgnoreModel.cpp`.

use chatterino_core::ignores::IgnorePhrase;
use chatterino_settings::{Settings, keys};

use super::table::{Column, ColumnKind, Row};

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
