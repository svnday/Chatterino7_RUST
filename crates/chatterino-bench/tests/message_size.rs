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
const BUDGET: isize = 395;

/// What a message may take inline (216 B when this was written): a new
/// field that few messages use belongs in `Rare`.
const INLINE_BUDGET: usize = 224;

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

    // A search popup's snapshot shares the channel's messages.
    let before = live_bytes();
    let start = std::time::Instant::now();
    let snapshot: Vec<_> = channel.messages.iter().cloned().collect();
    let shared = (live_bytes() - before) / N as isize;
    let shared_time = start.elapsed();
    drop(snapshot);
    let before = live_bytes();
    let start = std::time::Instant::now();
    let copies: Vec<Message> = channel.messages.iter().map(|m| Message::clone(m)).collect();
    let copied = (live_bytes() - before) / N as isize;
    let copy_time = start.elapsed();
    drop(copies);

    // A search in several channels: their messages sorted by time, shared
    // too. They used to be copied, to number them in that order.
    const CHANNELS: usize = 3;
    let channels: Vec<Channel> = (0..CHANNELS)
        .map(|c| {
            let mut channel = Channel::with_limit(&format!("channel{c}"), N);
            for i in 0..N {
                let mut m = sample_message(c * N + i);
                m.time += chrono::TimeDelta::milliseconds((i * CHANNELS + c) as i64);
                channel.push(m);
            }
            channel
        })
        .collect();
    let sources: Vec<Vec<_>> = channels
        .iter()
        .map(|c| c.messages.iter().collect())
        .collect();
    let sources: Vec<&[_]> = sources.iter().map(Vec::as_slice).collect();
    let results = (CHANNELS * N) as isize;
    let before = live_bytes();
    let start = std::time::Instant::now();
    let merged = chatterino_core::search::snapshot(&sources);
    let multi_shared = (live_bytes() - before) / results;
    let multi_shared_time = start.elapsed();
    assert_eq!(merged.len(), CHANNELS * N);
    assert!(merged.is_sorted_by_key(|m| m.time));
    assert!(
        merged
            .iter()
            .all(|m| std::sync::Arc::strong_count(m) == 2 && m.seq != 0)
    );
    drop(merged);
    let before = live_bytes();
    let start = std::time::Instant::now();
    let renumbered: Vec<_> = chatterino_core::search::snapshot(&sources)
        .into_iter()
        .enumerate()
        .map(|(seq, m)| {
            let mut m = std::sync::Arc::unwrap_or_clone(m);
            m.seq = seq as u64;
            std::sync::Arc::new(m)
        })
        .collect();
    let multi_copied = (live_bytes() - before) / results;
    let multi_copy_time = start.elapsed();
    drop(renumbered);

    println!(
        "{stored} B per stored message; {alone} B alone ({} B inline, {words:.1} words, \
         {text} B of text on average)\n\
         snapshot of {N}: shared {shared} B/message in {shared_time:?}, \
         copied {copied} B/message in {copy_time:?}\n\
         search in {CHANNELS} channels of {N}: shared {multi_shared} B/result in \
         {multi_shared_time:?}, copied and renumbered {multi_copied} B/result in \
         {multi_copy_time:?}",
        size_of::<Message>()
    );
    assert!(
        multi_shared <= 16,
        "a search in several channels should share messages, not copy them"
    );
    assert!(
        shared <= 16,
        "snapshots should share messages, not copy them"
    );
    assert!(
        size_of::<Message>() <= INLINE_BUDGET,
        "a message is {} B inline, over {INLINE_BUDGET} B",
        size_of::<Message>()
    );
    assert!(stored < BUDGET, "{stored} B per message is over {BUDGET} B");
}
