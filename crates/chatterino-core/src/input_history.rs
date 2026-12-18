//! The input box's sent-message history, walked with Up and Down.
//!
//! Ported from `SplitInput.cpp`: `postMessageSend` and the
//! `previousMessage` / `nextMessage` hotkey actions (`prevMsg_`,
//! `prevIndex_`, `currMsg_`).

/// What a history step does to the input box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryStep {
    /// Replace the input text with this, or `None` to leave it.
    pub text: Option<String>,
    /// Move the cursor to the end and close the completion popup.
    pub cursor_to_end: bool,
}

#[derive(Debug, Clone, Default)]
pub struct InputHistory {
    messages: Vec<String>,
    /// Which message is shown; `messages.len()` means the text being typed.
    index: usize,
    /// What was typed before going back in history.
    current: String,
}

impl InputHistory {
    pub fn messages(&self) -> &[String] {
        &self.messages
    }

    /// Which message is shown (`prevIndex_`); `messages().len()` for the
    /// text being typed.
    pub fn index(&self) -> usize {
        self.index
    }

    pub fn set_index(&mut self, index: usize) {
        self.index = index.min(self.messages.len());
    }

    /// Records a sent message (`postMessageSend`). Repeats of the last
    /// message and blank messages aren't added.
    pub fn push(&mut self, message: &str) {
        if self.messages.last().is_none_or(|last| last != message) && !message.trim().is_empty() {
            self.messages.push(message.to_owned());
        }
        self.index = self.messages.len();
    }

    /// Forgets the draft when the input is cleared (`clearInput`).
    pub fn clear_draft(&mut self) {
        self.current.clear();
    }

    /// Up: shows the previous message, saving the draft first.
    pub fn previous(&mut self, input: &str) -> Option<HistoryStep> {
        if self.messages.is_empty() || self.index == 0 {
            return None;
        }
        if self.index == self.messages.len() {
            self.current = input.to_owned();
        }
        self.index -= 1;
        Some(HistoryStep {
            text: Some(self.messages[self.index].clone()),
            cursor_to_end: true,
        })
    }

    /// Down: shows the next message, or the draft after the newest one.
    pub fn next(&mut self, input: &str) -> Option<HistoryStep> {
        let len = self.messages.len();
        if len == 0 {
            return None;
        }
        if self.index != len - 1 && self.index != len {
            self.index += 1;
            return Some(HistoryStep {
                text: Some(self.messages[self.index].clone()),
                cursor_to_end: true,
            });
        }
        self.index = len;
        let came_from_history = input == self.messages[len - 1];
        let text = if came_from_history {
            // Back from the history: restore the draft.
            Some(self.current.clone())
        } else {
            if input != self.current {
                // Typing something new replaces the draft.
                self.current = input.to_owned();
            }
            None
        };
        Some(HistoryStep {
            text,
            cursor_to_end: came_from_history,
        })
    }
}

/// Where `query` first occurs in `text`, ignoring case, in characters
/// (`QString::indexOf(..., Qt::CaseInsensitive)`).
pub fn find_ignoring_case(text: &str, query: &str) -> Option<usize> {
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let text: Vec<char> = text.chars().map(fold).collect();
    let query: Vec<char> = query.chars().map(fold).collect();
    if query.is_empty() {
        return Some(0);
    }
    text.windows(query.len())
        .position(|w| w == query.as_slice())
}

/// The input box's incremental history search (`startHistorySearch`,
/// `refreshHistorySearch`, `cycleHistorySearch` in `SplitInput.cpp`).
#[derive(Debug, Clone, Default)]
pub struct HistorySearch {
    pub query: String,
    /// Indices of the history messages that match.
    results: Vec<usize>,
    /// The selected result; may be -1 or `results.len()` (no match).
    result_index: isize,
    /// `prevIndexBeforeSearch`: the history position the search started at.
    anchor: usize,
    pub backwards: bool,
    pub loop_around: bool,
}

/// What the search shows after a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchStatus {
    /// Nothing typed yet: no label, the text stays.
    Empty,
    /// `no match`, shown in the fail color.
    NoMatch,
    /// The message to show and the `n/total` label.
    Match { text: String, label: String },
}

impl HistorySearch {
    /// `startHistorySearch` when not searching yet.
    pub fn start(history: &InputHistory, backwards: bool, loop_around: bool) -> Self {
        Self {
            query: String::new(),
            results: Vec::new(),
            result_index: -1,
            anchor: history.index(),
            backwards,
            loop_around,
        }
    }

    /// `refreshHistorySearch`: the query changed.
    pub fn refresh(&mut self, history: &mut InputHistory) -> SearchStatus {
        self.results.clear();
        if self.query.is_empty() {
            return SearchStatus::Empty;
        }
        history.set_index(self.anchor);
        let prev = history.index();
        let messages = history.messages();
        let mut closest: isize = -1;
        for (i, message) in messages.iter().enumerate() {
            if find_ignoring_case(message, &self.query).is_some() {
                self.results.push(i);
            }
            if i == prev {
                closest = self.results.len() as isize - 1;
            }
        }
        if prev >= messages.len() {
            closest = self.results.len() as isize - 1;
        }
        // Forwards wants the first match not before the anchor.
        if !self.backwards
            && closest >= 0
            && (closest as usize) < self.results.len()
            && self.results[closest as usize] != prev
        {
            closest += 1;
        }
        self.result_index = closest;
        if self.loop_around {
            self.wrap();
        }
        self.select(history)
    }

