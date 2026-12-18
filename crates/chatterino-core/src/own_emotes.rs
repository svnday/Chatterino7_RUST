//! The logged-in account's own Twitch emotes, grouped into sets.
//!
//! Ported from `TwitchAccount::reloadEmotes`, `getTwitchEmoteSetMeta` and
//! `TwitchEmoteSet::title` (`providers/twitch/TwitchEmotes.cpp`). The
//! emote picker, tab completion and sent whispers read them.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use chatterino_helix::UserEmote;
use chatterino_providers::EmoteMap;

/// One emote set (`TwitchEmoteSet`).
#[derive(Debug, Clone, Default)]
pub struct OwnEmoteSet {
    /// The owner's user ID; empty for the grouped globals.
    pub owner_id: String,
    /// `TwitchEmoteSet::title`: the owner's name, `name (Bits)`, or
    /// `Twitch`.
    pub title: String,
    /// Subscription, follower or bits emotes: shown in the Subs tab.
    pub is_sub_like: bool,
    /// Bits emotes (titled `name (Bits)`).
    pub is_bits: bool,
    pub emotes: EmoteMap,
}

/// The account's emotes (`TwitchAccount::emotes_` and `emoteSets_`).
#[derive(Debug, Clone, Default)]
pub struct OwnTwitchEmotes {
    /// Every emote by name.
    pub emotes: EmoteMap,
    /// The sets, sorted by title (case-insensitive).
    pub sets: Vec<OwnEmoteSet>,
}

pub type SharedOwnEmotes = Arc<RwLock<OwnTwitchEmotes>>;

/// `getTwitchEmoteSetMeta`: (set key, is bits, is sub-like).
fn set_meta(emote: &UserEmote) -> (String, bool, bool) {
    // Follower emotes count as sub emotes. A sub emote needs an owner or a
    // set ID; otherwise it's a global like "BopBop".
    let is_sub = (emote.emote_type == "subscriptions" || emote.emote_type == "follower")
        && !(emote.owner_id.is_empty() && emote.emote_set_id.is_empty());
    let is_bits = emote.emote_type == "bitstier";
    let key = if is_bits {
        format!("x-c2-b:{}", emote.owner_id)
    } else if is_sub {
        format!("x-c2-s:{}", emote.owner_id)
    } else {
        "x-c2-globals".to_owned()
    };
    (key, is_bits, is_sub || is_bits)
}

impl OwnTwitchEmotes {
    /// `reloadEmotes`' `addEmote` over the Helix list. `owner_names` maps
    /// owner IDs to logins (`TwitchUsers::resolveID`); an unknown owner
    /// titles its set "Twitch", like a set whose owner has no name.
    pub fn build(list: &[UserEmote], owner_names: &HashMap<String, String>) -> Self {
        let mut emotes = EmoteMap::new();
        let mut sets: HashMap<String, OwnEmoteSet> = HashMap::new();
        for e in list {
            let emote = Arc::new(chatterino_providers::twitch::emote(&e.id, &e.name));
            if emotes.contains_key(&emote.name) {
                // Sets are kept disjoint.
                continue;
            }
            emotes.insert(emote.name.clone(), emote.clone());
            let (key, is_bits, is_sub_like) = set_meta(e);
            let set = sets.entry(key).or_insert_with(|| {
                let owner_id = if is_sub_like {
                    e.owner_id.clone()
                } else {
                    String::new()
                };
                let title = match owner_names.get(&owner_id).filter(|n| !n.is_empty()) {
                    None => "Twitch".to_owned(),
                    Some(name) if is_bits => format!("{name} (Bits)"),
                    Some(name) => name.clone(),
                };
                OwnEmoteSet {
                    owner_id,
                    title,
                    is_sub_like,
                    is_bits,
                    emotes: EmoteMap::new(),
                }
            });
            set.emotes.insert(emote.name.clone(), emote);
        }
        let mut sets: Vec<OwnEmoteSet> = sets.into_values().collect();
        sets.sort_by(|a, b| {
            a.title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then_with(|| a.owner_id.cmp(&b.owner_id))
        });
        Self { emotes, sets }
    }

    /// `hasEmoteSet(TWITCH_SUB_EMOTE_SET_PREFIX + room_id)`: whether the
    /// account has the channel's sub (or follower) emotes.
    pub fn has_sub_set(&self, room_id: &str) -> bool {
        !room_id.is_empty()
            && self
                .sets
                .iter()
                .any(|s| s.is_sub_like && !s.is_bits && s.owner_id == room_id)
    }

    /// The owner IDs of sub-like emotes, to resolve to names.
    pub fn owner_ids(list: &[UserEmote]) -> Vec<String> {
        let mut ids: Vec<String> = list
            .iter()
            .filter(|e| set_meta(e).2 && !e.owner_id.is_empty())
            .map(|e| e.owner_id.clone())
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emote(id: &str, name: &str, kind: &str, set: &str, owner: &str) -> UserEmote {
        UserEmote {
            id: id.to_owned(),
            name: name.to_owned(),
            emote_type: kind.to_owned(),
            emote_set_id: set.to_owned(),
            owner_id: owner.to_owned(),
        }
    }

    #[test]
    fn groups_like_cpp() {
        let list = [
            emote("25", "Kappa", "globals", "0", "0"),
            emote("1", "forsenE", "subscriptions", "s1", "22"),
            emote("2", "forsenL", "subscriptions", "s2", "22"),
            emote("3", "cheerA", "bitstier", "b1", "22"),
            emote("4", "BopBop", "subscriptions", "", ""),
            emote("5", "Kappa", "subscriptions", "s3", "33"),
            emote("6", "\\:-?\\)", "smilies", "0", "0"),
        ];
        assert_eq!(OwnTwitchEmotes::owner_ids(&list), ["22", "33"]);
        let names = HashMap::from([("22".to_owned(), "forsen".to_owned())]);
        let own = OwnTwitchEmotes::build(&list, &names);
        assert!(own.emotes.contains_key(":)"), "cleaned-up code");
        let titles: Vec<_> = own.sets.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["forsen", "forsen (Bits)", "Twitch"]);
        assert_eq!(own.sets[0].emotes.len(), 2);
        assert!(own.sets[0].is_sub_like && own.sets[1].is_sub_like);
        assert!(own.has_sub_set("22") && !own.has_sub_set("33") && !own.has_sub_set(""));
        // BopBop has no owner or set: a global. The second Kappa is dropped.
        let globals = &own.sets[2];
        assert!(!globals.is_sub_like);
        assert!(globals.emotes.contains_key("BopBop"));
        assert_eq!(own.emotes["Kappa"].id, "25");
    }
}
