//! Tab completion and the input history of a split's input
//! (`SplitInput.cpp`'s Tab and Up / Down handling, `TabCompletionModel.cpp`).

use chatterino_core::completion::{self, CompletionSources, TabCompletion};
use chatterino_core::input_history::InputHistory;
use chatterino_core::layout::SplitId;
use chatterino_session::commands;
use gpui::{
    Context, Div, Entity, Focusable, SharedString, Subscription, Window, div, prelude::*, px,
};

use super::{ChatWindow, split_channel_name};
use crate::input::{ChatInput, InputEvent};
use crate::message::theme_color;

/// A split's input and what it remembers between keys.
pub(super) struct SplitInput {
    pub(super) input: Entity<ChatInput>,
    _subscriptions: [Subscription; 3],
    /// The completion Tab is cycling through, until the text changes.
    tab: Option<TabCompletion>,
    history: InputHistory,
    /// The message the next send replies to (`SplitInput::replyTarget_`).
    reply: Option<ReplyTo>,
}

/// The target of an inline reply.
pub(super) struct ReplyTo {
    pub(super) id: String,
    display_name: String,
    /// The message answered, shown above the input.
    text: String,
    color: chatterino_core::Rgb,
}

impl ReplyTo {
    /// The `@name` the input starts with while replying.
    fn prefix(&self) -> String {
        format!("@{}", self.display_name)
    }

    /// The text to send: what was typed without `@name` and one space.
    pub(super) fn message(&self, text: &str) -> String {
        let skip = self.display_name.chars().count() + 1;
        let at = text.char_indices().nth(skip).map_or(text.len(), |(i, _)| i);
        let text = &text[at..];
        text.strip_prefix(' ').unwrap_or(text).to_owned()
    }

    /// Whether `text` still starts with `@name` followed by a space or
    /// nothing; otherwise the reply ends (`SplitInput::updateUi`).
    pub(super) fn kept_by(&self, text: &str) -> bool {
        text.strip_prefix(&self.prefix())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    }
}

/// `SplitInput::setReply`'s text: the old reply's `@name` goes, the new
/// one's comes first.
fn reply_text(text: &str, old: Option<&str>, new: Option<&str>) -> String {
    let mut plain = text.trim().to_owned();
    if let Some(old) = old {
        if plain.starts_with(old) {
            plain.drain(..old.len());
        }
        plain = plain.trim().to_owned();
    }
    let Some(new) = new else {
        return plain;
    };
    // "@StreamerFan" stays when replying to "@Streamer".
    if let Some(rest) = plain.strip_prefix(new) {
        match rest.chars().next() {
            None => plain.clear(),
            Some(',' | ' ') => plain = rest[1..].to_owned(),
            Some(_) => {}
        }
    }
    let gap = if !plain.is_empty() && !plain.starts_with(' ') {
        " "
    } else {
        ""
    };
    format!("{new}{gap}{plain} ")
}

impl SplitInput {
    pub(super) fn new(input: Entity<ChatInput>, subscriptions: [Subscription; 3]) -> Self {
        Self {
            input,
            _subscriptions: subscriptions,
            tab: None,
            history: InputHistory::default(),
            reply: None,
        }
    }

    /// Ends the reply once the text no longer starts with its `@name`.
    fn check_reply(&mut self, text: &str) {
        if self.reply.as_ref().is_some_and(|r| !r.kept_by(text)) {
            self.reply = None;
        }
    }

    /// The reply the send that is under way answers; it ends with it.
    pub(super) fn take_reply(&mut self) -> Option<ReplyTo> {
        self.reply.take()
    }
}

