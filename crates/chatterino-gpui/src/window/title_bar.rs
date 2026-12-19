//! The custom window frame on Windows (`BaseWindow` with
//! `hasCustomWindowFrame`), like egui's: chat windows have no system title
//! bar; ours shows the title and minimize, maximize and close
//! (`TitleBarButtons`). Windows itself handles them: the title is the
//! caption (dragging, snapping, double-click to maximize) and the buttons
//! are its caption buttons (`WindowControlArea`), so snap layouts work too.
//! The window keeps its resize borders.
//!
//! The main window's buttons (account, settings, update) stay in the tab
//! bar, unlike egui, which moves them up here.

use gpui::{Context, Div, Rgba, Window, WindowControlArea, div, prelude::*, px, rgba};

use super::ChatWindow;
use crate::message::theme_color;

/// Set to use the custom frame outside Windows too (for testing).
const CUSTOM_FRAME_ENV: &str = "RUSTERINO_CUSTOM_FRAME";

/// `addTitleBarButton` / `addTitleBarLabel`: 30 px high.
const HEIGHT: f32 = 30.0;

/// `BaseWindow::supportsCustomWindowFrame`: on Windows.
pub(crate) fn custom_frame() -> bool {
    cfg!(windows) || std::env::var_os(CUSTOM_FRAME_ENV).is_some()
}

/// How much of the window the title bar takes.
pub(super) fn title_height() -> f32 {
    if custom_frame() { HEIGHT } else { 0.0 }
}

/// What the window asks the system for: no title bar of its own with the
/// custom frame.
pub(crate) fn titlebar(title: &str) -> gpui::TitlebarOptions {
    gpui::TitlebarOptions {
        title: Some(title.to_owned().into()),
        appears_transparent: custom_frame(),
        ..Default::default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Minimize,
    Maximize,
    Close,
}

impl ChatWindow {
    /// The title bar over a chat window, with the custom frame.
    pub(super) fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        if !custom_frame() {
            return None;
        }
        let colors = &self.theme.window;
        let background = theme_color(colors.background);
        let text = theme_color(colors.text);
        // `themeChangedEvent`: #ccc on dark themes, #333 on light ones.
        let title = if self.theme.is_light {
            rgba(0x3333_33ff)
        } else {
            rgba(0xcccc_ccff)
        };
        let width = window.bounds().size.width.as_f32();
        // `TitleBarButtons::setSmallSize`: narrow windows get 30 px.
        let button_width = if width < 300.0 { 30.0 } else { 46.0 };
        let maximized = window.is_maximized();
        let buttons: Vec<_> = [Button::Minimize, Button::Maximize, Button::Close]
            .into_iter()
            .map(|button| system_button(button, maximized, button_width, text, cx))
            .collect();
        Some(
            div()
                .flex_none()
                .h(px(HEIGHT))
                .w_full()
                .flex()
                .bg(background)
                .child(
                    div()
                        .id("title-bar-drag")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .pl(px(8.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(13.0))
                        .text_color(title)
                        .window_control_area(WindowControlArea::Drag)
                        // Elsewhere (the env var on Linux) the app moves
                        // and maximizes the window itself.
                        .on_mouse_down(gpui::MouseButton::Left, |event, window, _| {
                            if event.click_count == 2 {
                                window.zoom_window();
                            } else {
                                window.start_window_move();
                            }
                        })
                        .child(crate::WINDOW_TITLE),
                )
                .children(buttons),
        )
    }
}

/// `TitleBarButton`: a minimize, maximize/restore or close glyph in the
/// window's text color, with a hover highlight (red for close).
fn system_button(
    button: Button,
    maximized: bool,
    width: f32,
    color: Rgba,
    cx: &mut Context<ChatWindow>,
) -> gpui::Stateful<Div> {
    let hover = Rgba { a: 0.15, ..color };
    let (area, glyph, id) = match button {
        Button::Minimize => (WindowControlArea::Min, "\u{2014}", "title-min"),
        Button::Maximize if maximized => (WindowControlArea::Max, "\u{2750}", "title-max"),
        Button::Maximize => (WindowControlArea::Max, "\u{25a1}", "title-max"),
        Button::Close => (WindowControlArea::Close, "\u{2715}", "title-close"),
    };
    let close = button == Button::Close;
    div()
        .id(id)
        .flex_none()
        .w(px(width))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.0))
        .text_color(color)
        .when(close, |d| {
            d.hover(|s| s.bg(rgba(0xe811_23ff)).text_color(rgba(0xffff_ffff)))
        })
        .when(!close, |d| d.hover(move |s| s.bg(hover)))
        .window_control_area(area)
        // On Windows the system handles the press (`HTCLOSE` and so on)
        // and these never run.
        .on_click(cx.listener(move |_, _, window, _| match button {
            Button::Minimize => window.minimize_window(),
            Button::Maximize => window.zoom_window(),
            Button::Close => window.remove_window(),
        }))
        .child(glyph)
}
