//! The parts Workbase can show, each behind its own cargo feature.
//!
//! To take a part out: delete its module here, its line in [`Parts`], and
//! its feature in Cargo.toml. To add one: a module that makes a
//! [`Part`](crate::part::Part), and a line here.

#[cfg(feature = "notes")]
pub mod notes;
#[cfg(feature = "reviews")]
pub mod reviews;
