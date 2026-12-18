//! The data behind the followed channels window: which rows it lists, how
//! they are searched, sorted and worded.
//!
//! Ported from `FollowedChannelsWindow::updateList`, its
//! `FollowedChannelsFilterModel` and `updateStatus` in
//! `widgets/FollowedChannelsWindow.cpp`. The window is in the app.

use std::cmp::Ordering;
use std::collections::HashMap;

use chatterino_helix::{FollowedChannel, Stream};

/// A followed channel, live or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub login: String,
    pub name: String,
    /// `Some` while the channel is live.
    pub live: Option<Live>,
}

/// The stream of a live [`Entry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Live {
    pub viewers: u64,
    /// Unix seconds, `None` if `started_at` didn't parse.
    pub started_at: Option<i64>,
    pub category: String,
    pub title: String,
}

/// The table's columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Channel,
    Viewers,
    Uptime,
    Category,
    Title,
}

impl Column {
    pub const ALL: [Column; 5] = [
        Column::Channel,
        Column::Viewers,
        Column::Uptime,
        Column::Category,
        Column::Title,
    ];

    pub fn header(self) -> &'static str {
        match self {
            Column::Channel => "Channel",
            Column::Viewers => "Viewers",
            Column::Uptime => "Uptime",
            Column::Category => "Category",
            Column::Title => "Title",
        }
    }
}

/// The rows: every live stream, then the followed channels that are not
/// live. Streams win over `followed` for a channel in both.
pub fn build_entries(streams: &[Stream], followed: &[FollowedChannel]) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::with_capacity(streams.len() + followed.len());
    let mut seen: HashMap<&str, ()> = HashMap::new();
    for stream in streams {
        if seen.insert(&stream.user_id, ()).is_some() {
            continue;
        }
        entries.push(Entry {
            id: stream.user_id.clone(),
            login: stream.user_login.clone(),
            name: stream.user_name.clone(),
            live: Some(Live {
                viewers: stream.viewer_count,
                started_at: parse_time(&stream.started_at),
                category: stream.game_name.clone(),
                title: stream.title.clone(),
            }),
        });
    }
    for channel in followed {
        if seen.insert(&channel.broadcaster_id, ()).is_some() {
            continue;
        }
        entries.push(Entry {
            id: channel.broadcaster_id.clone(),
            login: channel.broadcaster_login.clone(),
            name: channel.broadcaster_name.clone(),
            live: None,
        });
    }
    entries
}

fn parse_time(iso: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|t| t.timestamp())
}

/// `uptimeSeconds`: -1 when the channel is offline or the time is unknown.
pub fn uptime_seconds(entry: &Entry, now: i64) -> i64 {
    entry
        .live
        .as_ref()
        .and_then(|l| l.started_at)
        .map_or(-1, |started| now - started)
}

/// `formatUptime`: `"3h 7m"`, empty if unknown.
pub fn format_uptime(seconds: i64) -> String {
    if seconds < 0 {
        return String::new();
    }
    format!("{}h {}m", seconds / 3600, seconds % 3600 / 60)
}

