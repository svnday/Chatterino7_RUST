//! Draws a channel's messages with emote and badge images.
//!
//! Ported from `messages/layouts/MessageLayoutContainer.cpp`: elements flow
//! left to right and wrap; each line is as tall as its tallest element and
//! elements sit on the line's bottom; emotes count 4 px less toward the
//! line height ("compact emotes") and hang 2 px lower; messages have 8 px
//! side and 4 px top/bottom margins.
//!
//! Only messages in view are painted. Layouts are cached per message and
//! redone when the width, the screen scale, or a loaded image changes.
//!
//! Clicks follow `ChannelView::handleMouseClick` and `handleLinkClick`:
//! left or middle click opens a link or a user's card; right click on a
//! username mentions them or replies (`usernameRightClickBehavior`),
//! anywhere else opens the message context menu
//! (`ChannelView::addContextMenuItems`).
//!
//! Replies get a "Replying to @user: ..." line above them
//! (`MessageBuilder::parseThread`, `ReplyCurveElement`,
//! `SingleLineTextElement`) and, with `showReplyButton`, a reply button.

use std::collections::HashMap;
use std::sync::Arc;

use chatterino_core::highlights::Rgba;
use chatterino_core::theme::{Rgba as ThemeRgba, Theme};
use chatterino_core::threads::{self, Reply};
use chatterino_core::{
    AUTOMOD_CHANNEL, Channel, MENTIONS_CHANNEL, Message, MessageKind, Rgb, Word, WordAction,
};
use chatterino_providers::{Emote, ImageSet};
use chatterino_settings::enums::{KeyboardModifier, UsernameRightClickBehavior};
use eframe::egui::{self, Color32, FontId, Galley, Pos2, Rect, Sense, Vec2, pos2, vec2};

use crate::emotes::Badges;
use crate::fonts::{FontStyle, Fonts};
use crate::images::ImageStore;

/// The `timestampFormat` setting's default, Qt `h:mm`: 24-hour, no leading
/// zero on the hour.
const TIMESTAMP_FORMAT: &str = "%-H:%M";
const MARGIN_X: f32 = 8.0;
const MARGIN_Y: f32 = 4.0;
const COMPACT_EMOTES_OFFSET: f32 = 4.0;
/// Stale layouts redone per frame outside the visible area.
const RELAYOUT_BUDGET: usize = 50;

enum Item {
    Text {
        pos: Pos2,
        galley: Arc<Galley>,
        link: Option<ElementLink>,
    },
    /// `ReplyCurveLayoutElement`: the curve in front of a reply's context.
    Curve { rect: Rect },
    /// An emote or badge; several URLs for zero-width layers.
    Image {
        rect: Rect,
        layers: Vec<(String, Vec2)>,
        tooltip: Tooltip,
        dim: bool,
        /// Its images and page, for the context menu; one per emote of a
        /// layered emote.
        menu: Vec<ImageMenu>,
    },
}

impl Item {
    fn rect(&self) -> Rect {
        match self {
            Item::Text { pos, galley, .. } => Rect::from_min_size(*pos, galley.size()),
            Item::Image { rect, .. } | Item::Curve { rect } => *rect,
        }
    }
}

/// What clicking an element does (`Link` in `MessageElement.hpp`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElementLink {
    Url(String),
    /// Opens the user's card; the value is their name.
    UserInfo(String),
    /// A whisper's sender: opens their card, right click starts `/w name `.
    UserWhisper(String),
    /// `Link::AutoModAllow` / `Link::AutoModDeny` with the message ID.
    AutoMod {
        allow: bool,
        id: String,
    },
    /// `Link::ViewThread` with the thread's root message id.
    ViewThread(String),
    /// `Link::ReplyToMessage` with the message id.
    ReplyToMessage(String),
}

/// An emote's or badge's images for "Open" and "Copy" in the context menu
/// (`addEmoteContextMenuItems`).
#[derive(Debug, Clone, PartialEq)]
struct ImageMenu {
    /// Set for each emote of a layered emote, which gets its own submenu.
    name: Option<String>,
    /// "emote" or "badge".
    kind: &'static str,
    /// The 1x, 2x and 3x image URLs that exist.
    urls: Vec<String>,
    home_page: Option<String>,
}

impl ImageMenu {
    fn new(
        name: Option<String>,
        kind: &'static str,
        set: &ImageSet,
        home_page: Option<String>,
    ) -> Self {
        Self {
            name,
            kind,
            urls: set.images.iter().flatten().map(|i| i.url.clone()).collect(),
            home_page,
        }
    }

    fn emote(name: Option<String>, emote: &Emote) -> Self {
        Self::new(name, "emote", &emote.images, emote.home_page.clone())
    }
}

/// Something the chat view asks the rest of the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatAction {
    /// Open a user's card (`ChannelView::showUserInfoPopup`).
    OpenUserCard { user: String, channel: String },
    /// Right click on a username: add `@user` to the input.
    Mention(String),
    /// Right click on a whisper's sender: add `/w user ` to the input.
    Whisper(String),
    /// "Open in new split" / "Open in new tab" on a Twitch channel link.
    OpenChannel { name: String, new_tab: bool },
    /// AutoMod's Allow or Deny (`TwitchAccount::autoModAllow/Deny`).
    AutoMod {
        allow: bool,
        id: String,
        channel: String,
    },
    /// Start replying to a message (`ChannelView::setInputReply`), by id;
    /// it may be a thread root that is only kept by its thread.
    Reply { message_id: String },
    /// Open a reply thread (`ChannelView::showReplyThreadPopup`).
    ViewThread { root_id: String },
}

/// How a view shows replies, from the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplyViewOptions {
    /// `/appearance/hideReplyContext`.
    pub hide_reply_context: bool,
    /// `/appearance/showReplyButton`.
    pub show_reply_button: bool,
    /// `usernameRightClickBehavior`, `usernameRightClickBehaviorWithModifier`
    /// and `usernameRightClickModifier`.
    pub right_click: UsernameRightClickBehavior,
    pub right_click_with_modifier: UsernameRightClickBehavior,
    pub right_click_modifier: KeyboardModifier,
}

impl Default for ReplyViewOptions {
    fn default() -> Self {
        Self {
            hide_reply_context: false,
            show_reply_button: false,
            right_click: UsernameRightClickBehavior::Mention,
            right_click_with_modifier: UsernameRightClickBehavior::Reply,
            right_click_modifier: KeyboardModifier::Shift,
        }
    }
}

