//! The window hotkeys that switch tabs: `openTab`, `openQuickSwitcher`
//! and `selectTabHistoryBack`/`Forward` (`Window::addShortcuts`), read
//! from the stored hotkeys so rebinding them in Settings works.

use chatterino_settings::hotkeys::{Category, Hotkey, Hotkeys};
use eframe::egui;

use crate::settings_dialog::hotkeys::qt_key_name;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowAction {
    OpenQuickSwitcher,
    /// `last`, `next`, `previous` or an index.
    OpenTab(String),
    HistoryBack,
    HistoryForward,
}

/// The window hotkeys that are bound to one key press.
pub fn load(hotkeys: &Hotkeys) -> Vec<Hotkey> {
    hotkeys
        .all()
        .iter()
        .filter(|h| h.category == Category::Window && h.key_sequence.0.len() == 1)
        .filter(|h| {
            matches!(
                h.action.as_str(),
                "openQuickSwitcher"
                    | "openTab"
                    | "selectTabHistoryBack"
                    | "selectTabHistoryForward"
            )
        })
        .cloned()
        .collect()
}

fn action_of(hotkey: &Hotkey) -> Option<WindowAction> {
    match hotkey.action.as_str() {
        "openQuickSwitcher" => Some(WindowAction::OpenQuickSwitcher),
        "openTab" => hotkey
            .arguments
            .first()
            .map(|a| WindowAction::OpenTab(a.clone())),
        "selectTabHistoryBack" => Some(WindowAction::HistoryBack),
        "selectTabHistoryForward" => Some(WindowAction::HistoryForward),
        _ => None,
    }
}

/// The actions whose key was pressed this frame.
pub fn pressed(ctx: &egui::Context, hotkeys: &[Hotkey]) -> Vec<WindowAction> {
    ctx.input(|i| {
        let mut out = Vec::new();
        for event in &i.events {
            let egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            let Some(name) = qt_key_name(*key) else {
                continue;
            };
            for hotkey in hotkeys {
                let combo = &hotkey.key_sequence.0[0];
                if combo.key.eq_ignore_ascii_case(name)
                    && combo.ctrl == modifiers.ctrl
                    && combo.alt == modifiers.alt
                    && combo.shift == modifiers.shift
                    && !combo.meta
                    && let Some(action) = action_of(hotkey)
                {
                    out.push(action);
                }
            }
        }
        out
    })
}
