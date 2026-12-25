//! Where every name in a checkout's files is defined, by line and column:
//! what [`rb_names`] works out, kept small for the page to ask about a file
//! at a time. Like uh, it runs in a process of its own.

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::symbols::{Ref, Symbol, Symbols, apart};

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

/// A definition a file's outline lists: its place in [`Names::places`], its
/// last line, what it's declared as, what it's in from the outside in, the
/// trait it's part of an `impl` of, and whether it's a test.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Listed(
    pub u32,
    pub u32,
    pub String,
    pub Vec<String>,
    #[serde(default)] pub String,
    #[serde(default)] pub bool,
);

/// A line that runs functions or hands them on, and those functions, by their
/// places in [`Names::places`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Runs(pub u32, pub Vec<u32>);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Names {
    /// Why there are none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub failed: String,
    pub places: Vec<Place>,
    pub files: HashMap<String, Vec<Name>>,
    /// Each file's functions, types and constants, in its order. Like the
    /// calls, for the Calls panel, and not sent to the page.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub listed: HashMap<String, Vec<Listed>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub runs: HashMap<String, Vec<Runs>>,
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

/// Whether a file is code whose functions and calls come from here, and not
/// from uh.
pub fn reads(path: &str) -> bool {
    rb_names::reads(path)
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
    let mut known: HashMap<Place, u32> = HashMap::new();
    let mut place = |places: &mut Vec<Place>, at: rb_names::Place| {
        let place = Place(at.path, at.line, at.col, at.kind.as_str().into(), at.name);
        *known.entry(place).or_insert_with_key(|place| {
            places.push(place.clone());
            places.len() as u32 - 1
        })
    };
    let paths: Vec<String> = index.paths().map(String::from).collect();
    for (path, found) in paths.iter().zip(index.all_names()) {
        let listed = index.listed(path).into_iter().map(|l| {
            let at = place(&mut names.places, l.place);
            Listed(at, l.end, l.word.into(), l.owners, l.of, l.test)
        });
        names.listed.insert(path.clone(), listed.collect());
        let mut runs = Vec::new();
        let rows = found.into_iter().map(|n| {
            if !n.runs.is_empty() {
                let to = n.runs.iter().map(|&d| place(&mut names.places, index.place(d)));
                runs.push(Runs(n.line, to.collect()));
            }
            let to = n.answer.to.iter().map(|&d| place(&mut names.places, index.place(d)));
            let how = match (n.answer.outside, n.answer.guess) {
                (true, _) => OUTSIDE,
                (_, true) => GUESS,
                _ => SURE,
            };
            Name(n.line, n.col, n.len, how, to.collect())
        });
        names.files.insert(path.clone(), rows.collect());
        names.runs.insert(path.clone(), runs);
    }
    // A trait's method leads on to the ones that fill it.
    for (of, by) in index.fills() {
        let of = index.place(of);
        let to = by.into_iter().map(|d| place(&mut names.places, index.place(d)));
        let runs = Runs(of.line, to.collect());
        names.runs.entry(of.path).or_default().push(runs);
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

    /// The definitions and calls, as the Calls panel's graph takes them.
    pub fn symbols(&self) -> Symbols {
        let mut symbols = Vec::new();
        let mut at: HashMap<u32, usize> = HashMap::new();
        for (path, listed) in &self.listed {
            // A file of nothing but `mod x;` lists those.
            let only_modules = listed.iter().all(|l| l.2 == "module");
            // The second of a name goes by its number, as a second `impl`'s
            // method does.
            let mut seen: HashMap<String, u32> = HashMap::new();
            for Listed(place, end, word, owners, of, test) in listed {
                if word == "module" && !only_modules {
                    continue;
                }
                let Place(_, line, _, _, name) = &self.places[*place as usize];
                let mut qualified = owners.join("\0");
                for part in [of, name] {
                    qualified.push('\0');
                    qualified.push_str(part);
                }
                let same = seen.entry(qualified.clone()).or_default();
                *same += 1;
                if *same > 1 {
                    qualified.push_str(&format!("\0{same}"));
                }
                at.insert(*place, symbols.len());
                symbols.push(Symbol {
                    name: name.clone(),
                    qualified,
                    kind: if word == "module" { "mod".into() } else { word.clone() },
                    file: path.clone(),
                    line: *line,
                    end: *end,
                    test: *test,
                    owners: Some(owners.clone()),
                });
            }
        }
        let refs = self
            .runs
            .iter()
            .flat_map(|(path, runs)| {
                runs.iter().map(|Runs(line, to)| Ref {
                    file: path.clone(),
                    line: *line,
                    name: String::new(),
                    to: to.iter().filter_map(|t| at.get(t).copied()).collect(),
                })
            })
            .filter(|r| !r.to.is_empty())
            .collect();
        Symbols {
            source: "rb".into(),
            symbols,
            refs,
            ..Symbols::default()
        }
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