/// The element a context menu was opened on.
#[derive(Debug, Clone)]
struct MenuTarget {
    seq: u64,
    link: Option<ElementLink>,
    images: Vec<ImageMenu>,
    /// Shift was held: also offer "Copy message ID".
    shift: bool,
}

/// What hovering an emote or badge shows: for each entry, an image (URL)
/// and text, like Chatterino's `TooltipWidget` entries.
type Tooltip = Vec<(Option<String>, String)>;

struct Layout {
    /// What it was laid out for; redone when this changes.
    key: (u32, u64),
    /// The message's `disabled` and `deleted` flags, which can change
    /// after it arrives (timeouts, deletions).
    state: (bool, bool),
    height: f32,
    /// The highlight color blended over the background, if any.
    highlight: Option<Color32>,
    items: Vec<Item>,
}

/// The theme's message colors (`MessageColors::applyTheme`).
#[derive(Clone, Copy)]
struct Colors {
    text: Color32,
    system: Color32,
    link: Color32,
    /// Drawn over disabled (timed out) messages (`MessageLayout::paint`).
    disabled: Color32,
    background: Color32,
}

impl Colors {
    fn from_theme(theme: &Theme) -> Self {
        let rgba = theme_color;
        let m = &theme.messages;
        Self {
            text: rgba(m.text_colors.regular),
            system: rgba(m.text_colors.system),
            link: rgba(m.text_colors.link),
            disabled: rgba(m.disabled),
            background: rgba(m.backgrounds.regular),
        }
    }
}

/// Which messages a view shows, and a hash that changes when the answer
/// may change (`ChannelView::shouldIncludeMessage`).
pub type MessageFilter<'a> = (&'a dyn Fn(&Message) -> bool, u64);

/// Per-channel layout caches.
pub struct ChatView {
    /// Laid-out messages by split, then by message seq.
    splits: HashMap<u64, HashMap<u64, Layout>>,
    /// Per split, the first message seq still shown after `/clearmessages`.
    cleared_before: HashMap<u64, u64>,
    /// Per split, channel filter results by message seq, and the filter
    /// generation they were computed for.
    filtered: HashMap<u64, (u64, HashMap<u64, bool>)>,
    menu: Option<MenuTarget>,
    /// `fadeMessageHistory`: draw history from recent-messages faded.
    pub fade_history: bool,
    /// `colorUsernames` and `boldUsernames`.
    pub color_usernames: bool,
    pub bold_usernames: bool,
    /// A search popup's view (`ChannelView::Context::Search`): its channel
    /// never ignores highlights, and with several channels (`Some(true)`)
    /// messages show their channel name.
    pub search: Option<bool>,
    /// A reply thread popup's view (`ChannelView::Context::ReplyThread`):
    /// no reply context lines, reply buttons or reply menu entries.
    pub thread_view: bool,
    replies: ReplyViewOptions,
    colors: Colors,
    fonts: ChatFonts,
}

/// The fonts messages use (`FontStyle::ChatMedium` and friends).
#[derive(Clone)]
struct ChatFonts {
    medium: FontId,
    /// `ChatMediumSmall`, for reply contexts.
    small: FontId,
    bold: FontId,
    timestamp: FontId,
}

impl ChatFonts {
    fn new(fonts: &Fonts) -> Self {
        Self {
            medium: fonts.font(FontStyle::ChatMedium),
            small: fonts.font(FontStyle::ChatMediumSmall),
            bold: fonts.font(FontStyle::ChatMediumBold),
            timestamp: fonts.font(FontStyle::TimestampMedium),
        }
    }
}

impl Default for ChatView {
    fn default() -> Self {
        Self {
            splits: HashMap::new(),
            cleared_before: HashMap::new(),
            search: None,
            thread_view: false,
            replies: ReplyViewOptions::default(),
            filtered: HashMap::new(),
            menu: None,
            fade_history: false,
            color_usernames: true,
            bold_usernames: true,
            colors: Colors::from_theme(&Theme::default()),
            fonts: ChatFonts {
                medium: FontId::proportional(13.0),
                small: FontId::proportional(10.4),
                bold: FontId::proportional(13.0),
                timestamp: FontId::proportional(13.0),
            },
        }
    }
}

impl ChatView {
    /// Uses a new theme's colors, laying every message out again.
    /// Uses new fonts, laying every message out again.
    pub fn set_fonts(&mut self, fonts: Fonts) {
        self.fonts = ChatFonts::new(&fonts);
        self.splits.clear();
    }

    /// Uses new reply settings, laying messages out again if they change
    /// how messages look.
    pub fn set_reply_options(&mut self, options: ReplyViewOptions) {
        let relayout = (options.hide_reply_context, options.show_reply_button)
            != (
                self.replies.hide_reply_context,
                self.replies.show_reply_button,
            );
        self.replies = options;
        if relayout {
            self.splits.clear();
        }
    }

    /// `ChannelView::canReplyToMessages`: not in reply thread or search
    /// popups, nor in `/whispers`, `/mentions` and other special channels.
    fn can_reply(&self, channel: &Channel) -> bool {
        !self.thread_view && self.search.is_none() && !channel.is_special()
    }

    pub fn set_theme(&mut self, theme: &Theme) {
        self.colors = Colors::from_theme(theme);
        self.splits.clear();
    }

    /// Forgets the layouts of splits that were closed.
    pub fn retain(&mut self, splits: &std::collections::HashSet<u64>) {
        self.splits.retain(|id, _| splits.contains(id));
        self.cleared_before.retain(|id, _| splits.contains(id));
        self.filtered.retain(|id, _| splits.contains(id));
    }

    /// Hides the messages a split shows now; new ones still appear
    /// (`ChannelView::clearMessages`).
    pub fn clear_messages(&mut self, split: u64, channel: &Channel) {
        let next = channel.messages.back().map_or(0, |m| m.seq + 1);
        self.cleared_before.insert(split, next);
        if let Some(cache) = self.splits.get_mut(&split) {
            cache.clear();
        }
    }

