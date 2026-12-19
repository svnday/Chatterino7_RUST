//! Loading a channel's chatter list (`ChatterListWidget`): moderators,
//! VIPs and chatters from Helix, as the rows `chatterino_core::chatter_list`
//! builds. Each renderer draws the rows its own way.

use std::collections::HashSet;

use chatterino_core::chatter_list::{self, Row};
use chatterino_core::layout::SplitId;
use chatterino_helix::Helix;

use crate::Session;

/// `getChatters(.., 50000, ..)`.
const MAX_CHATTERS: usize = 50_000;
/// `getModerators(.., 1000, ..)`.
const MAX_MODERATORS: usize = 1000;

/// Who is asking, and what they may see.
#[derive(Debug, Clone)]
pub struct Request {
    /// The channel's login.
    pub channel: String,
    pub room_id: String,
    /// Our own user ID, the moderator asking for chatters.
    pub my_user_id: String,
    pub is_broadcaster: bool,
    pub has_mod_rights: bool,
    /// The split a double click opens the user card in.
    pub split: SplitId,
}

impl Request {
    /// `Split::openChatterList` for `channel`, shown in `split`. `None`
    /// until the channel's room ID is known.
    pub fn new(session: &Session, channel: &str, split: SplitId) -> Option<Self> {
        let room = session.state.channel(channel)?;
        Some(Self {
            channel: channel.to_owned(),
            room_id: room.room_state.room_id.clone()?,
            my_user_id: session
                .account
                .as_ref()
                .map(|a| a.user_id.clone())
                .unwrap_or_default(),
            is_broadcaster: room.is_broadcaster(),
            has_mod_rights: room.has_mod_rights(),
            split,
        })
    }

    /// Only the broadcaster and moderators may list chatters.
    pub fn may_list(&self) -> bool {
        self.is_broadcaster || self.has_mod_rights
    }
}

/// The calls of `ChatterListWidget`'s constructor: the broadcaster asks for
/// moderators and VIPs first, moderators only for chatters.
pub async fn load(helix: &Helix, req: &Request) -> Vec<Row> {
    let (mut mods, mut vips) = (HashSet::new(), HashSet::new());
    if req.is_broadcaster {
        match helix.get_moderators(&req.room_id, MAX_MODERATORS).await {
            Ok(list) => mods.extend(list.into_iter().map(|m| login(&m.user_login, &m.user_name))),
            Err(err) => return vec![Row::Text(chatter_list::mods_error(err.kind, &err.message))],
        }
        match helix.get_channel_vips(&req.room_id).await {
            Ok(list) => vips.extend(list.into_iter().map(|v| login(&v.user_login, &v.user_name))),
            Err(err) => return vec![Row::Text(chatter_list::vips_error(err.kind, &err.message))],
        }
    }
    match helix
        .get_chatters(&req.room_id, &req.my_user_id, MAX_CHATTERS)
        .await
    {
        Ok(chatters) => chatter_list::build_rows(
            &req.channel,
            chatters.chatters,
            &mods,
            &vips,
            req.is_broadcaster,
        ),
        Err(err) => vec![Row::Text(chatter_list::chatters_error(
            err.kind,
            &err.message,
        ))],
    }
}

/// The lowercase login of a moderator or VIP (`userName.toLower()` in the
/// C++, which is the display name; the login is what chatters are named by).
fn login(login: &str, name: &str) -> String {
    if login.is_empty() { name } else { login }.to_lowercase()
}
