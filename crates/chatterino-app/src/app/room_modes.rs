//! The split header's room mode button (`SplitHeader::createChatModeMenu`):
//! for moderators, clicking the room modes text opens a menu that turns
//! emote only, subscriber only, slow, unique chat and followers only mode
//! on and off with the matching commands.

use chatterino_core::layout::SplitId;
use chatterino_session::room_modes::RoomMode;
use chatterino_twitch::RoomState;
use eframe::egui;

use super::ChatterinoApp;

/// The `QInputDialog` slow and followers only mode ask with.
pub struct RoomModePrompt {
    split: SplitId,
    channel: String,
    mode: RoomMode,
    seconds: i32,
    time: String,
    /// Frames shown; the field takes focus on the first ones.
    frames: u8,
}

/// Draws the menu's entries; returns the one clicked.
pub fn menu_ui(ui: &mut egui::Ui, state: &RoomState) -> Option<RoomMode> {
    let mut picked = None;
    for mode in RoomMode::ALL {
        let mut on = mode.is_on(state);
        if ui.checkbox(&mut on, mode.label()).clicked() {
            picked = Some(mode);
            ui.close();
        }
    }
    picked
}

impl ChatterinoApp {
    /// Runs what was picked in the room mode menu.
    pub(super) fn room_mode_picked(&mut self, split: SplitId, channel: &str, mode: RoomMode) {
        let on = self
            .session
            .state
            .channel(channel)
            .is_some_and(|c| mode.is_on(&c.room_state));
        match mode.command(on) {
            Some(command) => self.run_command(split, channel, &command),
            None => {
                self.room_mode_prompt = Some(RoomModePrompt {
                    split,
                    channel: channel.to_owned(),
                    mode,
                    seconds: 10,
                    time: "15m".to_owned(),
                    frames: 0,
                });
            }
        }
    }

    /// `QInputDialog::getInt(…, "Seconds:", 10, 0, 500)` for slow mode and
    /// `getText(…, "Time:", "15m")` for followers only mode.
    pub(super) fn room_mode_prompt_window(&mut self, ctx: &egui::Context) {
        let Some(prompt) = &mut self.room_mode_prompt else {
            return;
        };
        let mut done = None;
        egui::Window::new("")
            .id(egui::Id::unique("room-mode-prompt"))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                // Taken here so the split, popups and dialogs below don't
                // also act on them.
                let enter =
                    ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                let escape =
                    ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
                let first = prompt.frames < 3;
                prompt.frames = prompt.frames.saturating_add(1);
                if prompt.mode == RoomMode::Slow {
                    ui.label("Seconds:");
                    let response = ui.add(egui::DragValue::new(&mut prompt.seconds).range(0..=500));
                    if first {
                        response.request_focus();
                    }
                } else {
                    ui.label("Time:");
                    let output = egui::TextEdit::singleline(&mut prompt.time).show(ui);
                    if first {
                        // QInputDialog selects the default text, so typing
                        // replaces it.
                        output.response.request_focus();
                        let mut state = output.state;
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(prompt.time.chars().count()),
                            )));
                        state.store(ui.ctx(), output.response.id);
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() || enter {
                        done = Some(true);
                    }
                    if ui.button("Cancel").clicked() || escape {
                        done = Some(false);
                    }
                });
            });
        let Some(ok) = done else {
            return;
        };
        let prompt = self.room_mode_prompt.take().expect("open");
        // Back to the split's input, as after Qt's modal dialog.
        if let Some(input) = self.inputs.get(&prompt.split) {
            input.focus(ctx);
        }
        if ok {
            let command = if prompt.mode == RoomMode::Slow {
                format!("/slow {}", prompt.seconds)
            } else {
                format!("/followers {}", prompt.time)
            };
            self.run_command(prompt.split, &prompt.channel, &command);
        }
    }

    /// The room mode prompt takes the keyboard.
    pub(super) fn room_mode_prompt_open(&self) -> bool {
        self.room_mode_prompt.is_some()
    }
}
