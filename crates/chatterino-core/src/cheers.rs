//! Cheermotes: `Cheer100` in a message with bits becomes an animated
//! badge-like image and the amount in the tier's color.
//!
//! Ported from `TwitchChannel::setCheerEmoteSets` and `cheerEmote`
//! (`providers/twitch/TwitchChannel.cpp`) and
//! `MessageBuilder::tryAppendCheermote`.

use std::cell::Cell;
use std::sync::Arc;

use chatterino_helix::CheermoteSet;
use chatterino_providers::{Emote, ImageSet, Provider};

use crate::Rgb;

/// `BASE_BADGE_SIZE`.
const IMAGE_SIZE: [f32; 2] = [18.0, 18.0];

/// One tier of a cheermote (`CheerEmote`).
#[derive(Debug, Clone, PartialEq)]
pub struct CheerTier {
    pub prefix: Box<str>,
    pub min_bits: i32,
    /// The color of the amount; `None` when Twitch sent none.
    pub color: Option<Rgb>,
    /// Drawn when emotes don't animate (`MessageElementFlag::BitsStatic`).
    pub still: Arc<Emote>,
    /// Drawn when they do (`BitsAnimated`).
    pub animated: Arc<Emote>,
}

/// A cheermote prefix and its tiers, biggest first (`CheerEmoteSet`).
#[derive(Debug, Clone, PartialEq)]
pub struct CheerSet {
    /// The prefix, e.g. `Cheer`.
    pub prefix: Box<str>,
    pub tiers: Vec<Arc<CheerTier>>,
}

/// A channel's cheermote sets, shared by its messages.
pub type CheerSets = Arc<Vec<CheerSet>>;

/// A cheermote in a message: `Cheer100` is tier `100` with amount `100`.
#[derive(Debug, Clone, PartialEq)]
pub struct Cheer {
    pub tier: Arc<CheerTier>,
    /// The number shown next to the image.
    pub amount: i32,
}

/// `setCheerEmoteSets`.
pub fn from_helix(sets: &[CheermoteSet]) -> CheerSets {
    let sets = sets
        .iter()
        .map(|set| {
            let mut tiers: Vec<Arc<CheerTier>> = set
                .tiers
                .iter()
                .map(|tier| {
                    let tooltip = format!("{}{}\nTwitch Cheer Emote", set.prefix, tier.id);
                    let emote = |images: &chatterino_helix::CheermoteImage| {
                        Arc::new(Emote {
                            name: "cheer emote".into(),
                            id: String::new(),
                            provider: Provider::Twitch,
                            images: ImageSet::from_urls(
                                [
                                    Some(images.url_1x.clone()),
                                    Some(images.url_2x.clone()),
                                    Some(images.url_4x.clone()),
                                ],
                                IMAGE_SIZE,
                            ),
                            zero_width: false,
                            tooltip: tooltip.clone(),
                            home_page: None,
                        })
                    };
                    Arc::new(CheerTier {
                        prefix: set.prefix.as_str().into(),
                        min_bits: i32::try_from(tier.min_bits).unwrap_or(i32::MAX),
                        color: chatterino_twitch::Color::parse_hex(&tier.color)
                            .map(|c| [c.r, c.g, c.b]),
                        still: emote(&tier.dark_static),
                        animated: emote(&tier.dark_animated),
                    })
                })
                .collect();
            // Sort cheermotes by cost.
            tiers.sort_by_key(|t| std::cmp::Reverse(t.min_bits));
            CheerSet {
                prefix: set.prefix.as_str().into(),
                tiers,
            }
        })
        .collect();
    Arc::new(sets)
}

/// The `^prefix([1-9][0-9]*)$` of a set's regex (case-insensitive): the
/// number after the prefix. 0 when it doesn't fit an `int` (`toInt`).
fn amount_after(prefix: &str, word: &str) -> Option<i32> {
    let head = word.get(..prefix.len())?;
    if !head.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let digits = &word[prefix.len()..];
    let mut chars = digits.chars();
    if !matches!(chars.next(), Some('1'..='9')) || !chars.all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(digits.parse().unwrap_or(0))
}

/// `TwitchChannel::cheerEmote`: the tier for `word`, if it is a cheermote,
/// with the amount it names.
fn find<'a>(sets: &'a [CheerSet], word: &str) -> Option<(&'a Arc<CheerTier>, i32)> {
    sets.iter().find_map(|set| {
        let amount = amount_after(&set.prefix, word)?;
        let tier = set.tiers.iter().find(|t| amount >= t.min_bits)?;
        Some((tier, amount))
    })
}

