//! The updater, ported from `singletons/Updates.cpp`,
//! `widgets/dialogs/UpdateDialog.cpp` and `widgets/buttons/InitUpdateButton.cpp`.
//!
//! Two channels, both on the repository's GitHub releases. Each release
//! carries an `update.json` (written by `.CI/build-rust-installer.ps1`):
//!
//! - stable: the newest `rust-v*` release (`releases/latest`),
//! - beta (the "Receive beta updates" setting): the rolling `nightly`
//!   pre-release, rebuilt on every merge.
//!
//! Builds are compared by commit time, so a newer build on either channel
//! is an update and an older one never is (7TV's "don't treat downgrades as
//! updates"). Like C++, the app checks on start and when the beta setting
//! changes; it also checks again every few hours, since people leave it
//! open for days. An update shows the update button in the tab bar; its
//! popup downloads the installer (or the portable zip) into `Misc`, hands
//! it to a small PowerShell script that waits for the app to exit, installs
//! it and starts the app again.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;
use serde::Deserialize;
use tokio::runtime::Handle;

pub const REPO_URL: &str = "https://github.com/svnday/Chatterino7_RustRebuild";
const STABLE_INFO_URL: &str =
    "https://github.com/svnday/Chatterino7_RustRebuild/releases/latest/download/update.json";
const BETA_INFO_URL: &str =
    "https://github.com/svnday/Chatterino7_RustRebuild/releases/download/nightly/update.json";
/// How often to look again while the app stays open.
const RECHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// `Updates::Status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    None,
    Searching,
    UpdateAvailable,
    NoUpdateAvailable,
    SearchFailed,
    Downloading,
    DownloadFailed,
    WriteFileFailed,
    RunUpdaterFailed,
}

impl Status {
    /// `Updates::shouldShowUpdateButton`.
    pub fn shows_button(self) -> bool {
        matches!(
            self,
            Self::UpdateAvailable
                | Self::SearchFailed
                | Self::Downloading
                | Self::DownloadFailed
                | Self::WriteFileFailed
                | Self::RunUpdaterFailed
        )
    }

    /// `Updates::isError`.
    pub fn is_error(self) -> bool {
        matches!(
            self,
            Self::SearchFailed
                | Self::DownloadFailed
                | Self::WriteFileFailed
                | Self::RunUpdaterFailed
        )
    }
}

/// A release's `update.json`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OnlineVersion {
    /// The Cargo version, e.g. "0.2.0".
    pub version: String,
    /// The full commit hash it was built from.
    pub commit: String,
    /// That commit's time, Unix seconds.
    pub commit_time: i64,
    /// Whether this is the nightly (beta) build.
    #[serde(default)]
    pub nightly: bool,
    /// `updateexe`: the installer.
    pub installer_url: String,
    /// `portable_download`: the portable zip.
    pub portable_url: String,
}

impl OnlineVersion {
    /// What the popup calls it: "0.2.0", or "nightly abc1234 (2026-12-18)".
    pub fn display(&self) -> String {
        if self.nightly {
            let short: String = self.commit.chars().take(7).collect();
            let date = chrono::DateTime::from_timestamp(self.commit_time, 0)
                .map(|d| d.format(" (%Y-%m-%d)").to_string())
                .unwrap_or_default();
            format!("nightly {short}{date}")
        } else {
            self.version.clone()
        }
    }
}

/// The running build.
#[derive(Debug, Clone, Copy)]
pub struct Build {
    pub commit: &'static str,
    pub commit_time: i64,
}

pub fn current_build() -> Build {
    Build {
        commit: env!("CHATTERINO_GIT_FULL_HASH"),
        commit_time: env!("CHATTERINO_GIT_COMMIT_TIME").parse().unwrap_or(0),
    }
}

/// Whether `online` is newer than the running build. Builds without git
/// information never update.
pub fn is_update(current: Build, online: &OnlineVersion) -> bool {
    if current.commit.is_empty() || current.commit_time <= 0 {
        return false;
    }
    let same =
        online.commit.starts_with(current.commit) || current.commit.starts_with(&online.commit);
    !same && online.commit_time > current.commit_time
}

