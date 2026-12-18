//! Technorino's experimental markdown parsing (`markdownParsing`, off by
//! default): `**bold**`, `__bold__`, `*italic*`, `_italic_`,
//! `~~strikethrough~~`, `` `code` `` and `[text](url)` links in chat
//! messages.
//!
//! Technorino lexes and parses the whole message (`messages/ast/`). This
//! works on whole words instead: markers must start or end a word, so
//! `snake_case_names` stay as they are and a styled word stays a compact
//! [`Word::Styled`] range of the message text. Unmatched markers are kept
//! as text, as in Technorino.

use crate::words::Word;

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const STRIKE: u8 = 4;
pub const CODE: u8 = 8;
/// Not a style: no space after the word, because punctuation that
/// followed the closing marker comes next (`*word*,`).
pub const NO_SPACE: u8 = 16;

/// Punctuation that may follow a closing marker.
const PUNCTUATION: [char; 7] = ['.', ',', '!', '?', ';', ':', ')'];

/// The markers, longest first, and the style each gives.
const MARKERS: [(&str, u8); 6] = [
    ("**", BOLD),
    ("__", BOLD),
    ("~~", STRIKE),
    ("*", ITALIC),
    ("_", ITALIC),
    ("`", CODE),
];

/// At most this many markers on each side of a word (`***x***`).
const MAX_MARKERS: usize = 3;

/// A plain word split into markers and the text between them.
struct Parsed {
    start: u32,
    end: u32,
    /// Leading markers, outermost first: (index in MARKERS, matched).
    lead: Vec<(usize, bool)>,
    /// Trailing markers, outermost first.
    trail: Vec<(usize, bool)>,
    /// Bytes of punctuation after the trailing markers.
    punct: u32,
}

impl Parsed {
    fn new(text: &str, start: u32, end: u32) -> Option<Self> {
        let word = text.get(start as usize..end as usize)?;
        let mut core = word;
        let mut lead = Vec::new();
        while lead.len() < MAX_MARKERS
            && let Some(i) = MARKERS.iter().position(|(m, _)| core.starts_with(m))
        {
            core = &core[MARKERS[i].0.len()..];
            lead.push((i, false));
        }
        let trimmed = core.trim_end_matches(PUNCTUATION);
        // Punctuation only counts after a closing marker.
        let punct = if MARKERS.iter().any(|(m, _)| trimmed.ends_with(m)) {
            core.len() - trimmed.len()
        } else {
            0
        };
        core = &core[..core.len() - punct];
        let mut trail = Vec::new();
        while trail.len() < MAX_MARKERS
            && let Some(i) = MARKERS.iter().position(|(m, _)| core.ends_with(m))
        {
            core = &core[..core.len() - MARKERS[i].0.len()];
            trail.push((i, false));
        }
        // A word of only markers is just text.
        if core.is_empty() || (lead.is_empty() && trail.is_empty()) {
            return None;
        }
        Some(Self {
            start,
            end,
            lead,
            trail,
            punct: punct as u32,
        })
    }
}

