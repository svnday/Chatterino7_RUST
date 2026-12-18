//! An editable list of rows with Add / Remove / Move up / Move down
//! buttons above it.
//!
//! Ported from `widgets/helper/EditableModelView.cpp` (and the table model
//! conventions of `common/SignalVectorModel.hpp`): one row is selected at a
//! time, a freshly added row is selected, text cells are edited with a
//! double click, check cells toggle with a click, and the page search hides
//! rows that don't contain the query (`filterSearchResults`).

use eframe::egui;
use egui_extras::{Column as TableColumn, TableBuilder};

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
    /// A text color for a cell (`Qt::ForegroundRole`).
    fn color(&self, _column: usize) -> Option<egui::Color32> {
        None
    }
}

/// What happened in the table this frame.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct TableResponse {
    /// The Add button was clicked (`addButtonPressed`); the page appends
    /// a row, which then gets selected.
    pub add_pressed: bool,
    /// A row was edited, removed or moved; the page should store the rows.
    pub changed: bool,
    /// A text cell was clicked: row and column (`QTableView::clicked`).
    pub clicked: Option<(usize, usize)>,
    /// A cell was double-clicked: row and column (`QTableView::doubleClicked`).
    pub double_clicked: Option<(usize, usize)>,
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

fn row_matches<R: Row>(row: &R, query: &str, columns: &[usize]) -> bool {
    let query = query.to_lowercase();
    columns
        .iter()
        .any(|c| row.text(*c).to_lowercase().contains(&query))
}

/// The table's own state: the selected row and the cell being edited.
#[derive(Default)]
pub struct EditableTable {
    selected: Option<usize>,
    editing: Option<Editing>,
    /// Row count last frame, to select rows the page appended.
    last_len: Option<usize>,
}

struct Editing {
    row: usize,
    column: usize,
    text: String,
    focus: bool,
}

pub struct TableOptions<'a> {
    pub id: &'static str,
    pub columns: &'a [Column],
    /// Adds Move up / Move down.
    pub movable: bool,
    pub show_header: bool,
    /// Rows hidden by the search: `(query, columns searched)`.
    pub search: (&'a str, &'a [usize]),
    /// Extra widgets after the buttons (`addCustomButton`).
    pub extra_buttons: Option<&'a mut dyn FnMut(&mut egui::Ui)>,
}

