//! Tab completion and the input history of a split's input
//! (`SplitInput.cpp`'s Tab and Up / Down handling, `TabCompletionModel.cpp`).

use chatterino_core::completion::{self, CompletionSources, TabCompletion};
use chatterino_core::input_history::InputHistory;
use chatterino_core::layout::SplitId;
use chatterino_session::commands;
use gpui::{Context, Entity, Subscription};

use super::{ChatWindow, split_channel_name};
use crate::input::{ChatInput, InputEvent};

/// A split's input and what it remembers between keys.
pub(super) struct SplitInput {
    pub(super) input: Entity<ChatInput>,
    _subscriptions: [Subscription; 2],
    /// The completion Tab is cycling through, until the text changes.
    tab: Option<TabCompletion>,
    history: InputHistory,
}

impl SplitInput {
    pub(super) fn new(input: Entity<ChatInput>, subscriptions: [Subscription; 2]) -> Self {
        Self {
            input,
            _subscriptions: subscriptions,
            tab: None,
            history: InputHistory::default(),
        }
    }
}

/// One Tab press: starts a completion or steps the running one, and
/// gives the new text and cursor (in characters) when there is a match.
fn complete(
    text: &str,
    cursor: usize,
    tab: &mut Option<TabCompletion>,
    forward: bool,
    sources: &CompletionSources<'_>,
) -> Option<(String, usize)> {
    match tab.as_mut() {
        Some(tab) => tab.step(forward),
        None => {
            let (query, _) = completion::text_under_cursor(text, cursor);
            if query.chars().count() <= 1 {
                return None;
            }
            let first = completion::is_first_word(text, cursor, "");
            let completions = completion::tab_completions(&query, first, sources);
            // An empty list still counts as a completion in progress.
            *tab = Some(TabCompletion {
                completions,
                row: 0,
            });
        }
    }
    let current = tab.as_ref()?.current()?;
    Some(completion::insert_tab_completion(text, cursor, current))
}

impl ChatWindow {
    pub(super) fn input_event(
        &mut self,
        split: SplitId,
        event: InputEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Edited => {
                if let Some(entry) = self.inputs.get_mut(&split) {
                    entry.tab = None;
                }
            }
            InputEvent::Complete(forward) => self.tab_complete(split, forward, cx),
            InputEvent::History(up) => {
                let Some(entry) = self.inputs.get_mut(&split) else {
                    return;
                };
                let text = entry.input.read(cx).text().to_owned();
                let step = if up {
                    entry.history.previous(&text)
                } else {
                    entry.history.next(&text)
                };
                let Some(step) = step else {
                    return;
                };
                let text = match step.text {
                    Some(new) => {
                        entry.tab = None;
                        new
                    }
                    None if step.cursor_to_end => text,
                    None => return,
                };
                entry.input.update(cx, |input, cx| {
                    let cursor = if step.cursor_to_end {
                        usize::MAX
                    } else {
                        input.cursor_chars()
                    };
                    input.set_text_and_cursor(&text, cursor, cx);
                });
            }
        }
    }

    fn tab_complete(&mut self, split: SplitId, forward: bool, cx: &mut Context<Self>) {
        let channel = self
            .session
            .layout
            .windows
            .iter()
            .flat_map(|window| &window.tabs)
            .flat_map(|tab| tab.splits.splits())
            .find(|s| s.id == split)
            .and_then(split_channel_name);
        let Some(channel) = channel.and_then(|name| self.session.state.channel(&name)) else {
            return;
        };
        let Some(entry) = self.inputs.get_mut(&split) else {
            return;
        };
        let (text, cursor) = {
            let input = entry.input.read(cx);
            (input.text().to_owned(), input.cursor_chars())
        };
        let sources = CompletionSources {
            channel,
            commands: &commands::completion_items(&self.commands),
            settings: chatterino_session::completion_settings(&self.session.settings),
        };
        if let Some((text, cursor)) = complete(&text, cursor, &mut entry.tab, forward, &sources) {
            entry.input.update(cx, |input, cx| {
                input.set_text_and_cursor(&text, cursor, cx);
            });
        }
    }

    /// `SplitInput::postMessageSend`: the sent line joins the history.
    pub(super) fn sent(&mut self, split: SplitId, text: &str) {
        if let Some(entry) = self.inputs.get_mut(&split) {
            entry.history.push(text);
            entry.history.clear_draft();
            entry.tab = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use chatterino_core::Channel;
    use chatterino_core::completion::{CommandItem, CompletionSettings};

    use super::*;

    #[test]
    fn tab_cycles_through_the_matching_commands() {
        let channel = Channel::new("forsen");
        let commands: Vec<CommandItem> = ["ban", "banid", "me"]
            .iter()
            .map(|name| CommandItem {
                name: (*name).to_owned(),
                prefix: "/".to_owned(),
            })
            .collect();
        let sources = CompletionSources {
            channel: &channel,
            commands: &commands,
            settings: CompletionSettings::default(),
        };
        let mut tab = None;
        let (first, cursor) = complete("/ba", 3, &mut tab, true, &sources).unwrap();
        assert!(first.starts_with("/ban"), "{first}");
        let (second, cursor) = complete(&first, cursor, &mut tab, true, &sources).unwrap();
        assert_ne!(first, second);
        assert!(second.starts_with("/ban"), "{second}");
        let (back, _) = complete(&second, cursor, &mut tab, false, &sources).unwrap();
        assert_eq!(back, first);
    }

    #[test]
    fn one_letter_does_not_complete() {
        let channel = Channel::new("forsen");
        let sources = CompletionSources {
            channel: &channel,
            commands: &[],
            settings: CompletionSettings::default(),
        };
        let mut tab = None;
        assert_eq!(complete("a", 1, &mut tab, true, &sources), None);
        assert!(tab.is_none());
    }
}
