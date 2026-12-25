//! The Calls panel's data: where to start in a file, its other functions,
//! types, constants and tests, what each function calls, and what the review
//! did to each.
//!
//! It's a static reading of the code, rb's own for the languages it reads and
//! uh's for the rest: a call through a stored function or a request to a
//! server isn't in it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use serde::Serialize;

use crate::review::{Change, Kind};
use crate::symbols::{Symbol, Symbols};

/// What the review did to a definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Edit {
    Added,
    Changed,
    Removed,
}

/// A definition the panel lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Node {
    /// Its own name, such as `parse`.
    pub name: String,
    /// What it belongs to, such as `Query`, or nothing.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub owner: String,
    /// The innermost part of that.
    #[serde(skip)]
    own: String,
    /// "function", or what a type or constant is declared as: "struct",
    /// "enum", "const". "impl" and "type" stand for a type declared in
    /// another file, over the methods this one gives it.
    pub kind: String,
    pub file: String,
    /// 1-based; in the base's version of the file for a removed one.
    pub line: u32,
    /// Its last line.
    pub end: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit: Option<Edit>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub test: bool,
    /// A type's methods, in line order, by their places in the list.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<usize>,
    /// The functions it calls, in the order it first calls them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<usize>,
    /// With every file in the review: the functions it calls that the
    /// review didn't touch.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unchanged: Vec<usize>,
}

/// The most starting points to show before the rest are a row to open.
const STARTS: usize = 10;

/// Methods that a language or its library calls, which are nowhere to start.
const QUIET: &[&str] = &[
    "clone",
    "cmp",
    "default",
    "deserialize",
    "drop",
    "eq",
    "fmt",
    "from",
    "hash",
    "partial_cmp",
    "serialize",
    "toString",
    "toJSON",
    "String",
    "Error",
    "__repr__",
    "__str__",
    "__eq__",
    "__hash__",
    "__lt__",
    "__post_init__",
    "__exit__",
    "__aexit__",
];

/// A file's part of the panel.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FileCalls {
    pub path: String,
    /// Where to start in it, by places in [`Panel::nodes`]. For one file,
    /// what leads to the most first; with every file, in the file's order.
    pub items: Vec<usize>,
    /// Starting points that lead to little, and past the first few.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<usize>,
    /// Its types and constants.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<usize>,
    /// Its tests, apart from the rest.
    pub tests: Vec<usize>,
    /// How many functions the review touched in it, tests left out.
    pub count: usize,
}

/// What the panel shows, for one file or for all of the review's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Panel {
    pub files: Vec<FileCalls>,
    pub nodes: Vec<Node>,
    /// Why some of the review's files aren't in it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub missing: String,
}

/// Every definition of a checkout, with the ones the review removed, and
/// every call between them.
pub struct Graph {
    nodes: Vec<Node>,
    /// What each function calls, in the order of its first calls.
    calls: Vec<Vec<usize>>,
    /// The functions that call each one, tests left out.
    callers: Vec<Vec<usize>>,
    /// Each file's definitions, in the order the panel lists them.
    files: HashMap<String, Vec<usize>>,
    changed: BTreeSet<String>,
}

/// What a definition goes by within its file: `Query.parse` for
/// `src/lib.rs::Query.parse`.
fn within(symbol: &Symbol) -> &str {
    if symbol.owners.is_some() {
        return &symbol.qualified;
    }
    let whole = symbol.qualified.as_str();
    whole.rsplit("::").next().unwrap_or(whole)
}

/// What a definition belongs to, and the innermost part of that: `Query` for
/// `Query.parse`.
fn owner(symbol: &Symbol) -> (String, String) {
    if let Some(owners) = &symbol.owners {
        return (owners.join("."), owners.last().cloned().unwrap_or_default());
    }
    // uh marks a second one with its line, as `Id.from#12`.
    let whole = within(symbol);
    let whole = match whole.rsplit_once('#') {
        Some((name, line)) if line.parse::<u32>().is_ok() => name,
        _ => whole,
    };
    let owner = whole
        .strip_suffix(symbol.name.as_str())
        .map(|o| o.trim_end_matches(['.', '$', '/', ':']))
        .unwrap_or_default();
    let own = owner.rsplit(['.', '$', '/', ':']).next().unwrap_or_default();
    (owner.into(), own.into())
}

