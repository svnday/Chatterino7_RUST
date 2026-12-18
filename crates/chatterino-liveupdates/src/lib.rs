//! Live emote updates from BetterTTV and 7TV, and Twitch PubSub's pinned
//! message updates, over WebSocket.
//!
//! Ported from `src/providers/liveupdates/` (the connection pool),
//! `src/providers/bttv/BttvLiveUpdates.cpp` + `liveupdates/` and
//! `src/providers/seventv/SeventvEventAPI.cpp` + `eventapi/`. Each service
//! is started on the Tokio runtime and reports typed events on a channel;
//! applying them to channels is up to the app.

pub mod bttv;
pub mod pool;
pub mod seventv;
pub mod twitch_pubsub;

pub use bttv::BttvLiveUpdates;
pub use seventv::SeventvEventApi;
pub use twitch_pubsub::TwitchPubSub;
