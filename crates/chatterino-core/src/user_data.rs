//! Per-user data kept in `user-data.json` next to `settings.json`: a
//! custom name color and notes, by user ID.
//!
//! Ported from `controllers/userdata/UserDataController.cpp` and
//! `UserData.hpp`. The file has the C++ format (`{"users": {"<id>":
//! {"color": "#rrggbb", "notes": "..."}}}`), so one copied from Chatterino
//! works as is.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What is stored for one user (`UserData`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserData {
    /// A `#rrggbb` color for the user's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl UserData {
    pub fn is_empty(&self) -> bool {
        self.color.is_none() && self.notes.is_empty()
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    users: BTreeMap<String, UserData>,
}

/// The users' data, saved on every change (`SaveAllTheTime`).
#[derive(Debug, Default)]
pub struct UserDataStore {
    path: Option<PathBuf>,
    users: BTreeMap<String, UserData>,
}

impl UserDataStore {
    /// Loads `path`; a missing or unreadable file means no data.
    pub fn load(path: PathBuf) -> Self {
        let users = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| match serde_json::from_str::<File>(&text) {
                Ok(file) => Some(file.users),
                Err(err) => {
                    tracing::warn!("could not read {}: {err}", path.display());
                    None
                }
            })
            .unwrap_or_default();
        Self {
            path: Some(path),
            users,
        }
    }

    /// `getUser`.
    pub fn get(&self, user_id: &str) -> Option<&UserData> {
        if user_id.is_empty() {
            return None;
        }
        self.users.get(user_id)
    }

    /// `setUserNotes`.
    pub fn set_notes(&mut self, user_id: &str, notes: &str) {
        if user_id.is_empty() {
            return;
        }
        self.users.entry(user_id.to_owned()).or_default().notes = notes.to_owned();
        self.update();
    }

    /// Drops empty entries and saves.
    fn update(&mut self) {
        self.users.retain(|_, u| !u.is_empty());
        if let Some(path) = &self.path
            && let Err(err) = self.save(path)
        {
            tracing::warn!("could not save {}: {err}", path.display());
        }
    }

    fn save(&self, path: &Path) -> std::io::Result<()> {
        let file = File {
            users: self.users.clone(),
        };
        let text = serde_json::to_string_pretty(&file).map_err(std::io::Error::other)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)
    }
}

/// `UserInfoPopup::updateNotes`: what the card shows under its buttons,
/// if anything. Notes that are only whitespace show nothing.
pub fn notes_preview(notes: Option<&str>, hidden_by_streamer_mode: bool) -> Option<&str> {
    let notes = notes.filter(|n| !n.trim().is_empty())?;
    if hidden_by_streamer_mode {
        return Some("Notes hidden in streamer mode.");
    }
    Some(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_cpp_file_format() {
        let dir = std::env::temp_dir().join(format!("user-data-test-{}", std::process::id()));
        let path = dir.join("user-data.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &path,
            r##"{"users": {"11": {"color": "#ff0000"}, "22": {"notes": "old"}}}"##,
        )
        .unwrap();

        let mut store = UserDataStore::load(path.clone());
        assert_eq!(store.get("11").unwrap().color.as_deref(), Some("#ff0000"));
        store.set_notes("11", "**friend**");
        store.set_notes("22", "");
        store.set_notes("", "ignored");

        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            saved,
            serde_json::json!({"users": {"11": {"color": "#ff0000", "notes": "**friend**"}}}),
            "empty entries are dropped"
        );
        assert_eq!(
            UserDataStore::load(path).get("11").unwrap().notes,
            "**friend**"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn previews_notes() {
        assert_eq!(notes_preview(None, false), None);
        assert_eq!(notes_preview(Some("  \n "), false), None);
        assert_eq!(notes_preview(Some("hi"), false), Some("hi"));
        assert_eq!(
            notes_preview(Some("hi"), true),
            Some("Notes hidden in streamer mode.")
        );
    }
}
