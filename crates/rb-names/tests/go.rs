//! What each kind of name in Go code leads to.

mod common;

use common::{filled, leads, outline, read};

const MODULE: (&str, &str) = ("go.mod", "module example.com/shop\n\ngo 1.22\n");

#[test]
fn a_packages_files_share_names() {
    leads(&[
        MODULE,
        (
            "store/store.go",
            "package store

type ^1Store struct {
	^2rows map[string]*Row
	Log
}

func ^3New() (*$1Store, error) { return &$1Store{$2rows: map[string]*$4Row{}}, nil }

func (^5s *$1Store) ^6Get(id string) (*$4Row, bool) {
	row, ok := $5s.$2rows[id]
	return row, ok
}
",
        ),
        (
            "store/row.go",
            "package store

type ^4Row struct{ ^7Name string }

type Log struct{}

func (Log) ^8Print(text string) {}
",
        ),
        (
            "main.go",
            "package main

import \"example.com/shop/store\"

func main() {
	^9shop, err := store.$3New()
	if err != nil {
		return
	}
	shop.$8Print(\"up\")
	if ^10row, ok := $9shop.$6Get(\"a\"); ok {
		println($10row.$7Name)
	}
}
",
        ),
    ]);
}

#[test]
fn a_name_in_an_inner_block_is_its_own() {
    leads(&[
        MODULE,
        (
            "a.go",
            "package a

type Cat struct{ ^1Lives int }
type Dog struct{ ^2Tail bool }

func f(any interface{}, cats []Cat, pens map[string][]Dog) {
	^3n := 1
	if n := 2; n > 1 {
		n := 4
		_ = n
	}
	_ = $3n
	switch v := any.(type) {
	case Cat:
		_ = v.$1Lives
	case *Dog:
		_ = v.$2Tail
	}
	for _, c := range cats {
		_ = c.$1Lives
	}
	for _, dogs := range pens {
		_ = dogs[0].$2Tail
	}
}
",
        ),
    ]);
}

#[test]
fn generic_functions_give_what_they_are_given() {
    leads(&[
        MODULE,
        (
            "a.go",
            "package a

type Cat struct{ ^1Lives int }

func First[^2T any](all []$2T) $2T { return all[0] }

type Stack[T any] struct{ ^3items []T }

func (s *Stack[^4T]) ^5Pop() $4T { return s.$3items[0] }

func f(cats []Cat, stack *Stack[Cat]) {
	_ = First(cats).$1Lives
	_ = stack.$5Pop().$1Lives
}
",
        ),
    ]);
}

#[test]
fn a_name_for_each_system_leads_to_all_of_them() {
    leads(&[
        MODULE,
        ("a/open_unix.go", "package a\n\nfunc ^1open() {}\n"),
        ("a/open_windows.go", "package a\n\nfunc ^1open() {}\n"),
        ("a/a.go", "package a\n\nfunc Run() { $1open() }\n"),
    ]);
}

#[test]
fn gos_own_library_is_outside() {
    let read = read(&[
        MODULE,
        (
            "a.go",
            "package a\n\nimport \"strings\"\n\nfunc f(s $1string) { strings.$2TrimSpace(s); $3len(s) }\n",
        ),
    ]);
    for n in 1..=3 {
        assert!(read.name(n)[0].answer.outside, "${n}");
    }
}

#[test]
fn an_outline_has_whats_declared() {
    let files = [
        ("go.mod", "module a\n"),
        (
            "a.go",
            "package a

const Most = 3

var count = 0

type Row struct{ name string }

type Shape interface {
	Area(n int) int
}

func (r *Row) Area(n int) int {
	return n
}

func (c Other) Area() int { return 1 }

type Other struct{}

func Go() {}
",
        ),
        ("a_test.go", "package a\n\nfunc TestGo(t *testing.T) {}\n"),
    ];
    assert_eq!(
        outline(&files, "a.go"),
        [
            "const Most 3-3",
            "struct Row 7-7",
            "interface Shape 9-11",
            "declaration Shape.Area 10-10",
            "function Row.Area 13-15",
            "function Other.Area 17-17",
            "struct Other 19-19",
            "function Go 21-21",
        ]
    );
    assert_eq!(outline(&files, "a_test.go"), ["*function TestGo 3-3"]);
    // `Other`'s takes nothing, so it isn't a `Shape`.
    assert_eq!(filled(&read(&files)), ["10 Area: 13"]);
}
