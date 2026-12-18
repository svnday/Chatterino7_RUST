//! A split's header (`SplitHeader`): its title with the live status, its
//! buttons, and the main menu on "⋮" or a right click.

use chatterino_core::layout::Split;
use chatterino_core::split_header::{HeaderSettings, header_text};
use chatterino_core::split_menu::MenuAction;
use chatterino_session::split_menu::split_channel_name;
use chatterino_session::streamer_mode;
use chatterino_settings::keys;
use gpui::{App, Context, Div, MouseButton, SharedString, Window, div, prelude::*, px};

use super::manage::PromptKind;
use super::{ChatWindow, HEADER_HEIGHT};
use crate::message::theme_color;

impl ChatWindow {
    /// `SplitHeader::updateChannelText`: the title and its tooltip.
    fn header_title(&self, split: &Split) -> (String, String) {
        let s = &self.session.settings;
        let channel = split_channel_name(split).and_then(|c| self.session.state.channel(&c));
        let (title, tooltip) = match channel {
            None => ("<empty>".to_owned(), String::new()),
            Some(channel) if channel.is_special() => (super::split_title(split), String::new()),
            Some(channel) => header_text(
                channel,
                HeaderSettings {
                    uptime: s.get(&keys::HEADER_UPTIME),
                    viewer_count: s.get(&keys::HEADER_VIEWER_COUNT),
                    game: s.get(&keys::HEADER_GAME),
                    stream_title: s.get(&keys::HEADER_STREAM_TITLE),
                    hide_viewer_count_and_duration: streamer_mode::hides(
                        s,
                        &keys::STREAMER_MODE_HIDE_VIEWER_COUNT_AND_DURATION,
                    ),
                },
            ),
        };
        // " - filtered" when the split has filters.
        let title = if !split.filters.is_empty() {
            format!("{title} - filtered")
        } else {
            title
        };
        (title, tooltip)
    }

    pub(super) fn split_header(&self, split: &Split, cx: &mut Context<Self>) -> Div {
        let colors = &self.theme.splits.header;
        // `SplitHeader::paintEvent`: the focused split's header stands out.
        let focused = self.focus_split == Some(split.id);
        let (background, border, text) = if focused {
            (
                colors.focused_background,
                colors.focused_border,
                colors.focused_text,
            )
        } else {
            (colors.background, colors.border, colors.text)
        };
        let split_id = split.id;
        let hover = theme_color(colors.border);
        let button = |name: &'static str, label: &'static str| {
            div()
                .id((name, split_id))
                .flex_none()
                .px(px(7.0))
                .rounded(px(3.0))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .child(label)
        };
        let (title, tooltip) = self.header_title(split);
        let tooltip = SharedString::from(tooltip);
        div()
            .h(px(HEADER_HEIGHT))
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .text_size(px(12.0))
            .bg(theme_color(background))
            .border_1()
            .border_color(theme_color(border))
            .text_color(theme_color(text))
            // As wide as the buttons on the right, to center the title.
            .child(div().flex_none().w(px(66.0)))
            .child(
                div()
                    .id(("split-title", split_id))
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    // `SplitHeader::mouseDoubleClickEvent`: change the channel.
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                        if event.click_count() >= 2 {
                            this.open_prompt(PromptKind::ChangeChannel(split_id), cx);
                        }
                    }))
                    // `SplitHeader::mousePressEvent`: a click focuses the
                    // split.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.focus_split = Some(split_id);
                            this.focus_input = true;
                            cx.notify();
                        }),
                    )
                    // A right click opens the main menu.
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                            this.open_split_menu(split_id, event.position, cx);
                        }),
                    )
                    // `SplitHeader::mousePressEvent`: a middle click opens
                    // the stream.
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, _, cx| {
                            this.split_menu_action(split_id, MenuAction::OpenInBrowser, cx);
                        }),
                    )
                    .when(!tooltip.is_empty(), |title| {
                        title.tooltip(move |_, cx| text_tooltip(tooltip.clone(), cx))
                    })
                    .child(SharedString::from(title)),
            )
            .child(button("split-menu-button", "⋮").on_click(cx.listener(
                move |this, event: &gpui::ClickEvent, _, cx| {
                    this.open_split_menu(split_id, event.position(), cx);
                },
            )))
            .child(
                button("add-split", "+").on_click(cx.listener(move |this, _, _, cx| {
                    this.open_prompt(PromptKind::AddSplit(Some(split_id)), cx);
                })),
            )
            .child(
                button("close-split", "×")
                    .on_click(cx.listener(move |this, _, _, cx| this.close_split(split_id, cx))),
            )
    }
}

/// A plain text tooltip.
struct TextTooltip(SharedString);

impl Render for TextTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(360.0))
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(3.0))
            .bg(gpui::rgb(0x1e1e1e))
            .border_1()
            .border_color(gpui::rgb(0x505050))
            .text_size(px(12.0))
            .text_color(gpui::rgb(0xe0e0e0))
            .children(
                self.0
                    .lines()
                    .map(|line| {
                        div()
                            .min_h(px(14.0))
                            .child(SharedString::from(line.to_owned()))
                    })
                    .collect::<Vec<_>>(),
            )
    }
}

pub(super) fn text_tooltip(text: SharedString, cx: &mut App) -> gpui::AnyView {
    cx.new(|_| TextTooltip(text)).into()
}
