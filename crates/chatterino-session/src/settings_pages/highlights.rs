//! The Highlights page's model.
//!
//! Ported from `widgets/settingspages/HighlightingPage.cpp` and
//! `controllers/highlights/HighlightBlacklistModel.cpp`.

use chatterino_core::highlights::{BlacklistUser, HighlightSettings};
use chatterino_settings::Settings;

use super::table::{Column, ColumnKind, Row};

pub const BLACKLIST_COLUMNS: [Column; 2] = [
    Column::new("Username", ColumnKind::Text, true),
    Column::new("Enable\nregex", ColumnKind::Check, false),
];

impl Row for BlacklistUser {
    fn text(&self, column: usize) -> String {
        if column == 0 {
            self.pattern.clone()
        } else {
            String::new()
        }
    }

    fn set_text(&mut self, column: usize, value: String) {
        if column == 0 {
            self.pattern = value;
        }
    }

    fn check(&self, column: usize) -> bool {
        column == 1 && self.regex
    }

    fn set_check(&mut self, column: usize, value: bool) {
        if column == 1 {
            self.regex = value;
        }
    }
}

pub fn load(settings: &Settings) -> HighlightSettings {
    HighlightSettings::from_values(
        settings.get_raw(HighlightSettings::HIGHLIGHTS_PATH),
        settings.get_raw(HighlightSettings::BLACKLIST_PATH),
    )
}

pub fn store_highlights(settings: &mut Settings, s: &HighlightSettings) {
    settings.set_raw(HighlightSettings::HIGHLIGHTS_PATH, s.highlights_value());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_load_and_store() {
        let mut settings = Settings::in_memory();
        let mut all = load(&settings);
        assert_eq!(all.highlights.len(), 12);
        all.highlights[0].enabled = Some(false);
        store_highlights(&mut settings, &all);
        assert_eq!(load(&settings).highlights[0].enabled, Some(false));
    }
}
