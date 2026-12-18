//! Finding links in message words.
//!
//! Ported from `src/common/LinkParser.cpp` and `MessageBuilder::addLink`.
//! Not a regex, like the C++: a word is a link if it has an optional
//! `http://` or `https://`, a host that is an IPv4 address or ends in a
//! known top-level domain (`resources/tlds.txt`), and an optional port,
//! path, query or fragment. Punctuation around the link is kept out of it,
//! as in GitHub's autolinks.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::OnceLock;

/// The top-level domains Chatterino accepts, from its resources.
const TLDS: &str = include_str!("../../../resources/tlds.txt");

fn tlds() -> &'static HashSet<String> {
    static SET: OnceLock<HashSet<String>> = OnceLock::new();
    SET.get_or_init(|| {
        TLDS.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_lowercase)
            .collect()
    })
}

/// A link found in a word: byte ranges into the word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    /// `http://`, `https://` or empty.
    pub protocol: Range<usize>,
    pub host: Range<usize>,
    /// Port, path, query and fragment; may be empty.
    pub rest: Range<usize>,
    /// The whole link, without surrounding punctuation.
    pub link: Range<usize>,
}

/// A link ready to show: `LinkElement`'s texts and URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Text before the link in the same word, e.g. `(`.
    pub prefix: String,
    /// The link with its host lowercased (the `linkLowercase` setting, on
    /// by default).
    pub lowercase: String,
    /// The link as it was written.
    pub original: String,
    /// The URL to open, with `http://` added when it had no protocol.
    pub url: String,
    /// Text after the link in the same word, e.g. `),`.
    pub suffix: String,
}

impl Link {
    /// `MessageBuilder::addLink`.
    pub fn from_word(word: &str) -> Option<Self> {
        let p = parse(word)?;
        let original = word[p.link.clone()].to_owned();
        let url = if p.protocol.is_empty() {
            format!("http://{original}")
        } else {
            original.clone()
        };
        let lowercase = format!(
            "{}{}{}",
            &word[p.protocol.clone()],
            word[p.host.clone()].to_lowercase(),
            &word[p.rest.clone()]
        );
        Some(Self {
            prefix: word[..p.link.start].to_owned(),
            lowercase,
            original,
            url,
            suffix: word[p.link.end..].to_owned(),
        })
    }
}

/// `linkparser::parse`: finds a link in `source`, a single word.
pub fn parse(source: &str) -> Option<Parsed> {
    // Every link has a dot in its host; most words have none.
    if !source.as_bytes().contains(&b'.') {
        return None;
    }
    let link = strip(source);
    let mut remaining = link.clone();
    let mut protocol = link.start..link.start;

    // http:// or https://, any case.
    let rem = &source[remaining.clone()];
    if rem.len() > 4 + 3 && rem.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("http")) {
        let mut with_proto = remaining.start + 4;
        if matches!(source.as_bytes()[with_proto], b's' | b'S') {
            with_proto += 1;
        }
        if source[with_proto..remaining.end].starts_with("://") {
            remaining.start = with_proto + 3;
            protocol = link.start..remaining.start;
        }
    }

    // The host, e.g. `a.b.c.com`.
    let mut host = remaining.clone();
    let mut rest = remaining.end..remaining.end;
    let mut last_was_dot = true;
    let mut last_dot: Option<usize> = None;
    let mut dots = 0;
    for (i, c) in source[remaining.clone()].char_indices() {
        let at = remaining.start + i;
        if c == '.' {
            if last_was_dot {
                return None;
            }
            last_dot = Some(at);
            last_was_dot = true;
            dots += 1;
        } else {
            last_was_dot = false;
        }
        if c == ':' {
            host = remaining.start..at;
            rest = at..remaining.end;
            if !starts_with_port(&source[at + 1..remaining.end]) {
                return None;
            }
            break;
        }
        // Anything goes in the path, query and fragment.
        if matches!(c, '/' | '?' | '#') {
            host = remaining.start..at;
            rest = at..remaining.end;
            break;
        }
        if !is_valid_domain_char(c) {
            return None;
        }
    }
    let last_dot = last_dot.filter(|d| *d > remaining.start)?;
    if last_was_dot {
        return None;
    }

    let host_str = &source[host.clone()];
    let tld = &source[last_dot + 1..host.end];
    if !((dots == 3 && is_valid_ipv4(host_str)) || tlds().contains(&tld.to_lowercase())) {
        return None;
    }

    // Count parentheses in the rest, if characters were stripped off the
    // end: `(a.com/(foo))` links `a.com/(foo)`.
    let mut link = link;
    if link.end != source.len() && !rest.is_empty() {
        let mut nesting = 0usize;
        let mut last_close = link.end;
        for (i, c) in source[rest.start..].char_indices() {
            if c == '(' {
                nesting += 1;
            } else if nesting != 0 && c == ')' {
                nesting -= 1;
                if nesting == 0 {
                    last_close = rest.start + i + 1;
                }
            }
        }
        link.end = link.end.max(last_close);
        rest.end = rest.end.max(last_close);
    }
    Some(Parsed {
        protocol,
        host,
        rest,
        link,
    })
}

