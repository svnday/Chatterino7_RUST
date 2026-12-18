//! Twitch chat for Chatterino: a self-reconnecting IRC-over-WebSocket client
//! and typed events.
//!
//! ```no_run
//! use chatterino_twitch::{ClientConfig, ClientEvent, TwitchClient, TwitchEvent};
//!
//! # async fn example() {
//! let (client, mut events) = TwitchClient::connect(ClientConfig::default());
//! client.join("pajlada").unwrap();
//! while let Some(event) = events.recv().await {
//!     if let ClientEvent::Event(TwitchEvent::Message(msg)) = event {
//!         println!("{}: {}", msg.display_name, msg.text);
//!     }
//! }
//! # }
//! ```

pub mod auth;
mod client;
pub mod events;

pub use auth::{AuthError, TokenInfo, TokenStatus, validate_token};
pub use chatterino_irc as irc;
pub use client::{
    ANONYMOUS_USERNAME, CHANNELS_PER_CONNECTION, ClientConfig, ClientError, ClientEvent,
    Credentials, ReadMode, TWITCH_IRC_URL, TwitchClient, install_crypto_provider,
};
pub use events::{Badge, ChatMessage, Color, EmoteRange, RoomState, TwitchEvent, UserNotice};
