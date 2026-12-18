//! 7TV personal emotes: emote sets that belong to a user and work only in
//! that user's messages, in every channel.
//!
//! Ported from `providers/seventv/SeventvPersonalEmotes.cpp` and
//! `Channel::upsertPersonalSeventvEmotes` (`common/Channel.cpp`).

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use chatterino_providers::{Emote, EmoteMap};

use crate::words::{self, Layers, Word};
use crate::{Channel, ChatState, Message, MessageKind};

/// `SeventvPersonalEmotes`.
#[derive(Debug)]
pub struct PersonalEmotes {
    /// `enableSevenTVPersonalEmotes`: when off, no one has personal emotes.
    enabled: bool,
    /// Emote sets by ID.
    sets: HashMap<String, Arc<EmoteMap>>,
    /// Emote set IDs by Twitch user ID.
    users: HashMap<String, Vec<String>>,
    /// Our Twitch user ID, for the emote picker and tab completion.
    own_user_id: String,
}

impl Default for PersonalEmotes {
    fn default() -> Self {
        Self {
            enabled: true,
            sets: HashMap::new(),
            users: HashMap::new(),
            own_user_id: String::new(),
        }
    }
}

/// Shared by every channel, like the badge registry.
pub type SharedPersonalEmotes = Arc<RwLock<PersonalEmotes>>;

impl PersonalEmotes {
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// The account we chat as (empty when anonymous).
    pub fn set_own_user(&mut self, user_id: &str) {
        user_id.clone_into(&mut self.own_user_id);
    }

    /// Our own personal emote sets.
    pub fn own_sets(&self) -> Vec<Arc<EmoteMap>> {
        if self.own_user_id.is_empty() {
            return Vec::new();
        }
        self.sets_for(&self.own_user_id)
    }

    /// `createEmoteSet`: an `emote_set.create` for a personal set.
    pub fn create_set(&mut self, id: &str) {
        self.sets.entry(id.to_owned()).or_default();
    }

    /// `hasEmoteSet`.
    pub fn has_set(&self, id: &str) -> bool {
        self.sets.contains_key(id)
    }

    /// `assignUsersToEmoteSet` for a Twitch user: the set's emotes if the
    /// user is newly assigned and the set is known, else `None`.
    pub fn assign(&mut self, set_id: &str, user_id: &str) -> Option<Arc<EmoteMap>> {
        let list = self.users.entry(user_id.to_owned()).or_default();
        if list.iter().any(|id| id == set_id) {
            return None;
        }
        list.push(set_id.to_owned());
        self.sets.get(set_id).cloned()
    }

    /// `addEmoteSetForTwitchUser`: a set we loaded ourselves (our own).
    pub fn add_set_for_user(&mut self, set_id: &str, emotes: EmoteMap, user_id: &str) {
        self.sets
            .entry(set_id.to_owned())
            .or_insert_with(|| Arc::new(emotes));
        let list = self.users.entry(user_id.to_owned()).or_default();
        if !list.iter().any(|id| id == set_id) {
            list.push(set_id.to_owned());
        }
    }

    /// A set's emotes, if known (`getEmoteSetByID`).
    pub fn set(&self, id: &str) -> Option<Arc<EmoteMap>> {
        self.enabled.then(|| self.sets.get(id).cloned()).flatten()
    }

    /// Changes a known set (`updateEmoteSet`); `false` if it isn't known.
    pub fn update_set(&mut self, id: &str, change: impl FnOnce(&mut EmoteMap)) -> bool {
        let Some(set) = self.sets.get_mut(id) else {
            return false;
        };
        change(Arc::make_mut(set));
        true
    }

    /// `getEmoteSetsForTwitchUser`.
    pub fn sets_for(&self, user_id: &str) -> Vec<Arc<EmoteMap>> {
        if !self.enabled {
            return Vec::new();
        }
        self.users
            .get(user_id)
            .into_iter()
            .flatten()
            .filter_map(|id| self.sets.get(id).cloned())
            .collect()
    }
}

/// `getEmoteSetsForTwitchUser` through the shared registry.
pub fn sets_for(shared: &SharedPersonalEmotes, user_id: Option<&str>) -> Vec<Arc<EmoteMap>> {
    match (user_id, shared.read()) {
        (Some(id), Ok(emotes)) if !id.is_empty() => emotes.sets_for(id),
        _ => Vec::new(),
    }
}

/// `findInEmoteSets`: the first set with the name wins.
pub fn find<'a>(sets: &'a [Arc<EmoteMap>], name: &str) -> Option<&'a Arc<Emote>> {
    sets.iter().find_map(|set| set.get(name))
}

/// Our own personal emote sets through the shared registry.
pub fn own_sets(shared: &SharedPersonalEmotes) -> Vec<Arc<EmoteMap>> {
    shared.read().map(|p| p.own_sets()).unwrap_or_default()
}

impl ChatState {
    /// The `personalEmoteSetAdded` handler: every channel, special ones
    /// included, upserts the users' last messages.
    pub fn upsert_personal_emotes(&mut self, logins: &[String], emotes: &EmoteMap) {
        let specials = [&mut self.mentions, &mut self.whispers, &mut self.automod];
        for channel in self.channels.iter_mut().chain(specials) {
            for login in logins {
                channel.upsert_personal_emotes(login, emotes);
            }
        }
    }
}

