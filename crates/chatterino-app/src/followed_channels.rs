//! The followed channels window: the channels the logged in user follows,
//! live ones with viewers, category, title and uptime, a search box, and
//! actions for each row.
//!
//! Ported from `widgets/FollowedChannelsWindow.cpp`; what the rows say is
//! in `chatterino_core::followed_channels`. Streams refresh every minute,
//! the follow list every five (`refreshTimer`, `followedChannelsRefreshTimer`).

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use chatterino_core::followed_channels::{self as model, Column, Entry, StatusInput};
use chatterino_helix::{FollowedChannel, Helix, Stream};
use eframe::egui;
use egui_extras::{Column as Width, TableBuilder};
use tokio::runtime::Handle;

const STREAMS_REFRESH: Duration = Duration::from_secs(60);
const CHANNELS_REFRESH: Duration = Duration::from_secs(5 * 60);

/// What the app does for the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FollowedAction {
    /// `openChannelInNewSplit`: a new split in the selected tab.
    OpenSplit(String),
    /// `openChannelInNewTab`.
    OpenTab(String),
}

/// A finished request, tagged with the user it was made for.
enum Loaded {
    Streams(String, Result<Vec<Stream>, String>),
    Channels(String, Result<Vec<FollowedChannel>, String>),
}

pub struct FollowedChannelsWindow {
    open: bool,
    focus_search: bool,
    query: String,
    show_offline: bool,
    sort: Column,
    descending: bool,
    /// The user the data below belongs to.
    user_id: Option<String>,
    streams: Vec<Stream>,
    followed: Vec<FollowedChannel>,
    streams_error: Option<String>,
    channels_error: Option<String>,
    loading_streams: bool,
    loading_channels: bool,
    streams_at: Option<Instant>,
    channels_at: Option<Instant>,
    selected: Option<String>,
    tx: Sender<Loaded>,
    rx: Receiver<Loaded>,
}

impl Default for FollowedChannelsWindow {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            open: false,
            focus_search: false,
            query: String::new(),
            show_offline: true,
            // `sortByColumn(Viewers, Qt::DescendingOrder)`.
            sort: Column::Viewers,
            descending: true,
            user_id: None,
            streams: Vec::new(),
            followed: Vec::new(),
            streams_error: None,
            channels_error: None,
            loading_streams: false,
            loading_channels: false,
            streams_at: None,
            channels_at: None,
            selected: None,
            tx,
            rx,
        }
    }
}

/// What the window needs from the app each frame.
pub struct Env<'a> {
    pub runtime: &'a Handle,
    pub helix: &'a Helix,
    /// The logged in user, `None` when anonymous.
    pub user_id: Option<&'a str>,
    /// `customURIScheme`; empty hides "Open in custom player".
    pub custom_scheme: &'a str,
    /// Streamer mode is on and `/streamerMode/hideViewerCountAndDuration`
    /// is set: the viewer and uptime cells stay empty.
    pub hide_viewer_count_and_duration: bool,
}

