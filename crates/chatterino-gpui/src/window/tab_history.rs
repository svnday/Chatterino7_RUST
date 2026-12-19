//! The main window's tab visit history (`Notebook::tabHistory_`): what the
//! quick switcher lists when nothing is typed, and the
//! `selectTabHistoryBack` / `selectTabHistoryForward` hotkeys.

use chatterino_core::tab_history::{MAX_TAB_HISTORY_SIZE, TabHistory};
use gpui::Context;

use super::ChatWindow;

#[derive(Default)]
pub(super) struct TabVisits {
    history: TabHistory,
    /// Going back or forward doesn't record a visit.
    replaying: bool,
    /// The selected tab last seen.
    selected: Option<u64>,
    /// The main window's tabs last seen, to drop closed ones.
    known: Vec<u64>,
}

impl ChatWindow {
    /// Records a change of the main window's selected tab since the last
    /// call, however it came about (a click, a new tab, the switcher).
    pub(super) fn record_tab_visit(&mut self) {
        let Some(main) = self.session.layout.main_index() else {
            return;
        };
        let tabs = &self.session.layout.windows[main].tabs;
        let uids: Vec<u64> = tabs.iter().map(|t| t.uid.0).collect();
        // Like `selected_tab`, no flagged tab means the first one.
        let selected = tabs
            .iter()
            .find(|t| t.selected)
            .or_else(|| tabs.first())
            .map(|t| t.uid.0);
        let visits = &mut self.tab_visits;
        // Closed tabs leave the history (`Notebook::removePage`).
        let mut closed_previous = false;
        for gone in visits.known.iter().filter(|uid| !uids.contains(uid)) {
            visits.history.remove_page(*gone);
            closed_previous |= visits.selected == Some(*gone);
        }
        visits.known = uids;
        let previous = std::mem::replace(&mut visits.selected, selected);
        // Falling to a neighbour after a close isn't a visit.
        if visits.replaying || closed_previous || previous == selected {
            return;
        }
        if let Some(new) = selected {
            visits.history.record_navigation(previous, new);
        }
    }

    /// The visited tabs, most recent first (`getVisitHistoryPages`).
    pub(super) fn visited_tabs(&self) -> Vec<u64> {
        self.tab_visits.history.back_stack_most_recent_first()
    }

    /// `Notebook::selectHistoryBack` / `selectHistoryForward`.
    // The hotkeys (another change) call this.
    #[allow(dead_code)]
    pub fn select_tab_history(&mut self, forward: bool, cx: &mut Context<Self>) {
        // Entries of tabs that are gone are skipped.
        for _ in 0..MAX_TAB_HISTORY_SIZE {
            let target = if forward {
                self.tab_visits.history.go_forward()
            } else {
                self.tab_visits.history.go_back()
            };
            let Some(uid) = target else {
                return;
            };
            let index = self.session.layout.main_index().and_then(|main| {
                self.session.layout.windows[main]
                    .tabs
                    .iter()
                    .position(|t| t.uid.0 == uid)
            });
            if let Some(index) = index {
                self.tab_visits.replaying = true;
                self.select_tab(index, cx);
                self.tab_visits.replaying = false;
                cx.notify();
                return;
            }
        }
    }
}
