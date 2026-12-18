use std::sync::Arc;

use chatterino_providers::badges::{BadgeSource, ExternalBadge};
use chatterino_twitch::{Badge, ChatMessage, EmoteRange};
use chrono::{DateTime, Local, TimeZone, Utc};

use crate::highlights::{MessageTraits, Rgba};
use crate::words::{self, EmoteSets, Word};
use crate::{color, intern};

/// An RGB color the UI can draw directly.
pub type Rgb = [u8; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    /// A message a user wrote.
    Chat,
    /// A line from Twitch or from Chatterino itself (timeouts, notices, sub text).
    System,
}

/// What a notice header introduces (`AnnouncementHeader`,
/// `SubscriptionHeader`, `WatchStreakHeader`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderKind {
    Announcement,
    Subscription,
    WatchStreak,
    /// Technorino's "Abnormal nonce: <nonce>" line.
    AbnormalNonce,
}

/// The lines above a message with a notice, e.g. "Bob subscribed for 3
/// months" over the sub message. Hidden by the "show header" settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub kind: HeaderKind,
    pub words: Vec<Word>,
}

/// A message ready to display.
///
/// Stored compactly, since channels keep thousands: names, logins, user
/// IDs, channels and badge lists are shared between messages
/// ([`crate::intern`]), plain words are ranges of `text`, and rare parts
/// are boxed.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub kind: MessageKind,
    pub id: Option<Box<str>>,
    pub time: DateTime<Local>,
    pub sender_login: Option<Arc<str>>,
    pub display_name: Arc<str>,
    /// The name color, already adjusted to be readable on a dark background.
    pub name_color: Rgb,
    pub badges: Arc<[Badge]>,
    /// Chatterino, FFZ, BTTV and 7TV badges the sender wore when the
    /// message arrived (`appendChatterinoBadges` and friends), and the
    /// channel's custom FFZ moderator or VIP badge if they have that
    /// Twitch badge.
    pub external_badges: Box<[Arc<ExternalBadge>]>,
    pub emotes: Box<[EmoteRange]>,
    pub text: Box<str>,
    /// `text` split into words and emotes.
    pub words: Vec<Word>,
    /// Badge info (e.g. `subscriber/14`, months subscribed) for tooltips.
    pub badge_info: Arc<[Badge]>,
    /// The sender's user ID.
    pub user_id: Option<Arc<str>>,
    /// Position in its channel; set when the message is added.
    pub seq: u64,
    pub is_action: bool,
    /// The "Replying to @user: ..." context of a reply.
    pub reply: Option<Box<crate::threads::Reply>>,
    /// `MessageFlag::Highlighted`: one or more highlights matched.
    pub highlighted: bool,
    /// The background a matching highlight asked for (`highlightColor`),
    /// blended over the normal background.
    pub highlight_color: Option<Rgba>,
    /// `MessageFlag::ShowInMentions`: copied to the `/mentions` channel.
    pub show_in_mentions: bool,
    /// `MessageFlag::DoNotTriggerNotification`: doesn't highlight its tab.
    /// Set for Chatterino's own system lines.
    pub no_notification: bool,
    /// The channel it was sent in, shown as `#channel` in `/mentions`.
    pub channel: Arc<str>,
    /// For a received whisper, who it was sent to (`sender -> me:`).
    pub whisper_to: Option<Box<str>>,
    /// Greyed out after a timeout, ban or deletion.
    pub disabled: bool,
    pub deleted: bool,
    /// The "disconnected" line, replaced by "reconnected" on reconnect.
    pub disconnected_marker: bool,
    /// `MessageFlag::Similar`: like a recent message (unique chat); hidden
    /// with `hideSimilar`.
    pub similar: bool,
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
    pub timeout_user: Option<Box<str>>,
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
    pub reward_id: Option<Box<str>>,
    /// Message flags from tags (`Subscription`, `FirstMessage`, ...), as
    /// given to the highlight checks; read by filters.
    pub traits: MessageTraits,
    /// The notice header (sub, announcement, watch streak) above the
    /// message, if it has one.
    pub header: Option<Box<Header>>,
    /// The client that sent it, from its `client-nonce` (Technorino).
    pub client: crate::client_detection::Client,
}

/// The messages `MessageLayout::actuallyLayout` lays out empty, so every
/// view (splits, search, user cards, reply threads) leaves them out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct LayoutHiding {
    /// `hideSimilar`: [`Message::similar`].
    pub similar: bool,
    /// `hideModerationActions || shouldHideModActions()`:
    /// [`Message::moderation_action`].
    pub moderation_actions: bool,
    /// `shouldHideRestrictedUsers()`: restricted users' messages.
    pub restricted: bool,
}

impl LayoutHiding {
    /// Whether any message can be hidden.
    pub fn any(self) -> bool {
        self.similar || self.moderation_actions || self.restricted
    }

    /// Whether `m` is hidden.
    pub fn hides(self, m: &Message) -> bool {
        (self.similar && m.similar)
            || (self.moderation_actions && m.moderation_action)
            || (self.restricted && m.traits.restricted)
    }

