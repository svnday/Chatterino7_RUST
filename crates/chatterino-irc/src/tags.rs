//! IRCv3 message tags (`@key=value;key2=value2`).

use std::fmt;

/// The tags of a message, in the order they were received.
///
/// Values are stored unescaped. A tag without a value (`@flag`) is stored
/// with an empty string value, matching how Twitch treats it.
///
/// A chat line carries around sixteen tags and every line is parsed, so
/// they share one string instead of owning two each.
#[derive(Clone, Default)]
pub struct Tags {
    /// Every key and unescaped value, one after another.
    text: String,
    entries: Vec<Entry>,
}

/// Where one tag is in [`Tags::text`]: its value follows its key.
#[derive(Clone, Copy)]
struct Entry {
    start: usize,
    key_len: usize,
    end: usize,
}

impl Tags {
    /// Parses the raw tag section, without its leading `@`.
    pub fn parse(raw: &str) -> Self {
        let bytes = raw.as_bytes();
        let mut tags = Self {
            // Unescaping never makes a value longer.
            text: String::with_capacity(raw.len()),
            entries: Vec::with_capacity(bytes.iter().filter(|b| **b == b';').count() + 1),
        };
        // One pass: `;` ends a tag, its first `=` ends the key. Both are
        // ASCII, so cutting the text at them keeps it valid UTF-8.
        let mut from = 0;
        while from < bytes.len() {
            let mut equals = None;
            let mut escaped = false;
            let mut to = from;
            while let Some(&b) = bytes.get(to) {
                match b {
                    b';' => break,
                    b'=' if equals.is_none() => equals = Some(to),
                    b'\\' => escaped = true,
                    _ => {}
                }
                to += 1;
            }
            if to > from {
                let (key, value) = match equals {
                    Some(at) => (&raw[from..at], &raw[at + 1..to]),
                    None => (&raw[from..to], ""),
                };
                let start = tags.text.len();
                tags.text.push_str(key);
                if escaped {
                    unescape_into(value, &mut tags.text);
                } else {
                    tags.text.push_str(value);
                }
                tags.entries.push(Entry {
                    start,
                    key_len: key.len(),
                    end: tags.text.len(),
                });
            }
            from = to + 1;
        }
        tags
    }

    fn key(&self, e: &Entry) -> &str {
        &self.text[e.start..e.start + e.key_len]
    }

    fn value(&self, e: &Entry) -> &str {
        &self.text[e.start + e.key_len..e.end]
    }

    /// Whether `e` is the tag named `key`. A chat line is asked for a
    /// couple of dozen tags, so lengths are compared before bytes.
    fn is(&self, e: &Entry, key: &str) -> bool {
        e.key_len == key.len() && self.key(e) == key
    }

    /// The value of `key`. When a key repeats, the last value wins, as the
    /// IRCv3 spec requires.
    pub fn get(&self, key: &str) -> Option<&str> {
        let entry = self.entries.iter().rev().find(|e| self.is(e, key))?;
        Some(self.value(entry))
    }

    /// Whether the tag is present at all.
    pub fn contains(&self, key: &str) -> bool {
        self.entries.iter().any(|e| self.is(e, key))
    }

    /// Sets `key` to `value`, replacing an existing value.
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let key = key.into();
        let value = value.into();
        let Some(index) = self.entries.iter().position(|e| self.is(e, &key)) else {
            self.push(&key, &value);
            return;
        };
        let old = std::mem::take(self);
        for (i, (k, v)) in old.iter().enumerate() {
            self.push(k, if i == index { &value } else { v });
        }
    }

    fn push(&mut self, key: &str, value: &str) {
        let start = self.text.len();
        self.text.push_str(key);
        self.text.push_str(value);
        self.entries.push(Entry {
            start,
            key_len: key.len(),
            end: self.text.len(),
        });
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&str, &str)> + ExactSizeIterator {
        self.entries.iter().map(|e| (self.key(e), self.value(e)))
    }
}

