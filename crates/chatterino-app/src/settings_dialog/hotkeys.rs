//! The Hotkeys page and its Add / Edit hotkey dialog.
//!
//! Ported from `widgets/settingspages/KeyboardSettingsPage.cpp`,
//! `controllers/hotkeys/HotkeyModel.cpp` (category heading rows, struck
//! out invalid actions), `widgets/dialogs/EditHotkeyDialog.{cpp,ui}` and
//! the key recording of `QKeySequenceEdit`. The list itself lives in
//! [`chatterino_settings::hotkeys`].

use chatterino_settings::Settings;
use chatterino_settings::hotkeys::{
    self, Category, Hotkey, Hotkeys, KeyCombo, KeySequence, find_action, parse_arguments,
};
use eframe::egui;

use super::table::{Column, ColumnKind, EditableTable, Row, TableOptions, filter_search_results};

const COLUMNS: [Column; 2] = [
    Column::new("Hotkey name", ColumnKind::ReadOnly, false).min_width(250.0),
    Column::new("Keybinding", ColumnKind::ReadOnly, true),
];
/// `filterElements` searches the names.
const SEARCHED: [usize; 1] = [0];

/// A row of `HotkeyModel`: a category heading or a hotkey.
enum HotkeyRow {
    Heading(&'static str),
    Hotkey { hotkey: Hotkey, hidden: bool },
}

impl Row for HotkeyRow {
    fn text(&self, column: usize) -> String {
        match (self, column) {
            (HotkeyRow::Heading(name), 0) => (*name).to_owned(),
            (HotkeyRow::Heading(_), _) => String::new(),
            (HotkeyRow::Hotkey { hotkey, .. }, 0) => hotkey.name.clone(),
            // `Hotkey::toString`: native text, the same as portable text
            // on Windows.
            (HotkeyRow::Hotkey { hotkey, .. }, _) => hotkey.key_sequence.to_string(),
        }
    }
    fn is_heading(&self) -> bool {
        matches!(self, HotkeyRow::Heading(_))
    }
    fn hidden(&self) -> bool {
        matches!(self, HotkeyRow::Hotkey { hidden: true, .. })
    }
    fn strikethrough(&self) -> bool {
        matches!(self, HotkeyRow::Hotkey { hotkey, .. } if !hotkey.valid_action())
    }
}

/// `HotkeyModel::beforeInsert`: a heading before each category's first
/// hotkey.
fn rows(hotkeys: &Hotkeys, search: &KeySequence) -> Vec<HotkeyRow> {
    let mut rows = Vec::new();
    let mut last = None;
    for hotkey in hotkeys.all() {
        if last != Some(hotkey.category) {
            rows.push(HotkeyRow::Heading(hotkey.category.display_name()));
            last = Some(hotkey.category);
        }
        rows.push(HotkeyRow::Hotkey {
            hidden: !search.is_empty() && !search.matches(&hotkey.key_sequence),
            hotkey: hotkey.clone(),
        });
    }
    rows
}

/// `QKeySequenceEdit`: click, then press up to four key combinations;
/// recording ends a second after the last one.
#[derive(Default)]
pub struct KeyRecorder {
    recording: bool,
    /// Whether a key was pressed since recording started (the first one
    /// replaces the old sequence).
    started: bool,
    last_press: f64,
}

impl KeyRecorder {
    /// Returns whether the sequence changed.
    pub fn show(&mut self, ui: &mut egui::Ui, sequence: &mut KeySequence, width: f32) -> bool {
        let mut changed = false;
        let now = ui.input(|i| i.time);
        if self.recording {
            let presses: Vec<KeyCombo> = ui.input_mut(|i| {
                let mut presses = Vec::new();
                i.events.retain(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed,
                        modifiers,
                        ..
                    } => {
                        if *pressed && let Some(name) = qt_key_name(*key) {
                            presses.push(KeyCombo {
                                ctrl: modifiers.ctrl || modifiers.mac_cmd,
                                alt: modifiers.alt,
                                shift: modifiers.shift,
                                meta: false,
                                key: name.to_owned(),
                            });
                        }
                        false
                    }
                    // The keys typed while recording aren't text.
                    egui::Event::Text(_) => false,
                    _ => true,
                });
                presses
            });
            for combo in presses {
                if !self.started {
                    sequence.0.clear();
                    self.started = true;
                }
                if sequence.0.len() < 4 {
                    sequence.0.push(combo);
                    changed = true;
                }
                self.last_press = now;
            }
            if self.started && now - self.last_press > 1.0 || sequence.0.len() >= 4 {
                self.recording = false;
            }
            ui.ctx().request_repaint();
        }