    /// A number that changes with the options, for a view's filter
    /// generation.
    pub fn generation(self) -> u64 {
        u64::from(self.similar)
            | u64::from(self.moderation_actions) << 1
            | u64::from(self.restricted) << 2
    }
}

impl Message {
    pub fn from_chat(
        m: &ChatMessage,
        channel_emotes: &EmoteSets,
        global_emotes: &EmoteSets,
    ) -> Self {
        Self::from_chat_with(m, &[], channel_emotes, global_emotes, None, None)
    }

    /// [`Self::from_chat`] with the sender's 7TV personal emotes and
    /// `@name` mentions colored, and cheermotes.
    pub fn from_chat_with(
        m: &ChatMessage,
        personal_emotes: &[std::sync::Arc<chatterino_providers::EmoteMap>],
        channel_emotes: &EmoteSets,
        global_emotes: &EmoteSets,
        mentions: Option<&words::MentionCtx<'_>>,
        cheers: Option<&crate::cheers::CheerCtx<'_>>,
    ) -> Self {
        let time = m
            .timestamp_ms
            .and_then(|ms| Utc.timestamp_millis_opt(ms).single())
            .map_or_else(Local::now, |t| t.with_timezone(&Local));
        let base = m.color.map(|c| [c.r, c.g, c.b]);
        Self {
            kind: MessageKind::Chat,
            id: m.id.as_deref().map(Into::into),
            time,
            sender_login: Some(intern::str(&m.sender_login)),
            display_name: intern::str(&m.display_name),
            // MessageBuilder::parseUsernameColor, with colorizeNicknames on
            // (its default); the theme adjusts it as text is drawn.
            name_color: color::normalize(
                base.or_else(|| m.sender_id.as_deref().map(color::random_color))
                    .unwrap_or(color::DEFAULT_NAME_COLOR),
                color::light_theme(),
            ),
            badges: intern::badges(&m.badges),
            external_badges: Box::default(),
            emotes: m.emotes.clone().into(),
            words: {
                let mut words = words::split_with(
                    &m.text,
                    &m.emotes,
                    personal_emotes,
                    channel_emotes,
                    global_emotes,
                    mentions,
                    cheers,
                );
                words.shrink_to_fit();
                words
            },
            text: m.text.as_str().into(),
            badge_info: intern::badges(&m.badge_info),
            user_id: m.sender_id.as_deref().map(intern::str),
            seq: 0,
            is_action: m.is_action,
            reply: crate::threads::Reply::from_tags(m, false).map(Box::new),
            highlighted: false,
            highlight_color: None,
            show_in_mentions: false,
            no_notification: false,
            channel: intern::str(&m.channel),
            whisper_to: None,
            disabled: false,
            deleted: false,
            disconnected_marker: false,
            similar: false,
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
            reward_id: m.custom_reward_id.as_deref().map(Into::into),
            client: m
                .client_nonce
                .as_deref()
                .map(crate::client_detection::detect)
                .unwrap_or_default(),
            traits: MessageTraits::default(),
            header: None,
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

    /// Drops spare capacity, for storing.
    pub fn shrink(&mut self) {
        self.words.shrink_to_fit();
    }

    pub fn system(text: &str) -> Self {
        Self {
            kind: MessageKind::System,
            id: None,
            time: Local::now(),
            sender_login: None,
            display_name: intern::str(""),
            name_color: [180, 180, 180],
            badges: intern::badges(&[]),
            external_badges: Box::default(),
            emotes: Box::default(),
            words: text
                .split(' ')
                .filter(|w| !w.is_empty())
                // System messages can have links too, e.g. the sub-only
                // mode notice's subscribe link.
                .map(|w| words::span_or_link(text, w))
                .collect(),
            text: text.into(),
            badge_info: intern::badges(&[]),
            user_id: None,
            seq: 0,
            is_action: false,
            reply: None,
            highlighted: false,
            highlight_color: None,
            show_in_mentions: false,
            no_notification: true,
            channel: intern::str(""),
            whisper_to: None,
            disabled: false,
            deleted: false,
            disconnected_marker: false,
            similar: false,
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
            header: None,
            client: crate::client_detection::Client::Unknown,
        }
    }
}

#[cfg(test)]
mod layout_hiding_tests {
    use super::*;

    #[test]
    fn hides_only_what_is_asked() {
        let mut similar = Message::system("a");
        similar.similar = true;
        let mut action = Message::system("b");
        action.moderation_action = true;
        let mut restricted = Message::system("c");
        restricted.traits.restricted = true;
        let plain = Message::system("d");

        let none = LayoutHiding::default();
        assert!(!none.any());
        assert!(
            ![&similar, &action, &restricted, &plain]
                .iter()
                .any(|m| none.hides(m))
        );

        let actions = LayoutHiding {
            moderation_actions: true,
            ..LayoutHiding::default()
        };
        assert!(actions.any());
        assert!(actions.hides(&action));
        assert!(!actions.hides(&similar) && !actions.hides(&restricted) && !actions.hides(&plain));

        let all = LayoutHiding {
            similar: true,
            moderation_actions: true,
            restricted: true,
        };
        assert!(all.hides(&similar) && all.hides(&action) && all.hides(&restricted));
        assert!(!all.hides(&plain));
        assert_ne!(all.generation(), actions.generation());
    }
}
