//! What happens when the app crashes.
//!
//! Ported from `singletons/CrashHandler.cpp` (the `chatterino-recovery.json`
//! "restart on crash" setting), `RunGui.cpp` (`handleSignal`, which
//! restarts with `--crash-recovery` after 30 s of uptime, and
//! `clearCrashes`, which keeps the five newest reports) and
//! `widgets/dialogs/LastRunCrashDialog.cpp`.
//!
//! C++ catches native crashes with crashpad and writes minidumps. A crash
//! in Rust is a panic, so the panic hook writes a text report (message,
//! location, backtrace) to `Crashes/reports` instead.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// `RECOVERY_FILE`.
const RECOVERY_FILE: &str = "chatterino-recovery.json";
/// The hidden argument a restarted app gets.
pub const CRASH_RECOVERY_ARG: &str = "--crash-recovery";
/// Restart only if the app ran at least this long, so a crash at startup
/// can't loop.
const MIN_UPTIME: Duration = Duration::from_secs(30);
/// `clearCrashes` keeps this many reports.
const KEEP_REPORTS: usize = 5;

/// `readRecoverySettings`: `None` if the file is missing or unreadable.
pub fn read_should_recover(crash_dir: &Path) -> Option<bool> {
    let text = std::fs::read_to_string(crash_dir.join(RECOVERY_FILE)).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    json.get("shouldRecover")?.as_bool()
}

/// `CrashHandler::saveShouldRecover`.
pub fn save_should_recover(crash_dir: &Path, value: bool) {
    let json = serde_json::json!({ "shouldRecover": value }).to_string();
    if let Err(err) = std::fs::write(crash_dir.join(RECOVERY_FILE), json) {
        tracing::warn!(%err, "Failed to write {RECOVERY_FILE}");
    }
}

/// The "Restart on crash" checkbox's value, read from the recovery file
/// once (`CrashHandler::shouldRecover`).
pub fn should_recover() -> bool {
    *recover_flag().lock().unwrap_or_else(|e| e.into_inner())
}

/// Saves the "Restart on crash" checkbox; used after the next restart.
pub fn set_should_recover(on: bool) {
    *recover_flag().lock().unwrap_or_else(|e| e.into_inner()) = on;
    if let Some(dir) = crash_dir() {
        save_should_recover(&dir, on);
    }
}

fn crash_dir() -> Option<PathBuf> {
    chatterino_core::paths::Paths::new(None)
        .ok()
        .map(|p| p.crashdumps)
}

fn recover_flag() -> &'static std::sync::Mutex<bool> {
    static FLAG: std::sync::OnceLock<std::sync::Mutex<bool>> = std::sync::OnceLock::new();
    FLAG.get_or_init(|| {
        let on = crash_dir()
            .and_then(|d| read_should_recover(&d))
            .unwrap_or(false);
        std::sync::Mutex::new(on)
    })
}

/// Installs the panic hook. The setting is read once now; by default (no
/// file yet) the app does not restart, and the file is created with
/// `false` like the C++ constructor does.
pub fn install(crash_dir: PathBuf) {
    let should_recover = match read_should_recover(&crash_dir) {
        Some(value) => value,
        None => {
            save_should_recover(&crash_dir, false);
            false
        }
    };
    let started = Instant::now();
    let reports = crash_dir.join("reports");
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let report = format!(
            "Chatterino {} crashed\n{info}\n\nBacktrace:\n{}\n",
            env!("CARGO_PKG_VERSION"),
            std::backtrace::Backtrace::force_capture()
        );
        if let Some(path) = write_report(&reports, &report) {
            eprintln!("A crash report has been saved to {}", path.display());
        }
        default_hook(info);
        // `handleSignal`: release builds only.
        if !cfg!(debug_assertions) && should_recover && started.elapsed() > MIN_UPTIME {
            restart();
        }
    }));
}

/// Writes `report` to `reports/<unix time>.txt`.
fn write_report(reports: &Path, report: &str) -> Option<PathBuf> {
    std::fs::create_dir_all(reports).ok()?;
    let secs = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = reports.join(format!("crash-{secs}.txt"));
    std::fs::write(&path, report).ok()?;
    Some(path)
}

/// Starts a new copy with `--crash-recovery` and exits this one.
fn restart() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe)
            .arg(CRASH_RECOVERY_ARG)
            .spawn();
    }
    std::process::exit(1);
}

/// `clearCrashes`: deletes all but the newest [`KEEP_REPORTS`] reports.
pub fn clear_old_reports(crash_dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(crash_dir.join("reports")) else {
        return 0;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    let deleted = files
        .iter()
        .skip(KEEP_REPORTS)
        .filter(|(_, p)| std::fs::remove_file(p).is_ok())
        .count();
    tracing::debug!(deleted, "Deleted crash reports");
    deleted
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("c2-crash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn recovery_setting_round_trips_in_cpp_format() {
        let dir = temp("recovery");
        assert_eq!(read_should_recover(&dir), None);
        save_should_recover(&dir, true);
        assert_eq!(
            std::fs::read_to_string(dir.join(RECOVERY_FILE)).unwrap(),
            r#"{"shouldRecover":true}"#
        );
        assert_eq!(read_should_recover(&dir), Some(true));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn keeps_the_five_newest_reports() {
        let dir = temp("reports");
        let reports = dir.join("reports");
        std::fs::create_dir_all(&reports).unwrap();
        for i in 0..7 {
            std::fs::write(reports.join(format!("{i}.txt")), "x").unwrap();
            std::thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(clear_old_reports(&dir), 2);
        assert!(!reports.join("0.txt").exists());
        assert!(!reports.join("1.txt").exists());
        assert!(reports.join("6.txt").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn writes_a_report() {
        let dir = temp("write");
        let path = write_report(&dir.join("reports"), "boom").unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "boom");
        let _ = std::fs::remove_dir_all(dir);
    }
}
