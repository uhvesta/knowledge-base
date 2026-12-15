use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Where a note stands. Every note has exactly one, from this fixed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum Status {
    /// Not started yet. Older notes that say `inbox` read as this.
    #[default]
    #[serde(alias = "inbox")]
    Todo,
    /// Being worked on now.
    Active,
    /// Neat but not urgent: worth keeping, and nobody is working on it now.
    Shelved,
    /// Waiting on something outside the note.
    Blocked,
    Done,
    /// Put away for good: hidden from the tree, the board and the graph
    /// unless you open the archive, and read-only until it's unarchived.
    Archived,
}

impl Status {
    pub const ALL: [Status; 6] = [
        Status::Todo,
        Status::Active,
        Status::Shelved,
        Status::Blocked,
        Status::Done,
        Status::Archived,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Status::Todo => "todo",
            Status::Active => "active",
            Status::Shelved => "shelved",
            Status::Blocked => "blocked",
            Status::Done => "done",
            Status::Archived => "archived",
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A status name that isn't one of the six.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` isn't a status. Use one of: todo, active, shelved, blocked, done, archived.")]
pub struct UnknownStatus(pub String);

impl FromStr for Status {
    type Err = UnknownStatus;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Status::ALL
            .into_iter()
            .find(|status| status.as_str().eq_ignore_ascii_case(s.trim()))
            .or_else(|| s.trim().eq_ignore_ascii_case("inbox").then_some(Status::Todo))
            .ok_or_else(|| UnknownStatus(s.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_status_in_any_case() {
        for status in Status::ALL {
            assert_eq!(status.as_str().to_uppercase().parse::<Status>(), Ok(status));
        }
    }

    #[test]
    fn reads_the_old_inbox_status_as_todo() {
        assert_eq!("inbox".parse::<Status>(), Ok(Status::Todo));
        let old: Status = serde_json::from_str("\"inbox\"").unwrap();
        assert_eq!(old, Status::Todo);
    }

    #[test]
    fn rejects_a_status_not_in_the_list() {
        assert!("someday".parse::<Status>().is_err());
    }
}
