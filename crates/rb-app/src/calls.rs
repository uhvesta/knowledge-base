//! The Calls panel: a file's top level and what each function calls, or the
//! same for every function the review touched, as one indented list. rb web
//! works out what calls what (`/api/calls`); this turns it into rows, with
//! what's open, the tests filter and Changed only.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use serde::Deserialize;

use crate::model::pull_rows;

/// What the review did to a definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edit {
    Added,
    Changed,
    Removed,
}

/// A definition, as `/api/calls` gives it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Node {
    pub name: String,
    /// What it belongs to, such as `Query`, or nothing.
    pub owner: String,
    /// "function", or what it's declared as: "struct", "const" and so on.
    pub kind: String,
    pub file: String,
    /// 1-based; in the base's version of the file for a removed one.
    pub line: u32,
    pub end: u32,
    pub edit: Option<Edit>,
    pub test: bool,
    pub members: Vec<usize>,
    pub calls: Vec<usize>,
    pub unchanged: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct FileCalls {
    pub path: String,
    pub items: Vec<usize>,
    pub tests: Vec<usize>,
    /// How many functions the review touched in it, tests left out.
    pub count: usize,
}

/// `/api/calls`'s answer: one file's outline, or every changed file's.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Panel {
    pub files: Vec<FileCalls>,
    pub nodes: Vec<Node>,
    /// Why some of the review's files aren't in it.
    pub missing: String,
}

/// Which files the panel covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    /// The file at hand, whole.
    #[default]
    File,
    /// Every file in the review, with only what it touched.
    Review,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tests {
    #[default]
    Show,
    Hide,
    Only,
}

/// An answer, equal only to itself, so comparing states stays cheap.
#[derive(Debug, Clone)]
pub struct Read(pub Arc<Panel>);

impl PartialEq for Read {
    fn eq(&self, other: &Read) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Read {}

/// One answer, or the wait for it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Slot {
    /// The last answer, kept while a newer one is on its way.
    pub panel: Option<Result<Read, String>>,
    /// The review's version this was asked for.
    pub asked: u64,
}

/// The panel as you left it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct View {
    /// The Calls tab shows, or in the editor, the CALLS section is open.
    pub shown: bool,
    pub scope: Scope,
    pub tests: Tests,
    /// This file lists only what the review touched.
    pub changed_only: bool,
    /// The rows you opened, by their keys.
    pub open: BTreeSet<String>,
    /// The row you last went to.
    pub at: Option<At>,
    /// The file Files changed is showing, for This file.
    pub file: Option<String>,
    /// Answers by file, and under "" the whole review's.
    pub slots: HashMap<String, Slot>,
    /// Counts the review's changes, so answers from before one are asked
    /// for again.
    pub version: u64,
}

/// A row that was picked: its key, and the definition it's for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At {
    pub key: String,
    pub file: String,
    pub line: u32,
    pub name: String,
}

/// What a row is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Folder(String),
    File(String),
    /// A definition, by its place in [`Panel::nodes`].
    Node(usize),
    /// A file's tests, which aren't in a list of their own.
    Tests,
    /// What a function calls that the review left alone.
    Unchanged,
}

/// One row of the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Names it from one answer to the next: its file and the names above.
    pub key: String,
    pub what: What,
    pub depth: usize,
    /// A gray word before the name, such as `struct`, or its owner with a
    /// dot when that isn't the row it's under.
    pub word: String,
    pub name: String,
    /// The other file it's in, by its short name.
    pub away: String,
    pub count: Option<usize>,
    /// It has rows to open, and whether they show.
    pub opens: bool,
    pub open: bool,
    pub edit: Option<Edit>,
    /// Closed, with something changed inside.
    pub inside: bool,
    /// It calls itself, here or through the rows above, so it stops here.
    pub again: bool,
    /// Unchanged, and only here as the way to what changed.
    pub way: bool,
}

impl Row {
    /// The word before its name, with the space that follows one that isn't
    /// an owner.
    pub fn word_spaced(&self) -> String {
        if self.word.is_empty() || self.word.ends_with(['.', ' ']) {
            self.word.clone()
        } else {
            format!("{} ", self.word)
        }
    }

    fn new(key: String, what: What, depth: usize, name: &str) -> Row {
        Row {
            key,
            what,
            depth,
            word: String::new(),
            name: name.into(),
            away: String::new(),
            count: None,
            opens: false,
            open: false,
            edit: None,
            inside: false,
            again: false,
            way: false,
        }
    }
}

