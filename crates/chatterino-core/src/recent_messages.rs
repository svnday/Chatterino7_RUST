//! Chat history from the recent-messages API, shown when a channel is
//! joined and used to fill the gap after a reconnect.
//!
//! Ported from `providers/recentmessages/Impl.cpp` and `Api.cpp`,
//! `TwitchChannel::loadRecentMessages` / `loadRecentMessagesReconnect`, and
//! `Channel::addMessagesAtStart` / `fillInMissingMessages`
//! (`common/Channel.cpp`). Fetching is the app's job; this module builds
//! URLs, parses responses and merges the messages into a channel.

use std::collections::HashSet;
use std::sync::Arc;

use chatterino_twitch::TwitchEvent;
use chatterino_twitch::irc::IrcMessage;
use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};

use crate::ignores::IgnoreSettings;
use crate::{Channel, ChatState, HighlightController, Highlighter, Message, MessageKind};

/// `recentmessages::DEFAULT_API_URL`; `%1` is the channel login.
pub const DEFAULT_API_URL: &str = "https://recent-messages.robotty.de/api/v2/recent-messages/%1";

/// `/misc/twitch/messageHistoryLimit`, default 800.
pub const DEFAULT_LIMIT: usize = 800;

/// `/misc/twitch/loadMessageHistoryOnConnect`, default on.
pub const LOAD_ON_CONNECT: bool = true;

/// Per-channel history bookkeeping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryState {
    /// `loadingRecentMessages_`: a request is in flight.
    pub loading: bool,
    /// `lastConnectedAt_`: when the channel was last joined.
    pub last_connected_at: Option<DateTime<Utc>>,
    /// `disconnected_`: set on disconnect, cleared on rejoin.
    pub disconnected: bool,
    /// `Channel::lastDate_`: the day of the last message, for the
    /// "new day" line. Starts as today.
    pub last_date: NaiveDate,
}

impl Default for HistoryState {
    fn default() -> Self {
        Self {
            loading: false,
            last_connected_at: None,
            disconnected: false,
            last_date: Local::now().date_naive(),
        }
    }
}

/// What to fetch: `recentmessages::load`'s arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRequest {
    pub url: String,
    /// `loadRecentMessagesReconnect` fills a gap instead of prepending.
    pub reconnect: bool,
    /// Wait up to 100 ms before the request, so reconnecting many channels
    /// doesn't send every request at once.
    pub jitter: bool,
}

/// `constructRecentMessagesUrl`: the template (the `messageHistoryUrl`
/// setting if set, else [`DEFAULT_API_URL`]) with `%1` replaced, `limit`
/// added unless the template has one, and `after`/`before` in
/// milliseconds.
pub fn url(
    template: Option<&str>,
    channel: &str,
    limit: usize,
    after: Option<DateTime<Utc>>,
    before: Option<DateTime<Utc>>,
) -> String {
    let template = template
        .filter(|t| !t.is_empty())
        .unwrap_or(DEFAULT_API_URL);
    let mut url = template.replace("%1", channel);
    let has_limit = url.split_once('?').is_some_and(|(_, q)| {
        q.split('&')
            .any(|p| p == "limit" || p.starts_with("limit="))
    });
    let mut params = Vec::new();
    if !has_limit {
        params.push(format!("limit={limit}"));
    }
    if let Some(after) = after {
        params.push(format!("after={}", after.timestamp_millis()));
    }
    if let Some(before) = before {
        params.push(format!("before={}", before.timestamp_millis()));
    }
    if !params.is_empty() {
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(&params.join("&"));
    }
    url
}

/// A parsed API response.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecentMessages {
    pub messages: Vec<IrcMessage>,
    /// e.g. `channel_not_joined`.
    pub error_code: Option<String>,
}