/// How this copy was installed, from the `modes` file next to the exe that
/// the release builds ship (`common/Modes.cpp`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallKind {
    /// Installed with the installer: run the new installer.
    Installer { exe: PathBuf },
    /// The portable zip: unpack the new zip over the folder.
    Portable { exe: PathBuf, dir: PathBuf },
    /// A build from source (or not Windows): open the release page.
    Manual,
}

pub fn install_kind() -> InstallKind {
    let Some(exe) = std::env::current_exe().ok() else {
        return InstallKind::Manual;
    };
    let Some(dir) = exe.parent().map(Path::to_path_buf) else {
        return InstallKind::Manual;
    };
    let Ok(modes) = std::fs::read_to_string(dir.join("modes")) else {
        return InstallKind::Manual;
    };
    kind_from_modes(&modes, exe, dir)
}

fn kind_from_modes(modes: &str, exe: PathBuf, dir: PathBuf) -> InstallKind {
    if !cfg!(windows) {
        return InstallKind::Manual;
    }
    if modes.lines().any(|l| l.trim() == "portable") {
        InstallKind::Portable { exe, dir }
    } else {
        InstallKind::Installer { exe }
    }
}

#[derive(Default)]
struct State {
    status: Status,
    online: Option<OnlineVersion>,
    /// The channel of the last check (`None` before the first).
    beta: Option<bool>,
    last_check: Option<Instant>,
    /// The button was dismissed; shown again on the next status change.
    dismissed: bool,
    /// Set once the updater runs: the app should close.
    quit: bool,
}

struct Updater {
    runtime: Handle,
    client: reqwest::Client,
    ctx: egui::Context,
    misc_dir: Option<PathBuf>,
    state: Mutex<State>,
}

static UPDATER: OnceLock<Arc<Updater>> = OnceLock::new();

/// Starts the updater; without it nothing is checked.
/// `Updates::deleteOldFiles` runs first.
pub fn init(
    runtime: Handle,
    client: reqwest::Client,
    ctx: egui::Context,
    misc_dir: Option<PathBuf>,
) {
    // Before any check, so a new download is never removed. By now the
    // updater script that started this process is done with them.
    if let Some(dir) = &misc_dir {
        for name in ["Update.exe", "update.zip", "update.ps1"] {
            let _ = std::fs::remove_file(dir.join(name));
        }
    }
    let _ = UPDATER.set(Arc::new(Updater {
        runtime,
        client,
        ctx,
        misc_dir,
        state: Mutex::new(State::default()),
    }));
}

fn updater() -> Option<&'static Arc<Updater>> {
    UPDATER.get()
}

fn set_status(u: &Updater, status: Status) {
    if let Ok(mut s) = u.state.lock()
        && s.status != status
    {
        s.status = status;
        s.dismissed = false;
    }
    u.ctx.request_repaint();
}

/// Called every frame: checks on start, when the beta setting changes and
/// every few hours.
pub fn tick(beta: bool) {
    let Some(u) = updater() else { return };
    let due = {
        let Ok(s) = u.state.lock() else { return };
        let busy = matches!(s.status, Status::Searching | Status::Downloading) || s.quit;
        !busy && (s.beta != Some(beta) || s.last_check.is_none_or(|t| t.elapsed() >= RECHECK_EVERY))
    };
    if due {
        check(beta);
    }
}

fn info_url(beta: bool) -> String {
    if let Ok(url) = std::env::var("CHATTERINO_UPDATE_INFO_URL")
        && !url.is_empty()
    {
        return url;
    }
    (if beta { BETA_INFO_URL } else { STABLE_INFO_URL }).to_owned()
}

