use std::path::PathBuf;

use crate::note::ParseError;
use crate::status::UnknownStatus;

/// What can go wrong working with a vault.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "no vault at {path} or any folder above it, and no default vault. Run `kb init` there, pass --vault with a folder or a name from `kb vaults`, or set one with `kb vaults default <name>`."
    )]
    NotAVault { path: PathBuf },

    #[error("{path} is already a vault.")]
    AlreadyAVault { path: PathBuf },

    #[error("couldn't read or write {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("{path}: {source}")]
    Parse {
        path: String,
        #[source]
        source: ParseError,
    },

    #[error("{path}: {source}")]
    BadStatus {
        path: String,
        #[source]
        source: UnknownStatus,
    },

    #[cfg(feature = "git")]
    #[error("git couldn't {action}: {source}")]
    Git {
        action: &'static str,
        #[source]
        source: git2::Error,
    },

    #[error("no note matches `{query}`. Try `kb find {query}`.")]
    NotFound { query: String },

    #[error("`{query}` matches {} notes. Use the id or path of one: {}", candidates.len(), candidates.join(", "))]
    Ambiguous { query: String, candidates: Vec<String> },

    #[error("{0}")]
    Invalid(String),

    #[error("there's no vault called {name}. {}", if known.is_empty() { "No vaults are known yet: `kb vaults add <folder>` adds one.".to_string() } else { format!("The known vaults are {}.", known.join(", ")) })]
    UnknownVault { name: String, known: Vec<String> },

    #[error("refused: {0}")]
    Refused(String),

    #[error("couldn't write the event log: {0}")]
    EventEncode(#[source] serde_json::Error),

    #[cfg(not(feature = "git"))]
    #[error("this build of Knowledge Base has no git, so it opens no vault itself")]
    NoGit,
}

#[cfg(feature = "git")]
impl Error {
    pub(crate) fn git(action: &'static str) -> impl FnOnce(git2::Error) -> Error {
        move |source| Error::Git { action, source }
    }
}
