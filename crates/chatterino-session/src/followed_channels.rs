//! The followed channels window's data, for both renderers: the channels
//! the logged in user follows and their live streams, loaded from Helix
//! and refreshed while the window is open, plus the search, filter and
//! sort the window applies.
//!
//! Ported from `widgets/FollowedChannelsWindow.cpp`; what the rows say is
//! in `chatterino_core::followed_channels`. Streams refresh every minute,
//! the follow list every five (`refreshTimer`, `followedChannelsRefreshTimer`).

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use chatterino_core::followed_channels::{self as model, Column, Entry, StatusInput};
use chatterino_helix::{FollowedChannel, Helix, Stream};
use tokio::runtime::Handle;

use crate::Repaint;

const STREAMS_REFRESH: Duration = Duration::from_secs(60);
const CHANNELS_REFRESH: Duration = Duration::from_secs(5 * 60);

/// A finished request, tagged with the request generation of its kind; a
/// newer request (a refresh, an account switch) makes older answers stale.
enum Loaded {
    Streams(u64, Result<Vec<Stream>, String>),
    Channels(u64, Result<Vec<FollowedChannel>, String>),
}

/// What loading needs.
pub struct Env<'a> {
    pub runtime: &'a Handle,
    pub helix: &'a Helix,
    /// The logged in user, `None` when anonymous.
    pub user_id: Option<&'a str>,
    /// Woken when an answer arrives.
    pub repaint: &'a Repaint,
}

pub struct FollowedChannels {
    pub query: String,
    pub show_offline: bool,
    pub sort: Column,
    pub descending: bool,
    /// The selected row's channel id.
    pub selected: Option<String>,
    /// The user the data below belongs to.
    user_id: Option<String>,
    streams: Vec<Stream>,
    followed: Vec<FollowedChannel>,
    streams_error: Option<String>,
    channels_error: Option<String>,
    loading_streams: bool,
    loading_channels: bool,
    /// The generation of the latest streams / channels request.
    streams_generation: u64,
    channels_generation: u64,
    streams_at: Option<Instant>,
    channels_at: Option<Instant>,
    tx: Sender<Loaded>,
    rx: Receiver<Loaded>,
}

impl Default for FollowedChannels {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            query: String::new(),
            show_offline: true,
            // `sortByColumn(Viewers, Qt::DescendingOrder)`.
            sort: Column::Viewers,
            descending: true,
            selected: None,
            user_id: None,
            streams: Vec::new(),
            followed: Vec::new(),
            streams_error: None,
            channels_error: None,
            loading_streams: false,
            loading_channels: false,
            streams_generation: 0,
            channels_generation: 0,
            streams_at: None,
            channels_at: None,
            tx,
            rx,
        }
    }
}

impl FollowedChannels {
    /// `FollowedChannelsWindow::load` (also "Refresh"): forgets everything
    /// and fetches both lists again.
    pub fn load(&mut self, env: &Env) {
        self.streams.clear();
        self.followed.clear();
        self.streams_error = None;
        self.channels_error = None;
        self.loading_streams = false;
        self.loading_channels = false;
        // Answers to requests made before this load are stale.
        self.streams_generation += 1;
        self.channels_generation += 1;
        self.streams_at = None;
        self.channels_at = None;
        self.user_id = env.user_id.map(str::to_owned);
        if let Some(user) = env.user_id {
            self.load_streams(env, user);
            self.load_channels(env, user);
        }
    }

    fn load_streams(&mut self, env: &Env, user: &str) {
        self.loading_streams = true;
        self.streams_at = Some(Instant::now());
        self.streams_generation += 1;
        let generation = self.streams_generation;
        let (helix, tx, repaint, user) = (
            env.helix.clone(),
            self.tx.clone(),
            env.repaint.clone(),
            user.to_owned(),
        );
        env.runtime.spawn(async move {
            let result = helix
                .get_followed_streams(&user)
                .await
                .map_err(|e| e.message);
            let _ = tx.send(Loaded::Streams(generation, result));
            repaint.request_repaint();
        });
    }

