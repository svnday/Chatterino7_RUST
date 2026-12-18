//! One chat message as GPUI elements: a wrapping row of words.
//!
//! The same elements, in the same order, as the egui renderer's
//! `MessageLayout::layout` (and `MessageBuilder` in the C++), minus what
//! isn't ported yet: badge and emote images (emotes show as their
//! names), reply context lines and anything clickable.

use chatterino_core::theme::Theme;
use chatterino_core::{HeaderKind, Message, MessageKind, Word};
use gpui::{Div, FontWeight, Pixels, Rgba, SharedString, div, prelude::*, px};

/// `TimestampElement`'s default format.
const TIMESTAMP_FORMAT: &str = "%-H:%M";

/// The colors and sizes messages are drawn with.
#[derive(Clone)]
pub struct Style {
    pub text: Rgba,
    pub system: Rgba,
    pub link: Rgba,
    pub font: SharedString,
    pub font_size: Pixels,
    /// The "show header" settings for announcements, subs and watch
    /// streaks.
    pub announcement_header: bool,
    pub subscription_header: bool,
    pub watch_streak_header: bool,
    /// `showHeaderTimestamps`.
    pub header_timestamps: bool,
    /// Messages drawn as nothing (`MessageLayout::actuallyLayout`):
    /// timed out or deleted ones, moderation lines, restricted users'.
    pub hide_moderated: bool,
    pub hide_moderation_actions: bool,
    pub hide_restricted: bool,
}

impl Style {
    pub fn new(theme: &Theme, font: &str, font_size: f32) -> Self {
        let colors = &theme.messages.text_colors;
        Self {
            text: theme_color(colors.regular),
            system: theme_color(colors.system),
            link: theme_color(colors.link),
            font: SharedString::from(font.to_owned()),
            font_size: px(font_size),
            announcement_header: true,
            subscription_header: true,
            watch_streak_header: true,
            header_timestamps: false,
            hide_moderated: false,
            hide_moderation_actions: false,
            hide_restricted: false,
        }
    }

    fn hides(&self, msg: &Message) -> bool {
        (self.hide_moderated && msg.disabled)
            || (self.hide_moderation_actions && msg.moderation_action)
            || (self.hide_restricted && msg.traits.restricted)
    }

    fn shows_header(&self, kind: HeaderKind) -> bool {
        match kind {
            HeaderKind::Announcement => self.announcement_header,
            HeaderKind::Subscription => self.subscription_header,
            HeaderKind::WatchStreak => self.watch_streak_header,
            HeaderKind::AbnormalNonce | HeaderKind::ChannelPointReward => true,
        }
    }
}

pub fn theme_color([r, g, b, a]: chatterino_core::theme::Rgba) -> Rgba {
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: f32::from(a) / 255.0,
    }
}

fn rgb([r, g, b]: chatterino_core::Rgb) -> Rgba {
    theme_color([r, g, b, 255])
}

/// The words of a message, in the order they are laid out.
struct Row {
    row: Div,
}

impl Row {
    fn text(&mut self, text: &str, color: Rgba) {
        self.styled(text, color, false);
    }

    fn bold(&mut self, text: &str, color: Rgba) {
        self.styled(text, color, true);
    }

    fn styled(&mut self, text: &str, color: Rgba, bold: bool) {
        if text.is_empty() {
            return;
        }
        let mut word = div()
            .flex_none()
            .max_w_full()
            .overflow_hidden()
            .text_color(color)
            .child(SharedString::from(text.to_owned()));
        if bold {
            word = word.font_weight(FontWeight::BOLD);
        }
        self.push(word);
    }

    /// `LinebreakElement`: what follows starts a new line.
    fn line_break(&mut self) {
        self.push(div().w_full().h_0());
    }

    fn push(&mut self, element: Div) {
        let row = std::mem::replace(&mut self.row, div());
        self.row = row.child(element);
    }

    fn words(&mut self, msg: &Message, color: Rgba, link: Rgba, style: &Style) {
        for word in &msg.words {
            self.word(word, &msg.text, color, link, style);
        }
    }

