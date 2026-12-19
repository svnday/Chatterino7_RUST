//! The followed channels window: the channels the logged in user follows,
//! live ones with viewers, category, title and uptime, a search box, and
//! actions for each row.
//!
//! Ported from `widgets/FollowedChannelsWindow.cpp`; loading, filtering and
//! sorting are in `chatterino_session::followed_channels`.

use chatterino_core::followed_channels::{self as model, Column, Entry};
use chatterino_helix::Helix;
use chatterino_session::Repaint;
use chatterino_session::followed_channels::{self as data, FollowedChannels};
use eframe::egui;
use egui_extras::{Column as Width, TableBuilder};
use tokio::runtime::Handle;

/// What the app does for the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FollowedAction {
    /// `openChannelInNewSplit`: a new split in the selected tab.
    OpenSplit(String),
    /// `openChannelInNewTab`.
    OpenTab(String),
}

#[derive(Default)]
pub struct FollowedChannelsWindow {
    open: bool,
    focus_search: bool,
    data: FollowedChannels,
}

/// What the window needs from the app each frame.
pub struct Env<'a> {
    pub runtime: &'a Handle,
    pub helix: &'a Helix,
    pub repaint: &'a Repaint,
    /// The logged in user, `None` when anonymous.
    pub user_id: Option<&'a str>,
    /// `customURIScheme`; empty hides "Open in custom player".
    pub custom_scheme: &'a str,
    /// Streamer mode is on and `/streamerMode/hideViewerCountAndDuration`
    /// is set: the viewer and uptime cells stay empty.
    pub hide_viewer_count_and_duration: bool,
}

impl Env<'_> {
    fn data(&self) -> data::Env<'_> {
        data::Env {
            runtime: self.runtime,
            helix: self.helix,
            user_id: self.user_id,
            repaint: self.repaint,
        }
    }
}

impl FollowedChannelsWindow {
    /// `Window::showFollowedChannels`, behind both the `openFollowedChannels`
    /// hotkey and the split menu's "Followed channels": shows and raises the
    /// window (focusing its search box), never closes it.
    pub fn open(&mut self) {
        self.open = true;
        self.focus_search = true;
    }

