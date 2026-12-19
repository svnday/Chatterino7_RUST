//! The model of an editable settings table, without a UI: columns, the
//! [`Row`] trait the pages implement, the search filter and row moves.
//!
//! Ported from `widgets/helper/EditableModelView.cpp` (and the table model
//! conventions of `common/SignalVectorModel.hpp`). Each renderer draws
//! its own table from this model.

/// What a column shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColumnKind {
    /// Editable text (`setStringItem`).
    Text,
    /// A checkbox (`setBoolItem`).
    Check,
    /// Text that can't be edited (`setStringItem(.., false)`).
    ReadOnly,
}

/// One column: its title, kind and whether it takes the spare width
/// (`QHeaderView::Stretch`).
#[derive(Clone, Copy, Debug)]
pub struct Column {
    pub title: &'static str,
    pub kind: ColumnKind,
    pub stretch: bool,
    /// The narrowest the column gets (`QHeaderView::ResizeToContents`
    /// columns ask for their content's width).
    pub min_width: f32,
}

impl Column {
    pub const fn new(title: &'static str, kind: ColumnKind, stretch: bool) -> Self {
        Self {
            title,
            kind,
            stretch,
            min_width: 60.0,
        }
    }

    pub const fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }
}

/// A row of the table, read and written by column index.
pub trait Row {
    fn text(&self, column: usize) -> String;
    fn set_text(&mut self, _column: usize, _value: String) {}
    fn check(&self, _column: usize) -> bool {
        false
    }
    fn set_check(&mut self, _column: usize, _value: bool) {}
    /// A category row shown in a large font (`AccountModel::beforeInsert`).
    fn is_heading(&self) -> bool {
        false
    }
    /// Hidden by a page's own filter (`EditableModelView::hideRow`), such
    /// as the Hotkeys page's key sequence search.
    fn hidden(&self) -> bool {
        false
    }
    /// Shown struck out (`QFont::setStrikeOut`).
    fn strikethrough(&self) -> bool {
        false
    }
    /// A text color for a cell (`Qt::ForegroundRole`), as `0xRRGGBB`.
    fn color(&self, _column: usize) -> Option<u32> {
        None
    }
}

/// `filterSearchResults`: whether any row contains `query` (ignoring case)
/// in one of `columns`. An empty table matches only an empty query, so its
/// page still shows when nothing is searched.
pub fn filter_search_results<R: Row>(rows: &[R], query: &str, columns: &[usize]) -> bool {
    if rows.is_empty() && query.is_empty() {
        return true;
    }
    rows.iter().any(|r| row_matches(r, query, columns))
}

/// Whether `row` contains `query` (ignoring case) in one of `columns`.
pub fn row_matches<R: Row + ?Sized>(row: &R, query: &str, columns: &[usize]) -> bool {
    let query = query.to_lowercase();
    columns
        .iter()
        .any(|c| row.text(*c).to_lowercase().contains(&query))
}

/// The rows a table shows: not hidden by the page, and matching the search.
pub fn visible_rows<R: Row>(rows: &[R], query: &str, columns: &[usize]) -> Vec<usize> {
    (0..rows.len())
        .filter(|i| !rows[*i].hidden())
        .filter(|i| query.is_empty() || row_matches(&rows[*i], query, columns))
        .collect()
}

/// `moveRow`: moves the `selected` row one step (`dir` -1 or 1) and
/// returns its new index, or `None` when it can't move.
pub fn move_row<R>(rows: &mut [R], selected: Option<usize>, dir: isize) -> Option<usize> {
    let row = selected?;
    let target = row.checked_add_signed(dir).filter(|t| *t < rows.len())?;
    if row >= rows.len() {
        return None;
    }
    rows.swap(row, target);
    Some(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct R(&'static str, &'static str);
    impl Row for R {
        fn text(&self, column: usize) -> String {
            [self.0, self.1][column].to_owned()
        }
    }

    #[test]
    fn filter_matches_cpp() {
        let empty: Vec<R> = Vec::new();
        assert!(filter_search_results(&empty, "", &[0]));
        assert!(!filter_search_results(&empty, "x", &[0]));
        let rows = vec![R("Forsen", "nick"), R("pajlada", "Pajbot")];
        assert!(filter_search_results(&rows, "FORS", &[0]));
        assert!(!filter_search_results(&rows, "nick", &[0]));
        assert!(filter_search_results(&rows, "nick", &[0, 1]));
        assert_eq!(visible_rows(&rows, "PAJ", &[0]), [1]);
        assert_eq!(visible_rows(&rows, "", &[0]), [0, 1]);
    }

    #[test]
    fn move_row_stays_in_bounds() {
        let mut rows = vec![1, 2, 3];
        assert_eq!(move_row(&mut rows, None, 1), None);
        assert_eq!(move_row(&mut rows, Some(0), -1), None);
        assert_eq!(move_row(&mut rows, Some(0), 1), Some(1));
        assert_eq!(rows, [2, 1, 3]);
        assert_eq!(move_row(&mut rows, Some(2), 1), None);
    }
}