    /// Draws the channel and returns what the user asked for by clicking.
    /// `filter` is the split's channel filters
    /// (`ChannelView::shouldIncludeMessage`) and a generation that changes
    /// whenever the filters do.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        split: u64,
        channel: &Channel,
        images: &mut ImageStore,
        badges: &Badges,
        badge_generation: u64,
        filter: Option<MessageFilter<'_>>,
    ) -> Vec<ChatAction> {
        let mut actions = Vec::new();
        let can_reply = self.can_reply(channel);
        let replies = self.replies;
        let menu = &mut self.menu;
        let cleared_before = self.cleared_before.get(&split).copied().unwrap_or(0);
        let skip = channel.messages.partition_point(|m| m.seq < cleared_before);
        let all = channel.messages.range(skip..);
        let messages: Vec<&Message> = match filter {
            None => {
                self.filtered.remove(&split);
                all.collect()
            }
            Some((include, generation)) => {
                let (seen, results) = self.filtered.entry(split).or_default();
                if *seen != generation {
                    *seen = generation;
                    results.clear();
                }
                if let Some(first) = channel.messages.front() {
                    results.retain(|seq, _| *seq >= first.seq);
                }
                all.filter(|m| *results.entry(m.seq).or_insert_with(|| include(m)))
                    .collect()
            }
        };
        let messages = messages.into_iter();
        let colors = self.colors;
        let fonts = self.fonts.clone();
        let cache = self.splits.entry(split).or_default();
        // Forget messages that scrolled out of the history.
        if let Some(first) = channel.messages.front() {
            cache.retain(|seq, _| *seq >= first.seq);
        }

        egui::ScrollArea::vertical()
            .id_salt(("chat", split))
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show_viewport(ui, |ui, viewport| {
                let width = ui.available_width();
                let ppp = ui.ctx().pixels_per_point();
                let key = (
                    (width * 4.0) as u32 ^ (((ppp * 100.0) as u32) << 20),
                    images.generation.wrapping_add(badge_generation << 32),
                );
                let mut ctx = LayoutCtx {
                    ui,
                    images,
                    badges,
                    channel: &channel.name,
                    // Channel::shouldIgnoreHighlights
                    ignore_highlights: self.search.is_none() && channel.is_special(),
                    // ChannelView: MessageElementFlag::ChannelName
                    show_channel_name: self.search.unwrap_or(
                        channel.name == MENTIONS_CHANNEL || channel.name == AUTOMOD_CHANNEL,
                    ),
                    color_usernames: self.color_usernames,
                    bold_usernames: self.bold_usernames,
                    // ChannelView::getFlags: no RepliedMessage in reply
                    // threads or with hideReplyContext; no ReplyButton
                    // where replying isn't possible.
                    reply_context: !self.thread_view && !self.replies.hide_reply_context,
                    reply_button: self.replies.show_reply_button && can_reply,
                    colors,
                    fonts,
                    width,
                    ppp,
                };

                // Lay out what's missing and what's in view; other stale
                // layouts keep their old height for a few frames.
                let mut budget = RELAYOUT_BUDGET;
                let mut top = 0.0;
                let mut tops = Vec::with_capacity(messages.len());
                for msg in messages.clone() {
                    let redo = match cache.get(&msg.seq) {
                        None => true,
                        // A timeout or deletion changes how it looks right away.
                        Some(l) if l.state != (msg.disabled, msg.deleted) => true,
                        Some(l) if l.key != key => {
                            let visible = top <= viewport.max.y + 200.0
                                && top + l.height >= viewport.min.y - 200.0;
                            if visible {
                                true
                            } else if budget > 0 {
                                budget -= 1;
                                true
                            } else {
                                false
                            }
                        }
                        Some(_) => false,
                    };
                    if redo {
                        let layout = ctx.layout(msg, key);
                        cache.insert(msg.seq, layout);
                    }
                    tops.push(top);
                    top += cache[&msg.seq].height;
                }
                if budget == 0 {
                    ctx.ui.ctx().request_repaint();
                }

                let (rect, response) = ctx.ui.allocate_exact_size(vec2(width, top), Sense::click());
                let painter = ctx.ui.painter_at(ctx.ui.clip_rect());
                painter.rect_filled(
                    viewport.translate(rect.min.to_vec2()),
                    0.0,
                    colors.background,
                );
                let time = ctx.ui.input(|i| i.time);
                let hover = response.hover_pos();
                let mut tooltip = None;
                let mut animated = false;
                // The message and element under the pointer.
                let mut hovered: Option<(u64, Option<&Item>)> = None;

                let fade_history = self.fade_history;
                for (msg, msg_top) in messages.zip(tops) {
                    let layout = &cache[&msg.seq];
                    if msg_top + layout.height < viewport.min.y || msg_top > viewport.max.y {
                        continue;
                    }
                    let origin = rect.min + vec2(0.0, msg_top);
                    if let Some(p) = hover
                        && p.y >= origin.y
                        && p.y < origin.y + layout.height
                    {
                        let item = layout
                            .items
                            .iter()
                            .find(|i| i.rect().translate(origin.to_vec2()).contains(p));
                        hovered = Some((msg.seq, item));
                    }
                    if let Some(color) = layout.highlight {
                        // blendColors: the highlight's alpha over the background.
                        painter.rect_filled(
                            Rect::from_min_size(origin, vec2(width, layout.height)),
                            0.0,
                            color,
                        );
                    }
                    for item in &layout.items {
                        match item {
                            Item::Text { pos, galley, .. } => {
                                painter.galley(origin + pos.to_vec2(), galley.clone(), colors.text);
                            }
                            Item::Curve { rect: r } => {
                                paint_reply_curve(
                                    &painter,
                                    r.translate(origin.to_vec2()),
                                    colors.system,
                                );
                            }
                            Item::Image {
                                rect: r,
                                layers,
                                tooltip: tip,
                                dim,
                                ..
                            } => {
                                let r = r.translate(origin.to_vec2());
                                let _ = dim;
                                let tint = Color32::WHITE;
                                // Layers are centered on each other (LayeredEmoteElement).
                                for (url, size) in layers {
                                    if let Some(img) = ctx.images.get(url) {
                                        animated |= img.is_animated();
                                        painter.image(
                                            img.frame_at(time),
                                            Rect::from_center_size(r.center(), *size),
                                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                            tint,
                                        );
                                    }
                                }
                                if hover.is_some_and(|p| r.contains(p)) && !tip.is_empty() {
                                    tooltip = Some(tip);
                                }
                            }
                        }
                    }
                    // MessageLayout::paint: disabled messages and faded
                    // history are covered with the theme's
                    // `messages.disabled` color.
                    if layout.state.0 || (msg.history && fade_history) {
                        painter.rect_filled(
                            Rect::from_min_size(origin, vec2(width, layout.height)),
                            0.0,
                            colors.disabled,
                        );
                    }
                }
                if animated {
                    ctx.ui
                        .ctx()
                        .request_repaint_after(std::time::Duration::from_millis(16));
                }
                // Drawn directly rather than with egui's tooltips, which
                // wait for the pointer and content to stop moving, and chat
                // keeps scrolling.
                if let (Some(tip), Some(pointer)) = (tooltip, hover) {
                    show_tooltip(ctx.ui.ctx(), ctx.images, pointer, tip);
                }

                let link = hovered.and_then(|(_, i)| match i {
                    Some(Item::Text { link, .. }) => link.clone(),
                    _ => None,
                });
                if link.is_some() {
                    ctx.ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if response.clicked() || response.middle_clicked() {
                    match link {
                        Some(ElementLink::Url(url)) => open_url(&url),
                        Some(ElementLink::UserInfo(user) | ElementLink::UserWhisper(user)) => {
                            actions.push(ChatAction::OpenUserCard {
                                user,
                                channel: channel.name.clone(),
                            })
                        }
                        Some(ElementLink::AutoMod { allow, id }) => {
                            actions.push(ChatAction::AutoMod {
                                allow,
                                id,
                                channel: channel.name.clone(),
                            })
                        }
                        Some(ElementLink::ViewThread(root_id)) => {
                            actions.push(ChatAction::ViewThread { root_id });
                        }
                        Some(ElementLink::ReplyToMessage(id)) => {
                            let msg = hovered.and_then(|(seq, _)| {
                                channel.messages.iter().find(|m| m.seq == seq)
                            });
                            if let Some(msg) = msg {
                                let root = channel.thread_of(msg).map(|t| &*t.root);
                                if threads::reply_status(msg, root)
                                    != threads::ReplyStatus::NotReplyable
                                {
                                    actions.push(ChatAction::Reply { message_id: id });
                                }
                            }
                        }
                        None => {}
                    }
                } else if response.secondary_clicked()
                    && let Some((seq, item)) = hovered
                {
                    if let Some(ElementLink::UserInfo(user)) = link {
                        let msg = channel.messages.iter().find(|m| m.seq == seq);
                        let modifiers = ctx.ui.input(|i| i.modifiers);
                        actions.extend(username_right_click(
                            &replies, can_reply, msg, user, modifiers,
                        ));
                    } else if let Some(ElementLink::UserWhisper(user)) = link {
                        actions.push(ChatAction::Whisper(user));
                    } else {
                        *menu = Some(MenuTarget {
                            seq,
                            link,
                            images: match item {
                                Some(Item::Image { menu, .. }) => menu.clone(),
                                _ => Vec::new(),
                            },
                            shift: ctx.ui.input(|i| i.modifiers.shift_only()),
                        });
                    }
                }
                if menu.is_some() {
                    response.context_menu(|ui| {
                        if let Some(target) = menu.as_ref()
                            && let Some(msg) = channel.messages.iter().find(|m| m.seq == target.seq)
                        {
                            let reply = can_reply.then(|| channel.thread_of(msg).map(|t| &*t.root));
                            context_menu(ui, target, msg, reply, &mut actions);
                        }
                    });
                    if !response.context_menu_opened() {
                        *menu = None;
                    }
                }
            });
        actions
    }
}

