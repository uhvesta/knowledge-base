//! Compacting part of a note into a pill. The text moves out of the note
//! into a file of its own, kept beside it in the vault, and a pill in the
//! note points to it:
//!
//! ```markdown
//! {{compacted:a3f9c2|Run 1 results: B was 12% faster}}
//! ```
//!
//! A section's pill goes at the bottom of the note at first, and can be
//! moved anywhere in it, even into a sentence. Any other run of text, a
//! few words or a few lines, can be compacted where it is: its pill takes
//! its place. A pill's text can hold other pills.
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
    let mut label = label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("}}", "} }");
    if label.ends_with('}') {
        label.push(' ');
    }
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
    /// Nothing under it to compact.
    Empty,
    /// No pill by that id or label; these are the ones there are.
    NoPill(Vec<Pill>),
    /// The text to compact isn't in the note.
    NotFound,
    /// The text to compact is in the note this many times.
    Many(usize),
    /// Those lines aren't in the note, which has this many.
    NoLines(usize),
    /// The part would cut this pill in half.
    SplitsPill(Pill),
    /// The part starts, ends or is inside a code block, or would leave
    /// one open.
    InCode,
    /// The part isn't within the body, or splits a character.
    OutOfRange,
}

impl CompactError {
    /// Why a run of text couldn't be compacted where it is, for a person.
    pub fn why(&self) -> String {
        match self {
            CompactError::SplitsPill(pill) => format!(
                "That would cut the pill \"{}\" ({}) in half: take all of it or none of it.",
                pill.label, pill.id
            ),
            CompactError::InCode => "That would cut into a code block: take the whole block or text outside it.".into(),
            CompactError::OutOfRange => "That part isn't within the note's body.".into(),
            CompactError::NotFound => "That text isn't in the note.".into(),
            CompactError::Many(n) => format!("That text is in the note {n} times."),
            CompactError::NoLines(n) => format!("The note's body has {n} lines."),
            _ => "There's nothing but blank space there to compact.".into(),
        }
    }
}

/// A run of a note's body to compact where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    /// This exact text: its `occurrence`th time in the body, from 1, or
    /// its only one.
    Text { text: String, occurrence: Option<usize> },
    /// Whole lines of the body, from 1, both included.
    Lines { first: usize, last: usize },
    /// Bytes of the body.
    Span(Range<usize>),
}

impl Selection {
    /// Where in `body` the selection is, in bytes.
    pub fn locate(&self, body: &str) -> Result<Range<usize>, CompactError> {
        match self {
            Selection::Text { text, occurrence } => {
                if text.trim().is_empty() {
                    return Err(CompactError::Empty);
                }
                let at: Vec<usize> = body.match_indices(text.as_str()).map(|(i, _)| i).collect();
                let start = match (occurrence, at.len()) {
                    (_, 0) => return Err(CompactError::NotFound),
                    (None, 1) => at[0],
                    (None, n) => return Err(CompactError::Many(n)),
                    (Some(n), count) => match n.checked_sub(1).and_then(|i| at.get(i)) {
                        Some(&start) => start,
                        None => return Err(CompactError::Many(count)),
                    },
                };
                Ok(start..start + text.len())
            }
            Selection::Lines { first, last } => {
                let lines = lines(body);
                let count = lines.len();
                if *first == 0 || first > last || *last > count {
                    return Err(CompactError::NoLines(count));
                }
                let (start, _) = lines[first - 1];
                let (at, line) = lines[last - 1];
                Ok(start..at + line.len())
            }
            Selection::Span(span) => Ok(span.clone()),
        }
    }
}

/// What comes out of a body when a run of it is compacted where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanCut {
    /// The body with the pill where the text was.
    pub body: String,
    /// The text that came out, exactly.
    pub text: String,
    /// What the pill says.
    pub label: String,
}

