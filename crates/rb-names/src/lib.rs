//! Where each name in a file is defined, for rb web's go to definition: the
//! variables, parameters, fields, variants, constants and modules as well as
//! the functions and types.
//!
//! [`Index::new`] reads the files, each by itself, and [`Index::names`] says
//! what the names in one are. It's a small part of what a language's own
//! server knows, worked out in the time a page takes to load, from nothing but
//! the files. Where it can't tell, it says so rather than pick something with
//! the same name.

mod fills;
mod go;
mod locate;
pub mod model;
mod others;
mod outside;
mod python;
mod read;
mod resolve;
mod rust;
mod web;

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use model::*;
pub use resolve::{Answer, Gd};

/// The stack each reading thread may use: nested code takes a call a level.
const STACK: usize = 64 << 20;
/// A bigger file is generated or minified, and nobody goes to names in it.
const LARGEST: usize = 2 << 20;

/// Whether files of this name are read.
pub fn reads(path: &str) -> bool {
    Lang::of(path).is_some()
}

/// Whether a file is worth giving to [`Index::new`]: one that's read, or one
/// that says where the files of a language are, as `Cargo.toml` does.
pub fn wants(path: &str) -> bool {
    reads(path) || locate::is_manifest(path)
}

struct File {
    path: String,
    lang: Lang,
    facts: Facts,
    /// The crate's first file.
    root: u32,
    /// The `mod x;` it's declared by.
    declared: Option<Gd>,
    /// The files of the modules it declares.
    modules: HashMap<DefId, u32>,
}

pub struct Index {
    files: Vec<File>,
    by_path: HashMap<String, u32>,
    /// Each library of the checkout's own, by the name code calls it.
    crates: HashMap<String, u32>,
    macros: HashMap<String, Vec<Gd>>,
    /// Fields and methods by name.
    members: HashMap<String, Vec<Gd>>,
    /// Each type's `impl`s.
    impls: HashMap<Gd, Vec<(u32, u32)>>,
    /// Those of types from outside, by their name.
    outside: HashMap<String, Vec<(u32, u32)>>,
    /// Those of every type.
    blanket: Vec<(u32, u32)>,
    places: locate::Places,
}

/// A definition, as a page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    pub kind: Kind,
    pub path: String,
    /// 1-based line, and the 0-based byte column of the name in it.
    pub line: u32,
    pub col: u32,
}

/// A name in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    /// 1-based line, 0-based byte column.
    pub line: u32,
    pub col: u32,
    pub len: u32,
    pub answer: Answer,
    /// The functions it runs or hands on: itself when it's one, and what
    /// makes one of it when it's a class that's called.
    pub runs: Vec<Gd>,
}

/// A function, type or constant of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub place: Place,
    /// Its last line, 1-based.
    pub end: u32,
    /// What it's in, from the outside in: `["Query"]`. A group of tests in
    /// others is one, `parser › numbers`.
    pub owners: Vec<String>,
    /// In Rust, the trait it's part of an `impl` of.
    pub of: String,
    pub test: bool,
    /// "function", "declaration" for one with nothing in it, as a trait's or
    /// an interface's, or what a type or constant is declared as.
    pub word: &'static str,
}