/// `Updates::checkForUpdates`.
pub fn check(beta: bool) {
    let Some(u) = updater() else { return };
    if current_build().commit_time <= 0 {
        // A build without git information can't tell what is newer.
        return;
    }
    if let Ok(mut s) = u.state.lock() {
        s.beta = Some(beta);
        s.last_check = Some(Instant::now());
    }
    // A recheck while an update is shown keeps the button (and a dismissal)
    // until the answer changes something.
    if snapshot().status != Status::UpdateAvailable {
        set_status(u, Status::Searching);
    }
    let u = Arc::clone(u);
    let url = info_url(beta);
    let runtime = u.runtime.clone();
    runtime.spawn(async move {
        tracing::debug!("checking for updates at {url}");
        let result = async {
            let response = u
                .client
                .get(&url)
                .timeout(Duration::from_secs(60))
                .send()
                .await?;
            if response.status() == reqwest::StatusCode::NOT_FOUND {
                // No release on this channel yet.
                return Ok(None);
            }
            response
                .error_for_status()?
                .json::<OnlineVersion>()
                .await
                .map(Some)
        }
        .await;
        match result {
            Ok(Some(online)) => {
                let available = is_update(current_build(), &online);
                if let Ok(mut s) = u.state.lock() {
                    // A newer build than the one dismissed shows again.
                    if s.online.as_ref().is_some_and(|o| o.commit != online.commit) {
                        s.dismissed = false;
                    }
                    s.online = Some(online);
                }
                set_status(
                    &u,
                    if available {
                        Status::UpdateAvailable
                    } else {
                        Status::NoUpdateAvailable
                    },
                );
            }
            Ok(None) => {
                tracing::info!("no release at {url}");
                set_status(&u, Status::NoUpdateAvailable);
            }
            Err(err) => {
                tracing::warn!("update check failed: {err}");
                set_status(&u, Status::SearchFailed);
            }
        }
    });
}

/// Checks again on the channel of the last check (the About page's
/// "Check for updates").
pub fn recheck() {
    let beta = updater()
        .and_then(|u| u.state.lock().ok())
        .and_then(|s| s.beta)
        .unwrap_or(false);
    check(beta);
}

/// A copy of what the UI shows.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub status: Status,
    pub online: Option<OnlineVersion>,
    pub dismissed: bool,
}

pub fn snapshot() -> Snapshot {
    updater()
        .and_then(|u| u.state.lock().ok())
        .map(|s| Snapshot {
            status: s.status,
            online: s.online.clone(),
            dismissed: s.dismissed,
        })
        .unwrap_or_default()
}

/// The update button's "Dismiss": hides it until the status changes.
pub fn dismiss() {
    if let Some(mut s) = updater().and_then(|u| u.state.lock().ok()) {
        s.dismissed = true;
    }
}

/// True once, after the updater started: the app should close so it can
/// replace the files.
pub fn take_quit() -> bool {
    updater()
        .and_then(|u| u.state.lock().ok())
        .is_some_and(|mut s| std::mem::take(&mut s.quit))
}

/// `UpdateDialog::updateStatusChanged`'s text.
pub fn status_text(snap: &Snapshot) -> String {
    match snap.status {
        Status::UpdateAvailable => {
            let version = snap.online.as_ref().map(OnlineVersion::display).unwrap_or_default();
            if install_kind() == InstallKind::Manual {
                format!(
                    "An update ({version}) is available.\n\nDo you want to open the download page?"
                )
            } else {
                format!("An update ({version}) is available.\n\nDo you want to download and install it?")
            }
        }
        Status::SearchFailed => "Failed to load version information.".to_owned(),
        Status::Downloading => {
            "Downloading updates.\n\nChatterino will restart automatically when the download is done."
                .to_owned()
        }
        Status::DownloadFailed => "Failed to download the update.".to_owned(),
        Status::WriteFileFailed => "Failed to save the update to disk.".to_owned(),
        Status::RunUpdaterFailed => "Failed to run the updater.".to_owned(),
        Status::Searching => "Checking for updates...".to_owned(),
        Status::NoUpdateAvailable => "Chatterino is up to date.".to_owned(),
        Status::None => String::new(),
    }
}

/// The release page of the channel `online` came from.
fn release_page(online: Option<&OnlineVersion>) -> String {
    match online {
        Some(o) if o.nightly => format!("{REPO_URL}/releases/tag/nightly"),
        _ => format!("{REPO_URL}/releases/latest"),
    }
}