        let text = if self.recording && !self.started {
            egui::RichText::new("Press shortcut").weak()
        } else if sequence.is_empty() {
            egui::RichText::new("")
        } else {
            egui::RichText::new(sequence.to_string())
        };
        let response = ui.add_sized(
            [width, ui.spacing().interact_size.y],
            egui::Button::new(text).selected(self.recording),
        );
        if response.clicked() {
            self.recording = true;
            self.started = false;
            self.last_press = now;
        } else if self.recording && ui.input(|i| i.pointer.any_click()) && !response.hovered() {
            self.recording = false;
        }
        changed
    }
}

/// The Qt key name for an egui key (`QKeySequence` portable text).
pub fn qt_key_name(key: egui::Key) -> Option<&'static str> {
    use egui::Key;
    Some(match key {
        Key::Escape => "Esc",
        Key::Enter => "Return",
        Key::Insert => "Ins",
        Key::Delete => "Del",
        Key::PageUp => "PgUp",
        Key::PageDown => "PgDown",
        Key::Plus => "+",
        Key::Minus => "-",
        Key::Equals => "=",
        Key::Comma => ",",
        Key::Period => ".",
        Key::Slash => "/",
        Key::Backslash => "\\",
        Key::Semicolon => ";",
        Key::Colon => ":",
        Key::Quote => "'",
        Key::Backtick => "`",
        Key::OpenBracket => "[",
        Key::CloseBracket => "]",
        Key::OpenCurlyBracket => "{",
        Key::CloseCurlyBracket => "}",
        Key::Pipe => "|",
        Key::Questionmark => "?",
        Key::Exclamationmark => "!",
        Key::Copy | Key::Cut | Key::Paste => return None,
        // Letters, digits, arrows, F keys, Tab, Backspace, Space, Home,
        // End: egui's names are Qt's.
        other => other.name(),
    })
}

/// `EditHotkeyDialog`.
struct EditDialog {
    /// The hotkey being edited; `None` when adding.
    original: Option<Hotkey>,
    name: String,
    category: Category,
    action: String,
    key_sequence: KeySequence,
    arguments: String,
    /// The `easyArgsPicker` index, when the picker shows.
    easy: Option<usize>,
    warning: Option<String>,
    shown_single_key_warning: bool,
    recorder: KeyRecorder,
}

impl EditDialog {
    fn add() -> Self {
        let category = Category::SplitInput;
        let mut this = Self {
            original: None,
            name: String::new(),
            category,
            action: String::new(),
            key_sequence: KeySequence::default(),
            arguments: String::new(),
            easy: None,
            warning: None,
            shown_single_key_warning: false,
            recorder: KeyRecorder::default(),
        };
        this.set_category(category);
        this
    }

    /// `setFromHotkey`.
    fn edit(hotkey: &Hotkey) -> Self {
        let mut this = Self::add();
        this.original = Some(hotkey.clone());
        this.set_category(hotkey.category);
        if !hotkey.valid_action() {
            this.warning = Some(
                "Invalid action, make sure you select the correct action before saving.".to_owned(),
            );
        }
        this.key_sequence = hotkey.key_sequence.clone();
        this.name = hotkey.name.clone();
        if let Some(def) = find_action(hotkey.category, &hotkey.action)
            && !def.possible_arguments.is_empty()
        {
            let found = def
                .possible_arguments
                .iter()
                .rposition(|(_, args)| args.iter().eq(hotkey.arguments.iter()));
            if let Some(i) = found {
                this.easy = Some(i);
                return this;
            }
            this.warning = Some(
                "Arguments do not match what's expected. The argument picker is not available."
                    .to_owned(),
            );
            this.easy = None;
        }
        this.arguments = hotkey.arguments.join("\n");
        this
    }

