//! Users joining and leaving a channel (`showJoins`, `showParts`):
//! `IrcMessageHandler::handleJoinMessage` / `handlePartMessage` and
//! `ChannelChatters::addJoinedUser` / `addPartedUser`, which list the
//! users who came or went within half a second in one message.

use std::time::{Duration, Instant};

use chatterino_twitch::TwitchEvent;

use crate::ignores::IgnoreParams;
use crate::{ChatState, Message};

/// How long names gather before their message is added.
pub const MERGE_DELAY: Duration = Duration::from_millis(500);

/// Which of the lists to show.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MembershipOptions {
    pub joins: bool,
    pub parts: bool,
}

/// A channel's users waiting to be listed, with when each list started.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Pending {
    joined: Vec<String>,
    joined_since: Option<Instant>,
    parted: Vec<String>,
    parted_since: Option<Instant>,
}

impl ChatState {
    /// A `JOIN` or `PART` from someone else, with the setting for it on,
    /// adds them to the channel's list.
    pub(crate) fn on_membership(&mut self, event: &TwitchEvent, now: Instant) {
        let (channel, login, join) = match event {
            TwitchEvent::Join { channel, login } => (channel, login, true),
            TwitchEvent::Part { channel, login } => (channel, login, false),
            _ => return,
        };
        let wanted = if join {
            self.membership.joins
        } else {
            self.membership.parts
        };
        // Our own join or part (the anonymous user's when logged out).
        // Reading anonymously while logged in joins as a justinfan too.
        let own = login.starts_with("justinfan")
            || self
                .login
                .as_deref()
                .is_some_and(|me| login.eq_ignore_ascii_case(me));
        if !wanted || own {
            return;
        }
        let ignores = &self.ignores;
        let Some(c) = self.channels.iter_mut().find(|c| &c.name == channel) else {
            return;
        };
        if ignores.is_ignored(&IgnoreParams {
            message: "",
            user_id: "",
            user_login: login,
            is_mod: c.is_mod,
            is_broadcaster: c.is_broadcaster(),
        }) {
            return;
        }
        let pending = c.membership.get_or_insert_default();
        let (list, since) = if join {
            (&mut pending.joined, &mut pending.joined_since)
        } else {
            (&mut pending.parted, &mut pending.parted_since)
        };
        list.push(login.clone());
        since.get_or_insert(now);
    }

    /// Adds the lists that have waited [`MERGE_DELAY`]. Returns how long
    /// until the next one is due, if any is waiting.
    pub fn flush_membership(&mut self, now: Instant) -> Option<Duration> {
        let mut next: Option<Duration> = None;
        for c in &mut self.channels {
            let Some(pending) = c.membership.as_deref_mut() else {
                continue;
            };
            let mut messages = Vec::new();
            for (prefix, list, since) in [
                (
                    "Users joined:",
                    &mut pending.joined,
                    &mut pending.joined_since,
                ),
                (
                    "Users parted:",
                    &mut pending.parted,
                    &mut pending.parted_since,
                ),
            ] {
                let Some(start) = *since else {
                    continue;
                };
                let due = start + MERGE_DELAY;
                if now < due {
                    let wait = due - now;
                    next = Some(next.map_or(wait, |n| n.min(wait)));
                    continue;
                }
                *since = None;
                let mut users = std::mem::take(list);
                users.sort();
                messages.push(list_message(prefix, &users, &c.user_colors));
            }
            if pending.joined_since.is_none() && pending.parted_since.is_none() {
                c.membership = None;
            }
            for msg in messages {
                c.push(msg);
            }
        }
        next
    }
}

/// `makeListOfUsersMessage(prefix, users, channel, {Collapsed})`.
fn list_message(
    prefix: &str,
    users: &[String],
    colors: &std::collections::HashMap<String, crate::Rgb>,
) -> Message {
    let users: Vec<(String, String)> = users.iter().map(|u| (u.clone(), u.clone())).collect();
    let mut msg = crate::moderation::list_of_users_message(prefix, &users, colors);
    msg.no_notification = true;
    msg.traits.collapsed = true;
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_and_parts_are_listed_together_after_a_moment() {
        let mut state = ChatState::default();
        state.open("forsen");
        state.set_login(Some("me"));
        let start = Instant::now();
        let join = |login: &str| TwitchEvent::Join {
            channel: "forsen".into(),
            login: login.into(),
        };
        let part = TwitchEvent::Part {
            channel: "forsen".into(),
            login: "zed".into(),
        };
        // Off by default.
        state.on_membership(&join("bob"), start);
        assert_eq!(state.flush_membership(start + MERGE_DELAY), None);

        state.membership = MembershipOptions {
            joins: true,
            parts: false,
        };
        state.on_membership(&join("bob"), start);
        state.on_membership(&join("me"), start);
        state.on_membership(&join("alice"), start + Duration::from_millis(100));
        state.on_membership(&part, start);
        assert!(state.flush_membership(start).is_some());
        let before = state.channel("forsen").unwrap().messages.len();
        assert_eq!(state.flush_membership(start + MERGE_DELAY), None);
        let c = state.channel("forsen").unwrap();
        assert_eq!(c.messages.len(), before + 1);
        let msg = c.messages.back().unwrap();
        assert_eq!(&*msg.text, "Users joined: alice, bob");
        assert!(msg.traits.collapsed && msg.no_notification);
    }
}
