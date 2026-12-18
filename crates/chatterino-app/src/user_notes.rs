//! The "Editing notes for ..." dialog opened by the user card's
//! "Add notes" button: a plain text editor with a Markdown toolbar and an
//! optional preview.
//!
//! Ported from `widgets/dialogs/EditUserNotesDialog.cpp`. Positions are
//! in characters, like `QTextCursor`'s.

use eframe::egui;
use eframe::egui::text::{CCursor, CCursorRange};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};

/// Text plus a selection (`start..end`, in characters; equal when
/// nothing is selected). The cursor is at `end`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

impl Edit {
    pub fn new(text: &str, start: usize, end: usize) -> Self {
        Self {
            text: text.to_owned(),
            start: start.min(end),
            end: start.max(end),
        }
    }

    fn chars(&self) -> Vec<char> {
        self.text.chars().collect()
    }

    fn selected(&self) -> String {
        self.chars()[self.start..self.end].iter().collect()
    }

    /// Replaces `from..to` with `with`.
    fn replace(&mut self, from: usize, to: usize, with: &str) {
        let chars = self.chars();
        let mut text: String = chars[..from].iter().collect();
        text.push_str(with);
        text.extend(&chars[to..]);
        self.text = text;
    }

    /// The line around the cursor and the cursor's column in it.
    fn line_and_column(&self) -> (String, usize) {
        let chars = self.chars();
        let line_start = chars[..self.end]
            .iter()
            .rposition(|&c| c == '\n')
            .map_or(0, |i| i + 1);
        let line_end = chars[self.end..]
            .iter()
            .position(|&c| c == '\n')
            .map_or(chars.len(), |i| self.end + i);
        (
            chars[line_start..line_end].iter().collect(),
            self.end - line_start,
        )
    }

    /// Wraps the selection in `marker` (or unwraps it when it already
    /// is), or inserts an empty pair with the cursor inside. The selection
    /// stays on the same text.
    fn toggle_wrap(&mut self, marker: &str, is_wrapped: fn(&str, usize) -> bool) {
        let n = marker.chars().count();
        let mut selected = self.selected();
        let (line, column) = self.line_and_column();
        if !selected.is_empty() && is_wrapped(&line, column) && self.start >= n {
            let len = selected.chars().count();
            self.replace(self.start - n, self.end + n, &selected);
            self.start -= n;
            self.end = self.start + len;
        } else if !selected.is_empty() {
            // A selected line ending keeps its place after the marker.
            let newline = selected.ends_with('\n');
            if newline {
                selected.pop();
            }
            let len = selected.chars().count();
            let wrapped = format!(
                "{marker}{selected}{marker}{}",
                if newline { "\n" } else { "" }
            );
            self.replace(self.start, self.end, &wrapped);
            self.start += n;
            self.end = self.start + len;
        } else {
            self.replace(self.start, self.end, &format!("{marker}{marker}"));
            self.start += n;
            self.end = self.start;
        }
    }

    /// The heading button: `### ` before the selection or at the cursor,
    /// or removed again from a selected heading.
    pub fn heading(&mut self) {
        let selected = self.selected();
        let (line, _) = self.line_and_column();
        let column = self.word_start_column();
        if !selected.is_empty() && is_heading(&line, column) && self.start >= 4 {
            let len = selected.chars().count();
            self.replace(self.start - 4, self.start, "");
            self.start -= 4;
            self.end = self.start + len;
        } else if !selected.is_empty() {
            let len = selected.chars().count();
            self.replace(self.start, self.end, &format!("### {selected}"));
            self.start += 4;
            self.end = self.start + len;
        } else {
            self.replace(self.start, self.end, "### ");
            self.start += 4;
            self.end = self.start;
        }
    }

    /// The column where the word at the selection's start begins
    /// (`currentWordPosition`).
    fn word_start_column(&self) -> usize {
        let chars = self.chars();
        let line_start = chars[..self.start]
            .iter()
            .rposition(|&c| c == '\n')
            .map_or(0, |i| i + 1);
        let mut pos = self.start;
        while pos > line_start && (chars[pos - 1].is_alphanumeric() || chars[pos - 1] == '_') {
            pos -= 1;
        }
        pos - line_start
    }

    pub fn bold(&mut self) {
        self.toggle_wrap("**", is_bold);
    }

    pub fn italic(&mut self) {
        self.toggle_wrap("*", is_italic);
    }

    /// `> ` before the selection or at the cursor.
    pub fn quote(&mut self) {
        let selected = self.selected();
        self.replace(self.start, self.end, &format!("> {selected}"));
        self.end = self.start + 2 + selected.chars().count();
        self.start = self.end;
    }

    /// `[selection](url)` with `url` selected for replacing.
    pub fn link(&mut self) {
        let mut selected = self.selected();
        let newline = selected.ends_with('\n');
        if newline {
            selected.pop();
        }
        let len = selected.chars().count();
        let link = format!("[{selected}](url){}", if newline { "\n" } else { "" });
        self.replace(self.start, self.end, &link);
        self.start += len + 3;
        self.end = self.start + 3;
    }