/// `parseRecentMessages`: the `messages` array as IRC lines, with escaped
/// zero-width joiners restored. Lines that don't parse are skipped.
pub fn parse(json: &str) -> Result<RecentMessages, serde_json::Error> {
    #[derive(serde::Deserialize)]
    struct Response {
        #[serde(default)]
        messages: Vec<String>,
        #[serde(default)]
        error_code: Option<String>,
    }
    let response: Response = serde_json::from_str(json)?;
    Ok(RecentMessages {
        messages: response
            .messages
            .iter()
            .filter_map(|line| IrcMessage::parse(&unescape_zero_width_joiner(line)).ok())
            .collect(),
        error_code: response.error_code.filter(|c| !c.is_empty()),
    })
}

/// `unescapeZeroWidthJoiner`: U+E0002 stands in for U+200D (ZWJ), except
/// right after another U+E0002 (`(?<!\U000E0002)\U000E0002`).
pub fn unescape_zero_width_joiner(text: &str) -> String {
    const ESCAPE: char = '\u{E0002}';
    let mut out = String::with_capacity(text.len());
    let mut prev = None;
    for c in text.chars() {
        if c == ESCAPE && prev != Some(ESCAPE) {
            out.push('\u{200D}');
        } else {
            out.push(c);
        }
        prev = Some(c);
    }
    out
}

/// `QLocale().toString(date, QLocale::LongFormat)` in English, e.g.
/// "Thursday, December 10, 2026".
pub fn long_date(date: NaiveDate) -> String {
    date.format("%A, %B %-d, %Y").to_string()
}

impl Channel {
    /// `TwitchChannel::loadRecentMessages`: the request to make when the
    /// channel's room ID becomes known, or `None` if one is in flight.
    pub fn recent_messages_request(
        &mut self,
        template: Option<&str>,
        limit: usize,
        now: DateTime<Utc>,
    ) -> Option<HistoryRequest> {
        // TwitchChannel::setRoomId
        self.history.disconnected = false;
        self.history.last_connected_at = Some(now);
        if !LOAD_ON_CONNECT || self.history.loading {
            return None;
        }
        self.history.loading = true;
        Some(HistoryRequest {
            url: url(template, &self.name, limit, None, None),
            reconnect: false,
            jitter: false,
        })
    }

    /// The `joined` handler and `loadRecentMessagesReconnect`: after a
    /// disconnect, ask for what was missed, assuming at most 10 messages a
    /// second.
    pub fn reconnect_messages_request(
        &mut self,
        template: Option<&str>,
        limit: usize,
        now: DateTime<Utc>,
    ) -> Option<HistoryRequest> {
        if !self.history.disconnected {
            return None;
        }
        let last = self.history.last_connected_at;
        self.history.last_connected_at = Some(now);
        self.history.disconnected = false;
        if !LOAD_ON_CONNECT || self.history.loading {
            return None;
        }
        self.history.loading = true;
        let limit = match last {
            Some(last) => {
                let secs = (now - last).num_seconds().max(0);
                usize::try_from((secs + 1) * 10)
                    .unwrap_or(usize::MAX)
                    .min(limit)
            }
            None => limit,
        };
        Some(HistoryRequest {
            url: url(template, &self.name, limit, last, Some(now)),
            reconnect: true,
            jitter: true,
        })
    }

    /// `markDisconnected`.
    pub fn mark_disconnected(&mut self) {
        self.history.disconnected = true;
    }

    /// `buildRecentMessages`: turns history lines into messages the same
    /// way live ones are built, marked as history, with a date line
    /// whenever the day changes.
    pub fn build_recent_messages(&mut self, lines: &[IrcMessage]) -> Vec<Message> {
        let (none, ignores) = (HighlightController::default(), IgnoreSettings::default());
        let highlighter = Highlighter {
            controller: &none,
            ignores: &ignores,
            login: None,
            moderation: crate::moderation::ModerationOptions::default(),
            replies: crate::threads::ReplyOptions::default(),
            similarity: crate::similarity::SimilarityOptions::default(),
            open_room_ids: &[],
        };
        self.build_recent_messages_highlighted(lines, &highlighter)
    }

