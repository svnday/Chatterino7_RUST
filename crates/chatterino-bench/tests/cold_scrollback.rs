//! What a channel with a big scrollback costs once its older messages
//! are kept on disk ([`chatterino_core::cold`]).
//!
//! `cargo test --release -p chatterino-bench --test cold_scrollback --
//! --nocapture` prints the numbers; `MESSAGES` changes how many messages
//! the channel gets (the budgets are for the default, 100,000).
//! Everything is measured in one test, since the byte counter is shared
//! by all threads.

use std::time::Instant;

use chatterino_bench::{Counting, live_bytes, sample_message};
use chatterino_core::message_view::MessageIndex;
use chatterino_core::{Channel, Message, cold};

#[global_allocator]
static ALLOC: Counting = Counting;

/// Heap bytes a 100,000-message channel may take per message, with the
/// messages still in memory, the bookkeeping for those on disk, and one
/// view's index of them (a number and a height each) all counted. Without
/// cold storage this is about 385 B.
const BUDGET: isize = 60;

/// Of that, what the messages on disk may cost each, the view left out.
const COLD_BUDGET: isize = 4;

#[test]
fn bytes_per_message_with_cold_scrollback() {
    let n: usize = std::env::var("MESSAGES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100_000);
    let dir = std::env::temp_dir().join(format!("chatterino-bench-cold-{}", std::process::id()));
    cold::enable(&dir).expect("a scrollback file in the temp folder");
    let pool = cold::pool().expect("just enabled");

    // One-time costs first: interned names, the pool, regexes.
    drop((0..1000).map(sample_message).collect::<Vec<_>>());

    // Everything in memory, for comparison: a channel that isn't given
    // cold storage because its limit is small is the same, per message.
    let warm_n = cold::MIN_LIMIT - 1;
    let mut warm = Channel::with_limit("forsen", warm_n);
    let before = live_bytes();
    for i in 0..warm_n {
        warm.push(sample_message(i));
    }
    let in_memory = (live_bytes() - before) / warm_n as isize;
    assert!(warm.cold().is_empty());
    drop(warm);

    let messages: Vec<Message> = (0..n).map(sample_message).collect();
    let mut channel = Channel::with_limit("forsen", n);
    // The messages are made before the clock starts: this times storing
    // them, which includes writing the old ones out.
    let start = Instant::now();
    for m in messages {
        channel.push(m);
    }
    let ingest = start.elapsed();
    let cold_len = channel.cold().len();
    assert_eq!(channel.total_len(), n);
    assert_eq!(channel.messages.len(), cold::HOT_MESSAGES.min(n));
    assert_eq!(channel.cold().blocks_in_memory(), 0);

    let overhead = channel.cold().memory_overhead() as isize;

    // A view following the channel from the start would have built its
    // index as messages came; a new one reads everything once.
    let before = live_bytes();
    let start = Instant::now();
    let mut index = MessageIndex::default();
    index.sync(&channel, None, &mut |_| 22.0);
    let build = start.elapsed();
    let view = live_bytes() - before;
    assert_eq!(index.len(), n);
    assert_eq!(index.cold_len(), cold_len);

    // Reading everything back, as a search or a filter does.
    let start = Instant::now();
    let mut found = 0;
    channel.for_each_message(&mut |m| found += usize::from(m.text.contains("streamer")));
    let scan = start.elapsed();
    assert!(found > 0);

    // A view at the top of the scrollback, then scrolling down through
    // all of it.
    let start = Instant::now();
    let top = index.message(&channel, 0).expect("the oldest message");
    let jump = start.elapsed();
    assert_eq!(*top, {
        let mut first = sample_message(0);
        first.seq = top.seq;
        first.shrink();
        first
    });
    let before = live_bytes();
    let start = Instant::now();
    for i in 0..index.len() {
        assert!(index.message(&channel, i).is_some());
    }
    let through = start.elapsed();
    let read_cache = live_bytes() - before;

    // A timeout far back costs nothing per message.
    let start = Instant::now();
    let mut timeout = Message::system("user7 has been timed out for 10m.");
    timeout.timeout = true;
    timeout.moderation_action = true;
    timeout.set_timeout_user(Some("user7"));
    channel.add_or_replace_timeout(timeout, Default::default());
    let timeout_time = start.elapsed();
    let first_by_user7 = index.message(&channel, 7).expect("user7's first");
    assert_eq!(first_by_user7.sender_login(), Some("user7"));
    assert!(first_by_user7.disabled);

    // What the channel holds, measured by dropping it.
    let file = pool.file_size();
    let before = live_bytes();
    drop(top);
    drop(first_by_user7);
    drop(channel);
    let channel_bytes = before - live_bytes();
    assert_eq!(pool.used_slots(), 0, "a dropped channel frees its slots");

    let total = (channel_bytes + view) / n as isize;
    let cold_each = if cold_len == 0 {
        0
    } else {
        overhead / cold_len as isize
    };
    println!(
        "{n} messages, {cold_len} on disk ({:.1} MB file, {} B/message):\n\
         memory: {total} B/message in all (channel {} B, of it {overhead} B for the messages \
         on disk = {cold_each} B each, {read_cache} B of blocks read lately; view index {view} B \
         = {} B/message); {in_memory} B/message with everything in memory\n\
         time: ingest {:.2} us/message, new view {build:.1?}, read all {scan:.1?} \
         ({:.0} ns/message), jump to top {jump:.1?}, walk through all {through:.1?}, \
         timeout {timeout_time:.1?}",
        file as f64 / 1e6,
        file / cold_len.max(1) as u64,
        channel_bytes,
        view / n as isize,
        ingest.as_secs_f64() * 1e6 / n as f64,
        scan.as_secs_f64() * 1e9 / n as f64,
    );
    if n == 100_000 {
        assert!(
            total <= BUDGET,
            "{total} B per message of a {n}-message channel is over {BUDGET} B"
        );
        assert!(
            cold_each <= COLD_BUDGET,
            "{cold_each} B per message on disk is over {COLD_BUDGET} B"
        );
    }
    cold::disable();
    drop(pool);
    let _ = std::fs::remove_dir_all(&dir);
}