/// Reads a file's lines once.
#[derive(Default)]
struct Texts(HashMap<String, Vec<String>>);

impl Texts {
    fn body(&mut self, symbol: &Symbol, read: impl Fn(&str) -> Option<String>) -> Vec<String> {
        let lines = self.0.entry(symbol.file.clone()).or_insert_with(|| {
            read(&symbol.file)
                .map(|t| t.lines().map(String::from).collect())
                .unwrap_or_default()
        });
        let from = (symbol.line as usize).saturating_sub(1).min(lines.len());
        let to = (symbol.end as usize).clamp(from, lines.len());
        lines[from..to].to_vec()
    }
}

impl Graph {
    /// Builds it from the definitions as they are now and, for the files
    /// the review changed, as they were at the base. `base_text` gives a
    /// changed file as it was, under the name it has now.
    pub fn new(
        root: &Path,
        head: &Symbols,
        base: &Symbols,
        changes: &[Change],
        base_text: impl Fn(&str) -> Option<String>,
    ) -> Graph {
        let status: HashMap<&str, Kind> = changes.iter().map(|c| (c.path.as_str(), c.status)).collect();
        // A deleted file rb wrote back to look at isn't there any more.
        let gone = |file: &str| status.get(file) == Some(&Kind::Deleted);
        type Key<'a> = (&'a str, bool, &'a str);
        fn key(s: &Symbol) -> Key<'_> {
            (s.file.as_str(), s.is_function(), within(s))
        }
        let before: HashMap<Key, usize> = base.symbols.iter().enumerate().map(|(i, s)| (key(s), i)).collect();
        let (mut now, mut was) = (Texts::default(), Texts::default());
        let read = |file: &str| std::fs::read_to_string(root.join(file)).ok();

        let mut nodes: Vec<Node> = Vec::with_capacity(head.symbols.len());
        // Where each of the head's and the base's symbols went.
        let mut of_head: Vec<Option<usize>> = Vec::with_capacity(head.symbols.len());
        let mut placed: HashMap<Key, usize> = HashMap::new();
        for s in &head.symbols {
            if gone(&s.file) {
                of_head.push(None);
                continue;
            }
            let edit = status.contains_key(s.file.as_str()).then(|| match before.get(&key(s)) {
                None => Some(Edit::Added),
                Some(&b) => (now.body(s, read) != was.body(&base.symbols[b], &base_text)).then_some(Edit::Changed),
            });
            placed.entry(key(s)).or_insert(nodes.len());
            of_head.push(Some(nodes.len()));
            nodes.push(node(s, edit.flatten()));
        }
        let mut of_base: Vec<usize> = Vec::with_capacity(base.symbols.len());
        // A removed definition goes after the last one above it that's
        // still there.
        let mut after: HashMap<usize, (u32, u32)> = HashMap::new();
        let mut order: Vec<usize> = (0..base.symbols.len()).collect();
        order.sort_by_key(|&i| (&base.symbols[i].file, base.symbols[i].line));
        of_base.resize(base.symbols.len(), 0);
        let mut last: (&str, u32) = ("", 0);
        for i in order {
            let s = &base.symbols[i];
            if last.0 != s.file {
                last = (s.file.as_str(), 0);
            }
            match placed.get(&key(s)) {
                Some(&n) => {
                    of_base[i] = n;
                    last.1 = nodes[n].line;
                }
                None => {
                    of_base[i] = nodes.len();
                    after.insert(nodes.len(), (last.1, s.line));
                    nodes.push(node(s, Some(Edit::Removed)));
                }
            }
        }

