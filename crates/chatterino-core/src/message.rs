use std::sync::Arc;

use chatterino_providers::badges::{BadgeSource, ExternalBadge};
use chatterino_twitch::{Badge, ChatMessage, EmoteRange};
use chrono::{DateTime, Local, TimeZone, Utc};

use crate::color;
use crate::highlights::{MessageTraits, Rgba};
use crate::words::{self, EmoteSets, Word};

/// An RGB color the UI can draw directly.
pub type Rgb = [u8; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    /// A message a user wrote.
    Chat,
    /// A line from Twitch or from Chatterino itself (timeouts, notices, sub text).
    System,
}

/// A message ready to display.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub kind: MessageKind,
    pub id: Option<String>,
    pub time: DateTime<Local>,
    pub sender_login: Option<String>,
    pub display_name: String,
    /// The name color, already adjusted to be readable on a dark background.
    pub name_color: Rgb,
    pub badges: Vec<Badge>,
    /// Chatterino, FFZ, BTTV and 7TV badges the sender wore when the
    /// message arrived (`appendChatterinoBadges` and friends), and the
    /// channel's custom FFZ moderator or VIP badge if they have that
    /// Twitch badge.
    pub external_badges: Vec<Arc<ExternalBadge>>,
    pub emotes: Vec<EmoteRange>,
    pub text: String,
    /// `text` split into words and emotes.
    pub words: Vec<Word>,
    /// Badge info (e.g. `subscriber/14`, months subscribed) for tooltips.
    pub badge_info: Vec<Badge>,
    /// The sender's user ID.
    pub user_id: Option<String>,
    /// Position in its channel; set when the message is added.
    pub seq: u64,
    pub is_action: bool,
    /// The "Replying to @user: ..." context of a reply.
    pub reply: Option<crate::threads::Reply>,
    /// `MessageFlag::Highlighted`: one or more highlights matched.
    pub highlighted: bool,
    /// The background a matching highlight asked for (`highlightColor`),
    /// blended over the normal background.
    pub highlight_color: Option<Rgba>,
    /// `MessageFlag::ShowInMentions`: copied to the `/mentions` channel.
    pub show_in_mentions: bool,
    /// The channel it was sent in, shown as `#channel` in `/mentions`.
    pub channel: String,
    /// For a received whisper, who it was sent to (`sender -> me:`).
    pub whisper_to: Option<String>,
    /// Greyed out after a timeout, ban or deletion.
    pub disabled: bool,
    pub deleted: bool,
    /// The "disconnected" line, replaced by "reconnected" on reconnect.
    pub disconnected_marker: bool,
    /// Loaded from the recent-messages API (`MessageFlag::RecentMessage`);
    /// drawn faded like disabled messages (`fadeMessageHistory`).
    pub history: bool,
    /// `MessageFlag::Timeout`: "x has been timed out ..." lines.
    pub timeout: bool,
    /// `MessageFlag::ClearChat`: "Chat has been cleared by a moderator."
    pub clear_chat: bool,
    /// `MessageFlag::ModerationAction`: timeouts, bans, deletions, clears.
    pub moderation_action: bool,
    /// `Message::timeoutUser`: who a timeout is for (`msg:<id>` for a
    /// deletion), so repeated timeouts stack.
    pub timeout_user: Option<String>,
    /// `Message::count`: how many times a timeout or clear was stacked.
    pub count: u32,
    /// `MessageFlag::PubSub`: a moderation line from EventSub (with the
    /// moderator's name), which replaces the IRC line for the same timeout.
    pub pubsub: bool,
    /// `MessageFlag::Untimeout`: an unban or untimeout, which stops
    /// timeouts before it from stacking with later ones.
    pub untimeout: bool,
    /// The color the sender picked (`usernameColor`), `None` when unset.
    pub author_color: Option<Rgb>,
    /// `Message::bits`: bits cheered.
    pub bits: i32,
    /// The channel point reward redeemed with this message (`reward->id`).
    pub reward_id: Option<String>,
    /// Message flags from tags (`Subscription`, `FirstMessage`, ...), as
    /// given to the highlight checks; read by filters.
    pub traits: MessageTraits,
}

impl Message {
    pub fn from_chat(
        m: &ChatMessage,
        channel_emotes: &EmoteSets,
        global_emotes: &EmoteSets,
    ) -> Self {
        let time = m
            .timestamp_ms
            .and_then(|ms| Utc.timestamp_millis_opt(ms).single())
            .map_or_else(Local::now, |t| t.with_timezone(&Local));
        let base = m.color.map(|c| [c.r, c.g, c.b]);
        Self {
            kind: MessageKind::Chat,
            id: m.id.clone(),
            time,
            sender_login: Some(m.sender_login.clone()),
            display_name: m.display_name.clone(),
            // MessageBuilder::parseUsernameColor, with colorizeNicknames on
            // (its default); the theme adjusts it as text is drawn.
            name_color: color::normalize(
                base.or_else(|| m.sender_id.as_deref().map(color::random_color))
                    .unwrap_or(color::DEFAULT_NAME_COLOR),
                color::light_theme(),
            ),
            badges: m.badges.clone(),
            external_badges: Vec::new(),
            emotes: m.emotes.clone(),
            words: words::split(&m.text, &m.emotes, channel_emotes, global_emotes),
            text: m.text.clone(),
            badge_info: m.badge_info.clone(),
            user_id: m.sender_id.clone(),
            seq: 0,
            is_action: m.is_action,
            reply: crate::threads::Reply::from_tags(m, false),
            highlighted: false,
            highlight_color: None,
            show_in_mentions: false,
            channel: m.channel.clone(),
            whisper_to: None,
            disabled: false,
            deleted: false,
            disconnected_marker: false,
            history: false,
            timeout: false,
            clear_chat: false,
            moderation_action: false,
            timeout_user: None,
            count: 1,
            pubsub: false,
            untimeout: false,
            author_color: base,
            bits: m.bits.map_or(0, |b| i32::try_from(b).unwrap_or(i32::MAX)),
            reward_id: m.custom_reward_id.clone(),
            traits: MessageTraits::default(),
        }
    }

    /// `Message::externalBadges`: what filters see as
    /// `author.external_badges`, e.g. `7tv:NNYS 2024`.
    pub fn external_badge_names(&self) -> Vec<String> {
        self.external_badges
            .iter()
            .filter(|b| !matches!(b.source, BadgeSource::FfzModerator | BadgeSource::FfzVip))
            .map(|b| b.name.clone())
            .collect()
    }

    pub fn system(text: &str) -> Self {
        Self {
            kind: MessageKind::System,
            id: None,
            time: Local::now(),
            sender_login: None,
            display_name: String::new(),
            name_color: [180, 180, 180],
            badges: Vec::new(),
            external_badges: Vec::new(),
            emotes: Vec::new(),
            words: text
                .split(' ')
                .filter(|w| !w.is_empty())
                // System messages can have links too, e.g. the sub-only
                // mode notice's subscribe link.
                .map(words::text_or_link)
                .collect(),
            text: text.to_owned(),
            badge_info: Vec::new(),
            user_id: None,
            seq: 0,
            is_action: false,
            reply: None,
            highlighted: false,
            highlight_color: None,
            show_in_mentions: false,
            channel: String::new(),
            whisper_to: None,
            disabled: false,
            deleted: false,
            disconnected_marker: false,
            history: false,
            timeout: false,
            clear_chat: false,
            moderation_action: false,
            timeout_user: None,
            count: 1,
            pubsub: false,
            untimeout: false,
            author_color: None,
            bits: 0,
            reward_id: None,
            traits: MessageTraits::default(),
        }
    }
}
