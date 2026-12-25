//! `rb web`'s editor, in Rust: one GPUI window over a review, with its state
//! kept in a tca-rust store. The browser build in `crates/rb-web` opens it on
//! a canvas and talks to `rb web` over its JSON API.

pub mod api;
pub mod calls;
#[doc(hidden)]
pub mod fixture;
pub mod model;
pub mod names;
pub mod skin;
pub mod terminal;
pub mod theme;
pub mod ui;

pub use kb_app::Spawner;
