//! Each window's tab visit history (`Notebook::tabHistory_`): what the
//! quick switcher lists when nothing is typed, and the
//! `selectTabHistoryBack` / `selectTabHistoryForward` hotkeys.

use std::collections::HashMap;

use chatterino_core::layout::Window;
use chatterino_core::tab_history::{MAX_TAB_HISTORY_SIZE, TabHistory};
use gpui::Context;

use super::ChatWindow;

#[derive(Default)]
pub(super) struct TabVisits {
    /// By window uid, like egui's per-window notebooks.
    windows: HashMap<u64, Visits>,
    /// Going back or forward doesn't record a visit.
    replaying: bool,
}

#[derive(Default)]
struct Visits {
    history: TabHistory,
    /// The selected tab last seen.
    selected: Option<u64>,
    /// The tabs last seen, to drop closed ones.
    known: Vec<u64>,
}

impl Visits {
    /// Records a change of the window's selected tab since the last call,
    /// however it came about (a click, a new tab, the switcher).
    fn update(&mut self, window: &Window, replaying: bool) {
        let tabs = &window.tabs;
        let uids: Vec<u64> = tabs.iter().map(|t| t.uid.0).collect();
        // Like `selected_tab`, no flagged tab means the first one.
        let selected = tabs
            .iter()
            .find(|t| t.selected)
            .or_else(|| tabs.first())
            .map(|t| t.uid.0);
        // Closed tabs leave the history (`Notebook::removePage`).
        let mut closed_previous = false;
        for gone in self.known.iter().filter(|uid| !uids.contains(uid)) {
            self.history.remove_page(*gone);
            closed_previous |= self.selected == Some(*gone);
        }
        self.known = uids;
        let previous = std::mem::replace(&mut self.selected, selected);
        // Falling to a neighbour after a close isn't a visit.
        if replaying || closed_previous || previous == selected {
            return;
        }
        if let Some(new) = selected {
            self.history.record_navigation(previous, new);
        }
    }
}

impl ChatWindow {
    /// Brings every window's history up to date with its selected tab.
    pub(super) fn record_tab_visit(&mut self) {
        let visits = &mut self.tab_visits;
        let windows = &self.session.layout.windows;
        visits
            .windows
            .retain(|uid, _| windows.iter().any(|w| w.uid.0 == *uid));
        for window in windows {
            visits
                .windows
                .entry(window.uid.0)
                .or_default()
                .update(window, visits.replaying);
        }
    }

    /// The current window's visited tabs, most recent first
    /// (`getVisitHistoryPages`).
    pub(super) fn visited_tabs(&self) -> Vec<u64> {
        self.tab_visits
            .windows
            .get(&self.window().uid.0)
            .map(|v| v.history.back_stack_most_recent_first())
            .unwrap_or_default()
    }

    /// `Notebook::selectHistoryBack` / `selectHistoryForward` in the
    /// current window.
    // The hotkeys (another change) call this.
    #[allow(dead_code)]
    pub fn select_tab_history(&mut self, forward: bool, cx: &mut Context<Self>) {
        let uid = self.window().uid.0;
        // Entries of tabs that are gone are skipped.
        for _ in 0..MAX_TAB_HISTORY_SIZE {
            let Some(visits) = self.tab_visits.windows.get_mut(&uid) else {
                return;
            };
            let target = if forward {
                visits.history.go_forward()
            } else {
                visits.history.go_back()
            };
            let Some(tab) = target else {
                return;
            };
            if let Some(index) = self.window().tabs.iter().position(|t| t.uid.0 == tab) {
                self.tab_visits.replaying = true;
                self.select_tab(index, cx);
                self.tab_visits.replaying = false;
                cx.notify();
                return;
            }
        }
    }
}
