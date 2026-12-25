//! What each kind of name in Rust code leads to. The code marks a name to ask
//! about with `$1`, `$2`… right before it, and where it's defined with `^1`.

use rb_names::{Index, Name};

/// Takes the marks out of `text`: the text, and each mark's kind, number, line
/// and column.
fn marks(text: &str) -> (String, Vec<(char, u32, u32, u32)>) {
    let mut out = String::new();
    let mut found = Vec::new();
    let mut chars = text.chars().peekable();
    let (mut line, mut col) = (1, 0);
    while let Some(c) = chars.next() {
        if matches!(c, '$' | '^') && chars.peek().is_some_and(char::is_ascii_digit) {
            let mut n = 0;
            while let Some(d) = chars.peek().and_then(|d| d.to_digit(10)) {
                n = n * 10 + d;
                chars.next();
            }
            found.push((c, n, line, col));
            continue;
        }
        out.push(c);
        if c == '\n' {
            line += 1;
            col = 0;
        } else {
            col += c.len_utf8() as u32;
        }
    }
    (out, found)
}

struct Read {
    index: Index,
    asked: Vec<(u32, String, u32, u32)>,
    defined: Vec<(u32, String, u32, u32)>,
}

fn read(files: &[(&str, &str)]) -> Read {
    let (mut asked, mut defined, mut plain) = (vec![], vec![], vec![]);
    for (path, text) in files {
        let (text, found) = marks(text);
        for (kind, n, line, col) in found {
            if kind == '$' { &mut asked } else { &mut defined }.push((n, path.to_string(), line, col));
        }
        plain.push((path.to_string(), text));
    }
    Read {
        index: Index::new(plain),
        asked,
        defined,
    }
}

impl Read {
    fn name(&self, n: u32) -> Vec<Name> {
        self.asked
            .iter()
            .filter(|a| a.0 == n)
            .map(|(_, path, line, col)| {
                self.index
                    .names(path)
                    .into_iter()
                    .find(|x| (x.line, x.col) == (*line, *col))
                    .unwrap_or_else(|| panic!("nothing is read at {path}:{line}:{col}"))
            })
            .collect()
    }
}

/// Every `$n` leads to every `^n`, and nowhere else, for certain.
fn leads(files: &[(&str, &str)]) {
    let read = read(files);
    let mut all: Vec<u32> = read.asked.iter().map(|a| a.0).collect();
    all.dedup();
    assert!(!all.is_empty());
    for n in all {
        let mut want: Vec<(String, u32, u32)> = read
            .defined
            .iter()
            .filter(|d| d.0 == n)
            .map(|d| (d.1.clone(), d.2, d.3))
            .collect();
        want.sort();
        for name in read.name(n) {
            let mut got: Vec<(String, u32, u32)> = name
                .answer
                .to
                .iter()
                .map(|&d| read.index.place(d))
                .map(|p| (p.path, p.line, p.col))
                .collect();
            got.sort();
            assert_eq!(got, want, "${n} at line {}", name.line);
            assert!(!name.answer.guess, "${n} is known, not guessed");
        }
    }
}

#[test]
fn a_variable_is_the_nearest_one_above() {
    leads(&[(
        "src/lib.rs",
        "fn f(^1query: &str) -> usize {
    let ^2query = $1query.trim();
    if $2query.is_empty() {
        let ^3query = 1;
        return $3query;
    }
    $2query.len()
}
",
    )]);
}

#[test]
fn patterns_closures_and_loops_name_variables() {
    leads(&[(
        "src/lib.rs",
        "struct P { ^1a: u32, ^2b: u32 }
fn f(ps: Vec<P>, one: Option<u32>) {
    for ^3p in &ps { $3p.$1a; }
    ps.iter().map(|^4q| $4q.$2b).count();
    if let Some(^5n) = one && $5n > 1 { $5n; }
    let Some(^6m) = one else { return };
    match one { Some(^7k) if $7k > 0 => $7k, _ => $6m };
    let P { $1a: ^8x, .. } = ps[0];
    $8x;
}
",
    )]);
}

