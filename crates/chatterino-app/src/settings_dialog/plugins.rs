//! The Plugins page.
//!
//! Ported from `widgets/settingspages/PluginsPage.cpp`, with the plugin
//! discovery of `PluginController::loadPlugins` / `tryLoadFromDir` and the
//! `info.json` parsing of `controllers/plugins/PluginMeta.cpp` and
//! `PluginPermission.cpp`.
//!
//! The Lua runtime isn't ported, so no plugin runs: the page lists the
//! plugins found in the Plugins directory with their metadata and keeps
//! `/plugins/enabledPlugins` like the C++, but registers no commands.

use std::path::{Path, PathBuf};

use chatterino_settings::{Settings, keys};
use eframe::egui;
use serde_json::Value;

const MANUAL_URL: &str =
    "https://github.com/Chatterino/chatterino2/blob/master/docs/wip-plugins.md";

/// `qmagicenum::enumName(QJsonValue::Type)`.
fn json_type(value: Option<&Value>) -> &'static str {
    match value {
        None => "Undefined",
        Some(Value::Null) => "Null",
        Some(Value::Bool(_)) => "Bool",
        Some(Value::Number(_)) => "Double",
        Some(Value::String(_)) => "String",
        Some(Value::Array(_)) => "Array",
        Some(Value::Object(_)) => "Object",
    }
}

/// `PluginPermission::Type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    FilesystemRead,
    FilesystemWrite,
    Network,
}

impl Permission {
    /// `PluginPermission::toHtml`.
    pub fn describe(self) -> &'static str {
        match self {
            Permission::FilesystemRead => "Read files in its data directory",
            Permission::FilesystemWrite => "Write to or create files in its data directory",
            Permission::Network => "Make requests over the internet to third party websites",
        }
    }

    /// `PluginPermission(QJsonObject)`: the type, case-insensitive.
    fn parse(obj: &serde_json::Map<String, Value>) -> Result<Self, Vec<String>> {
        let mut errors = Vec::new();
        let ty = obj.get("type");
        if !ty.is_some_and(Value::is_string) {
            errors.push(format!(
                "permission type is defined but is not a string (its type is {})",
                json_type(ty)
            ));
        }
        let name = ty.and_then(Value::as_str).unwrap_or_default();
        let parsed = match name.to_ascii_lowercase().as_str() {
            "filesystemread" => Some(Permission::FilesystemRead),
            "filesystemwrite" => Some(Permission::FilesystemWrite),
            "network" => Some(Permission::Network),
            _ => None,
        };
        match parsed {
            Some(p) if errors.is_empty() => Ok(p),
            Some(_) => Err(errors),
            None => {
                errors.push(format!("permission type is an unknown ({name})"));
                Err(errors)
            }
        }
    }
}

/// `PluginMeta`: a plugin's `info.json`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginMeta {
    pub name: String,
    pub description: String,
    pub authors: Vec<String>,
    pub homepage: String,
    pub license: String,
    /// The semver version as written; `0.0.0` when it doesn't parse.
    pub version: String,
    pub permissions: Vec<Permission>,
    pub tags: Vec<String>,
    pub errors: Vec<String>,
}