    /// Like [`Channel::build_recent_messages`], running highlights and
    /// ignores on the history the way live messages get them
    /// (`buildRecentMessages` goes through `IrcMessageHandler`). History
    /// never plays sounds.
    pub fn build_recent_messages_highlighted(
        &mut self,
        lines: &[IrcMessage],
        highlighter: &Highlighter<'_>,
    ) -> Vec<Message> {
        // Build into a scratch channel so CLEARCHAT and CLEARMSG in the
        // history apply to the history.
        let mut scratch = Channel::with_limit(&self.name, usize::MAX);
        scratch.emotes = self.emotes.clone();
        scratch.global_emotes = self.global_emotes.clone();
        scratch.room_state = self.room_state.clone();
        // Known rewards head their redemptions in history too.
        scratch.channel_point_rewards = self.channel_point_rewards.clone();
        for line in lines {
            if let Some(ms) = line
                .tags
                .get("rm-received-ts")
                .and_then(|t| t.parse::<i64>().ok())
                && let Some(time) = Local.timestamp_millis_opt(ms).single()
            {
                let date = time.date_naive();
                if date != self.history.last_date {
                    self.history.last_date = date;
                    let mut msg = Message::system(&long_date(date));
                    if let Some(midnight) = date
                        .and_hms_opt(0, 0, 0)
                        .and_then(|t| Local.from_local_datetime(&t).earliest())
                    {
                        msg.time = midnight;
                    }
                    scratch.push(msg);
                }
            }
            scratch.apply_highlighted(
                &TwitchEvent::from_irc(line.clone()),
                highlighter,
                &mut Vec::new(),
            );
        }
        scratch
            .messages
            .into_iter()
            .map(|m| {
                let mut m = Arc::unwrap_or_clone(m);
                m.history = true;
                m
            })
            .collect()
    }

    /// `Channel::addMessagesAtStart` (`LimitedQueue::pushFront`): puts
    /// history before the current messages, keeping only as many of the
    /// newest as fit under the limit.
    pub fn add_messages_at_start(&mut self, messages: Vec<Message>) {
        // History is older than everything here; once messages went to
        // disk there is no room before the hot ones.
        let space = if self.cold.is_empty() {
            self.limit.saturating_sub(self.messages.len())
        } else {
            0
        };
        let skip = messages.len().saturating_sub(space);
        for mut msg in messages.into_iter().skip(skip).rev() {
            msg.seq = crate::prev_seq();
            self.messages.push_front(msg.into());
        }
        self.structure_changed();
        self.index_threads();
    }

    /// `Channel::fillInMissingMessages`: inserts history after a reconnect,
    /// skipping messages already shown and placing each before the first
    /// chat message that is newer.
    pub fn fill_in_missing_messages(&mut self, messages: Vec<Message>) {
        if messages.is_empty() {
            return;
        }
        if self.messages.is_empty() {
            self.add_messages_at_start(messages);
            return;
        }
        let existing: HashSet<crate::MessageId> = self
            .messages
            .iter()
            .filter(|m| m.kind != MessageKind::System)
            .filter_map(|m| m.id.clone())
            .collect();
        // Messages appended to the end go after the last one that was
        // there before, and after each other.
        let mut last_index = self.messages.len() - 1;
        for msg in messages {
            if msg.id.as_ref().is_some_and(|id| existing.contains(id)) {
                continue;
            }
            let position = self
                .messages
                .iter()
                .take(last_index + 1)
                .position(|m| m.kind != MessageKind::System && msg.time < m.time);
            let mut msg = msg;
            msg.seq = crate::next_seq();
            match position {
                Some(i) => {
                    self.messages.insert(i, msg.into());
                    last_index += 1;
                }
                None => {
                    last_index += 1;
                    self.messages.insert(last_index, msg.into());
                }
            }
        }
        self.trim();
        self.structure_changed();
        self.index_threads();
    }
}