/// `ChannelView::addContextMenuItems`: image, link, message, Twitch link
/// and hidden (Shift) items, in that order.
/// `reply` is `Some` (with the message's thread root, if any) where
/// replying is possible.
fn context_menu(
    ui: &mut egui::Ui,
    target: &MenuTarget,
    msg: &Message,
    reply: Option<Option<&Message>>,
    actions: &mut Vec<ChatAction>,
) {
    // addImageContextMenuItems
    if let [single] = target.images.as_slice() {
        image_menu_items(ui, single);
    } else {
        for image in &target.images {
            ui.menu_button(image.name.as_deref().unwrap_or_default(), |ui| {
                image_menu_items(ui, image);
            });
        }
    }
    if !target.images.is_empty() {
        ui.separator();
    }

    // addLinkContextMenuItems
    let url = match &target.link {
        Some(ElementLink::Url(url)) => Some(url.as_str()),
        _ => None,
    };
    if let Some(url) = url {
        if ui.button("Open link").clicked() {
            open_url(url);
            ui.close();
        }
        if ui.button("Copy link").clicked() {
            copy(ui, url);
        }
        ui.separator();
    }

    // addMessageContextMenuItems
    if ui.button("Copy message").clicked() {
        copy(ui, &copy_text(msg, false));
    }
    if ui.button("Copy full message").clicked() {
        copy(ui, &copy_text(msg, true));
    }
    if let Some(root) = reply {
        reply_menu_items(ui, msg, root, actions);
    }

    // addTwitchLinkContextMenuItems
    if let Some(name) = url.and_then(twitch_channel_from_url) {
        ui.separator();
        if ui.button("Open in new split").clicked() {
            actions.push(ChatAction::OpenChannel {
                name: name.clone(),
                new_tab: false,
            });
            ui.close();
        }
        if ui.button("Open in new tab").clicked() {
            actions.push(ChatAction::OpenChannel {
                name: name.clone(),
                new_tab: true,
            });
            ui.close();
        }
        ui.separator();
        if ui.button("Open player in browser").clicked() {
            // FromTwitchLinkOpenChannelIn::BrowserPlayer
            open_url(&format!(
                "https://player.twitch.tv/?channel={name}&parent=twitch.tv"
            ));
            ui.close();
        }
    }

    // addHiddenContextMenuItems
    if target.shift
        && let Some(id) = &msg.id
        && ui.button("Copy message ID").clicked()
    {
        copy(ui, id);
    }
}

/// The reply entries of `addMessageContextMenuItems`, by
/// `Message::isReplyable`.
fn reply_menu_items(
    ui: &mut egui::Ui,
    msg: &Message,
    root: Option<&Message>,
    actions: &mut Vec<ChatAction>,
) {
    let status = threads::reply_status(msg, root);
    if ui
        .add_enabled(status.can_reply(), egui::Button::new("Reply to message"))
        .clicked()
        && let Some(id) = &msg.id
    {
        actions.push(ChatAction::Reply {
            message_id: id.clone(),
        });
        ui.close();
    }
    if status.has_thread()
        && let Some(root) = root
    {
        let enabled = status != threads::ReplyStatus::NotReplyableDueToThread;
        if ui
            .add_enabled(enabled, egui::Button::new("Reply to original thread"))
            .clicked()
            && let Some(id) = &root.id
        {
            actions.push(ChatAction::Reply {
                message_id: id.clone(),
            });
            ui.close();
        }
    }
    if let Some(root_id) = msg.reply.as_ref().and_then(|r| r.thread.clone())
        && root.is_some()
        && ui.button("View thread").clicked()
    {
        actions.push(ChatAction::ViewThread { root_id });
        ui.close();
    }
}

