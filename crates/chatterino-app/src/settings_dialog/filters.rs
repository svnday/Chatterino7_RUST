//! The Filters page and the filter creator dialog.
//!
//! Ported from `widgets/settingspages/FiltersPage.cpp`,
//! `controllers/filters/FilterModel.cpp` and
//! `widgets/dialogs/ChannelFilterEditorDialog.cpp`.

use chatterino_core::filters::{FilterRecord, IDENTIFIERS};
use chatterino_settings::{Settings, keys};
use eframe::egui;

use super::table::{EditableTable, TableOptions};
pub use chatterino_session::settings_pages::filters::*;

const FILTERS_DOCUMENTATION: &str = "https://wiki.chatterino.com/Filters";
const VARIABLE_HELP: &str = "https://wiki.chatterino.com/Filters/#variables";

/// The operators the creator offers, and their filter text.
const BINARY_OPS: [(&str, &str); 17] = [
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

const VALUE_TYPES: [&str; 3] = ["Constant Text", "Constant Number", "Variable"];

/// One side of the creator's expression (`ValueSpecifier`).
#[derive(Clone)]
struct ValueSpecifier {
    kind: usize,
    value: String,
    variable: usize,
}

impl ValueSpecifier {
    /// `expressionText`.
    fn expression_text(&self) -> String {
        match self.kind {
            0 => format!("\"{}\"", self.value.replace('"', "\\\"")),
            1 => self.value.clone(),
            _ => IDENTIFIERS[self.variable].0.to_owned(),
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, id: &str, enabled: bool) {
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal(|ui| {
                let before = self.kind;
                egui::ComboBox::from_id_salt((id, "type"))
                    .selected_text(VALUE_TYPES[self.kind])
                    .show_ui(ui, |ui| {
                        for (i, name) in VALUE_TYPES.iter().enumerate() {
                            ui.selectable_value(&mut self.kind, i, *name);
                        }
                    });
                if self.kind != before {
                    self.value.clear();
                }
                if self.kind == 2 {
                    egui::ComboBox::from_id_salt((id, "variable"))
                        .width(220.0)
                        .selected_text(IDENTIFIERS[self.variable].1)
                        .show_ui(ui, |ui| {
                            for (i, (_, description, _)) in IDENTIFIERS.iter().enumerate() {
                                ui.selectable_value(&mut self.variable, i, *description);
                            }
                        });
                } else {
                    let r =
                        ui.add(egui::TextEdit::singleline(&mut self.value).desired_width(220.0));
                    // QIntValidator(0, INT_MAX)
                    if self.kind == 1 && r.changed() {
                        self.value.retain(|c| c.is_ascii_digit());
                    }
                }
            });
        });
    }
}

/// `ChannelFilterEditorDialog`.
struct EditorDialog {
    title: String,
    left: ValueSpecifier,
    op: usize,
    right: ValueSpecifier,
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
    fn filter_text(&self) -> String {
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

#[derive(Default)]
pub struct FiltersPage {
    table: EditableTable,
    editor: Option<EditorDialog>,
    /// The Valid column's message box: title, text, details.
    message: Option<(&'static str, String, String)>,
}

impl FiltersPage {
    pub fn show(&mut self, ui: &mut egui::Ui, settings: &mut Settings, query: &str) {
        ui.label(
            "Selectively display messages in Splits using channel filters. \
             Set filters under a Split menu.",
        );
        ui.add_space(6.0);
        let mut rows = load(settings);
        let mut quick_add = false;
        let mut extra = |ui: &mut egui::Ui| {
            if ui.button("Quick Add").clicked() {
                quick_add = true;
            }
            ui.hyperlink_to(
                egui::RichText::new("filter info").color(egui::Color32::from_rgb(0x99, 0x99, 0xff)),
                FILTERS_DOCUMENTATION,
            );
        };
        // The exclude checkbox sits under the table.
        let mut exclude = settings.get(&keys::EXCLUDE_USER_MESSAGES_FROM_FILTER);
        egui::Panel::bottom("filters-exclude")
            .show_separator_line(false)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 4)))
            .show(ui, |ui| {
                if ui
                    .checkbox(&mut exclude, "Do not filter my own messages")
                    .changed()
                {
                    settings.set(&keys::EXCLUDE_USER_MESSAGES_FROM_FILTER, exclude);
                }
            });
        let response = self.table.show(
            ui,
            &mut rows,
            TableOptions {
                id: "filters",
                columns: &COLUMNS,
                movable: true,
                show_header: true,
                search: (query, &SEARCHED),
                extra_buttons: Some(&mut extra),
            },
        );
        if response.add_pressed && self.editor.is_none() {
            self.editor = Some(EditorDialog::default());
        }
        if quick_add {
            rows.push(FilterRecord::new(
                "My filter",
                "message.content contains \"hello\"",
            ));
        }
        if let Some((row, 2)) = response.clicked
            && let Some(record) = rows.get(row)
        {
            self.message = Some(validity_message(&record.filter_text));
        }
        if response.changed || quick_add {
            store(settings, &rows);
        }
        self.editor_window(ui.ctx(), settings);
        self.message_window(ui.ctx());
    }

    fn editor_window(&mut self, ctx: &egui::Context, settings: &mut Settings) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let mut done = None;
        let mut open = true;
        egui::Window::new("Channel Filter Creator")
            .id(egui::Id::unique("filter-creator"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.add(egui::TextEdit::singleline(&mut editor.title).hint_text("Filter name"));
                ui.add_space(4.0);
                editor.left.show(ui, "filter-left", true);
                egui::ComboBox::from_id_salt("filter-op")
                    .selected_text(BINARY_OPS[editor.op].0)
                    .show_ui(ui, |ui| {
                        for (i, (name, _)) in BINARY_OPS.iter().enumerate() {
                            ui.selectable_value(&mut editor.op, i, *name);
                        }
                    });
                let right_enabled = !BINARY_OPS[editor.op].1.is_empty();
                editor.right.show(ui, "filter-right", right_enabled);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.hyperlink_to(
                        egui::RichText::new("variable help")
                            .color(egui::Color32::from_rgb(0x99, 0x99, 0xff)),
                        VARIABLE_HELP,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Cancel").clicked() {
                            done = Some(false);
                        }
                        if ui.button("Ok").clicked() {
                            done = Some(true);
                        }
                    });
                });
            });
        if !open {
            done = Some(false);
        }
        let Some(ok) = done else {
            return;
        };
        let editor = self.editor.take().expect("editor is open");
        if ok {
            let mut rows = load(settings);
            rows.push(FilterRecord::new(&editor.title, &editor.filter_text()));
            store(settings, &rows);
        }
    }

    fn message_window(&mut self, ctx: &egui::Context) {
        let Some((title, text, details)) = &self.message else {
            return;
        };
        let mut open = true;
        let mut close = false;
        egui::Window::new(*title)
            .id(egui::Id::unique("filter-validity"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(egui::RichText::new(text).strong());
                ui.label(details);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("OK").clicked() {
                        close = true;
                    }
                });
            });
        if !open || close {
            self.message = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