        let removed = |n: usize, nodes: &[Node]| nodes[n].edit == Some(Edit::Removed);
        let mut calls: Vec<BTreeMap<(u32, usize), usize>> = vec![BTreeMap::new(); nodes.len()];
        for (from, line, to) in edges(head) {
            if let (Some(from), Some(to)) = (of_head[from], of_head[to]) {
                calls[from].insert((line, to), to);
            }
        }
        for (from, line, to) in edges(base) {
            let (from, to) = (of_base[from], of_base[to]);
            // Only the calls that went with a function the review removed;
            // the head already says what the ones still there call.
            if removed(from, &nodes) || removed(to, &nodes) {
                calls[from].insert((line, to), to);
            }
        }
        let mut calls: Vec<Vec<usize>> = calls
            .into_iter()
            .map(|by_line| {
                let mut seen = HashSet::new();
                by_line.into_values().filter(|&to| seen.insert(to)).collect()
            })
            .collect();
        let mut callers = vec![Vec::new(); nodes.len()];
        for (from, to) in calls.iter().enumerate() {
            for &to in to {
                if !nodes[from].test && from != to {
                    callers[to].push(from);
                }
            }
        }
        // A function written in another that nothing calls by name is handed
        // on by the one it's in, so it's that one's.
        let mut inside: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, n) in nodes.iter().enumerate() {
            if n.kind == "function" && n.edit != Some(Edit::Removed) {
                inside.entry(n.file.as_str()).or_default().push(i);
            }
        }
        for all in inside.values() {
            for &i in all {
                let n = &nodes[i];
                if n.own.is_empty() || callers[i].iter().any(|&c| nodes[c].file == n.file) {
                    continue;
                }
                let around = all
                    .iter()
                    .copied()
                    .filter(|&o| o != i && nodes[o].name == n.own && nodes[o].line <= n.line && n.end <= nodes[o].end)
                    .min_by_key(|&o| nodes[o].end - nodes[o].line);
                if let Some(o) = around
                    && nodes[o].test == n.test
                    && !calls[o].contains(&i)
                {
                    calls[o].push(i);
                    if !n.test {
                        callers[i].push(o);
                    }
                }
            }
        }
        let mut files: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, n) in nodes.iter().enumerate() {
            files.entry(n.file.clone()).or_default().push(i);
        }
        for list in files.values_mut() {
            list.sort_by_key(|i| match after.get(i) {
                Some(&(line, own)) => (line, 1, own),
                None => (nodes[*i].line, 0, 0),
            });
        }
        Graph {
            nodes,
            calls,
            callers,
            files,
            changed: changes.iter().map(|c| c.path.clone()).collect(),
        }
    }

    fn function(&self, i: usize) -> bool {
        self.nodes[i].kind == "function"
    }

    /// Whether a function heads its file's list: another file calls it, or
    /// nothing in this one does. The rest show under what calls them.
    fn heads(&self, i: usize, counts: impl Fn(usize) -> bool) -> bool {
        let here = &self.nodes[i].file;
        let callers = &self.callers[i];
        callers.iter().any(|&c| self.nodes[c].file != *here)
            || !callers.iter().any(|&c| self.nodes[c].file == *here && counts(c))
    }

    /// How many of its file's functions one leads to, tests left out.
    fn leads_to(&self, i: usize) -> usize {
        let mut seen: HashSet<usize> = [i].into();
        let mut todo = vec![i];
        while let Some(n) = todo.pop() {
            for &to in &self.calls[n] {
                let there = &self.nodes[to];
                if there.file == self.nodes[i].file && !there.test && seen.insert(to) {
                    todo.push(to);
                }
            }
        }
        seen.len() - 1
    }

    /// One file, by where to start reading it: the functions other files
    /// call or nothing here does, the ones that lead to the most first, with
    /// the calls that stay in the file. Its types and constants, the starting
    /// points that lead nowhere, and its tests are lists of their own.
    pub fn file(&self, path: &str) -> Panel {
        let mut out = Subset::default();
        let mine = self.files.get(path).cloned().unwrap_or_default();
        for &i in &mine {
            out.add(self, i);
        }
        let mut file = FileCalls {
            path: path.into(),
            ..FileCalls::default()
        };
        // A type's methods go under it too.
        let mut types: HashMap<(&str, bool), usize> = HashMap::new();
        for &i in &mine {
            if !self.function(i) {
                let n = &self.nodes[i];
                types.insert((n.name.as_str(), n.test), i);
            }
        }
        let tested: HashSet<usize> = mine
            .iter()
            .filter(|&&i| self.nodes[i].test)
            .flat_map(|&i| self.calls[i].iter().copied().filter(move |&to| to != i))
            .collect();
        let script = matches!(
            path.rsplit('.').next().unwrap_or_default(),
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts"
        );
        // `describe("adding", …)` groups, and classes that hold tests.
        let mut groups: HashMap<&str, usize> = HashMap::new();
        let mut code = Vec::new();
        for &i in &mine {
            let n = &self.nodes[i];
            let at = out.at[&i];
            if !self.function(i) {
                continue;
            }
            file.count += usize::from(!n.test && n.edit.is_some());
            let of = types.get(&(n.own.as_str(), n.test)).copied();
            if let Some(of) = of {
                let of = out.at[&of];
                out.nodes[of].members.push(at);
            }
            if !n.test {
                code.push(at);
                continue;
            }
            // What a test here calls is under it.
            if tested.contains(&i) {
                continue;
            }
            match of {
                Some(of) if self.nodes[of].kind == "class" => {
                    groups.entry(n.own.as_str()).or_insert_with(|| {
                        file.tests.push(out.at[&of]);
                        out.at[&of]
                    });
                }
                None if script && !n.own.is_empty() && self.nodes_named(&mine, &n.own).is_none() => {
                    let group = *groups.entry(n.own.as_str()).or_insert_with(|| {
                        out.nodes.push(Node {
                            name: n.own.clone(),
                            owner: String::new(),
                            own: String::new(),
                            kind: "describe".into(),
                            file: path.into(),
                            line: n.line,
                            end: n.end,
                            edit: None,
                            test: true,
                            members: Vec::new(),
                            calls: Vec::new(),
                            unchanged: Vec::new(),
                        });
                        file.tests.push(out.nodes.len() - 1);
                        out.nodes.len() - 1
                    });
                    out.nodes[group].members.push(at);
                }
                _ => file.tests.push(at),
            }
        }
        out.link(self, |_, _| false);
        let tests: Vec<usize> = mine
            .iter()
            .filter(|&&i| self.function(i) && self.nodes[i].test)
            .map(|i| out.at[i])
            .collect();
        reach(&out.nodes, &mut file.tests, &tests);
        file.types = mine
            .iter()
            .filter(|&&i| !self.function(i) && !self.local(i, &mine))
            .map(|i| out.at[i])
            .filter(|at| !file.tests.contains(at))
            .collect();
        if code.is_empty() {
            if file.tests.is_empty() {
                file.items = std::mem::take(&mut file.types);
            }
        } else {
            file.items = code
                .iter()
                .copied()
                .filter(|&at| self.heads(out.of[at], |c| c != out.of[at]))
                .collect();
            reach(&out.nodes, &mut file.items, &code);
            self.first(&mut file, &out);
        }
        Panel {
            files: vec![file],
            nodes: out.nodes,
            missing: String::new(),
        }
    }

    /// Whether a type or a constant is written inside one of these functions,
    /// so it isn't the file's.
    fn local(&self, i: usize, among: &[usize]) -> bool {
        let n = &self.nodes[i];
        among.iter().any(|&f| {
            let around = &self.nodes[f];
            self.function(f)
                && (around.edit == Some(Edit::Removed)) == (n.edit == Some(Edit::Removed))
                && around.line <= n.line
                && n.end <= around.end
                && (around.line, around.end) != (n.line, n.end)
        })
    }

    /// A function of this name among these.
    fn nodes_named(&self, among: &[usize], name: &str) -> Option<usize> {
        among
            .iter()
            .copied()
            .find(|&i| self.function(i) && self.nodes[i].name == name)
    }

    /// Puts a file's starting points in order, and those that say little
    /// about it in [`FileCalls::more`].
    fn first(&self, file: &mut FileCalls, out: &Subset) {
        let mut all: Vec<(usize, usize, usize)> = file
            .items
            .iter()
            .map(|&at| {
                let i = out.of[at];
                let from: HashSet<&str> = self.callers[i]
                    .iter()
                    .map(|&c| self.nodes[c].file.as_str())
                    .filter(|f| *f != file.path)
                    .collect();
                (at, self.leads_to(i), from.len())
            })
            .collect();
        // The nodes are in the file's order.
        all.sort_by_key(|&(at, leads, used)| (std::cmp::Reverse((leads, used)), at));
        let quiet = |at: usize| QUIET.contains(&out.nodes[at].name.as_str());
        let some_lead = all.iter().any(|&(at, leads, _)| leads > 0 && !quiet(at));
        // One the review changed is somewhere to start whatever it leads to,
        // unless it changed them all, as in a new file.
        let whole = out
            .nodes
            .iter()
            .all(|n| n.kind != "function" || n.test || n.edit.is_some());
        let changed = |at: usize| !whole && out.nodes[at].edit.is_some();
        let mut fits: Vec<usize> = all
            .iter()
            .filter(|&&(at, leads, _)| changed(at) || !quiet(at) && (leads > 0 || !some_lead))
            .map(|&(at, ..)| at)
            .collect();
        fits.sort_by_key(|&at| !changed(at));
        fits.truncate(STARTS);
        let (mut first, mut more): (Vec<usize>, Vec<usize>) =
            all.iter().map(|&(at, ..)| at).partition(|at| fits.contains(at));
        // A row for one more says less than the one does.
        if first.is_empty() || more.len() == 1 {
            first.append(&mut more);
        }
        (file.items, file.more) = (first, more);
    }

    /// Every file the review changed a function in: those functions, and
    /// what they call anywhere.
    pub fn review(&self) -> Panel {
        let touched = |i: usize| self.function(i) && self.nodes[i].edit.is_some();
        let mut out = Subset::default();
        let mut files: Vec<FileCalls> = Vec::new();
        let mut touching = Vec::new();
        for path in &self.changed {
            let mine: Vec<usize> = self
                .files
                .get(path)
                .into_iter()
                .flatten()
                .copied()
                .filter(|&i| touched(i))
                .collect();
            if mine.is_empty() {
                continue;
            }
            for &i in &mine {
                out.add(self, i);
            }
            let at = |test: bool| {
                mine.iter()
                    .filter(|&&i| self.nodes[i].test == test)
                    .filter(|&&i| test || self.heads(i, touched))
                    .map(|i| out.at[i])
                    .collect()
            };
            files.push(FileCalls {
                path: path.clone(),
                items: at(false),
                more: Vec::new(),
                types: Vec::new(),
                tests: at(true),
                count: mine.iter().filter(|&&i| !self.nodes[i].test).count(),
            });
            touching.push(mine);
        }
        // What they call that the review left alone, one step away.
        let kept: Vec<usize> = out.of.clone();
        for i in kept {
            for &to in &self.calls[i] {
                if to != i && !self.nodes[to].test {
                    out.add(self, to);
                }
            }
        }
        out.link(self, |from, to| touched(from) && !touched(to));
        for (n, &i) in out.nodes.iter_mut().zip(&out.of) {
            if !touched(i) {
                n.calls.clear();
            }
        }
        for (file, mine) in files.iter_mut().zip(touching) {
            let missed: Vec<usize> = mine
                .iter()
                .filter(|&&i| !self.nodes[i].test)
                .map(|i| out.at[i])
                .collect();
            reach(&out.nodes, &mut file.items, &missed);
        }
        Panel {
            files,
            nodes: out.nodes,
            missing: String::new(),
        }
    }
}