/// Right click on a username (`ChannelView::handleMouseClick`): on the
/// message's own sender it does what `usernameRightClickBehavior` says, or
/// `usernameRightClickBehaviorWithModifier` while exactly the chosen
/// modifier is held; elsewhere it mentions.
fn username_right_click(
    options: &ReplyViewOptions,
    can_reply: bool,
    msg: Option<&Message>,
    user: String,
    modifiers: egui::Modifiers,
) -> Option<ChatAction> {
    let own = msg.filter(|m| {
        m.sender_login
            .as_deref()
            .is_some_and(|login| login.eq_ignore_ascii_case(&user))
    });
    let behavior = match own {
        Some(_) if can_reply => {
            let held = match options.right_click_modifier {
                KeyboardModifier::None => return None,
                KeyboardModifier::Shift => egui::Modifiers::SHIFT,
                KeyboardModifier::Control => egui::Modifiers::CTRL,
                KeyboardModifier::Alt => egui::Modifiers::ALT,
                KeyboardModifier::Meta => egui::Modifiers::MAC_CMD,
            };
            if modifiers.matches_exact(held) {
                options.right_click_with_modifier
            } else {
                options.right_click
            }
        }
        _ => UsernameRightClickBehavior::Mention,
    };
    match behavior {
        UsernameRightClickBehavior::Mention => Some(ChatAction::Mention(user)),
        UsernameRightClickBehavior::Reply => Some(ChatAction::Reply {
            message_id: own?.id.clone()?,
        }),
        UsernameRightClickBehavior::Ignore => None,
    }
}

/// `ReplyCurveLayoutElement::paint`: a line rising from the bottom that
/// bends right toward the reply's context.
fn paint_reply_curve(painter: &egui::Painter, rect: Rect, color: Color32) {
    // Width 18, pen 1.5, corner radius 6 and margin 2, as in the C++.
    let (radius, margin) = (6.0, 2.0);
    let left = rect.left() + margin + 4.0;
    let mid = rect.center().y;
    let bottom = rect.bottom() + margin;
    let mut points = vec![pos2(left, bottom), pos2(left, mid + radius)];
    for i in 1..=6 {
        let a = std::f32::consts::FRAC_PI_2 * i as f32 / 6.0;
        points.push(pos2(
            left + radius - radius * a.cos(),
            mid + radius - radius * a.sin(),
        ));
    }
    points.push(pos2(rect.right() - margin, mid));
    painter.add(egui::Shape::line(points, egui::Stroke::new(1.5, color)));
}

/// `addEmoteContextMenuItems`: "Open" and "Copy" submenus with each image
/// size and the emote's page.
fn image_menu_items(ui: &mut egui::Ui, image: &ImageMenu) {
    for (title, open) in [("Open", true), ("Copy", false)] {
        ui.menu_button(title, |ui| {
            for (i, url) in image.urls.iter().enumerate() {
                if ui.button(format!("{}x link", 1 << i)).clicked() {
                    if open {
                        open_url(url);
                        ui.close();
                    } else {
                        copy(ui, url);
                    }
                }
            }
            if let Some(page) = &image.home_page {
                ui.separator();
                let label = format!("{title} {} link", image.kind);
                if ui.button(label).clicked() {
                    if open {
                        open_url(page);
                        ui.close();
                    } else {
                        copy(ui, page);
                    }
                }
            }
        });
    }
}

fn copy(ui: &mut egui::Ui, text: &str) {
    ui.ctx().copy_text(text.to_owned());
    ui.close();
}

fn open_url(url: &str) {
    if let Err(err) = webbrowser::open(url) {
        tracing::warn!("could not open {url}: {err}");
    }
}

/// `MessageLayoutContainer::addSelectionText` over the whole message.
/// "Copy message" (`CopyMode::OnlyTextAndEmotes`) leaves out the
/// timestamp and username; "Copy full message" keeps them.
fn copy_text(msg: &Message, full: bool) -> String {
    let mut out = String::new();
    if full {
        out.push_str(&msg.time.format(TIMESTAMP_FORMAT).to_string());
        out.push(' ');
        if msg.kind == MessageKind::Chat {
            out.push_str(&msg.display_name);
            out.push_str(if msg.is_action { " " } else { ": " });
        }
    }
    for word in &msg.words {
        match word {
            Word::Text(t) => {
                out.push_str(t);
                out.push(' ');
            }
            Word::Emote {
                emote,
                layers,
                trailing_space,
            } => {
                out.push_str(&emote.name);
                for layer in layers {
                    out.push(' ');
                    out.push_str(&layer.name);
                }
                if *trailing_space {
                    out.push(' ');
                }
            }
            Word::Link(link) => {
                out.push_str(&link.prefix);
                out.push_str(&link.lowercase);
                out.push_str(&link.suffix);
                out.push(' ');
            }
            Word::Mention {
                text,
                trailing_space,
                ..
            } => {
                out.push_str(text);
                if *trailing_space {
                    out.push(' ');
                }
            }
            Word::Button { text, .. } => {
                out.push_str(text);
                out.push(' ');
            }
            Word::LineBreak => {}
            Word::ChannelName(name) => {
                out.push('#');
                out.push_str(name);
                out.push(' ');
            }
            Word::Timestamp(time) => {
                out.push_str(&time.format(TIMESTAMP_FORMAT).to_string());
                out.push(' ');
            }
        }
    }
    out.trim_end().to_owned()
}

/// The channel a twitch.tv link points to, as in
/// `ChannelView::addTwitchLinkContextMenuItems`.
fn twitch_channel_from_url(url: &str) -> Option<String> {
    const IGNORED: [&str; 17] = [
        "directory",
        "downloads",
        "drops",
        "friends",
        "inventory",
        "jobs",
        "login",
        "messages",
        "payments",
        "profile",
        "security",
        "settings",
        "signup",
        "subscriptions",
        "turbo",
        "videos",
        "wallet",
    ];
    // ^(?:https?://)?(?:www\.|go\.)?twitch\.tv/(?:popout/)?([a-z0-9_]{3,}), any case.
    let lower = url.to_ascii_lowercase();
    let mut rest = lower.as_str();
    for p in ["https://", "http://"] {
        if let Some(r) = rest.strip_prefix(p) {
            rest = r;
            break;
        }
    }
    for p in ["www.", "go."] {
        if let Some(r) = rest.strip_prefix(p) {
            rest = r;
            break;
        }
    }
    rest = rest.strip_prefix("twitch.tv/")?;
    rest = rest.strip_prefix("popout/").unwrap_or(rest);
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    // The C++ takes the name from the original URL, in its own case.
    let start = url.len() - rest.len();
    let name = &url[start..start + end];
    (end >= 3 && !IGNORED.contains(&&lower[start..start + end])).then(|| name.to_owned())
}

