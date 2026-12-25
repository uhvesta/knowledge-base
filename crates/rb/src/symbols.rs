//! Where things are defined in a checkout, for the editor's go to
//! definition, hover and highlighting.
//!
//! uh (github.com/uhvesta/uh), built in as a library, parses the checkout
//! and resolves its names: every function and type with its file and
//! lines, and for each call or type use, the definition it really means.
//! Files in languages uh doesn't read get a quick scan for definitions.

use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// One definition: a function, a type or a constant.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub qualified: String,
    pub kind: String,
    pub file: String,
    /// 1-based, as an editor counts.
    pub line: u32,
    pub end: u32,
    /// A test, as uh marks one. The scan can't tell, so it says no.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test: bool,
    /// What it's in, from the outside in, when it's rb that read it.
    /// `qualified` then only tells it from the file's others.
    #[serde(skip)]
    pub owners: Option<Vec<String>>,
}

impl Symbol {
    /// Whether it's a function, not a type or a constant.
    pub fn is_function(&self) -> bool {
        matches!(self.kind.as_str(), "function" | "declaration")
    }
}

/// A name on a line that uh resolved: `name` there means the symbols at
/// these places in [`Symbols::symbols`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Ref {
    pub file: String,
    pub line: u32,
    pub name: String,
    pub to: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Symbols {
    /// "uh", "scan", or "none" when neither found anything.
    pub source: String,
    /// Whether uh was asked: off with `rb web --no-uh`, or when the editor
    /// turns it off.
    pub uh: bool,
    /// Why uh gave nothing, when it was asked and stopped or gave up. The
    /// definitions are then a scan's.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub failed: String,
    pub symbols: Vec<Symbol>,
    pub refs: Vec<Ref>,
}

/// The most definitions kept, so a huge checkout doesn't send the page
/// megabytes it won't use.
const MOST: usize = 60_000;

/// Asks uh about the checkout, and scans the files uh found nothing in.
/// With `uh` off, only scans. Only `files` count: uh reads the whole folder,
/// with what git ignores, such as `.venv` or another worktree inside it.
pub fn find(root: &Path, files: &[String], uh: bool) -> Symbols {
    let mut found = if uh {
        apart::read(root).unwrap_or_else(|failed| Symbols {
            failed,
            ..Symbols::default()
        })
    } else {
        Symbols::default()
    };
    found.uh = uh;
    let ours: HashSet<&str> = files.iter().map(String::as_str).collect();
    found.keep(|s| ours.contains(s.file.as_str()));
    let covered: HashSet<&str> = found.symbols.iter().map(|s| s.file.as_str()).collect();
    let (known, rest): (Vec<String>, Vec<String>) = files.iter().cloned().partition(|f| covered.contains(f.as_str()));
    // uh reads functions and types, so its files' constants come from here.
    let taken: HashSet<(&str, u32)> = found.symbols.iter().map(|s| (s.file.as_str(), s.line)).collect();
    let constants: Vec<Symbol> = constants(root, &known)
        .into_iter()
        .filter(|s| !taken.contains(&(s.file.as_str(), s.line)))
        .collect();
    let scanned = scan(root, &rest);
    found.source = if !found.symbols.is_empty() {
        "uh"
    } else if !scanned.is_empty() {
        "scan"
    } else {
        "none"
    }
    .into();
    found.symbols.extend(constants);
    found.symbols.extend(scanned);
    found.symbols.truncate(MOST);
    found
}

impl Symbols {
    /// Adds another list's definitions and references.
    pub fn add(&mut self, other: Symbols) {
        let offset = self.symbols.len();
        self.symbols.extend(other.symbols);
        self.refs.extend(other.refs.into_iter().map(|mut r| {
            r.to.iter_mut().for_each(|t| *t += offset);
            r
        }));
    }

    /// Leaves out the definitions `wanted` doesn't want, and past [`MOST`],
    /// with the references to them.
    pub fn keep(&mut self, wanted: impl Fn(&Symbol) -> bool) {
        let mut kept = 0;
        let places: Vec<Option<usize>> = self
            .symbols
            .iter()
            .map(|s| {
                (kept < MOST && wanted(s)).then(|| {
                    kept += 1;
                    kept - 1
                })
            })
            .collect();
        let mut of = places.iter();
        self.symbols.retain(|_| of.next().is_some_and(Option::is_some));
        for r in &mut self.refs {
            r.to = r.to.iter().filter_map(|&t| places.get(t).copied().flatten()).collect();
        }
        self.refs.retain(|r| !r.to.is_empty());
    }
}

