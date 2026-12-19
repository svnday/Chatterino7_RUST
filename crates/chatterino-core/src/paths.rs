//! Where Chatterino keeps its files.
//!
//! Ported from `singletons/Paths.cpp` and `common/Modes.cpp`. The layout
//! under the root is the same as the C++ app's (`Settings`, `Cache`,
//! `Logs`, ...). The root itself is different on purpose: the Rust app
//! uses `Rusterino` so it never overwrites the settings of an installed
//! C++ Chatterino running beside it. [`Paths::cpp_root`] points at the C++
//! folder for importing.
//!
//! Builds up to 0.1.0 used `Chatterino2-Rust` (`chatterino-rust` off
//! Windows); [`migrate_legacy_root`] moves that folder over on the first
//! start of a newer build.

use std::io;
use std::path::{Path, PathBuf};

/// The app-data folder and its subfolders (`Paths::initSubDirectories`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// `rootAppDataDirectory`.
    pub root: PathBuf,
    pub settings: PathBuf,
    /// The default cache folder; see [`Paths::cache_directory`].
    pub cache: PathBuf,
    pub logs: PathBuf,
    pub misc: PathBuf,
    /// `ProfileAvatars/twitch`.
    pub avatars: PathBuf,
    pub plugins: PathBuf,
    pub themes: PathBuf,
    pub crashdumps: PathBuf,
    pub dictionaries: PathBuf,
    /// Whether this is a portable install (`Modes::isPortable`).
    pub portable: bool,
}

impl Paths {
    /// Finds the root and creates every subfolder.
    ///
    /// `portable_dir` is `--portable-dir` style override. Without it, the
    /// app is portable if `modes` next to the executable has a line
    /// `portable`, and then the executable's folder is the root.
    ///
    /// The answer without an override is found once per process: looking
    /// reads `modes` and checks every folder on disk, and callers ask often
    /// (some while drawing).
    pub fn new(portable_dir: Option<PathBuf>) -> io::Result<Self> {
        if portable_dir.is_some() {
            return Self::find(portable_dir);
        }
        static FOUND: std::sync::OnceLock<Paths> = std::sync::OnceLock::new();
        if let Some(paths) = FOUND.get() {
            return Ok(paths.clone());
        }
        // A failure isn't kept: the next call tries again.
        let paths = Self::find(None)?;
        Ok(FOUND.get_or_init(|| paths).clone())
    }

    fn find(portable_dir: Option<PathBuf>) -> io::Result<Self> {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let portable = portable_dir.is_some() || exe_dir.as_deref().is_some_and(is_portable);
        let root = match (portable_dir, exe_dir) {
            (Some(dir), _) => dir,
            (None, Some(dir)) if portable => dir,
            _ => {
                let root = app_data_location(RUST_APP_NAME)
                    .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no app data folder"))?;
                // Once per process: later calls see the moved folder, or
                // keep using the old one if it couldn't be moved this time.
                static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
                ROOT.get_or_init(|| match app_data_location(LEGACY_RUST_APP_NAME) {
                    Some(legacy) if !migrate_legacy_root(&legacy, &root) => legacy,
                    _ => root,
                })
                .clone()
            }
        };
        Self::at(root, portable)
    }

    /// The layout under `root`, creating every folder.
    pub fn at(root: PathBuf, portable: bool) -> io::Result<Self> {
        let make = |name: &str| -> io::Result<PathBuf> {
            let path = root.join(name);
            std::fs::create_dir_all(&path)?;
            Ok(path)
        };
        std::fs::create_dir_all(&root)?;
        Ok(Self {
            settings: make("Settings")?,
            cache: make("Cache")?,
            logs: make("Logs")?,
            misc: make("Misc")?,
            avatars: make(&format!(
                "ProfileAvatars{}twitch",
                std::path::MAIN_SEPARATOR
            ))?,
            plugins: make("Plugins")?,
            themes: make("Themes")?,
            crashdumps: make("Crashes")?,
            dictionaries: make("Dictionaries")?,
            root,
            portable,
        })
    }

    /// `Paths::cacheDirectory`: the `/cache/path` setting if it is set,
    /// otherwise `Cache` under the root.
    pub fn cache_directory(&self, setting: &str) -> PathBuf {
        if setting.is_empty() {
            self.cache.clone()
        } else {
            let path = PathBuf::from(setting);
            let _ = std::fs::create_dir_all(&path);
            path
        }
    }