    /// `cycleHistorySearch`: the hotkey again while searching.
    pub fn cycle(
        &mut self,
        history: &mut InputHistory,
        backwards: bool,
        loop_around: bool,
    ) -> SearchStatus {
        self.backwards = backwards;
        self.loop_around = loop_around;
        if self.query.is_empty() {
            return SearchStatus::Empty;
        }
        self.result_index += if backwards { -1 } else { 1 };
        if loop_around {
            self.wrap();
        }
        self.result_index = self.result_index.clamp(-1, self.results.len() as isize);
        self.select(history)
    }

    /// `loopHistorySearchIfNeeded`.
    fn wrap(&mut self) {
        if self.backwards && self.result_index < 0 {
            self.result_index = self.results.len() as isize - 1;
        } else if !self.backwards && self.result_index >= self.results.len() as isize {
            self.result_index = 0;
        }
    }

    /// `updateSelectedHistorySearchMatch`.
    fn select(&self, history: &mut InputHistory) -> SearchStatus {
        let Some(&i) = usize::try_from(self.result_index)
            .ok()
            .and_then(|r| self.results.get(r))
        else {
            return SearchStatus::NoMatch;
        };
        history.set_index(i);
        SearchStatus::Match {
            text: history.messages()[i].clone(),
            label: format!(
                "{}/{}",
                self.results.len() as isize - self.result_index,
                self.results.len()
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(step: Option<HistoryStep>) -> Option<String> {
        step.and_then(|s| s.text)
    }

    #[test]
    fn walks_history_and_restores_draft() {
        let mut h = InputHistory::default();
        h.push("one");
        h.push("two");
        h.push("two");
        h.push("  ");
        assert_eq!(h.messages(), ["one", "two"]);

        assert_eq!(text(h.previous("draft")), Some("two".into()));
        assert_eq!(text(h.previous("two")), Some("one".into()));
        assert_eq!(h.previous("one"), None);
        assert_eq!(text(h.next("one")), Some("two".into()));
        // Down from the newest message brings the draft back.
        assert_eq!(text(h.next("two")), Some("draft".into()));
        // Down again on the draft does nothing visible.
        let step = h.next("draft").unwrap();
        assert_eq!(step.text, None);
        assert!(!step.cursor_to_end);
    }

    #[test]
    fn down_on_new_text_keeps_it_as_draft() {
        let mut h = InputHistory::default();
        h.push("one");
        assert_eq!(h.next("typing").unwrap().text, None);
        assert_eq!(text(h.previous("typing")), Some("one".into()));
        assert_eq!(text(h.next("one")), Some("typing".into()));
    }

    #[test]
    fn empty_history_does_nothing() {
        let mut h = InputHistory::default();
        assert_eq!(h.previous("x"), None);
        assert_eq!(h.next("x"), None);
    }

    fn history(messages: &[&str]) -> InputHistory {
        let mut h = InputHistory::default();
        for m in messages {
            h.push(m);
        }
        h
    }

    fn shown(status: SearchStatus) -> String {
        match status {
            SearchStatus::Match { text, label } => format!("{text} {label}"),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn backward_search_starts_at_the_newest_match_and_cycles() {
        let mut h = history(&["hello a", "other", "Hello b", "hello c"]);
        let mut s = HistorySearch::start(&h, true, false);
        s.query = "HELLO".into();
        assert_eq!(shown(s.refresh(&mut h)), "hello c 1/3");
        assert_eq!(shown(s.cycle(&mut h, true, false)), "Hello b 2/3");
        assert_eq!(shown(s.cycle(&mut h, true, false)), "hello a 3/3");
        assert_eq!(s.cycle(&mut h, true, false), SearchStatus::NoMatch);
        // Without looping it stays past the end.
        assert_eq!(s.cycle(&mut h, true, false), SearchStatus::NoMatch);
        assert_eq!(shown(s.cycle(&mut h, false, false)), "hello a 3/3");
        assert_eq!(h.index(), 0, "Up/Down continue from the match");
    }

    #[test]
    fn looping_wraps_around() {
        let mut h = history(&["ab", "xab"]);
        let mut s = HistorySearch::start(&h, true, true);
        s.query = "ab".into();
        assert_eq!(shown(s.refresh(&mut h)), "xab 1/2");
        assert_eq!(shown(s.cycle(&mut h, true, true)), "ab 2/2");
        assert_eq!(shown(s.cycle(&mut h, true, true)), "xab 1/2");
    }

    #[test]
    fn forward_search_from_the_draft_finds_nothing_without_loop() {
        let mut h = history(&["ab"]);
        let mut s = HistorySearch::start(&h, false, false);
        s.query = "a".into();
        assert_eq!(s.refresh(&mut h), SearchStatus::NoMatch);
        s.query = "zzz".into();
        assert_eq!(s.refresh(&mut h), SearchStatus::NoMatch);
        s.query.clear();
        assert_eq!(s.refresh(&mut h), SearchStatus::Empty);
    }

    #[test]
    fn finds_ignoring_case_in_characters() {
        assert_eq!(find_ignoring_case("ÄbC abc", "ABC"), Some(4));
        assert_eq!(find_ignoring_case("äbc", "ÄB"), Some(0));
        assert_eq!(find_ignoring_case("x", "y"), None);
    }
}
