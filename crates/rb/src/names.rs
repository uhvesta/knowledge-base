//! Where every name in a checkout's files is defined, by line and column:
//! what [`rb_names`] works out, kept small for the page to ask about a file
//! at a time. Like uh, it runs in a process of its own.

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::symbols::apart;

/// The hidden command that is that process: `rb names`.
pub const COMMAND: &str = "names";

/// A file to read: the name it goes by, and where it is.
pub type Source = (String, PathBuf);

/// A definition: its file, 1-based line, 0-based byte column, kind and name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Place(pub String, pub u32, pub u32, pub String, pub String);

/// A name: its 1-based line, 0-based byte column and length, what's said of
/// it ([`SURE`], [`GUESS`] or [`OUTSIDE`]), and its definitions' places in
/// [`Names::places`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Name(pub u32, pub u32, pub u32, pub u8, pub Vec<u32>);

pub const SURE: u8 = 0;
/// Its members' names match, but what it's a member of isn't known.
pub const GUESS: u8 = 1;
/// It comes from outside the checkout.
pub const OUTSIDE: u8 = 2;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Names {
    /// Why there are none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub failed: String,
    pub places: Vec<Place>,
    pub files: HashMap<String, Vec<Name>>,
}

/// A line of code that uses a definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsedAt {
    pub path: String,
    pub line: u32,
    pub col: u32,
    pub len: u32,
}

/// Whether a file is one to read, or one that says where files are.
pub fn wants(path: &str) -> bool {
    rb_names::wants(path)
}

/// What the process does: reads which files from its input, and prints their
/// names.
pub fn run() -> std::io::Result<()> {
    apart::end_in_time();
    let mut list = Vec::new();
    std::io::stdin().lock().read_to_end(&mut list)?;
    let sources: Vec<Source> = serde_json::from_slice(&list)?;
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    serde_json::to_writer(&mut out, &read(&sources))?;
    out.flush()
}

/// The names in `sources`.
pub fn read(sources: &[Source]) -> Names {
    let files = sources
        .iter()
        .filter_map(|(name, path)| Some((name.clone(), std::fs::read_to_string(path).ok()?)))
        .collect();
    let index = rb_names::Index::new(files);
    let mut names = Names::default();
    let mut places: HashMap<Place, u32> = HashMap::new();
    let paths: Vec<String> = index.paths().map(String::from).collect();
    for (path, found) in paths.iter().zip(index.all_names()) {
        let rows = found
            .into_iter()
            .map(|n| {
                let to = n
                    .answer
                    .to
                    .iter()
                    .map(|&d| {
                        let at = index.place(d);
                        let place = Place(at.path, at.line, at.col, at.kind.as_str().into(), at.name);
                        *places.entry(place).or_insert_with_key(|place| {
                            names.places.push(place.clone());
                            names.places.len() as u32 - 1
                        })
                    })
                    .collect();
                let how = match (n.answer.outside, n.answer.guess) {
                    (true, _) => OUTSIDE,
                    (_, true) => GUESS,
                    _ => SURE,
                };
                Name(n.line, n.col, n.len, how, to)
            })
            .collect();
        names.files.insert(path.clone(), rows);
    }
    names
}

/// [`read`], in a process of its own.
pub fn ask(sources: &[Source]) -> Names {
    if cfg!(test) {
        // A test's program isn't rb.
        return read(sources);
    }
    let input = serde_json::to_vec(sources).unwrap_or_default();
    let answer = match apart::program() {
        Some(rb) => apart::ask("rb's reader", Command::new(rb).arg(COMMAND), input, apart::LONGEST),
        None => Err(apart::REPLACED.into()),
    };
    answer.unwrap_or_else(|failed| Names {
        failed,
        ..Names::default()
    })
}

impl Names {
    /// Only these files' names, with only their definitions.
    pub fn of(&self, paths: &[String]) -> Names {
        let mut out = Names {
            failed: self.failed.clone(),
            ..Names::default()
        };
        let mut kept: HashMap<u32, u32> = HashMap::new();
        for path in paths {
            let Some(names) = self.files.get(path) else { continue };
            let mut names = names.clone();
            for name in &mut names {
                for to in &mut name.4 {
                    *to = *kept.entry(*to).or_insert_with(|| {
                        out.places.push(self.places[*to as usize].clone());
                        out.places.len() as u32 - 1
                    });
                }
            }
            out.files.insert(path.clone(), names);
        }
        out
    }

    /// Where a definition is used, by file and line, without itself.
    pub fn uses(&self, path: &str, line: u32, col: u32) -> Vec<UsedAt> {
        let of: Vec<u32> = (0..self.places.len() as u32)
            .filter(|&i| {
                let at = &self.places[i as usize];
                at.0 == path && at.1 == line && at.2 == col
            })
            .collect();
        let mut found = Vec::new();
        for (file, names) in &self.files {
            for Name(at, start, len, how, to) in names {
                let itself = file == path && *at == line && *start == col;
                if *how == SURE && !itself && to.iter().any(|t| of.contains(t)) {
                    found.push(UsedAt {
                        path: file.clone(),
                        line: *at,
                        col: *start,
                        len: *len,
                    });
                }
            }
        }
        // The definition's own file first, then the rest by name.
        found.sort_by(|a, b| (a.path != path, &a.path, a.line, a.col).cmp(&(b.path != path, &b.path, b.line, b.col)));
        found
    }
}
