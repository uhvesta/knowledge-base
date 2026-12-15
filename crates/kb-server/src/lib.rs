//! `kb serve`: a vault's web app and JSON API, with a SQLite index that
//! keeps note text zstd-compressed for fast search and listing.

pub mod api;
pub mod codec;
pub mod index;
mod server;
mod web;

pub use server::{Options, ServeError, app, serve};
pub use web::WebAssets;
