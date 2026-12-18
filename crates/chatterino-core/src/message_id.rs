//! Message ids, stored without a heap allocation when they are UUIDs.

use std::fmt;
use std::ops::Deref;

/// A message's id. Twitch's are UUIDs, kept as their 16 bytes; anything
/// else (test servers, ids made up locally) is kept as text.
///
/// An id is only stored as bytes when writing those back out gives exactly
/// the text it came from (lowercase, hyphenated), so [`Self::text`] and
/// `to_string` always return the original.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum MessageId {
    Uuid([u8; 16]),
    Other(Box<str>),
}

/// Where the hyphens are in `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`.
const HYPHENS: [usize; 4] = [8, 13, 18, 23];
const TEXT_LEN: usize = 36;
const HEX: &[u8; 16] = b"0123456789abcdef";

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

/// The bytes of a canonical (lowercase, hyphenated) UUID.
fn parse_uuid(s: &str) -> Option<[u8; 16]> {
    let s = s.as_bytes();
    if s.len() != TEXT_LEN || HYPHENS.iter().any(|&i| s[i] != b'-') {
        return None;
    }
    let mut out = [0u8; 16];
    let mut digits = s.iter().filter(|&&c| c != b'-');
    for byte in &mut out {
        let hi = nibble(*digits.next()?)?;
        let lo = nibble(*digits.next()?)?;
        *byte = hi << 4 | lo;
    }
    // A hyphen anywhere else leaves too few digits, caught above.
    Some(out)
}

fn format_uuid(bytes: &[u8; 16]) -> [u8; TEXT_LEN] {
    let mut out = [b'-'; TEXT_LEN];
    let mut at = 0;
    for b in bytes {
        if HYPHENS.contains(&at) {
            at += 1;
        }
        out[at] = HEX[usize::from(b >> 4)];
        out[at + 1] = HEX[usize::from(b & 15)];
        at += 2;
    }
    out
}

/// Whether `text` is what [`format_uuid`] writes for `bytes`. Stops at the
/// first difference, as comparing strings would: this runs once per
/// message when a channel is searched for an id.
fn uuid_is(bytes: &[u8; 16], text: &str) -> bool {
    let text = text.as_bytes();
    if text.len() != TEXT_LEN {
        return false;
    }
    let mut at = 0;
    for b in bytes {
        if HYPHENS.contains(&at) {
            if text[at] != b'-' {
                return false;
            }
            at += 1;
        }
        if text[at] != HEX[usize::from(b >> 4)] || text[at + 1] != HEX[usize::from(b & 15)] {
            return false;
        }
        at += 2;
    }
    true
}

impl MessageId {
    pub fn new(id: &str) -> Self {
        match parse_uuid(id) {
            Some(bytes) => Self::Uuid(bytes),
            None => Self::Other(id.into()),
        }
    }

    /// The id as text, without allocating.
    pub fn text(&self) -> IdText<'_> {
        match self {
            Self::Uuid(bytes) => IdText(Repr::Uuid(format_uuid(bytes))),
            Self::Other(s) => IdText(Repr::Other(s)),
        }
    }

    /// Whether this is the id `other`.
    pub fn is(&self, other: &str) -> bool {
        match self {
            Self::Uuid(bytes) => uuid_is(bytes, other),
            Self::Other(s) => **s == *other,
        }
    }
}

/// A [`MessageId`]'s text; use it as a `&str`.
pub struct IdText<'a>(Repr<'a>);

enum Repr<'a> {
    Uuid([u8; TEXT_LEN]),
    Other(&'a str),
}

impl Deref for IdText<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        match &self.0 {
            // Only hex digits and hyphens were written.
            Repr::Uuid(buf) => std::str::from_utf8(buf).unwrap_or_default(),
            Repr::Other(s) => s,
        }
    }
}

impl AsRef<str> for IdText<'_> {
    fn as_ref(&self) -> &str {
        self
    }
}

impl fmt::Display for IdText<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self)
    }
}

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text())
    }
}

impl fmt::Debug for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.text(), f)
    }
}

