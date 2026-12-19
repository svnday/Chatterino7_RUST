//! The pinned message banner between a split's header and its messages
//! (`PinnedMessageWidget`), the header's pin button that toggles it, and
//! the banner's mod menu. When it shows and what it says comes from
//! `chatterino_session::pinned`.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use chatterino_core::layout::{Split, SplitId};
use chatterino_core::theme::Rgba;
use chatterino_session::commands::pin;
use chatterino_session::pinned::{PinMenuPick, banner_text};
use chatterino_session::split_menu::split_channel_name;
use gpui::{
    AnyElement, Context, Div, FontWeight, Image, ImageFormat, SharedString, div, img, prelude::*,
    px,
};

use super::ChatWindow;
use super::header::text_tooltip;
use crate::message::theme_color;

/// `SplitHeader`'s `UNSELECTED_BUTTON_LIGHT` / `_DARK`.
const UNSELECTED_LIGHT: Rgba = [0x42, 0x42, 0x42, 0xff];
const UNSELECTED_DARK: Rgba = [0xc0, 0xc0, 0xc0, 0xff];
/// `SplitBanner::MUTED_STYLE`.
const MUTED: u32 = 0xadadb8;
/// `messageMaxHeight_`.
const MESSAGE_MAX_HEIGHT: f32 = 110.0;

/// `pinnedMessage-chat.svg` in each color it was drawn in.
static PIN_ICONS: LazyLock<Mutex<HashMap<Rgba, Arc<Image>>>> = LazyLock::new(Mutex::default);

fn pin_icon(color: Rgba) -> Arc<Image> {
    let mut icons = PIN_ICONS.lock().unwrap_or_else(|e| e.into_inner());
    icons
        .entry(color)
        .or_insert_with(|| {
            let [r, g, b, _] = color;
            let svg = include_str!("../../../../resources/buttons/pinnedMessage-chat.svg")
                .replace("#424242", &format!("#{r:02x}{g:02x}{b:02x}"));
            Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
        })
        .clone()
}

impl ChatWindow {
    /// Brings the shown splits' banners up to date with their channels'
    /// pins. Called every tick.
    pub(super) fn update_pinned_banners(&mut self) {
        let Some(main) = self.session.layout.main_index() else {
            return;
        };
        let selected = self.selected_tab();
        let Some(tab) = self.session.layout.windows[main].tabs.get(selected) else {
            return;
        };
        let shown: Vec<(SplitId, String)> = tab
            .splits
            .splits()
            .into_iter()
            .filter_map(|split| Some((split.id, split_channel_name(split)?)))
            .collect();
        for (id, channel) in shown {
            let banner = self.pinned_banners.entry(id).or_default();
            self.session.update_pinned_banner(banner, &channel);
        }
    }

    fn banner_visible(&self, split: SplitId) -> bool {
        self.pinned_banners.get(&split).is_some_and(|b| b.visible())
    }

    /// `SplitHeader::pinButton_`: shown while the channel has a pin,
    /// accented while the banner shows; a click toggles the banner.
    pub(super) fn pin_button(&self, split: &Split, cx: &mut Context<Self>) -> Option<AnyElement> {
        let channel = split_channel_name(split)?;
        self.session.services.pinned(&channel)?;
        let split_id = split.id;
        let color = if self.banner_visible(split_id) {
            self.theme.accent
        } else if self.theme.is_light {
            UNSELECTED_LIGHT
        } else {
            UNSELECTED_DARK
        };
        let hover = theme_color(self.theme.splits.header.border);
        Some(
            div()
                .id(("pin-button", split_id))
                .occlude()
                .flex_none()
                .size(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.0))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .tooltip(|_, cx| text_tooltip("Toggle pinned message".into(), cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(banner) = this.pinned_banners.get_mut(&split_id) {
                        banner.toggle();
                    }
                    cx.notify();
                }))
                .child(img(pin_icon(color)).size(px(16.0)))
                .into_any_element(),
        )
    }

    /// The banner under the header, while it shows.
    pub(super) fn pinned_banner(&self, split: &Split, cx: &mut Context<Self>) -> Option<Div> {
        if !self.banner_visible(split.id) {
            return None;
        }
        let channel = split_channel_name(split)?;
        let pin = self.session.services.pinned(&channel)?;
        let is_mod = self
            .session
            .state
            .channel(&channel)
            .is_some_and(|c| self.session.has_mod_rights(c));
        let text = banner_text(pin, &self.session.settings);
        let colors = self.theme.splits.header;
        let split_id = split.id;
        let hover = theme_color(colors.border);
        let menu = is_mod.then(|| {
            div()
                .id(("pin-menu", split_id))
                .flex_none()
                .px(px(6.0))
                .rounded(px(3.0))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .tooltip(|_, cx| text_tooltip("Mod options".into(), cx))
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    this.open_pin_menu(split_id, event.position(), cx);
                }))
                .child("⋮")
        });
        let title = div()
            .flex()
            .items_center()
            .text_size(px(12.5))
            .child("Pinned by ")
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(SharedString::from(text.pinned_by)),
            )
            .child(div().flex_1())
            .children(menu);
        let message = div()
            .id(("pin-message", split_id))
            .max_h(px(MESSAGE_MAX_HEIGHT))
            .overflow_y_scroll()
            .text_size(px(14.5))
            .child(SharedString::from(text.message));
        let footer = div()
            .flex()
            .text_size(px(12.0))
            .text_color(gpui::rgb(MUTED))
            .child(SharedString::from(text.footer))
            .child(div().flex_1())
            .children(text.countdown.map(SharedString::from));
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .px(px(8.0))
                .py(px(6.0))
                .font_family(self.style.font.clone())
                .line_height(gpui::relative(1.3))
                .text_color(theme_color(colors.text))
                .bg(theme_color(colors.background))
                // `SplitBanner::paintEvent`'s top border and the bottom one.
                .border_t_1()
                .border_b_1()
                .border_color(theme_color(colors.border))
                .child(title)
                .child(message)
                .child(footer),
        )
    }

    /// What was picked in the banner's mod menu.
    pub(super) fn pin_menu_picked(
        &mut self,
        split: SplitId,
        pick: PinMenuPick,
        cx: &mut Context<Self>,
    ) {
        let Some(channel) = self.split_by_id(split).and_then(split_channel_name) else {
            return;
        };
        match pick {
            PinMenuPick::Unpin => pin::unpin_current(self, &channel),
            PinMenuPick::UnpinAfter(secs) => pin::update_pinned(self, &channel, secs),
            PinMenuPick::Hide => {
                if let Some(banner) = self.pinned_banners.get_mut(&split) {
                    banner.hide();
                }
            }
        }
        cx.notify();
    }
}