impl PluginMeta {
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    /// `PluginMeta(const QJsonObject &)`.
    pub fn parse(obj: &serde_json::Map<String, Value>) -> Self {
        let mut meta = PluginMeta::default();
        let string = |meta: &mut PluginMeta, key: &str, required: bool| -> String {
            let value = obj.get(key);
            match value {
                Some(Value::String(s)) => s.clone(),
                None if !required => String::new(),
                _ => {
                    let defined = if required { "" } else { "defined but is " };
                    meta.errors.push(format!(
                        "{key} is {defined}not a string (its type is {})",
                        json_type(value)
                    ));
                    String::new()
                }
            }
        };
        meta.homepage = string(&mut meta, "homepage", false);
        meta.name = string(&mut meta, "name", true);
        meta.description = string(&mut meta, "description", true);

        match obj.get("authors") {
            Some(Value::Array(authors)) => {
                for (i, author) in authors.iter().enumerate() {
                    match author.as_str() {
                        Some(a) => meta.authors.push(a.to_owned()),
                        None => {
                            meta.errors.push(format!(
                                "authors element #{i} is not a string (it is a {})",
                                json_type(Some(author))
                            ));
                            break;
                        }
                    }
                }
            }
            other => meta.errors.push(format!(
                "authors is not an array (its type is {})",
                json_type(other)
            )),
        }

        meta.license = string(&mut meta, "license", true);

        match obj.get("version") {
            Some(Value::String(v)) => {
                if is_semver(v) {
                    meta.version = v.clone();
                } else {
                    meta.errors
                        .push("unable to parse version (use semver)".to_owned());
                    meta.version = "0.0.0".to_owned();
                }
            }
            other => {
                meta.errors.push(format!(
                    "version is not a string (its type is {})",
                    json_type(other)
                ));
                meta.version = "0.0.0".to_owned();
            }
        }

        if let Some(perms) = obj.get("permissions") {
            let Some(perms) = perms.as_array() else {
                meta.errors.push(format!(
                    "permissions is not an array (its type is {})",
                    json_type(Some(perms))
                ));
                return meta;
            };
            for (i, perm) in perms.iter().enumerate() {
                let Some(perm) = perm.as_object() else {
                    meta.errors.push(format!(
                        "permissions element #{i} is not an object (its type is {})",
                        json_type(Some(perm))
                    ));
                    return meta;
                };
                match Permission::parse(perm) {
                    Ok(p) => meta.permissions.push(p),
                    Err(errors) => {
                        for err in errors {
                            meta.errors.push(format!("permissions element #{i}: {err}"));
                        }
                    }
                }
            }
        }

        if let Some(tags) = obj.get("tags") {
            let Some(tags) = tags.as_array() else {
                meta.errors.push(format!(
                    "tags is not an array (its type is {})",
                    json_type(Some(tags))
                ));
                return meta;
            };
            for (i, tag) in tags.iter().enumerate() {
                match tag.as_str() {
                    Some(t) => meta.tags.push(t.to_owned()),
                    None => {
                        meta.errors.push(format!(
                            "tags element #{i} is not a string (its type is {})",
                            json_type(Some(tag))
                        ));
                        return meta;
                    }
                }
            }
        }
        meta
    }
}

