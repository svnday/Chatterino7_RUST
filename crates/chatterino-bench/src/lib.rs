//! Counts heap bytes, to measure what storing chat messages costs.
//!
//! The test in `tests/message_size.rs` installs [`Counting`] as the global
//! allocator and fails if a typical chat message takes more than its
//! budget, so regressions show up in CI.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};

use chatterino_core::Message;
use chatterino_twitch::TwitchEvent;
use chatterino_twitch::irc::IrcMessage;

static LIVE: AtomicIsize = AtomicIsize::new(0);

/// The system allocator, counting live bytes.
pub struct Counting;

// SAFETY: forwards every call to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
        // SAFETY: the caller's layout, as `GlobalAlloc::alloc` requires.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        // SAFETY: `ptr` came from `alloc` or `realloc` with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        LIVE.fetch_add(
            new_size as isize - layout.size() as isize,
            Ordering::Relaxed,
        );
        // SAFETY: as for `GlobalAlloc::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// Live heap bytes, when [`Counting`] is the global allocator.
pub fn live_bytes() -> isize {
    LIVE.load(Ordering::Relaxed)
}

const WORDS: &[&str] = &[
    "hello",
    "chat",
    "LUL",
    "what",
    "is",
    "this",
    "game",
    "pog",
    "the",
    "streamer",
    "just",
    "missed",
    "that",
    "jump",
    "again",
    "xD",
    "no",
    "way",
    "chatterino.com",
    "@someone",
    "monkaS",
    "KEKW",
    "true",
    "real",
    "W",
    "L",
    "ratio",
    "gg",
];

/// A typical chat line: a sub and a premium badge, a color, a few to
/// twenty words (about 40 bytes of text on average), some with a link or
/// mention, one in five with a Twitch emote.
pub fn sample_irc(i: usize) -> String {
    let n = 3 + i * 7 % 17;
    let text: Vec<&str> = (0..n)
        .map(|k| WORDS[(i * 31 + k * 7) % WORDS.len()])
        .collect();
    let text = text.join(" ");
    let emotes = if i % 5 == 0 {
        format!("emotes=25:0-{};", text.find(' ').unwrap_or(text.len()) - 1)
    } else {
        "emotes=;".to_owned()
    };
    format!(
        "@badge-info=subscriber/14;badges=subscriber/12,premium/1;color=#1E90FF;\
         display-name=User{u};{emotes}first-msg=0;id=0c6a2f3e-6a5b-4f7e-9d61-{i:012};mod=0;\
         room-id=22484632;subscriber=1;tmi-sent-ts=1700000000000;turbo=0;user-id={uid};\
         user-type= :user{u}!user{u}@user{u}.tmi.twitch.tv PRIVMSG #forsen :{text}",
        u = i % 500,
        uid = 10_000_000 + i % 500,
    )
}

/// [`sample_irc`] as a message, the way a channel receives it.
pub fn sample_message(i: usize) -> Message {
    let line = sample_irc(i);
    let TwitchEvent::Message(m) =
        TwitchEvent::from_irc(IrcMessage::parse(&line).expect("valid IRC"))
    else {
        panic!("not a chat message: {line}");
    };
    Message::from_chat(&m, &Default::default(), &Default::default())
}