/// Compacts the text at `span` of a body into the pill `id`, which takes
/// its place: on a line of its own when the span is whole lines, inside
/// the line when it's part of one. Blank space at either end of the span
/// stays in the body. Pills inside the span go with it.
pub fn cut_span(body: &str, span: Range<usize>, id: &str, summary: Option<&str>) -> Result<SpanCut, CompactError> {
    if span.start > span.end
        || span.end > body.len()
        || !body.is_char_boundary(span.start)
        || !body.is_char_boundary(span.end)
    {
        return Err(CompactError::OutOfRange);
    }
    let raw = &body[span.clone()];
    let text = raw.trim();
    if text.is_empty() {
        return Err(CompactError::Empty);
    }
    let start = span.start + (raw.len() - raw.trim_start().len());
    let end = start + text.len();
    let before = pills(body);
    if let Some(pill) = before
        .iter()
        .find(|p| (p.span.start < start && start < p.span.end) || (p.span.start < end && end < p.span.end))
    {
        return Err(CompactError::SplitsPill(pill.clone()));
    }
    // A fence inside the span must have its pair there too.
    let fences = lines(body)
        .into_iter()
        .filter(|&(at, line)| at >= start && at < end && is_fence(line))
        .count();
    if fences % 2 == 1 {
        return Err(CompactError::InCode);
    }
    let label = summary
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| first_words(text));
    let pill = token(id, &label);
    let out = format!("{}{pill}{}", &body[..start], &body[end..]);
    // The pill has to read as one, and every pill outside the span with it.
    let after = pills(&out);
    let kept = before
        .iter()
        .filter(|p| p.span.end <= start || p.span.start >= end)
        .count();
    if !after.iter().any(|p| p.id == id && p.span.start == start) || after.len() != kept + 1 {
        return Err(CompactError::InCode);
    }
    Ok(SpanCut {
        body: out,
        text: text.to_string(),
        label,
    })
}

/// What a to-do list's pill of finished items says.
pub fn done_todos_label(count: usize) -> String {
    match count {
        1 => "1 done to-do".to_string(),
        n => format!("{n} done to-dos"),
    }
}

/// Whether a pill is one that finished to-dos were compacted into.
pub fn is_done_todos(label: &str) -> bool {
    label
        .split_once(' ')
        .is_some_and(|(n, rest)| n.parse::<usize>().is_ok() && matches!(rest, "done to-do" | "done to-dos"))
}

/// What compacting a to-do list's finished items comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoneTodos {
    /// The body with the finished items gone and one pill at the top of
    /// the list in their place.
    pub body: String,
    /// What the pill points to: every finished item, earlier ones first.
    pub text: String,
    /// What the pill says.
    pub label: String,
    /// Earlier pills of finished items that this one takes in, by id.
    pub merged: Vec<String>,
}

/// Squashes the ticked items of a body's `## Todo` list into the pill `id`
/// at the top of the list, with the items of any earlier such pill
/// (`earlier` gives a pill's text by id) first, so the list keeps one.
/// Open items stay as they are, and new ones go on after them.
pub fn cut_done_todos(
    body: &str,
    id: &str,
    earlier: impl Fn(&str) -> Option<String>,
) -> Result<DoneTodos, CompactError> {
    use crate::note::{TODO_HEADING, section, todo_item};
    let lines: Vec<&str> = body.lines().collect();
    let (start, end) = section(&lines, TODO_HEADING).ok_or(CompactError::Empty)?;
    let mut done = Vec::new();
    let mut merged = Vec::new();
    let mut kept = Vec::new();
    for &line in &lines[start + 1..end] {
        if todo_item(line).is_some_and(|t| t.done) {
            done.push(line.trim_end());
            continue;
        }
        let only = pills(line);
        if only.len() == 1 && is_done_todos(&only[0].label) && line.trim() == &line[only[0].span.clone()] {
            merged.push(only[0].id.clone());
            continue;
        }
        kept.push(line);
    }
    if done.is_empty() {
        return Err(CompactError::Empty);
    }
    let mut parts: Vec<String> = merged
        .iter()
        .filter_map(|id| earlier(id))
        .map(|text| text.trim_matches('\n').to_string())
        .filter(|text| !text.is_empty())
        .collect();
    parts.push(done.join("\n"));
    let text = parts.join("\n");
    let count = text.lines().filter(|l| todo_item(l).is_some_and(|t| t.done)).count();
    let label = done_todos_label(count);
    let pill = token(id, &label);
    // The heading, a blank line, the pill, then the open items right under
    // it, so the list reads as one list.
    let open: Vec<&str> = kept.into_iter().skip_while(|l| l.trim().is_empty()).collect();
    let mut out: Vec<&str> = lines[..=start].to_vec();
    out.push("");
    out.push(&pill);
    let gap = open.last().is_none_or(|l| !l.trim().is_empty()) && end < lines.len();
    out.extend(open);
    if gap {
        out.push("");
    }
    out.extend(&lines[end..]);
    Ok(DoneTodos {
        body: out.join("\n") + "\n",
        text,
        label,
        merged,
    })
}