/// `Updates::installUpdates`.
pub fn install() {
    let Some(u) = updater() else { return };
    let snap = snapshot();
    if snap.status != Status::UpdateAvailable {
        return;
    }
    let Some(online) = snap.online else { return };
    let kind = install_kind();
    let (url, file_name) = match &kind {
        InstallKind::Manual => {
            let _ = webbrowser::open(&release_page(Some(&online)));
            return;
        }
        InstallKind::Installer { .. } => (online.installer_url.clone(), "Update.exe"),
        InstallKind::Portable { .. } => (online.portable_url.clone(), "update.zip"),
    };
    let Some(misc) = u.misc_dir.clone() else {
        set_status(u, Status::WriteFileFailed);
        return;
    };
    set_status(u, Status::Downloading);
    let u = Arc::clone(u);
    let runtime = u.runtime.clone();
    runtime.spawn(async move {
        let bytes = async {
            u.client
                .get(&url)
                .timeout(Duration::from_secs(600))
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await
        }
        .await;
        let bytes = match bytes {
            Ok(b) => b,
            Err(err) => {
                tracing::warn!("update download failed: {err}");
                set_status(&u, Status::DownloadFailed);
                return;
            }
        };
        let file = misc.join(file_name);
        let script = misc.join("update.ps1");
        if let Err(err) =
            std::fs::write(&file, &bytes).and_then(|()| std::fs::write(&script, UPDATE_SCRIPT))
        {
            tracing::warn!("couldn't save the update: {err}");
            set_status(&u, Status::WriteFileFailed);
            return;
        }
        match run_updater(&kind, &script, &file, &misc) {
            Ok(()) => {
                if let Ok(mut s) = u.state.lock() {
                    s.quit = true;
                }
                u.ctx.request_repaint();
            }
            Err(err) => {
                tracing::warn!("couldn't start the updater: {err}");
                set_status(&u, Status::RunUpdaterFailed);
            }
        }
    });
}

/// Waits for the app (by process id) to exit, installs the update, then
/// starts the app again. Errors go to `update-log.txt` beside it.
const UPDATE_SCRIPT: &str = r#"param(
    [int]$ProcessId,
    [string]$Kind,
    [string]$File,
    [string]$AppDir,
    [string]$Exe,
    [string]$Log
)
try {
    $p = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
    if ($p -and -not $p.WaitForExit(60000)) { $p.Kill(); $p.WaitForExit(10000) | Out-Null }
    Start-Sleep -Milliseconds 500
    if ($Kind -eq 'installer') {
        Start-Process -FilePath $File -ArgumentList '/SILENT', '/SP-', '/SUPPRESSMSGBOXES', '/NOCANCEL', '/NORESTART' -Wait -ErrorAction Stop
    }
    else {
        Expand-Archive -LiteralPath $File -DestinationPath $AppDir -Force -ErrorAction Stop
    }
}
catch {
    "$(Get-Date -Format o) $_" | Out-File -FilePath $Log -Append
}
Start-Process -FilePath $Exe
"#;

#[cfg(windows)]
fn run_updater(kind: &InstallKind, script: &Path, file: &Path, misc: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let (kind_arg, exe, app_dir) = match kind {
        InstallKind::Installer { exe } => ("installer", exe, exe.parent().unwrap_or(misc)),
        InstallKind::Portable { exe, dir } => ("portable", exe, dir.as_path()),
        InstallKind::Manual => return Ok(()),
    };
    std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(script)
        .arg("-ProcessId")
        .arg(std::process::id().to_string())
        .arg("-Kind")
        .arg(kind_arg)
        .arg("-File")
        .arg(file)
        .arg("-AppDir")
        .arg(app_dir)
        .arg("-Exe")
        .arg(exe)
        .arg("-Log")
        .arg(misc.join("update-log.txt"))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(drop)
}

#[cfg(not(windows))]
fn run_updater(_: &InstallKind, _: &Path, _: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "automatic updates are only available on Windows",
    ))
}