/// One Tab press: starts a completion or steps the running one, and
/// gives the new text and cursor (in characters) when there is a match.
fn complete(
    text: &str,
    cursor: usize,
    tab: &mut Option<TabCompletion>,
    forward: bool,
    ignored_prefix: &str,
    sources: &CompletionSources<'_>,
) -> Option<(String, usize)> {
    match tab.as_mut() {
        Some(tab) => tab.step(forward),
        None => {
            let (query, _) = completion::text_under_cursor(text, cursor);
            if query.chars().count() <= 1 {
                return None;
            }
            let first = completion::is_first_word(text, cursor, ignored_prefix);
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
                    let text = entry.input.read(cx).text().to_owned();
                    entry.check_reply(&text);
                    cx.notify();
                }
            }
            InputEvent::Complete(forward) => self.tab_complete(split, forward, cx),
            InputEvent::EmotePicker => self.toggle_emote_picker(split, cx),
            InputEvent::Copy => self.copy_selection(cx),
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
                let Some(text) = step.text else {
                    return;
                };
                entry.tab = None;
                entry.check_reply(&text);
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
        // A reply's `@name ` doesn't count as the first word.
        let prefix = entry
            .reply
            .as_ref()
            .map(|reply| format!("{} ", reply.prefix()))
            .unwrap_or_default();
        let done = complete(&text, cursor, &mut entry.tab, forward, &prefix, &sources);
        if let Some((text, cursor)) = done {
            entry.input.update(cx, |input, cx| {
                input.set_text_and_cursor(&text, cursor, cx);
            });
            entry.check_reply(&text);
            cx.notify();
        }
    }

    /// `ChannelView::setInputReply`: the next message from `split`
    /// answers the message with this id.
    pub(super) fn set_input_reply(
        &mut self,
        split: SplitId,
        message_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self
            .session
            .layout
            .windows
            .iter()
            .flat_map(|window| &window.tabs)
            .flat_map(|tab| tab.splits.splits())
            .find(|s| s.id == split)
            .and_then(split_channel_name);
        let Some(channel) = name.and_then(|name| self.session.state.channel(&name)) else {
            return;
        };
        let message = channel
            .find_message(message_id)
            .or_else(|| channel.threads.get(message_id).map(|t| t.root.clone()));
        let Some(message) = message else {
            return;
        };
        let target = ReplyTo {
            id: message_id.to_owned(),
            display_name: message.sender.display_name.to_string(),
            text: message.text.trim().to_owned(),
            color: message.name_color,
        };
        self.set_reply(split, Some(target), cx);
        if let Some(entry) = self.inputs.get(&split) {
            window.focus(&entry.input.read(cx).focus_handle(cx), cx);
        }
    }

    /// `SplitInput::setReply`; `None` ends the reply.
    pub(super) fn set_reply(
        &mut self,
        split: SplitId,
        target: Option<ReplyTo>,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.inputs.get_mut(&split) else {
            return;
        };
        let old = entry.reply.take().map(|r| r.prefix());
        let new = target.as_ref().map(ReplyTo::prefix);
        if old.is_some() || new.is_some() {
            entry.input.update(cx, |input, cx| {
                let text = reply_text(input.text(), old.as_deref(), new.as_deref());
                input.set_text_and_cursor(&text, usize::MAX, cx);
            });
            entry.tab = None;
        }
        entry.reply = target;
        cx.notify();
    }

    /// The "Replying to @name" line above the input and its cancel
    /// button (`SplitInput`'s `replyWrapper`).
    pub(super) fn reply_bar(&self, split: SplitId, cx: &mut Context<Self>) -> Option<Div> {
        let reply = self.inputs.get(&split)?.reply.as_ref()?;
        let splits = &self.theme.splits;
        let [r, g, b] = reply.color;
        let name_color = gpui::rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b));
        let quote = div()
            .w_full()
            .flex()
            .gap_x(px(4.0))
            .overflow_hidden()
            .child(
                div()
                    .flex_none()
                    .text_color(name_color)
                    .child(SharedString::from(format!("{}:", reply.display_name))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(reply.text.clone())),
            );
        let cancel = div()
            .id(("cancel-reply", split))
            .px(px(4.0))
            .cursor_pointer()
            .child("\u{00d7}")
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_reply(split, None, cx);
            }));
        let top = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(SharedString::from(format!(
                "Replying to @{}",
                reply.display_name
            )))
            .child(cancel);
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .flex_none()
                .px(px(8.0))
                .pt(px(4.0))
                .text_size(px(11.0))
                .text_color(theme_color(splits.header.text))
                .bg(theme_color(splits.input.background))
                .child(top)
                .child(quote),
        )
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
        let (first, cursor) = complete("/ba", 3, &mut tab, true, "", &sources).unwrap();
        assert!(first.starts_with("/ban"), "{first}");
        let (second, cursor) = complete(&first, cursor, &mut tab, true, "", &sources).unwrap();
        assert_ne!(first, second);
        assert!(second.starts_with("/ban"), "{second}");
        let (back, _) = complete(&second, cursor, &mut tab, false, "", &sources).unwrap();
        assert_eq!(back, first);
    }

    #[test]
    fn reply_prefix_comes_and_goes() {
        assert_eq!(reply_text("", None, Some("@Bob")), "@Bob ");
        assert_eq!(reply_text("hi", None, Some("@Bob")), "@Bob hi ");
        // Already mentioned: not doubled.
        assert_eq!(reply_text("@Bob, hi", None, Some("@Bob")), "@Bob hi ");
        assert_eq!(
            reply_text("@Bobby hi", None, Some("@Bob")),
            "@Bob @Bobby hi "
        );
        // A new target replaces the old one's name.
        assert_eq!(reply_text("@Bob hi", Some("@Bob"), Some("@Al")), "@Al hi ");
        assert_eq!(reply_text("@Bob hi", Some("@Bob"), None), "hi");
    }

    #[test]
    fn reply_ends_when_its_prefix_is_edited_away() {
        let reply = ReplyTo {
            id: "1".to_owned(),
            display_name: "Bob".to_owned(),
            text: String::new(),
            color: [0; 3],
        };
        assert!(reply.kept_by("@Bob"));
        assert!(reply.kept_by("@Bob hi"));
        assert!(!reply.kept_by("@Bobby hi"));
        assert!(!reply.kept_by("Bob hi"));
        assert_eq!(reply.message("@Bob hi there"), "hi there");
        assert_eq!(reply.message("@Bob"), "");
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
        assert_eq!(complete("a", 1, &mut tab, true, "", &sources), None);
        assert!(tab.is_none());
    }
}
