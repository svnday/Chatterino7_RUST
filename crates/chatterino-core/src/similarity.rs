//! Similar-message detection (`messages/MessageSimilarity.cpp`): a new
//! message is "similar" when it shares a long enough common substring with
//! one of the last few messages in the channel.

use crate::message::Message;

/// The `similarity/*` settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimilarityOptions {
    /// `similarityEnabled`.
    pub enabled: bool,
    /// `colorSimilarDisabled`: grey out similar messages.
    pub color_disabled: bool,
    /// `hideSimilarBySameUser`: only compare with the same sender.
    pub by_same_user: bool,
    /// `hideSimilarMyself`: also check our own messages.
    pub hide_myself: bool,
    /// `shownSimilarTriggerHighlights`.
    pub shown_trigger_highlights: bool,
    /// `hideSimilar`: similar messages are not displayed.
    pub hide: bool,
    /// `similarityPercentage`.
    pub percentage: f32,
    /// `hideSimilarMaxDelay`, in seconds.
    pub max_delay: i32,
    /// `hideSimilarMaxMessagesToCheck`.
    pub max_messages: i32,
}

impl Default for SimilarityOptions {
    /// Disabled, with the C++ defaults for the rest.
    fn default() -> Self {
        Self {
            enabled: false,
            color_disabled: true,
            by_same_user: true,
            hide_myself: false,
            shown_trigger_highlights: false,
            hide: false,
            percentage: 0.9,
            max_delay: 5,
            max_messages: 3,
        }
    }
}

impl SimilarityOptions {
    /// `!msg->flags.has(Similar) || (!hideSimilar &&
    /// shownSimilarTriggerHighlights)`: whether the message may play its
    /// highlight sound.
    pub fn triggers_highlights(&self, similar: bool) -> bool {
        !similar || (!self.hide && self.shown_trigger_highlights)
    }
}

/// `relativeSimilarity`: the longest common substring (in UTF-16 units, as
/// `QStringView`) over the longer length.
pub fn relative_similarity(a: &str, b: &str) -> f32 {
    let a: Vec<u16> = a.encode_utf16().collect();
    let b: Vec<u16> = b.encode_utf16().collect();
    // Longest common substring, one row at a time.
    let mut prev = vec![0usize; b.len()];
    let mut cur = vec![0usize; b.len()];
    let mut z = 0;
    for (i, &x) in a.iter().enumerate() {
        for (j, &y) in b.iter().enumerate() {
            cur[j] = if x == y {
                if i == 0 || j == 0 { 1 } else { prev[j - 1] + 1 }
            } else {
                0
            };
            z = z.max(cur[j]);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    if z == 0 {
        return 0.0;
    }
    z as f32 / a.len().max(b.len()).max(1) as f32
}

/// `inMessages`: the highest similarity to the last `max_messages` of
/// `previous` (oldest first), stopping at the first one `max_delay` or
/// more seconds older than `msg`.
fn in_messages<'a>(
    msg: &Message,
    previous: impl DoubleEndedIterator<Item = &'a Message>,
    options: &SimilarityOptions,
) -> f32 {
    let mut best = 0.0f32;
    let take = usize::try_from(options.max_messages).unwrap_or(0);
    for prev in previous.rev().take(take) {
        if (msg.time - prev.time).num_seconds() >= i64::from(options.max_delay) {
            break;
        }
        if options.by_same_user && msg.sender_login != prev.sender_login {
            continue;
        }
        best = best.max(relative_similarity(&msg.text, &prev.text));
    }
    best
}

/// `setSimilarityFlags`: whether `msg` is similar to one of `previous`
/// (oldest first). `me` is our login; our own messages are skipped unless
/// `hideSimilarMyself`.
pub fn is_similar<'a>(
    msg: &Message,
    previous: impl DoubleEndedIterator<Item = &'a Message>,
    me: Option<&str>,
    options: &SimilarityOptions,
) -> bool {
    if !options.enabled {
        return false;
    }
    let is_myself = match (&msg.sender_login, me) {
        (Some(login), Some(me)) => login.eq_ignore_ascii_case(me),
        _ => false,
    };
    if is_myself && !options.hide_myself {
        return false;
    }
    in_messages(msg, previous, options) > options.percentage
}