/// How many words of a compacted text its pill says when no summary does.
const LABEL_WORDS: usize = 6;

/// The first words of some markdown, without its markup, for a pill.
pub fn first_words(text: &str) -> String {
    let mut plain = String::new();
    let mut at = 0;
    for pill in pills(text) {
        plain.push_str(&text[at..pill.span.start]);
        plain.push_str(&pill.label);
        at = pill.span.end;
    }
    plain.push_str(&text[at..]);
    let words: Vec<&str> = plain
        .lines()
        .flat_map(|line| {
            let line = line.trim_start();
            let line = line.trim_start_matches(['#', '>', ' ']);
            let line = ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ "]
                .iter()
                .find_map(|marker| line.strip_prefix(marker))
                .unwrap_or(line);
            line.split_whitespace()
        })
        .map(|word| word.trim_matches(|c: char| matches!(c, '*' | '_' | '`' | '[' | ']' | '~' | '{' | '}')))
        .filter(|word| !word.is_empty())
        .collect();
    match words.len() {
        0 => "Compacted".to_string(),
        n if n <= LABEL_WORDS => words.join(" "),
        _ => format!("{}…", words[..LABEL_WORDS].join(" ")),
    }
}

/// What comes out of a note when part of it is compacted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    /// The note's body without it.
    pub body: String,
    /// The text that came out.
    pub text: String,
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

