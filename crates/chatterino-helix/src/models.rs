//! Helix response types, from the structs in the C++ `Helix.hpp`.
//! Missing fields default to empty, as `QJsonObject::value` does.

use serde::{Deserialize, Deserializer};

/// `{ "data": [...] }`
#[derive(Debug, Deserialize)]
pub(crate) struct Data<T> {
    #[serde(default = "Vec::new")]
    pub data: Vec<T>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Pagination {
    pub cursor: Option<String>,
}

/// `{ "data": [...], "pagination": { "cursor": ... } }`
#[derive(Debug, Deserialize)]
pub(crate) struct Page<T> {
    #[serde(default = "Vec::new")]
    pub data: Vec<T>,
    #[serde(default)]
    pub pagination: Pagination,
}

/// `HelixUser`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct User {
    pub id: String,
    pub login: String,
    pub display_name: String,
    /// ISO 8601, e.g. `2016-12-14T20:32:28Z`.
    pub created_at: String,
    pub description: String,
    pub profile_image_url: String,
}

/// `HelixChannelFollower`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ChannelFollower {
    pub user_id: String,
    pub user_login: String,
    pub user_name: String,
    /// ISO 8601.
    pub followed_at: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct FollowersPage {
    pub total: u64,
    pub data: Vec<ChannelFollower>,
}

/// `HelixGetChannelFollowersResponse`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelFollowers {
    pub total: u64,
    /// The user asked about, if they follow.
    pub specified_follower: Option<ChannelFollower>,
}

/// `null` as the default, as `QJsonValue::toString` / `toArray` read it;
/// `#[serde(default)]` alone only covers missing fields.
fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// `HelixStream`: a live stream.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Stream {
    #[serde(deserialize_with = "null_default")]
    pub id: String,
    #[serde(deserialize_with = "null_default")]
    pub user_id: String,
    #[serde(deserialize_with = "null_default")]
    pub user_login: String,
    #[serde(deserialize_with = "null_default")]
    pub user_name: String,
    #[serde(deserialize_with = "null_default")]
    pub game_id: String,
    #[serde(deserialize_with = "null_default")]
    pub game_name: String,
    /// `live`, or empty on error.
    #[serde(rename = "type", deserialize_with = "null_default")]
    pub kind: String,
    #[serde(deserialize_with = "null_default")]
    pub title: String,
    #[serde(deserialize_with = "null_default")]
    pub viewer_count: u64,
    /// ISO 8601.
    #[serde(deserialize_with = "null_default")]
    pub started_at: String,
    #[serde(deserialize_with = "null_default")]
    pub language: String,
    #[serde(deserialize_with = "null_default")]
    pub thumbnail_url: String,
    /// Twitch sends `null` for a stream without tags.
    #[serde(deserialize_with = "null_default")]
    pub tags: Vec<String>,
}

/// `HelixFollowedChannel`: a channel the user follows
/// (`GET /channels/followed`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct FollowedChannel {
    pub broadcaster_id: String,
    pub broadcaster_login: String,
    pub broadcaster_name: String,
    /// ISO 8601.
    pub followed_at: String,
}

/// `HelixGame`: a game or category.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Game {
    pub id: String,
    pub name: String,
    pub box_art_url: String,
}

/// `HelixChannel`: channel information.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ChannelInfo {
    #[serde(rename = "broadcaster_id")]
    pub user_id: String,
    #[serde(rename = "broadcaster_name")]
    pub name: String,
    #[serde(rename = "broadcaster_language")]
    pub language: String,
    pub game_id: String,
    pub game_name: String,
    pub title: String,
}

/// `HelixVip` (and `HelixModerator`, the same struct).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ChannelUser {
    pub user_id: String,
    pub user_name: String,
    pub user_login: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Chatter {
    pub user_login: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ChattersPage {
    pub data: Vec<Chatter>,
    pub total: u64,
    pub pagination: Pagination,
}

/// `HelixChatters`: chatter logins and Twitch's total count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chatters {
    pub chatters: std::collections::BTreeSet<String>,
    pub total: u64,
}

