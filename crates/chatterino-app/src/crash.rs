//! The dialog shown after a crash (`widgets/dialogs/LastRunCrashDialog.cpp`).
//! The panic hook and the "restart on crash" flag live in
//! [`chatterino_session::crash`].

use std::path::{Path, PathBuf};

pub use chatterino_session::crash::*;

/// `LastRunCrashDialog`'s title: one of these, at random.
const MESSAGES: &[&str] = &[
    "Oops...",
    "NotLikeThis",
    "NOOOOOO",
    "I'm sorry",
    "We're sorry",
    "My bad",
    "FailFish",
    "O_o",
    "Sorry :(",
    "I blame cosmic rays",
    "I blame TMI",
    "I blame Helix",
    "Oopsie woopsie",
];

/// The "last run crashed" dialog, shown after a crash restart.
pub struct LastRunCrashDialog {
    title: String,
    reports: PathBuf,
}

impl LastRunCrashDialog {
    pub fn new(crash_dir: &Path) -> Self {
        let title = MESSAGES[fastrand::usize(..MESSAGES.len())];
        Self {
            title: format!("Chatterino - {title}"),
            reports: crash_dir.join("reports"),
        }
    }

    /// Draws the dialog; `false` once it was closed.
    pub fn show(&self, ctx: &eframe::egui::Context) -> bool {
        use eframe::egui;
        let mut open = true;
        let mut ok = false;
        egui::Window::new(&self.title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Chatterino unexpectedly crashed and restarted.");
                ui.label(
                    egui::RichText::new("You can disable automatic restarts in the settings.")
                        .italics(),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("A crash report has been saved to");
                    let dir = self.reports.display().to_string();
                    if ui.link(&dir).clicked() {
                        let _ = webbrowser::open(&format!("file:///{dir}"));
                    }
                });
                ui.label("Crash reports are only stored locally and never uploaded.");
                ui.horizontal_wrapped(|ui| {
                    ui.label("Please");
                    ui.hyperlink_to(
                        "report the crash",
                        "https://github.com/svnday/Chatterino7_RustRebuild/issues/new",
                    );
                    ui.label("so it can be prevented in the future.");
                });
                ui.add_space(16.0);
                ok = ui.button("Ok").clicked();
            });
        open && !ok
    }
}
