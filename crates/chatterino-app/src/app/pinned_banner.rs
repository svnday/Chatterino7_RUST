//! The pinned message banner between a split's header and its messages,
//! and the header button that toggles it.
//!
//! Ported from `widgets/splits/PinnedMessageWidget.cpp`, `SplitBanner.cpp`
//! and `SplitHeader::updatePinButton`.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use chatterino_core::layout::SplitId;
use chatterino_core::logging::format_qt_time;
use chatterino_core::pinned::{NameMode, format_countdown, formatted_user};
use chatterino_helix::PinnedChatMessage;
use chatterino_settings::keys;
use chrono::{DateTime, Local, Utc};
use eframe::egui::{self, Color32, RichText, vec2};

use super::ChatterinoApp;
use super::commands::pin;
use crate::chat_view::theme_color as rgba;

/// `SplitHeader`'s `UNSELECTED_BUTTON_LIGHT` / `_DARK`.
const UNSELECTED_LIGHT: Color32 = Color32::from_rgb(0x42, 0x42, 0x42);
const UNSELECTED_DARK: Color32 = Color32::from_rgb(0xc0, 0xc0, 0xc0);
/// `SplitBanner::MUTED_STYLE`.
const MUTED: Color32 = Color32::from_rgb(0xad, 0xad, 0xb8);
/// `messageMaxHeight_`.
const MESSAGE_MAX_HEIGHT: f32 = 110.0;
/// "Unpin After" durations.
const UNPIN_AFTER: [(&str, Option<i64>); 6] = [
    ("1 minute", Some(60)),
    ("5 minutes", Some(300)),
    ("10 minutes", Some(600)),
    ("20 minutes", Some(1200)),
    ("30 minutes", Some(1800)),
    ("End of stream", None),
];

/// `pinnedMessage-chat.svg` drawn white, so a tint gives its color.
static PIN_ICON: LazyLock<Vec<u8>> = LazyLock::new(|| {
    include_str!("../../../../resources/buttons/pinnedMessage-chat.svg")
        .replace("#424242", "#ffffff")
        .into_bytes()
});

/// What the banner's mod menu asked for.
enum MenuPick {
    Unpin,
    UnpinAfter(Option<i64>),
    Hide,
}

