//! History: a record of each session an agent had, written by kb from the
//! session's own file. Off unless it's turned on.
//!
//! A record holds what happened, not what a model made of it: what was
//! asked, in the person's words; the commits, tickets and pull requests;
//! and the commands that failed, with the error each gave. It never holds a
//! whole conversation, and secrets are taken out before anything is kept.
//! Each is a markdown file in the vault's `.kb/sessions/`, so it travels
//! with the vault, and two computers never write the same one.
//!
//! Questions are answered from the records alone, with the day and the
//! session each part comes from, and by saying so when there's nothing.

mod ask;
mod dates;
mod index;
mod read;
mod record;
mod related;
mod topics;

pub use ask::{Answer, Ask, Problem, Show, Shown, Ticket, Understood};
pub(crate) use ask::{answer, same_errors};
pub use dates::{Days, days, take as take_days};
pub use read::Reader;
pub use record::{Asked, CommitMade, Failure, Session};
pub use topics::all as all_topics;

pub use related::Related;
pub(crate) use related::related;

pub(crate) use index::Index;

/// The folder the records are in, relative to the vault's root.
pub const SESSIONS_DIR: &str = ".kb/sessions";
