//! Code marks a name to ask about with `$1`, `$2`… right before it, and where
//! it's defined with `^1`.

#![allow(dead_code)]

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

pub struct Read {
    pub index: Index,
    asked: Vec<(u32, String, u32, u32)>,
    defined: Vec<(u32, String, u32, u32)>,
}

pub fn read(files: &[(&str, &str)]) -> Read {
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
    pub fn name(&self, n: u32) -> Vec<Name> {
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
pub fn leads(files: &[(&str, &str)]) {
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

/// A file's outline: each one's word, what it's in and its name, with a `*`
/// for a test.
pub fn outline(files: &[(&str, &str)], path: &str) -> Vec<String> {
    let all = read(files).index.listed(path);
    all.into_iter()
        .map(|l| {
            let owners = l.owners.join(".");
            let dot = if owners.is_empty() { "" } else { "." };
            let test = if l.test { "*" } else { "" };
            format!(
                "{test}{} {owners}{dot}{} {}-{}",
                l.word, l.place.name, l.place.line, l.end
            )
        })
        .collect()
}

/// Each method that others stand in for: its line and name, and their lines.
pub fn filled(read: &Read) -> Vec<String> {
    let mut all: Vec<String> = read
        .index
        .fills()
        .into_iter()
        .map(|(d, by)| {
            let at = read.index.place(d);
            let by: Vec<String> = by.iter().map(|&d| read.index.place(d).line.to_string()).collect();
            format!("{} {}: {}", at.line, at.name, by.join(" "))
        })
        .collect();
    all.sort();
    all
}
