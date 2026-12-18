//! One chat message as GPUI elements: a wrapping row of words.
//!
//! The same elements, in the same order, as the egui renderer's
//! `MessageLayout::layout` (and `MessageBuilder` in the C++), minus what
//! isn't ported yet: reply context lines, name paints, tooltips and
//! anything clickable.

use chatterino_core::theme::Theme;
use chatterino_core::{HeaderKind, Message, MessageKind, Word};
use chatterino_providers::badges::{BadgeSource, ExternalBadge};
use chatterino_providers::{Emote, ImageSet};
use chatterino_session::BadgeOptions;
use chatterino_session::emotes::Badges;
use gpui::{AnyElement, Div, FontWeight, Pixels, Rgba, SharedString, div, img, prelude::*, px};

use crate::images::{Images, Loaded, Lookup};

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
    /// "Visible badges".
    pub badges: BadgeOptions,
    /// The window's scale, which picks 1x, 2x or 4x images.
    pub pixels_per_point: f32,
}

/// Where a row's images come from.
pub struct Assets<'a> {
    pub images: &'a mut Images,
    pub badges: &'a Badges,
    /// The split's channel, whose badges its messages use.
    pub channel: &'a str,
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
            badges: BadgeOptions::default(),
            pixels_per_point: 1.0,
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
struct Row<'a, 'b> {
    row: Div,
    /// Numbers the row's images: an animation needs an id to keep its
    /// place between frames.
    next_image: usize,
    style: &'a Style,
    assets: &'a mut Assets<'b>,
}

/// An image, or the space kept for it while it loads.
fn image_box(id: usize, loaded: Option<Loaded>, [width, height]: [f32; 2]) -> Div {
    let holder = div().flex_none().w(px(width)).h(px(height));
    match loaded {
        Some(loaded) => holder.child(img(loaded.image).id(id).size_full()),
        None => holder,
    }
}

impl Row<'_, '_> {
    /// The image of `set` that fits the window's scale, if it has
    /// loaded, and its size on screen. `None` when there is none or it
    /// can't be had.
    fn image(&mut self, set: &ImageSet) -> Option<(Option<Loaded>, [f32; 2])> {
        let image = set.best_for(self.style.pixels_per_point)?;
        let loaded = match self.assets.images.get(&image.url) {
            Lookup::Ready(loaded) => Some(loaded),
            Lookup::Loading => None,
            Lookup::Failed => return None,
        };
        let size = match &loaded {
            Some(loaded) => [loaded.size[0] * image.scale, loaded.size[1] * image.scale],
            None => set.size,
        };
        Some((loaded, size))
    }

    /// `appendTwitchBadges` and the third-party badges after them.
    fn badges(&mut self, msg: &Message) {
        let opts = self.style.badges;
        for badge in msg.badges.iter() {
            if !opts.shows_twitch(&badge.name) {
                continue;
            }
            // appendBadges: a channel's custom FFZ moderator and VIP
            // badges replace Twitch's.
            let custom = match badge.name.as_str() {
                "moderator" if opts.custom_ffz_moderator => Some(BadgeSource::FfzModerator),
                "vip" if opts.custom_ffz_vip => Some(BadgeSource::FfzVip),
                _ => None,
            };
            if let Some(source) = custom
                && let Some(b) = msg.rare.external_badges.iter().find(|b| b.source == source)
            {
                self.external_badge(b);
                continue;
            }
            // A multi-channel split's messages use their own channel's
            // badges.
            let channel = match msg.channel.trim_start_matches('#') {
                from if self.assets.channel.starts_with("/multi:") && !from.is_empty() => from,
                _ => self.assets.channel,
            };
            let Some(image) = self.assets.badges.get(channel, &badge.name, &badge.version) else {
                continue;
            };
            let image = image.clone();
            if let Some((loaded, size)) = self.image(&image.images) {
                let image = self.image_box(loaded, size);
                self.push(image);
            }
        }
        for b in &msg.rare.external_badges {
            if opts.shows_external(b.source) {
                self.external_badge(b);
            }
        }
    }