    /// `updatePossibleActions`: keeps the action if the category has it,
    /// else picks the category's first.
    fn set_category(&mut self, category: Category) {
        self.category = category;
        let keep = match &self.original {
            Some(o) if self.action.is_empty() || o.category == category => o.action.clone(),
            _ => self.action.clone(),
        };
        let actions = hotkeys::actions(category);
        let action = if actions.iter().any(|(id, _)| *id == keep) {
            keep
        } else {
            actions
                .first()
                .map(|(id, _)| (*id).to_owned())
                .unwrap_or_default()
        };
        self.set_action(action);
    }

    /// `updateArgumentsInput`.
    fn set_action(&mut self, action: String) {
        self.action = action;
        self.easy = find_action(self.category, &self.action)
            .filter(|d| d.max_count_arguments > 0 && !d.possible_arguments.is_empty())
            .map(|_| 0);
    }

    /// `afterEdit`: the hotkey to store, or `None` after showing a warning.
    fn accept(&mut self, list: &Hotkeys) -> Option<Hotkey> {
        let mut arguments = parse_arguments(&self.arguments);
        let editing = self.original.as_ref();
        if list.by_name(&self.name).is_some() && editing.is_none_or(|o| o.name != self.name) {
            self.warning = Some("Hotkey with this name already exists.".to_owned());
            return None;
        }
        if self.name.is_empty() {
            self.warning = Some("Hotkey name is missing".to_owned());
            return None;
        }
        let Some(first) = self.key_sequence.0.first() else {
            self.warning = Some("Key Sequence is missing".to_owned());
            return None;
        };
        if self.action.is_empty() {
            self.warning = Some("Action name cannot be empty".to_owned());
            return None;
        }
        let exempt = matches!(first.key.as_str(), "Esc" | "Enter" | "Return");
        if !exempt && !first.has_modifier() && !self.shown_single_key_warning {
            self.warning = Some(
                "Warning: using keybindings without modifiers can lead to not being\n\
                 able to use the key for the normal purpose.\n\
                 Press the submit button again to do it anyway."
                    .to_owned(),
            );
            self.shown_single_key_warning = true;
            return None;
        }
        if let Some(def) = find_action(self.category, &self.action)
            && let Some(i) = self.easy
            && let Some((_, args)) = def.possible_arguments.get(i)
        {
            arguments = args.iter().map(|a| (*a).to_owned()).collect();
        }
        let hotkey = Hotkey {
            category: self.category,
            key_sequence: self.key_sequence.clone(),
            action: self.action.clone(),
            arguments,
            name: self.name.clone(),
        };
        let duplicate = match editing {
            Some(o) => {
                (o.key_sequence != hotkey.key_sequence || o.name != hotkey.name)
                    && list.is_duplicate(&hotkey, &o.name)
            }
            None => list.is_duplicate(&hotkey, ""),
        };
        if duplicate {
            self.warning = Some("Keybinding needs to be unique in the category.".to_owned());
            return None;
        }
        Some(hotkey)
    }

