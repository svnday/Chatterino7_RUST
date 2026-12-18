//! Back/forward navigation through visited tabs.
//!
//! Ported from `util/TabHistory.cpp`. Entries are tab IDs ([`Tab::uid`]
//! in the app) instead of page pointers. `history[..=current]` is the back
//! stack plus the current tab; the rest is the forward stack.
//!
//! [`Tab::uid`]: crate::layout::Tab::uid

use std::collections::VecDeque;

/// `TabHistory::MAX_TAB_HISTORY_SIZE`
pub const MAX_TAB_HISTORY_SIZE: usize = 50;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabHistory {
    history: VecDeque<u64>,
    current: usize,
}

impl TabHistory {
    /// Records navigation from `from` to `to`, clearing forward entries.
    pub fn record_navigation(&mut self, from: Option<u64>, to: u64) {
        if !self.history.is_empty() {
            // After going back, a new navigation replaces what was ahead.
            self.history.truncate(self.current + 1);
        }
        if self.history.is_empty()
            && let Some(from) = from
        {
            self.history.push_back(from);
        }
        self.history.push_back(to);
        self.current = self.history.len() - 1;
        while self.history.len() > MAX_TAB_HISTORY_SIZE {
            if self.current > 0 {
                self.history.pop_front();
                self.current -= 1;
            } else if self.current + 1 < self.history.len() {
                self.history.pop_back();
            } else {
                break;
            }
        }
    }

    /// Moves to the previous entry and returns it.
    pub fn go_back(&mut self) -> Option<u64> {
        if self.current == 0 {
            return None;
        }
        self.current -= 1;
        self.history.get(self.current).copied()
    }

    /// Moves to the next entry and returns it.
    pub fn go_forward(&mut self) -> Option<u64> {
        if self.current + 1 >= self.history.len() {
            return None;
        }
        self.current += 1;
        self.history.get(self.current).copied()
    }

    /// Removes every occurrence of `page`.
    pub fn remove_page(&mut self, page: u64) {
        let mut i = 0;
        while i < self.history.len() {
            if self.history[i] != page {
                i += 1;
                continue;
            }
            self.history.remove(i);
            if i < self.current {
                self.current -= 1;
            } else if i == self.current {
                if self.current >= self.history.len() {
                    self.current = self.history.len().saturating_sub(1);
                } else if self.current > 0 {
                    self.current -= 1;
                }
            }
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.current > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.current + 1 < self.history.len()
    }

    pub fn peek_back(&self) -> Option<u64> {
        self.current
            .checked_sub(1)
            .and_then(|i| self.history.get(i).copied())
    }

    pub fn peek_forward(&self) -> Option<u64> {
        self.history.get(self.current + 1).copied()
    }

    /// Back-stack entries from most recently visited to oldest.
    pub fn back_stack_most_recent_first(&self) -> Vec<u64> {
        (0..self.current)
            .rev()
            .filter_map(|i| self.history.get(i).copied())
            .collect()
    }

    /// Removes the most recent back entry (what [`Self::peek_back`] gives).
    pub fn discard_back_top(&mut self) {
        if self.current == 0 {
            return;
        }
        self.history.remove(self.current - 1);
        self.current -= 1;
    }

    /// Removes the next forward entry (what [`Self::peek_forward`] gives).
    pub fn discard_forward_top(&mut self) {
        if self.current + 1 < self.history.len() {
            self.history.remove(self.current + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_and_forward() {
        let mut h = TabHistory::default();
        h.record_navigation(Some(1), 2);
        h.record_navigation(Some(2), 3);
        assert_eq!(h.back_stack_most_recent_first(), vec![2, 1]);
        assert_eq!(h.go_back(), Some(2));
        assert_eq!(h.go_back(), Some(1));
        assert_eq!(h.go_back(), None);
        assert!(h.can_go_forward());
        assert_eq!(h.go_forward(), Some(2));
        assert_eq!(h.peek_forward(), Some(3));
    }

    #[test]
    fn new_navigation_drops_forward_stack() {
        let mut h = TabHistory::default();
        h.record_navigation(Some(1), 2);
        h.record_navigation(Some(2), 3);
        h.go_back();
        h.record_navigation(Some(2), 4);
        assert!(!h.can_go_forward());
        assert_eq!(h.back_stack_most_recent_first(), vec![2, 1]);
    }

    #[test]
    fn removing_a_page_keeps_the_position() {
        let mut h = TabHistory::default();
        h.record_navigation(Some(1), 2);
        h.record_navigation(Some(2), 3);
        h.remove_page(2);
        assert_eq!(h.back_stack_most_recent_first(), vec![1]);
        h.remove_page(3);
        assert!(!h.can_go_back());
        assert_eq!(h.peek_back(), None);
    }

    #[test]
    fn discard_tops() {
        let mut h = TabHistory::default();
        h.record_navigation(Some(1), 2);
        h.record_navigation(Some(2), 3);
        h.discard_back_top();
        assert_eq!(h.peek_back(), Some(1));
        h.go_back();
        h.discard_forward_top();
        assert!(!h.can_go_forward());
    }

    #[test]
    fn is_capped() {
        let mut h = TabHistory::default();
        for i in 0..200u64 {
            h.record_navigation(Some(i), i + 1);
        }
        assert!(h.back_stack_most_recent_first().len() < MAX_TAB_HISTORY_SIZE);
        assert_eq!(h.peek_back(), Some(199));
    }
}