/// Takes everything so far out of a body, but a first heading that
/// repeats the title.
pub fn cut(body: &str, title: &str) -> Result<Cut, CompactError> {
    let lines = lines(body);
    let first = lines.iter().position(|(_, l)| !l.trim().is_empty());
    let skip = first.filter(|&i| {
        heading_level(lines[i].1).is_some_and(|(level, text)| level == 1 && heading_key(text) == heading_key(title))
    });
    let (from, to) = (skip.map_or(0, |i| i + 1), lines.len());
    let start = lines.get(from).map_or(body.len(), |(at, _)| *at);
    let end = lines.get(to).map_or(body.len(), |(at, _)| *at);
    let text = body[start..end].trim_matches('\n').to_string();
    if text.trim().is_empty() {
        return Err(CompactError::Empty);
    }
    let before = body[..start].trim_end_matches('\n');
    let after = body[end..].trim_start_matches('\n');
    let body = match (before.is_empty(), after.is_empty()) {
        (true, _) => after.to_string(),
        (false, true) => format!("{before}\n"),
        (false, false) => format!("{before}\n\n{after}"),
    };
    Ok(Cut { body, text })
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

/// Puts compacted text back where its pill is, exactly in its place: what
/// was compacted where it was comes back as it read. A section whose pill
/// was moved into a sentence ends the paragraph there, and the rest of the
/// sentence follows it.
pub fn restore(text: &str, pill: &Pill, content: &str) -> String {
    let line_start = text[..pill.span.start].rfind('\n').map_or(0, |i| i + 1);
    let content = content.trim_matches('\n');
    let block = content
        .lines()
        .next()
        .is_some_and(|first| heading_level(first).is_some() || is_fence(first));
    if !block || text[line_start..pill.span.start].trim().is_empty() {
        let mut out = String::with_capacity(text.len() + content.len());
        out.push_str(&text[..pill.span.start]);
        out.push_str(content);
        out.push_str(&text[pill.span.end..]);
        return out;
    }
    let line_end = text[pill.span.end..]
        .find('\n')
        .map_or(text.len(), |i| pill.span.end + i);
    let before_pill = text[line_start..pill.span.start].trim();
    let after_pill = text[pill.span.end..line_end].trim();
    let mut middle = String::new();
    middle.push_str(before_pill);
    middle.push_str("\n\n");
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
    fn a_section_compacted_by_an_older_version_goes_back_where_its_pill_is() {
        // Versions before 0.3.1 compacted a heading's section to the bottom.
        let cut = Cut {
            text: "## Run 1\n\nrows\n\n### Detail\n\nx".into(),
            body: "# A\n\nIntro.\n\n## Run 2\n\nlatest\n".into(),
        };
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
        let body = place("# A\n\nIntro.\n", &token("a1", "Run 1"));
        let all = cut(&body, "A").unwrap();
        assert_eq!(all.body, "# A\n");
        assert!(all.text.ends_with("{{compacted:a1|Run 1}}"), "{}", all.text);
        assert_eq!(pills(&all.text).len(), 1);
        let body = place(&all.body, &token("b2", "Everything"));
        assert_eq!(body, "# A\n\n{{compacted:b2|Everything}}\n");
    }

    #[test]
    fn a_section_moved_into_a_sentence_opens_between_its_two_halves() {
        let text = "Before.\n\nSee {{compacted:c3|old runs}} for the numbers.\n\nAfter.\n";
        let pill = &pills(text)[0];
        assert_eq!(
            restore(text, pill, "## Runs\n\nrows"),
            "Before.\n\nSee\n\n## Runs\n\nrows\n\nfor the numbers.\n\nAfter.\n"
        );
        assert_eq!(
            restore(text, pill, "rows"),
            "Before.\n\nSee rows for the numbers.\n\nAfter.\n"
        );
    }

    /// Compacts `span` of `body` into pill `id` and puts it back.
    fn round_trip(body: &str, span: Range<usize>) -> SpanCut {
        let cut = cut_span(body, span, "p1", None).unwrap();
        let pill = find(&cut.body, "p1").unwrap();
        assert_eq!(restore(&cut.body, &pill, &cut.text), body, "{cut:?}");
        cut
    }

    #[test]
    fn words_inside_a_sentence_become_a_pill_there_and_come_back_exactly() {
        let body = "# A\n\nWe tried **three** ways to cache it, and one stuck.\nNext line.\n";
        let start = body.find("tried").unwrap();
        let end = body.find(", and").unwrap();
        let cut = round_trip(body, start..end);
        assert_eq!(cut.text, "tried **three** ways to cache it");
        assert_eq!(cut.label, "tried three ways to cache it");
        assert_eq!(
            cut.body,
            "# A\n\nWe {{compacted:p1|tried three ways to cache it}}, and one stuck.\nNext line.\n"
        );
        // Blank space at the ends stays in the note.
        let cut = round_trip(body, start - 1..end);
        assert!(cut.body.contains("We {{compacted:"), "{}", cut.body);
    }

    #[test]
    fn whole_lines_leave_the_pill_on_a_line_of_its_own() {
        let body = "# A\n\nIntro.\n- one\n- two\n- three\nOutro.\n";
        let span = Selection::Lines { first: 4, last: 5 }.locate(body).unwrap();
        assert_eq!(&body[span.clone()], "- one\n- two");
        let cut = round_trip(body, span);
        assert_eq!(cut.body, "# A\n\nIntro.\n{{compacted:p1|one two}}\n- three\nOutro.\n");
        // A selection that takes the last line's newline along still
        // leaves the pill on its own line.
        let start = body.find("- one").unwrap();
        let end = body.find("- three").unwrap();
        let cut = round_trip(body, start..end);
        assert!(cut.body.contains("\n{{compacted:p1|one two}}\n- three"), "{}", cut.body);
        // A span over several paragraphs and a heading, from inside one
        // sentence to inside another.
        let body = "Start here, then more.\n\n## Mid\n\nlast part ends. Tail.\n";
        let start = body.find("then").unwrap();
        let end = body.find(" Tail").unwrap();
        let cut = round_trip(body, start..end);
        assert_eq!(
            cut.body,
            "Start here, {{compacted:p1|then more. Mid last part ends.}} Tail.\n"
        );
    }

    #[test]
    fn pills_inside_go_along_and_a_pill_cut_in_half_is_refused() {
        let body = "Keep. See {{compacted:a1|old runs}} and more. End.\n";
        let start = body.find("See").unwrap();
        let end = body.find(" End").unwrap();
        let cut = round_trip(body, start..end);
        assert_eq!(pills(&cut.text).len(), 1);
        assert_eq!(cut.label, "See old runs and more.");
        let inside = body.find("old").unwrap();
        assert!(matches!(
            cut_span(body, start..inside, "p1", None),
            Err(CompactError::SplitsPill(p)) if p.id == "a1"
        ));
        assert_eq!(cut_span(body, 0..5, "p1", Some("   ")).unwrap().label, "Keep.");
        assert_eq!(cut_span(body, 0..4, "p1", Some("Kept")).unwrap().label, "Kept");
    }

    #[test]
    fn blank_text_code_and_missing_text_are_refused() {
        let body = "Para one.\n\n```\ncode {{compacted:x|y}}\n```\n\nPara one.\n";
        assert_eq!(cut_span(body, 9..11, "p1", None), Err(CompactError::Empty));
        let code = body.find("code").unwrap();
        assert_eq!(cut_span(body, code..code + 4, "p1", None), Err(CompactError::InCode));
        let fence = body.find("```").unwrap();
        assert_eq!(cut_span(body, 0..fence + 3, "p1", None), Err(CompactError::InCode));
        assert_eq!(
            cut_span(body, 0..body.len() + 1, "p1", None),
            Err(CompactError::OutOfRange)
        );
        let both = Selection::Text {
            text: "Para one.".into(),
            occurrence: None,
        };
        assert_eq!(both.locate(body), Err(CompactError::Many(2)));
        let second = Selection::Text {
            text: "Para one.".into(),
            occurrence: Some(2),
        };
        assert_eq!(second.locate(body), Ok(body.len() - 10..body.len() - 1));
        let none = Selection::Text {
            text: "nope".into(),
            occurrence: None,
        };
        assert_eq!(none.locate(body), Err(CompactError::NotFound));
        assert_eq!(
            Selection::Lines { first: 3, last: 99 }.locate(body),
            Err(CompactError::NoLines(7))
        );
        // A whole code block, fences and all, can go.
        let end = body.rfind("```").unwrap() + 3;
        let cut = round_trip(body, fence..end);
        assert_eq!(
            cut.body,
            "Para one.\n\n{{compacted:p1|code compacted:x|y}}\n\nPara one.\n"
        );
    }

    #[test]
    fn says_what_there_is_when_nothing_matches() {
        assert_eq!(cut("# A\n", "A"), Err(CompactError::Empty));
        assert!(find(BODY, "x").is_none());
    }

    #[test]
    fn pills_in_code_are_text_and_labels_stay_one_line() {
        assert!(pills("```\n{{compacted:a1|x}}\n```\n").is_empty());
        assert_eq!(token("a1", "two\nlines }} here"), "{{compacted:a1|two lines } } here}}");
    }

    #[test]
    fn finished_to_dos_squash_into_one_pill_at_the_top_of_the_list() {
        let body = "Intro\n\n## Todo\n- [x] Draft\n- [ ] Review\n- [X] Send\n\n## Notes\nMore\n";
        let cut = cut_done_todos(body, "p1", |_| None).unwrap();
        assert_eq!(
            cut.body,
            "Intro\n\n## Todo\n\n{{compacted:p1|2 done to-dos}}\n- [ ] Review\n\n## Notes\nMore\n"
        );
        assert_eq!(cut.text, "- [x] Draft\n- [X] Send");
        assert!(cut.merged.is_empty());

        // Later ones join the same pill, earlier items first.
        let later = "Intro\n\n## Todo\n{{compacted:p1|2 done to-dos}}\n- [x] Review\n\n## Notes\nMore\n- [x] Ship\n";
        let again = cut_done_todos(later, "p2", |id| (id == "p1").then(|| cut.text.clone())).unwrap();
        assert_eq!(again.merged, ["p1"]);
        assert_eq!(again.text, "- [x] Draft\n- [X] Send\n- [x] Review");
        assert_eq!(again.label, "3 done to-dos");
        assert!(
            again
                .body
                .contains("## Todo\n\n{{compacted:p2|3 done to-dos}}\n\n## Notes"),
            "{}",
            again.body
        );
        assert!(again.body.ends_with("- [x] Ship\n"), "outside the list stays");

        assert_eq!(
            cut_done_todos("## Todo\n- [ ] Open\n", "p", |_| None),
            Err(CompactError::Empty)
        );
        assert_eq!(cut_done_todos("No list\n", "p", |_| None), Err(CompactError::Empty));
        assert!(is_done_todos("1 done to-do") && !is_done_todos("Done things"));
    }
}
