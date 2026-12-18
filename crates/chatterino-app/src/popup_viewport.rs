//! Dialogs in windows of their own: user cards, search and reply threads
//! are top-level windows in C++ (`BasePopup`, `DraggablePopup`), so they
//! can leave the main window, sit on another monitor and stay open while
//! the main window is minimized. Each is an egui immediate viewport.

use std::hash::Hash;

use eframe::egui;

/// What a dialog window keeps between frames.
#[derive(Debug, Default, Clone)]
pub struct DialogWindow {
    /// Where it opened on the screen, in points. Kept so egui doesn't move
    /// the window back every frame.
    pub position: Option<egui::Pos2>,
    /// It had the focus: losing it now is a focus-out.
    focused: bool,
}

impl DialogWindow {
    /// A window opening at `position` on the screen.
    pub fn at(position: Option<egui::Pos2>) -> Self {
        Self {
            position,
            focused: false,
        }
    }
}

/// What happened to the window this frame.
#[derive(Debug, Default, Clone, Copy)]
pub struct Shown {
    /// The window's close button, or Escape while it has the focus (the
    /// "delete" popup hotkey).
    pub close: bool,
    /// It lost the focus to another window (`focusOutEvent`), for the
    /// "close when it loses focus" settings.
    pub focus_lost: bool,
}

/// Draws `add` in a window of its own titled `title`.
pub fn show(
    ctx: &egui::Context,
    key: impl Hash + std::fmt::Debug,
    title: &str,
    size: egui::Vec2,
    min_size: egui::Vec2,
    state: &mut DialogWindow,
    mut add: impl FnMut(&mut egui::Ui),
) -> Shown {
    let mut builder = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(size)
        .with_min_inner_size(min_size)
        .with_app_id("chatterino")
        .with_icon(crate::window_icon());
    if let Some(position) = state.position {
        builder = builder.with_position(position);
    }
    let id = egui::ViewportId::from_hash_of(("chatterino.dialog", key));
    ctx.show_viewport_immediate(id, builder, |ui, class| {
        if class == egui::ViewportClass::EmbeddedWindow {
            // Backends without windows: egui draws it as an inner window.
            add(ui);
            return Shown::default();
        }
        egui::CentralPanel::default().show(ui, |ui| add(ui));
        let (close, escape, focused) = ui.input(|i| {
            (
                i.viewport().close_requested(),
                i.key_pressed(egui::Key::Escape),
                i.viewport().focused,
            )
        });
        let focus_lost = state.focused && focused == Some(false);
        if let Some(focused) = focused {
            state.focused = focused;
        }
        Shown {
            close: close || (escape && focused != Some(false)),
            focus_lost,
        }
    })
}

/// The mouse on the screen, in points: from whichever window has it.
pub fn screen_pointer(ctx: &egui::Context) -> Option<egui::Pos2> {
    let viewports: Vec<egui::ViewportId> = ctx.input(|i| i.raw.viewports.keys().copied().collect());
    viewports.into_iter().find_map(|id| {
        ctx.input_for(id, |i| {
            if !i.pointer.has_pointer() {
                return None;
            }
            let local = i.pointer.latest_pos()?;
            Some(i.viewport().inner_rect?.min + local.to_vec2())
        })
    })
}
