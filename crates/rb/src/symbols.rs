//! Where things are defined in a checkout, and who calls them, for the
//! editor's go to definition, hover and callers.
//!
//! uh (github.com/uhvesta/uh) answers when it's installed: `uh graph`
//! gives every function with its file and lines, and the calls between
//! them. Without it, a quick scan of the checkout's source files finds the
//! definitions, though not the calls.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use serde::Serialize;
use serde_json::Value;

/// One definition: a function, a type or a constant.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub qualified: String,
    pub kind: String,
    pub file: String,
    /// 1-based, as an editor counts.
    pub line: u32,
    pub end: u32,
}

/// One caller calling one callee, at these lines of the caller's file.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Call {
    pub from: usize,
    pub to: usize,
    pub lines: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Symbols {
    /// "uh", "scan", or "none" when neither found anything.
    pub source: String,
    pub symbols: Vec<Symbol>,
    pub calls: Vec<Call>,
}

/// The most definitions kept, so a huge checkout doesn't send the page
/// megabytes it won't use.
const MOST: usize = 60_000;

/// Asks uh about the checkout, and scans it for what uh leaves out, or
/// for everything when uh isn't there or fails.
pub fn find(root: &Path, files: &[String]) -> Symbols {
    let scanned = scan(root, files);
    if let Some(mut found) = from_uh(root) {
        // uh knows functions; types and constants come from the scan.
        let callable = ["fn", "def", "func", "function", "fun", "macro_rules"];
        found
            .symbols
            .extend(scanned.into_iter().filter(|s| !callable.contains(&s.kind.as_str())));
        found.symbols.truncate(MOST);
        return found;
    }
    let symbols = scanned;
    Symbols {
        source: if symbols.is_empty() { "none" } else { "scan" }.into(),
        symbols,
        calls: Vec::new(),
    }
}

fn from_uh(root: &Path) -> Option<Symbols> {
    let out = Command::new(std::env::var_os("RB_UH").unwrap_or_else(|| "uh".into()))
        .arg("graph")
        .arg(root)
        .args(["--json", "--boundaries", "none"])
        .current_dir(root)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let graph: Value = serde_json::from_slice(&out.stdout).ok()?;
    Some(read_graph(&graph))
}

/// Turns `uh graph --json` into [`Symbols`]. A group of functions that call
/// each other is one node there; here each member is its own symbol.
pub fn read_graph(graph: &Value) -> Symbols {
    let mut symbols = Vec::new();
    // A node's id, or a member's, to its place in `symbols`.
    let mut at: HashMap<String, usize> = HashMap::new();
    let text = |v: &Value, key: &str| v[key].as_str().unwrap_or_default().to_string();
    let number = |v: &Value, key: &str| v[key].as_u64().unwrap_or(0) as u32;
    for node in graph["nodes"].as_array().into_iter().flatten() {
        if symbols.len() >= MOST {
            break;
        }
        if node["is_initializer"].as_bool() == Some(true) {
            continue;
        }
        let id = text(node, "id");
        let members = node["member_spans"].as_array().filter(|m| !m.is_empty());
        match members {
            Some(members) => {
                for member in members {
                    let qualified = text(member, "id");
                    at.insert(qualified.clone(), symbols.len());
                    symbols.push(Symbol {
                        name: short(&qualified),
                        qualified,
                        kind: text(member, "kind"),
                        file: text(member, "file"),
                        line: number(member, "start_line"),
                        end: number(member, "end_line"),
                    });
                }
                // The group's own id stands for its first member.
                if let Some(first) = members.first() {
                    let first = at[&text(first, "id")];
                    at.insert(id, first);
                }
            }
            None => {
                at.insert(id, symbols.len());
                symbols.push(Symbol {
                    name: text(node, "name"),
                    qualified: text(node, "qualified_name"),
                    kind: text(node, "kind"),
                    file: text(node, "file"),
                    line: number(node, "start_line"),
                    end: number(node, "end_line"),
                });
            }
        }
    }
    let mut calls = Vec::new();
    for edge in graph["edges"].as_array().into_iter().flatten() {
        let end = |member: &str, node: &str| {
            edge[member]
                .as_str()
                .and_then(|m| at.get(m))
                .or_else(|| edge[node].as_str().and_then(|n| at.get(n)))
                .copied()
        };
        let (Some(from), Some(to)) = (end("from_member", "from"), end("to_member", "to")) else {
            continue;
        };
        let lines = edge["call_lines"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| l.as_u64().map(|l| l as u32))
            .collect();
        calls.push(Call { from, to, lines });
    }
    Symbols {
        source: "uh".into(),
        symbols,
        calls,
    }
}

/// `a::b::c` or `a.b.c` to `c`.
fn short(qualified: &str) -> String {
    let tail = qualified.rsplit("::").next().unwrap_or(qualified);
    tail.rsplit('.').next().unwrap_or(tail).to_string()
}

const LARGEST: u64 = 512 << 10;
const MOST_FILES: usize = 4_000;