impl Channel {
    /// `upsertPersonalSeventvEmotes`: the user's last message among the
    /// last five gets the set's emotes, as if it had been sent now.
    pub fn upsert_personal_emotes(&mut self, login: &str, emotes: &EmoteMap) {
        let start = self.messages.len().saturating_sub(5);
        let Some(index) = (start..self.messages.len()).rev().find(|&i| {
            let m = &self.messages[i];
            m.kind == MessageKind::Chat && m.sender_login.as_deref() == Some(login)
        }) else {
            return;
        };
        if let Some(message) = with_personal_emotes(&self.messages[index], emotes) {
            self.replace_at(index, message);
        }
    }
}

/// The message with words that name an emote in `emotes` turned into
/// emotes (zero-width ones layered onto the emote before), or `None` if
/// nothing changed.
fn with_personal_emotes(message: &Message, emotes: &EmoteMap) -> Option<Message> {
    let text = &*message.text;
    let mut out: Vec<Word> = Vec::with_capacity(message.words.len());
    let mut any_change = false;
    for word in &message.words {
        let span = matches!(word, Word::Span { .. });
        if !matches!(word, Word::Span { .. } | Word::Text(_)) {
            out.push(word.clone());
            continue;
        }
        for plain in word.plain_words(text) {
            let Some(emote) = emotes.get(plain) else {
                out.push(if span {
                    words::span_of(text, plain).unwrap_or_else(|| Word::text(plain))
                } else {
                    Word::text(plain)
                });
                continue;
            };
            any_change = true;
            if emote.zero_width
                && let Some(Word::Emote { layers, .. }) = out.last_mut()
            {
                layers.push(emote.clone());
                continue;
            }
            out.push(Word::Emote {
                emote: emote.clone(),
                layers: Layers::default(),
                trailing_space: true,
            });
        }
    }
    if !any_change {
        return None;
    }
    let mut message = message.clone();
    message.words = words::merge_spans(text, out);
    message.words.shrink_to_fit();
    Some(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chatterino_providers::{ImageSet, Provider};

    fn emote(name: &str, zero_width: bool) -> Arc<Emote> {
        Arc::new(Emote {
            name: name.into(),
            id: name.into(),
            provider: Provider::SevenTv,
            images: ImageSet::from_urls([None, None, None], [28.0, 28.0]),
            zero_width,
            tooltip: String::new(),
            home_page: None,
        })
    }

    fn map(names: &[(&str, bool)]) -> EmoteMap {
        names
            .iter()
            .map(|(n, z)| ((*n).to_owned(), emote(n, *z)))
            .collect()
    }

    #[test]
    fn users_get_the_sets_assigned_to_them() {
        let mut p = PersonalEmotes::default();
        // Assigned before the set is known: remembered, nothing to show.
        assert!(p.assign("s1", "u1").is_none());
        p.create_set("s1");
        assert!(p.update_set("s1", |m| m.extend(map(&[("peepoHey", false)]))));
        assert!(!p.update_set("nope", |_| {}));
        // Already assigned.
        assert!(p.assign("s1", "u1").is_none());
        assert_eq!(p.assign("s1", "u2").unwrap().len(), 1);
        assert_eq!(
            find(&p.sets_for("u1"), "peepoHey").unwrap().name,
            "peepoHey"
        );
        assert!(p.sets_for("u3").is_empty());
        p.set_enabled(false);
        assert!(p.sets_for("u1").is_empty());
        assert!(p.set("s1").is_none());
    }

    #[test]
    fn upserts_the_users_last_message() {
        let mut channel = Channel::new("chan");
        let mut push = |login: &str, text: &str| {
            let mut m = Message::system(text);
            m.kind = MessageKind::Chat;
            m.sender_login = Some(login.into());
            m.words = words::split(text, &[], &Default::default(), &Default::default());
            channel.push(m);
        };
        push("me", "old peepoHey");
        push("me", "hi peepoHey RainTime there");
        push("other", "peepoHey");
        let seq = channel.messages[1].seq;
        channel.upsert_personal_emotes("me", &map(&[("peepoHey", false), ("RainTime", true)]));
        let m = &channel.messages[1];
        assert_ne!(m.seq, seq, "replaced, so views lay it out again");
        let text = &*m.text;
        let shown: Vec<String> = m
            .words
            .iter()
            .map(|w| match w {
                Word::Emote { emote, layers, .. } => format!(
                    "<{}{}>",
                    emote.name,
                    layers
                        .iter()
                        .map(|l| format!("+{}", l.name))
                        .collect::<String>()
                ),
                w => w.plain(text).unwrap_or_default().to_owned(),
            })
            .collect();
        assert_eq!(shown, ["hi", "<peepoHey+RainTime>", "there"]);
        // Only the last message of that user changes.
        assert!(matches!(channel.messages[0].words[..], [Word::Span { .. }]));
        assert!(matches!(channel.messages[2].words[..], [Word::Span { .. }]));
    }
}
