use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Where a note stands. Every note has exactly one, from this fixed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum Status {
    #[default]
    Inbox,
    Active,
    Shelved,
    Blocked,
    Done,
}

impl Status {
    pub const ALL: [Status; 5] = [
        Status::Inbox,
        Status::Active,
        Status::Shelved,
        Status::Blocked,
        Status::Done,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Status::Inbox => "inbox",
            Status::Active => "active",
            Status::Shelved => "shelved",
            Status::Blocked => "blocked",
            Status::Done => "done",
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A status name that isn't one of the five.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` isn't a status. Use one of: inbox, active, shelved, blocked, done.")]
pub struct UnknownStatus(pub String);

impl FromStr for Status {
    type Err = UnknownStatus;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Status::ALL
            .into_iter()
            .find(|status| status.as_str().eq_ignore_ascii_case(s.trim()))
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
    fn rejects_a_status_not_in_the_list() {
        assert!("someday".parse::<Status>().is_err());
    }
}
