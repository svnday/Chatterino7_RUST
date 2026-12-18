//! FrankerFaceZ emotes. Ported from `providers/ffz/FfzEmotes.cpp` and
//! `FfzUtil.cpp`, with the room's badges (custom mod/VIP badges and
//! badges the channel gives out).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::Deserialize;

use crate::badges::{FfzChannelBadges, ffz_authority_badge, ffz_channel_user_badges};
use crate::{Emote, EmoteMap, FetchError, ImageSet, Provider, get_text};

pub const GLOBAL_EMOTES_URL: &str = "https://api.frankerfacez.com/v1/set/global";
pub const CHANNEL_EMOTES_URL: &str = "https://api.frankerfacez.com/v1/room/id/";

#[derive(Deserialize)]
struct JsonEmote {
    id: u64,
    name: String,
    #[serde(default)]
    width: Option<f32>,
    #[serde(default)]
    height: Option<f32>,
    #[serde(default)]
    owner: Option<JsonOwner>,
    #[serde(default)]
    urls: HashMap<String, Option<String>>,
    /// Present (as an object of URLs) when the emote is animated.
    #[serde(default)]
    animated: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct JsonOwner {
    #[serde(default)]
    display_name: String,
}

#[derive(Deserialize)]
struct JsonSet {
    #[serde(default)]
    id: u64,
    #[serde(default)]
    emoticons: Vec<JsonEmote>,
}

#[derive(Deserialize)]
struct JsonGlobal {
    #[serde(default)]
    default_sets: Vec<u64>,
    #[serde(default)]
    sets: HashMap<String, JsonSet>,
}

#[derive(Deserialize)]
struct JsonRoom {
    #[serde(default)]
    sets: HashMap<String, JsonSet>,
    #[serde(default)]
    room: serde_json::Value,
}

/// A channel's FFZ room: its emotes and badges.
#[derive(Debug, Default)]
pub struct FfzRoom {
    pub emotes: EmoteMap,
    pub badges: FfzChannelBadges,
}

/// FFZ URLs may come without a scheme (`//cdn.frankerfacez.com/...`).
pub fn parse_ffz_url(url: &str) -> String {
    match url.split_once("//") {
        Some((_, rest)) => format!("https://{rest}"),
        None => url.to_owned(),
    }
}

fn parse_set_into(set: JsonSet, kind: &str, map: &mut EmoteMap) {
    for e in set.emoticons {
        // Prefer the animated images when there are any.
        let animated: Option<HashMap<String, Option<String>>> = e
            .animated
            .filter(serde_json::Value::is_object)
            .and_then(|v| serde_json::from_value(v).ok());
        let urls = animated.unwrap_or(e.urls);
        let url = |scale: &str| {
            urls.get(scale)
                .cloned()
                .flatten()
                .map(|u| parse_ffz_url(&u))
        };
        let author = e.owner.map(|o| o.display_name).unwrap_or_default();
        let emote = Emote {
            images: ImageSet::from_urls(
                [url("1"), url("2"), url("4")],
                [e.width.unwrap_or(28.0), e.height.unwrap_or(28.0)],
            ),
            tooltip: format!("{}\n{kind} FFZ Emote\nBy: {author}", e.name),
            home_page: Some(format!(
                "https://www.frankerfacez.com/emoticon/{}-{}",
                e.id, e.name
            )),
            zero_width: false,
            provider: Provider::Ffz,
            id: e.id.to_string(),
            name: e.name.clone(),
        };
        map.insert(e.name, Arc::new(emote));
    }
}

/// Parses `GET /v1/set/global`. Only the default sets count.
pub fn parse_global(json: &str) -> Result<EmoteMap, serde_json::Error> {
    let root: JsonGlobal = serde_json::from_str(json)?;
    let defaults: HashSet<u64> = root.default_sets.into_iter().collect();
    let mut map = EmoteMap::new();
    for set in root.sets.into_values() {
        if defaults.contains(&set.id) {
            parse_set_into(set, "Global", &mut map);
        } else {
            tracing::debug!(
                set = set.id,
                "skipping FFZ global set that isn't a default set"
            );
        }
    }
    Ok(map)
}

/// Parses `GET /v1/room/id/{channel id}`.
pub fn parse_channel(json: &str) -> Result<EmoteMap, serde_json::Error> {
    Ok(parse_room(json)?.emotes)
}

/// Parses `GET /v1/room/id/{channel id}` with its badges
/// (`FfzEmotes::loadChannel`).
pub fn parse_room(json: &str) -> Result<FfzRoom, serde_json::Error> {
    let root: JsonRoom = serde_json::from_str(json)?;
    let mut emotes = EmoteMap::new();
    for set in root.sets.into_values() {
        parse_set_into(set, "Channel", &mut emotes);
    }
    let room = &root.room;
    let field = |key: &str| room.get(key).unwrap_or(&serde_json::Value::Null);
    let badges = FfzChannelBadges {
        users: ffz_channel_user_badges(field("user_badge_ids")),
        moderator: ffz_authority_badge(field("mod_urls"), "Moderator").map(Arc::new),
        vip: ffz_authority_badge(field("vip_badge"), "VIP").map(Arc::new),
    };
    Ok(FfzRoom { emotes, badges })
}

pub async fn fetch_global(client: &reqwest::Client) -> Result<EmoteMap, FetchError> {
    Ok(parse_global(
        &get_text(client, GLOBAL_EMOTES_URL, |r| r).await?,
    )?)
}

/// A channel's emotes and badges. A channel FFZ doesn't know is
/// [`FetchError::NotFound`].
pub async fn fetch_room(client: &reqwest::Client, channel_id: &str) -> Result<FfzRoom, FetchError> {
    let url = format!("{CHANNEL_EMOTES_URL}{channel_id}");
    Ok(parse_room(&get_text(client, &url, |r| r).await?)?)
}

/// A channel's emotes. A channel FFZ doesn't know is [`FetchError::NotFound`].
pub async fn fetch_channel(
    client: &reqwest::Client,
    channel_id: &str,
) -> Result<EmoteMap, FetchError> {
    let url = format!("{CHANNEL_EMOTES_URL}{channel_id}");
    Ok(parse_channel(&get_text(client, &url, |r| r).await?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_global_default_sets_only() {
        let map = parse_global(
            r#"{"default_sets":[3],"sets":{
                "3":{"id":3,"emoticons":[{"id":9,"name":"ZreknarF","width":40,"height":30,"owner":{"display_name":"Dan"},
                     "urls":{"1":"https://cdn.frankerfacez.com/emote/9/1","2":"//cdn.frankerfacez.com/emote/9/2","4":null}}]},
                "4":{"id":4,"emoticons":[{"id":10,"name":"NotDefault","urls":{"1":"//x/1"}}]}}}"#,
        )
        .unwrap();
        assert!(!map.contains_key("NotDefault"));
        let e = &map["ZreknarF"];
        assert_eq!(e.images.size, [40.0, 30.0]);
        assert_eq!(
            e.images.images[1].as_ref().unwrap().url,
            "https://cdn.frankerfacez.com/emote/9/2"
        );
        assert!(e.images.images[2].is_none());
        assert_eq!(e.tooltip, "ZreknarF\nGlobal FFZ Emote\nBy: Dan");
        assert_eq!(
            e.home_page.as_deref(),
            Some("https://www.frankerfacez.com/emoticon/9-ZreknarF")
        );
    }

    #[test]
    fn prefers_animated_images() {
        let map = parse_channel(
            r#"{"room":{},"sets":{"1":{"id":1,"emoticons":[{"id":5,"name":"dance","urls":{"1":"//static/1"},"animated":{"1":"//animated/1"}}]}}}"#,
        )
        .unwrap();
        assert_eq!(
            map["dance"].images.images[0].as_ref().unwrap().url,
            "https://animated/1"
        );
        assert!(map["dance"].tooltip.contains("Channel FFZ Emote"));
    }

    #[test]
    fn parses_room_badges() {
        let room = parse_room(
            r#"{"room":{"mod_urls":{"1":"//cdn/mod/1"},"vip_badge":null,"user_badge_ids":{"4":[22]}},"sets":{}}"#,
        )
        .unwrap();
        assert_eq!(room.badges.moderator.unwrap().tooltip, "Moderator");
        assert!(room.badges.vip.is_none());
        assert_eq!(room.badges.users["22"], vec![4]);
    }
}