    /// One word; `text` is what `Span`-like words are ranges of.
    fn word(&mut self, word: &Word, text: &str, color: Rgba, link_color: Rgba, style: &Style) {
        match word {
            Word::Span { .. } | Word::Text(_) => {
                for text in word.plain_words(text) {
                    self.text(text, color);
                }
            }
            Word::Styled { start, end, .. } => {
                let text = text.get(*start as usize..*end as usize).unwrap_or("");
                for text in text.split_whitespace() {
                    self.text(text, color);
                }
            }
            Word::Link(_) | Word::LinkSpan { .. } => {
                if let Some(link) = word.link(text) {
                    let text = format!("{}{}{}", link.prefix, link.lowercase, link.suffix);
                    self.text(&text, link_color);
                }
            }
            Word::ChannelLink { .. } => {
                if let Some((text, _)) = word.channel_link(text) {
                    self.text(text, link_color);
                }
            }
            // Images aren't ported yet: the emote's name stands in.
            Word::Emote { emote, .. } => self.text(&emote.name, color),
            Word::Cheer(cheer) => self.text(&cheer.amount.to_string(), color),
            Word::Mention(mention) => {
                let color = match mention.color {
                    Some(color) => rgb(color),
                    None if mention.text_fallback => style.text,
                    None => style.system,
                };
                self.bold(&mention.text, color);
            }
            Word::Button(button) => self.bold(&button.text, rgb(button.color)),
            Word::LineBreak => self.line_break(),
            // Only shown where several channels meet, such as /mentions.
            Word::ChannelName(_) => {}
            Word::Timestamp(time) => {
                self.text(&time.format(TIMESTAMP_FORMAT).to_string(), style.system);
            }
        }
    }
}

/// A message as one row that wraps at the width it is given.
pub fn message_row(msg: &Message, style: &Style) -> Div {
    // Every element skipped: the message takes no space.
    if style.hides(msg) {
        return div();
    }
    let space = style.font_size * 0.28;
    let mut out = Row {
        row: div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_start()
            .gap_x(space)
            .px(px(8.0))
            .py(px(3.0))
            .font_family(style.font.clone())
            .text_size(style.font_size)
            .line_height(style.font_size * 1.3),
    };
    // The sub, announcement or watch streak header and its line break.
    if let Some(header) = &msg.rare.header
        && style.shows_header(header.kind)
    {
        let reward = header.kind == HeaderKind::ChannelPointReward;
        let abnormal = header.kind == HeaderKind::AbnormalNonce;
        if style.header_timestamps || reward || abnormal {
            out.text(&msg.time.format(TIMESTAMP_FORMAT).to_string(), style.system);
        }
        for (i, word) in header.words.iter().enumerate() {
            // A redemption is text-colored, as is an abnormal nonce
            // after its "Abnormal nonce:" label.
            let color = if reward || (abnormal && i > 0) {
                style.text
            } else {
                style.system
            };
            match word {
                // A reward's image; its title is the next word.
                Word::Emote { .. } => {}
                Word::Mention(mention) if reward => out.bold(&mention.text, color),
                _ => out.word(word, "", color, style.link, style),
            }
        }
        // A redemption without a chat message is just its header.
        if !msg.is_redemption_line() {
            out.line_break();
        }
    }
    if !msg.is_redemption_line() {
        out.text(&msg.time.format(TIMESTAMP_FORMAT).to_string(), style.system);
    }
    if msg.kind == MessageKind::System {
        // System lines are one color, links included, and have no emotes.
        for word in &msg.words {
            if !matches!(word, Word::Emote { .. }) {
                out.word(word, &msg.text, style.system, style.system, style);
            }
        }
    } else {
        let name_color = rgb(msg.name_color);
        if let Some(to) = &msg.rare.whisper_to {
            out.bold(&msg.sender.display_name, name_color);
            out.text("->", style.system);
            out.bold(&format!("{to}:"), style.text);
        } else if msg.is_action {
            out.bold(&msg.sender.display_name, name_color);
        } else {
            out.bold(&format!("{}:", msg.sender.display_name), name_color);
        }
        if msg.deleted {
            out.text("<message deleted>", style.text);
        } else {
            let color = if msg.is_action {
                name_color
            } else {
                style.text
            };
            out.words(msg, color, style.link, style);
        }
    }
    let mut row = out.row;
    if msg.highlighted
        && let Some(color) = msg.rare.highlight_color
    {
        row = row.bg(theme_color([color.r, color.g, color.b, color.a]));
    }
    // Timed out and similar messages are dimmed.
    if msg.disabled {
        row = row.opacity(0.5);
    }
    row
}