/// uh, in a process of its own. It reads whatever code is in the checkout, and
/// a bug it meets there can be one no program recovers from, such as running
/// out of stack, or can keep it busy for good. Neither may take rb web along.
pub mod apart {
    use std::io::{Read as _, Write as _};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use serde::de::DeserializeOwned;

    use super::{Symbols, from_index};

    /// The hidden command that is that process: `rb uh-index FOLDER`.
    pub const COMMAND: &str = "uh-index";
    /// The stack each of its threads may use. uh goes one call deeper for
    /// each level code is nested, and minified code nests thousands of them.
    /// Only what's used is taken.
    const STACK: usize = 128 << 20;
    /// How long it may take. A checkout of a million lines takes seconds.
    pub const LONGEST: Duration = Duration::from_secs(120);
    pub const REPLACED: &str = "rb web needs starting again, since rb was updated";

    /// What the process does: prints uh's definitions as JSON.
    pub fn index(root: &Path) -> std::io::Result<()> {
        end_in_time();
        let mut out = std::io::stdout().lock();
        serde_json::to_writer(&mut out, &from_index(&uhdiff_nav::Index::build(root)?))?;
        out.flush()
    }

    /// Has this process end itself after a while: rb web may be gone before it
    /// can stop it.
    pub fn end_in_time() {
        std::thread::spawn(|| {
            std::thread::sleep(LONGEST * 2);
            std::process::exit(1);
        });
    }

    /// uh's definitions of the checkout, or why there are none.
    pub fn read(root: &Path) -> Result<Symbols, String> {
        if cfg!(test) {
            // A test's program isn't rb.
            return Ok(from_index(&uhdiff_nav::Index::build(root).map_err(|e| e.to_string())?));
        }
        match program() {
            Some(rb) => ask("uh", Command::new(rb).arg(COMMAND).arg(root), Vec::new(), LONGEST),
            None => Err(REPLACED.into()),
        }
    }

    /// This rb. An upgrade may have taken its file away since rb web started,
    /// and Linux still runs it then.
    pub fn program() -> Option<PathBuf> {
        let running = Path::new("/proc/self/exe");
        if running.exists() {
            return Some(running.into());
        }
        std::env::current_exe().ok().filter(|exe| exe.exists())
    }

    /// Runs it with `input`, for at most `longest`, and reads its answer.
    /// `who` it is starts what's said when there's none.
    pub fn ask<T: DeserializeOwned>(
        who: &str,
        command: &mut Command,
        input: Vec<u8>,
        longest: Duration,
    ) -> Result<T, String> {
        let mut child = command
            .env("RUST_MIN_STACK", STACK.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{who} couldn't start: {e}"))?;
        if let Some(mut to) = child.stdin.take() {
            // It may stop before it has read it all, which its status says.
            std::thread::spawn(move || to.write_all(&input));
        }
        let mut out = child.stdout.take().expect("a pipe");
        // Read as it comes, so a full pipe doesn't hold it up.
        let reader = std::thread::spawn(move || {
            let mut all = Vec::new();
            out.read_to_end(&mut all).map(|_| all)
        });
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() < longest => std::thread::sleep(Duration::from_millis(10)),
                gone => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(match gone {
                        Err(e) => format!("{who} was lost: {e}"),
                        _ => format!("{who} didn't finish in {} seconds", longest.as_secs()),
                    });
                }
            }
        };
        let all = reader.join().ok().and_then(Result::ok).unwrap_or_default();
        if !status.success() {
            return Err(format!("{who} stopped on code it couldn't read"));
        }
        serde_json::from_slice(&all).map_err(|e| format!("{who}'s answer made no sense: {e}"))
    }
}