/// Styles the plain words of a message. `words` must not be merged yet:
/// each [`Word::Span`] is one word.
pub fn apply(text: &str, words: Vec<Word>) -> Vec<Word> {
    let mut parsed: Vec<Option<Parsed>> = words
        .iter()
        .map(|w| match w {
            Word::Span { start, end } => Parsed::new(text, *start, *end),
            _ => None,
        })
        .collect();
    if parsed.iter().all(Option::is_none) {
        return words;
    }

    // Match openers with closers of the same marker, innermost first.
    // (word, lead index, marker)
    let mut open: Vec<(usize, usize, usize)> = Vec::new();
    let mut styles = vec![0u8; words.len()];
    let mut ranges: Vec<(usize, usize, u8)> = Vec::new();
    let mut matched_leads: Vec<(usize, usize)> = Vec::new();
    for (w, p) in parsed.iter_mut().enumerate() {
        let Some(p) = p else {
            continue;
        };
        for (li, (marker, _)) in p.lead.iter().enumerate() {
            open.push((w, li, *marker));
        }
        // Trailing markers close from the innermost (the last parsed).
        for ti in (0..p.trail.len()).rev() {
            let marker = p.trail[ti].0;
            let Some(pos) = open
                .iter()
                .rposition(|&(_, _, m)| MARKERS[m].0 == MARKERS[marker].0)
            else {
                continue;
            };
            // Openers inside the pair that never closed (`**a _b c**`)
            // stay as text.
            open.truncate(pos + 1);
            let (ow, oli, _) = open.pop().unwrap_or_default();
            p.trail[ti].1 = true;
            ranges.push((ow, w, MARKERS[marker].1));
            matched_leads.push((ow, oli));
        }
    }
    for (w, li) in matched_leads {
        if let Some(p) = &mut parsed[w] {
            p.lead[li].1 = true;
        }
    }
    for (from, to, style) in ranges {
        for s in &mut styles[from..=to] {
            *s |= style;
        }
    }

    let mut out = Vec::with_capacity(words.len());
    for ((word, parsed), style) in words.into_iter().zip(parsed).zip(styles) {
        let Some(p) = parsed else {
            // A word without markers inside a styled range.
            match word {
                Word::Span { start, end } if style != 0 => {
                    out.push(Word::Styled { start, end, style });
                }
                word => out.push(word),
            }
            continue;
        };
        // Drop matched markers from the outside in; an unmatched one
        // stays, with everything inside it.
        let mut start = p.start;
        for (marker, matched) in &p.lead {
            if !matched {
                break;
            }
            start += MARKERS[*marker].0.len() as u32;
        }
        let punct_start = p.end - p.punct;
        let mut end = punct_start;
        let mut closed = false;
        for (marker, matched) in &p.trail {
            if !matched {
                break;
            }
            closed = true;
            end -= MARKERS[*marker].0.len() as u32;
        }
        if style == 0 && start == p.start && end == punct_start {
            out.push(word);
        } else if p.punct > 0 && closed {
            out.push(Word::Styled {
                start,
                end,
                style: style | NO_SPACE,
            });
            out.push(Word::Span {
                start: punct_start,
                end: p.end,
            });
        } else {
            // Unclosed: the markers and punctuation after it stay.
            let end = if closed { end } else { p.end };
            out.push(Word::Styled { start, end, style });
        }
    }
    out
}

/// Characters that are markdown tokens in Technorino's lexer; link text
/// and URLs can't contain them.
const TOKENS: [char; 8] = ['*', '_', '~', '`', '[', ']', '(', ')'];

/// A `[text](url)` link (`matchLink`) in a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownLink {
    /// Char index of the `[`.
    pub start: usize,
    /// Char index just after the `)`.
    pub end: usize,
    pub text: String,
    /// The URL to open, as `MessageBuilder::addLink` makes it.
    pub url: String,
    /// Punctuation the link parser left off the URL (`x.com.`), shown
    /// after the text as in `addLink`.
    pub suffix: String,
}