    /// Draws the window and returns what the user asked the app to open.
    pub fn show(&mut self, ctx: &egui::Context, env: &Env) -> Vec<FollowedAction> {
        let mut actions = Vec::new();
        if !self.open {
            return actions;
        }
        self.data.update(&env.data());
        let now = chrono::Utc::now().timestamp();
        let entries = self.data.entries(now);

        let raise = self.focus_search;
        let mut open = true;
        let response = egui::Window::new("Followed Channels")
            .id(egui::Id::unique("followed-channels-window"))
            .open(&mut open)
            .default_size([750.0, 450.0])
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let search = ui.add(
                        egui::TextEdit::singleline(&mut self.data.query)
                            .hint_text("Search channels")
                            .desired_width(300.0),
                    );
                    if std::mem::take(&mut self.focus_search) {
                        search.request_focus();
                    }
                    if search.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.open = false;
                    }
                    ui.checkbox(&mut self.data.show_offline, "Show offline channels");
                    if ui.button("Refresh").clicked() && env.user_id.is_some() {
                        self.data.load(&env.data());
                    }
                });
                let text = self.data.status(env.user_id.is_some(), entries.len());
                if !text.is_empty() {
                    ui.label(text);
                }
                self.table(ui, &entries, now, env, &mut actions);
            });
        if let Some(response) = response.filter(|_| raise) {
            // `raise()`: the window comes to the front when opened again.
            ctx.move_to_top(response.response.layer_id);
        }
        self.open &= open;
        actions
    }

    fn table(
        &mut self,
        ui: &mut egui::Ui,
        entries: &[Entry],
        now: i64,
        env: &Env,
        actions: &mut Vec<FollowedAction>,
    ) {
        let weak = ui.visuals().weak_text_color();
        let mut table = TableBuilder::new(ui)
            .striped(true)
            .sense(egui::Sense::click())
            .resizable(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
        for column in Column::ALL {
            table = table.column(match column {
                Column::Channel => Width::initial(140.0).at_least(60.0),
                Column::Viewers => Width::initial(70.0).at_least(40.0),
                Column::Uptime => Width::initial(70.0).at_least(40.0),
                Column::Category => Width::initial(140.0).at_least(60.0),
                Column::Title => Width::remainder().at_least(80.0),
            });
        }
        table
            .header(20.0, |mut header| {
                for column in Column::ALL {
                    header.col(|ui| {
                        let text = self.data.header(column);
                        if ui.add(egui::Button::new(text).frame(false)).clicked() {
                            self.data.sort_by(column);
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(20.0, entries.len(), |mut row| {
                    let entry = &entries[row.index()];
                    row.set_selected(self.data.selected.as_deref() == Some(&entry.id));
                    for column in Column::ALL {
                        row.col(|ui| {
                            let hidden = env.hide_viewer_count_and_duration
                                && matches!(column, Column::Viewers | Column::Uptime);
                            let text = if hidden {
                                String::new()
                            } else {
                                model::cell(entry, column, now)
                            };
                            let text = egui::RichText::new(text);
                            let text = if entry.live.is_none() {
                                text.color(weak)
                            } else {
                                text
                            };
                            ui.add(egui::Label::new(text).truncate().selectable(false));
                        });
                    }
                    let response = row.response();
                    if response.clicked() || response.secondary_clicked() {
                        self.data.selected = Some(entry.id.clone());
                    }
                    // `QAbstractItemView::activated`.
                    if response.double_clicked() {
                        actions.push(FollowedAction::OpenTab(entry.login.clone()));
                    }
                    response.context_menu(|ui| context_menu(ui, &entry.login, env, actions));
                });
            });
    }
}

/// `FollowedChannelsWindow::showContextMenu`.
fn context_menu(ui: &mut egui::Ui, channel: &str, env: &Env, actions: &mut Vec<FollowedAction>) {
    let url = format!("https://twitch.tv/{channel}");
    if ui.button("Open link").clicked() {
        open_url(&url);
        ui.close();
    }
    if chatterino_session::incognito::supported() && ui.button("Open link incognito").clicked() {
        chatterino_session::incognito::open_private(&url);
        ui.close();
    }
    if ui.button("Copy link").clicked() {
        ui.ctx().copy_text(url);
        ui.close();
    }
    ui.separator();
    if ui.button("Open in new split").clicked() {
        actions.push(FollowedAction::OpenSplit(channel.to_owned()));
        ui.close();
    }
    if ui.button("Open in new tab").clicked() {
        actions.push(FollowedAction::OpenTab(channel.to_owned()));
        ui.close();
    }
    ui.separator();
    if ui.button("Open player in browser").clicked() {
        // `openStreamUrl`.
        chatterino_session::incognito::open_stream(&format!(
            "https://player.twitch.tv/?channel={channel}&parent=twitch.tv"
        ));
        ui.close();
    }
    if ui.button("Open in streamlink").clicked() {
        open_streamlink(channel);
        ui.close();
    }
    if !env.custom_scheme.is_empty() && ui.button("Open in custom player").clicked() {
        if let Some(url) = crate::toasts::reaction_url(
            chatterino_settings::enums::ToastReaction::OpenInCustomPlayer,
            channel,
            env.custom_scheme,
        ) {
            open_url(&url);
        }
        ui.close();
    }
}

/// `openStreamlinkForChannelOrUrl(channel)`.
fn open_streamlink(channel: &str) {
    crate::streamlink::request(channel);
}

fn open_url(url: &str) {
    if let Err(err) = webbrowser::open(url) {
        tracing::warn!("could not open {url}: {err}");
    }
}
