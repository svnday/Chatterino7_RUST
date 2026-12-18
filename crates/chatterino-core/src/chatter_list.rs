//! What the chatter list shows: broadcaster, moderators, VIPs and
//! chatters, and its errors and search.
//!
//! Ported from `widgets/ChatterListWidget.cpp`.

use std::collections::HashSet;

use chatterino_helix::ErrorKind;

use crate::split_header::localize_number;

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// A heading such as `Moderators (3)`, not clickable.
    Label(String),
    /// A user's login.
    User(String),
    /// Information or an error.
    Text(String),
    /// A gap between sections.
    Blank,
}

/// The sections of the list (`loadChatters`'s success callback).
/// `chatters` are the logins from Helix. `mods` and `vips` are lowercase
/// logins, known only to the broadcaster.
pub fn build_rows(
    broadcaster: &str,
    chatters: impl IntoIterator<Item = impl AsRef<str>>,
    mods: &HashSet<String>,
    vips: &HashSet<String>,
    is_broadcaster: bool,
) -> Vec<Row> {
    let broadcaster = broadcaster.to_lowercase();
    let mut rows = Vec::new();
    let (mut mod_chatters, mut vip_chatters, mut plain) = (Vec::new(), Vec::new(), Vec::new());
    let mut added_broadcaster = false;
    for chatter in chatters {
        let chatter = chatter.as_ref().to_lowercase();
        if !added_broadcaster && chatter == broadcaster {
            added_broadcaster = true;
            rows.push(Row::Label("Broadcaster".into()));
            rows.push(Row::User(broadcaster.clone()));
            rows.push(Row::Blank);
        } else if mods.contains(&chatter) {
            mod_chatters.push(chatter);
        } else if vips.contains(&chatter) {
            vip_chatters.push(chatter);
        } else {
            plain.push(chatter);
        }
    }
    for list in [&mut mod_chatters, &mut vip_chatters, &mut plain] {
        list.sort();
    }
    if is_broadcaster {
        add_users(&mut rows, mod_chatters, "Moderators");
        add_users(&mut rows, vip_chatters, "VIPs");
    } else {
        rows.push(Row::Label("Moderators".into()));
        rows.push(Row::Text(
            "Moderators cannot check who is a moderator".into(),
        ));
        rows.push(Row::Blank);
        rows.push(Row::Label("VIPs".into()));
        rows.push(Row::Text("Moderators cannot check who is a VIP".into()));
        rows.push(Row::Blank);
    }
    add_users(&mut rows, plain, "Chatters");
    rows
}

/// `addUserList`: nothing for an empty list.
fn add_users(rows: &mut Vec<Row>, users: Vec<String>, label: &str) {
    if users.is_empty() {
        return;
    }
    rows.push(Row::Label(format!(
        "{label} ({})",
        localize_number(users.len() as u64)
    )));
    rows.extend(users.into_iter().map(Row::User));
    rows.push(Row::Blank);
}

/// What a viewer who isn't a moderator sees.
pub fn no_access_rows() -> Vec<Row> {
    vec![
        Row::Text(
            "Due to Twitch restrictions, this feature is only \navailable for moderators.".into(),
        ),
        Row::Text(
            "If you would like to see the Chatter list, you must \nuse the Twitch website.".into(),
        ),
    ]
}

/// `performListSearch`: the entries that contain `query` (ignoring case),
/// leaving out headings (which have a `(`).
pub fn search(rows: &[Row], query: &str) -> Vec<String> {
    let query = query.to_lowercase();
    rows.iter()
        .filter_map(|row| match row {
            Row::User(text) | Row::Text(text) => Some(text),
            Row::Label(_) | Row::Blank => None,
        })
        .filter(|text| text.to_lowercase().contains(&query) && !text.contains('('))
        .cloned()
        .collect()
}

const SCOPE: &str = "Missing required scope. Re-login with your account and try again.";
const UNKNOWN: &str = "An unknown error has occurred.";

/// `formatChattersError`.
pub fn chatters_error(kind: ErrorKind, message: &str) -> String {
    let detail = match kind {
        ErrorKind::Forwarded => message,
        ErrorKind::UserMissingScope => SCOPE,
        ErrorKind::UserNotAuthorized => {
            "Due to Twitch restrictions, this command can only be used by moderators. To see the list of chatters you must use the Twitch website."
        }
        _ => UNKNOWN,
    };
    format!("Failed to get chatters: {detail}")
}

/// `formatModsError`.
pub fn mods_error(kind: ErrorKind, message: &str) -> String {
    let detail = match kind {
        ErrorKind::Forwarded => message,
        ErrorKind::UserMissingScope => SCOPE,
        ErrorKind::UserNotAuthorized => {
            "Due to Twitch restrictions, this command can only be used by the broadcaster. To see the list of mods you must use the Twitch website."
        }
        _ => UNKNOWN,
    };
    format!("Failed to get moderators: {detail}")
}

/// `formatVIPListError`.
pub fn vips_error(kind: ErrorKind, message: &str) -> String {
    let detail = match kind {
        ErrorKind::Forwarded => message,
        ErrorKind::Ratelimited => {
            "You are being ratelimited by Twitch. Try again in a few seconds."
        }
        ErrorKind::UserMissingScope => SCOPE,
        ErrorKind::UserNotAuthorized => "You don't have permission to perform that action.",
        ErrorKind::UserNotBroadcaster => {
            "Due to Twitch restrictions, this command can only be used by the broadcaster. To see the list of VIPs you must use the Twitch website."
        }
        _ => UNKNOWN,
    };
    format!("Failed to list VIPs - {detail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> HashSet<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn broadcaster_sees_every_section() {
        let rows = build_rows(
            "Streamer",
            ["zed", "Streamer", "modA", "vip1", "amy"],
            &set(&["moda"]),
            &set(&["vip1"]),
            true,
        );
        use Row::*;
        let s = |t: &str| t.to_owned();
        assert_eq!(
            rows,
            [
                Label(s("Broadcaster")),
                User(s("streamer")),
                Blank,
                Label(s("Moderators (1)")),
                User(s("moda")),
                Blank,
                Label(s("VIPs (1)")),
                User(s("vip1")),
                Blank,
                Label(s("Chatters (2)")),
                User(s("amy")),
                User(s("zed")),
                Blank,
            ]
        );
    }

    #[test]
    fn moderators_cannot_tell_who_is_what() {
        let rows = build_rows("s", ["a", "b"], &set(&[]), &set(&[]), false);
        assert!(rows.contains(&Row::Text("Moderators cannot check who is a VIP".into())));
        assert!(rows.contains(&Row::Label("Chatters (2)".into())));
        assert!(!rows.contains(&Row::Label("VIPs (1)".into())));
    }

    #[test]
    fn search_matches_names_not_headings() {
        let rows = build_rows("s", ["alice", "bob", "malice"], &set(&[]), &set(&[]), true);
        assert_eq!(search(&rows, "ALIC"), ["alice", "malice"]);
        assert!(search(&rows, "chatters").is_empty());
    }

    #[test]
    fn errors_read_like_the_cpp() {
        assert_eq!(
            chatters_error(ErrorKind::Forwarded, "bad"),
            "Failed to get chatters: bad"
        );
        assert!(
            mods_error(ErrorKind::UserNotAuthorized, "")
                .contains("only be used by the broadcaster")
        );
        assert!(vips_error(ErrorKind::Unknown, "").ends_with("An unknown error has occurred."));
    }
}
