//! What each kind of name in Rust code leads to.

mod common;

use common::{filled, leads, outline, read};
use rb_names::Index;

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

#[test]
fn an_outline_has_whats_declared() {
    let files = [
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        (
            "src/lib.rs",
            "mod row;
#[cfg(test)]
mod check;
const MOST: usize = 3;
static ALL: &[Row] = &[
    Row,
];
pub trait Draw { fn draw(&self); fn all(&self) { self.draw() } }
pub struct Row;
impl Draw for Row {
    fn draw(&self) {
        const PART: usize = 1;
        fn line() {}
        line();
    }
}
macro_rules! twice { ($a:expr) => { $a; $a } }
#[cfg(test)]
mod tests {
    fn help() {}
    #[test]
    fn draws() { help() }
}
",
        ),
        ("src/row.rs", "pub fn row() {}\n#[test]\nfn rows() {}\n"),
        ("src/check.rs", "pub fn check() {}\n"),
    ];
    assert_eq!(
        outline(&files, "src/lib.rs"),
        [
            "module row 1-1",
            "*module check 3-3",
            "const MOST 4-4",
            "static ALL 5-7",
            "interface Draw 8-8",
            "declaration Draw.draw 8-8",
            "function Draw.all 8-8",
            "struct Row 9-9",
            "function Row.draw 11-15",
            "function Row.draw.line 13-13",
            "function twice 17-17",
            "*function help 20-20",
            "*function draws 22-22",
        ]
    );
    assert_eq!(
        outline(&files, "src/row.rs"),
        ["function row 1-1", "*function rows 3-3"]
    );
    assert_eq!(outline(&files, "src/check.rs"), ["*function check 1-1"]);
}

#[test]
fn a_call_in_a_macro_counts() {
    let read = read(&[(
        "src/lib.rs",
        "fn ^1size() -> usize { 1 }
fn go() { println!(\"{}\", $1size()); assert_eq!($1size(), 1); [1].map($1next); }
fn next(a: usize) -> usize { a }
",
    )]);
    let runs: Vec<usize> = read.name(1).iter().map(|n| n.runs.len()).collect();
    assert_eq!(runs, [1, 1, 1]);
}

#[test]
fn a_list_is_of_what_goes_in_it() {
    leads(&[(
        "src/lib.rs",
        "#[derive(Clone, Default)]
pub struct Row { pub name: Name }
#[derive(Clone, Default)]
pub struct Name;
impl Name { fn ^1clear(&mut self) {} }
fn go(rows: Vec<Row>, one: Row) {
    let mut all = Vec::new();
    for row in &rows { all.push((1, row, 2)); }
    for (_, row, _) in &all { row.name.$1clear(); }
    for part in &all { part.1.name.$1clear(); }
    let mut by = HashMap::new();
    by.insert(\"a\", one.clone());
    by[\"a\"].name.$1clear();
    one.clone().name.$1clear();
    Row::default().name.$1clear();
    std::mem::take(&mut one).name.$1clear();
}
",
    )]);
}

#[test]
fn from_is_by_what_its_given() {
    leads(&[(
        "src/lib.rs",
        "struct A; struct B; struct Shape;
impl From<A> for Shape { fn ^1from(a: A) -> Shape { Shape } }
impl From<B> for Shape { fn ^2from(b: B) -> Shape { Shape } }
impl From<Shape> for String { fn ^3from(s: Shape) -> String { String::new() } }
fn go(a: A, b: B, s: Shape) { Shape::$1from(a); Shape::$2from(b); String::$3from(s); }
",
    )]);
    let read = read(&[(
        "src/lib.rs",
        "struct Shape;
impl From<Shape> for String { fn from(s: Shape) -> String { String::new() } }
fn go(n: u32) { String::$1from(\"a\"); Some(\"a\").map(String::$1from); }
",
    )]);
    for name in read.name(1) {
        assert!(name.answer.outside, "{:?}", name.answer);
    }
}

#[test]
fn a_methods_field_isnt_the_method() {
    leads(&[(
        "src/lib.rs",
        "struct Row { slug: String }
impl Row { fn ^1slug(&self) -> &str { &self.slug } }
fn go(row: Option<Row>) { row.map(Row::$1slug); }
",
    )]);
}

#[test]
fn a_traits_method_is_filled_by_its_impls() {
    let read = read(&[(
        "src/lib.rs",
        "trait Draw { fn draw(&self); }
struct A;
impl Draw for A { fn draw(&self) {} }
struct B;
impl Draw for B { fn draw(&self) {} }
",
    )]);
    assert_eq!(filled(&read), ["1 draw: 3 5"]);
}
