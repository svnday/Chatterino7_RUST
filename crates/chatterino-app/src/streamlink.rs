//! The Streamlink popups (`QualityPopup`, `StreamLinkErrorPopup`) for
//! what [`chatterino_session::streamlink`] runs.

use chatterino_session::streamlink::{self as session, Popup};
use chatterino_settings::Settings;
use eframe::egui;

pub use chatterino_session::streamlink::request;

/// `QualityPopup`.
struct QualityPopup {
    id: u64,
    url: String,
    options: Vec<String>,
    selected: usize,
}

/// `StreamLinkErrorPopup`, or the "not found" error message.
struct ErrorPopup {
    id: u64,
    title: &'static str,
    heading: Option<String>,
    text: String,
}

/// The Streamlink popups.
#[derive(Default)]
pub struct Streamlink {
    qualities: Vec<QualityPopup>,
    errors: Vec<ErrorPopup>,
    next_id: u64,
}

impl Streamlink {
    /// Handles what was asked for since the last frame and shows the
    /// popups. Returns the system messages to add to the selected split.
    pub fn show(&mut self, ctx: &egui::Context, settings: &Settings) -> Vec<String> {
        let polled = session::poll(settings);
        for popup in polled.popups {
            self.next_id += 1;
            let id = self.next_id;
            match popup {
                Popup::Qualities { url, options } => self.qualities.push(QualityPopup {
                    id,
                    url,
                    options,
                    selected: 0,
                }),
                Popup::Error { url, output } => self.errors.push(ErrorPopup {
                    id,
                    title: "Rusterino - streamlink error",
                    heading: Some(format!(
                        "Streamlink encountered an error while opening {url}"
                    )),
                    text: output,
                }),
                Popup::NotFound { use_custom_path } => {
                    // `QErrorMessage` is one window that is reused.
                    self.errors.retain(|e| e.heading.is_some());
                    self.errors.push(ErrorPopup {
                        id,
                        title: "Rusterino - streamlink not found",
                        heading: None,
                        text: session::not_found_message(use_custom_path).to_owned(),
                    });
                }
            }
        }
        self.qualities_ui(ctx, settings);
        self.errors_ui(ctx);
        polled.messages
    }

    fn qualities_ui(&mut self, ctx: &egui::Context, settings: &Settings) {
        let keys_for = keyboard_target(ctx, self.qualities.last().map(|p| p.id));
        self.qualities.retain_mut(|popup| {
            let mut open = true;
            let mut choose = false;
            let mut close = false;
            egui::Window::new("Rusterino - select stream quality")
                .id(egui::Id::unique(("streamlink-quality", popup.id)))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    let current = popup
                        .options
                        .get(popup.selected)
                        .cloned()
                        .unwrap_or_default();
                    egui::ComboBox::from_id_salt(("streamlink-quality-combo", popup.id))
                        .selected_text(current)
                        .width(200.0)
                        .show_ui(ui, |ui| {
                            for (i, option) in popup.options.iter().enumerate() {
                                ui.selectable_value(&mut popup.selected, i, option);
                            }
                        });
                    ui.horizontal(|ui| {
                        choose |= ui.button("OK").clicked();
                        close |= ui.button("Cancel").clicked();
                    });
                    // `handleEnter` / `handleEscape`, for the newest
                    // popup while no text field has the keyboard.
                    if keys_for == Some(popup.id) {
                        // Consumed, so one press acts on one popup.
                        ui.input_mut(|i| {
                            choose |= i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                            close |= i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                        });
                    }
                });
            if choose && let Some(quality) = popup.options.get(popup.selected) {
                session::open_with_quality(settings, &popup.url, quality);
                close = true;
            }
            open && !close
        });
    }

    fn errors_ui(&mut self, ctx: &egui::Context) {
        let keys_for = keyboard_target(ctx, self.errors.last().map(|p| p.id));
        self.errors.retain_mut(|popup| {
            let mut open = true;
            let mut close = false;
            egui::Window::new(popup.title)
                .id(egui::Id::unique(("streamlink-error", popup.id)))
                .open(&mut open)
                .collapsible(false)
                .default_width(500.0)
                .show(ctx, |ui| {
                    if let Some(heading) = &popup.heading {
                        ui.label(egui::RichText::new(heading).strong());
                        egui::ScrollArea::both().max_height(300.0).show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut popup.text.as_str())
                                    .code_editor()
                                    .desired_width(f32::INFINITY),
                            );
                        });
                    } else {
                        ui.label(&popup.text);
                    }
                    close |= ui.button("OK").clicked();
                    if keys_for == Some(popup.id) {
                        ui.input_mut(|i| {
                            close |= i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                                | i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                        });
                    }
                });
            open && !close
        });
    }
}

/// The popup that Enter and Escape go to: the newest, unless a text
/// field (the split input, say) has the keyboard.
fn keyboard_target(ctx: &egui::Context, newest: Option<u64>) -> Option<u64> {
    newest.filter(|_| ctx.memory(|m| m.focused().is_none()))
}
