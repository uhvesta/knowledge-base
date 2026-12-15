//! Compacting part of a note into a pill. The text moves out of the note
//! into a file of its own, kept beside it in the vault, and a pill in the
//! note points to it:
//!
//! ```markdown
//! {{compacted:a3f9c2|Run 1 results: B was 12% faster}}
//! ```
//!
//! A pill goes at the bottom of the note at first, and can be moved
//! anywhere in it, even into a sentence. Its text can hold other pills.
//! Nothing reads a pill's text without asking for it: the app opens it on
//! a click, and an agent runs `kb expand`.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::note::{heading_key, heading_level};

/// Where compacted text is kept, one folder per note id.
pub const COMPACTED_DIR: &str = ".kb/compacted";

const OPEN: &str = "{{compacted:";
const CLOSE: &str = "}}";

/// A pill in some text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pill {
    /// What names the compacted text it points to.
    pub id: String,
    /// What it says: a summary, or the heading it was.
    pub label: String,
    /// Where the pill is in the text, in bytes.
    #[serde(skip)]
    pub span: Range<usize>,
}

/// The file a note's pill points to, from the vault's root.
pub fn path(note: &str, pill: &str) -> String {
    format!("{COMPACTED_DIR}/{note}/{pill}.md")
}

/// The pill's markdown.
pub fn token(id: &str, label: &str) -> String {
    // A label is one line, with nothing that would end the pill early.
    let label = label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("}}", "} }");
    format!("{OPEN}{id}|{label}{CLOSE}")
}

fn is_fence(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("```") || trimmed.starts_with("~~~")
}

fn is_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// The pills in some text, in order, leaving out code blocks.
pub fn pills(text: &str) -> Vec<Pill> {
    let mut out = Vec::new();
    let mut at = 0;
    let mut fence = false;
    for line in text.split_inclusive('\n') {
        if is_fence(line) {
            fence = !fence;
        } else if !fence {
            let mut from = 0;
            while let Some(start) = line[from..].find(OPEN).map(|i| from + i) {
                let inner = start + OPEN.len();
                let Some(end) = line[inner..].find(CLOSE).map(|i| inner + i) else {
                    break;
                };
                let inside = &line[inner..end];
                let (id, label) = inside.split_once('|').unwrap_or((inside, ""));
                let id = id.trim();
                if is_id(id) {
                    out.push(Pill {
                        id: id.to_string(),
                        label: label.trim().to_string(),
                        span: at + start..at + end + CLOSE.len(),
                    });
                }
                from = end + CLOSE.len();
            }
        }
        at += line.len();
    }
    out
}

/// Why a part couldn't be compacted or opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompactError {
    /// No heading by that name; these are the headings there are.
    NoHeading(Vec<String>),
    /// Nothing under it to compact.
    Empty,
    /// No pill by that id or label; these are the ones there are.
    NoPill(Vec<Pill>),
}

/// What comes out of a note when part of it is compacted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    /// The note's body without it.
    pub body: String,
    /// The text that came out.
    pub text: String,
    /// The heading it was under, when it was a section.
    pub heading: Option<String>,
}

/// A body's lines, each with the byte where it starts.
fn lines(body: &str) -> Vec<(usize, &str)> {
    let mut at = 0;
    body.split_inclusive('\n')
        .map(|line| {
            let start = at;
            at += line.len();
            (start, line.trim_end_matches(['\n', '\r']))
        })
        .collect()
}

/// Takes the section under `heading`, heading and all, out of a body; or
/// with no heading everything in it but a first heading that repeats the
/// title.
pub fn cut(body: &str, heading: Option<&str>, title: &str) -> Result<Cut, CompactError> {
    let lines = lines(body);
    let (from, to, name) = match heading {
        Some(wanted) => {
            let wanted = heading_key(wanted);
            let mut fence = false;
            let mut found: Option<(usize, usize)> = None;
            let mut end = lines.len();
            let mut headings = Vec::new();
            for (i, (_, line)) in lines.iter().enumerate() {
                if is_fence(line) {
                    fence = !fence;
                    continue;
                }
                if fence {
                    continue;
                }
                let Some((level, text)) = heading_level(line) else {
                    continue;
                };
                match found {
                    None if heading_key(text) == wanted => found = Some((i, level)),
                    Some((_, at_level)) if end == lines.len() && level <= at_level => end = i,
                    _ => {}
                }
                headings.push(text.trim().trim_end_matches('#').trim().to_string());
            }
            let (at, _) = found.ok_or(CompactError::NoHeading(headings))?;
            let name = heading_level(lines[at].1).map(|(_, text)| text.trim().trim_end_matches('#').trim().to_string());
            (at, end, name)
        }
        None => {
            let first = lines.iter().position(|(_, l)| !l.trim().is_empty());
            let skip = first.filter(|&i| {
                heading_level(lines[i].1)
                    .is_some_and(|(level, text)| level == 1 && heading_key(text) == heading_key(title))
            });
            (skip.map_or(0, |i| i + 1), lines.len(), None)
        }
    };
    let start = lines.get(from).map_or(body.len(), |(at, _)| *at);
    let end = lines.get(to).map_or(body.len(), |(at, _)| *at);
    let text = body[start..end].trim_matches('\n').to_string();
    // A heading alone has nothing under it to keep.
    let only_heading = name.is_some() && text.lines().filter(|l| !l.trim().is_empty()).count() <= 1;
    if text.trim().is_empty() || only_heading {
        return Err(CompactError::Empty);
    }
    let before = body[..start].trim_end_matches('\n');
    let after = body[end..].trim_start_matches('\n');
    let body = match (before.is_empty(), after.is_empty()) {
        (true, _) => after.to_string(),
        (false, true) => format!("{before}\n"),
        (false, false) => format!("{before}\n\n{after}"),
    };
    Ok(Cut {
        body,
        text,
        heading: name,
    })
}