/// `localizeNumbers`: thousands separated by commas.
pub fn format_viewers(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The text of a cell.
pub fn cell(entry: &Entry, column: Column, now: i64) -> String {
    match (column, &entry.live) {
        (Column::Channel, _) => entry.name.clone(),
        (_, None) => String::new(),
        (Column::Viewers, Some(l)) => format_viewers(l.viewers),
        (Column::Uptime, Some(_)) => format_uptime(uptime_seconds(entry, now)),
        (Column::Category, Some(l)) => l.category.clone(),
        (Column::Title, Some(l)) => l.title.clone(),
    }
}

/// `FollowedChannelsFilterModel::filterAcceptsRow`: offline rows can be
/// hidden, and the query is a case-insensitive substring of the login,
/// name, category or title.
pub fn matches(entry: &Entry, query: &str, show_offline: bool) -> bool {
    if !show_offline && entry.live.is_none() {
        return false;
    }
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let has = |text: &str| text.to_lowercase().contains(&query);
    has(&entry.login)
        || has(&entry.name)
        || entry
            .live
            .as_ref()
            .is_some_and(|l| has(&l.category) || has(&l.title))
}

/// `FollowedChannelsFilterModel::lessThan` for one column; offline rows
/// have empty text and -1 for the numbers, so they sort first ascending.
fn compare(a: &Entry, b: &Entry, column: Column, now: i64) -> Ordering {
    let text = |e: &Entry, f: fn(&Live) -> &str| {
        e.live
            .as_ref()
            .map(|l| f(l).to_lowercase())
            .unwrap_or_default()
    };
    match column {
        Column::Channel => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        Column::Viewers => {
            let v = |e: &Entry| e.live.as_ref().map_or(-1, |l| l.viewers as i128);
            v(a).cmp(&v(b))
        }
        Column::Uptime => uptime_seconds(a, now).cmp(&uptime_seconds(b, now)),
        Column::Category => text(a, |l| &l.category).cmp(&text(b, |l| &l.category)),
        Column::Title => text(a, |l| &l.title).cmp(&text(b, |l| &l.title)),
    }
}

/// Sorts by a column; equal values fall back to the channel name A->Z in
/// both directions (the C++ tie-break flips with the order, and Qt's
/// descending sort flips it back).
pub fn sort(entries: &mut [Entry], column: Column, descending: bool, now: i64) {
    entries.sort_by(|a, b| {
        let order = compare(a, b, column, now);
        let order = if descending { order.reverse() } else { order };
        order.then_with(|| compare(a, b, Column::Channel, now))
    });
}

/// What `updateStatus` shows above the list; empty hides it.
pub struct StatusInput<'a> {
    pub logged_in: bool,
    pub streams_error: Option<&'a str>,
    pub channels_error: Option<&'a str>,
    pub loading_streams: bool,
    pub loading_channels: bool,
    pub show_offline: bool,
    pub query: &'a str,
    /// Rows that pass the filter.
    pub visible_rows: usize,
}

