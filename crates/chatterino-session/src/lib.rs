//! The running Chatterino session, without a UI.
//!
//! Everything here is shared by the renderers (egui today, GPUI as the
//! experimental second one), so nothing in this crate may depend on a UI
//! toolkit. Background work wakes the UI through [`Repaint`].

pub mod accounts;
pub mod emotes;
mod repaint;
pub mod sound;
pub mod twitch_services;

pub use repaint::Repaint;