/// A file's last name, or its folder's for names every folder has.
fn short(path: &str) -> String {
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or(path);
    let plain = matches!(
        name.split('.').next().unwrap_or(name),
        "lib" | "mod" | "main" | "index" | "__init__"
    );
    match parts.find(|p| *p != "src") {
        Some(folder) if plain => format!("{folder}/{name}"),
        _ => name.into(),
    }
}

/// What Changed only has listed, and what it needn't walk again.
#[derive(Default)]
struct Seen {
    listed: HashSet<usize>,
    /// Unchanged functions that lead to nothing not listed yet. What's
    /// listed only grows, so they stay that way.
    dead: HashSet<usize>,
}

struct Rows<'a> {
    panel: &'a Panel,
    view: &'a View,
    rows: Vec<Row>,
    /// The file being listed; names from others say where they are.
    home: String,
}

/// What a row under another is called: the keys of the rows above, too.
fn under(key: &str, name: &str) -> String {
    format!("{key}\n{name}")
}

impl Rows<'_> {
    fn node(&self, i: usize) -> &Node {
        &self.panel.nodes[i]
    }

    fn is_open(&self, key: &str) -> bool {
        self.view.open.contains(key)
    }

    /// Whether anything it holds or calls was changed.
    fn changed_inside(&self, i: usize) -> bool {
        let mut seen: HashSet<usize> = [i].into();
        let mut todo = vec![i];
        while let Some(n) = todo.pop() {
            let node = self.node(n);
            for &to in node.members.iter().chain(&node.calls) {
                if seen.insert(to) {
                    if self.node(to).edit.is_some() {
                        return true;
                    }
                    todo.push(to);
                }
            }
        }
        false
    }

    fn called(&self, i: usize, depth: usize, key: String, owner: &str) -> Row {
        let node = self.node(i);
        let mut row = Row::new(key, What::Node(i), depth, &node.name);
        if node.kind != "function" {
            row.word = node.kind.clone();
        } else if !node.owner.is_empty() && node.owner != owner {
            // A test goes by its group as it's written, `adding › adds two`.
            row.word = format!("{}{}", node.owner, if self.is_written(node) { " › " } else { "." });
        }
        if node.file != self.home {
            row.away = short(&node.file);
        }
        row.edit = node.edit;
        row
    }

    /// Whether a test's name is a sentence, as `it("adds two")` gives it, and
    /// so is what it's in.
    fn is_written(&self, node: &Node) -> bool {
        let file = node.file.rsplit('.').next().unwrap_or_default();
        node.test && matches!(file, "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts")
    }

    /// Tests in a list with others' files, each `describe` over its own. A
    /// group shows what's in it until you close it.
    fn groups(
        &mut self,
        tests: &[usize],
        depth: usize,
        above: &str,
        mut test: impl FnMut(&mut Self, usize, usize, &str, &str),
    ) {
        let mut last = String::new();
        let mut hidden = false;
        for &i in tests {
            let node = self.node(i);
            if node.owner.is_empty() || !self.is_written(node) {
                last.clear();
                test(self, i, depth, above, "");
                continue;
            }
            let owner = node.owner.clone();
            let key = under(above, &owner);
            if owner != last {
                hidden = self.is_open(&key);
                let mut row = Row::new(key.clone(), What::Tests, depth, &owner);
                row.word = "describe".into();
                (row.opens, row.open) = (true, !hidden);
                self.rows.push(row);
                last.clone_from(&owner);
            }
            if !hidden {
                test(self, i, depth + 1, &key, &owner);
            }
        }
    }

    /// A function's row and, when it's open, what it calls.
    fn function(&mut self, i: usize, depth: usize, above: &str, owner: &str, chain: &[usize]) {
        let node = self.node(i);
        let key = under(above, &node.name);
        let (calls, unchanged) = (node.calls.clone(), node.unchanged.clone());
        let mut row = self.called(i, depth, key.clone(), owner);
        row.again = chain.contains(&i);
        row.opens = !row.again && !(calls.is_empty() && unchanged.is_empty());
        row.open = row.opens && self.is_open(&key);
        row.inside = row.edit.is_none() && !row.open && !row.again && self.changed_inside(i);
        let open = row.open;
        self.rows.push(row);
        if !open {
            return;
        }
        let chain: Vec<usize> = chain.iter().copied().chain([i]).collect();
        for to in calls {
            self.function(to, depth + 1, &key, "", &chain);
        }
        if !unchanged.is_empty() {
            let key = under(&key, "unchanged");
            let mut row = Row::new(key.clone(), What::Unchanged, depth + 1, "unchanged");
            row.count = Some(unchanged.len());
            row.opens = true;
            row.open = self.is_open(&key);
            let open = row.open;
            self.rows.push(row);
            if open {
                for to in unchanged {
                    let key = under(&key, &self.node(to).name);
                    let row = self.called(to, depth + 2, key, "");
                    self.rows.push(row);
                }
            }
        }
    }

    /// A top-level row: a function, or a type or constant with its methods.
    fn item(&mut self, i: usize, depth: usize, above: &str) {
        let node = self.node(i);
        if node.kind == "function" {
            return self.function(i, depth, above, "", &[]);
        }
        let (key, members, name) = (under(above, &node.name), node.members.clone(), node.name.clone());
        let mut row = self.called(i, depth, key.clone(), "");
        row.opens = !members.is_empty();
        row.open = row.opens && self.is_open(&key);
        row.inside = row.edit.is_none() && !row.open && self.changed_inside(i);
        let open = row.open;
        self.rows.push(row);
        if open {
            for m in members {
                self.function(m, depth + 1, &key, &name, &[]);
            }
        }
    }

    /// The row over a file's tests.
    fn tests(&mut self, key: String, depth: usize, count: usize) -> Row {
        let mut row = Row::new(key, What::Tests, depth, "tests");
        if self.home.ends_with(".rs") {
            row.word = "mod".into();
        }
        row.count = Some(count);
        row.opens = true;
        row
    }

    /// The way from an unchanged function down to changed ones that aren't
    /// listed anywhere else, open all the way, or nothing.
    fn way(&mut self, i: usize, depth: usize, above: &str, owner: &str, chain: &[usize], seen: &mut Seen) {
        if seen.dead.contains(&i) {
            return;
        }
        let key = under(above, &self.node(i).name);
        let calls = self.node(i).calls.clone();
        let mut row = self.called(i, depth, key.clone(), owner);
        (row.opens, row.open, row.way) = (true, true, true);
        let at = self.rows.len();
        self.rows.push(row);
        let chain: Vec<usize> = chain.iter().copied().chain([i]).collect();
        for to in calls {
            if chain.contains(&to) {
                continue;
            }
            if self.node(to).edit.is_none() {
                self.way(to, depth + 1, &key, "", &chain, seen);
            } else if seen.listed.insert(to) {
                self.touched(to, depth + 1, &key, "", &chain);
            }
        }
        if self.rows.len() == at + 1 {
            self.rows.pop();
            seen.dead.insert(i);
        }
    }

    /// A changed function with Changed only on: it opens to the changed
    /// functions it calls.
    fn touched(&mut self, i: usize, depth: usize, above: &str, owner: &str, chain: &[usize]) {
        let key = under(above, &self.node(i).name);
        let calls: Vec<usize> = self
            .node(i)
            .calls
            .iter()
            .copied()
            .filter(|&to| self.node(to).edit.is_some() && to != i && !chain.contains(&to))
            .collect();
        let mut row = self.called(i, depth, key.clone(), owner);
        row.opens = !calls.is_empty();
        row.open = row.opens && self.is_open(&key);
        let open = row.open;
        self.rows.push(row);
        if open {
            let chain: Vec<usize> = chain.iter().copied().chain([i]).collect();
            for to in calls {
                self.touched(to, depth + 1, &key, "", &chain);
            }
        }
    }

    /// One file with only what the review touched, and the way to it.
    fn file_changes(&mut self, file: &FileCalls, items: &[usize], tests: &[usize], top: &str) {
        // What the list shows at the top or under a type isn't looked for
        // under what calls it.
        let mut seen = Seen::default();
        for &i in items {
            seen.listed.extend([i].iter().chain(&self.node(i).members));
        }
        for &i in items {
            let node = self.node(i);
            let changed = node.edit.is_some();
            if node.kind == "function" {
                if changed {
                    self.touched(i, 0, top, "", &[]);
                } else {
                    self.way(i, 0, top, "", &[], &mut seen);
                }
                continue;
            }
            let (key, members, name) = (under(top, &node.name), node.members.clone(), node.name.clone());
            let mut row = self.called(i, 0, key.clone(), "");
            let at = self.rows.len();
            self.rows.push(row.clone());
            for m in members {
                if self.node(m).edit.is_some() {
                    self.touched(m, 1, &key, &name, &[]);
                } else {
                    self.way(m, 1, &key, &name, &[], &mut seen);
                }
            }
            row.opens = self.rows.len() > at + 1;
            row.way = !changed;
            row.open = row.opens && (!changed || self.is_open(&key));
            if !row.open {
                self.rows.truncate(at + 1);
            }
            if changed || row.opens {
                self.rows[at] = row;
            } else {
                self.rows.pop();
            }
        }
        // A group or a type of the tests' isn't changed itself: what's in it is.
        let whole = tests
            .iter()
            .flat_map(|i| [*i].into_iter().chain(self.node(*i).members.clone()));
        let tests: Vec<usize> = whole.filter(|&i| self.node(i).edit.is_some()).collect();
        if tests.is_empty() {
            return;
        }
        if file.items.is_empty() || self.view.tests == Tests::Only {
            self.groups(&tests, 0, &under(top, "tests"), |out, i, depth, above, owner| {
                out.touched(i, depth, above, owner, &[]);
            });
            return;
        }
        let key = under(top, "tests");
        let mut row = self.tests(key.clone(), 0, tests.len());
        (row.open, row.way) = (true, true);
        self.rows.push(row);
        self.groups(&tests, 1, &key, |out, i, depth, above, owner| {
            out.touched(i, depth, above, owner, &[]);
        });
    }
}