    fn form(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("edit-hotkey-form")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label("Name:")
                    .on_hover_text("Set a name for the hotkey so you will be able to identify it later");
                ui.add(
                    egui::TextEdit::singleline(&mut self.name)
                        .hint_text("A description of what the hotkey does.")
                        .desired_width(260.0),
                );
                ui.end_row();

                ui.label("Category:");
                let mut category = self.category;
                egui::ComboBox::from_id_salt("hotkey-category")
                    .width(260.0)
                    .selected_text(category.display_name())
                    .show_ui(ui, |ui| {
                        for c in Category::ALL {
                            ui.selectable_value(&mut category, c, c.display_name());
                        }
                    });
                if category != self.category {
                    self.set_category(category);
                }
                ui.end_row();

                ui.label("Action:");
                let mut action = self.action.clone();
                let shown = find_action(self.category, &action).map_or("", |d| d.display_name);
                egui::ComboBox::from_id_salt("hotkey-action")
                    .width(260.0)
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        for (id, def) in hotkeys::actions(self.category) {
                            ui.selectable_value(&mut action, (*id).to_owned(), def.display_name);
                        }
                    });
                if action != self.action {
                    self.set_action(action);
                }
                ui.end_row();

                ui.label("Keybinding:")
                    .on_hover_text("Pressing this keybinding will invoke the hotkey");
                if self.recorder.show(ui, &mut self.key_sequence, 260.0) {
                    self.key_sequence = std::mem::take(&mut self.key_sequence).normalized();
                }
                ui.end_row();

                let def = find_action(self.category, &self.action);
                match (def, self.easy) {
                    (Some(def), Some(index)) => {
                        let label = ui.label(def.arguments_prompt);
                        if !def.arguments_prompt_hover.is_empty() {
                            label.on_hover_text(def.arguments_prompt_hover);
                        }
                        let mut index = index;
                        egui::ComboBox::from_id_salt("hotkey-easy-args")
                            .width(260.0)
                            .selected_text(def.possible_arguments.get(index).map_or("", |a| a.0))
                            .show_ui(ui, |ui| {
                                for (i, (text, _)) in def.possible_arguments.iter().enumerate() {
                                    ui.selectable_value(&mut index, i, *text);
                                }
                            });
                        self.easy = Some(index);
                        ui.end_row();
                    }
                    (Some(def), None) if def.max_count_arguments == 0 => {}
                    (def, None) | (def, Some(_)) => {
                        ui.label("Arguments:");
                        ui.vertical(|ui| {
                            if let Some(d) = def
                                && !d.argument_description.is_empty()
                            {
                                ui.label(d.argument_description);
                            }
                            let hint = match def {
                                Some(d) => {
                                    let mut text =
                                        "Arguments wrapped in <> are required.".to_owned();
                                    if d.max_count_arguments != d.min_count_arguments {
                                        text.push_str("\nArguments wrapped in [] are optional.");
                                    }
                                    text.push_str("\nArguments are separated by a newline.");
                                    text
                                }
                                None => format!(
                                    "Newline separated arguments for the action\n - Unable to find action named \"{}\"",
                                    self.action
                                ),
                            };
                            ui.add(
                                egui::TextEdit::multiline(&mut self.arguments)
                                    .hint_text(hint)
                                    .desired_rows(4)
                                    .desired_width(260.0),
                            );
                        });
                        ui.end_row();
                    }
                }
            });
    }
}

#[derive(Default)]
pub struct HotkeysPage {
    hotkeys: Option<Hotkeys>,
    table: EditableTable,
    search: KeySequence,
    search_recorder: KeyRecorder,
    confirm_reset: bool,
    dialog: Option<EditDialog>,
}

impl HotkeysPage {
    /// The `HotkeyController`, loaded on first use like the C++ one at
    /// startup (adding new defaults to the settings).
    fn list(&mut self, settings: &mut Settings) -> &mut Hotkeys {
        self.hotkeys.get_or_insert_with(|| Hotkeys::load(settings))
    }

    /// `filterElements`: hotkey names, plus the category headings.
    pub fn filter(&mut self, settings: &mut Settings, query: &str) -> bool {
        let rows = rows(self.list(settings), &KeySequence::default());
        filter_search_results(&rows, query, &SEARCHED)
    }