fn parse_time(t: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(t)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// Tells pins apart for [`PinnedBanner::update`]: a new message, a new end
/// time or another moderator refreshes the banner.
fn pin_key(pin: &PinnedChatMessage) -> String {
    format!(
        "{}\n{}\n{}",
        pin.message_id,
        pin.ends_at.as_deref().unwrap_or_default(),
        pin.pinned_by_user_id
    )
}

impl ChatterinoApp {
    fn name_mode(&self) -> NameMode {
        match self
            .session
            .settings
            .get(&keys::USERNAME_DISPLAY_MODE)
            .to_int()
        {
            1 => NameMode::Username,
            2 => NameMode::LocalizedName,
            _ => NameMode::UsernameAndLocalizedName,
        }
    }

    /// Brings a split's banner up to date with its channel's pin
    /// (`PinnedMessageWidget::refresh` and the timers); returns whether it
    /// shows. Call once a frame, before the header.
    pub(super) fn update_pinned_banner(&mut self, split: SplitId, channel: &str) -> bool {
        let now = Instant::now();
        // `tickProgress`: the pin ran out. Wake up for it even while the
        // banner is hidden, so the header button goes away.
        if let Some(end) = self
            .session
            .services
            .pinned(channel)
            .and_then(|p| p.ends_at.as_deref())
            .and_then(parse_time)
        {
            match (end - Utc::now()).to_std() {
                Ok(left) => self.ctx.request_repaint_after(left),
                Err(_) => self.session.services.clear_pinned(channel),
            }
        }
        let key = self.session.services.pinned(channel).map(pin_key);
        let always = self.session.settings.get(&keys::ALWAYS_SHOW_PINNED_MESSAGE);
        let banner = self.pinned_banners.entry(split).or_default();
        let visible = banner.update(key.as_deref(), always, now);
        if let Some(at) = banner.next_change() {
            self.ctx
                .request_repaint_after(at.saturating_duration_since(now));
        }
        visible
    }

    /// `SplitHeader::pinButton_`: shown while the channel has a pin,
    /// accented while the banner shows. Returns whether it was clicked,
    /// which toggles the banner.
    pub(super) fn pin_button_ui(&self, ui: &mut egui::Ui, channel: &str, shown: bool) -> bool {
        if self.session.services.pinned(channel).is_none() {
            return false;
        }
        let tint = if shown {
            rgba(self.theme.accent)
        } else if self.theme.is_light {
            UNSELECTED_LIGHT
        } else {
            UNSELECTED_DARK
        };
        let icon = egui::Image::from_bytes("bytes://pinned-message-chat.svg", PIN_ICON.as_slice())
            .fit_to_exact_size(vec2(16.0, 16.0))
            .tint(tint);
        ui.add(egui::Button::image(icon).frame(false))
            .on_hover_text("Toggle pinned message")
            .clicked()
    }

    /// Draws the banner at the top of `rect` and returns its height; 0
    /// when it doesn't show.
    pub(super) fn pinned_banner_ui(
        &mut self,
        ui: &mut egui::Ui,
        split: SplitId,
        channel: &str,
        rect: egui::Rect,
    ) -> f32 {
        if !self.pinned_banners.get(&split).is_some_and(|b| b.visible()) {
            return 0.0;
        }
        let Some(pin) = self.session.services.pinned(channel).cloned() else {
            return 0.0;
        };
        let is_mod = self
            .session
            .state
            .channel(channel)
            .is_some_and(|c| self.has_mod_rights(c));
        let mode = self.name_mode();
        let colors = self.theme.splits.header;
        // `updateFooter`.
        let mut footer = format!(
            "Sent by {}",
            formatted_user(&pin.sender_user_login, &pin.sender_user_name, mode)
        );
        if self.session.settings.get(&keys::SHOW_TIMESTAMPS)
            && let Some(start) = parse_time(&pin.starts_at)
        {
            footer.push_str(" \u{00B7} ");
            footer.push_str(&format_qt_time(
                start.with_timezone(&Local),
                &self.session.settings.get(&keys::TIMESTAMP_FORMAT),
            ));
        }
        // `tickProgress`.
        let countdown = pin
            .ends_at
            .as_deref()
            .and_then(parse_time)
            .and_then(|end| (end - Utc::now()).to_std().ok())
            .map(|left| {
                self.ctx
                    .request_repaint_after(Duration::from_millis(u64::from(
                        left.subsec_millis().max(1),
                    )));
                format!("\u{23F1} {}", format_countdown(left))
            });

        let mut pick = None;
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .id_salt(("pinned-banner", split)),
        );
        // A short split keeps its input box: the banner stays in `rect`.
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        let frame = egui::Frame::new()
            .fill(rgba(colors.background))
            .inner_margin(egui::Margin::symmetric(8, 6));
        let response = frame.show(&mut child, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 3.0;
            // Header row: "Pinned by <user>" [⋮]
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.label(RichText::new("Pinned by ").size(12.5));
                ui.label(
                    RichText::new(formatted_user(
                        &pin.pinned_by_user_login,
                        &pin.pinned_by_user_name,
                        mode,
                    ))
                    .size(12.5)
                    .strong(),
                );
                if is_mod {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button("⋮", |ui| {
                            if ui.button("Unpin this Message").clicked() {
                                pick = Some(MenuPick::Unpin);
                            }
                            ui.menu_button("Unpin After", |ui| {
                                for (i, (label, secs)) in UNPIN_AFTER.into_iter().enumerate() {
                                    if i + 1 == UNPIN_AFTER.len() {
                                        ui.separator();
                                    }
                                    if ui.button(label).clicked() {
                                        pick = Some(MenuPick::UnpinAfter(secs));
                                    }
                                }
                            });
                            ui.separator();
                            if ui.button("Hide for Yourself").clicked() {
                                pick = Some(MenuPick::Hide);
                            }
                        })
                        .response
                        .on_hover_text("Mod options");
                    });
                }
            });
            // The message, up to `messageMaxHeight_` tall.
            egui::ScrollArea::vertical()
                .id_salt(("pinned-message", split))
                .max_height(MESSAGE_MAX_HEIGHT.min((rect.height() - 60.0).max(14.0)))
                .show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(&pin.message.text).size(14.5)).wrap());
                });
            // Footer: [sender · time] ... [countdown]
            ui.horizontal(|ui| {
                ui.label(RichText::new(&footer).size(12.0).color(MUTED));
                if let Some(countdown) = &countdown {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(countdown).size(12.5).color(MUTED));
                    });
                }
            });
        });
        let banner = response.response.rect;
        // `SplitBanner::paintEvent`'s top border and the bottom border.
        let painter = ui.painter_at(rect);
        let stroke = egui::Stroke::new(1.0, rgba(colors.border));
        painter.hline(banner.x_range(), banner.top() + 0.5, stroke);
        painter.hline(banner.x_range(), banner.bottom() + 0.5, stroke);

        match pick {
            Some(MenuPick::Unpin) => pin::unpin_current(self, channel),
            Some(MenuPick::UnpinAfter(secs)) => pin::update_pinned(self, channel, secs),
            Some(MenuPick::Hide) => {
                if let Some(banner) = self.pinned_banners.get_mut(&split) {
                    banner.hide();
                }
            }
            None => {}
        }
        (banner.height() + 1.0).min(rect.height().max(0.0))
    }
}