/// Sets `similar` (and `disabled` with `colorSimilarDisabled`) on `msg`.
pub fn apply<'a>(
    msg: &mut Message,
    previous: impl DoubleEndedIterator<Item = &'a Message>,
    me: Option<&str>,
    options: &SimilarityOptions,
) {
    if is_similar(msg, previous, me, options) {
        msg.similar = true;
        if options.color_disabled {
            msg.disabled = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Local};

    fn chat(login: &str, text: &str, secs: i64) -> Message {
        let mut m = Message::system(text);
        m.sender_login = Some(login.into());
        m.time = Local::now() + Duration::seconds(secs);
        m
    }

    fn on() -> SimilarityOptions {
        SimilarityOptions {
            enabled: true,
            ..SimilarityOptions::default()
        }
    }

    #[test]
    fn relative_similarity_matches_cpp() {
        // tests/src/MessageSimilarity.cpp-style cases.
        assert_eq!(relative_similarity("", ""), 0.0);
        assert_eq!(relative_similarity("abc", "xyz"), 0.0);
        assert_eq!(relative_similarity("abc", "abc"), 1.0);
        assert_eq!(relative_similarity("abcd", "abxx"), 0.5);
        assert_eq!(relative_similarity("ab", "xxabxxxxxx"), 0.2);
        // Longest *substring*, not subsequence.
        assert_eq!(relative_similarity("abXcd", "abcd"), 0.4);
    }

    #[test]
    fn disabled_flags_nothing() {
        let prev = [chat("a", "hello there", 0)];
        let mut m = chat("a", "hello there", 1);
        apply(&mut m, prev.iter(), None, &SimilarityOptions::default());
        assert!(!m.similar);
    }

    #[test]
    fn flags_and_greys_out() {
        let prev = [chat("a", "hello there", 0)];
        let mut m = chat("a", "hello there", 1);
        apply(&mut m, prev.iter(), None, &on());
        assert!(m.similar && m.disabled);
        let mut m = chat("a", "hello there", 1);
        let o = SimilarityOptions {
            color_disabled: false,
            ..on()
        };
        apply(&mut m, prev.iter(), None, &o);
        assert!(m.similar && !m.disabled);
    }

    #[test]
    fn threshold_is_exclusive() {
        let prev = [chat("a", "0123456789", 0)];
        let mut m = chat("a", "012345678x", 1);
        // 9/10 = 0.9 is not > 0.9.
        apply(&mut m, prev.iter(), None, &on());
        assert!(!m.similar);
    }

    #[test]
    fn same_user_only() {
        let prev = [chat("a", "hello there", 0)];
        let mut m = chat("b", "hello there", 1);
        apply(&mut m, prev.iter(), None, &on());
        assert!(!m.similar);
        let o = SimilarityOptions {
            by_same_user: false,
            ..on()
        };
        apply(&mut m, prev.iter(), None, &o);
        assert!(m.similar);
    }

    #[test]
    fn max_delay_stops_the_search() {
        let prev = [chat("a", "hello there", 0)];
        let mut m = chat("a", "hello there", 5);
        apply(&mut m, prev.iter(), None, &on());
        assert!(!m.similar, "5s or more apart");
        let mut m = chat("a", "hello there", 4);
        apply(&mut m, prev.iter(), None, &on());
        assert!(m.similar);
    }

    #[test]
    fn only_the_last_n_messages_count() {
        let prev = [
            chat("a", "hello there", 0),
            chat("a", "one", 1),
            chat("a", "two", 1),
            chat("a", "three", 1),
        ];
        let mut m = chat("a", "hello there", 2);
        apply(&mut m, prev.iter(), None, &on());
        assert!(!m.similar, "default checks 3");
        let o = SimilarityOptions {
            max_messages: 4,
            ..on()
        };
        apply(&mut m, prev.iter(), None, &o);
        assert!(m.similar);
    }

    #[test]
    fn delay_break_ends_the_loop_not_just_the_message() {
        // Newest first: the newest is within the delay but different, the
        // one before is too old, so the oldest (identical) is never seen.
        let prev = [
            chat("a", "hello there", 0),
            chat("a", "old", 1),
            chat("a", "different", 8),
        ];
        let mut m = chat("a", "hello there", 9);
        let o = SimilarityOptions {
            max_delay: 5,
            ..on()
        };
        apply(&mut m, prev.iter(), None, &o);
        assert!(!m.similar);
    }

    #[test]
    fn own_messages_are_skipped_unless_asked() {
        let prev = [chat("me", "hello there", 0)];
        let mut m = chat("me", "hello there", 1);
        apply(&mut m, prev.iter(), Some("Me"), &on());
        assert!(!m.similar);
        let o = SimilarityOptions {
            hide_myself: true,
            ..on()
        };
        apply(&mut m, prev.iter(), Some("Me"), &o);
        assert!(m.similar);
    }

    #[test]
    fn highlights_trigger_rules() {
        let mut o = on();
        assert!(o.triggers_highlights(false));
        assert!(!o.triggers_highlights(true));
        o.shown_trigger_highlights = true;
        assert!(o.triggers_highlights(true));
        o.hide = true;
        assert!(!o.triggers_highlights(true));
    }
}