impl Index {
    /// Reads `files`, each a path and its text. A `Cargo.toml` says what a
    /// crate is called.
    pub fn new(files: Vec<(String, String)>) -> Index {
        let mut manifests: Vec<(String, String)> = Vec::new();
        let mut sources: Vec<(String, String)> = Vec::new();
        for (path, text) in files {
            if locate::is_manifest(&path) {
                manifests.push((path, text));
            } else if reads(&path) && text.len() <= LARGEST {
                sources.push((path, text));
            }
        }
        sources.sort();
        let read = read_all(&sources);
        let files: Vec<File> = sources
            .into_iter()
            .zip(read)
            .enumerate()
            .map(|(i, ((path, _), facts))| File {
                lang: Lang::of(&path).unwrap_or(Lang::Rust),
                path,
                facts,
                root: i as u32,
                declared: None,
                modules: HashMap::new(),
            })
            .collect();
        let by_path = files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.path.clone(), i as u32))
            .collect();
        let places = locate::Places::new(&manifests, files.iter().map(|f| f.path.as_str()));
        let mut index = Index {
            places,
            files,
            by_path,
            crates: HashMap::new(),
            macros: HashMap::new(),
            members: HashMap::new(),
            impls: HashMap::new(),
            outside: HashMap::new(),
            blanket: Vec::new(),
        };
        index.modules();
        index.packages(&manifests);
        index.gather();
        index
    }

    /// The file an import in `file` means.
    fn locate(&self, file: u32, spec: &str) -> Option<u32> {
        let from = &self.files[file as usize].path;
        self.places.find(&self.by_path, from, spec)
    }

    /// The other files that share this one's names, as a Go package's do.
    fn beside(&self, file: u32) -> impl Iterator<Item = u32> {
        let this = &self.files[file as usize];
        let all = (this.lang == Lang::Go)
            .then(|| self.places.folders.get(locate::folder(&this.path)))
            .flatten();
        let package = |f: u32| {
            let facts = &self.files[f as usize].facts;
            facts.package.map(|p| facts.str(p))
        };
        let own = package(file);
        all.into_iter()
            .flatten()
            .copied()
            .filter(move |&f| f != file && package(f) == own)
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|f| f.path.as_str())
    }

    /// What each name written in a file is, in order.
    pub fn names(&self, path: &str) -> Vec<Name> {
        let Some(&file) = self.by_path.get(path) else {
            return Vec::new();
        };
        let resolver = resolve::Resolver::new(self);
        let mut names: Vec<Name> = resolver
            .facts(file)
            .written
            .iter()
            .map(|w| {
                let answer = resolver.answer(file, w);
                Name {
                    line: w.line + 1,
                    col: w.col,
                    len: w.len,
                    runs: resolver.runs(file, w, &answer),
                    answer,
                }
            })
            .collect();
        // A name read twice, as a format string in a macro in a macro is,
        // counts once: the time more was known of it.
        names.sort_by_key(|n| (n.line, n.col, n.answer.guess, n.answer.to.is_empty()));
        names.dedup_by_key(|n| (n.line, n.col));
        names
    }

    /// What a file defines, for an outline of it.
    pub fn listed(&self, path: &str) -> Vec<Listed> {
        let Some(&file) = self.by_path.get(path) else {
            return Vec::new();
        };
        let tests = self.is_for_tests(file);
        let mut all: Vec<Listed> = self.files[file as usize]
            .facts
            .items
            .iter()
            .map(|item| {
                let place = self.place_in(Gd { file, def: item.def });
                let word = if item.word.is_empty() {
                    place.kind.as_str()
                } else {
                    item.word
                };
                Listed {
                    end: (item.end + 1).max(place.line),
                    place,
                    owners: item.owners.clone(),
                    of: item.of.clone(),
                    test: item.test || tests,
                    word,
                }
            })
            .collect();
        all.sort_by_key(|l| (l.place.line, l.place.col));
        all.dedup_by_key(|l| (l.place.line, l.place.col));
        all
    }

    /// Whether a Rust file is a module only tests have.
    fn is_for_tests(&self, file: u32) -> bool {
        let mut at = file;
        for _ in 0..64 {
            let Some(up) = self.files[at as usize].declared else {
                return false;
            };
            if self.files[up.file as usize].facts.tests.contains(&up.def) {
                return true;
            }
            at = up.file;
        }
        false
    }

    /// [`Self::names`] of every file of [`Self::paths`], several at a time.
    pub fn all_names(&self) -> Vec<Vec<Name>> {
        several(self.files.len(), |i| self.names(&self.files[i].path))
    }

    pub fn place(&self, d: Gd) -> Place {
        let file = &self.files[d.file as usize];
        if d.def == NONE {
            return Place {
                name: file.path.clone(),
                kind: Kind::Module,
                path: file.path.clone(),
                line: 1,
                col: 0,
            };
        }
        let def = &file.facts.defs[d.def as usize];
        if let Some(&own) = file.modules.get(&d.def) {
            // A module in a file of its own is that file, not its `mod x;`.
            return Place {
                name: file.facts.str(def.name).into(),
                kind: def.kind,
                path: self.files[own as usize].path.clone(),
                line: 1,
                col: 0,
            };
        }
        self.place_in(d)
    }

    /// The same, for a module where it says `mod x;`.
    fn place_in(&self, d: Gd) -> Place {
        let file = &self.files[d.file as usize];
        let def = &file.facts.defs[d.def as usize];
        Place {
            name: file.facts.str(def.name).into(),
            kind: def.kind,
            path: file.path.clone(),
            line: def.line + 1,
            col: def.col,
        }
    }

    /// Finds the file of each `mod x;`, and with that each file's crate.
    fn modules(&mut self) {
        let mut found: Vec<(u32, DefId, u32)> = Vec::new();
        for (i, file) in self.files.iter().enumerate() {
            let (dir, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
            let stem = name.trim_end_matches(".rs");
            // `src/ui.rs` has its modules in `src/ui/`, while a crate's first
            // file and a `mod.rs` have them beside them.
            let beside = join(dir, "");
            let under = join(dir, stem);
            let first = matches!(stem, "lib" | "main" | "mod" | "build");
            for (def, inside, given) in &file.facts.files {
                let name = file.facts.str(file.facts.defs[*def as usize].name);
                let mut tries = Vec::new();
                if let Some(given) = given {
                    let mut from = beside.clone();
                    if !inside.is_empty() && !first {
                        from = under.clone();
                    }
                    for part in inside {
                        from = join(&from, part);
                    }
                    tries.push(clean(&join(&from, given)));
                }
                for base in if first { [&beside, &under] } else { [&under, &beside] } {
                    let mut dir = base.clone();
                    for part in inside {
                        dir = join(&dir, part);
                    }
                    tries.push(join(&dir, &format!("{name}.rs")));
                    tries.push(join(&dir, &format!("{name}/mod.rs")));
                }
                if let Some(&to) = tries
                    .iter()
                    .find_map(|t| self.by_path.get(t))
                    .filter(|&&to| to != i as u32)
                {
                    found.push((i as u32, *def, to));
                }
            }
        }
        for (file, def, to) in found {
            self.files[file as usize].modules.insert(def, to);
            let child = &mut self.files[to as usize];
            if child.declared.is_none() {
                child.declared = Some(Gd { file, def });
            }
        }
        for i in 0..self.files.len() {
            let mut at = i;
            // Two files that declare each other have no first one.
            for _ in 0..64 {
                match self.files[at].declared {
                    Some(up) => at = up.file as usize,
                    None => break,
                }
            }
            self.files[i].root = at as u32;
        }
    }

    /// Finds each package's library.
    fn packages(&mut self, manifests: &[(String, String)]) {
        let mut libraries: HashMap<String, u32> = HashMap::new();
        let mut renames: Vec<(String, String)> = Vec::new();
        for (path, text) in manifests.iter().filter(|(p, _)| p.ends_with("Cargo.toml")) {
            let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
                continue;
            };
            let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
            let str = |table: &str, key: &str| doc.get(table)?.get(key)?.as_str().map(String::from);
            if let Some(name) = str("package", "name") {
                let file = str("lib", "path").unwrap_or_else(|| "src/lib.rs".into());
                if let Some(&root) = self.by_path.get(&clean(&join(dir, &file))) {
                    let called = str("lib", "name").unwrap_or_else(|| name.replace('-', "_"));
                    self.crates.insert(called, root);
                    libraries.insert(name, root);
                }
            }
            let tables = ["dependencies", "dev-dependencies", "build-dependencies"]
                .iter()
                .filter_map(|t| doc.get(t))
                .chain(doc.get("workspace").and_then(|w| w.get("dependencies")));
            for table in tables.filter_map(|t| t.as_table_like()) {
                for (key, value) in table.iter() {
                    if let Some(package) = value.get("package").and_then(|p| p.as_str()) {
                        renames.push((key.replace('-', "_"), package.into()));
                    }
                }
            }
        }
        for (called, package) in renames {
            if let Some(&root) = libraries.get(&package) {
                self.crates.entry(called).or_insert(root);
            }
        }
    }

    /// Collects macros, members and `impl`s from every file.
    fn gather(&mut self) {
        let mut macros: HashMap<String, Vec<Gd>> = HashMap::new();
        let mut members: HashMap<String, Vec<Gd>> = HashMap::new();
        for (i, file) in self.files.iter().enumerate() {
            let facts = &file.facts;
            let gd = |def| Gd { file: i as u32, def };
            for (def, d) in facts.defs.iter().enumerate() {
                if d.kind == Kind::Macro {
                    macros.entry(facts.str(d.name).into()).or_default().push(gd(def as u32));
                }
            }
            let of_types = facts
                .types
                .iter()
                .filter(|t| t.of == NONE)
                .flat_map(|t| [&t.members, &t.given]);
            let of_impls = facts.impls.iter().filter(|i| i.of_trait == NONE).map(|i| &i.members);
            for (&name, defs) in of_types.chain(of_impls).flatten() {
                for &def in defs {
                    if matches!(facts.defs[def as usize].kind, Kind::Field | Kind::Function) {
                        members.entry(facts.str(name).into()).or_default().push(gd(def));
                    }
                }
            }
        }
        for all in members.values_mut() {
            all.sort();
        }
        self.macros = macros;
        self.members = members;

        let mut impls: HashMap<Gd, Vec<(u32, u32)>> = HashMap::new();
        let mut outside: HashMap<String, Vec<(u32, u32)>> = HashMap::new();
        let mut blanket = Vec::new();
        {
            let resolver = resolve::Resolver::new(self);
            for (i, file) in self.files.iter().enumerate() {
                for (at, this) in file.facts.impls.iter().enumerate() {
                    let place = (i as u32, at as u32);
                    match resolver.impl_target(i as u32, this) {
                        resolve::Ty::Def { d, .. } => impls.entry(d).or_default().push(place),
                        resolve::Ty::Out { name, .. } => outside.entry(name.to_string()).or_default().push(place),
                        resolve::Ty::Param(_) => blanket.push(place),
                        _ => {}
                    }
                }
            }
        }
        self.impls = impls;
        self.outside = outside;
        self.blanket = blanket;
    }
}

