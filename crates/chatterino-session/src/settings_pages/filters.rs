//! The Filters page's model.
//!
//! Ported from `widgets/settingspages/FiltersPage.cpp` and
//! `controllers/filters/FilterModel.cpp`.

use chatterino_core::filters::{
    FILTERS_PATH, Filter, FilterRecord, IDENTIFIERS, Type, records_from_json, records_to_json,
};
use chatterino_settings::Settings;

use super::table::{Column, ColumnKind, Row};

pub const FILTERS_DOCUMENTATION: &str = "https://wiki.chatterino.com/Filters";
pub const VARIABLE_HELP: &str = "https://wiki.chatterino.com/Filters/#variables";

/// The operators the creator offers, and their filter text.
pub const BINARY_OPS: [(&str, &str); 17] = [
    ("and", "&&"),
    ("or", "||"),
    ("+", "+"),
    ("-", "-"),
    ("*", "*"),
    ("/", "/"),
    ("%", "%"),
    ("equals", "=="),
    ("not equals", "!="),
    ("<", "<"),
    (">", ">"),
    ("<=", "<="),
    (">=", ">="),
    ("contains", "contains"),
    ("starts with", "startswith"),
    ("ends with", "endswith"),
    ("(nothing)", ""),
];

pub const VALUE_TYPES: [&str; 3] = ["Constant Text", "Constant Number", "Variable"];

/// One side of the creator's expression (`ValueSpecifier`).
#[derive(Clone)]
pub struct ValueSpecifier {
    pub kind: usize,
    pub value: String,
    pub variable: usize,
}

impl ValueSpecifier {
    /// `expressionText`.
    pub fn expression_text(&self) -> String {
        match self.kind {
            0 => format!("\"{}\"", self.value.replace('"', "\\\"")),
            1 => self.value.clone(),
            _ => IDENTIFIERS[self.variable].0.to_owned(),
        }
    }
}

/// `ChannelFilterEditorDialog`.
pub struct EditorDialog {
    pub title: String,
    pub left: ValueSpecifier,
    pub op: usize,
    pub right: ValueSpecifier,
}

impl Default for EditorDialog {
    fn default() -> Self {
        let content = IDENTIFIERS
            .iter()
            .position(|(n, _, _)| *n == "message.content")
            .unwrap_or(0);
        Self {
            title: "My filter".to_owned(),
            left: ValueSpecifier {
                kind: 2,
                value: String::new(),
                variable: content,
            },
            op: BINARY_OPS
                .iter()
                .position(|(n, _)| *n == "contains")
                .unwrap_or(0),
            right: ValueSpecifier {
                kind: 0,
                value: "hello".to_owned(),
                variable: 0,
            },
        }
    }
}

impl EditorDialog {
    /// `BinaryOperationSpecifier::expressionText`.
    pub fn filter_text(&self) -> String {
        let op = BINARY_OPS[self.op].1;
        if op.is_empty() {
            return self.left.expression_text();
        }
        format!(
            "({} {} {})",
            self.left.expression_text(),
            op,
            self.right.expression_text()
        )
    }
}

/// The text above the table.
pub const NOTE: &str =
    "Selectively display messages in Splits using channel filters. Set filters under a Split menu.";

/// The row "Quick Add" appends.
pub fn quick_add_record() -> FilterRecord {
    FilterRecord::new("My filter", "message.content contains \"hello\"")
}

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

    #[test]
    fn creator_builds_filter_text() {
        let mut d = EditorDialog::default();
        assert_eq!(d.filter_text(), r#"(message.content contains "hello")"#);
        d.right.value = "say \"hi\"".into();
        assert_eq!(
            d.filter_text(),
            r#"(message.content contains "say \"hi\"")"#
        );
        d.op = BINARY_OPS.len() - 1;
        assert_eq!(d.filter_text(), "message.content");
        assert!(!FilterRecord::new(&d.title, &d.filter_text()).valid());
    }
}
