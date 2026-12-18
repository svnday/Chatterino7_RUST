//! Technorino's client detection: guessing which client sent a chat
//! message from the shape of its `client-nonce` tag
//! (`performClientDetection` in Technorino's `MessageBuilder.cpp`).

/// The client a message came from (`Message::ClientDetectionStatus`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Client {
    /// No nonce, or one that fits no known client.
    #[default]
    Unknown,
    /// Twitch's web chat: 32 lowercase hex digits.
    Webchat,
    /// The Android app: a lowercase version 4 UUID.
    Android,
    /// The iOS app: an uppercase version 4 UUID.
    Ios,
    /// The newer mobile apps: 8 to 13 lowercase letters and digits.
    MobileNew,
    /// A nonce no official client sends, e.g. one a bot or tool made up.
    Abnormal,
}

impl Client {
    /// The C++ enum name (`qmagicenum::enumName`), as filters see it.
    pub fn name(self) -> &'static str {
        match self {
            Client::Unknown => "Unknown",
            Client::Webchat => "Webchat",
            Client::Android => "Android",
            Client::Ios => "IOS",
            Client::MobileNew => "MobileNew",
            Client::Abnormal => "Abnormal",
        }
    }
}

/// `performClientDetection`.
pub fn detect(nonce: &str) -> Client {
    let bytes = nonce.as_bytes();
    // Technorino measures UTF-16 units. A non-ASCII nonce fails every
    // charset check: at 32 units that gives Unknown, otherwise Abnormal.
    if !nonce.is_ascii() {
        return if matches!(nonce.encode_utf16().count(), 32) {
            Client::Unknown
        } else {
            Client::Abnormal
        };
    }
    match bytes.len() {
        8..=13 => {
            if bytes
                .iter()
                .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
            {
                Client::MobileNew
            } else {
                Client::Abnormal
            }
        }
        32 => {
            if bytes
                .iter()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
            {
                Client::Webchat
            } else {
                Client::Unknown
            }
        }
        36 => uuid(bytes),
        _ => Client::Abnormal,
    }
}

/// A version 4 UUID in one case: lowercase is Android, uppercase iOS.
fn uuid(bytes: &[u8]) -> Client {
    if [8, 13, 18, 23].iter().any(|&i| bytes[i] != b'-') || bytes[14] != b'4' {
        return Client::Abnormal;
    }
    let mut upper = false;
    let mut lower = false;
    for &c in bytes {
        match c {
            b'A'..=b'F' => upper = true,
            b'a'..=b'f' => lower = true,
            b'0'..=b'9' | b'-' => {}
            _ => return Client::Abnormal,
        }
        // No case mixing.
        if upper && lower {
            return Client::Abnormal;
        }
    }
    match (upper, lower) {
        (true, _) => Client::Ios,
        (_, true) => Client::Android,
        // Numbers only.
        _ => Client::Abnormal,
    }
}

/// The "Abnormal nonce: x" line above a message (Technorino builds it
/// from a timestamp, "Abnormal nonce:" in the system color and the nonce,
/// as a link when it is one).
pub fn abnormal_nonce_header(nonce: &str) -> crate::Header {
    let mut words = vec![crate::words::Word::text("Abnormal nonce:")];
    words.extend(nonce.split_whitespace().map(crate::words::text_or_link));
    crate::Header {
        kind: crate::HeaderKind::AbnormalNonce,
        words,
        reward: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonces_name_their_clients() {
        assert_eq!(detect("0123456789abcdef0123456789abcdef"), Client::Webchat);
        assert_eq!(detect("0123456789ABCDEF0123456789abcdef"), Client::Unknown);
        assert_eq!(
            detect("3f2a9c1e-7b4d-4e8f-9a1b-2c3d4e5f6a7b"),
            Client::Android
        );
        assert_eq!(detect("3F2A9C1E-7B4D-4E8F-9A1B-2C3D4E5F6A7B"), Client::Ios);
        assert_eq!(detect("k3j9x0a2b"), Client::MobileNew);
        assert_eq!(detect("K3j9x0a2b"), Client::Abnormal);
        // Mixed case, the wrong version, numbers only, odd lengths.
        assert_eq!(
            detect("3f2a9c1e-7b4d-4e8f-9a1b-2C3D4E5F6A7B"),
            Client::Abnormal
        );
        assert_eq!(
            detect("3f2a9c1e-7b4d-1e8f-9a1b-2c3d4e5f6a7b"),
            Client::Abnormal
        );
        assert_eq!(
            detect("12345678-1234-4123-1234-123456789012"),
            Client::Abnormal
        );
        assert_eq!(detect("abc"), Client::Abnormal);
        assert_eq!(detect("https://example.com/x"), Client::Abnormal);
    }

    #[test]
    fn abnormal_nonce_lines_link_links() {
        let header = abnormal_nonce_header("https://example.com/x");
        assert_eq!(header.kind, crate::HeaderKind::AbnormalNonce);
        assert!(matches!(header.words[1], crate::words::Word::Link(_)));
        let header = abnormal_nonce_header("not a link");
        assert_eq!(header.words.len(), 4);
    }
}
