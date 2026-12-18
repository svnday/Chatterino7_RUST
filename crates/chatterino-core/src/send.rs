//! What happens to a message between the input box and the connection.
//!
//! Ported from `TwitchChannel::prepareMessage` and
//! `TwitchIrcServer::prepareToSend`.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Appended to a repeated message that has no space to double. Twitch drops
/// a message identical to your previous one, and this makes it differ
/// without changing how it looks. (`MAGIC_MESSAGE_SUFFIX` in C++.)
pub const MAGIC_MESSAGE_SUFFIX: &str = " \u{034f}";

/// Cleans up a message before sending, like `TwitchChannel::prepareMessage`:
/// trims it and collapses runs of whitespace (`QString::simplified`). When
/// `allow_duplicates` is on and the message repeats `last_sent`, it is
/// changed just enough that Twitch accepts it: the first space that is part
/// of the message text is doubled, or the magic suffix is added. Users with
/// a high rate limit (mods, VIPs, the broadcaster) may repeat themselves, so
/// they are left alone.
///
/// Returns an empty string for a message with nothing in it.
///
/// `:smile:` short codes are replaced by the emoji first.
pub fn prepare_message(
    text: &str,
    last_sent: &str,
    high_rate_limit: bool,
    allow_duplicates: bool,
) -> String {
    let text = crate::emoji::replace_short_codes(text);
    let mut message = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if message.is_empty() || high_rate_limit || !allow_duplicates || message != last_sent {
        return message;
    }
    // Twitch treats a leading `/` or `.` as a command and drops the first
    // space, so doubling that one would change nothing.
    let mut spaces = message.match_indices(' ').map(|(i, _)| i);
    let space = if message.starts_with(['/', '.']) {
        spaces.nth(1)
    } else {
        spaces.next()
    };
    match space {
        Some(i) => message.insert(i, ' '),
        None => message.push_str(MAGIC_MESSAGE_SUFFIX),
    }
    message
}

/// Why [`SendLimiter::check`] refused a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendRefused {
    /// Show this system message.
    Show(&'static str),
    /// Refused, but the same warning was shown less than 30 s ago.
    Quiet,
}

/// Keeps us under Twitch's chat rate limits, like
/// `TwitchIrcServer::prepareToSend`. Normal users get 19 messages per 32 s,
/// at least 1.1 s apart; mods, VIPs and broadcasters get 99, 100 ms apart.
/// The two kinds are counted separately, as in Chatterino.
#[derive(Debug, Default)]
pub struct SendLimiter {
    normal: VecDeque<Instant>,
    high: VecDeque<Instant>,
    last_speed_warning: Option<Instant>,
    last_amount_warning: Option<Instant>,
}

impl SendLimiter {
    /// Checks whether a message may be sent now, and records it if so.
    pub fn check(&mut self, high_rate_limit: bool, now: Instant) -> Result<(), SendRefused> {
        let (sent, max_count, min_gap) = if high_rate_limit {
            (&mut self.high, 99, Duration::from_millis(100))
        } else {
            (&mut self.normal, 19, Duration::from_millis(1100))
        };

        if sent.back().is_some_and(|last| *last + min_gap > now) {
            return Err(warn(
                &mut self.last_speed_warning,
                now,
                "You are sending messages too quickly.",
            ));
        }
        while sent
            .front()
            .is_some_and(|first| *first + Duration::from_secs(32) < now)
        {
            sent.pop_front();
        }
        if sent.len() >= max_count {
            return Err(warn(
                &mut self.last_amount_warning,
                now,
                "You are sending too many messages.",
            ));
        }
        sent.push_back(now);
        Ok(())
    }
}

fn warn(last: &mut Option<Instant>, now: Instant, text: &'static str) -> SendRefused {
    if last.is_some_and(|t| t + Duration::from_secs(30) >= now) {
        return SendRefused::Quiet;
    }
    *last = Some(now);
    SendRefused::Show(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplifies_whitespace() {
        assert_eq!(prepare_message("  a \t b\n c  ", "", false, true), "a b c");
        assert_eq!(prepare_message(" \n ", "", false, true), "");
    }

    #[test]
    fn makes_repeated_messages_differ() {
        assert_eq!(prepare_message("a b c", "a b c", false, true), "a  b c");
        assert_eq!(
            prepare_message("OkayChamp", "OkayChamp", false, true),
            "OkayChamp \u{034f}"
        );
        // The first space after a command is eaten by Twitch.
        assert_eq!(
            prepare_message("/me a b", "/me a b", false, true),
            "/me a  b"
        );
        assert_eq!(prepare_message(". .a b", ". .a b", false, true), ". .a  b");
        assert_eq!(
            prepare_message("/me hi", "/me hi", false, true),
            "/me hi \u{034f}"
        );
    }

    #[test]
    fn leaves_repeats_alone_when_not_needed() {
        assert_eq!(prepare_message("a b", "a b", true, true), "a b");
        assert_eq!(prepare_message("a b", "a b", false, false), "a b");
        assert_eq!(prepare_message("a b", "a c", false, true), "a b");
    }

    #[test]
    fn limits_how_fast_normal_users_send() {
        let mut limiter = SendLimiter::default();
        let t0 = Instant::now();
        assert_eq!(limiter.check(false, t0), Ok(()));
        assert_eq!(
            limiter.check(false, t0 + Duration::from_millis(500)),
            Err(SendRefused::Show("You are sending messages too quickly."))
        );
        assert_eq!(
            limiter.check(false, t0 + Duration::from_millis(600)),
            Err(SendRefused::Quiet)
        );
        assert_eq!(
            limiter.check(false, t0 + Duration::from_millis(1100)),
            Ok(())
        );
        // Mods are counted separately and may send 100 ms apart.
        assert_eq!(
            limiter.check(true, t0 + Duration::from_millis(1100)),
            Ok(())
        );
        assert_eq!(
            limiter.check(true, t0 + Duration::from_millis(1200)),
            Ok(())
        );
    }

    #[test]
    fn limits_how_many_messages_are_sent() {
        let mut limiter = SendLimiter::default();
        let t0 = Instant::now();
        let at = |i: u64| t0 + Duration::from_millis(1100 * i);
        for i in 0..19 {
            assert_eq!(limiter.check(false, at(i)), Ok(()), "message {i}");
        }
        assert_eq!(
            limiter.check(false, at(19)),
            Err(SendRefused::Show("You are sending too many messages."))
        );
        // 32 s after the first message, it no longer counts.
        assert_eq!(
            limiter.check(false, t0 + Duration::from_millis(32_100)),
            Ok(())
        );
    }
}