/// The words that start a definition, by file extension.
fn keywords(path: &str) -> &'static [&'static str] {
    let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or_default();
    match ext {
        "rs" => &[
            "fn",
            "struct",
            "enum",
            "trait",
            "type",
            "const",
            "static",
            "mod",
            "macro_rules!",
        ],
        "py" => &["def", "class"],
        "go" => &["func", "type", "const", "var"],
        "ts" | "tsx" | "js" | "jsx" | "mjs" => &["function", "class", "interface", "type", "enum", "const", "let"],
        "java" | "kt" | "cs" | "swift" | "scala" => &["class", "interface", "enum", "struct", "fun", "func", "def"],
        "zig" => &["fn", "const", "var"],
        "c" | "h" | "cc" | "cpp" | "hpp" => &["struct", "class", "enum", "typedef"],
        "rb" => &["def", "class", "module"],
        _ => &[],
    }
}

/// Finds definitions line by line: a keyword above, then a name.
pub fn scan(root: &Path, files: &[String]) -> Vec<Symbol> {
    let mut symbols = Vec::new();
    for path in files.iter().filter(|p| !keywords(p).is_empty()).take(MOST_FILES) {
        let full = root.join(path);
        if std::fs::metadata(&full).map(|m| m.len() > LARGEST).unwrap_or(true) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&full) else {
            continue;
        };
        symbols.extend(scan_text(path, &text));
        if symbols.len() >= MOST {
            symbols.truncate(MOST);
            break;
        }
    }
    symbols
}

pub fn scan_text(path: &str, text: &str) -> Vec<Symbol> {
    let words = keywords(path);
    let mut found = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let tokens: Vec<&str> = line
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '!'))
            .filter(|t| !t.is_empty())
            .collect();
        // Only the first keyword on a line counts, after any `pub` and the
        // like, so `let x = fn_call()` and a comment's words don't.
        let Some(k) = tokens.iter().position(|t| words.contains(t)) else {
            continue;
        };
        let before = &tokens[..k];
        let modifiers = [
            "pub",
            "crate",
            "super",
            "async",
            "unsafe",
            "extern",
            "export",
            "default",
            "static",
            "public",
            "private",
            "protected",
            "abstract",
            "final",
            "inline",
            "const",
            "data",
            "sealed",
            "open",
            "override",
            "internal",
            "declare",
        ];
        if !before.iter().all(|t| modifiers.contains(t)) {
            continue;
        }
        if !line.trim_start().starts_with(before.first().unwrap_or(&tokens[k])) {
            continue;
        }
        let Some(name) = tokens.get(k + 1) else { continue };
        if !name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') {
            continue;
        }
        // Lower-case `const` and `let` inside a function are locals, not
        // definitions, unless they sit at the start of the line.
        if matches!(tokens[k], "let" | "var" | "const") && line.starts_with(char::is_whitespace) {
            continue;
        }
        let name = name.trim_end_matches('!').to_string();
        let line_no = i as u32 + 1;
        found.push(Symbol {
            qualified: format!("{path}::{name}"),
            name,
            kind: tokens[k].trim_end_matches('!').to_string(),
            file: path.to_string(),
            line: line_no,
            end: line_no,
        });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_uhs_graph_with_groups_split_into_members() {
        let graph = json!({
            "nodes": [
                {"id": "a::retry", "kind": "callable", "name": "retry", "qualified_name": "a::retry",
                 "file": "src/lib.rs", "start_line": 3, "end_line": 9, "members": ["a::retry"]},
                {"id": "scc::a::even", "kind": "recursive_group", "name": "even", "qualified_name": "a::even",
                 "file": "src/n.rs", "start_line": 1, "end_line": 4, "members": ["a::even", "a::odd"],
                 "member_spans": [
                    {"id": "a::even", "kind": "callable", "file": "src/n.rs", "start_line": 1, "end_line": 4},
                    {"id": "a::odd", "kind": "callable", "file": "src/n.rs", "start_line": 6, "end_line": 9}
                 ]},
                {"id": "a::init", "kind": "callable", "name": "init", "qualified_name": "a::init",
                 "file": "src/n.rs", "start_line": 1, "end_line": 1, "is_initializer": true, "members": []}
            ],
            "edges": [
                {"from": "a::retry", "to": "scc::a::even", "to_member": "a::odd", "dispatch": "direct", "call_lines": [5, 7]},
                {"from": "a::retry", "to": "ext::std", "dispatch": "direct", "call_lines": [4]}
            ]
        });
        let found = read_graph(&graph);
        let names: Vec<_> = found.symbols.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["retry", "even", "odd"]);
        assert_eq!(found.symbols[2].line, 6);
        assert_eq!(
            found.calls,
            [Call {
                from: 0,
                to: 2,
                lines: vec![5, 7]
            }]
        );
    }

    #[test]
    fn scans_definitions_and_skips_locals() {
        let text = "pub fn retry() {\n    let x = 1;\n    fn inner() {}\n}\npub(crate) struct Pool;\n// fn not_this\n";
        let found = scan_text("src/lib.rs", text);
        let names: Vec<_> = found.iter().map(|s| (s.name.as_str(), s.line)).collect();
        assert_eq!(names, [("retry", 1), ("inner", 3), ("Pool", 5)]);
    }
}