/// Adds to `items` whichever of `all` can't be reached from it, such as
/// two functions that only call each other, so that nothing is left out.
/// Both are in the file's order, and the ones added go in it too.
fn reach(nodes: &[Node], items: &mut Vec<usize>, all: &[usize]) {
    let mut seen: HashSet<usize> = HashSet::new();
    let mut walk = |from: usize| {
        let mut todo = vec![from];
        while let Some(i) = todo.pop() {
            if seen.insert(i) {
                todo.extend(nodes[i].members.iter().chain(&nodes[i].calls));
            }
        }
        seen.len()
    };
    for &i in items.iter() {
        walk(i);
    }
    let mut added = false;
    for &i in all {
        let before = walk(*items.first().unwrap_or(&i));
        if walk(i) > before {
            items.push(i);
            added = true;
        }
    }
    if added {
        // The nodes are numbered in the file's order, but for the rows that
        // stand for a type from another file, which go where they start.
        items.sort_by_key(|&i| (nodes[i].members.first().copied().unwrap_or(i).min(i), i));
    }
}

/// Some of a graph's definitions, renumbered.
#[derive(Default)]
struct Subset {
    nodes: Vec<Node>,
    /// Each one's place in the graph, and the way back.
    of: Vec<usize>,
    at: HashMap<usize, usize>,
}