/// The `[text](url)` links in `text`, in order. Like Technorino, the text
/// and URL are one or more characters without markdown tokens, and the URL
/// must be a link (`linkparser::parse`); otherwise it stays as text.
pub fn links(text: &str) -> Vec<MarkdownLink> {
    let chars: Vec<char> = text.chars().collect();
    let plain_run = |from: usize| {
        let len = chars[from..]
            .iter()
            .take_while(|c| !TOKENS.contains(c))
            .count();
        (len > 0).then_some(from + len)
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        // `matchCode` comes before `matchLink`: a code span shows its
        // content as it is.
        if chars[i] == '`'
            && chars.get(i + 1).is_some_and(|c| !TOKENS.contains(c))
            && let Some(close) = chars[i + 1..].iter().position(|&c| c == '`')
        {
            i += close + 2;
            continue;
        }
        if chars[i] != '[' {
            i += 1;
            continue;
        }
        let found = (|| {
            let text_end = plain_run(i + 1)?;
            if chars.get(text_end) != Some(&']') || chars.get(text_end + 1) != Some(&'(') {
                return None;
            }
            let url_end = plain_run(text_end + 2)?;
            if chars.get(url_end) != Some(&')') {
                return None;
            }
            let label: String = chars[i + 1..text_end].iter().collect();
            if label.trim().is_empty() {
                return None;
            }
            let url: String = chars[text_end + 2..url_end].iter().collect();
            let link = crate::links::Link::from_word(&url).filter(|l| l.prefix.is_empty())?;
            Some(MarkdownLink {
                start: i,
                end: url_end + 1,
                text: label,
                url: link.url,
                suffix: link.suffix,
            })
        })();
        match found {
            Some(link) => {
                i = link.end;
                out.push(link);
            }
            None => i += 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_follow_technorino_rules() {
        let found = |text: &str| -> Vec<(usize, usize, String, String)> {
            links(text)
                .into_iter()
                .map(|l| (l.start, l.end, l.text, l.url))
                .collect()
        };
        assert_eq!(
            found("a [b c](x.com) d"),
            [(2, 14, "b c".to_owned(), "http://x.com".to_owned())]
        );
        // Tokens inside, empty parts, blank text, or no link: text.
        assert!(found("[a_b](x.com)").is_empty());
        assert!(found("[](x.com) [a]() [ ](x.com)").is_empty());
        assert!(found("[a](nolink) [a] (x.com)").is_empty());
        assert!(found("[a](https://x.com/a_b)").is_empty());
        // Code spans stay as they are; the tick must touch a plain char.
        assert!(found("`code [a](x.com) code`").is_empty());
        assert_eq!(found("`[a](x.com)`").len(), 1);
        // Punctuation the link parser drops comes after the text.
        assert_eq!(links("[a](x.com.)")[0].suffix, ".");
        // A failed `[` doesn't hide a later link; non-ASCII text works.
        assert_eq!(found("[[é](x.com)")[0].2, "é");
    }

    fn styled(text: &str) -> Vec<(String, u8)> {
        let mut words = Vec::new();
        let mut at = 0;
        for w in text.split(' ') {
            words.push(Word::Span {
                start: at as u32,
                end: (at + w.len()) as u32,
            });
            at += w.len() + 1;
        }
        apply(text, words)
            .iter()
            .map(|w| match w {
                Word::Span { start, end } => (text[*start as usize..*end as usize].to_owned(), 0),
                Word::Styled { start, end, style } => {
                    (text[*start as usize..*end as usize].to_owned(), *style)
                }
                _ => unreachable!(),
            })
            .collect()
    }

    fn s(word: &str, style: u8) -> (String, u8) {
        (word.to_owned(), style)
    }

    #[test]
    fn markers_style_the_words_between_them() {
        assert_eq!(
            styled("a **bold** b"),
            [s("a", 0), s("bold", BOLD), s("b", 0)]
        );
        assert_eq!(
            styled("*two words* ~~gone~~ `x`"),
            [
                s("two", ITALIC),
                s("words", ITALIC),
                s("gone", STRIKE),
                s("x", CODE)
            ]
        );
        assert_eq!(
            styled("**a b c**"),
            [s("a", BOLD), s("b", BOLD), s("c", BOLD)]
        );
        assert_eq!(
            styled("*it*, **b**!"),
            [
                s("it", ITALIC | NO_SPACE),
                s(",", 0),
                s("b", BOLD | NO_SPACE),
                s("!", 0)
            ]
        );
        assert_eq!(
            styled("***both*** __b__ _i_"),
            [s("both", BOLD | ITALIC), s("b", BOLD), s("i", ITALIC)]
        );
        assert_eq!(
            styled("**bold *and italic* text**"),
            [
                s("bold", BOLD),
                s("and", BOLD | ITALIC),
                s("italic", BOLD | ITALIC),
                s("text", BOLD)
            ]
        );
    }

    #[test]
    fn unmatched_and_inner_markers_stay_text() {
        assert_eq!(styled("snake_case_name"), [s("snake_case_name", 0)]);
        assert_eq!(styled("**open only"), [s("**open", 0), s("only", 0)]);
        assert_eq!(
            styled("2 * 3 * 4"),
            [s("2", 0), s("*", 0), s("3", 0), s("*", 0), s("4", 0)]
        );
        assert_eq!(styled("close** only"), [s("close**", 0), s("only", 0)]);
        assert_eq!(styled("hi!** x"), [s("hi!**", 0), s("x", 0)]);
        // Crossed markers: openers inside a closed pair stay text.
        assert_eq!(
            styled("**a *b** c*"),
            [s("a", BOLD), s("*b", BOLD), s("c*", 0)]
        );
        assert_eq!(
            styled("**a _b c**"),
            [s("a", BOLD), s("_b", BOLD), s("c", BOLD)]
        );
    }
}