/// The checkout as it was at the base: the base's own versions of the
/// files the change touched, `old`, as [`find`] reads them from a folder
/// that holds them under the names the diff shows, and the head's
/// definitions for every other file, which the change left as they were. Names in an old line then
/// resolve as they did before the change.
pub fn on_base(head: Symbols, old: Symbols, changed: &HashSet<String>) -> Symbols {
    let mut out = Symbols {
        source: head.source.clone(),
        uh: head.uh,
        failed: if old.failed.is_empty() { head.failed } else { old.failed },
        symbols: head
            .symbols
            .into_iter()
            .filter(|s| !changed.contains(&s.file))
            .collect(),
        refs: Vec::new(),
    };
    let offset = out.symbols.len();
    out.symbols.extend(old.symbols);
    out.refs = old
        .refs
        .into_iter()
        .map(|mut r| {
            r.to.iter_mut().for_each(|t| *t += offset);
            r
        })
        .collect();
    out.symbols.truncate(MOST);
    out
}

/// uh's definitions and resolved references, as the page reads them.
pub fn from_index(index: &uhdiff_nav::Index) -> Symbols {
    let symbols: Vec<Symbol> = index
        .definitions()
        .iter()
        .map(|def| Symbol {
            name: def.name.clone(),
            qualified: def.qualified_name.clone(),
            kind: def.kind.as_str().into(),
            file: def.file.clone(),
            line: def.start_line,
            end: def.end_line,
            test: def.is_test,
            owners: None,
        })
        .collect();
    let kept = symbols.len();
    let refs = index
        .references()
        .iter()
        .filter_map(|r| {
            let to: Vec<usize> = r.targets.iter().copied().filter(|&t| t < kept).collect();
            (!to.is_empty()).then(|| Ref {
                file: r.file.clone(),
                line: r.line,
                name: r.name.clone(),
                to,
            })
        })
        .collect();
    Symbols {
        source: "uh".into(),
        uh: true,
        failed: String::new(),
        symbols,
        refs,
    }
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

/// Whether a file is in a language that definitions can be found in.
pub fn reads(path: &str) -> bool {
    !keywords(path).is_empty()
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

/// The constants a file declares at its top level, each with the lines it
/// covers, in the languages the scan knows them in.
pub fn constants(root: &Path, files: &[String]) -> Vec<Symbol> {
    let mut found = Vec::new();
    for path in files.iter().take(MOST_FILES) {
        let words = keywords(path);
        if !path.ends_with(".py") && !words.iter().any(|w| matches!(*w, "const" | "static")) {
            continue;
        }
        let full = root.join(path);
        if std::fs::metadata(&full).map(|m| m.len() > LARGEST).unwrap_or(true) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&full) else {
            continue;
        };
        found.extend(constants_in(path, &text));
    }
    found
}

fn constants_in(path: &str, text: &str) -> Vec<Symbol> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found: Vec<Symbol> = if path.ends_with(".py") {
        lines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| {
                // `LIMIT = 3` or `LIMIT: int = 3`, by Python's own habit of
                // naming constants in capitals.
                let name = line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next()?;
                let rest = line[name.len()..].trim_start();
                let named = name.starts_with(|c: char| c.is_ascii_uppercase()) && name == name.to_ascii_uppercase();
                let set = (rest.starts_with('=') && !rest.starts_with("==")) || rest.starts_with(':');
                (named && set).then(|| Symbol {
                    name: name.into(),
                    qualified: format!("{path}::{name}"),
                    kind: "const".into(),
                    file: path.into(),
                    line: i as u32 + 1,
                    end: i as u32 + 1,
                    test: false,
                    owners: None,
                })
            })
            .collect()
    } else {
        scan_text(path, text)
            .into_iter()
            .filter(|s| matches!(s.kind.as_str(), "const" | "static"))
            .filter(|s| s.name != "_" && !lines[s.line as usize - 1].starts_with(char::is_whitespace))
            .collect()
    };
    for s in &mut found {
        s.end = last_line(&lines, s.line as usize - 1, path.ends_with(".rs")) as u32 + 1;
    }
    found
}