impl Subset {
    fn add(&mut self, graph: &Graph, i: usize) {
        if !self.at.contains_key(&i) {
            self.at.insert(i, self.nodes.len());
            self.of.push(i);
            self.nodes.push(graph.nodes[i].clone());
        }
    }

    /// Fills in the calls among them, those `apart` holds for on their own.
    fn link(&mut self, graph: &Graph, apart: impl Fn(usize, usize) -> bool) {
        for (at, &i) in self.of.iter().enumerate() {
            for to in &graph.calls[i] {
                let Some(&n) = self.at.get(to) else { continue };
                // Code doesn't call its tests; a name they share might say so.
                if graph.nodes[*to].test && !graph.nodes[i].test {
                    continue;
                }
                if apart(i, *to) {
                    self.nodes[at].unchanged.push(n);
                } else {
                    self.nodes[at].calls.push(n);
                }
            }
        }
    }
}

/// What a definition is called where it's declared: Rust's `trait` for
/// what uh calls an interface everywhere.
fn word(s: &Symbol) -> &str {
    match s.kind.as_str() {
        "function" | "declaration" => "function",
        "alias" => "type",
        "interface" if s.file.ends_with(".rs") => "trait",
        "interface" if s.file.ends_with(".swift") => "protocol",
        other => other,
    }
}