    fn external_badge(&mut self, badge: &ExternalBadge) {
        let images = match &badge.static_images {
            Some(still) if !self.style.badges.animate_seventv => still,
            _ => &badge.images,
        };
        let Some((loaded, size)) = self.image(images) else {
            return;
        };
        let mut holder = self.image_box(loaded, size);
        if let Some(color) = badge.background {
            holder = holder.bg(theme_color(color));
        }
        self.push(holder);
    }

    /// An emote with its zero-width layers drawn over it, or its name
    /// when it has no images.
    fn emote<'e>(
        &mut self,
        emote: &'e Emote,
        layers: impl Iterator<Item = &'e Emote>,
        color: Rgba,
    ) {
        let mut drawn = Vec::new();
        let mut size = [0.0_f32; 2];
        for set in std::iter::once(&emote.images).chain(layers.map(|layer| &layer.images)) {
            if let Some((loaded, s)) = self.image(set) {
                size = [size[0].max(s[0]), size[1].max(s[1])];
                drawn.push((loaded, s));
            }
        }
        if drawn.is_empty() {
            self.text(&emote.name, color);
            return;
        }
        let mut holder = div().flex_none().relative().w(px(size[0])).h(px(size[1]));
        for (loaded, s) in drawn {
            holder = holder.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(self.image_box(loaded, s)),
            );
        }
        self.push(holder);
    }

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

    fn image_box(&mut self, loaded: Option<Loaded>, size: [f32; 2]) -> Div {
        self.next_image += 1;
        image_box(self.next_image, loaded, size)
    }

    fn push(&mut self, element: Div) {
        let row = std::mem::replace(&mut self.row, div());
        self.row = row.child(element);
    }

    fn words(&mut self, msg: &Message, color: Rgba, link: Rgba) {
        for word in &msg.words {
            self.word(word, &msg.text, color, link);
        }
    }

    /// One word; `text` is what `Span`-like words are ranges of.
    fn word(&mut self, word: &Word, text: &str, color: Rgba, link_color: Rgba) {
        let style = self.style;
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
            Word::Emote { emote, layers, .. } => {
                self.emote(emote, layers.iter().map(|layer| &**layer), color);
            }
            Word::Cheer(cheer) => {
                let emote = if style.badges.animate_emotes {
                    &cheer.tier.animated
                } else {
                    &cheer.tier.still
                };
                if let Some((loaded, size)) = self.image(&emote.images) {
                    let image = self.image_box(loaded, size);
                    self.push(image);
                }
                let color = cheer.tier.color.map_or(color, rgb);
                self.text(&cheer.amount.to_string(), color);
            }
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
pub fn message_row(seq: u64, msg: &Message, style: &Style, assets: &mut Assets<'_>) -> AnyElement {
    // Every element skipped: the message takes no space.
    if style.hides(msg) {
        return div().into_any_element();
    }
    let space = style.font_size * 0.28;
    let mut out = Row {
        row: div()
            .w_full()
            .flex()
            .flex_wrap()
            // Text sits at the bottom of a line an emote makes taller.
            .items_end()
            .gap_x(space)
            .px(px(8.0))
            .py(px(3.0))
            .font_family(style.font.clone())
            .text_size(style.font_size)
            .line_height(style.font_size * 1.3),
        next_image: 0,
        style,
        assets,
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
                Word::Emote { emote, .. } if reward => out.emote(emote, std::iter::empty(), color),
                // Any other header says the emote in words already.
                Word::Emote { .. } => {}
                Word::Mention(mention) if reward => out.bold(&mention.text, color),
                _ => out.word(word, "", color, style.link),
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
                out.word(word, &msg.text, style.system, style.system);
            }
        }
    } else {
        out.badges(msg);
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
            out.words(msg, color, style.link);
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
    row.id(("message", seq)).into_any_element()
}
