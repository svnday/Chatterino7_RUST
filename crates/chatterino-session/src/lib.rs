//! The running Chatterino session, without a UI.
//!
//! Everything here is shared by the renderers (egui today, GPUI as the
//! experimental second one), so nothing in this crate may depend on a UI
//! toolkit. Background work wakes the UI through [`Repaint`].

pub mod accounts;
mod chat_options;
pub mod chatter_list;
pub mod commands;
pub mod crash;
pub mod emotes;
pub mod followed_channels;
pub mod link_info;
mod repaint;
mod session;
pub mod settings_pages;
pub mod sound;
pub mod streamer_mode;
pub mod twitch_services;
pub mod user_card;

pub use chat_options::{
    BadgeOptions, automod_error_message, badge_tooltip, completion_settings, disk_cache,
    moderation_actions, read_local_image,
};
pub use repaint::Repaint;
pub use session::{
    Legacy, NOTIFIED_CHANNELS, Pumped, Session, TokenNotice, WINDOW_LAYOUT_FILENAME, helix_auth,
    logs_dir, moderation_options, settings_dir,
};