fn node(s: &Symbol, edit: Option<Edit>) -> Node {
    let (owner, own) = owner(s);
    Node {
        name: s.name.clone(),
        owner,
        own,
        kind: word(s).into(),
        file: s.file.clone(),
        line: s.line,
        end: s.end,
        edit,
        test: s.test,
        members: Vec::new(),
        calls: Vec::new(),
        unchanged: Vec::new(),
    }
}

/// Each call: the function it's made in, its line, and the one it runs.
fn edges(symbols: &Symbols) -> Vec<(usize, u32, usize)> {
    let mut by_file: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, s) in symbols.symbols.iter().enumerate() {
        if s.is_function() {
            by_file.entry(s.file.as_str()).or_default().push(i);
        }
    }
    let mut out = Vec::new();
    for r in &symbols.refs {
        // The innermost function round the line made the call.
        let from = by_file
            .get(r.file.as_str())
            .into_iter()
            .flatten()
            .copied()
            .filter(|&i| {
                let s = &symbols.symbols[i];
                s.line <= r.line && r.line <= s.end
            })
            .min_by_key(|&i| symbols.symbols[i].end - symbols.symbols[i].line);
        let Some(from) = from else { continue };
        out.extend(
            r.to.iter()
                .copied()
                .filter(|&to| symbols.symbols[to].is_function())
                .map(|to| (from, r.line, to)),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAS: &str = "\
pub struct Query;
const LIMIT: usize = 3;

impl Query {
    pub fn parse(&self) {
        words();
        term();
    }

    fn quiet(&self) {}
}

fn words() {}

fn term() {
    old();
}

fn old() {}

pub fn suggest() {
    term();
}
";

    const NOW: &str = "\
pub struct Query;
const LIMIT: usize = 4;

impl Query {
    pub fn parse(&self) {
        words();
        term();
    }

    fn quiet(&self) {}
}

fn words() {}

fn term() {
    ping(2);
}

pub fn suggest() {
    term();
}

fn ping(n: u32) {
    pong(n);
}

fn pong(n: u32) {
    ping(n);
}

impl Other {
    fn far(&self) {}
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_parses() {
        super::Query.parse();
    }
}
";

    const USES: &str = "\
use crate::Query;

pub struct Other;

pub fn run() {
    Query.parse();
    crate::suggest();
}
";

    fn graph() -> Graph {
        let dir = tempfile::tempdir().unwrap();
        let (now, was) = (dir.path().join("now"), dir.path().join("was"));
        for (root, lib) in [(&now, NOW), (&was, WAS)] {
            std::fs::create_dir_all(root.join("src")).unwrap();
            std::fs::write(root.join("src/lib.rs"), lib).unwrap();
        }
        std::fs::write(now.join("src/uses.rs"), USES).unwrap();
        let files = ["src/lib.rs", "src/uses.rs"].map(String::from);
        let head = crate::symbols::find(&now, &files, true);
        let base = crate::symbols::find(&was, &files[..1], true);
        let change = Change {
            path: "src/lib.rs".into(),
            status: Kind::Modified,
            from: None,
            ghost: false,
            seen: false,
            hash: String::new(),
        };
        Graph::new(&now, &head, &base, &[change], |_| Some(WAS.into()))
    }

    /// A list as text: each with its mark, and what's under it.
    fn drawn(panel: &Panel, list: &[usize]) -> Vec<String> {
        let mark = |i: usize| {
            let n = &panel.nodes[i];
            let edit = match n.edit {
                Some(Edit::Added) => "+",
                Some(Edit::Changed) => "~",
                Some(Edit::Removed) => "-",
                None => "",
            };
            format!("{edit}{}", n.name)
        };
        list.iter()
            .map(|&i| {
                let n = &panel.nodes[i];
                let under: Vec<String> = n.members.iter().chain(&n.calls).map(|&i| mark(i)).collect();
                let rest: Vec<String> = n.unchanged.iter().map(|&i| mark(i)).collect();
                let mut text = mark(i);
                if n.kind != "function" {
                    text = format!("{} {text}", n.kind);
                }
                if !under.is_empty() {
                    text = format!("{text} > {}", under.join(" "));
                }
                if !rest.is_empty() {
                    text = format!("{text} | {}", rest.join(" "));
                }
                text
            })
            .collect()
    }

    #[test]
    fn a_files_outline_is_its_top_level_with_calls_under_it() {
        let panel = graph().file("src/lib.rs");
        let file = &panel.files[0];
        assert_eq!(
            drawn(&panel, &file.items),
            // `words` and `term` show under what calls them, and `far`, which
            // leads nowhere, is new. `ping` and `pong` are under `term`.
            // Nothing goes in `more` for one row alone.
            ["parse > words ~term", "suggest > ~term", "+far", "quiet"]
        );
        assert!(file.more.is_empty());
        assert_eq!(
            drawn(&panel, &file.types),
            ["struct Query > parse quiet", "const ~LIMIT"]
        );
        assert_eq!(drawn(&panel, &file.tests), ["+it_parses > parse"]);
        assert_eq!(file.count, 5);
        // The function the review took out is where it was called.
        let term = panel.nodes.iter().position(|n| n.name == "term").unwrap();
        assert_eq!(drawn(&panel, &[term]), ["~term > +ping -old"]);
    }

    #[test]
    fn the_review_lists_what_it_touched_and_counts_what_it_didnt() {
        let panel = graph().review();
        assert_eq!(panel.files.len(), 1, "uses.rs didn't change");
        let file = &panel.files[0];
        assert_eq!(drawn(&panel, &file.items), ["~term > +ping -old", "+far"]);
        assert_eq!(drawn(&panel, &file.tests), ["+it_parses | parse"]);
    }

    #[test]
    fn functions_that_only_call_each_other_still_show() {
        let nodes: Vec<Node> = [vec![], vec![2], vec![1]]
            .into_iter()
            .map(|calls| Node {
                name: "f".into(),
                owner: String::new(),
                own: String::new(),
                kind: "function".into(),
                file: "a.rs".into(),
                line: 1,
                end: 1,
                edit: None,
                test: false,
                members: Vec::new(),
                calls,
                unchanged: Vec::new(),
            })
            .collect();
        let mut items = vec![0];
        reach(&nodes, &mut items, &[0, 1, 2]);
        assert_eq!(items, [0, 1]);
    }

    /// One new file's panel, beside one that uses it.
    fn read(path: &str, text: &str, uses: (&str, &str)) -> Panel {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [(path, text), uses] {
            let at = dir.path().join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        let files = [path, uses.0].map(String::from);
        let head = crate::symbols::find(dir.path(), &files, true);
        let base = crate::symbols::find(dir.path(), &[], true);
        Graph::new(dir.path(), &head, &base, &[], |_| None).file(path)
    }

    #[test]
    fn what_leads_to_the_most_is_first() {
        let rust = "\
pub struct Id(u32);

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { show(f) }
}

fn show(_: &mut std::fmt::Formatter) -> std::fmt::Result { Ok(()) }

pub fn name() -> u32 { 1 }
pub fn size() -> u32 { 2 }

pub fn small() { shared(); }

pub fn big() { one(); shared(); }

fn one() { two(); }
fn two() { fn inner() {} inner(); }

/// Called here and in the other file.
pub fn shared() { three(); }
fn three() {}

fn ping() { pong(); }
fn pong() { ping(); }
";
        let uses = "use crate::a::*;\npub fn go() { big(); small(); shared(); name(); size(); }\n";
        let panel = read("src/a.rs", rust, ("src/b.rs", uses));
        let file = &panel.files[0];
        assert_eq!(
            drawn(&panel, &file.items),
            [
                "big > one shared",
                "small > shared",
                "shared > three",
                // The two only call each other, so one stands for both.
                "ping > pong",
            ]
        );
        assert_eq!(drawn(&panel, &file.more), ["fmt > show", "name", "size"]);
    }

    #[test]
    fn a_class_shows_where_to_start_by_its_methods() {
        let python = "\
LIMIT = 3


class Client:
    def __init__(self):
        self.setup()

    def setup(self):
        pass

    def call(self):
        def again():
            return self.send()

        return retry(again)

    def send(self):
        return LIMIT

    def close(self):
        pass


def retry(run):
    return run()
";
        let panel = read("client.py", python, ("main.py", "x = 1\n"));
        let file = &panel.files[0];
        assert_eq!(
            drawn(&panel, &file.items),
            ["call > again retry", "__init__ > setup", "close"]
        );
        assert_eq!(drawn(&panel, &file.types).len(), 2);
    }

    #[test]
    fn a_long_file_starts_with_ten_and_keeps_the_rest() {
        let mut text = String::new();
        for i in 0..30 {
            text.push_str(&format!("pub fn start{i}() {{ help{i}(); }}\nfn help{i}() {{}}\n"));
        }
        let panel = read("src/a.rs", &text, ("src/b.rs", ""));
        let file = &panel.files[0];
        assert_eq!((file.items.len(), file.more.len()), (10, 20));
        assert_eq!(drawn(&panel, &file.items)[0], "start0 > help0");
        assert_eq!(drawn(&panel, &file.more)[0], "start10 > help10");
    }

    #[test]
    fn a_test_file_lists_its_tests_and_keeps_what_they_share_under_them() {
        let text = "\
#[test]
fn it_opens() { world(); }

#[test]
fn it_closes() { world(); }

fn world() {}
fn ping() { pong(); }
fn pong() { ping(); }
";
        let panel = read("tests/open.rs", text, ("src/b.rs", ""));
        let file = &panel.files[0];
        assert!(file.items.is_empty() && file.more.is_empty());
        assert_eq!(
            drawn(&panel, &file.tests),
            ["it_opens > world", "it_closes > world", "ping > pong"]
        );
    }

    #[test]
    fn owners_are_what_a_name_belongs_to_in_its_file() {
        let of = |qualified: &str, name: &str| {
            owner(&Symbol {
                name: name.into(),
                qualified: qualified.into(),
                kind: "function".into(),
                file: String::new(),
                line: 1,
                end: 1,
                test: false,
                owners: None,
            })
            .0
        };
        assert_eq!(of("src/a.rs::Query.parse", "parse"), "Query");
        assert_eq!(of("src/a.rs::parse", "parse"), "");
        assert_eq!(of("src/a.rs::Id.from#12", "from"), "Id");
    }
}