/// The rows of one file's outline.
pub fn file_rows(panel: &Panel, view: &View) -> Vec<Row> {
    let Some(file) = panel.files.first() else {
        return Vec::new();
    };
    let mut out = Rows {
        panel,
        view,
        rows: Vec::new(),
        home: file.path.clone(),
    };
    let top = file.path.as_str();
    let items: &[usize] = if view.tests == Tests::Only { &[] } else { &file.items };
    let tests: &[usize] = if view.tests == Tests::Hide { &[] } else { &file.tests };
    if view.changed_only {
        out.file_changes(file, items, tests, top);
        return out.rows;
    }
    for &i in items {
        out.item(i, 0, top);
    }
    let key = under(top, "tests");
    if items.is_empty() {
        for &i in tests {
            out.item(i, 0, &key);
        }
    } else if !tests.is_empty() {
        let count = tests.iter().filter(|&&i| panel.nodes[i].kind == "function").count();
        let mut row = out.tests(key.clone(), 0, count);
        row.open = out.is_open(&key);
        row.inside = !row.open && tests.iter().any(|&i| panel.nodes[i].edit.is_some());
        let open = row.open;
        out.rows.push(row);
        if open {
            for &i in tests {
                out.item(i, 1, &key);
            }
        }
    }
    out.rows
}

