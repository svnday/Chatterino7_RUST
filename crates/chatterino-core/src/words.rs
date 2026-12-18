//! Splitting message text into words and emotes.
//!
//! Ported from `MessageBuilder::addWords`, `tokenizeWords`,
//! `MessageBuilder::tryAppendEmote` and `parseEmote` in
//! `src/messages/MessageBuilder.cpp`.

use std::sync::Arc;

use chatterino_providers::{Emote, EmoteMap};
use chatterino_twitch::EmoteRange;

use crate::links::Link;

/// One piece of a message's text.
#[derive(Debug, Clone, PartialEq)]
pub enum Word {
    /// Plain text, followed by a space.
    Text(String),
    Emote {
        emote: Arc<Emote>,
        /// Zero-width emotes drawn on top, in order (`LayeredEmoteElement`).
        layers: Vec<Arc<Emote>>,
        /// Twitch emotes can touch the next word, e.g. `Kappa123`.
        trailing_space: bool,
    },
    /// A link, with any punctuation around it in the same word
    /// (`LinkElement` between two `TextElement`s).
    Link(Link),
    /// A username (`MentionElement`): drawn in the user's color when
    /// `colorUsernames` is on and known, bold when `boldUsernames` is on;
    /// clicking opens the user's card.
    Mention {
        text: String,
        login: String,
        color: Option<crate::Rgb>,
        /// Without a user color: the message text color instead of the
        /// system color.
        text_fallback: bool,
        trailing_space: bool,
    },
    /// A bold, colored text button, e.g. AutoMod's "Allow" and "Deny".
    Button {
        text: String,
        color: crate::Rgb,
        action: WordAction,
    },
    /// `LinebreakElement`.
    LineBreak,
    /// `#channel` (`MessageElementFlag::ChannelName`), shown only where
    /// messages from several channels meet, like `/automod`.
    ChannelName(String),
    /// A `TimestampElement` inside the message.
    Timestamp(chrono::DateTime<chrono::Local>),
}

/// What a [`Word::Button`] does (`Link::AutoModAllow` and friends).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WordAction {
    AutoModAllow(String),
    AutoModDeny(String),
}

/// FrankerFaceZ, BetterTTV and 7TV emotes of one scope (a channel, or
/// global). Cheap to clone.
#[derive(Debug, Clone, Default)]
pub struct EmoteSets {
    pub ffz: Arc<EmoteMap>,
    pub bttv: Arc<EmoteMap>,
    pub seventv: Arc<EmoteMap>,
}

impl EmoteSets {
    /// FFZ, then BTTV, then 7TV, as in `parseEmote`.
    pub fn get(&self, name: &str) -> Option<&Arc<Emote>> {
        self.ffz
            .get(name)
            .or_else(|| self.bttv.get(name))
            .or_else(|| self.seventv.get(name))
    }
}

/// Channel emotes win over global ones (`parseEmote`).
pub fn find_emote<'a>(
    name: &str,
    channel: &'a EmoteSets,
    global: &'a EmoteSets,
) -> Option<&'a Arc<Emote>> {
    channel.get(name).or_else(|| global.get(name))
}

/// Splits `text` into words, replacing Twitch emotes (by position, from the
/// `emotes` tag) and third-party emotes (by name).
pub fn split(
    text: &str,
    twitch_emotes: &[EmoteRange],
    channel: &EmoteSets,
    global: &EmoteSets,
) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let byte_at = |i: usize| chars.get(i).map_or(text.len(), |(b, _)| *b);

    // Ranges must be in order, inside the text, and not overlap.
    let mut specials = Vec::new();
    let mut next_free = 0;
    for range in twitch_emotes {
        if range.start >= next_free && range.end < chars.len() {
            specials.push(range);
            next_free = range.end + 1;
        }
    }
    let mut specials = specials.into_iter().peekable();

    let mut word_begin: Option<usize> = None;
    let push_text = |words: &mut Vec<Word>, from: usize, to: usize| {
        add_text_with_emoji(words, &text[byte_at(from)..byte_at(to)], channel, global);
    };
    let mut current = 0;
    while current < chars.len() {
        let special = specials.next_if(|r| r.start == current);
        let is_space = chars[current].1 == ' ';
        if (special.is_some() || is_space)
            && let Some(begin) = word_begin.take()
        {
            push_text(&mut words, begin, current);
        }
        if let Some(range) = special {
            let name = &text[byte_at(range.start)..byte_at(range.end + 1)];
            current = range.end + 1;
            let trailing_space = current == chars.len() || chars[current].1 == ' ';
            words.push(Word::Emote {
                emote: Arc::new(chatterino_providers::twitch::emote(&range.id, name)),
                layers: Vec::new(),
                trailing_space,
            });
            continue;
        }
        if !is_space && word_begin.is_none() {
            word_begin = Some(current);
        }
        current += 1;
    }
    if let Some(begin) = word_begin {
        push_text(&mut words, begin, chars.len());
    }
    words
}

/// `tokenizeWordsWithEmoji`: emojis in a word become emote words, the text
/// between them goes through [`add_text_or_emote`].
fn add_text_with_emoji(words: &mut Vec<Word>, word: &str, channel: &EmoteSets, global: &EmoteSets) {
    for piece in crate::emoji::emojis().parse(word) {
        match piece {
            crate::emoji::Piece::Text(text) => add_text_or_emote(words, text, channel, global),
            crate::emoji::Piece::Emoji(emote) => words.push(Word::Emote {
                emote,
                layers: Vec::new(),
                trailing_space: true,
            }),
        }
    }
}

