//! The chat input: one line of text with a cursor, selection, clipboard
//! and input method support. Enter emits [`Submit`].
//!
//! GPUI has no text field; this follows the shape its `EntityInputHandler`
//! asks for. The editing itself is in [`crate::edit`].

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, InspectorElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Rgba, ShapedLine, SharedString, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, fill, point, prelude::*, px, relative,
    size,
};

use crate::edit::Editor;

actions!(
    chat_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Send,
    ]
);

const KEY_CONTEXT: &str = "ChatInput";

/// The input's keys. Call once, when the app starts.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("ctrl-left", WordLeft, context),
        KeyBinding::new("ctrl-right", WordRight, context),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, context),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("enter", Send, context),
    ]);
}

/// Enter was pressed; the text that was typed.
pub struct Submit(pub String);

/// The input's colors.
#[derive(Clone, Copy)]
pub struct InputColors {
    pub text: Rgba,
    pub selection: Rgba,
    pub cursor: Rgba,
}

pub struct ChatInput {
    editor: Editor,
    focus: FocusHandle,
    pub colors: InputColors,
    /// The text as last drawn, and where, for clicks and input methods.
    line: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
    /// How far the text is moved left to keep the cursor in view.
    scroll: Pixels,
    /// The mouse is held down, selecting.
    selecting: bool,
}

impl EventEmitter<Submit> for ChatInput {}

impl Focusable for ChatInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ChatInput {
    pub fn new(colors: InputColors, cx: &mut Context<Self>) -> Self {
        Self {
            editor: Editor::default(),
            focus: cx.focus_handle(),
            colors,
            line: None,
            bounds: None,
            scroll: px(0.0),
            selecting: false,
        }
    }

    /// After anything that changes the text or the selection.
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.invalidate_character_coordinates();
        cx.notify();
    }

    fn edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Editor),
    ) {
        edit(&mut self.editor);
        self.changed(window, cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let selected = self.editor.selected_text();
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.editor.selected_text();
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
            self.edit(window, cx, |e| {
                e.replace(None, "");
            });
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.edit(window, cx, |e| {
                e.replace(None, &text);
            });
        }
    }

    fn send(&mut self, _: &Send, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.editor.take();
        self.scroll = px(0.0);
        self.changed(window, cx);
        cx.emit(Submit(text));
    }

    /// The text offset under a point in the window.
    fn offset_at(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(line)) = (self.bounds, &self.line) else {
            return 0;
        };
        if self.editor.text().is_empty() {
            return 0;
        }
        line.closest_index_for_x(position.x - bounds.left() + self.scroll)
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.selecting = true;
        let offset = self.offset_at(event.position);
        if event.click_count >= 2 {
            self.edit(window, cx, Editor::select_all);
        } else {
            self.edit(window, cx, |e| e.move_to(offset, event.modifiers.shift));
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            let offset = self.offset_at(event.position);
            self.edit(window, cx, |e| e.move_to(offset, true));
        }
    }
}

