//! The Moderation and Plugins pages.
//!
//! Ported from `widgets/settingspages/ModerationPage.cpp` and
//! `PluginsPage.cpp`, like the egui pages; their models are in
//! `chatterino_session::settings_pages::{moderation, plugins}`.

use std::rc::Rc;

use chatterino_session::settings_pages::moderation::{
    self, ACTIONS_NOTES, LOG_TIMESTAMP_FORMATS, TIMEOUTS_MAX, TIMEOUTS_NOTE, TWITCH_TIMESTAMPS_TIP,
    UNITS, clamp_duration, file_url, logs_dir,
};
use chatterino_session::settings_pages::plugins::{self, FoundPlugin, INTRO, MANUAL_URL};
use chatterino_session::settings_pages::tabs::Tab;
use chatterino_settings::{Setting, TimeoutButton, keys};
use gpui::{
    AnyElement, Context, Entity, Focusable, PathPromptOptions, SharedString, Subscription, Window,
    div, prelude::*, px, rgba,
};

use super::SettingsWindow;
use super::lists::SubTab;
use super::table::{List, Store, TableId, TableOptions};
use super::widgets::{color, *};
use crate::input::{Cancelled, ChatInput, InputColors, InputEvent, Submit};

const GREY: u32 = 0xbbbbbb;

/// The Moderation page's state that outlives a frame.
#[derive(Default)]
pub(super) struct ModerationState {
    /// The logs folder and its size line (`fetchLogDirectorySize`),
    /// computed when the folder changes.
    size: Option<(String, String)>,
    /// The timeout buttons' duration fields.
    durations: Vec<(Entity<ChatInput>, Vec<Subscription>)>,
    /// The plugins found (`PluginController::plugins_`).
    plugins: Option<Vec<FoundPlugin>>,
}

impl SettingsWindow {
    /// The Moderation page's tables.
    pub(super) fn moderation_rows(
        id: TableId,
        settings: &chatterino_settings::Settings,
    ) -> Option<Box<dyn super::table::RowList>> {
        Some(match id {
            TableId::LoggedChannels => Box::new(List {
                rows: moderation::load_logs(settings),
                new_row: moderation::new_channel_log,
                store: Store::Settings(moderation::store_logs),
            }),
            TableId::ModerationActions => Box::new(List {
                rows: moderation::load_actions(settings),
                new_row: moderation::new_action,
                store: Store::Settings(moderation::store_actions),
            }),
            _ => return None,
        })
    }

    /// `ModerationPage`: Logs, Moderation buttons, User Timeout Buttons.
    pub(super) fn moderation_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = self.sub_tab(Tab::Moderation);
        let tabs = self.sub_tabs(
            Tab::Moderation,
            current,
            &["Logs", "Moderation buttons", "User Timeout Buttons"],
            cx,
        );
        let content = match current {
            SubTab::First => self.logs_tab(cx),
            SubTab::Second => self.actions_tab(cx),
            SubTab::Third => self.timeouts_tab(window, cx),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(tabs)
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element()
    }

    fn setting_checkbox(
        &self,
        id: &'static str,
        label: &'static str,
        setting: &'static Setting<bool>,
        enabled: bool,
        tooltip: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let checked = self.settings(cx).is_some_and(|s| s.get(setting));
        let mut check = checkbox(id, label, checked, enabled);
        if enabled {
            check = check.on_click(cx.listener(move |this, _, _, cx| {
                this.update_settings(cx, |s| s.set(setting, !checked));
            }));
        }
        if let Some(text) = tooltip {
            check = check.tooltip(tip(text));
        }
        check
    }

    fn logs_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some((enabled, dir, custom, format)) = self.settings(cx).map(|s| {
            (
                s.get(&keys::ENABLE_LOGGING),
                logs_dir(s).unwrap_or_default(),
                !s.get(&keys::LOG_PATH).is_empty(),
                s.get(&keys::LOG_TIMESTAMP_FORMAT),
            )
        }) else {
            return div().into_any_element();
        };
        let key = dir.display().to_string();
        if self.moderation.size.as_ref().is_none_or(|(k, _)| *k != key) {
            self.moderation.size = Some((key, moderation::logs_size(&dir)));
        }
        let size = self
            .moderation
            .size
            .as_ref()
            .map(|(_, text)| text.clone())
            .unwrap_or_default();

