//! Streamer mode: when it is on, and how often streaming software is
//! looked for.
//!
//! Ported from `singletons/StreamerMode.cpp`. Looking at the running
//! processes is Windows code in the app; this is the part that decides.

use std::sync::atomic::{AtomicU8, Ordering};

/// `common/StreamerModeSetting.hpp` (`/streamerMode/enabled`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Disabled,
    Enabled,
    /// "Automatic (Detect streaming software)".
    DetectStreamingSoftware,
}

/// `StreamerModePrivate::isEnabled`: on when set to Enabled, or when set
/// to detect and streaming software was found by the last check.
pub fn is_active(mode: Mode, detected: bool) -> bool {
    match mode {
        Mode::Disabled => false,
        Mode::Enabled => true,
        Mode::DetectStreamingSoftware => detected,
    }
}

/// `broadcastingBinaries` on Windows.
pub const BROADCASTING_BINARIES: [&str; 6] = [
    "obs.exe",
    "obs64.exe",
    "PRISMLiveStudio.exe",
    "XSplit.Core.exe",
    "TwitchStudio.exe",
    "vMix64.exe",
];

/// Whether a process with this executable name is streaming software.
/// Windows file names ignore case, so this does too.
pub fn is_broadcasting_binary(name: &str) -> bool {
    BROADCASTING_BINARIES
        .iter()
        .any(|b| b.eq_ignore_ascii_case(name))
}

/// Whether `tasklist /NH /FO CSV` output lists streaming software. Each
/// line starts with the quoted image name: `"obs64.exe","1234",...`.
pub fn tasklist_has_broadcaster(output: &str) -> bool {
    output.lines().any(|line| {
        line.trim_start()
            .strip_prefix('"')
            .and_then(|rest| rest.split('"').next())
            .is_some_and(is_broadcasting_binary)
    })
}

/// How often the timer fires while detecting (`timer_->start(20s)`).
pub const CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(20);

/// `SKIPPED_TIMEOUTS`: timer ticks skipped when nothing asked whether
/// streamer mode is on in the meantime.
pub const SKIPPED_TIMEOUTS: u8 = 5;

/// The timer's `timeouts_` counter: the processes are looked at on every
/// tick while something keeps asking whether streamer mode is on, and on
/// every sixth tick otherwise.
#[derive(Debug)]
pub struct CheckSchedule {
    timeouts: AtomicU8,
}

impl CheckSchedule {
    pub const fn new() -> Self {
        Self {
            timeouts: AtomicU8::new(0),
        }
    }

    /// `isEnabled` was called: check on the next tick.
    pub fn mark_queried(&self) {
        self.timeouts.store(SKIPPED_TIMEOUTS, Ordering::Relaxed);
    }

    /// A timer tick: whether to look at the processes now.
    pub fn tick(&self) -> bool {
        let timeouts = self.timeouts.fetch_add(1, Ordering::Relaxed);
        if timeouts < SKIPPED_TIMEOUTS {
            return false;
        }
        self.timeouts.store(0, Ordering::Relaxed);
        true
    }
}

impl Default for CheckSchedule {
    fn default() -> Self {
        Self::new()
    }
}

/// The `setStreamerMode` hotkey (`Window::addShortcuts`): the new setting
/// for its argument (`toggle` when there is none), or the message for an
/// unknown argument. Toggling turns it off when it is on (also when it was
/// detected) and on otherwise.
pub fn hotkey_mode(argument: Option<&str>, active: bool) -> Result<Mode, String> {
    match argument.unwrap_or("toggle") {
        "off" => Ok(Mode::Disabled),
        "on" => Ok(Mode::Enabled),
        "toggle" if active => Ok(Mode::Disabled),
        "toggle" => Ok(Mode::Enabled),
        "auto" => Ok(Mode::DetectStreamingSoftware),
        arg => Err(format!(
            "Invalid argument for setStreamerMode hotkey: {arg}. Use \"on\", \"off\", \"toggle\" or \"auto\"."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_follows_the_setting_and_detection() {
        assert!(!is_active(Mode::Disabled, true));
        assert!(is_active(Mode::Enabled, false));
        assert!(is_active(Mode::DetectStreamingSoftware, true));
        assert!(!is_active(Mode::DetectStreamingSoftware, false));
    }

    #[test]
    fn knows_streaming_software() {
        assert!(is_broadcasting_binary("obs64.exe"));
        assert!(is_broadcasting_binary("OBS64.EXE"));
        assert!(is_broadcasting_binary("vMix64.exe"));
        assert!(!is_broadcasting_binary("obs64"));
        assert!(!is_broadcasting_binary("chatterino.exe"));
    }

    #[test]
    fn reads_tasklist_output() {
        let out = "\"System Idle Process\",\"0\",\"Services\",\"0\",\"8 K\"\r\n\
                   \"chatterino.exe\",\"42\",\"Console\",\"1\",\"200,000 K\"\r\n";
        assert!(!tasklist_has_broadcaster(out));
        let out = format!("{out}\"obs64.exe\",\"1234\",\"Console\",\"1\",\"300,000 K\"\r\n");
        assert!(tasklist_has_broadcaster(&out));
        assert!(!tasklist_has_broadcaster(""));
        assert!(!tasklist_has_broadcaster("INFO: No tasks are running."));
    }

    #[test]
    fn skips_ticks_unless_queried() {
        let s = CheckSchedule::new();
        // Nothing asked: five ticks are skipped, the sixth checks.
        for _ in 0..SKIPPED_TIMEOUTS {
            assert!(!s.tick());
        }
        assert!(s.tick());
        assert!(!s.tick());
        // Asked since the last tick: the next one checks.
        s.mark_queried();
        assert!(s.tick());
        assert!(!s.tick());
    }

    #[test]
    fn hotkey_sets_the_mode() {
        assert_eq!(hotkey_mode(Some("off"), true), Ok(Mode::Disabled));
        assert_eq!(hotkey_mode(Some("on"), false), Ok(Mode::Enabled));
        assert_eq!(
            hotkey_mode(Some("auto"), false),
            Ok(Mode::DetectStreamingSoftware)
        );
        assert_eq!(hotkey_mode(None, true), Ok(Mode::Disabled));
        assert_eq!(hotkey_mode(Some("toggle"), false), Ok(Mode::Enabled));
        assert!(hotkey_mode(Some("bogus"), false).is_err());
    }
}
