//! Heap bytes per stored chat message.
//!
//! `cargo test -p chatterino-bench -- --nocapture` prints the numbers.
//! Everything is measured in one test, since the byte counter is shared by
//! all threads.

use chatterino_bench::{Counting, live_bytes, sample_message};
use chatterino_core::{Channel, Message};

#[global_allocator]
static ALLOC: Counting = Counting;

const N: usize = 10_000;

/// What one stored message may cost on average, its slot in the channel
/// included.
const BUDGET: isize = 1000;

#[test]
fn bytes_per_message() {
    // Build some first, so one-time costs (interned names, emote sets,
    // regexes) aren't counted.
    drop((0..1000).map(sample_message).collect::<Vec<_>>());

    // The message itself: inline size and heap.
    let before = live_bytes();
    let mut exact = Vec::with_capacity(N);
    for i in 0..N {
        let mut m = sample_message(i);
        m.shrink();
        exact.push(m);
    }
    let alone = (live_bytes() - before) / N as isize;
    let words = exact.iter().map(|m| m.words.len()).sum::<usize>() as f64 / N as f64;
    let text = exact.iter().map(|m| m.text.len()).sum::<usize>() / N;
    drop(exact);

    // In a channel, as the app keeps it.
    let mut channel = Channel::with_limit("forsen", N);
    let before = live_bytes();
    for i in 0..N {
        channel.push(sample_message(i));
    }
    let stored = (live_bytes() - before) / N as isize;
    println!(
        "{stored} B per stored message; {alone} B alone ({} B inline, {words:.1} words, \
         {text} B of text on average)",
        size_of::<Message>()
    );
    assert!(stored < BUDGET, "{stored} B per message is over {BUDGET} B");
}