    pub fn show(&mut self, ui: &mut egui::Ui, settings: &mut Settings, query: &str) {
        self.list(settings);
        let list = self.hotkeys.as_mut().expect("loaded above");

        // The deprecated-actions warning sits under the table.
        let removed = list.removed_or_deprecated();
        if !removed.is_empty() {
            let names: Vec<String> = removed.iter().map(|n| format!("\"{n}\"")).collect();
            let text = format!(
                "Some of your hotkeys use deprecated actions and will not work as expected:  {}.",
                names.join(", ")
            );
            egui::Panel::bottom("hotkeys-deprecated")
                .show_separator_line(false)
                .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 4)))
                .show(ui, |ui| {
                    ui.add(egui::Label::new(
                        egui::RichText::new(text).color(egui::Color32::YELLOW),
                    ));
                    ui.label(
                        egui::RichText::new(
                            "You can ignore this warning after you have removed or edited the \
                             above-mentioned hotkeys.",
                        )
                        .color(egui::Color32::YELLOW),
                    );
                });
        }

        let mut rows = rows(list, &self.search);
        let mut reset = false;
        let search = &mut self.search;
        let recorder = &mut self.search_recorder;
        let mut extra = |ui: &mut egui::Ui| {
            ui.label("Search keybind:");
            if recorder.show(ui, search, 140.0) {
                *search = std::mem::take(search).normalized();
            }
            // `setClearButtonEnabled`
            if !search.is_empty() && ui.small_button("✕").clicked() {
                search.0.clear();
            }
            if ui.button("Reset to defaults").clicked() {
                reset = true;
            }
        };
        let response = self.table.show(
            ui,
            &mut rows,
            TableOptions {
                id: "hotkeys",
                columns: &COLUMNS,
                movable: true,
                show_header: true,
                search: (query, &SEARCHED),
                extra_buttons: Some(&mut extra),
            },
        );
        if reset {
            self.confirm_reset = true;
        }
        if response.changed {
            // Removed (or moved, which the sorted list undoes).
            let mut kept = Hotkeys::default();
            for row in rows.iter() {
                if let HotkeyRow::Hotkey { hotkey, .. } = row {
                    kept.append(hotkey.clone());
                }
            }
            let list = self.hotkeys.as_mut().expect("loaded");
            let names: Vec<String> = kept.all().iter().map(|h| h.name.clone()).collect();
            let removed: Vec<usize> = list
                .all()
                .iter()
                .enumerate()
                .filter(|(_, h)| !names.contains(&h.name))
                .map(|(i, _)| i)
                .collect();
            for i in removed.into_iter().rev() {
                list.remove_at(i);
            }
            list.save(settings);
        }
        if response.add_pressed && self.dialog.is_none() {
            self.dialog = Some(EditDialog::add());
        }
        // `tableCellClicked`: headings have no hotkey.
        if let Some((row, _)) = response.double_clicked
            && let Some(HotkeyRow::Hotkey { hotkey, .. }) = rows.get(row)
            && self.dialog.is_none()
        {
            self.dialog = Some(EditDialog::edit(hotkey));
        }

        self.dialog_window(ui.ctx(), settings);
        self.reset_window(ui.ctx(), settings);
    }

    fn dialog_window(&mut self, ctx: &egui::Context, settings: &mut Settings) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        let title = if dialog.original.is_some() {
            "Edit Hotkey"
        } else {
            "Add hotkey"
        };
        let mut open = true;
        let mut done = None;
        egui::Window::new(title)
            .id(egui::Id::unique("edit-hotkey-dialog"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(400.0)
            .show(ctx, |ui| {
                if let Some(warning) = &dialog.warning {
                    ui.label(egui::RichText::new(warning).strong());
                    ui.add_space(4.0);
                }
                dialog.form(ui);
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        done = Some(false);
                    }
                    if ui.button("OK").clicked() {
                        done = Some(true);
                    }
                });
            });
        if !open {
            done = Some(false);
        }
        match done {
            Some(true) => {
                let list = self.hotkeys.as_mut().expect("loaded");
                let dialog = self.dialog.as_mut().expect("open");
                if let Some(hotkey) = dialog.accept(list) {
                    match &dialog.original {
                        Some(o) => {
                            list.replace(&o.name.clone(), hotkey);
                        }
                        None => {
                            list.append(hotkey);
                        }
                    }
                    list.save(settings);
                    self.dialog = None;
                }
            }
            Some(false) => self.dialog = None,
            None => {}
        }
    }

    fn reset_window(&mut self, ctx: &egui::Context, settings: &mut Settings) {
        if !self.confirm_reset {
            return;
        }
        let mut answer = None;
        egui::Window::new("Reset hotkeys")
            .id(egui::Id::unique("reset-hotkeys"))
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label("Are you sure you want to reset hotkeys to defaults?");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        answer = Some(false);
                    }
                    if ui.button("Yes").clicked() {
                        answer = Some(true);
                    }
                });
            });
        if let Some(yes) = answer {
            self.confirm_reset = false;
            if yes {
                self.list(settings).reset_to_defaults(settings);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> (Settings, Hotkeys) {
        let mut settings = Settings::in_memory();
        let hotkeys = Hotkeys::load(&mut settings);
        (settings, hotkeys)
    }

    #[test]
    fn rows_have_category_headings_and_key_search() {
        let (_, hotkeys) = list();
        let all = rows(&hotkeys, &KeySequence::default());
        assert_eq!(all[0].text(0), "Popup Windows");
        assert!(all[0].is_heading());
        let headings: Vec<String> = all
            .iter()
            .filter(|r| r.is_heading())
            .map(|r| r.text(0))
            .collect();
        assert_eq!(
            headings,
            ["Popup Windows", "Split", "Split input box", "Window"]
        );

        let found = rows(&hotkeys, &KeySequence::parse("Ctrl+F"));
        let shown: Vec<String> = found
            .iter()
            .filter(|r| !r.is_heading() && !r.hidden())
            .map(|r| r.text(0))
            .collect();
        assert_eq!(shown, ["popup focus search box", "show search"]);
    }

    #[test]
    fn dialog_validates_like_cpp() {
        let (_, hotkeys) = list();
        let mut add = EditDialog::add();
        assert_eq!(add.category, Category::SplitInput);
        assert_eq!(add.action, "cancelReply");
        assert!(add.accept(&hotkeys).is_none());
        assert_eq!(add.warning.as_deref(), Some("Hotkey name is missing"));

        add.name = "new split".to_owned();
        assert!(add.accept(&hotkeys).is_none());
        assert_eq!(
            add.warning.as_deref(),
            Some("Hotkey with this name already exists.")
        );

        add.name = "mine".to_owned();
        assert!(add.accept(&hotkeys).is_none());
        assert_eq!(add.warning.as_deref(), Some("Key Sequence is missing"));

        add.key_sequence = KeySequence::parse("Q");
        assert!(add.accept(&hotkeys).is_none());
        assert!(
            add.warning
                .as_deref()
                .unwrap()
                .starts_with("Warning: using")
        );
        // Pressing OK again goes through.
        let hotkey = add.accept(&hotkeys).unwrap();
        assert_eq!(hotkey.key_sequence.to_string(), "Q");

        let mut dup = EditDialog::add();
        dup.name = "mine".to_owned();
        dup.key_sequence = KeySequence::parse("Return");
        assert!(dup.accept(&hotkeys).is_none());
        assert_eq!(
            dup.warning.as_deref(),
            Some("Keybinding needs to be unique in the category.")
        );
    }

    #[test]
    fn editing_uses_the_argument_picker() {
        let (_, hotkeys) = list();
        let zoom = hotkeys.by_name("zoom out").unwrap();
        let mut dialog = EditDialog::edit(zoom);
        assert_eq!(dialog.easy, Some(1));
        assert!(dialog.warning.is_none());
        dialog.easy = Some(2);
        let edited = dialog.accept(&hotkeys).unwrap();
        assert_eq!(edited.arguments, ["reset"]);

        // "toggle" isn't one of the picker's arguments.
        let tabs = hotkeys.by_name("toggle tab visibility").unwrap();
        let dialog = EditDialog::edit(tabs);
        assert_eq!(dialog.easy, None);
        assert_eq!(dialog.arguments, "toggle");
        assert!(
            dialog
                .warning
                .as_deref()
                .unwrap()
                .starts_with("Arguments do not match")
        );

        // Switching category picks that category's first action.
        let mut dialog = EditDialog::edit(zoom);
        dialog.set_category(Category::Split);
        assert_eq!(dialog.action, "changeChannel");
        dialog.set_category(Category::Window);
        assert_eq!(dialog.action, "zoom");
    }

    #[test]
    fn egui_keys_map_to_qt_names() {
        assert_eq!(qt_key_name(egui::Key::Escape), Some("Esc"));
        assert_eq!(qt_key_name(egui::Key::Enter), Some("Return"));
        assert_eq!(qt_key_name(egui::Key::ArrowLeft), Some("Left"));
        assert_eq!(qt_key_name(egui::Key::PageDown), Some("PgDown"));
        assert_eq!(qt_key_name(egui::Key::Num0), Some("0"));
        assert_eq!(qt_key_name(egui::Key::F5), Some("F5"));
        assert_eq!(qt_key_name(egui::Key::Plus), Some("+"));
    }
}