/// `HelixCheermoteImage`: one image in three sizes (`"1"`, `"2"`, `"4"`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct CheermoteImage {
    #[serde(rename = "1")]
    pub url_1x: String,
    #[serde(rename = "2")]
    pub url_2x: String,
    #[serde(rename = "4")]
    pub url_4x: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CheermoteBackground {
    animated: CheermoteImage,
    #[serde(rename = "static")]
    still: CheermoteImage,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CheermoteImages {
    dark: CheermoteBackground,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawCheermoteTier {
    id: String,
    color: String,
    min_bits: i64,
    images: CheermoteImages,
}

/// `HelixCheermoteTier`; only the dark images, which are the ones
/// Chatterino draws.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(from = "RawCheermoteTier")]
pub struct CheermoteTier {
    pub id: String,
    /// e.g. `#979797`.
    pub color: String,
    pub min_bits: i64,
    pub dark_animated: CheermoteImage,
    pub dark_static: CheermoteImage,
}

impl From<RawCheermoteTier> for CheermoteTier {
    fn from(raw: RawCheermoteTier) -> Self {
        Self {
            id: raw.id,
            color: raw.color,
            min_bits: raw.min_bits,
            dark_animated: raw.images.dark.animated,
            dark_static: raw.images.dark.still,
        }
    }
}

/// `HelixCheermoteSet`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct CheermoteSet {
    pub prefix: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub tiers: Vec<CheermoteTier>,
}

/// `HelixChannelEmote`: an emote the user can use (`getUserEmotes`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct UserEmote {
    pub id: String,
    pub name: String,
    pub emote_type: String,
    pub emote_set_id: String,
    pub owner_id: String,
}

/// `HelixBlock`: a user the account blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Block {
    pub user_id: String,
    pub user_login: String,
    pub display_name: String,
}

/// `HelixShieldModeStatus`: what Update Shield Mode Status returns; only
/// `is_active` is used.
#[derive(Debug, Default, Clone, Deserialize)]
pub struct ShieldModeStatus {
    #[serde(default)]
    pub is_active: bool,
}

/// `HelixClip`: a created clip.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Clip {
    /// The clip slug.
    pub id: String,
    pub edit_url: String,
}

/// `HelixStreamMarker`.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct StreamMarker {
    pub created_at: String,
    pub description: String,
    pub id: String,
    pub position_seconds: i64,
}

/// `HelixStartCommercialResponse`.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct CommercialResponse {
    /// Length of the commercial, in seconds.
    pub length: i64,
    pub message: String,
    /// Seconds until the next commercial can run.
    pub retry_after: i64,
}

/// `HelixPollChoice`.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct PollChoice {
    pub id: String,
    pub title: String,
    pub votes: i64,
}

/// `HelixPoll`.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Poll {
    pub id: String,
    pub title: String,
    pub choices: Vec<PollChoice>,
    /// `ACTIVE`, `COMPLETED`, `TERMINATED`, `ARCHIVED`, ...
    pub status: String,
}

/// `HelixPredictionOutcome`.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct PredictionOutcome {
    pub id: String,
    pub title: String,
    pub users: i64,
    pub channel_points: i64,
}

/// `HelixPrediction`.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Prediction {
    pub id: String,
    pub title: String,
    pub winning_outcome_id: Option<String>,
    /// `ACTIVE`, `LOCKED`, `RESOLVED`, `CANCELED`.
    pub status: String,
    pub outcomes: Vec<PredictionOutcome>,
}

/// `HelixSentMessage::dropReason`.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct DropReason {
    pub code: String,
    pub message: String,
}

/// `HelixSentMessage`: what Send Chat Message answers.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct SentMessage {
    #[serde(rename = "message_id")]
    pub id: String,
    pub is_sent: bool,
    pub drop_reason: Option<DropReason>,
}

/// The text of a pinned message (`message.text`).
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct PinnedText {
    pub text: String,
}

/// `HelixPinnedChatMessage`.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct PinnedChatMessage {
    pub sender_user_id: String,
    pub sender_user_login: String,
    pub sender_user_name: String,
    pub pinned_by_user_id: String,
    pub pinned_by_user_login: String,
    pub pinned_by_user_name: String,
    pub message_id: String,
    pub message: PinnedText,
    /// RFC 3339.
    pub starts_at: String,
    /// RFC 3339; `None` until the stream ends.
    pub ends_at: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_reads_null_as_default() {
        let stream: Stream = serde_json::from_str(
            r#"{"user_id":"1","user_name":"Alpha","game_name":null,"title":null,
                "viewer_count":null,"tags":null}"#,
        )
        .unwrap();
        assert_eq!(stream.user_name, "Alpha");
        assert_eq!(stream.game_name, "");
        assert_eq!(stream.title, "");
        assert_eq!(stream.viewer_count, 0);
        assert!(stream.tags.is_empty());
        assert_eq!(stream.started_at, "");
    }
}