#[test]
fn a_member_belongs_to_the_type_before_it() {
    leads(&[(
        "src/lib.rs",
        "struct One { ^1id: u32 }
struct Two { ^2id: u32, one: Vec<One> }
impl One { fn ^3go(&self) -> u32 { self.$1id } }
impl Two { fn ^4go(&self) -> Option<&One> { self.one.first() } }
fn f(two: &Two) {
    two.$2id;
    two.$4go().unwrap().$1id;
    for o in two.one.iter().filter(|o| o.$1id > 1) { o.$3go(); }
}
",
    )]);
}

#[test]
fn variants_constants_and_modules() {
    leads(&[
        (
            "src/lib.rs",
            "mod shape;
use $1shape::{Kind, $2LIMIT};
fn f(k: Kind) -> u32 {
    match k {
        Kind::$3Round => $2LIMIT,
        Kind::$4Square { ^6side } => $6side,
    }
}
",
        ),
        (
            "src/shape.rs",
            "^1pub const ^2LIMIT: u32 = 3;
pub enum Kind { ^3Round, ^4Square { side: u32 } }
",
        ),
    ]);
}

#[test]
fn other_crates_of_the_checkout() {
    leads(&[
        ("a/Cargo.toml", "[package]\nname = \"the-a\"\n"),
        ("a/src/lib.rs", "pub fn ^1hello() {}\npub mod deep;\n"),
        (
            "a/src/deep.rs",
            "pub struct ^2Thing;\nimpl Thing { pub fn ^3new() -> Self { Thing } }\n",
        ),
        ("b/Cargo.toml", "[package]\nname = \"b\"\n"),
        (
            "b/src/main.rs",
            "use the_a::deep::Thing;\nfn main() { the_a::$1hello(); $2Thing::$3new(); }\n",
        ),
    ]);
}

#[test]
fn names_inside_macros_and_format_strings() {
    leads(&[(
        "src/lib.rs",
        "fn f(^1count: u32) {
    println!(\"{} {$1count}\", $1count);
    assert_eq!($1count, 1);
    vec![$1count];
}
",
    )]);
}

#[test]
fn what_isnt_in_the_checkout_says_so() {
    let read = read(&[(
        "src/lib.rs",
        "use std::collections::$1HashMap;
fn f(s: $2String) { s.$3trim(); $4Some(1); }
struct Other;
impl Other { fn trim(&self) {} }
",
    )]);
    for n in 1..=4 {
        for name in read.name(n) {
            assert!(
                name.answer.outside && name.answer.to.is_empty(),
                "${n}: {:?}",
                name.answer
            );
        }
    }
}

#[test]
fn a_member_of_something_unknown_is_a_guess_or_nothing() {
    let read = read(&[(
        "src/lib.rs",
        "struct One;
impl One { fn turn(&self) {} }
fn f(x: other::Thing) { x.$1turn(); x.$2nowhere(); }
",
    )]);
    let turn = &read.name(1)[0].answer;
    assert!(turn.to.is_empty() || turn.guess, "never passed off as known: {turn:?}");
    let nowhere = &read.name(2)[0].answer;
    assert!(nowhere.to.is_empty() && nowhere.outside, "{nowhere:?}");
}

/// Code half written, or nested past all sense, still answers.
#[test]
fn broken_and_deep_code_ends() {
    let deep = format!("fn f() {{ {}1{} }}\n", "(".repeat(20_000), ")".repeat(20_000));
    let circle = "type A = B;\ntype B = A;\nfn f(a: A) { a.x.y(); }\nstruct S<T>(T);\nimpl<T> std::ops::Deref for S<T> { type Target = S<S<T>>; }\nfn g(s: S<u8>) { s.nope.more(); }\n";
    for text in [
        "fn f( { let x = ; x.",
        deep.as_str(),
        circle,
        "\u{feff}fn é(ü: u8) { ü; }",
    ] {
        let index = Index::new(vec![("src/lib.rs".into(), text.into())]);
        index.names("src/lib.rs");
    }
}