/// A message's cheermotes: what it can show, the bits it has to spend and
/// whether they stack (`TextState::bitsLeft`, `bitsStacked`).
pub struct CheerCtx<'a> {
    pub sets: &'a [CheerSet],
    /// The `bits` tag.
    pub bits: i32,
    /// `stackBits`: one image and the total for all cheermotes.
    pub stack: bool,
}

/// [`CheerCtx`] while the words of one message are read.
pub(crate) struct CheerRun<'a> {
    ctx: &'a CheerCtx<'a>,
    bits_left: Cell<i32>,
    stacked: Cell<bool>,
}

impl<'a> CheerRun<'a> {
    pub(crate) fn new(ctx: &'a CheerCtx<'a>) -> Self {
        Self {
            ctx,
            bits_left: Cell::new(ctx.bits),
            stacked: Cell::new(false),
        }
    }

    /// `MessageBuilder::tryAppendCheermote`: `Some(None)` for a cheermote
    /// that adds nothing (stacked into an earlier one), `Some(Some(_))`
    /// for one to show, `None` for a word that isn't a cheermote.
    pub(crate) fn word(&self, word: &str) -> Option<Option<Cheer>> {
        let left = self.bits_left.get();
        if left == 0 {
            return None;
        }
        let (mut tier, mut value) = find(self.ctx.sets, word)?;
        if self.ctx.stack {
            if self.stacked.replace(true) {
                return Some(None);
            }
            return Some(Some(Cheer {
                tier: tier.clone(),
                amount: left,
            }));
        }
        // A cheer bigger than what is left is cut down, as the C++ does:
        // the number loses what is left until it fits.
        while left < value {
            value -= left;
            let name = format!("{}{value}", tier.prefix);
            (tier, value) = find(self.ctx.sets, &name)?;
        }
        self.bits_left.set(left - value);
        Some(Some(Cheer {
            tier: tier.clone(),
            amount: value,
        }))
    }
}

#[cfg(test)]
mod tests {
    use chatterino_helix::{CheermoteImage, CheermoteTier};

    use super::*;

    fn sets() -> CheerSets {
        let tier = |id: &str, min_bits: i64, color: &str| CheermoteTier {
            id: id.into(),
            color: color.into(),
            min_bits,
            dark_animated: CheermoteImage::default(),
            dark_static: CheermoteImage::default(),
        };
        from_helix(&[CheermoteSet {
            prefix: "Cheer".into(),
            kind: "global_first_party".into(),
            tiers: vec![
                tier("1", 1, "#979797"),
                tier("100", 100, "#9c3ee8"),
                tier("10", 10, ""),
            ],
        }])
    }

    #[test]
    fn tiers_are_sorted_and_picked_by_amount() {
        let sets = sets();
        assert_eq!(
            sets[0].tiers.iter().map(|t| t.min_bits).collect::<Vec<_>>(),
            [100, 10, 1]
        );
        let (tier, amount) = find(&sets, "cheer250").unwrap();
        assert_eq!((tier.min_bits, amount), (100, 250));
        assert_eq!(tier.color, Some([0x9c, 0x3e, 0xe8]));
        assert_eq!(&*tier.still.tooltip, "Cheer100\nTwitch Cheer Emote");
        assert_eq!(find(&sets, "Cheer5").unwrap().0.min_bits, 1);
        assert_eq!(find(&sets, "Cheer10").unwrap().0.color, None);
        for not in [
            "Cheer",
            "Cheer0",
            "Cheer05",
            "Cheer1x",
            "xCheer1",
            "Cheer99999999999",
        ] {
            assert!(find(&sets, not).is_none(), "{not}");
        }
    }

    #[test]
    fn bits_are_spent_in_order() {
        let sets = sets();
        let ctx = CheerCtx {
            sets: &sets,
            bits: 150,
            stack: false,
        };
        let run = CheerRun::new(&ctx);
        let first = run.word("Cheer100").unwrap().unwrap();
        assert_eq!(first.amount, 100);
        // Only 50 left: Cheer100 -> Cheer50.
        let second = run.word("Cheer100").unwrap().unwrap();
        assert_eq!((second.amount, second.tier.min_bits), (50, 10));
        assert!(run.word("Cheer1").is_none());
        assert!(run.word("hello").is_none());
    }

    #[test]
    fn stacking_shows_one_cheer_with_the_total() {
        let sets = sets();
        let ctx = CheerCtx {
            sets: &sets,
            bits: 150,
            stack: true,
        };
        let run = CheerRun::new(&ctx);
        let first = run.word("Cheer100").unwrap().unwrap();
        assert_eq!(first.amount, 150);
        assert_eq!(run.word("Cheer50"), Some(None));
    }
}