pub fn status(input: &StatusInput) -> String {
    if !input.logged_in {
        "Log in to Twitch to see followed channels.".to_owned()
    } else if let Some(err) = input.streams_error {
        format!("Failed to load followed streams: {err}")
    } else if let Some(err) = input.channels_error.filter(|_| input.show_offline) {
        format!("Failed to load followed channels: {err}")
    } else if input.loading_streams || (input.show_offline && input.loading_channels) {
        "Loading followed channels...".to_owned()
    } else if input.visible_rows == 0 {
        if !input.query.trim().is_empty() {
            "No matching channels."
        } else if input.show_offline {
            "No followed channels found."
        } else {
            "No followed channels are live."
        }
        .to_owned()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(id: &str, name: &str, viewers: u64, game: &str, title: &str, at: &str) -> Stream {
        Stream {
            user_id: id.into(),
            user_login: name.to_lowercase(),
            user_name: name.into(),
            viewer_count: viewers,
            game_name: game.into(),
            title: title.into(),
            started_at: at.into(),
            ..Default::default()
        }
    }

    fn followed(id: &str, name: &str) -> FollowedChannel {
        FollowedChannel {
            broadcaster_id: id.into(),
            broadcaster_login: name.to_lowercase(),
            broadcaster_name: name.into(),
            followed_at: String::new(),
        }
    }

    fn sample() -> Vec<Entry> {
        build_entries(
            &[
                stream(
                    "1",
                    "Alpha",
                    10,
                    "Chess",
                    "Rated games",
                    "2026-01-01T00:00:00Z",
                ),
                stream(
                    "2",
                    "Beta",
                    2500,
                    "Just Chatting",
                    "hello",
                    "2026-01-01T01:00:00Z",
                ),
            ],
            &[
                followed("1", "Alpha"),
                followed("3", "Gamma"),
                followed("4", "Delta"),
            ],
        )
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn live_streams_win_over_followed_duplicates() {
        let entries = sample();
        assert_eq!(names(&entries), ["Alpha", "Beta", "Gamma", "Delta"]);
        assert!(entries[0].live.is_some() && entries[2].live.is_none());
    }

    #[test]
    fn default_sort_is_viewers_descending_offline_last_by_name() {
        let mut entries = sample();
        sort(&mut entries, Column::Viewers, true, 0);
        // Offline ties stay A->Z in both directions, like the C++.
        assert_eq!(names(&entries), ["Beta", "Alpha", "Delta", "Gamma"]);
        sort(&mut entries, Column::Viewers, false, 0);
        assert_eq!(names(&entries), ["Delta", "Gamma", "Alpha", "Beta"]);
    }

    #[test]
    fn sorts_by_text_and_uptime() {
        let mut entries = sample();
        sort(&mut entries, Column::Category, false, 0);
        assert_eq!(names(&entries)[2..], ["Alpha", "Beta"]);
        let now = parse_time("2026-01-01T03:00:00Z").unwrap();
        sort(&mut entries, Column::Uptime, true, now);
        // Alpha has been live for 3h, Beta for 2h.
        assert_eq!(names(&entries)[..2], ["Alpha", "Beta"]);
        sort(&mut entries, Column::Channel, false, now);
        assert_eq!(names(&entries), ["Alpha", "Beta", "Delta", "Gamma"]);
    }

    #[test]
    fn filter_searches_login_category_and_title() {
        let entries = sample();
        let hits = |q: &str, offline: bool| -> Vec<&str> {
            entries
                .iter()
                .filter(|e| matches(e, q, offline))
                .map(|e| e.name.as_str())
                .collect()
        };
        assert_eq!(hits("", true).len(), 4);
        assert_eq!(hits("", false), ["Alpha", "Beta"]);
        assert_eq!(hits("  CHESS ", true), ["Alpha"]);
        assert_eq!(hits("hello", true), ["Beta"]);
        assert_eq!(hits("gamm", true), ["Gamma"]);
        assert_eq!(hits("gamm", false), Vec::<&str>::new());
    }

    #[test]
    fn formats_cells() {
        let entries = sample();
        let now = parse_time("2026-01-01T03:07:30Z").unwrap();
        assert_eq!(cell(&entries[0], Column::Uptime, now), "3h 7m");
        assert_eq!(cell(&entries[1], Column::Viewers, now), "2,500");
        assert_eq!(cell(&entries[2], Column::Viewers, now), "");
        assert_eq!(cell(&entries[2], Column::Channel, now), "Gamma");
        assert_eq!(format_viewers(0), "0");
        assert_eq!(format_viewers(1_234_567), "1,234,567");
        assert_eq!(format_uptime(-1), "");
    }

    #[test]
    fn status_follows_the_cpp_order() {
        let base = StatusInput {
            logged_in: true,
            streams_error: None,
            channels_error: None,
            loading_streams: false,
            loading_channels: false,
            show_offline: true,
            query: "",
            visible_rows: 3,
        };
        let with = |f: &dyn Fn(&mut StatusInput)| {
            let mut i = StatusInput { query: "", ..base };
            f(&mut i);
            status(&i)
        };
        assert_eq!(with(&|_| {}), "");
        assert_eq!(
            with(&|i| i.logged_in = false),
            "Log in to Twitch to see followed channels."
        );
        assert_eq!(
            with(&|i| i.streams_error = Some("boom")),
            "Failed to load followed streams: boom"
        );
        assert_eq!(
            with(&|i| i.channels_error = Some("boom")),
            "Failed to load followed channels: boom"
        );
        // The channels error is irrelevant when offline rows are hidden.
        assert_eq!(
            with(&|i| {
                i.channels_error = Some("boom");
                i.show_offline = false;
            }),
            ""
        );
        assert_eq!(
            with(&|i| i.loading_channels = true),
            "Loading followed channels..."
        );
        assert_eq!(with(&|i| i.visible_rows = 0), "No followed channels found.");
        assert_eq!(
            with(&|i| {
                i.visible_rows = 0;
                i.show_offline = false;
            }),
            "No followed channels are live."
        );
        assert_eq!(
            with(&|i| {
                i.visible_rows = 0;
                i.query = "x";
            }),
            "No matching channels."
        );
    }
}
