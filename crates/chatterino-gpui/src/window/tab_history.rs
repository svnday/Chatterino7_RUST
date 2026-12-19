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
}

impl ChatWindow {
    /// Records a change of the main window's selected tab since the last
    /// call, however it came about (a click, a new tab, the switcher).
    pub(super) fn record_tab_visit(&mut self) {
        let Some(main) = self.session.layout.main_index() else {
            return;
        };
        let selected = self.session.layout.windows[main]
            .tabs
            .iter()
            .find(|t| t.selected)
            .map(|t| t.uid.0);
        let previous = std::mem::replace(&mut self.tab_visits.selected, selected);
        if self.tab_visits.replaying || previous == selected {
            return;
        }
        if let Some(new) = selected {
            self.tab_visits.history.record_navigation(previous, new);
        }
    }

    /// The visited tabs, most recent first (`getVisitHistoryPages`).
    pub(super) fn visited_tabs(&self) -> Vec<u64> {
        self.tab_visits.history.back_stack_most_recent_first()
    }

    /// `Notebook::selectHistoryBack` / `selectHistoryForward`.
    // Reached from the hotkeys.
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