impl From<&str> for MessageId {
    fn from(id: &str) -> Self {
        Self::new(id)
    }
}

impl From<String> for MessageId {
    fn from(id: String) -> Self {
        match parse_uuid(&id) {
            Some(bytes) => Self::Uuid(bytes),
            None => Self::Other(id.into()),
        }
    }
}

impl From<&String> for MessageId {
    fn from(id: &String) -> Self {
        Self::new(id)
    }
}

impl PartialEq<str> for MessageId {
    fn eq(&self, other: &str) -> bool {
        self.is(other)
    }
}

impl PartialEq<&str> for MessageId {
    fn eq(&self, other: &&str) -> bool {
        self.is(other)
    }
}

impl PartialEq<String> for MessageId {
    fn eq(&self, other: &String) -> bool {
        self.is(other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuids_are_stored_as_bytes_and_round_trip() {
        let text = "885196de-cb67-427a-baa8-82f9b0fcd05f";
        let id = MessageId::new(text);
        assert!(matches!(id, MessageId::Uuid(_)));
        assert_eq!(&*id.text(), text);
        assert_eq!(id.to_string(), text);
        assert_eq!(id, text);
        assert!(!id.is("885196de-cb67-427a-baa8-82f9b0fcd050"));
        for other in [
            "985196de-cb67-427a-baa8-82f9b0fcd05f",
            "885196de+cb67-427a-baa8-82f9b0fcd05f",
            "885196de-cb67-427a-baa8+82f9b0fcd05f",
            "885196de-cb67-427a-baa8-82f9b0fcd05",
            "885196de-cb67-427a-baa8-82f9b0fcd05f ",
            "885196de-cb67-427a-baa8-82f9b0fcd0é",
            "",
        ] {
            assert!(!id.is(other), "{other}");
        }
        assert_eq!(format!("{id:?}"), format!("{text:?}"));
        for text in [
            "00000000-0000-0000-0000-000000000000",
            "ffffffff-ffff-ffff-ffff-ffffffffffff",
            "01234567-89ab-cdef-0123-456789abcdef",
        ] {
            let id = MessageId::new(text);
            assert!(matches!(id, MessageId::Uuid(_)));
            assert_eq!(&*id.text(), text);
        }
    }

    #[test]
    fn anything_else_is_kept_as_text() {
        for text in [
            "",
            "m1",
            "abc",
            // Uppercase would come back lowercase.
            "885196DE-CB67-427A-BAA8-82F9B0FCD05F",
            "885196de-cb67-427a-baa8-82f9b0fcd05F",
            // No hyphens, braces, misplaced hyphens, wrong lengths.
            "885196decb67427abaa882f9b0fcd05f",
            "{885196de-cb67-427a-baa8-82f9b0fcd05f}",
            "885196de-cb67-427a-baa8-82f9b0fcd05",
            "885196de-cb67-427a-baa8-82f9b0fcd05f0",
            "885196dec-b67-427a-baa8-82f9b0fcd05f",
            "885196de-cb67-427a-baa8-82f9b0f-d05f",
            "885196de-cb67-427a-baa8-82f9b0fcd05g",
            "885196de-cb67-427a-baa8-82f9b0fcd0é",
            "msg:885196de-cb67-427a-baa8-82f9b0fcd05f",
        ] {
            let id = MessageId::new(text);
            assert!(matches!(id, MessageId::Other(_)), "{text}");
            assert_eq!(&*id.text(), text);
            assert_eq!(id.to_string(), text);
            assert!(id.is(text));
            assert_eq!(MessageId::from(text.to_owned()), id);
        }
        // A UUID and its uppercase spelling are different ids, as they
        // were as strings.
        let lower = MessageId::new("885196de-cb67-427a-baa8-82f9b0fcd05f");
        assert!(!lower.is("885196DE-CB67-427A-BAA8-82F9B0FCD05F"));
        assert_ne!(
            lower,
            MessageId::new("885196DE-CB67-427A-BAA8-82F9B0FCD05F")
        );
    }
}