/// `semver::from_string_noexcept`: `MAJOR.MINOR.PATCH`, optionally with a
/// `-prerelease`.
fn is_semver(text: &str) -> bool {
    let (core, pre) = match text.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (text, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    let numeric = |p: &&str| {
        !p.is_empty()
            && p.bytes().all(|b| b.is_ascii_digit())
            && (p.len() == 1 || !p.starts_with('0'))
    };
    parts.len() == 3
        && parts.iter().all(numeric)
        && pre.is_none_or(|pre| {
            !pre.is_empty()
                && pre.split('.').all(|id| {
                    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
        })
}

/// A plugin directory with its metadata.
#[derive(Clone, Debug)]
pub struct FoundPlugin {
    /// The directory name, the plugin's id.
    pub id: String,
    pub meta: PluginMeta,
}

/// `tryLoadFromDir`: a plugin needs `init.lua` and an `info.json` object.
fn load_dir(dir: &Path) -> Option<FoundPlugin> {
    if !dir.join("init.lua").exists() {
        tracing::warn!("Missing init.lua in plugin directory: {}", dir.display());
        return None;
    }
    let info = std::fs::read(dir.join("info.json"))
        .inspect_err(|err| tracing::warn!("Could not open info.json in {}: {err}", dir.display()))
        .ok()?;
    let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(&info) else {
        tracing::warn!("info.json root is not an object {}", dir.display());
        return None;
    };
    Some(FoundPlugin {
        id: dir.file_name()?.to_string_lossy().into_owned(),
        meta: PluginMeta::parse(&obj),
    })
}

/// `loadPlugins`: every plugin directory, sorted by id like the C++
/// `std::map`.
pub fn find_plugins(dir: &Path) -> Vec<FoundPlugin> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut plugins: Vec<FoundPlugin> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| load_dir(&e.path()))
        .collect();
    plugins.sort_by(|a, b| a.id.cmp(&b.id));
    plugins
}

/// `SettingsPage::filterElements`: only the "Enable plugins" checkbox is
/// an `SCheckBox`.
pub fn filter(query: &str) -> bool {
    query.is_empty()
        || "Enable plugins"
            .to_lowercase()
            .contains(&query.to_lowercase())
}

fn plugins_dir() -> Option<PathBuf> {
    chatterino_core::paths::Paths::new(None)
        .ok()
        .map(|p| p.plugins)
}

#[derive(Default)]
pub struct PluginsPage {
    /// `PluginController::plugins_`; empty while plugins are disabled.
    plugins: Option<Vec<FoundPlugin>>,
}

impl PluginsPage {
    /// `rebuildContent` after `loadPlugins`.
    fn reload(&mut self, settings: &Settings) {
        self.plugins = Some(if settings.get(&keys::PLUGINS_ENABLED) {
            plugins_dir().map(|d| find_plugins(&d)).unwrap_or_default()
        } else {
            Vec::new()
        });
    }

    pub fn show(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        if self.plugins.is_none() {
            self.reload(settings);
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.group(|ui| {
                    ui.set_width(ui.available_width());
                    ui.strong("General plugin settings");
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label(
                            "Plugins can expand functionality of Chatterino. They can be made in \
                             Lua. This functionality is still in public alpha stage. Use ONLY the \
                             plugins you trust. The permission system is best effort, always \
                             assume plugins can bypass permissions and can execute arbitrary \
                             code. To see how to create plugins ",
                        );
                        ui.hyperlink_to("look at the manual", MANUAL_URL);
                        ui.label(".");
                    });
                    let grey = egui::Color32::from_gray(0xbb);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label(
                            egui::RichText::new("You can load plugins by putting them into ")
                                .color(grey),
                        );
                        let url = plugins_dir()
                            .map(|d| format!("file:///{}", d.display()))
                            .unwrap_or_default();
                        ui.hyperlink_to("the Plugins directory", url);
                        ui.label(egui::RichText::new(". Each one is a new directory.").color(grey));
                    });
                    let mut enabled = settings.get(&keys::PLUGINS_ENABLED);
                    if ui.checkbox(&mut enabled, "Enable plugins").changed() {
                        settings.set(&keys::PLUGINS_ENABLED, enabled);
                        self.reload(settings);
                    }
                });

                let plugins = self.plugins.clone().unwrap_or_default();
                let mut toggled = None;
                let mut reload = false;
                for plugin in &plugins {
                    ui.add_space(6.0);
                    self.plugin_box(ui, settings, plugin, &mut toggled, &mut reload);
                }
                if reload {
                    self.reload(settings);
                }
                if let Some(id) = toggled {
                    let mut list = settings.get(&keys::ENABLED_PLUGINS);
                    if list.contains(&id) {
                        list.retain(|p| *p != id);
                    } else {
                        list.push(id);
                    }
                    settings.set(&keys::ENABLED_PLUGINS, list);
                    self.reload(settings);
                }
            });
    }

    fn plugin_box(
        &self,
        ui: &mut egui::Ui,
        settings: &Settings,
        plugin: &FoundPlugin,
        toggled: &mut Option<String>,
        reload: &mut bool,
    ) {
        let meta = &plugin.meta;
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.strong(format!(
                "{} ({}, from {})",
                meta.name, meta.version, plugin.id
            ));
            if !meta.is_valid() {
                let red = egui::Color32::from_rgb(0xff, 0, 0);
                ui.label(
                    egui::RichText::new(
                        "There were errors while loading metadata for this plugin:",
                    )
                    .color(red),
                );
                for err in &meta.errors {
                    ui.label(egui::RichText::new(format!("  • {err}")).color(red));
                }
            }
            ui.label(egui::RichText::new(&meta.description).color(egui::Color32::from_gray(0xbb)));
            egui::Grid::new(("plugin-info", &plugin.id))
                .num_columns(2)
                .show(ui, |ui| {
                    ui.label("Authors");
                    ui.label(meta.authors.join(", "));
                    ui.end_row();
                    if !meta.homepage.is_empty() {
                        ui.label("Homepage");
                        ui.hyperlink(&meta.homepage);
                        ui.end_row();
                    }
                    ui.label("License");
                    ui.label(&meta.license);
                    ui.end_row();
                    if meta.is_valid() {
                        // A loaded plugin lists its commands; without the
                        // Lua runtime there are none.
                        ui.label("Commands");
                        ui.label("");
                        ui.end_row();
                    }
                });
            if !meta.permissions.is_empty() {
                ui.label("Required permissions:");
                for perm in &meta.permissions {
                    ui.label(format!("  • {}", perm.describe()));
                }
            }
            let enabled = settings.get(&keys::ENABLED_PLUGINS).contains(&plugin.id);
            let text = if enabled { "Disable" } else { "Enable" };
            if ui
                .add_enabled(meta.is_valid(), egui::Button::new(text))
                .clicked()
            {
                *toggled = Some(plugin.id.clone());
            }
            // `PluginController::reload` reads `info.json` again.
            if ui.button("Reload").clicked() {
                *reload = true;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn parse(v: Value) -> PluginMeta {
        PluginMeta::parse(v.as_object().unwrap())
    }

    #[test]
    fn valid_meta() {
        let meta = parse(json!({
            "name": "Test", "description": "does things", "authors": ["a", "b"],
            "homepage": "https://example.com", "license": "MIT", "version": "1.2.3-beta.1",
            "permissions": [{"type": "Network"}, {"type": "filesystemread"}],
            "tags": ["x"]
        }));
        assert!(meta.is_valid(), "{:?}", meta.errors);
        assert_eq!(
            meta.permissions,
            [Permission::Network, Permission::FilesystemRead]
        );
        assert_eq!(meta.version, "1.2.3-beta.1");
    }

    #[test]
    fn errors_match_cpp() {
        let meta = parse(json!({"homepage": 1, "authors": ["a", 2], "version": "1.2"}));
        assert_eq!(
            meta.errors,
            [
                "homepage is defined but is not a string (its type is Double)",
                "name is not a string (its type is Undefined)",
                "description is not a string (its type is Undefined)",
                "authors element #1 is not a string (it is a Double)",
                "license is not a string (its type is Undefined)",
                "unable to parse version (use semver)",
            ]
        );
        assert_eq!(meta.version, "0.0.0");
        let meta = parse(json!({
            "name": "n", "description": "d", "authors": [], "license": "l", "version": "0.1.0",
            "permissions": [{"type": "Root"}]
        }));
        assert_eq!(
            meta.errors,
            ["permissions element #0: permission type is an unknown (Root)"]
        );
    }

    #[test]
    fn finds_plugin_dirs() {
        let dir = std::env::temp_dir().join(format!("chatterino-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (name, init, info) in [
            ("b", true, Some(r#"{"name": "B"}"#)),
            ("a", true, Some("[]")),
            ("c", false, Some("{}")),
            ("d", true, None),
        ] {
            let p = dir.join(name);
            std::fs::create_dir_all(&p).unwrap();
            if init {
                std::fs::write(p.join("init.lua"), "").unwrap();
            }
            if let Some(info) = info {
                std::fs::write(p.join("info.json"), info).unwrap();
            }
        }
        let found = find_plugins(&dir);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "b");
        assert_eq!(found[0].meta.name, "B");
        assert!(!found[0].meta.is_valid());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn semver_and_filter() {
        assert!(is_semver("0.0.1"));
        assert!(!is_semver("01.0.0"));
        assert!(!is_semver("1.0"));
        assert!(filter(""));
        assert!(filter("enable p"));
        assert!(!filter("lua"));
    }
}
