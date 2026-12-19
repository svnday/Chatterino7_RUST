//! Highlight sounds, live toasts and the flashing taskbar button.

use gpui::Context;

use super::ChatWindow;

impl ChatWindow {
    /// `actuallyTriggerHighlights` and `notifyTwitchChannelLive`'s
    /// effects for what arrived since the last tick.
    pub(super) fn send_alerts(&mut self, cx: &mut Context<Self>) {
        // Any of the app's windows (`QApplication::focusWidget`).
        let focused = cx.active_window().is_some();
        let highlight = self.session.trigger_highlights(focused);
        let live = self.session.send_live_notifications();
        if highlight || live {
            self.send_alert(cx);
        }
    }

    /// `WindowManager::sendAlert`: flashes the window's taskbar button.
    fn send_alert(&self, cx: &mut Context<Self>) {
        if let Some(handle) = self.window_handle {
            let flashed = handle.update(cx, |_, window, _| window.request_attention());
            if let Err(err) = flashed {
                tracing::debug!("could not flash the window: {err:#}");
            }
        }
    }
}