/// The update button and its popup (`initUpdateButton` + `UpdateDialog`),
/// drawn into `rect` of the tab bar.
pub fn button_ui(ui: &mut egui::Ui, rect: egui::Rect, open: &mut bool) {
    let snap = snapshot();
    let image = if snap.status.is_error() {
        egui::include_image!("../../../resources/buttons/updateError-darkMode.svg")
    } else {
        egui::include_image!("../../../resources/buttons/update-darkMode.svg")
    };
    let button = ui
        .put(rect, egui::Button::image(image).frame(false))
        .on_hover_text("Update");
    if button.clicked() {
        *open = !*open;
    }
    if !*open {
        return;
    }
    let mut close = false;
    let area = egui::Area::new(egui::Id::unique("update-dialog"))
        .order(egui::Order::Foreground)
        .fixed_pos(button.rect.left_bottom())
        .pivot(egui::Align2::RIGHT_TOP)
        .constrain(true)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(250.0);
                ui.label(status_text(&snap));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if snap.status == Status::UpdateAvailable {
                        let text = if install_kind() == InstallKind::Manual {
                            "Yes"
                        } else {
                            "Install"
                        };
                        if ui.button(text).clicked() {
                            install();
                            close = true;
                        }
                    }
                    if ui.button("Dismiss").clicked() {
                        dismiss();
                        close = true;
                    }
                });
            });
        });
    // `WindowDeactivateAction::Delete`: clicking elsewhere closes it.
    if close || (area.response.clicked_elsewhere() && !button.clicked()) {
        *open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn online(commit: &str, time: i64) -> OnlineVersion {
        OnlineVersion {
            version: "0.2.0".to_owned(),
            commit: commit.to_owned(),
            commit_time: time,
            nightly: false,
            installer_url: String::new(),
            portable_url: String::new(),
        }
    }

    #[test]
    fn newer_commit_is_an_update() {
        let current = Build {
            commit: "aaaa",
            commit_time: 100,
        };
        assert!(is_update(current, &online("bbbb", 200)));
    }

    #[test]
    fn same_or_older_commit_is_not() {
        let current = Build {
            commit: "aaaa1111",
            commit_time: 100,
        };
        assert!(!is_update(current, &online("aaaa1111", 100)));
        // A short hash from GIT_HASH matches the full one.
        assert!(!is_update(
            Build {
                commit: "aaaa",
                commit_time: 100
            },
            &online("aaaa1111", 300)
        ));
        // Going from beta back to stable is no downgrade.
        assert!(!is_update(current, &online("bbbb", 50)));
    }

    #[test]
    fn build_without_git_never_updates() {
        let current = Build {
            commit: "",
            commit_time: 0,
        };
        assert!(!is_update(current, &online("bbbb", 200)));
    }

    #[test]
    fn parses_update_json() {
        let json = r#"{
            "version": "0.1.0",
            "commit": "41e5aec9d85b3a932eaed6998ad99418d25f8c37",
            "commit_time": 1766095200,
            "nightly": true,
            "installer_url": "https://example.com/a.exe",
            "portable_url": "https://example.com/a.zip"
        }"#;
        let v: OnlineVersion = serde_json::from_str(json).unwrap();
        assert!(v.nightly);
        assert_eq!(v.display(), "nightly 41e5aec (2025-12-18)");
        let stable = OnlineVersion {
            nightly: false,
            ..v
        };
        assert_eq!(stable.display(), "0.1.0");
    }

    #[test]
    fn modes_file_picks_install_kind() {
        let exe = PathBuf::from("C:/x/chatterino.exe");
        let dir = PathBuf::from("C:/x");
        let portable = kind_from_modes("nightly\nportable\n", exe.clone(), dir.clone());
        let installed = kind_from_modes("nightly\n", exe.clone(), dir.clone());
        if cfg!(windows) {
            assert_eq!(
                portable,
                InstallKind::Portable {
                    exe: exe.clone(),
                    dir
                }
            );
            assert_eq!(installed, InstallKind::Installer { exe });
        } else {
            assert_eq!(portable, InstallKind::Manual);
            assert_eq!(installed, InstallKind::Manual);
        }
    }

    #[test]
    fn button_shows_for_updates_and_errors() {
        assert!(Status::UpdateAvailable.shows_button());
        assert!(Status::SearchFailed.shows_button());
        assert!(!Status::NoUpdateAvailable.shows_button());
        assert!(!Status::Searching.shows_button());
        assert!(Status::DownloadFailed.is_error());
        assert!(!Status::UpdateAvailable.is_error());
    }
}
