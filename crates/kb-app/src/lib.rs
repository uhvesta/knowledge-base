//! Knowledge Base's app: one GPUI window over a vault, with its state kept
//! in a tca-rust store.

pub mod assets;
pub mod backend;
pub mod diff;
#[doc(hidden)]
pub mod fixture;
pub mod format;
pub mod graph;
pub mod local;
pub mod markdown;
pub mod model;
pub mod theme;
pub mod ui;
pub mod watch;