    /// The installed C++ Chatterino's root, which may not exist.
    pub fn cpp_root() -> Option<PathBuf> {
        app_data_location(CPP_APP_NAME)
    }
}

/// The Rust app's folder name under the platform's app data folder.
#[cfg(windows)]
const RUST_APP_NAME: &str = "Rusterino";
#[cfg(not(windows))]
const RUST_APP_NAME: &str = "rusterino";

/// The folder name builds up to 0.1.0 used.
#[cfg(windows)]
const LEGACY_RUST_APP_NAME: &str = "Chatterino2-Rust";
#[cfg(not(windows))]
const LEGACY_RUST_APP_NAME: &str = "chatterino-rust";

/// Left in the old folder when it could only be copied, so a later start
/// knows it is safe to delete.
const MIGRATED_MARKER: &str = "MOVED-TO-RUSTERINO.txt";

/// Moves the old app-data folder `legacy` to `root`, once.
///
/// Nothing happens if `root` already exists (other than finishing the
/// clean-up of a copied `legacy`) or `legacy` doesn't. The folder is
/// renamed when possible, so everything comes along (settings, window
/// layout, logs, crash reports, `Misc\update-log.txt`). If Windows refuses
/// the rename (a file inside is still open, e.g. by the updater that just
/// started us), it is copied instead, skipping the image cache, into a
/// temporary folder that is renamed to `root` only once complete; the old
/// folder is then deleted, or marked to be deleted on a later start.
///
/// Returns false only if `legacy` is still the folder to use: it could be
/// neither renamed nor copied, and starting with an empty `root` would
/// hide the user's accounts and settings (and stop the next start from
/// trying again).
pub fn migrate_legacy_root(legacy: &Path, root: &Path) -> bool {
    if root.exists() {
        if legacy.join(MIGRATED_MARKER).is_file() {
            remove_copied_legacy(legacy);
        }
        return true;
    }
    if !legacy.is_dir() {
        return true;
    }
    for attempt in 0..5 {
        match std::fs::rename(legacy, root) {
            Ok(()) => {
                tracing::info!("moved {} to {}", legacy.display(), root.display());
                return true;
            }
            // Another instance starting at the same time moved it first.
            Err(_) if root.exists() || !legacy.is_dir() => return true,
            Err(err) => {
                tracing::debug!("couldn't rename the old app-data folder (try {attempt}): {err}");
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
    }
    let mut tmp = root.as_os_str().to_owned();
    // Per process, so two instances copying at once never share it.
    tmp.push(format!(".migrating-{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    let copied = copy_dir(legacy, &tmp, true).and_then(|()| std::fs::rename(&tmp, root));
    match copied {
        Ok(()) => {
            tracing::info!("copied {} to {}", legacy.display(), root.display());
            let _ = std::fs::write(
                legacy.join(MIGRATED_MARKER),
                format!("Rusterino now keeps its files in {}\n", root.display()),
            );
            remove_copied_legacy(legacy);
            true
        }
        Err(_) if root.exists() || !legacy.is_dir() => {
            let _ = std::fs::remove_dir_all(&tmp);
            true
        }
        Err(err) => {
            tracing::warn!("couldn't move the old app-data folder, using it as is: {err}");
            let _ = std::fs::remove_dir_all(&tmp);
            false
        }
    }
}

/// Deletes an old folder that was copied over, keeping the marker until
/// everything else is gone so a later start can finish the job.
fn remove_copied_legacy(legacy: &Path) {
    let Ok(entries) = std::fs::read_dir(legacy) else {
        return;
    };
    let mut done = true;
    for entry in entries.flatten() {
        if entry.file_name() == MIGRATED_MARKER {
            continue;
        }
        let path = entry.path();
        let removed = if entry.file_type().is_ok_and(|t| t.is_dir()) {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        done &= removed.is_ok();
    }
    if done {
        let _ = std::fs::remove_dir_all(legacy);
    }
}

/// Copies `from` into a new folder `to`. Skips `Cache` at the top level
/// when `top` is set (it is only downloaded images and can be large).
fn copy_dir(from: &Path, to: &Path, top: bool) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if top && name == "Cache" {
            continue;
        }
        let target = to.join(&name);
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_dir(&entry.path(), &target, false)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// `QStandardPaths::AppDataLocation` for the application name
/// `chatterino`; on Windows Chatterino renames it to `Chatterino2`, since
/// Chatterino 1 owns `Chatterino`.
#[cfg(windows)]
const CPP_APP_NAME: &str = "Chatterino2";
#[cfg(not(windows))]
const CPP_APP_NAME: &str = "chatterino";

/// `QStandardPaths::writableLocation(AppDataLocation)` for `name`.
fn app_data_location(name: &str) -> Option<PathBuf> {
    let env = |key| {
        std::env::var_os(key)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        env("APPDATA")?
    } else if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Application Support")
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")))?
    };
    Some(base.join(name))
}

/// `Modes`: a `modes` file next to the executable with a line `portable`.
fn is_portable(exe_dir: &Path) -> bool {
    std::fs::read_to_string(exe_dir.join("modes"))
        .is_ok_and(|text| text.lines().any(|l| l.trim() == "portable"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("c2-paths-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn creates_the_cpp_layout() {
        let root = temp("layout");
        let paths = Paths::at(root.clone(), false).unwrap();
        for dir in [
            "Settings", "Cache", "Logs", "Misc", "Plugins", "Themes", "Crashes",
        ] {
            assert!(root.join(dir).is_dir(), "{dir}");
        }
        assert!(root.join("ProfileAvatars").join("twitch").is_dir());
        assert_eq!(paths.cache_directory(""), root.join("Cache"));
        let custom = root.join("custom");
        assert_eq!(paths.cache_directory(custom.to_str().unwrap()), custom);
        assert!(custom.is_dir());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn modes_file_makes_it_portable() {
        let dir = temp("modes");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!is_portable(&dir));
        std::fs::write(dir.join("modes"), "externally-packaged\r\n portable \n").unwrap();
        assert!(is_portable(&dir));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn migrates_the_legacy_folder() {
        let base = temp("migrate");
        let legacy = base.join("Chatterino2-Rust");
        let root = base.join("Rusterino");
        std::fs::create_dir_all(legacy.join("Settings")).unwrap();
        std::fs::create_dir_all(legacy.join("Misc")).unwrap();
        std::fs::write(legacy.join("Settings").join("settings.json"), "{}").unwrap();
        std::fs::write(legacy.join("Misc").join("update-log.txt"), "x").unwrap();
        assert!(migrate_legacy_root(&legacy, &root));
        assert!(!legacy.exists());
        assert_eq!(
            std::fs::read_to_string(root.join("Settings").join("settings.json")).unwrap(),
            "{}"
        );
        assert!(root.join("Misc").join("update-log.txt").is_file());

        // A second legacy folder appearing later is left alone.
        std::fs::create_dir_all(legacy.join("Settings")).unwrap();
        std::fs::write(legacy.join("Settings").join("settings.json"), "old").unwrap();
        assert!(migrate_legacy_root(&legacy, &root));
        assert_eq!(
            std::fs::read_to_string(root.join("Settings").join("settings.json")).unwrap(),
            "{}"
        );
        assert!(legacy.exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn copy_skips_cache_and_marked_leftovers_are_removed() {
        let base = temp("copy");
        let legacy = base.join("old");
        let copy = base.join("new");
        std::fs::create_dir_all(legacy.join("Cache")).unwrap();
        std::fs::create_dir_all(legacy.join("Settings")).unwrap();
        std::fs::write(legacy.join("Cache").join("img"), "x").unwrap();
        std::fs::write(legacy.join("Settings").join("a.json"), "a").unwrap();
        copy_dir(&legacy, &copy, true).unwrap();
        assert!(copy.join("Settings").join("a.json").is_file());
        assert!(!copy.join("Cache").exists());

        std::fs::write(legacy.join(MIGRATED_MARKER), "").unwrap();
        assert!(migrate_legacy_root(&legacy, &copy));
        assert!(!legacy.exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn override_is_portable() {
        let dir = temp("override");
        let paths = Paths::new(Some(dir.clone())).unwrap();
        assert!(paths.portable);
        assert_eq!(paths.root, dir);
        let _ = std::fs::remove_dir_all(dir);
    }
}
