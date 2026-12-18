//! The window hotkeys that switch tabs: `openTab`, `openQuickSwitcher`
//! and `selectTabHistoryBack`/`Forward` (`Window::addShortcuts`), `popup`,
//! plus the
//! split hotkeys `changeMultichannelContext` and `reloadEmotes` for the
//! focused split, read
//! from the stored hotkeys so rebinding them in Settings works.

use chatterino_settings::hotkeys::{Category, Hotkey, Hotkeys};
use eframe::egui;

use crate::settings_dialog::hotkeys::qt_key_name;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowAction {
    OpenQuickSwitcher,
    /// `openFollowedChannels`.
    OpenFollowedChannels,
    /// `last`, `next`, `previous` or an index.
    OpenTab(String),
    HistoryBack,
    HistoryForward,
    /// `newTab`.
    NewTab,
    /// `removeTab`: closes the selected tab.
    RemoveTab,
    /// `newSplit`: a new split in the selected tab.
    NewSplit,
    /// `moveTab`: `next`, `previous` or an index.
    MoveTab(Option<String>),
    /// `setTabVisibility`: `on`, `off`, `toggle` or `liveOnly`.
    SetTabVisibility(Option<String>),
    /// `toggleLocalR9K`: show or hide similar messages.
    ToggleLocalR9K,
    /// `popup`: `split` or `window` (`None` without an argument).
    Popup(Option<String>),
    /// `changeMultichannelContext`: `next`, `prev` or an index; `None`
    /// when the hotkey has no argument.
    ChangeMultichannelContext(Option<String>),
    /// `setStreamerMode`: `on`, `off`, `toggle` or `auto`; `None` when
    /// the hotkey has no argument (toggle).
    SetStreamerMode(Option<String>),
    /// `reloadEmotes`: `channel`, `subscriber` or `None` for everything.
    ReloadEmotes(Option<String>),
    /// A split hotkey from [`SPLIT_ACTIONS`] for the focused split, with
    /// its arguments (`Split::addShortcuts`).
    Split(String, Vec<String>),
}

/// The split hotkeys that act like the split header's menu entries.
pub const SPLIT_ACTIONS: &[&str] = &[
    "delete",
    "changeChannel",
    "reconnect",
    "pickFilters",
    "openInBrowser",
    "openInCustomPlayer",
    "openPlayerInBrowser",
    "openViewerList",
    "clearMessages",
    "setChannelNotification",
    "setHighlightSounds",
    "openSubscriptionPage",
    "openModView",
    "createClip",
    "setModerationMode",
    "popupOverlay",
    "toggleOverlayInertia",
];

/// The window hotkeys that are bound to one key press.
pub fn load(hotkeys: &Hotkeys) -> Vec<Hotkey> {
    hotkeys
        .all()
        .iter()
        .filter(|h| h.key_sequence.0.len() == 1)
        .filter(|h| match h.category {
            Category::Window => matches!(
                h.action.as_str(),
                "openQuickSwitcher"
                    | "openFollowedChannels"
                    | "openTab"
                    | "selectTabHistoryBack"
                    | "selectTabHistoryForward"
                    | "toggleLocalR9K"
                    | "setStreamerMode"
                    | "newTab"
                    | "removeTab"
                    | "newSplit"
                    | "moveTab"
                    | "setTabVisibility"
                    | "popup"
            ),
            Category::Split => {
                matches!(
                    h.action.as_str(),
                    "changeMultichannelContext" | "reloadEmotes"
                ) || SPLIT_ACTIONS.contains(&h.action.as_str())
            }
            _ => false,
        })
        .cloned()
        .collect()
}

fn action_of(hotkey: &Hotkey) -> Option<WindowAction> {
    match hotkey.action.as_str() {
        "openQuickSwitcher" => Some(WindowAction::OpenQuickSwitcher),
        "openFollowedChannels" => Some(WindowAction::OpenFollowedChannels),
        "openTab" => hotkey
            .arguments
            .first()
            .map(|a| WindowAction::OpenTab(a.clone())),
        "selectTabHistoryBack" => Some(WindowAction::HistoryBack),
        "selectTabHistoryForward" => Some(WindowAction::HistoryForward),
        "toggleLocalR9K" => Some(WindowAction::ToggleLocalR9K),
        "setStreamerMode" => Some(WindowAction::SetStreamerMode(
            hotkey.arguments.first().cloned(),
        )),
        "popup" => Some(WindowAction::Popup(hotkey.arguments.first().cloned())),
        "newTab" => Some(WindowAction::NewTab),
        "setTabVisibility" => Some(WindowAction::SetTabVisibility(
            hotkey.arguments.first().cloned(),
        )),
        "removeTab" => Some(WindowAction::RemoveTab),
        "newSplit" => Some(WindowAction::NewSplit),
        "moveTab" => Some(WindowAction::MoveTab(hotkey.arguments.first().cloned())),
        "changeMultichannelContext" => Some(WindowAction::ChangeMultichannelContext(
            hotkey.arguments.first().cloned(),
        )),
        "reloadEmotes" => Some(WindowAction::ReloadEmotes(
            hotkey.arguments.first().cloned(),
        )),
        name if hotkey.category == Category::Split && SPLIT_ACTIONS.contains(&name) => Some(
            WindowAction::Split(name.to_owned(), hotkey.arguments.clone()),
        ),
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