struct LayoutCtx<'a> {
    ui: &'a mut egui::Ui,
    images: &'a mut ImageStore,
    badges: &'a Badges,
    channel: &'a str,
    ignore_highlights: bool,
    show_channel_name: bool,
    /// `colorUsernames` and `boldUsernames`, for mentions.
    color_usernames: bool,
    bold_usernames: bool,
    /// `MessageElementFlag::RepliedMessage` and `ReplyButton`.
    reply_context: bool,
    reply_button: bool,
    colors: Colors,
    fonts: ChatFonts,
    width: f32,
    ppp: f32,
}

/// One element waiting for its line to finish.
struct Pending {
    x: f32,
    size: Vec2,
    compact: bool,
    item: Item,
}

struct Lines {
    max_width: f32,
    x: f32,
    y: f32,
    space: f32,
    line: Vec<Pending>,
    items: Vec<Item>,
}

impl Lines {
    fn add(&mut self, size: Vec2, compact: bool, trailing_space: bool, item: Item) {
        if self.x > 0.0 && self.x + size.x > self.max_width {
            self.break_line();
        }
        self.line.push(Pending {
            x: self.x,
            size,
            compact,
            item,
        });
        self.x += size.x;
        if trailing_space {
            self.x += self.space;
        }
    }

    /// `MessageLayoutContainer::breakLine`: bottom-align the line.
    fn break_line(&mut self) {
        let height = self
            .line
            .iter()
            .map(|p| {
                p.size.y
                    - if p.compact {
                        COMPACT_EMOTES_OFFSET
                    } else {
                        0.0
                    }
            })
            .fold(0.0, f32::max);
        for p in self.line.drain(..) {
            let extra = if p.compact {
                COMPACT_EMOTES_OFFSET / 2.0
            } else {
                0.0
            };
            let pos = pos2(MARGIN_X + p.x, self.y + height - p.size.y + extra);
            self.items.push(match p.item {
                Item::Text { galley, link, .. } => Item::Text { pos, galley, link },
                Item::Curve { .. } => Item::Curve {
                    rect: Rect::from_min_size(pos, p.size),
                },
                Item::Image {
                    layers,
                    tooltip,
                    dim,
                    menu,
                    ..
                } => Item::Image {
                    rect: Rect::from_min_size(pos, p.size),
                    layers,
                    tooltip,
                    dim,
                    menu,
                },
            });
        }
        self.x = 0.0;
        self.y += height;
    }
}

