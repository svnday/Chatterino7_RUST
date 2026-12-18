//! The settings pages that are a declarative list of rows (General,
//! External tools), without a UI: each renderer draws the same
//! [`view::Item`]s and applies the same search filter.

pub mod external_tools;
pub mod general;
pub mod tabs;
pub mod view;