impl EntityInputHandler for ChatInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.editor.range_from_utf16(&range_utf16);
        *actual_range = Some(self.editor.range_to_utf16(&range));
        Some(self.editor.text()[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let selection = self.editor.selection();
        Some(UTF16Selection {
            range: self.editor.range_to_utf16(&selection),
            reversed: self.editor.cursor() == selection.start && !selection.is_empty(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.editor
            .marked()
            .map(|range| self.editor.range_to_utf16(&range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.editor.unmark();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16.map(|range| self.editor.range_from_utf16(&range));
        self.edit(window, cx, |e| {
            e.replace(range, text);
        });
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16.map(|range| self.editor.range_from_utf16(&range));
        // The selection is a UTF-16 range within the new text.
        let selected = new_selected_range_utf16.map(|range| {
            let bytes = |units: usize| {
                let mut seen = 0;
                for (i, c) in new_text.char_indices() {
                    if seen >= units {
                        return i;
                    }
                    seen += c.len_utf16();
                }
                new_text.len()
            };
            bytes(range.start)..bytes(range.end)
        });
        self.edit(window, cx, |e| {
            e.replace_and_mark(range, new_text, selected)
        });
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // This is asked right after an edit, before the new text is
        // drawn: the last drawn line is close enough to place an input
        // method's window.
        let line = self.line.as_ref()?;
        let range = self.editor.range_from_utf16(&range_utf16);
        let x = |index: usize| line.x_for_index(index.min(line.text.len()));
        let left = bounds.left() - self.scroll;
        Some(Bounds::from_corners(
            point(left + x(range.start), bounds.top()),
            point(left + x(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.bounds?.contains(&point).then_some(())?;
        Some(self.editor.to_utf16(self.offset_at(point)))
    }
}

impl Render for ChatInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        fn on<A: gpui::Action>(
            cx: &mut Context<ChatInput>,
            edit: fn(&mut Editor),
        ) -> impl Fn(&A, &mut Window, &mut App) + 'static {
            cx.listener(move |this, _: &A, window, cx| this.edit(window, cx, edit))
        }
        div()
            .size_full()
            .flex()
            .items_center()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(on::<Backspace>(cx, Editor::backspace))
            .on_action(on::<Delete>(cx, Editor::delete))
            .on_action(on::<Left>(cx, |e| e.left(false)))
            .on_action(on::<Right>(cx, |e| e.right(false)))
            .on_action(on::<SelectLeft>(cx, |e| e.left(true)))
            .on_action(on::<SelectRight>(cx, |e| e.right(true)))
            .on_action(on::<WordLeft>(cx, |e| e.word_left(false)))
            .on_action(on::<WordRight>(cx, |e| e.word_right(false)))
            .on_action(on::<SelectWordLeft>(cx, |e| e.word_left(true)))
            .on_action(on::<SelectWordRight>(cx, |e| e.word_right(true)))
            .on_action(on::<Home>(cx, |e| e.move_to(0, false)))
            .on_action(on::<End>(cx, |e| e.move_to(usize::MAX, false)))
            .on_action(on::<SelectHome>(cx, |e| e.move_to(0, true)))
            .on_action(on::<SelectEnd>(cx, |e| e.move_to(usize::MAX, true)))
            .on_action(on::<SelectAll>(cx, Editor::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::send))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .child(Line { input: cx.entity() })
    }
}

/// Draws the input's text, selection and cursor, and tells the window
/// where typed text goes.
struct Line {
    input: Entity<ChatInput>,
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = Option<ShapedLine>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = gpui::Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<ShapedLine> {
        let input = self.input.read(cx);
        let text = SharedString::from(input.editor.text().to_owned());
        let style = window.text_style();
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color: input.colors.text.into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        // Text an input method is composing is underlined.
        let runs: Vec<TextRun> = match input.editor.marked() {
            Some(marked) => [
                (0..marked.start, false),
                (marked.clone(), true),
                (marked.end..text.len(), false),
            ]
            .into_iter()
            .filter(|(range, _)| !range.is_empty())
            .map(|(range, underlined)| TextRun {
                len: range.len(),
                underline: underlined.then(|| UnderlineStyle {
                    color: Some(run.color),
                    thickness: px(1.0),
                    wavy: false,
                }),
                ..run.clone()
            })
            .collect(),
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(text, font_size, &runs, None);
        // Keep the cursor in view.
        let cursor = line.x_for_index(input.editor.cursor());
        let width = bounds.size.width - px(2.0);
        let mut scroll = input.scroll;
        if cursor - scroll > width {
            scroll = cursor - width;
        }
        if cursor < scroll {
            scroll = cursor;
        }
        scroll = scroll.min((line.width - width).max(px(0.0)));
        self.input.update(cx, |input, _| input.scroll = scroll);
        Some(line)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        line: &mut Option<ShapedLine>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(line) = line.take() else {
            return;
        };
        let input = self.input.read(cx);
        let focus = input.focus.clone();
        let colors = input.colors;
        let selection = input.editor.selection();
        let cursor = input.editor.cursor();
        let origin = point(bounds.left() - input.scroll, bounds.top());
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if !selection.is_empty() {
                window.paint_quad(fill(
                    Bounds::from_corners(
                        point(origin.x + line.x_for_index(selection.start), bounds.top()),
                        point(origin.x + line.x_for_index(selection.end), bounds.bottom()),
                    ),
                    colors.selection,
                ));
            }
            let _ = line.paint(
                origin,
                window.line_height(),
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
            if focus.is_focused(window) {
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + line.x_for_index(cursor), bounds.top()),
                        size(px(1.5), bounds.size.height),
                    ),
                    colors.cursor,
                ));
            }
        });
        self.input.update(cx, |input, _| {
            input.line = Some(line);
            input.bounds = Some(bounds);
        });
    }
}
