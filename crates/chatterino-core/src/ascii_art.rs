//! `messages/AsciiArt.cpp`: telling ASCII art apart from chat, so it can
//! wrap at the width Twitch's desktop chat has (`wrapAsciiArt`).

use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_segmentation::UnicodeSegmentation;

/// `MIN_ART_GRAPHEMES`.
const MIN_ART_GRAPHEMES: usize = 40;

/// `ASCII_ART_WIDTH`: what art wraps at, before margins and scale.
pub const ASCII_ART_WIDTH: f32 = 300.0;

/// `isArtCodePoint`: other and modifier symbols (Braille, box drawing,
/// blocks, ...).
fn is_art(c: char) -> bool {
    matches!(
        get_general_category(c),
        GeneralCategory::OtherSymbol | GeneralCategory::ModifierSymbol
    )
}

/// `isAsciiArt`: at least 40 graphemes that have an art code point.
pub fn is_ascii_art(text: &str) -> bool {
    text.graphemes(true)
        .filter(|g| g.chars().any(is_art))
        .take(MIN_ART_GRAPHEMES)
        .count()
        >= MIN_ART_GRAPHEMES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn braille_art_is_art_and_chat_is_not() {
        assert!(is_ascii_art(&"⣿⣿⣿⣿⡿⠿⠛⠋ ".repeat(6)));
        assert!(!is_ascii_art("hello there, this is a long normal message"));
        assert!(!is_ascii_art(&"⣿".repeat(39)));
        assert!(is_ascii_art(&"⣿".repeat(40)));
    }
}