impl LayoutCtx<'_> {
    /// Mentions, buttons, line breaks, `#channel` and inner timestamps.
    fn special_word(&self, lines: &mut Lines, word: &Word) {
        match word {
            // MentionElement::addToContainer
            Word::Mention {
                text,
                login,
                color,
                text_fallback,
                trailing_space,
            } => {
                let color = match color {
                    Some(c) if self.color_usernames => rgb(*c),
                    _ if *text_fallback => self.colors.text,
                    _ => self.colors.system,
                };
                let font = if self.bold_usernames {
                    self.fonts.bold.clone()
                } else {
                    self.fonts.medium.clone()
                };
                let link = Some(ElementLink::UserInfo(login.clone()));
                self.text_with_link(lines, text, color, *trailing_space, link, &font);
            }
            Word::Button {
                text,
                color,
                action,
            } => {
                let link = match action {
                    WordAction::AutoModAllow(id) => ElementLink::AutoMod {
                        allow: true,
                        id: id.clone(),
                    },
                    WordAction::AutoModDeny(id) => ElementLink::AutoMod {
                        allow: false,
                        id: id.clone(),
                    },
                };
                let bold = self.fonts.bold.clone();
                self.text_with_link(lines, text, rgb(*color), true, Some(link), &bold);
            }
            Word::LineBreak => lines.break_line(),
            // Only where several channels meet (`MessageElementFlag::ChannelName`).
            Word::ChannelName(name) => {
                if self.show_channel_name {
                    self.text(lines, &format!("#{name}"), self.colors.system, true);
                }
            }
            Word::Timestamp(time) => {
                let font = self.fonts.timestamp.clone();
                let text = time.format(TIMESTAMP_FORMAT).to_string();
                self.text_with_link(lines, &text, self.colors.system, true, None, &font);
            }
            Word::Text(_) | Word::Link(_) | Word::Emote { .. } => {}
        }
    }

    /// `MessageBuilder::parseThread`: the curve, "Replying to", the
    /// parent's name and its text cut to one line, then a line break.
    fn reply_context_line(&self, lines: &mut Lines, reply: &Reply) {
        let colors = self.colors;
        let small = self.fonts.small.clone();
        let height = self.galley_in("Ag".into(), colors.text, &small).size().y;
        lines.add(
            vec2(18.0, height),
            false,
            false,
            Item::Curve {
                rect: Rect::NOTHING,
            },
        );
        let view = reply.thread.clone().map(ElementLink::ViewThread);
        self.text_with_link(
            lines,
            "Replying to",
            colors.system,
            true,
            view.clone(),
            &small,
        );
        if !reply.name.is_empty() {
            let name = format!("@{}{}", reply.name, if reply.is_action { "" } else { ":" });
            let color = reply.color.map_or(colors.text, rgb);
            let link = Some(ElementLink::UserInfo(reply.login.clone()));
            self.text_with_link(lines, &name, color, true, link, &small);
        }
        let color = match reply.color {
            Some(c) if reply.is_action => rgb(c),
            _ => colors.text,
        };
        // SingleLineTextElement: elided to what is left of the line.
        let remaining = (lines.max_width - lines.x).max(10.0);
        let mut job = egui::text::LayoutJob::single_section(
            reply.text.clone(),
            egui::TextFormat::simple(small, color),
        );
        job.wrap = egui::text::TextWrapping {
            max_width: remaining,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let galley = self.ui.painter().layout_job(job);
        lines.add(galley.size(), false, false, text_item(galley, view));
        lines.break_line();
    }

    fn galley(&self, text: String, color: Color32) -> Arc<Galley> {
        self.galley_in(text, color, &self.fonts.medium)
    }

    fn galley_in(&self, text: String, color: Color32, font: &FontId) -> Arc<Galley> {
        self.ui.painter().layout_no_wrap(text, font.clone(), color)
    }

    fn text(&self, lines: &mut Lines, text: &str, color: Color32, trailing_space: bool) {
        let font = self.fonts.medium.clone();
        self.text_with_link(lines, text, color, trailing_space, None, &font);
    }

    fn text_with_link(
        &self,
        lines: &mut Lines,
        text: &str,
        color: Color32,
        trailing_space: bool,
        link: Option<ElementLink>,
        font: &FontId,
    ) {
        let galley = self.galley_in(text.to_owned(), color, font);
        if galley.size().x <= lines.max_width {
            lines.add(
                galley.size(),
                false,
                trailing_space,
                text_item(galley, link),
            );
            return;
        }
        // A word wider than the line is split by characters.
        let mut chunk = String::new();
        for ch in text.chars() {
            chunk.push(ch);
            let width = self.galley_in(chunk.clone(), color, font).size().x;
            if width > lines.max_width - lines.x && chunk.chars().count() > 1 {
                chunk.pop();
                let galley = self.galley_in(std::mem::take(&mut chunk), color, font);
                lines.add(galley.size(), false, false, text_item(galley, link.clone()));
                lines.break_line();
                chunk.push(ch);
            }
        }
        let galley = self.galley_in(chunk, color, font);
        lines.add(
            galley.size(),
            false,
            trailing_space,
            text_item(galley, link),
        );
    }

    /// The URL to draw and the size it takes up: the loaded image's size
    /// times its scale, or the expected size until it loads.
    fn image(&mut self, set: &ImageSet) -> Option<(String, Vec2)> {
        let image = set.best_for(self.ppp)?;
        let size = match self.images.get(&image.url) {
            Some(loaded) => vec2(
                loaded.size[0] as f32 * image.scale,
                loaded.size[1] as f32 * image.scale,
            ),
            None => vec2(set.size[0], set.size[1]),
        };
        Some((image.url.clone(), size))
    }

    fn layout(&mut self, msg: &Message, key: (u32, u64)) -> Layout {
        let colors = self.colors;
        let space = self.galley(" ".into(), colors.text).size().x;
        let mut lines = Lines {
            max_width: (self.width - 2.0 * MARGIN_X).max(20.0),
            x: 0.0,
            y: MARGIN_Y,
            space,
            line: Vec::new(),
            items: Vec::new(),
        };
        let dim = msg.disabled;
        // Disabled messages keep their colors; an overlay dims them.
        let text_color = colors.text;

        // MessageBuilder::appendChannelName, shown in /mentions.
        let own_channel_name = msg.words.iter().any(|w| matches!(w, Word::ChannelName(_)));
        if self.show_channel_name
            && !own_channel_name
            && !msg.channel.is_empty()
            && !msg.channel.starts_with('/')
        {
            self.text(
                &mut lines,
                &format!("#{}", msg.channel),
                colors.system,
                true,
            );
        }
        if self.reply_context
            && msg.kind == MessageKind::Chat
            && let Some(reply) = &msg.reply
        {
            self.reply_context_line(&mut lines, reply);
        }
        let time = msg.time.format(TIMESTAMP_FORMAT).to_string();
        // TimestampElement draws in the system color.
        let timestamp = self.fonts.timestamp.clone();
        self.text_with_link(&mut lines, &time, colors.system, true, None, &timestamp);

        if msg.kind == MessageKind::System {
            for word in &msg.words {
                match word {
                    Word::Text(t) => self.text(&mut lines, t, colors.system, true),
                    Word::Link(link) => self.link(&mut lines, link, colors.system),
                    Word::Emote { .. } => {}
                    other => self.special_word(&mut lines, other),
                }
            }
        } else {
            self.badges(&mut lines, msg, dim);
            let name_color = rgb(msg.name_color);
            // Usernames are `ChatMediumBold`.
            let bold = self.fonts.bold.clone();
            // appendUsername: the link holds the display name, or the
            // login when the display name is localized.
            let user = match &msg.sender_login {
                Some(login) if !msg.display_name.eq_ignore_ascii_case(login) => login.clone(),
                _ => msg.display_name.clone(),
            };
            if let Some(to) = &msg.whisper_to {
                // appendUsername for a received whisper: `sender -> me:`,
                // the sender linked as Link::UserWhisper.
                let link = Some(ElementLink::UserWhisper(msg.display_name.clone()));
                self.text_with_link(&mut lines, &msg.display_name, name_color, true, link, &bold);
                self.text(&mut lines, "->", colors.system, true);
                self.text_with_link(&mut lines, &format!("{to}:"), text_color, true, None, &bold);
            } else if msg.is_action {
                let link = Some(ElementLink::UserInfo(user));
                self.text_with_link(&mut lines, &msg.display_name, name_color, true, link, &bold);
            } else {
                let name = format!("{}:", msg.display_name);
                let link = Some(ElementLink::UserInfo(user));
                self.text_with_link(&mut lines, &name, name_color, true, link, &bold);
            }
            let body_color = if msg.is_action {
                name_color
            } else {
                text_color
            };
            if msg.deleted {
                self.text(&mut lines, "<message deleted>", text_color, true);
            } else {
                self.words(&mut lines, &msg.words, body_color, dim);
            }
            // The reply button, not on whispers, announcements or subs.
            if self.reply_button
                && msg.whisper_to.is_none()
                && !msg.traits.announcement
                && !msg.traits.subscription
                && let Some(id) = &msg.id
            {
                let link = match msg.reply.as_ref().and_then(|r| r.thread.clone()) {
                    Some(root) => ElementLink::ViewThread(root),
                    None => ElementLink::ReplyToMessage(id.clone()),
                };
                let font = self.fonts.medium.clone();
                self.text_with_link(&mut lines, "↩", colors.system, false, Some(link), &font);
            }
        }

        lines.break_line();
        Layout {
            key,
            state: (msg.disabled, msg.deleted),
            height: lines.y + MARGIN_Y,
            highlight: msg
                .highlight_color
                .filter(|_| msg.highlighted && !self.ignore_highlights)
                .map(rgba),
            items: lines.items,
        }
    }

    fn badges(&mut self, lines: &mut Lines, msg: &Message, dim: bool) {
        for badge in &msg.badges {
            let Some(image) = self.badges.get(self.channel, &badge.name, &badge.version) else {
                continue;
            };
            let image = image.clone();
            let Some((url, size)) = self.image(&image.images) else {
                continue;
            };
            let large = image.images.best_for(3.0).map(|i| i.url.clone());
            let item = Item::Image {
                rect: Rect::NOTHING,
                layers: vec![(url, size)],
                tooltip: vec![(large, badge_tooltip(&image.title, badge, msg))],
                dim,
                menu: vec![ImageMenu::new(None, "badge", &image.images, None)],
            };
            lines.add(size, false, true, item);
        }
    }

    /// `MessageBuilder::addLink`: the prefix and suffix are plain text
    /// touching the link.
    fn link(&self, lines: &mut Lines, link: &chatterino_core::links::Link, color: Color32) {
        if !link.prefix.is_empty() {
            self.text(lines, &link.prefix, color, false);
        }
        let url = Some(ElementLink::Url(link.url.clone()));
        self.text_with_link(
            lines,
            &link.lowercase,
            self.colors.link,
            link.suffix.is_empty(),
            url,
            &self.fonts.medium.clone(),
        );
        if !link.suffix.is_empty() {
            self.text(lines, &link.suffix, color, true);
        }
    }

    fn words(&mut self, lines: &mut Lines, words: &[Word], color: Color32, dim: bool) {
        for word in words {
            match word {
                Word::Text(t) => self.text(lines, t, color, true),
                Word::Link(link) => self.link(lines, link, color),
                Word::Mention { .. }
                | Word::Button { .. }
                | Word::LineBreak
                | Word::ChannelName(_)
                | Word::Timestamp(_) => self.special_word(lines, word),
                Word::Emote {
                    emote,
                    layers,
                    trailing_space,
                } => {
                    let mut drawn = Vec::new();
                    let mut size = Vec2::ZERO;
                    // The emote gets a large image and its full description;
                    // zero-width layers a small image and their name.
                    let large = emote.images.best_for(3.0).map(|i| i.url.clone());
                    let mut tooltip = vec![(large, emote.tooltip.clone())];
                    if let Some((url, s)) = self.image(&emote.images) {
                        size = size.max(s);
                        drawn.push((url, s));
                    }
                    for layer in layers {
                        if let Some((url, s)) = self.image(&layer.images) {
                            size = size.max(s);
                            drawn.push((url, s));
                        }
                        let small = layer.images.best_for(1.0).map(|i| i.url.clone());
                        tooltip.push((small, layer.name.clone()));
                    }
                    if drawn.is_empty() {
                        self.text(lines, &emote.name, color, *trailing_space);
                        continue;
                    }
                    // A layered emote gets a submenu per distinct emote.
                    let menu = if layers.is_empty() {
                        vec![ImageMenu::emote(None, emote)]
                    } else {
                        let mut menu: Vec<ImageMenu> = Vec::new();
                        for e in std::iter::once(emote).chain(layers) {
                            let item = ImageMenu::emote(Some(e.name.clone()), e);
                            if !menu.contains(&item) {
                                menu.push(item);
                            }
                        }
                        menu
                    };
                    let item = Item::Image {
                        rect: Rect::NOTHING,
                        layers: drawn,
                        tooltip,
                        dim,
                        menu,
                    };
                    lines.add(size, true, *trailing_space, item);
                }
            }
        }
    }
}