impl EditableTable {
    pub fn show<R: Row>(
        &mut self,
        ui: &mut egui::Ui,
        rows: &mut Vec<R>,
        options: TableOptions<'_>,
    ) -> TableResponse {
        let mut response = TableResponse::default();

        // `rowsInserted` selects the freshly added row.
        if let Some(last) = self.last_len
            && rows.len() > last
        {
            self.selected = Some(rows.len() - 1);
        }
        if self.selected.is_some_and(|s| s >= rows.len()) {
            self.selected = None;
        }

        let TableOptions {
            id,
            columns,
            movable,
            show_header,
            search: (query, search_columns),
            extra_buttons,
        } = options;

        ui.horizontal(|ui| {
            if ui.button("Add").clicked() {
                response.add_pressed = true;
            }
            if ui.button("Remove").clicked()
                && let Some(row) = self.selected
            {
                rows.remove(row);
                self.editing = None;
                self.selected = None;
                response.changed = true;
            }
            if movable {
                if ui.button("Move up").clicked() && self.move_row(rows, -1) {
                    response.changed = true;
                }
                if ui.button("Move down").clicked() && self.move_row(rows, 1) {
                    response.changed = true;
                }
            }
            if let Some(extra) = extra_buttons {
                extra(ui);
            }
        });
        ui.add_space(4.0);

        let visible: Vec<usize> = (0..rows.len())
            .filter(|i| !rows[*i].hidden())
            .filter(|i| query.is_empty() || row_matches(&rows[*i], query, search_columns))
            .collect();

        let row_height = ui.spacing().interact_size.y + 4.0;
        let mut table = TableBuilder::new(ui)
            .id_salt(id)
            .striped(true)
            .sense(egui::Sense::click())
            .auto_shrink([false, false])
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
        for column in columns {
            table = table.column(match (column.stretch, column.kind) {
                (true, _) => TableColumn::remainder()
                    .at_least(column.min_width)
                    .clip(true),
                (false, ColumnKind::Check) => TableColumn::auto().at_least(40.0),
                (false, _) => TableColumn::auto().at_least(column.min_width).clip(true),
            });
        }

        let mut clicked_row = None;
        let mut finish_edit = None;
        let body = |mut body: egui_extras::TableBody<'_>| {
            for &index in &visible {
                let height = if rows[index].is_heading() {
                    row_height + 10.0
                } else {
                    row_height
                };
                body.row(height, |mut row| {
                    row.set_selected(self.selected == Some(index));
                    for (c, column) in columns.iter().enumerate() {
                        row.col(|ui| match column.kind {
                            ColumnKind::Check => {
                                let mut value = rows[index].check(c);
                                if ui.checkbox(&mut value, "").changed() {
                                    rows[index].set_check(c, value);
                                    response.changed = true;
                                    clicked_row = Some(index);
                                }
                            }
                            ColumnKind::Text | ColumnKind::ReadOnly => {
                                let editing = self
                                    .editing
                                    .as_mut()
                                    .filter(|e| e.row == index && e.column == c);
                                if let Some(edit) = editing {
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut edit.text)
                                            .desired_width(f32::INFINITY),
                                    );
                                    if edit.focus {
                                        r.request_focus();
                                        edit.focus = false;
                                    } else if r.lost_focus() {
                                        let cancelled =
                                            ui.input(|i| i.key_pressed(egui::Key::Escape));
                                        finish_edit = Some(!cancelled);
                                    }
                                } else {
                                    let mut text = egui::RichText::new(rows[index].text(c));
                                    if rows[index].is_heading() {
                                        text = text.size(20.0);
                                    }
                                    if rows[index].strikethrough() {
                                        text = text.strikethrough();
                                    }
                                    if let Some(color) = rows[index].color(c) {
                                        text = text.color(color);
                                    }
                                    let label = ui.add(
                                        egui::Label::new(text)
                                            .truncate()
                                            .sense(egui::Sense::click()),
                                    );
                                    if label.clicked() {
                                        clicked_row = Some(index);
                                        response.clicked = Some((index, c));
                                    }
                                    if label.double_clicked() {
                                        response.double_clicked = Some((index, c));
                                    }
                                    if label.double_clicked() && column.kind == ColumnKind::Text {
                                        self.editing = Some(Editing {
                                            row: index,
                                            column: c,
                                            text: rows[index].text(c),
                                            focus: true,
                                        });
                                    }
                                }
                            }
                        });
                    }
                    if row.response().clicked() {
                        clicked_row = Some(index);
                    }
                    if row.response().double_clicked() && response.double_clicked.is_none() {
                        response.double_clicked = Some((index, 0));
                    }
                });
            }
        };
        if show_header {
            table
                .header(row_height, |mut header| {
                    for column in columns {
                        header.col(|ui| {
                            ui.strong(column.title);
                        });
                    }
                })
                .body(body);
        } else {
            table.body(body);
        }

        if let Some(row) = clicked_row {
            self.selected = Some(row);
        }
        if let Some(commit) = finish_edit
            && let Some(edit) = self.editing.take()
            && commit
            && edit.row < rows.len()
        {
            rows[edit.row].set_text(edit.column, edit.text);
            response.changed = true;
        }

        self.last_len = Some(rows.len());
        response
    }

    /// `moveRow`: moves the selected row one step and keeps it selected.
    fn move_row<R>(&mut self, rows: &mut [R], dir: isize) -> bool {
        let Some(row) = self.selected else {
            return false;
        };
        let Some(target) = row.checked_add_signed(dir).filter(|t| *t < rows.len()) else {
            return false;
        };
        rows.swap(row, target);
        self.selected = Some(target);
        self.editing = None;
        true
    }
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
    }

    #[test]
    fn move_row_stays_in_bounds() {
        let mut table = EditableTable::default();
        let mut rows = vec![1, 2, 3];
        assert!(!table.move_row(&mut rows, 1));
        table.selected = Some(0);
        assert!(!table.move_row(&mut rows, -1));
        assert!(table.move_row(&mut rows, 1));
        assert_eq!(rows, [2, 1, 3]);
        assert_eq!(table.selected, Some(1));
        table.selected = Some(2);
        assert!(!table.move_row(&mut rows, 1));
    }
}
