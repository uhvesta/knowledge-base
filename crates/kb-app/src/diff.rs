//! What a version changed in a note, line by line, as the history screen
//! shows it.

use similar::{ChangeTag, TextDiff};

/// Unchanged lines kept around each change.
const CONTEXT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Same,
    Added,
    Removed,
}

/// One line of the unified view, numbered as it reads on its side: a
/// removed line by its old number, every other line by its new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    pub number: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Line(Line),
    /// Unchanged lines left out between two changes.
    Gap(usize),
}

/// The changed lines of `new` against `old`, with a few unchanged lines
/// around each change.
pub fn unified(old: &str, new: &str) -> Vec<Row> {
    let diff = TextDiff::from_lines(old, new);
    let mut rows = Vec::new();
    let mut shown_until = 0;
    for group in diff.grouped_ops(CONTEXT) {
        let Some(first) = group.first() else { continue };
        let starts = first.old_range().start;
        if starts > shown_until {
            rows.push(Row::Gap(starts - shown_until));
        }
        for op in &group {
            for change in diff.iter_changes(op) {
                let text = change.value().trim_end_matches(['\n', '\r']).to_string();
                let (kind, number) = match change.tag() {
                    ChangeTag::Equal => (Kind::Same, change.new_index()),
                    ChangeTag::Insert => (Kind::Added, change.new_index()),
                    ChangeTag::Delete => (Kind::Removed, change.old_index()),
                };
                rows.push(Row::Line(Line {
                    kind,
                    number: number.map_or(0, |n| n + 1),
                    text,
                }));
            }
        }
        shown_until = group.last().map_or(starts, |op| op.old_range().end);
    }
    let total = old.lines().count();
    if !rows.is_empty() && total > shown_until {
        rows.push(Row::Gap(total - shown_until));
    }
    rows
}

/// Lines added and removed.
pub fn stat(old: &str, new: &str) -> (usize, usize) {
    let diff = TextDiff::from_lines(old, new);
    diff.iter_all_changes()
        .fold((0, 0), |(added, removed), change| match change.tag() {
            ChangeTag::Insert => (added + 1, removed),
            ChangeTag::Delete => (added, removed + 1),
            ChangeTag::Equal => (added, removed),
        })
}

/// One row of the side-by-side view: the old line on the left, the new on
/// the right, either missing where a change only adds or only removes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pair {
    Lines(Option<Line>, Option<Line>),
    Gap(usize),
}

/// The unified rows laid out side by side: a run of removed lines pairs up
/// with the run of added lines after it.
pub fn side_by_side(rows: &[Row]) -> Vec<Pair> {
    let mut pairs = Vec::new();
    let mut removed: Vec<Line> = Vec::new();
    let mut added: Vec<Line> = Vec::new();
    let flush = |pairs: &mut Vec<Pair>, removed: &mut Vec<Line>, added: &mut Vec<Line>| {
        let n = removed.len().max(added.len());
        let mut left = removed.drain(..);
        let mut right = added.drain(..);
        for _ in 0..n {
            pairs.push(Pair::Lines(left.next(), right.next()));
        }
    };
    for row in rows {
        match row {
            Row::Line(line) if line.kind == Kind::Removed => {
                if !added.is_empty() {
                    flush(&mut pairs, &mut removed, &mut added);
                }
                removed.push(line.clone());
            }
            Row::Line(line) if line.kind == Kind::Added => added.push(line.clone()),
            Row::Line(line) => {
                flush(&mut pairs, &mut removed, &mut added);
                pairs.push(Pair::Lines(Some(line.clone()), Some(line.clone())));
            }
            Row::Gap(n) => {
                flush(&mut pairs, &mut removed, &mut added);
                pairs.push(Pair::Gap(*n));
            }
        }
    }
    flush(&mut pairs, &mut removed, &mut added);
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Gap(n) => format!("…{n}"),
                Row::Line(l) => format!(
                    "{}{} {}",
                    match l.kind {
                        Kind::Same => ' ',
                        Kind::Added => '+',
                        Kind::Removed => '-',
                    },
                    l.number,
                    l.text
                ),
            })
            .collect()
    }

    #[test]
    fn a_changed_line_shows_with_its_context_and_numbers() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
        let new = "a\nb\nc\nd\ne\nF\ng\nh\ni\nj\n";
        assert_eq!(
            kinds(&unified(old, new)),
            [
                "…2", " 3 c", " 4 d", " 5 e", "-6 f", "+6 F", " 7 g", " 8 h", " 9 i", "…1"
            ]
        );
        assert_eq!(stat(old, new), (1, 1));
    }

    #[test]
    fn a_new_note_is_all_added_and_the_same_text_is_no_rows() {
        assert_eq!(kinds(&unified("", "x\ny\n")), ["+1 x", "+2 y"]);
        assert!(unified("x\n", "x\n").is_empty());
        assert_eq!(stat("", "x\ny\n"), (2, 0));
    }

    #[test]
    fn side_by_side_pairs_removed_lines_with_the_added_ones_after_them() {
        let rows = unified("a\nb\nc\n", "a\nB\nB2\nc\n");
        let pairs = side_by_side(&rows);
        let text = |l: &Option<Line>| l.as_ref().map(|l| l.text.clone()).unwrap_or_default();
        let got: Vec<(String, String)> = pairs
            .iter()
            .map(|p| match p {
                Pair::Lines(l, r) => (text(l), text(r)),
                Pair::Gap(_) => ("…".into(), "…".into()),
            })
            .collect();
        assert_eq!(
            got,
            [
                ("a".into(), "a".into()),
                ("b".into(), "B".into()),
                (String::new(), "B2".into()),
                ("c".into(), "c".into())
            ]
        );
    }
}
