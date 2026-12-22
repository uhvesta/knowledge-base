//! Memory: short facts that you and your agents can recall. Off unless
//! `kb memory on` turns it on for this computer.
//!
//! A fact is one statement of a kind (a rule, a decision, a fix, a dead end
//! or a gotcha) that applies in one repository or everywhere. Each is a
//! small markdown file in `.kb/memory/`, saved as a commit, so history and
//! undo work on it as they do on notes. Longer explanations stay in notes,
//! which a fact can point to.
//!
//! Recall is a word search with a bar: a fact is recalled only when the
//! words they share are telling (names and rare words more than everyday
//! ones) and make up enough of what was asked. Otherwise nothing is, so an
//! agent isn't handed facts that don't bear on its work. No model runs, and
//! each result says what matched.

mod code;
mod fact;
mod index;
mod place;
mod secrets;
mod words;

use serde::{Deserialize, Serialize};

pub use code::{Cite, CodeState};
pub use fact::{Fact, Front, Kind, MAX_FACT, State};
pub use place::{Place, repo_name};

pub(crate) use fact::one_line;
pub(crate) use index::Index;
pub(crate) use secrets::{redact, secret_in};
pub(crate) use words::{Class, terms};

/// The folder the facts are in, relative to the vault's root.
pub const MEMORY_DIR: &str = ".kb/memory";

/// The search table, in the vault's cache: deleting it loses nothing.
pub(crate) const INDEX_FILE: &str = "memory.sqlite";

/// What to recall.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// The question, prompt or error.
    pub text: String,
    /// The repository to recall for, besides the facts that apply
    /// everywhere. `None` looks in every repository's.
    pub repo: Option<String>,
    pub kind: Option<Kind>,
    /// The most facts to return.
    pub limit: usize,
}

/// A fact that was recalled, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recalled {
    #[serde(flatten)]
    pub fact: Fact,
    /// The words and names it has in common with the question.
    pub matched: Vec<String>,
}

/// What to remember.
#[derive(Debug, Clone)]
pub struct NewFact {
    pub fact: String,
    pub kind: Kind,
    /// The repository it applies in; `None` for everywhere.
    pub repo: Option<String>,
    /// More words or names to find it by.
    pub about: Vec<String>,
    /// The note it comes from.
    pub note: Option<String>,
    /// The commit it was learned at.
    pub commit: Option<String>,
    /// The code it's about.
    pub code: Vec<Cite>,
    /// The fact this one takes the place of.
    pub replaces: Option<String>,
    /// Save it even though one like it is there.
    pub keep_both: bool,
}

/// What came of remembering.
#[derive(Debug, Clone)]
pub enum Remembered {
    Saved {
        fact: Box<Fact>,
        /// The commit that saved it; `None` on a dry run.
        commit: Option<String>,
    },
    /// Not saved: this fact says much the same.
    Close(Box<Fact>),
}

/// Deletes the search table of the vault at `root`. The facts stay.
pub fn drop_index(root: &std::path::Path) {
    let cache = root.join(crate::KB_DIR).join("cache");
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(cache.join(format!("{INDEX_FILE}{end}")));
    }
}
