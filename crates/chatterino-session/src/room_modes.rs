//! The split header's room modes: the text it shows
//! (`SplitHeader::updateRoomModes`) and the mode menu's entries
//! (`createChatModeMenu`), for any renderer.

use chatterino_twitch::RoomState;

/// One of the menu's checkable entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomMode {
    Emote,
    Subscriber,
    Slow,
    UniqueChat,
    Followers,
}

impl RoomMode {
    pub const ALL: [Self; 5] = [
        Self::Emote,
        Self::Subscriber,
        Self::Slow,
        Self::UniqueChat,
        Self::Followers,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Emote => "Emote only",
            Self::Subscriber => "Subscriber only",
            Self::Slow => "Slow",
            Self::UniqueChat => "Unique chat (R9K)",
            Self::Followers => "Followers only",
        }
    }

    /// `updateRoomModes`: whether the entry is checked.
    pub fn is_on(self, state: &RoomState) -> bool {
        match self {
            Self::Emote => state.emote_only == Some(true),
            Self::Subscriber => state.subs_only == Some(true),
            Self::Slow => state.slow.is_some_and(|s| s > 0),
            Self::UniqueChat => state.r9k == Some(true),
            Self::Followers => state.followers_only.is_some_and(|m| m != -1),
        }
    }

    /// The command for clicking the entry while it is `on`; `None` when
    /// turning slow or followers only mode on, which asks for a value
    /// first.
    pub fn command(self, on: bool) -> Option<String> {
        let base = match self {
            Self::Emote => "/emoteonly",
            Self::Subscriber => "/subscribers",
            Self::UniqueChat => "/r9kbeta",
            Self::Slow if on => "/slowoff",
            Self::Followers if on => "/followersoff",
            Self::Slow | Self::Followers => return None,
        };
        Some(match self {
            Self::Slow | Self::Followers => base.to_owned(),
            _ if on => format!("{base}off"),
            _ => base.to_owned(),
        })
    }
}

/// `formatRoomModeUnclean` + `cleanRoomModeText`: e.g. "slow(30), sub",
/// with a line break after the second mode, or "none" for moderators.
pub fn room_modes_text(state: &RoomState, has_mod_rights: bool) -> String {
    let mut modes = Vec::new();
    if state.r9k == Some(true) {
        modes.push("unique".to_owned());
    }
    if let Some(secs) = state.slow.filter(|s| *s > 0) {
        modes.push(format!("slow({secs})"));
    }
    if state.emote_only == Some(true) {
        modes.push("emote".to_owned());
    }
    if state.subs_only == Some(true) {
        modes.push("sub".to_owned());
    }
    match state.followers_only {
        Some(0) => modes.push("follow".to_owned()),
        Some(mins) if mins > 0 => modes.push(format!(
            "follow({})",
            format_duration_exact(mins as u64 * 60)
        )),
        _ => {}
    }
    match modes.len() {
        0 if has_mod_rights => "none".to_owned(),
        0..=2 => modes.join(", "),
        _ => format!("{},\n{}", modes[..2].join(", "), modes[2..].join(", ")),
    }
}

/// `formatDurationExact`: the largest unit that divides evenly.
pub fn format_duration_exact(secs: u64) -> String {
    if secs == 0 {
        return "0s".to_owned();
    }
    if secs % 60 != 0 {
        return format!("{secs}s");
    }
    let mins = secs / 60;
    if mins % 60 != 0 {
        return format!("{mins}m");
    }
    let hours = mins / 60;
    if hours % 24 != 0 {
        return format!("{hours}h");
    }
    format!("{}d", hours / 24)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_room_modes_like_the_split_header() {
        let state = RoomState {
            slow: Some(30),
            subs_only: Some(true),
            followers_only: Some(-1),
            ..RoomState::default()
        };
        assert_eq!(room_modes_text(&state, false), "slow(30), sub");
        assert_eq!(room_modes_text(&RoomState::default(), false), "");
        assert_eq!(room_modes_text(&RoomState::default(), true), "none");
        let busy = RoomState {
            r9k: Some(true),
            emote_only: Some(true),
            followers_only: Some(10),
            ..RoomState::default()
        };
        assert_eq!(room_modes_text(&busy, false), "unique, emote,\nfollow(10m)");
    }

    #[test]
    fn exact_durations() {
        assert_eq!(format_duration_exact(600), "10m");
        assert_eq!(format_duration_exact(90), "90s");
        assert_eq!(format_duration_exact(7200), "2h");
        assert_eq!(format_duration_exact(86_400 * 7), "7d");
    }

    #[test]
    fn commands_like_cpp() {
        assert_eq!(
            RoomMode::Emote.command(false).as_deref(),
            Some("/emoteonly")
        );
        assert_eq!(
            RoomMode::Emote.command(true).as_deref(),
            Some("/emoteonlyoff")
        );
        assert_eq!(
            RoomMode::Subscriber.command(true).as_deref(),
            Some("/subscribersoff")
        );
        assert_eq!(
            RoomMode::UniqueChat.command(false).as_deref(),
            Some("/r9kbeta")
        );
        assert_eq!(RoomMode::Slow.command(true).as_deref(), Some("/slowoff"));
        assert_eq!(RoomMode::Slow.command(false), None);
        assert_eq!(
            RoomMode::Followers.command(true).as_deref(),
            Some("/followersoff")
        );
        assert_eq!(RoomMode::Followers.command(false), None);
    }

    #[test]
    fn checked_from_room_state() {
        let state = RoomState {
            slow: Some(30),
            followers_only: Some(0),
            r9k: Some(false),
            ..RoomState::default()
        };
        assert!(RoomMode::Slow.is_on(&state));
        assert!(RoomMode::Followers.is_on(&state));
        assert!(!RoomMode::UniqueChat.is_on(&state));
        assert!(!RoomMode::Emote.is_on(&RoomState::default()));
        let off = RoomState {
            followers_only: Some(-1),
            slow: Some(0),
            ..RoomState::default()
        };
        assert!(!RoomMode::Followers.is_on(&off));
        assert!(!RoomMode::Slow.is_on(&off));
    }
}