impl ChatState {
    /// Builds a channel's history with this state's highlights and
    /// ignores. `None` if the channel isn't open.
    pub fn build_recent_messages(
        &mut self,
        name: &str,
        lines: &[IrcMessage],
    ) -> Option<Vec<Message>> {
        let highlighter = Highlighter {
            controller: &self.highlights,
            ignores: &self.ignores,
            login: self.login.as_deref(),
            moderation: self.moderation,
            replies: self.replies,
            similarity: self.similarity,
            open_room_ids: &[],
        };
        let channel = self.channels.iter_mut().find(|c| c.name == name)?;
        Some(channel.build_recent_messages_highlighted(lines, &highlighter))
    }

    /// `loadRecentMessages`: highlighted history that asked to show in
    /// mentions is added to `/mentions` too.
    pub fn add_history_mentions(&mut self, messages: &[Message]) {
        let mentions: Vec<Message> = messages
            .iter()
            .filter(|m| m.highlighted && m.show_in_mentions)
            .cloned()
            .collect();
        self.mentions.fill_in_missing_messages(mentions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn builds_urls_like_cpp() {
        assert_eq!(
            url(None, "pajlada", 800, None, None),
            "https://recent-messages.robotty.de/api/v2/recent-messages/pajlada?limit=800"
        );
        assert_eq!(
            url(Some("http://x/%1?limit=5"), "a", 800, None, None),
            "http://x/a?limit=5",
            "a limit in the template wins"
        );
        assert_eq!(
            url(
                Some(""),
                "a",
                10,
                Some(utc("1970-01-01T00:00:01Z")),
                Some(utc("1970-01-01T00:00:02Z"))
            ),
            "https://recent-messages.robotty.de/api/v2/recent-messages/a?limit=10&after=1000&before=2000"
        );
    }

    #[test]
    fn unescapes_zero_width_joiners() {
        assert_eq!(unescape_zero_width_joiner("a\u{E0002}b"), "a\u{200D}b");
        assert_eq!(
            unescape_zero_width_joiner("\u{E0002}\u{E0002}"),
            "\u{200D}\u{E0002}"
        );
    }

    #[test]
    fn parses_responses() {
        let parsed = parse(
            r#"{"messages":[":a!a@a PRIVMSG #c :hi",""],"error":null,"error_code":"channel_not_joined"}"#,
        )
        .unwrap();
        assert_eq!(parsed.messages.len(), 1);
        assert_eq!(parsed.error_code.as_deref(), Some("channel_not_joined"));
        assert!(parse(r#"{"messages":[]}"#).unwrap().error_code.is_none());
    }

    #[test]
    fn history_goes_first_and_marks_messages() {
        let mut channel = Channel::with_limit("c", 3);
        channel.push(Message::system("connected"));
        let lines: Vec<_> = (1..=4)
            .map(|i| {
                IrcMessage::parse(&format!("@historical=1;id={i} :u!u@u PRIVMSG #c :m{i}")).unwrap()
            })
            .collect();
        let built = channel.build_recent_messages(&lines);
        assert!(built.iter().all(|m| m.history));
        channel.add_messages_at_start(built);
        let texts: Vec<_> = channel.messages.iter().map(|m| &*m.text).collect();
        assert_eq!(texts, ["m3", "m4", "connected"], "only the newest that fit");
        assert!(channel.messages[0].seq < channel.messages[2].seq);
        assert!(channel.messages[1].seq < channel.messages[2].seq);
    }

    #[test]
    fn history_applies_its_own_timeouts() {
        let mut channel = Channel::new("c");
        let lines = [
            "@historical=1;id=1 :bad!bad@bad PRIVMSG #c :spam",
            "@historical=1;ban-duration=60 :tmi.twitch.tv CLEARCHAT #c :bad",
        ]
        .map(|l| IrcMessage::parse(l).unwrap());
        let built = channel.build_recent_messages(&lines);
        assert!(built[0].disabled);
        assert_eq!(built[1].text, "bad has been timed out for 1m.".into());
    }

    #[test]
    fn adds_a_line_when_the_day_changes() {
        let mut channel = Channel::new("c");
        channel.history.last_date = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        // Noon UTC on Dec 9 and 10 are those days in every time zone
        // within ±11h.
        let ms = |d: &str| utc(d).timestamp_millis();
        let lines = [
            format!(
                "@historical=1;rm-received-ts={} :u!u@u PRIVMSG #c :a",
                ms("2026-12-09T12:00:00Z")
            ),
            format!(
                "@historical=1;rm-received-ts={} :u!u@u PRIVMSG #c :b",
                ms("2026-12-09T12:01:00Z")
            ),
            format!(
                "@historical=1;rm-received-ts={} :u!u@u PRIVMSG #c :c",
                ms("2026-12-10T12:00:00Z")
            ),
        ]
        .map(|l| IrcMessage::parse(&l).unwrap());
        let texts: Vec<_> = channel
            .build_recent_messages(&lines)
            .into_iter()
            .map(|m| m.text.to_string())
            .collect();
        assert_eq!(
            texts,
            [
                "Wednesday, December 9, 2026",
                "a",
                "b",
                "Thursday, December 10, 2026",
                "c"
            ]
        );
        // Times come from rm-received-ts.
        assert_eq!(
            channel.history.last_date,
            NaiveDate::from_ymd_opt(2026, 12, 10).unwrap()
        );
    }

    #[test]
    fn reconnect_fills_gaps_in_order() {
        let mut channel = Channel::new("c");
        let line = |id: u32, secs: u32| {
            IrcMessage::parse(&format!(
                "@id={id};tmi-sent-ts={} :u!u@u PRIVMSG #c :m{id}",
                1_000_000 + u64::from(secs) * 1000
            ))
            .unwrap()
        };
        for (id, secs) in [(1, 0), (4, 30)] {
            channel.apply(&TwitchEvent::from_irc(line(id, secs)));
        }
        let missed =
            channel.build_recent_messages(&[line(1, 0), line(2, 10), line(3, 20), line(5, 40)]);
        channel.fill_in_missing_messages(missed);
        let texts: Vec<_> = channel.messages.iter().map(|m| &*m.text).collect();
        assert_eq!(texts, ["m1", "m2", "m3", "m4", "m5"]);
    }

    #[test]
    fn reconnect_requests_only_the_gap() {
        let mut channel = Channel::new("c");
        let t0 = utc("2026-12-11T00:00:00Z");
        assert!(channel.recent_messages_request(None, 800, t0).is_some());
        assert!(
            channel.recent_messages_request(None, 800, t0).is_none(),
            "already loading"
        );
        channel.history.loading = false;
        assert!(
            channel.reconnect_messages_request(None, 800, t0).is_none(),
            "not disconnected"
        );
        channel.mark_disconnected();
        let req = channel
            .reconnect_messages_request(None, 800, utc("2026-12-11T00:00:05Z"))
            .unwrap();
        assert!(req.reconnect && req.jitter);
        assert!(req.url.contains("limit=60&after="), "{}", req.url);
    }

    #[test]
    fn history_gets_highlights_and_goes_to_mentions() {
        let mut state = ChatState::default();
        state.set_login(Some("me"));
        state.open("forsen");
        let lines = vec![
            IrcMessage::parse(
                "@id=a;tmi-sent-ts=1000;rm-received-ts=1000 :x!x@x PRIVMSG #forsen :hey me",
            )
            .unwrap(),
        ];
        let built = state.build_recent_messages("forsen", &lines).unwrap();
        let msg = built.iter().find(|m| m.text == "hey me".into()).unwrap();
        assert!(msg.highlighted && msg.show_in_mentions && msg.history);
        state.add_history_mentions(&built);
        assert_eq!(state.mentions.messages.len(), 1);
        assert!(state.build_recent_messages("other", &lines).is_none());
    }
}