impl fmt::Debug for Tags {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Tags")
            .field(&self.iter().collect::<Vec<_>>())
            .finish()
    }
}

impl PartialEq for Tags {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}

impl Eq for Tags {}

impl fmt::Display for Tags {
    /// Serializes the tags without the leading `@`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, (key, value)) in self.iter().enumerate() {
            if i > 0 {
                f.write_str(";")?;
            }
            f.write_str(key)?;
            if !value.is_empty() {
                write!(f, "={}", escape(value))?;
            }
        }
        Ok(())
    }
}

/// Unescapes a tag value per the IRCv3 message-tags spec.
#[cfg(test)]
pub(crate) fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    unescape_into(value, &mut out);
    out
}

/// [`unescape`], adding to `out`.
fn unescape_into(value: &str, out: &mut String) {
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some(':') => out.push(';'),
            Some('s') => out.push(' '),
            Some('\\') => out.push('\\'),
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some(other) => out.push(other),
            // A trailing lone backslash is dropped.
            None => {}
        }
    }
}

/// Escapes a tag value per the IRCv3 message-tags spec.
pub(crate) fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            ';' => out.push_str("\\:"),
            ' ' => out.push_str("\\s"),
            '\\' => out.push_str("\\\\"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescapes_values() {
        assert_eq!(unescape(r"a\sb\:c\\d\re\nf"), "a b;c\\d\re\nf");
        assert_eq!(unescape(r"\x"), "x");
        assert_eq!(unescape("trailing\\"), "trailing");
        assert_eq!(unescape(""), "");
    }

    #[test]
    fn escape_round_trips() {
        let value = "a b;c\\d\re\nf";
        assert_eq!(unescape(&escape(value)), value);
    }

    #[test]
    fn parses_flags_and_duplicates() {
        let tags = Tags::parse("flag;a=1;a=2;;b=");
        assert_eq!(tags.get("flag"), Some(""));
        assert_eq!(tags.get("a"), Some("2"));
        assert_eq!(tags.get("b"), Some(""));
        assert!(tags.contains("flag"));
        assert!(!tags.contains("c"));
    }

    #[test]
    fn keeps_order_keys_and_unescaped_values() {
        let tags = Tags::parse(r"a=x\sy;flag;;b=;c=\:\\;k\s=v=w;a=z;");
        let all: Vec<_> = tags.iter().collect();
        assert_eq!(
            all,
            [
                ("a", "x y"),
                ("flag", ""),
                ("b", ""),
                ("c", ";\\"),
                (r"k\s", "v=w"),
                ("a", "z")
            ]
        );
        assert_eq!(tags.len(), 6);
        assert_eq!(tags.get("a"), Some("z"));
        assert_eq!(tags.get("c"), Some(";\\"));
        assert_eq!(tags, tags.clone());
        assert_ne!(tags, Tags::parse("a=x"));
        assert_eq!(
            format!("{:?}", Tags::parse("a=1;b")),
            r#"Tags([("a", "1"), ("b", "")])"#
        );
        assert!(Tags::parse("").is_empty());
    }

    #[test]
    fn insert_appends_and_replaces_in_place() {
        let mut tags = Tags::parse("a=1;b=2;c=3");
        tags.insert("b", "two words");
        tags.insert("d", "4");
        let all: Vec<_> = tags.iter().collect();
        assert_eq!(
            all,
            [("a", "1"), ("b", "two words"), ("c", "3"), ("d", "4")]
        );
        assert_eq!(tags.to_string(), r"a=1;b=two\swords;c=3;d=4");
    }

    #[test]
    fn insert_replaces() {
        let mut tags = Tags::default();
        tags.insert("reply-parent-msg-id", "abc");
        tags.insert("reply-parent-msg-id", "def");
        assert_eq!(tags.len(), 1);
        assert_eq!(tags.to_string(), "reply-parent-msg-id=def");
    }
}