        let formats: Vec<SharedString> =
            LOG_TIMESTAMP_FORMATS.iter().map(|f| (*f).into()).collect();
        let selected = LOG_TIMESTAMP_FORMATS.iter().position(|f| *f == format);
        let format_choice = self
            .choice(
                "log-timestamp-format",
                &format,
                formats,
                selected,
                true,
                Rc::new(|this, i, _, cx| {
                    this.update_settings(cx, |s| {
                        s.set(
                            &keys::LOG_TIMESTAMP_FORMAT,
                            LOG_TIMESTAMP_FORMATS[i].to_owned(),
                        );
                    });
                }),
                cx,
            )
            .id("log-format-tip")
            .tooltip(tip("a = am/pm, zzz = milliseconds"));

        let table = self.table(
            TableId::LoggedChannels,
            TableOptions::new(&moderation::LOGS_COLUMNS, &[]),
            Vec::new(),
            cx,
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(self.setting_checkbox(
                "enable-logging",
                "Enable logging",
                &keys::ENABLE_LOGGING,
                true,
                None,
                cx,
            ))
            .child(rich_text("logs-location", &moderation::logs_location(&dir), GREY).flex_none())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(16.0))
                    .child(
                        button("logs-select", "Select log directory ", true).on_click(cx.listener(
                            |_, _, _, cx| {
                                let paths = cx.prompt_for_paths(PathPromptOptions {
                                    files: false,
                                    directories: true,
                                    multiple: false,
                                    prompt: None,
                                });
                                cx.spawn(async move |this, cx| {
                                    if let Ok(Ok(Some(paths))) = paths.await
                                        && let Some(dir) = paths.into_iter().next()
                                    {
                                        let _ = this.update(cx, |this, cx| {
                                            this.moderation.size = None;
                                            this.update_settings(cx, |s| {
                                                s.set(&keys::LOG_PATH, dir.display().to_string());
                                            });
                                        });
                                    }
                                })
                                .detach();
                            },
                        )),
                    )
                    .child(button("logs-reset", "Reset", custom).when(custom, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| {
                            this.moderation.size = None;
                            this.update_settings(cx, |s| s.set(&keys::LOG_PATH, String::new()));
                        }))
                    })),
            )
            .child(div().flex_none().child(size))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .child("Log file timestamp format: ")
                    .child(format_choice),
            )
            .child(self.setting_checkbox(
                "twitch-timestamps",
                "Use Twitch's timestamps",
                &keys::TRY_USE_TWITCH_TIMESTAMPS,
                enabled,
                Some(TWITCH_TIMESTAMPS_TIP),
                cx,
            ))
            .child(self.setting_checkbox(
                "only-listed",
                "Only log channels listed below",
                &keys::ONLY_LOG_LISTED_CHANNELS,
                enabled,
                None,
                cx,
            ))
            .child(self.setting_checkbox(
                "stream-logs",
                "Store live stream logs as separate files",
                &keys::SEPARATELY_STORE_STREAM_LOGS,
                enabled,
                None,
                cx,
            ))
            .child(div().flex_1().min_h(px(120.0)).child(table))
            .into_any_element()
    }

    fn actions_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut options = TableOptions::new(&moderation::ACTIONS_COLUMNS, &[]);
        // Clicking the icon cell picks an image; cancelling clears it.
        options.on_cell_click = Some(|this, row, column, _, cx| {
            if column != 1 {
                return;
            }
            // The row may move while the dialog is open: find it again.
            let Some(clicked) = this
                .settings(cx)
                .and_then(|s| moderation::load_actions(s).into_iter().nth(row))
            else {
                return;
            };
            let paths = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Open Image".into()),
            });
            cx.spawn(async move |this, cx| {
                // A failed dialog changes nothing; cancelling clears it.
                let Ok(Ok(picked)) = paths.await else { return };
                let icon = picked
                    .and_then(|p| p.into_iter().next())
                    .map(|p| file_url(&p))
                    .unwrap_or_default();
                let _ = this.update(cx, |this, cx| {
                    this.update_settings(cx, |s| {
                        let mut rows = moderation::load_actions(s);
                        let at = if rows.get(row) == Some(&clicked) {
                            Some(row)
                        } else {
                            rows.iter().position(|a| *a == clicked)
                        };
                        if let Some(action) = at.and_then(|i| rows.get_mut(i)) {
                            action.icon = icon;
                            moderation::store_actions(s, &rows);
                        }
                    });
                });
            })
            .detach();
        });
        let table = self.table(TableId::ModerationActions, options, Vec::new(), cx);
        let mut notes = div().flex().flex_col().flex_none();
        for (i, note) in ACTIONS_NOTES.iter().enumerate() {
            notes = notes
                .child(rich_text(("actions-note", i), note, GREY).when(i != 1, |n| n.mb(px(6.0))));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(notes)
            .child(div().flex_1().min_h_0().child(table))
            .into_any_element()
    }

    /// The duration field of timeout button `i`.
    fn duration_field(
        &mut self,
        i: usize,
        amount: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ChatInput> {
        while self.moderation.durations.len() <= i {
            let n = self.moderation.durations.len();
            let colors = InputColors {
                text: color(TEXT),
                selection: rgba(0x4fc3f766),
                cursor: color(TEXT),
            };
            let input = cx.new(|cx| ChatInput::new(colors, cx));
            let events = vec![
                cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
                    if *event != InputEvent::Edited {
                        return;
                    }
                    // `QIntValidator(1, 99)`: digits only, up to two.
                    let text = input.read(cx).text().to_owned();
                    let digits: String =
                        text.chars().filter(char::is_ascii_digit).take(2).collect();
                    if digits != text {
                        input.update(cx, |input, cx| {
                            input.set_text_and_cursor(&digits, usize::MAX, cx)
                        });
                    }
                    this.set_timeout(n, Some(digits), None, cx);
                }),
                cx.subscribe(&input, |_, input, Submit(text), cx| {
                    input.update(cx, |input, cx| {
                        input.set_text_and_cursor(text, usize::MAX, cx)
                    });
                }),
                // The field takes Escape: close the open list or the dialog.
                cx.subscribe_in(&input, window, |this, _, _: &Cancelled, window, cx| {
                    this.escape(window, cx);
                }),
                // Show the stored value again once the field is left.
                cx.on_blur(&input.focus_handle(cx), window, |_, _, cx| cx.notify()),
            ];
            self.moderation.durations.push((input, events));
        }
        let input = self.moderation.durations[i].0.clone();
        let focused = input.focus_handle(cx).is_focused(window);
        let text = amount.to_string();
        if !focused && input.read(cx).text() != text {
            input.update(cx, |input, cx| {
                input.set_text_and_cursor(&text, usize::MAX, cx)
            });
        }
        input
    }

    /// A timeout button's duration or unit changed.
    fn set_timeout(
        &mut self,
        i: usize,
        text: Option<String>,
        unit: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(mut buttons) = self.settings(cx).map(|s| s.get(&keys::TIMEOUT_BUTTONS)) else {
            return;
        };
        let Some(button) = buttons.get_mut(i) else {
            return;
        };
        let text = match text {
            Some(text) => text,
            None => self.moderation.durations.get(i).map_or_else(
                || button.amount.to_string(),
                |(input, _)| input.read(cx).text().to_owned(),
            ),
        };
        let unit = unit.unwrap_or_else(|| button.unit.clone());
        let duration: i32 = text.parse().unwrap_or(0);
        if let Some(clamped) = clamp_duration(&unit, duration) {
            // "safety mechanism for setting days and weeks"
            button.unit = unit;
            button.amount = clamped;
            if let Some((input, _)) = self.moderation.durations.get(i) {
                input.update(cx, |input, cx| {
                    input.set_text_and_cursor(&clamped.to_string(), usize::MAX, cx)
                });
            }
        } else {
            *button = TimeoutButton {
                unit,
                amount: duration,
            };
        }
        self.update_settings(cx, |s| s.set(&keys::TIMEOUT_BUTTONS, buttons));
    }

    fn timeouts_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let buttons = self
            .settings(cx)
            .map(|s| s.get(&keys::TIMEOUT_BUTTONS))
            .unwrap_or_default();
        let mut list = div().flex().flex_col().gap(px(4.0)).pl(px(40.0));
        for (i, b) in buttons.iter().enumerate() {
            let input = self.duration_field(i, b.amount, window, cx);
            let units: Vec<SharedString> = UNITS.iter().map(|u| (*u).into()).collect();
            let unit = self.choice(
                SharedString::from(format!("timeout-unit-{i}")),
                &b.unit,
                units,
                UNITS.iter().position(|u| *u == b.unit),
                true,
                Rc::new(move |this, u, _, cx| {
                    this.set_timeout(i, None, Some(UNITS[u].to_owned()), cx);
                }),
                cx,
            );
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(format!("Button {}: ", i + 1))
                    .child(
                        field_frame(("timeout-amount", i), true)
                            .w(px(36.0))
                            .child(input),
                    )
                    .child(unit),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(15.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .child(TIMEOUTS_NOTE)
                    .child(TIMEOUTS_MAX),
            )
            .child(list)
            .into_any_element()
    }

    /// `PluginsPage`.
    pub(super) fn plugins_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.moderation.plugins.is_none() {
            self.moderation.plugins = self.settings(cx).map(plugins::load);
        }
        let plugins = self.moderation.plugins.clone().unwrap_or_default();
        let enabled_plugins = self
            .settings(cx)
            .map(|s| s.get(&keys::ENABLED_PLUGINS))
            .unwrap_or_default();
        let dir_url = plugins::plugins_dir()
            .map(|d| format!("file:///{}", d.display()))
            .unwrap_or_default();
        let group = || {
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(8.0))
                .rounded(px(3.0))
                .border_1()
                .border_color(color(BORDER))
        };
        let general = group()
            .child(div().font_weight(gpui::FontWeight::BOLD).child("General plugin settings"))
            .child(rich_text(
                "plugins-intro",
                &format!("{INTRO}<a href=\"{MANUAL_URL}\">look at the manual</a>."),
                TEXT,
            ))
            .child(rich_text(
                "plugins-dir",
                &format!(
                    "You can load plugins by putting them into <a href=\"{dir_url}\">the Plugins directory</a>. Each one is a new directory."
                ),
                GREY,
            ))
            .child({
                let on = self.settings(cx).is_some_and(|s| s.get(&keys::PLUGINS_ENABLED));
                checkbox("plugins-enabled", "Enable plugins", on, true).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.update_settings(cx, |s| s.set(&keys::PLUGINS_ENABLED, !on));
                        this.moderation.plugins = None;
                    },
                ))
            });
        let mut page = div()
            .id("plugins-page")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(general);
        for (n, plugin) in plugins.into_iter().enumerate() {
            let meta = &plugin.meta;
            let valid = meta.is_valid();
            let mut b = group().child(div().font_weight(gpui::FontWeight::BOLD).child(format!(
                "{} ({}, from {})",
                meta.name, meta.version, plugin.id
            )));
            if !valid {
                b = b.child(
                    div()
                        .text_color(color(0xff0000))
                        .child("There were errors while loading metadata for this plugin:"),
                );
                for err in &meta.errors {
                    b = b.child(
                        div()
                            .text_color(color(0xff0000))
                            .child(format!("  • {err}")),
                    );
                }
            }
            b = b.child(
                div()
                    .text_color(color(GREY))
                    .child(meta.description.clone()),
            );
            let row = |label: &'static str, value: AnyElement| {
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(div().w(px(90.0)).flex_none().child(label))
                    .child(value)
            };
            b = b.child(row(
                "Authors",
                div().child(meta.authors.join(", ")).into_any_element(),
            ));
            if !meta.homepage.is_empty() {
                let url = meta.homepage.clone();
                b = b.child(row(
                    "Homepage",
                    div()
                        .id(("plugin-home", n))
                        .text_color(color(LINK))
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .child(url.clone())
                        .on_click(move |_, _, cx| cx.open_url(&url))
                        .into_any_element(),
                ));
            }
            b = b.child(row(
                "License",
                div().child(meta.license.clone()).into_any_element(),
            ));
            if valid {
                // A loaded plugin lists its commands; without the Lua
                // runtime there are none.
                b = b.child(row("Commands", div().into_any_element()));
            }
            if !meta.permissions.is_empty() {
                b = b.child("Required permissions:");
                for perm in &meta.permissions {
                    b = b.child(format!("  • {}", perm.describe()));
                }
            }
            let on = enabled_plugins.contains(&plugin.id);
            let id = plugin.id.clone();
            b = b.child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(
                        button(
                            ("plugin-toggle", n),
                            if on { "Disable" } else { "Enable" },
                            valid,
                        )
                        .when(valid, |b| {
                            b.on_click(cx.listener(move |this, _, _, cx| {
                                this.update_settings(cx, |s| plugins::toggle(s, &id));
                                this.moderation.plugins = None;
                            }))
                        }),
                    )
                    // `PluginController::reload` reads `info.json` again.
                    .child(
                        button(("plugin-reload", n), "Reload", true).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.moderation.plugins = None;
                                cx.notify();
                            },
                        )),
                    ),
            );
            page = page.child(b);
        }
        page.into_any_element()
    }
}