impl FollowedChannelsWindow {
    /// `Window::addShortcuts` `openFollowedChannels`: shows the window, or
    /// closes it if it is already open.
    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.focus_search = self.open;
    }

    /// `Window::showFollowedChannels`: opens the window (the split menu's
    /// "Followed channels").
    pub fn show_window(&mut self) {
        if !self.open {
            self.toggle();
        }
    }

    /// `FollowedChannelsWindow::load`: forgets everything and fetches both
    /// lists again.
    fn load(&mut self, env: &Env, ctx: &egui::Context) {
        self.streams.clear();
        self.followed.clear();
        self.streams_error = None;
        self.channels_error = None;
        self.loading_streams = false;
        self.loading_channels = false;
        self.streams_at = None;
        self.channels_at = None;
        self.user_id = env.user_id.map(str::to_owned);
        if let Some(user) = env.user_id {
            self.load_streams(env, ctx, user);
            self.load_channels(env, ctx, user);
        }
    }

    fn load_streams(&mut self, env: &Env, ctx: &egui::Context, user: &str) {
        self.loading_streams = true;
        self.streams_at = Some(Instant::now());
        let (helix, tx, ctx, user) = (
            env.helix.clone(),
            self.tx.clone(),
            ctx.clone(),
            user.to_owned(),
        );
        env.runtime.spawn(async move {
            let result = helix
                .get_followed_streams(&user)
                .await
                .map_err(|e| e.message);
            let _ = tx.send(Loaded::Streams(user, result));
            ctx.request_repaint();
        });
    }

    fn load_channels(&mut self, env: &Env, ctx: &egui::Context, user: &str) {
        self.loading_channels = true;
        self.channels_at = Some(Instant::now());
        let (helix, tx, ctx, user) = (
            env.helix.clone(),
            self.tx.clone(),
            ctx.clone(),
            user.to_owned(),
        );
        env.runtime.spawn(async move {
            let result = helix
                .get_followed_channels(&user)
                .await
                .map_err(|e| e.message);
            let _ = tx.send(Loaded::Channels(user, result));
            ctx.request_repaint();
        });
    }

    fn receive(&mut self) {
        while let Ok(loaded) = self.rx.try_recv() {
            // Answers for a user we are no longer showing are dropped.
            match loaded {
                Loaded::Streams(user, result) if self.user_id.as_deref() == Some(&user) => {
                    self.loading_streams = false;
                    match result {
                        Ok(streams) => {
                            self.streams = streams;
                            self.streams_error = None;
                        }
                        Err(err) => self.streams_error = Some(err),
                    }
                }
                Loaded::Channels(user, result) if self.user_id.as_deref() == Some(&user) => {
                    self.loading_channels = false;
                    match result {
                        Ok(channels) => {
                            self.followed = channels;
                            self.channels_error = None;
                        }
                        Err(err) => self.channels_error = Some(err),
                    }
                }
                _ => {}
            }
        }
    }

    /// Draws the window and returns what the user asked the app to open.
    pub fn show(&mut self, ctx: &egui::Context, env: &Env) -> Vec<FollowedAction> {
        let mut actions = Vec::new();
        if !self.open {
            return actions;
        }
        if self.user_id.as_deref() != env.user_id
            || (self.streams_at.is_none() && env.user_id.is_some())
        {
            self.load(env, ctx);
        }
        self.receive();
        if let Some(user) = env.user_id {
            let now = Instant::now();
            if !self.loading_streams && self.streams_at.is_none_or(|t| now - t >= STREAMS_REFRESH) {
                self.load_streams(env, ctx, user);
            }
            if !self.loading_channels
                && self.channels_at.is_none_or(|t| now - t >= CHANNELS_REFRESH)
            {
                self.load_channels(env, ctx, user);
            }
            ctx.request_repaint_after(STREAMS_REFRESH);
        }

        let now = chrono::Utc::now().timestamp();
        let mut entries = model::build_entries(&self.streams, &self.followed);
        entries.retain(|e| model::matches(e, &self.query, self.show_offline));
        model::sort(&mut entries, self.sort, self.descending, now);

        let mut open = true;
        egui::Window::new("Followed Channels")
            .id(egui::Id::unique("followed-channels-window"))
            .open(&mut open)
            .default_size([750.0, 450.0])
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let search = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .hint_text("Search channels")
                            .desired_width(300.0),
                    );
                    if std::mem::take(&mut self.focus_search) {
                        search.request_focus();
                    }
                    if search.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.open = false;
                    }
                    ui.checkbox(&mut self.show_offline, "Show offline channels");
                    if ui.button("Refresh").clicked() && env.user_id.is_some() {
                        self.load(env, ctx);
                    }
                });
                let text = model::status(&StatusInput {
                    logged_in: env.user_id.is_some(),
                    streams_error: self.streams_error.as_deref(),
                    channels_error: self.channels_error.as_deref(),
                    loading_streams: self.loading_streams,
                    loading_channels: self.loading_channels,
                    show_offline: self.show_offline,
                    query: &self.query,
                    visible_rows: entries.len(),
                });
                if !text.is_empty() {
                    ui.label(text);
                }
                self.table(ui, &entries, now, env, &mut actions);
            });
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
                        let arrow = if self.sort != column {
                            ""
                        } else if self.descending {
                            " v"
                        } else {
                            " ^"
                        };
                        if ui
                            .add(
                                egui::Button::new(format!("{}{arrow}", column.header()))
                                    .frame(false),
                            )
                            .clicked()
                        {
                            if self.sort == column {
                                self.descending = !self.descending;
                            } else {
                                self.sort = column;
                                self.descending = false;
                            }
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(20.0, entries.len(), |mut row| {
                    let entry = &entries[row.index()];
                    row.set_selected(self.selected.as_deref() == Some(&entry.id));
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
                        self.selected = Some(entry.id.clone());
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
        open_url(&format!(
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

/// STREAMLINK HOOK: `openStreamlinkForChannelOrUrl(channel)`. This only
/// logs until the streamlink launcher lands; call it from here then.
fn open_streamlink(channel: &str) {
    tracing::info!("streamlink requested for {channel}, not wired up yet");
}

fn open_url(url: &str) {
    if let Err(err) = webbrowser::open(url) {
        tracing::warn!("could not open {url}: {err}");
    }
}