/// Drops `<*_~(` from the start and `>?!.,:*~)` from the end.
fn strip(source: &str) -> Range<usize> {
    let trimmed_start = source.trim_start_matches(['<', '*', '_', '~', '(']);
    let start = source.len() - trimmed_start.len();
    let trimmed = trimmed_start.trim_end_matches(['>', '?', '!', '.', ',', ':', '*', '~', ')']);
    start..start + trimmed.len()
}

/// `0-9`, `A-Z`, `a-z`, `-`, `_`, `.`, and anything outside ASCII.
fn is_valid_domain_char(c: char) -> bool {
    !c.is_ascii() || c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
}

/// A port: up to five digits, then the end or `/`, `?` or `#`.
fn starts_with_port(s: &str) -> bool {
    for (i, c) in s.chars().take(5).enumerate() {
        if i >= 1 && matches!(c, '/' | '?' | '#') {
            return true;
        }
        if !c.is_numeric() {
            return false;
        }
    }
    true
}

fn is_valid_ipv4(host: &str) -> bool {
    let mut value = 0u32;
    let mut octet = 0;
    let mut digits = 0;
    let mut last_was_dot = true;
    for c in host.chars() {
        if c == '.' {
            if last_was_dot || octet == 3 {
                return false;
            }
            last_was_dot = true;
            octet += 1;
            value = 0;
            digits = 0;
            continue;
        }
        last_was_dot = false;
        let Some(d) = c.to_digit(10).filter(|_| c.is_ascii_digit()) else {
            return false;
        };
        value = value * 10 + d;
        digits += 1;
        if value >= 256 || digits > 3 {
            return false;
        }
    }
    octet == 3 && !last_was_dot
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from tests/src/LinkParser.cpp.
    const PREFIXES: [&str; 10] = ["", "_", "__", "<", "<<", "<_<", "(((", "<*_~(", "**", "~~"];
    const SUFFIXES: [&str; 18] = [
        "", ">", "?", "!", ".", ",", ":", "*", "~", ">>", "?!.", "~~,*!?", "**", ").", "),", ",)",
        ")),.", ")?",
    ];

    fn check(protocol: &str, host: &str, rest: &str) {
        let link = format!("{protocol}{host}{rest}");
        for prefix in PREFIXES {
            for suffix in SUFFIXES {
                let input = format!("{prefix}{link}{suffix}");
                let p = parse(&input).unwrap_or_else(|| panic!("{input}"));
                assert_eq!(&input[p.link.clone()], link, "{input}");
                assert_eq!(&input[p.protocol.clone()], protocol, "{input}");
                assert_eq!(&input[p.host.clone()], host, "{input}");
                assert_eq!(&input[p.rest.clone()], rest, "{input}");
                assert_eq!(&input[..p.link.start], prefix, "{input}");
                assert_eq!(&input[p.link.end..], suffix, "{input}");
            }
        }
    }

    #[test]
    fn parses_domain_links() {
        for (protocol, host, rest) in [
            ("https://", "chatterino.com", ""),
            ("http://", "chatterino.com", ""),
            ("", "chatterino.com", ""),
            ("", "wiki.chatterino.com", ""),
            ("https://", "wiki.chatterino.com", ""),
            ("http://", "chatterino.co.uk", ""),
            ("http://", "a.io", ""),
            ("", "chatterino.com", ":80"),
            ("", "wiki.chatterino.com", ":80"),
            ("", "wiki.chatterino.com", ":80/foo/bar"),
            ("", "wiki.chatterino.com", ":80?foo"),
            ("", "wiki.chatterino.com", ":80#foo"),
            ("", "wiki.chatterino.com", "/:80?foo/bar"),
            ("", "wiki.chatterino.com", "/127.0.0.1"),
            ("", "a.b.c.chatterino.com", ""),
            ("https://", "a.b.c.chatterino.com", "/foo"),
            ("http://", "chatterino.com", "?foo"),
            ("http://", "xd.chatterino.com", "/#?foo"),
            ("", "chatterino.com", "#foo"),
            ("", "1.com", ""),
            ("", "127.0.0.1.com", ""),
            ("https://", "127.0.0.1.com", ""),
            ("https://", "http.cat", "/200"),
            ("https://", "http.cat", ""),
            ("", "http.cat", ":8080"),
            ("", "http.cat", ""),
            ("", "https.cat", ""),
            ("", "httpsd.cat", ""),
            ("", "http.cat", "/200"),
            ("", "http.cat", "/200()"),
            ("", "a.com", "?()"),
            ("", "a.com", "#()"),
            ("", "a.com", "/__my_user__"),
            ("", "a.b.c.-._.1.com", ""),
            ("", "0123456789.com", ""),
            ("", "ABCDEFGHIJKLMNOPQRSTUVWXYZ.com", ""),
            ("", "abcdefghijklmnopqrstuvwxyz.com", ""),
            ("", "example.com", "/foo(bar)"),
            ("", "example.com", "/foo((bar))"),
            ("", "example.com", "/(f)(o)(o)(b)(a)r"),
            ("", "example.com", "/foobar()()"),
            ("", "example.com", "/foobar()(())baz"),
            ("", "example.com", "/(foo)"),
            ("", "example.com", "/()"),
            ("", "köln.de", ""),
            ("", "ü.com", ""),
            ("", "─.com", ""),
            ("HtTpS://", "127.0.0.1.CoM", ""),
            ("HTTP://", "XD.CHATTERINO.COM", "/#?FOO"),
            ("HTTPS://", "wikI.chatterino.com", ""),
            ("", "chatterino.Org", "#foo"),
            ("", "CHATTERINO.com", ""),
        ] {
            check(protocol, host, rest);
        }
    }

    #[test]
    fn parses_ipv4_links() {
        for (protocol, host, rest) in [
            ("https://", "127.0.0.1", ""),
            ("http://", "127.0.0.1", ""),
            ("", "127.0.0.1", ""),
            ("", "127.0.0.1", ":8080"),
            ("", "255.255.255.255", ""),
            ("", "0.0.0.0", ""),
            ("", "1.1.1.1", ""),
            ("", "001.001.01.1", ""),
            ("", "123.246.87.0", ""),
            ("", "196.168.4.2", "/foo"),
            ("", "196.168.4.2", "?foo"),
            ("http://", "196.168.4.0", "#foo"),
            ("", "196.168.4.0", "/?#foo"),
            ("", "196.168.4.0", "#?/foo"),
            ("HTTP://", "196.168.4.0", "#Foo"),
            ("HTTPS://", "196.168.4.0", "#Foo"),
            ("htTp://", "127.0.0.1", ""),
            ("httpS://", "127.0.0.1", ""),
        ] {
            check(protocol, host, rest);
        }
    }

    #[test]
    fn rejects_invalid_links() {
        for input in [
            "196.162.a.1",
            "number digits",
            "٠.٠.٠.٠",
            "https://127.0.0.",
            "http://127.0.01",
            "127.0.0000.1",
            "1.",
            ".127.0.0.1",
            "1.2",
            "1",
            "1.2.3",
            "htt://256.255.255.255",
            "aliens://256.255.255.255",
            "256.255.255.255",
            "http://256.255.255.255",
            "255.256.255.255",
            "255.255.256.255",
            "255.255.255.256",
            ":127.0.0.1",
            ">1.2.3.4",
            "?196.162.8.1",
            "!196.162.8.1",
            ".196.162.8.1",
            ",196.162.8.1",
            ":196.162.8.1",
            "+196.162.8.1",
            "196.162.8.1<",
            "196.162.8.1(())",
            "196.162.8.1(",
            "196.162.8.1(!",
            "127.1.1;.com",
            "127.0.-.1",
            "127...",
            "1.1.1.",
            "1.1.1.:80",
            "h://foo.com",
            "spotify:1234",
            "ftp://chatterino.com",
            "ftps://chatterino.com",
            "spotify://chatterino.com",
            "httpsx://chatterino.com",
            "https:chatterino.com",
            "https:/chatterino.com",
            "http:/chatterino.com",
            "htp://chatterino.com",
            "/chatterino.com",
            "word",
            ".",
            "/",
            "#",
            ":",
            "?",
            "a",
            "://chatterino.com",
            "//chatterino.com",
            "http://pn.",
            "http://pn./",
            "https://pn./",
            "pn./",
            "pn.",
            "pn.:80",
            "pn./foo",
            "pn.#foo",
            "pn.?foo",
            "http/chatterino.com",
            "http/wiki.chatterino.com",
            "http:cat.com",
            "https:cat.com",
            "http:/cat.com",
            "http:/cat.com",
            "https:/cat.com",
            "chatterino.com-",
            "<<>>",
            ">><<",
            "a.com>><<",
            "~~a.com()",
            "https://chatterino.com><https://chatterino.com",
            "<https://chatterino.com><https://chatterino.com>",
            "chatterino.com><chatterino.com",
            "https://chatterino.com><chatterino.com",
            "<chatterino.com><chatterino.com>",
            "<https://chatterino.com><chatterino.com>",
            "info@example.com",
            "user:pass@example.com",
            ":.com",
            "a:.com",
            "1:.com",
            "[a].com",
            "`a`.com",
            "{a}.com",
            "a.com:pass@example.com",
            "@@@.com",
            "%%%.com",
            "*.com",
            "example.com(foo)",
            "example.com()",
        ] {
            assert_eq!(parse(input), None, "{input}");
        }
    }

    #[test]
    fn builds_link_texts() {
        let l = Link::from_word("(HTTPS://GitHub.COM/Chatterino),").unwrap();
        assert_eq!(l.prefix, "(");
        assert_eq!(l.original, "HTTPS://GitHub.COM/Chatterino");
        assert_eq!(l.lowercase, "HTTPS://github.com/Chatterino");
        assert_eq!(l.url, "HTTPS://GitHub.COM/Chatterino");
        assert_eq!(l.suffix, "),");
        let l = Link::from_word("twitch.tv/forsen").unwrap();
        assert_eq!(l.url, "http://twitch.tv/forsen");
        assert_eq!(l.prefix, "");
        assert_eq!(l.suffix, "");
    }
}