fn join(dir: &str, name: &str) -> String {
    match (dir.is_empty(), name.is_empty()) {
        (true, _) => name.into(),
        (_, true) => dir.into(),
        _ => format!("{dir}/{name}"),
    }
}

/// `a/../b/./c` as `b/c`.
fn clean(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

/// Reads every file, several at a time.
fn read_all(sources: &[(String, String)]) -> Vec<Facts> {
    several(sources.len(), |i| {
        let (path, text) = &sources[i];
        let mut facts = match Lang::of(path) {
            Some(Lang::Web) => web::read(path, text),
            Some(Lang::Python) => python::read(path, text),
            Some(Lang::Go) => go::read(path, text),
            _ => rust::read(path, text),
        };
        facts.settle();
        facts
    })
}

/// Does something for each number up to `count`, on several threads with room
/// for deeply nested code.
fn several<T: Send>(count: usize, make: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, T)>> = Mutex::new(Vec::with_capacity(count));
    let work = || {
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= count {
                return;
            }
            let made = make(i);
            done.lock().unwrap_or_else(|e| e.into_inner()).push((i, made));
        }
    };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    std::thread::scope(|scope| {
        let started = (0..threads)
            .filter(|_| {
                std::thread::Builder::new()
                    .stack_size(STACK)
                    .spawn_scoped(scope, work)
                    .is_ok()
            })
            .count();
        if started == 0 {
            work();
        }
    });
    let mut all = done.into_inner().unwrap_or_else(|e| e.into_inner());
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, made)| made).collect()
}