/// Where a declaration that starts at line `at` ends: the first line that
/// leaves no bracket open, so a table over many lines counts whole. Rust's
/// `'` starts a character or a lifetime; elsewhere it's a string's quote.
fn last_line(lines: &[&str], at: usize, rust: bool) -> usize {
    let mut open = 0i32;
    for (i, line) in lines.iter().enumerate().skip(at).take(2_000) {
        let line: Vec<char> = line.chars().collect();
        let mut quoted = None;
        let mut k = 0;
        while let Some(&c) = line.get(k) {
            let next = line.get(k + 1).copied();
            match (quoted, c) {
                (Some(_), '\\') => k += 1,
                (Some(q), c) if c == q => quoted = None,
                (Some(_), _) => {}
                (None, '\'') if rust => {
                    if next == Some('\\') {
                        k += 3;
                    } else if line.get(k + 2) == Some(&'\'') {
                        k += 2;
                    }
                }
                (None, '"' | '`' | '\'') => quoted = Some(c),
                (None, '/') if next == Some('/') => break,
                (None, '(' | '[' | '{') => open += 1,
                (None, ')' | ']' | '}') => open -= 1,
                _ => {}
            }
            k += 1;
        }
        if open <= 0 {
            return i;
        }
    }
    at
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
            test: false,
            owners: None,
        });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn uh_failing_or_taking_too_long_is_an_answer() {
        use std::process::Command;
        use std::time::{Duration, Instant};
        let ask = |script: &str, longest| {
            let mut sh = Command::new("sh");
            apart::ask::<Symbols>("uh", sh.args(["-c", script]), Vec::new(), longest)
        };
        let minute = Duration::from_secs(60);
        let stopped = ask("kill -ABRT $$", minute).unwrap_err();
        assert!(stopped.contains("uh stopped"), "{stopped}");
        let started = Instant::now();
        let late = ask("exec sleep 60", Duration::from_millis(200)).unwrap_err();
        assert!(late.contains("didn't finish"), "{late}");
        assert!(started.elapsed() < Duration::from_secs(20));
        assert!(ask("echo hello", minute).is_err());
        let some = r#"{"source":"uh","uh":true,"symbols":[],"refs":[]}"#;
        assert_eq!(ask(&format!("echo '{some}'"), minute).unwrap().source, "uh");
    }

    #[test]
    fn uh_resolves_names_and_the_scan_covers_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/lib.rs"),
            "mod util;\npub struct Pool;\n\nimpl Pool {\n    pub fn run(&self) {\n        self.copy();\n        util::copy();\n    }\n\n    fn copy(&self) {}\n}\n",
        )
        .unwrap();
        std::fs::write(root.join("src/util.rs"), "pub fn copy() {}\n").unwrap();
        std::fs::write(root.join("app.rb"), "class Shop\n  def open\n  end\nend\n").unwrap();
        let files: Vec<String> = ["src/lib.rs", "src/util.rs", "app.rb"].map(String::from).into();
        let found = find(root, &files, true);
        assert_eq!(found.source, "uh");
        assert!(found.uh);
        let at = |file: &str, line: u32| {
            found
                .symbols
                .iter()
                .position(|s| s.file == file && s.line == line)
                .unwrap_or_else(|| panic!("nothing at {file}:{line} in {:?}", found.symbols))
        };
        assert_eq!(found.symbols[at("src/lib.rs", 2)].kind, "struct");
        // `self.copy()` is Pool's copy, `util::copy()` the other one.
        let refs: Vec<(u32, &str, &[usize])> = found
            .refs
            .iter()
            .filter(|r| r.file == "src/lib.rs")
            .map(|r| (r.line, r.name.as_str(), r.to.as_slice()))
            .collect();
        assert!(refs.contains(&(6, "copy", &[at("src/lib.rs", 10)][..])), "{refs:?}");
        assert!(refs.contains(&(7, "copy", &[at("src/util.rs", 1)][..])), "{refs:?}");
        // Ruby isn't uh's, so the scan finds its definitions.
        assert_eq!(found.symbols[at("app.rb", 1)].name, "Shop");
        assert_eq!(found.symbols[at("app.rb", 2)].name, "open");

        // With uh off, everything comes from the scan, and nothing is
        // resolved.
        let scanned = find(root, &files, false);
        assert_eq!(scanned.source, "scan");
        assert!(!scanned.uh);
        assert!(scanned.refs.is_empty());
        assert!(
            scanned
                .symbols
                .iter()
                .any(|s| s.file == "src/lib.rs" && s.name == "run")
        );
    }

    #[test]
    fn at_the_base_a_changed_file_reads_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let (head_dir, base_dir) = (dir.path().join("head"), dir.path().join("base"));
        std::fs::create_dir_all(head_dir.join("src")).unwrap();
        std::fs::create_dir_all(base_dir.join("src")).unwrap();
        // The change moved `copy` down and kept `util` as it was.
        std::fs::write(head_dir.join("src/lib.rs"), "mod util;\n\n\n\npub fn copy() {}\n").unwrap();
        std::fs::write(head_dir.join("src/util.rs"), "pub fn helper() {}\n").unwrap();
        std::fs::write(
            base_dir.join("src/lib.rs"),
            "mod util;\npub fn copy() {\n    util::helper();\n}\n",
        )
        .unwrap();
        let files: Vec<String> = ["src/lib.rs", "src/util.rs"].map(String::from).into();
        let head = find(&head_dir, &files, false);
        let changed: HashSet<String> = ["src/lib.rs".to_string()].into();
        let old = find(&base_dir, &["src/lib.rs".to_string()], false);
        let base = on_base(head, old, &changed);
        let copy: Vec<u32> = base
            .symbols
            .iter()
            .filter(|s| s.name == "copy")
            .map(|s| s.line)
            .collect();
        assert_eq!(copy, [2], "the base's line, not the head's: {:?}", base.symbols);
        assert!(
            base.symbols
                .iter()
                .any(|s| s.name == "helper" && s.file == "src/util.rs")
        );
    }

    #[test]
    fn tests_are_marked_and_constants_found_in_uhs_files() {
        let dir = tempfile::tempdir().unwrap();
        let text = "pub const LIMIT: usize = 3;\nconst WORDS: &[&str] = &[\n    \"a[\",\n    \"b\",\n];\n\npub fn run() {\n    const INNER: u8 = 1;\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn it_runs() {\n        super::run();\n    }\n}\n";
        std::fs::write(dir.path().join("lib.rs"), text).unwrap();
        let found = find(dir.path(), &["lib.rs".to_string()], true);
        let seen: Vec<(&str, &str, u32, u32, bool)> = found
            .symbols
            .iter()
            .map(|s| (s.name.as_str(), s.kind.as_str(), s.line, s.end, s.test))
            .collect();
        assert_eq!(
            seen,
            [
                ("run", "function", 7, 9, false),
                ("it_runs", "function", 13, 16, true),
                ("LIMIT", "const", 1, 1, false),
                ("WORDS", "const", 2, 5, false),
            ]
        );
    }

    #[test]
    fn a_constant_ends_where_its_brackets_close() {
        let end = |text: &str, rust: bool| last_line(&text.lines().collect::<Vec<_>>(), 0, rust);
        assert_eq!(end("const OPEN: char = '[';\nfn a() {}\n", true), 0);
        assert_eq!(
            end("const A: &'static [&'static str] = &[\n  \"x\", // ]\n];\n", true),
            2
        );
        assert_eq!(end("const a = ['(',\n  1]\n", false), 1);
    }

    #[test]
    fn pythons_constants_are_its_names_in_capitals() {
        let found = constants_in(
            "a.py",
            "LIMIT = 3\nNAMES: list = [\n    1,\n]\nlimit = 4\nX == 1\nclass A:\n    IN = 2\n",
        );
        let seen: Vec<(&str, u32, u32)> = found.iter().map(|s| (s.name.as_str(), s.line, s.end)).collect();
        assert_eq!(seen, [("LIMIT", 1, 1), ("NAMES", 2, 4)]);
    }

    #[test]
    fn scans_definitions_and_skips_locals() {
        let text = "pub fn retry() {\n    let x = 1;\n    fn inner() {}\n}\npub(crate) struct Pool;\n// fn not_this\n";
        let found = scan_text("src/lib.rs", text);
        let names: Vec<_> = found.iter().map(|s| (s.name.as_str(), s.line)).collect();
        assert_eq!(names, [("retry", 1), ("inner", 3), ("Pool", 5)]);
    }
}
