//! The Filters page's model.
//!
//! Ported from `widgets/settingspages/FiltersPage.cpp` and
//! `controllers/filters/FilterModel.cpp`.

use chatterino_core::filters::{
    FILTERS_PATH, Filter, FilterRecord, Type, records_from_json, records_to_json,
};
use chatterino_settings::Settings;

use super::table::{Column, ColumnKind, Row};

pub const COLUMNS: [Column; 3] = [
    Column::new("Name", ColumnKind::Text, false),
    Column::new("Filter", ColumnKind::Text, true),
    Column::new("Valid", ColumnKind::ReadOnly, false),
];

/// `FiltersPage::filterElements` searches name and filter.
pub const SEARCHED: [usize; 2] = [0, 1];

impl Row for FilterRecord {
    fn text(&self, column: usize) -> String {
        match column {
            0 => self.name.clone(),
            1 => self.filter_text.clone(),
            2 if self.valid() => "Valid".to_owned(),
            2 => "Show errors".to_owned(),
            _ => String::new(),
        }
    }

    fn set_text(&mut self, column: usize, value: String) {
        // getItemFromRow rebuilds the record, keeping its ID.
        *self = match column {
            0 => FilterRecord::with_id(&value, &self.filter_text, &self.id),
            1 => FilterRecord::with_id(&self.name, &value, &self.id),
            _ => return,
        };
    }
}

pub fn load(settings: &Settings) -> Vec<FilterRecord> {
    records_from_json(settings.get_raw(FILTERS_PATH))
}

pub fn store(settings: &mut Settings, records: &[FilterRecord]) {
    settings.set_raw(FILTERS_PATH, records_to_json(records));
}

pub fn filter(settings: &Settings, query: &str) -> bool {
    super::table::filter_search_results(&load(settings), query, &SEARCHED)
}

/// `FiltersPage::tableCellClicked` on the Valid column: title, text and
/// details of the message box.
pub fn validity_message(filter_text: &str) -> (&'static str, String, String) {
    match Filter::parse(filter_text) {
        Ok(f) if f.return_type() == Type::Bool => (
            "Valid filter",
            "Filter is valid".to_owned(),
            format!("Parsed as:\n{}", f.filter_string()),
        ),
        Ok(f) => (
            "Invalid filter",
            "Unexpected filter return type".to_owned(),
            format!("Expected {} but got {}", Type::Bool, f.return_type()),
        ),
        Err(e) => ("Invalid filter", "Parsing errors occurred:".to_owned(), e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validity_messages() {
        assert_eq!(validity_message("author.subbed").1, "Filter is valid");
        let (_, text, details) = validity_message("message.length");
        assert_eq!(text, "Unexpected filter return type");
        assert_eq!(details, "Expected Bool but got Int");
        assert_eq!(validity_message("(").1, "Parsing errors occurred:");
    }

    #[test]
    fn editing_keeps_the_id() {
        let mut r = FilterRecord::new("a", "author.subbed");
        let id = r.id.clone();
        r.set_text(1, "flags.highlighted".into());
        assert_eq!(r.id, id);
        assert_eq!(r.text(2), "Valid");
        r.set_text(1, "nope".into());
        assert_eq!(r.text(2), "Show errors");
    }
}