/// `MessageBuilder::addTextOrEmote` without cheermotes (yet): a
/// third-party emote if the word names one, else a link, else text. A
/// zero-width emote right after another emote is layered on top of it.
fn add_text_or_emote(words: &mut Vec<Word>, word: &str, channel: &EmoteSets, global: &EmoteSets) {
    let Some(emote) = find_emote(word, channel, global) else {
        words.push(text_or_link(word));
        return;
    };
    if emote.zero_width
        && let Some(Word::Emote { layers, .. }) = words.last_mut()
    {
        layers.push(emote.clone());
        return;
    }
    words.push(Word::Emote {
        emote: emote.clone(),
        layers: Vec::new(),
        trailing_space: true,
    });
}

/// A link if the word has one, else text.
pub fn text_or_link(word: &str) -> Word {
    match Link::from_word(word) {
        Some(link) => Word::Link(link),
        None => Word::Text(word.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chatterino_providers::{ImageSet, Provider};

    fn emote(provider: Provider, name: &str, zero_width: bool) -> Arc<Emote> {
        Arc::new(Emote {
            name: name.into(),
            id: name.into(),
            provider,
            images: ImageSet::from_urls([None, None, None], [28.0, 28.0]),
            zero_width,
            tooltip: String::new(),
            home_page: None,
        })
    }

    fn sets(provider: Provider, names: &[(&str, bool)]) -> Arc<EmoteMap> {
        Arc::new(
            names
                .iter()
                .map(|(n, z)| ((*n).to_owned(), emote(provider, n, *z)))
                .collect(),
        )
    }

    fn describe(words: &[Word]) -> Vec<String> {
        words
            .iter()
            .map(|w| match w {
                Word::Text(t) => t.clone(),
                Word::Emote {
                    emote,
                    layers,
                    trailing_space,
                } => {
                    let mut s = format!("<{}:{:?}", emote.name, emote.provider);
                    for l in layers {
                        s += &format!("+{}", l.name);
                    }
                    if !trailing_space {
                        s += " nospace";
                    }
                    s + ">"
                }
                Word::Link(l) => format!("[{}|{}|{}]", l.prefix, l.url, l.suffix),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn splits_twitch_emotes_by_position() {
        let none = EmoteSets::default();
        let ranges = EmoteRange::parse_list("25:0-4,12-16/1902:6-10");
        let words = split("Kappa Keepo Kappa  hi", &ranges, &none, &none);
        assert_eq!(
            describe(&words),
            ["<Kappa:Twitch>", "<Keepo:Twitch>", "<Kappa:Twitch>", "hi"]
        );
        // Positions count characters, not bytes.
        let ranges = EmoteRange::parse_list("25:3-7");
        let words = split("日本 Kappa123", &ranges, &none, &none);
        assert_eq!(describe(&words), ["日本", "<Kappa:Twitch nospace>", "123"]);
    }

    #[test]
    fn splits_emojis_out_of_words() {
        let none = EmoteSets::default();
        let words = split("hi😀there", &[], &none, &none);
        assert_eq!(describe(&words), ["hi", "<😀:Emoji>", "there"]);
    }

    #[test]
    fn ignores_bad_ranges() {
        let none = EmoteSets::default();
        let ranges = EmoteRange::parse_list("25:0-4,2-6,10-40");
        let words = split("Kappa Kappa", &ranges, &none, &none);
        assert_eq!(describe(&words), ["<Kappa:Twitch>", "Kappa"]);
    }

    #[test]
    fn finds_channel_emotes_before_global_ones() {
        let channel = EmoteSets {
            bttv: sets(Provider::Bttv, &[("OkayChamp", false)]),
            seventv: sets(Provider::SevenTv, &[("catJAM", false)]),
            ..EmoteSets::default()
        };
        let mut global = EmoteSets {
            seventv: sets(
                Provider::SevenTv,
                &[("OkayChamp", false), ("RainTime", true)],
            ),
            ..EmoteSets::default()
        };
        global.ffz = sets(Provider::Ffz, &[("catJAM", false)]);
        let words = split(
            "OkayChamp catJAM RainTime RainTime hi RainTime",
            &[],
            &channel,
            &global,
        );
        let d = describe(&words);
        // Channel BTTV beats global 7TV.
        assert_eq!(d[0], "<OkayChamp:Bttv>");
        // catJAM: channel 7TV beats global FFZ.
        assert_eq!(d[1], "<catJAM:SevenTv+RainTime+RainTime>");
        assert_eq!(d[2], "hi");
        // A zero-width emote with nothing to sit on stands alone.
        assert_eq!(d[3], "<RainTime:SevenTv>");
    }

    #[test]
    fn finds_links_after_emotes() {
        let none = EmoteSets::default();
        let channel = EmoteSets {
            bttv: sets(Provider::Bttv, &[("chatterino.com", false)]),
            ..EmoteSets::default()
        };
        let words = split(
            "see (forsen.tv/x), chatterino.com nope.",
            &[],
            &channel,
            &none,
        );
        assert_eq!(
            describe(&words),
            [
                "see",
                "[(|http://forsen.tv/x|),]",
                "<chatterino.com:Bttv>",
                "nope."
            ]
        );
    }
}