/// Puts a pill at the bottom of a body.
pub fn place(body: &str, pill: &str) -> String {
    let body = body.trim_end();
    if body.is_empty() {
        format!("{pill}\n")
    } else {
        format!("{body}\n\n{pill}\n")
    }
}

/// The pill in `text` that `which` names: its id, or its label.
pub fn find(text: &str, which: &str) -> Option<Pill> {
    let which = which.trim();
    let all = pills(text);
    all.iter()
        .find(|p| p.id == which)
        .or_else(|| {
            let key = heading_key(which);
            all.iter().find(|p| !key.is_empty() && heading_key(&p.label) == key)
        })
        .cloned()
}

/// Puts compacted text back where its pill is. A pill on a line of its
/// own gives way to the text; one inside a sentence ends the paragraph
/// there, and the text follows it.
pub fn restore(text: &str, pill: &Pill, content: &str) -> String {
    let line_start = text[..pill.span.start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[pill.span.end..]
        .find('\n')
        .map_or(text.len(), |i| pill.span.end + i);
    let content = content.trim_matches('\n');
    let before_pill = text[line_start..pill.span.start].trim();
    let after_pill = text[pill.span.end..line_end].trim();
    let mut middle = String::new();
    if !before_pill.is_empty() {
        middle.push_str(before_pill);
        middle.push_str("\n\n");
    }
    middle.push_str(content);
    if !after_pill.is_empty() {
        middle.push_str("\n\n");
        middle.push_str(after_pill);
    }
    let before = text[..line_start].trim_end_matches('\n');
    let after = text[line_end..].trim_start_matches('\n');
    let mut out = String::with_capacity(text.len() + content.len());
    if !before.is_empty() {
        out.push_str(before);
        out.push_str("\n\n");
    }
    out.push_str(&middle);
    out.push('\n');
    if !after.is_empty() {
        out.push('\n');
        out.push_str(after);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = "# A\n\nIntro.\n\n## Run 1\n\nrows\n\n### Detail\n\nx\n\n## Run 2\n\nlatest\n";

    #[test]
    fn a_section_comes_out_whole_and_goes_back_where_its_pill_is() {
        let cut = cut(BODY, Some("run 1"), "A").unwrap();
        assert_eq!(cut.heading.as_deref(), Some("Run 1"));
        assert_eq!(cut.text, "## Run 1\n\nrows\n\n### Detail\n\nx");
        assert_eq!(cut.body, "# A\n\nIntro.\n\n## Run 2\n\nlatest\n");
        let pill = token("a1b2", "Run 1: two rows");
        let body = place(&cut.body, &pill);
        assert_eq!(
            body,
            "# A\n\nIntro.\n\n## Run 2\n\nlatest\n\n{{compacted:a1b2|Run 1: two rows}}\n"
        );
        let found = pills(&body);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "a1b2");
        assert_eq!(found[0].label, "Run 1: two rows");
        assert_eq!(find(&body, "a1b2"), find(&body, "run 1: two rows"));
        let back = restore(&body, &found[0], &cut.text);
        assert_eq!(
            back,
            "# A\n\nIntro.\n\n## Run 2\n\nlatest\n\n## Run 1\n\nrows\n\n### Detail\n\nx\n"
        );
    }

    #[test]
    fn everything_so_far_comes_out_with_its_pills_inside() {
        let first = cut(BODY, Some("Run 1"), "A").unwrap();
        let body = place(&first.body, &token("a1", "Run 1"));
        let all = cut(&body, None, "A").unwrap();
        assert_eq!(all.body, "# A\n");
        assert!(all.text.ends_with("{{compacted:a1|Run 1}}"), "{}", all.text);
        assert_eq!(pills(&all.text).len(), 1);
        let body = place(&all.body, &token("b2", "Everything"));
        assert_eq!(body, "# A\n\n{{compacted:b2|Everything}}\n");
    }

    #[test]
    fn a_pill_in_a_sentence_opens_between_its_two_halves() {
        let text = "Before.\n\nSee {{compacted:c3|old runs}} for the numbers.\n\nAfter.\n";
        let pill = &pills(text)[0];
        assert_eq!(
            restore(text, pill, "rows"),
            "Before.\n\nSee\n\nrows\n\nfor the numbers.\n\nAfter.\n"
        );
    }

    #[test]
    fn says_what_there_is_when_nothing_matches() {
        assert_eq!(
            cut(BODY, Some("Nope"), "A"),
            Err(CompactError::NoHeading(vec![
                "A".into(),
                "Run 1".into(),
                "Detail".into(),
                "Run 2".into()
            ]))
        );
        assert_eq!(
            cut("## Empty\n\n## Next\n\nx\n", Some("Empty"), "A"),
            Err(CompactError::Empty)
        );
        assert_eq!(cut("# A\n", None, "A"), Err(CompactError::Empty));
        assert!(find(BODY, "x").is_none());
    }

    #[test]
    fn pills_in_code_are_text_and_labels_stay_one_line() {
        assert!(pills("```\n{{compacted:a1|x}}\n```\n").is_empty());
        assert_eq!(token("a1", "two\nlines }} here"), "{{compacted:a1|two lines } } here}}");
    }
}