    /// `- ` at the start of the line; the cursor stays where it was in
    /// the text.
    pub fn list(&mut self) {
        let chars = self.chars();
        let line_start = chars[..self.start]
            .iter()
            .rposition(|&c| c == '\n')
            .map_or(0, |i| i + 1);
        let had_selection = self.start != self.end;
        self.replace(line_start, line_start, "- ");
        if had_selection {
            let line_end = self.chars()[line_start..]
                .iter()
                .position(|&c| c == '\n')
                .map_or(self.chars().len(), |i| line_start + i);
            self.start = line_start;
            self.end = line_end;
        } else {
            self.start += 2;
            self.end = self.start;
        }
    }
}

/// `isBold`: `pos` is at the start or end of the text inside a `**...**`
/// on `line`.
pub fn is_bold(line: &str, pos: usize) -> bool {
    inner_ranges(line, "**").any(|(start, end)| pos == start || pos == end)
}

/// `isItalic`: the same for `*...*`.
pub fn is_italic(line: &str, pos: usize) -> bool {
    inner_ranges(line, "*").any(|(start, end)| pos == start || pos == end)
}

/// `isHeading`: `### ` ends exactly at `pos`.
pub fn is_heading(line: &str, pos: usize) -> bool {
    let chars: Vec<char> = line.chars().collect();
    pos >= 4
        && pos <= chars.len()
        && chars[pos - 4..pos - 1] == ['#', '#', '#']
        && chars[pos - 1].is_whitespace()
}

/// The character ranges of the text between pairs of `marker` on `line`,
/// matched left to right like a lazy regex.
fn inner_ranges<'a>(line: &'a str, marker: &'a str) -> impl Iterator<Item = (usize, usize)> + 'a {
    let chars: Vec<char> = line.chars().collect();
    let marker: Vec<char> = marker.chars().collect();
    let n = marker.len();
    let mut ranges = Vec::new();
    let mut i = 0;
    while i + n <= chars.len() {
        if chars[i..i + n] == marker[..] {
            let open_end = i + n;
            let close =
                (open_end..=chars.len().saturating_sub(n)).find(|&j| chars[j..j + n] == marker[..]);
            if let Some(close) = close {
                ranges.push((open_end, close));
                i = close + n;
                continue;
            }
        }
        i += 1;
    }
    ranges.into_iter()
}

/// A toolbar button: icon, tooltip and what it does.
type Tool = (egui::ImageSource<'static>, &'static str, fn(&mut Edit));

/// An open notes editor.
pub struct NotesDialog {
    pub title: String,
    text: String,
    preview: bool,
    /// The last selection, kept while a toolbar button has the focus.
    selection: (usize, usize),
    cache: CommonMarkCache,
    focus: bool,
    window: crate::popup_viewport::DialogWindow,
}

/// What the dialog's user did this frame.
pub enum NotesResult {
    Open,
    /// OK: save these notes.
    Save(String),
    Cancel,
}

macro_rules! icon {
    ($name:literal) => {
        egui::include_image!(concat!("../../../resources/buttons/", $name))
    };
}

