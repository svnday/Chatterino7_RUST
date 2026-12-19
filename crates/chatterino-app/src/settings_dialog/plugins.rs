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

pub use chatterino_session::settings_pages::plugins::*;
use chatterino_settings::{Settings, keys};
use eframe::egui;

#[derive(Default)]
pub struct PluginsPage {
    /// `PluginController::plugins_`; empty while plugins are disabled.
    plugins: Option<Vec<FoundPlugin>>,
}

impl PluginsPage {
    /// `rebuildContent` after `loadPlugins`.
    fn reload(&mut self, settings: &Settings) {
        self.plugins = Some(load(settings));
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
                        ui.label(INTRO);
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
                    toggle(settings, &id);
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