/// `TooltipWidget`: each entry's image at its own pixel size, with its text
/// centered below.
fn show_tooltip(ctx: &egui::Context, images: &mut ImageStore, pointer: Pos2, tooltip: &Tooltip) {
    let ppp = ctx.pixels_per_point();
    let time = ctx.input(|i| i.time);
    egui::Area::new(egui::Id::unique("chat-tooltip"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(pointer + vec2(16.0, 16.0))
        .constrain(true)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(320.0);
                for (url, text) in tooltip {
                    ui.vertical_centered(|ui| {
                        if let Some(img) = url.as_deref().and_then(|u| images.get(u)) {
                            let size = vec2(img.size[0] as f32, img.size[1] as f32) / ppp;
                            ui.image((img.frame_at(time), size));
                        }
                        for line in text.lines() {
                            ui.label(line);
                        }
                    });
                }
            });
        });
}

fn text_item(galley: Arc<Galley>, link: Option<ElementLink>) -> Item {
    Item::Text {
        pos: Pos2::ZERO,
        galley,
        link,
    }
}

/// `appendBadges`: sub badges add the months (and tier) to the tooltip.
fn badge_tooltip(title: &str, badge: &chatterino_twitch::Badge, msg: &Message) -> String {
    if badge.name == "subscriber"
        && let Some(info) = msg.badge_info.iter().find(|b| b.name == badge.name)
    {
        // A 4-digit version is tier then months, e.g. 3054 = tier 3.
        let tier = if badge.version.len() > 3 {
            badge.version.chars().next().unwrap_or('1')
        } else {
            '1'
        };
        let tier = if tier == '1' {
            String::new()
        } else {
            format!("Tier {tier}, ")
        };
        return format!("{title} ({tier}{} months)", info.version);
    }
    title.to_owned()
}

fn rgb([r, g, b]: Rgb) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn rgba(c: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

pub fn theme_color([r, g, b, a]: ThemeRgba) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chatterino_twitch::Badge;

    #[test]
    fn finds_twitch_channels_in_links() {
        let f = twitch_channel_from_url;
        assert_eq!(f("https://www.twitch.tv/Forsen").as_deref(), Some("Forsen"));
        assert_eq!(
            f("http://twitch.tv/popout/pajlada/chat").as_deref(),
            Some("pajlada")
        );
        assert_eq!(f("http://go.twitch.tv/xqc?x").as_deref(), Some("xqc"));
        assert_eq!(f("https://twitch.tv/directory"), None);
        assert_eq!(f("https://twitch.tv/ab"), None);
        assert_eq!(f("https://twitch.tv.evil.com/forsen"), None);
        assert_eq!(f("https://youtube.com/forsen"), None);
    }

    #[test]
    fn copies_message_text() {
        let mut msg = Message::system("see (Chatterino.COM/x), ok");
        assert_eq!(copy_text(&msg, false), "see (chatterino.com/x), ok");
        msg.kind = MessageKind::Chat;
        msg.display_name = "Pajlada".into();
        let full = copy_text(&msg, true);
        assert!(
            full.ends_with(" Pajlada: see (chatterino.com/x), ok"),
            "{full}"
        );
    }

    #[test]
    fn sub_badge_tooltips_show_months_and_tier() {
        let mut msg = Message::system("");
        msg.badge_info = vec![Badge {
            name: "subscriber".into(),
            version: "14".into(),
        }];
        let badge = |version: &str| Badge {
            name: "subscriber".into(),
            version: version.into(),
        };
        assert_eq!(
            badge_tooltip("Subscriber", &badge("12"), &msg),
            "Subscriber (14 months)"
        );
        assert_eq!(
            badge_tooltip("Subscriber", &badge("3012"), &msg),
            "Subscriber (Tier 3, 14 months)"
        );
        let vip = Badge {
            name: "vip".into(),
            version: "1".into(),
        };
        assert_eq!(badge_tooltip("VIP", &vip, &msg), "VIP");
    }
}