impl NotesDialog {
    /// `setNotes` and `updateWindowTitle`.
    pub fn new(user: &str, notes: &str) -> Self {
        let end = notes.chars().count();
        Self {
            title: format!("Editing notes for {user}"),
            text: notes.to_owned(),
            preview: false,
            selection: (end, end),
            cache: CommonMarkCache::default(),
            focus: true,
            window: Default::default(),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, id: egui::Id) -> NotesResult {
        let mut result = NotesResult::Open;
        let edit_id = id.with("edit");
        // A window of its own (`EditUserNotesDialog` is a `BasePopup`).
        let mut window = std::mem::take(&mut self.window);
        let title = self.title.clone();
        let shown = crate::popup_viewport::show(
            ctx,
            id,
            &title,
            egui::vec2(700.0, 420.0),
            egui::vec2(700.0, 420.0),
            &mut window,
            |ui| {
                let mut action: Option<fn(&mut Edit)> = None;
                ui.horizontal(|ui| {
                    let tools: [Tool; 6] = [
                        (
                            icon!("heading-darkMode.svg"),
                            "Insert a heading",
                            Edit::heading,
                        ),
                        (
                            icon!("bold-darkMode.svg"),
                            "Make selected text bold",
                            Edit::bold,
                        ),
                        (
                            icon!("italic-darkMode.svg"),
                            "Make selected text italic",
                            Edit::italic,
                        ),
                        (
                            icon!("quote-darkMode.svg"),
                            "Insert a blockquote",
                            Edit::quote,
                        ),
                        (icon!("link-darkMode.svg"), "Insert a hyperlink", Edit::link),
                        (
                            icon!("bullet-list-darkMode.svg"),
                            "Insert a bullet list item",
                            Edit::list,
                        ),
                    ];
                    for (image, tooltip, f) in tools {
                        let button = egui::Button::image(
                            egui::Image::new(image).fit_to_exact_size(egui::vec2(16.0, 16.0)),
                        );
                        if ui.add(button).on_hover_text(tooltip).clicked() {
                            action = Some(f);
                        }
                    }
                    ui.add_space(175.0);
                    if ui
                        .checkbox(&mut self.preview, "Show Markdown Preview")
                        .changed()
                    {
                        self.focus = true;
                    }
                });

                if let Some(f) = action {
                    let mut edit = Edit::new(&self.text, self.selection.0, self.selection.1);
                    f(&mut edit);
                    self.text = edit.text;
                    self.selection = (edit.start, edit.end);
                    if let Some(mut state) = egui::TextEdit::load_state(ctx, edit_id) {
                        state.cursor.set_char_range(Some(CCursorRange::two(
                            CCursor::new(edit.start),
                            CCursor::new(edit.end),
                        )));
                        state.store(ctx, edit_id);
                    }
                    self.focus = true;
                }

                // 700x450 like the C++, minus the toolbar and the buttons.
                let height = 330.0;
                ui.horizontal_top(|ui| {
                    let width = if self.preview { 340.0 } else { 690.0 };
                    let output = egui::ScrollArea::vertical()
                        .id_salt(id.with("edit-scroll"))
                        .max_width(width)
                        .max_height(height)
                        .show(ui, |ui| {
                            egui::TextEdit::multiline(&mut self.text)
                                .id(edit_id)
                                .desired_width(width)
                                .min_size(egui::vec2(width, height))
                                .show(ui)
                        })
                        .inner;
                    if let Some(range) = output.cursor_range {
                        let r = range.as_sorted_char_range();
                        self.selection = (r.start.0, r.end.0);
                    }
                    if self.focus {
                        output.response.request_focus();
                        self.focus = false;
                    }
                    if self.preview {
                        ui.separator();
                        egui::ScrollArea::vertical()
                            .id_salt(id.with("preview-scroll"))
                            .max_height(height)
                            .show(ui, |ui| {
                                ui.set_width(width);
                                let text = if self.text.is_empty() {
                                    "*Preview will appear here when you type markdown text...*"
                                } else {
                                    self.text.as_str()
                                };
                                CommonMarkViewer::new().show(ui, &mut self.cache, text);
                            });
                    }
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        result = NotesResult::Cancel;
                    }
                    if ui.button("OK").clicked() {
                        result = NotesResult::Save(self.text.clone());
                    }
                });
            },
        );
        self.window = window;
        if shown.close() {
            result = NotesResult::Cancel;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str, start: usize, end: usize, f: fn(&mut Edit)) -> Edit {
        let mut edit = Edit::new(text, start, end);
        f(&mut edit);
        edit
    }

    #[test]
    fn bold_and_italic_wrap_and_unwrap() {
        // "hello world", "world" selected.
        let bolded = apply("hello world", 6, 11, Edit::bold);
        assert_eq!(bolded, Edit::new("hello **world**", 8, 13));
        let unbolded = apply(&bolded.text, bolded.start, bolded.end, Edit::bold);
        assert_eq!(unbolded, Edit::new("hello world", 6, 11));

        assert_eq!(apply("a", 1, 1, Edit::bold), Edit::new("a****", 3, 3));
        let italic = apply("say hi", 4, 6, Edit::italic);
        assert_eq!(italic, Edit::new("say *hi*", 5, 7));
        assert_eq!(
            apply(&italic.text, italic.start, italic.end, Edit::italic),
            Edit::new("say hi", 4, 6)
        );
        assert_eq!(apply("x\n", 0, 2, Edit::bold), Edit::new("**x**\n", 2, 3));
    }

    #[test]
    fn heading_quote_link_and_list() {
        let heading = apply("title", 0, 5, Edit::heading);
        assert_eq!(heading, Edit::new("### title", 4, 9));
        assert_eq!(
            apply(&heading.text, heading.start, heading.end, Edit::heading),
            Edit::new("title", 0, 5)
        );
        assert_eq!(apply("", 0, 0, Edit::heading), Edit::new("### ", 4, 4));

        assert_eq!(apply("cite", 0, 4, Edit::quote), Edit::new("> cite", 6, 6));
        assert_eq!(
            apply("site", 0, 4, Edit::link),
            Edit::new("[site](url)", 7, 10)
        );
        assert_eq!(apply("", 0, 0, Edit::link), Edit::new("[](url)", 3, 6));

        assert_eq!(
            apply("a\nitem", 4, 4, Edit::list),
            Edit::new("a\n- item", 6, 6)
        );
        assert_eq!(
            apply("a\nitem", 2, 4, Edit::list),
            Edit::new("a\n- item", 2, 8)
        );
    }

    #[test]
    fn detects_markers_like_the_cpp() {
        assert!(is_bold("x **bold** y", 4));
        assert!(is_bold("x **bold** y", 8));
        assert!(!is_bold("x **bold** y", 5));
        assert!(is_italic("*it*", 1));
        assert!(is_heading("### head", 4));
        assert!(!is_heading("## head", 3));
    }
}