    fn load_channels(&mut self, env: &Env, user: &str) {
        self.loading_channels = true;
        self.channels_at = Some(Instant::now());
        self.channels_generation += 1;
        let generation = self.channels_generation;
        let (helix, tx, repaint, user) = (
            env.helix.clone(),
            self.tx.clone(),
            env.repaint.clone(),
            user.to_owned(),
        );
        env.runtime.spawn(async move {
            let result = helix
                .get_followed_channels(&user)
                .await
                .map_err(|e| e.message);
            let _ = tx.send(Loaded::Channels(generation, result));
            repaint.request_repaint();
        });
    }

    fn receive(&mut self) {
        while let Ok(loaded) = self.rx.try_recv() {
            // Answers to anything but the latest request of their kind
            // (an older account, a refresh since) are dropped.
            match loaded {
                Loaded::Streams(generation, result) if generation == self.streams_generation => {
                    self.loading_streams = false;
                    match result {
                        Ok(streams) => {
                            self.streams = streams;
                            self.streams_error = None;
                        }
                        Err(err) => self.streams_error = Some(err),
                    }
                }
                Loaded::Channels(generation, result) if generation == self.channels_generation => {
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

    /// Call while the window is open: takes in answers, loads everything
    /// for a new account and refreshes what is due. Returns whether
    /// anything arrived or started.
    pub fn update(&mut self, env: &Env) -> bool {
        let before = (
            self.loading_streams,
            self.loading_channels,
            self.streams_generation,
            self.channels_generation,
        );
        if self.user_id.as_deref() != env.user_id
            || (self.streams_at.is_none() && env.user_id.is_some())
        {
            self.load(env);
        }
        self.receive();
        if let Some(user) = env.user_id {
            let now = Instant::now();
            if !self.loading_streams && self.streams_at.is_none_or(|t| now - t >= STREAMS_REFRESH) {
                self.load_streams(env, user);
            }
            if !self.loading_channels
                && self.channels_at.is_none_or(|t| now - t >= CHANNELS_REFRESH)
            {
                self.load_channels(env, user);
            }
            env.repaint.request_repaint_after(STREAMS_REFRESH);
        }
        before
            != (
                self.loading_streams,
                self.loading_channels,
                self.streams_generation,
                self.channels_generation,
            )
    }

    /// The rows shown: the query and "Show offline channels" applied, in
    /// the chosen order. `now` is a Unix time, for the uptime order.
    pub fn entries(&self, now: i64) -> Vec<Entry> {
        let mut entries = model::build_entries(&self.streams, &self.followed);
        entries.retain(|e| model::matches(e, &self.query, self.show_offline));
        model::sort(&mut entries, self.sort, self.descending, now);
        entries
    }

    /// The line above the table (loading, errors, "no channels").
    pub fn status(&self, logged_in: bool, visible_rows: usize) -> String {
        model::status(&StatusInput {
            logged_in,
            streams_error: self.streams_error.as_deref(),
            channels_error: self.channels_error.as_deref(),
            loading_streams: self.loading_streams,
            loading_channels: self.loading_channels,
            show_offline: self.show_offline,
            query: &self.query,
            visible_rows,
        })
    }

    /// A click on a column's header: sorts by it, or turns its order.
    pub fn sort_by(&mut self, column: Column) {
        if self.sort == column {
            self.descending = !self.descending;
        } else {
            self.sort = column;
            self.descending = false;
        }
    }

    /// The header's text, with an arrow on the sorted column.
    pub fn header(&self, column: Column) -> String {
        let arrow = if self.sort != column {
            ""
        } else if self.descending {
            " v"
        } else {
            " ^"
        };
        format!("{}{arrow}", column.header())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_click_sorts_then_turns() {
        let mut f = FollowedChannels::default();
        assert_eq!(f.header(Column::Viewers), "Viewers v");
        f.sort_by(Column::Viewers);
        assert!(!f.descending);
        assert_eq!(f.header(Column::Viewers), "Viewers ^");
        f.sort_by(Column::Channel);
        assert_eq!(f.sort, Column::Channel);
        assert!(!f.descending);
        assert_eq!(f.header(Column::Viewers), "Viewers");
    }
}
