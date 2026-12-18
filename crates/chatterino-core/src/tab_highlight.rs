//! Tab highlight states: `NotebookTab::HighlightState` and the
//! `ChannelView::tabHighlightRequested` rules that feed it.
//!
//! A tab that isn't selected shows "new messages" when a channel of its
//! splits gets a message, and "highlighted" when the message is a highlight
//! that shows in mentions (`ChannelView::messageAddedAtEnd`).

use std::collections::HashMap;

use crate::{Channel, MENTIONS_CHANNEL, Message};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum HighlightState {
    #[default]
    None,
    NewMessage,
    Highlighted,
}

/// What a new message asks of its tab (`messageAddedAtEnd`); `None` for
/// messages that don't trigger notifications (history).
pub fn request_for(
    message: &Message,
    channel_is_mentions: bool,
    highlight_mentions: bool,
) -> Option<HighlightState> {
    if message.history {
        return None;
    }
    let highlighted = message.highlighted
        && message.show_in_mentions
        && !message.traits.subscription
        && (highlight_mentions || !channel_is_mentions);
    Some(if highlighted {
        HighlightState::Highlighted
    } else {
        HighlightState::NewMessage
    })
}

/// Remembers how far each channel was scanned and the state of each tab.
#[derive(Debug, Default)]
pub struct TabHighlights {
    /// Per channel: its log identity and how many pushes were seen.
    seen: HashMap<String, (u64, u64, u64)>,
    states: HashMap<u64, HighlightState>,
}

impl TabHighlights {
    /// The strongest request among messages added to `channel` since the
    /// last scan. The first scan, and one after the log was restructured
    /// (history inserted), only notes the position.
    pub fn scan(&mut self, channel: &Channel, highlight_mentions: bool) -> HighlightState {
        let log = channel.message_log();
        let key = (log.channel, log.structure, log.pushed);
        let previous = self.seen.insert(channel.name.clone(), key);
        let Some((id, structure, pushed)) = previous else {
            return HighlightState::None;
        };
        if id != log.channel || structure != log.structure {
            return HighlightState::None;
        }
        let new = log.pushed.saturating_sub(pushed) as usize;
        let is_mentions = channel.name == MENTIONS_CHANNEL;
        channel
            .messages
            .iter()
            .rev()
            .take(new)
            .filter_map(|m| request_for(m, is_mentions, highlight_mentions))
            .max()
            .unwrap_or_default()
    }

    /// `NotebookTab::updateHighlightState`: raises a tab's state. Does
    /// nothing for a selected tab, and `NewMessage` does nothing when the
    /// tab's highlights are off.
    pub fn raise(
        &mut self,
        tab: u64,
        selected: bool,
        highlights_enabled: bool,
        to: HighlightState,
    ) {
        if selected {
            self.states.remove(&tab);
            return;
        }
        if to == HighlightState::None || (to == HighlightState::NewMessage && !highlights_enabled) {
            return;
        }
        let state = self.states.entry(tab).or_default();
        *state = (*state).max(to);
    }

    pub fn state(&self, tab: u64) -> HighlightState {
        self.states.get(&tab).copied().unwrap_or_default()
    }

    /// Drops the state of tabs that no longer exist.
    pub fn retain_tabs(&mut self, alive: impl Fn(u64) -> bool) {
        self.states.retain(|tab, _| alive(*tab));
    }

    /// Forgets a closed channel's position.
    pub fn retain_channels(&mut self, alive: impl Fn(&str) -> bool) {
        self.seen.retain(|name, _| alive(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(highlighted: bool, history: bool) -> Message {
        let mut m = Message::system("x");
        m.highlighted = highlighted;
        m.show_in_mentions = highlighted;
        m.history = history;
        m
    }

    #[test]
    fn first_scan_only_notes_position() {
        let mut tabs = TabHighlights::default();
        let mut channel = Channel::new("a");
        channel.push(msg(false, false));
        assert_eq!(tabs.scan(&channel, true), HighlightState::None);
        assert_eq!(tabs.scan(&channel, true), HighlightState::None);
        channel.push(msg(false, false));
        assert_eq!(tabs.scan(&channel, true), HighlightState::NewMessage);
        channel.push(msg(false, false));
        channel.push(msg(true, false));
        assert_eq!(tabs.scan(&channel, true), HighlightState::Highlighted);
    }

    #[test]
    fn history_does_not_trigger() {
        let mut tabs = TabHighlights::default();
        let mut channel = Channel::new("a");
        tabs.scan(&channel, true);
        channel.push(msg(true, true));
        assert_eq!(tabs.scan(&channel, true), HighlightState::None);
    }

    #[test]
    fn mentions_channel_respects_the_setting() {
        let mut tabs = TabHighlights::default();
        let mut mentions = Channel::new(MENTIONS_CHANNEL);
        mentions.name = MENTIONS_CHANNEL.to_owned();
        tabs.scan(&mentions, false);
        mentions.push(msg(true, false));
        assert_eq!(tabs.scan(&mentions, false), HighlightState::NewMessage);
        mentions.push(msg(true, false));
        assert_eq!(tabs.scan(&mentions, true), HighlightState::Highlighted);
    }

    #[test]
    fn tab_states_follow_the_cpp_rules() {
        let mut tabs = TabHighlights::default();
        tabs.raise(1, false, false, HighlightState::NewMessage);
        assert_eq!(tabs.state(1), HighlightState::None, "highlights off");
        tabs.raise(1, false, false, HighlightState::Highlighted);
        assert_eq!(tabs.state(1), HighlightState::Highlighted);
        tabs.raise(1, false, true, HighlightState::NewMessage);
        assert_eq!(tabs.state(1), HighlightState::Highlighted, "stays");
        tabs.raise(1, true, true, HighlightState::NewMessage);
        assert_eq!(tabs.state(1), HighlightState::None, "selected clears");
    }
}
