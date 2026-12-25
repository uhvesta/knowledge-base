//! Where each name in the review's files is defined, by line and column, as
//! rb web works it out: `/api/names`, and `/api/uses` for the other way round.

use std::collections::HashMap;
use std::sync::Arc;

use serde::Deserialize;

use crate::api::Side;

/// A definition: its file, 1-based line, 0-based byte column, kind and name.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct At(pub String, pub u32, pub u32, pub String, pub String);

/// A name: its line, column and length, how its definition is known, and its
/// definitions' places in [`Names::places`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Name(pub u32, pub u32, pub u32, pub u8, pub Vec<usize>);

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Names {
    pub failed: String,
    pub places: Vec<At>,
    /// The files it could read, each name in order.
    pub files: HashMap<String, Vec<Name>>,
}

/// How a name's definitions are known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Why {
    /// By reading the code.
    #[default]
    Sure,
    /// What it's a member of isn't known, and these members have its name.
    Guess,
    /// It isn't in the checkout.
    Outside,
    /// It's a name, but its definition wasn't found.
    Unknown,
    /// By a search for definitions with its name.
    ByName,
}

/// Names, compared by which answer they are, not by all in them.
#[derive(Debug, Clone)]
pub struct Named(pub Arc<Names>);

impl PartialEq for Named {
    fn eq(&self, other: &Named) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Named {}

/// One answer's place in the state: the side it's of, and the file, or every
/// file the review changes.
pub type Slot = (Side, Option<String>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    Waiting,
    Here(Named),
    Failed(String),
}

/// What's known of a word where it's written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// The names are still on their way.
    Waiting,
    /// Its file isn't one rb reads names in.
    Unread,
    /// It's no name of the code's, such as one in a comment.
    Blank,
    Name(Why, Vec<At>),
}

impl Names {
    /// What's said of the word at a line and column of a file.
    pub fn at(&self, path: &str, line: u32, col: u32) -> Said {
        let Some(names) = self.files.get(path) else {
            return Said::Unread;
        };
        let Ok(i) = names.binary_search_by_key(&(line, col), |n| (n.0, n.1)) else {
            return Said::Blank;
        };
        let Name(_, _, _, how, to) = &names[i];
        let places: Vec<At> = to.iter().filter_map(|&i| self.places.get(i).cloned()).collect();
        let why = match how {
            1 => Why::Guess,
            2 => Why::Outside,
            _ if places.is_empty() => Why::Unknown,
            _ => Why::Sure,
        };
        Said::Name(why, places)
    }
}

/// A line that uses a definition.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Use {
    pub path: String,
    pub line: u32,
    pub col: u32,
    pub len: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Uses {
    /// How many there are, of which `uses` may be the first.
    pub count: usize,
    pub uses: Vec<Use>,
}