/// The files of the review the tests filter keeps, by path.
pub fn review_files<'a>(panel: &'a Panel, view: &View) -> Vec<&'a FileCalls> {
    panel
        .files
        .iter()
        .filter(|f| match view.tests {
            Tests::Show => true,
            Tests::Hide => f.count > 0,
            Tests::Only => !f.tests.is_empty(),
        })
        .collect()
}

/// The rows of every file in the review, as a tree of its folders, with
/// `closed` the folders you closed.
pub fn review_rows(panel: &Panel, view: &View, closed: &BTreeSet<String>) -> Vec<Row> {
    let files = review_files(panel, view);
    let paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
    let mut out = Rows {
        panel,
        view,
        rows: Vec::new(),
        home: String::new(),
    };
    for row in pull_rows(&paths, closed, false) {
        if row.folder {
            let mut folder = Row::new(row.path.clone(), What::Folder(row.path), row.depth, &row.name);
            (folder.opens, folder.open) = (true, row.open);
            out.rows.push(folder);
            continue;
        }
        let Some(file) = files.iter().find(|f| f.path == row.path) else {
            continue;
        };
        let code = if view.tests == Tests::Only { 0 } else { file.count };
        let tests: &[usize] = if view.tests == Tests::Hide { &[] } else { &file.tests };
        // Apart from This file's keys, so opening a function in one doesn't
        // open it in the other.
        let top = format!("all {}", row.path);
        let mut head = Row::new(top.clone(), What::File(row.path.clone()), row.depth, &row.name);
        head.count = Some(code + tests.len());
        (head.opens, head.open) = (true, out.is_open(&top));
        let open = head.open;
        out.rows.push(head);
        if !open {
            continue;
        }
        out.home = row.path;
        let depth = row.depth + 1;
        if code > 0 {
            for &i in &file.items {
                out.function(i, depth, &top, "", &[]);
            }
        }
        if tests.is_empty() {
            continue;
        }
        let key = under(&top, "tests");
        let mut depth = depth;
        if code > 0 {
            let mut group = out.tests(key.clone(), depth, tests.len());
            group.open = out.is_open(&key);
            let open = group.open;
            out.rows.push(group);
            if !open {
                continue;
            }
            depth += 1;
        }
        out.groups(tests, depth, &key, |out, i, depth, above, owner| {
            out.function(i, depth, above, owner, &[]);
        });
    }
    out.rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, edit: Option<Edit>, calls: &[usize]) -> Node {
        Node {
            name: name.into(),
            kind: "function".into(),
            file: "src/lib.rs".into(),
            line: 1,
            edit,
            calls: calls.to_vec(),
            ..Node::default()
        }
    }

    /// `Query.parse` calls `words` and the changed `term`, `suggest` calls
    /// `term` too, `address` is new and calls `slug`, and `walk` itself.
    fn panel() -> Panel {
        let mut query = node("Query", None, &[]);
        query.kind = "struct".into();
        query.members = vec![1];
        let mut parse = node("parse", None, &[2, 3]);
        parse.owner = "Query".into();
        let mut limit = node("LIMIT", Some(Edit::Changed), &[]);
        limit.kind = "const".into();
        let mut test = node("it_parses", Some(Edit::Added), &[1, 3]);
        test.test = true;
        let mut far = node("far", Some(Edit::Changed), &[]);
        far.file = "crates/web/src/lib.rs".into();
        Panel {
            nodes: vec![
                query,
                parse,
                node("words", None, &[]),
                node("term", Some(Edit::Changed), &[]),
                node("suggest", None, &[3]),
                node("address", Some(Edit::Added), &[7]),
                node("walk", None, &[6]),
                node("slug", None, &[]),
                limit,
                test,
                far,
            ],
            files: vec![FileCalls {
                path: "src/lib.rs".into(),
                items: vec![8, 0, 4, 5, 6],
                tests: vec![9],
                count: 2,
            }],
            missing: String::new(),
        }
    }

    fn drawn(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| {
                let mut text = "  ".repeat(r.depth);
                text.push_str(match (r.opens, r.open) {
                    (true, true) => "v ",
                    (true, false) => "> ",
                    _ => "",
                });
                if !r.word.is_empty() {
                    text.push_str(&r.word);
                    if !r.word.ends_with(['.', ' ']) {
                        text.push(' ');
                    }
                }
                text.push_str(&r.name);
                if let Some(n) = r.count {
                    text.push_str(&format!(" {n}"));
                }
                if !r.away.is_empty() {
                    text.push_str(&format!(" ({})", r.away));
                }
                text.push_str(match r.edit {
                    Some(Edit::Added) => " +",
                    Some(Edit::Changed) => " ~",
                    Some(Edit::Removed) => " -",
                    None if r.inside => " •",
                    None if r.again => " again",
                    None if r.way => " way",
                    None => "",
                });
                text
            })
            .collect()
    }

    fn view(open: &[&str]) -> View {
        View {
            open: open.iter().map(|k| k.replace('/', "\n").replace('|', "/")).collect(),
            ..View::default()
        }
    }

    #[test]
    fn tests_are_under_the_group_theyre_written_in() {
        let test = |name: &str, owner: &str, edit| Node {
            test: true,
            owner: owner.into(),
            file: "add.test.ts".into(),
            ..node(name, edit, &[])
        };
        let mut group = test("adding", "", None);
        group.kind = "describe".into();
        group.members = vec![0, 1];
        let nodes = vec![
            test("adds two", "adding", Some(Edit::Added)),
            test("adds none", "adding", None),
            test("alone", "", Some(Edit::Changed)),
            group,
        ];
        let panel = |tests: &[usize]| Panel {
            nodes: nodes.clone(),
            files: vec![FileCalls {
                path: "add.test.ts".into(),
                tests: tests.to_vec(),
                ..FileCalls::default()
            }],
            ..Panel::default()
        };
        assert_eq!(
            drawn(&file_rows(&panel(&[3, 2]), &view(&["add.test.ts/tests/adding"]))),
            ["v describe adding", "  adds two +", "  adds none", "alone ~"]
        );
        let mut changed = view(&[]);
        changed.changed_only = true;
        assert_eq!(
            drawn(&file_rows(&panel(&[3, 2]), &changed)),
            ["v describe adding", "  adds two +", "alone ~"]
        );
        // With every file, a group is open until you close it.
        let all = |open: &[&str]| drawn(&review_rows(&panel(&[0, 2]), &view(open), &BTreeSet::new()));
        assert_eq!(
            all(&["all add.test.ts"]),
            ["v add.test.ts 2", "  v describe adding", "    adds two +", "  alone ~"]
        );
        assert_eq!(
            all(&["all add.test.ts", "all add.test.ts/tests/adding"]),
            ["v add.test.ts 2", "  > describe adding", "  alone ~"]
        );
    }

    #[test]
    fn a_file_opens_from_its_top_level_down() {
        let panel = panel();
        assert_eq!(
            drawn(&file_rows(&panel, &view(&[]))),
            [
                "const LIMIT ~",
                "> struct Query •",
                "> suggest •",
                "> address +",
                "> walk",
                "> mod tests 1 •",
            ]
        );
        let open = view(&[
            "src|lib.rs/Query",
            "src|lib.rs/Query/parse",
            "src|lib.rs/walk",
            "src|lib.rs/tests",
        ]);
        assert_eq!(
            drawn(&file_rows(&panel, &open)),
            [
                "const LIMIT ~",
                "v struct Query",
                "  v parse",
                "    words",
                "    term ~",
                "> suggest •",
                "> address +",
                "v walk",
                "  walk again",
                "v mod tests 1",
                "  > it_parses +",
            ]
        );
    }

    #[test]
    fn changed_only_keeps_an_unchanged_row_as_the_way_to_a_change() {
        let panel = panel();
        let mut only = view(&[]);
        only.changed_only = true;
        // `suggest` leads only to `term`, which `Query.parse` shows, and
        // `address` calls nothing that changed.
        assert_eq!(
            drawn(&file_rows(&panel, &only)),
            [
                "const LIMIT ~",
                "v struct Query way",
                "  v parse way",
                "    term ~",
                "address +",
                "v mod tests 1 way",
                "  > it_parses +",
            ]
        );
    }

    #[test]
    fn the_tests_filter_hides_tests_or_leaves_only_them() {
        let panel = panel();
        let mut v = view(&[]);
        v.tests = Tests::Hide;
        assert!(file_rows(&panel, &v).iter().all(|r| r.name != "tests"));
        v.tests = Tests::Only;
        assert_eq!(drawn(&file_rows(&panel, &v)), ["> it_parses +"]);
        v.changed_only = true;
        assert_eq!(drawn(&file_rows(&panel, &v)), ["> it_parses +"]);
    }

    #[test]
    fn every_file_is_a_tree_with_what_the_review_touched() {
        let mut panel = panel();
        panel.nodes[5].calls = vec![3, 10];
        panel.nodes[5].unchanged = vec![7];
        panel.files[0].items = vec![5];
        panel.files.push(FileCalls {
            path: "crates/web/src/lib.rs".into(),
            items: vec![10],
            tests: vec![],
            count: 1,
        });
        assert_eq!(
            drawn(&review_rows(&panel, &view(&[]), &BTreeSet::new())),
            ["v crates/web/src", "  > lib.rs 1", "v src", "  > lib.rs 3",]
        );
        let open = view(&[
            "all src|lib.rs",
            "all src|lib.rs/address",
            "all src|lib.rs/address/unchanged",
        ]);
        let closed: BTreeSet<String> = ["crates/web/src".to_string()].into();
        assert_eq!(
            drawn(&review_rows(&panel, &open, &closed)),
            [
                "> crates/web/src",
                "v src",
                "  v lib.rs 3",
                "    v address +",
                "      term ~",
                "      far (web/lib.rs) ~",
                "      v unchanged 1",
                "        slug",
                "    > mod tests 1",
            ]
        );
        let mut only = view(&[]);
        only.tests = Tests::Only;
        assert_eq!(review_files(&panel, &only).len(), 1);
    }
}
