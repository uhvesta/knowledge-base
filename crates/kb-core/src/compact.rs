//! Compacting part of a note, the way a chat compacts its history: the old
//! text stays in the note, out of sight between two markers, and a short
//! summary just above it says what it held and points to it.
//!
//! ```markdown
//! ## Run 1
//!
//! > **Compacted:** Three configs; B was 12% faster. Kept for the numbers.
//!
//! <!-- kb:compacted -->
//! …the full text…
//! <!-- kb:/compacted -->
//! ```
//!
//! The markers are HTML comments, so other markdown tools show the text as
//! it always was. kb and the app show the summary and a line in place of the
//! text, and `kb show --compacted N` brings it back to read.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::note::{heading_key, heading_level};

/// The line that opens a compacted part.
pub const COMPACT_START: &str = "<!-- kb:compacted -->";
/// The line that closes it.
pub const COMPACT_END: &str = "<!-- kb:/compacted -->";
/// How a compacted part's summary starts, in a quote just above it.
pub const SUMMARY_LEAD: &str = "> **Compacted:**";

/// One compacted part of a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compaction {
    /// Numbered from 1, in the order they come in the note.
    pub number: usize,
    /// The heading whose section it is, when it's a section's text.
    pub heading: Option<String>,
    /// What it held, in a few lines, when someone wrote one.
    pub summary: Option<String>,
    /// How many lines of text it holds, blank ones aside.
    pub lines: usize,
    /// Where it is in the body, in bytes: `summary` from its quote (or the
    /// opening marker when there's none) to the end of the closing marker,
    /// and `hidden` the text between the markers.
    #[serde(skip)]
    pub span: Range<usize>,
    #[serde(skip)]
    pub hidden: Range<usize>,
}

impl Compaction {
    /// How to name it: "#2 (Run 1)", or "#2" when it has no heading.
    pub fn name(&self) -> String {
        match &self.heading {
            Some(heading) => format!("#{} ({heading})", self.number),
            None => format!("#{}", self.number),
        }
    }

    /// The hidden text itself.
    pub fn text<'a>(&self, body: &'a str) -> &'a str {
        body[self.hidden.clone()].trim_matches('\n')
    }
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

fn is_fence(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("```") || trimmed.starts_with("~~~")
}

/// The compacted parts of a body, in order.
pub fn compactions(body: &str) -> Vec<Compaction> {
    let lines = lines(body);
    let mut out = Vec::new();
    let mut fence = false;
    let mut open: Option<usize> = None;
    for (i, (_, line)) in lines.iter().enumerate() {
        if open.is_none() && is_fence(line) {
            fence = !fence;
        }
        if fence {
            continue;
        }
        match (line.trim(), open) {
            (COMPACT_START, None) => open = Some(i),
            (COMPACT_END, Some(start)) => {
                out.push(part(body, &lines, start, i, out.len() + 1));
                open = None;
            }
            _ => {}
        }
    }
    out
}

/// A compacted part whose markers are on lines `start` and `end`.
fn part(body: &str, lines: &[(usize, &str)], start: usize, end: usize, number: usize) -> Compaction {
    let line_end = |i: usize| lines.get(i + 1).map_or(body.len(), |(at, _)| *at);
    // The summary is the quote just above the opening marker, blank lines
    // aside, when it starts with the lead.
    let mut above = start;
    while above > 0 && lines[above - 1].1.trim().is_empty() {
        above -= 1;
    }
    let mut quote = above;
    while quote > 0 && lines[quote - 1].1.trim_start().starts_with('>') {
        quote -= 1;
    }
    let summary = (quote < above && lines[quote].1.trim_start().starts_with(SUMMARY_LEAD)).then(|| {
        lines[quote..above]
            .iter()
            .map(|(_, l)| l.trim_start().trim_start_matches('>').trim())
            .collect::<Vec<_>>()
            .join(" ")
            .trim_start_matches("**Compacted:**")
            .trim()
            .to_string()
    });
    let first = if summary.is_some() { quote } else { start };
    // Its heading is the one just above it, blank lines aside.
    let mut before = first;
    while before > 0 && lines[before - 1].1.trim().is_empty() {
        before -= 1;
    }
    let heading = before
        .checked_sub(1)
        .and_then(|i| heading_level(lines[i].1))
        .map(|(_, text)| text.trim().trim_end_matches('#').trim().to_string());
    let hidden = line_end(start)..lines[end].0;
    let count = lines[start + 1..end]
        .iter()
        .filter(|(_, l)| !l.trim().is_empty())
        .count();
    Compaction {
        number,
        heading,
        summary: summary.filter(|s| !s.is_empty()),
        lines: count,
        span: lines[first].0..line_end(end),
        hidden,
    }
}

/// Why a part couldn't be compacted or opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompactError {
    /// No heading by that name; these are the headings there are.
    NoHeading(Vec<String>),
    /// Nothing under it to compact.
    Empty,
    /// No compacted part by that name or number; these are the ones there are.
    NoCompaction(Vec<Compaction>),
    /// The heading is inside this compacted part, which has to be opened
    /// first.
    Inside(Compaction),
}

/// The summary's quote lines.
fn summary_lines(summary: &str) -> String {
    let mut out = String::new();
    for (i, line) in summary.trim().lines().enumerate() {
        if i == 0 {
            out.push_str(&format!("{SUMMARY_LEAD} {}\n", line.trim()));
        } else {
            out.push_str(&format!("> {}\n", line.trim()));
        }
    }
    out
}

/// Compacts the section under `heading`, or with no heading everything in
/// the note so far, behind `summary`. A part that is already compacted
/// just takes the new summary; compacted parts inside what's compacted
/// become part of it. Returns the new body.
pub fn compact(body: &str, heading: Option<&str>, summary: Option<&str>, title: &str) -> Result<String, CompactError> {
    let lines = lines(body);
    // The lines to hide: a section's, or all but a first heading that
    // repeats the title.
    let (from, to, heading_line) = match heading {
        Some(wanted) => {
            let wanted = heading_key(wanted);
            let mut fence = false;
            let mut found = None;
            let mut headings = Vec::new();
            for (i, (_, line)) in lines.iter().enumerate() {
                if is_fence(line) {
                    fence = !fence;
                    continue;
                }
                if fence {
                    continue;
                }
                if let Some((level, text)) = heading_level(line) {
                    match found {
                        None if heading_key(text) == wanted => found = Some((i, level, lines.len())),
                        Some((at, l, end)) if end == lines.len() && level <= l => found = Some((at, l, i)),
                        _ => {}
                    }
                    headings.push(text.trim().to_string());
                }
            }
            let (at, _, end) = found.ok_or(CompactError::NoHeading(headings))?;
            if let Some(part) = compactions(body).into_iter().find(|p| p.hidden.contains(&lines[at].0)) {
                return Err(CompactError::Inside(part));
            }
            (at + 1, end, Some(at))
        }
        None => {
            let first = lines.iter().position(|(_, l)| !l.trim().is_empty());
            let skip = first.filter(|&i| {
                heading_level(lines[i].1)
                    .is_some_and(|(level, text)| level == 1 && heading_key(text) == heading_key(title))
            });
            (skip.map_or(0, |i| i + 1), lines.len(), skip)
        }
    };
    let start = lines.get(from).map_or(body.len(), |(at, _)| *at);
    let end = lines.get(to).map_or(body.len(), |(at, _)| *at);
    // An existing part that covers the whole section takes the new summary.
    let parts = compactions(body);
    let inside: Vec<&Compaction> = parts
        .iter()
        .filter(|p| p.span.start >= start && p.span.end <= end)
        .collect();
    let own = inside.first().filter(|p| {
        body[start..p.span.start].trim().is_empty() && body[p.span.end..end].trim().is_empty() && inside.len() == 1
    });
    let text = match own {
        Some(part) => part.text(body).to_string(),
        None => {
            // Inner markers go; their summaries stay as text in the part.
            let mut text = String::new();
            for line in body[start..end].lines() {
                if line.trim() != COMPACT_START && line.trim() != COMPACT_END {
                    text.push_str(line);
                    text.push('\n');
                }
            }
            text.trim_matches('\n').to_string()
        }
    };
    if text.trim().is_empty() {
        return Err(CompactError::Empty);
    }
    let summary = match (summary.map(str::trim).filter(|s| !s.is_empty()), own) {
        (Some(new), _) => Some(new.to_string()),
        (None, Some(part)) => part.summary.clone(),
        (None, None) => None,
    };
    let mut out = String::with_capacity(body.len() + 64);
    out.push_str(&body[..start]);
    if (heading_line.is_some() || !out.is_empty()) && !out.ends_with("\n\n") {
        out.push('\n');
    }
    if let Some(summary) = &summary {
        out.push_str(&summary_lines(summary));
        out.push('\n');
    }
    out.push_str(COMPACT_START);
    out.push('\n');
    out.push_str(&text);
    out.push('\n');
    out.push_str(COMPACT_END);
    out.push('\n');
    let rest = &body[end..];
    if !rest.trim().is_empty() {
        out.push('\n');
        out.push_str(rest.trim_start_matches('\n'));
    }
    Ok(out.trim_start_matches('\n').to_string())
}

/// The compacted part that `which` names: its number, or its heading.
pub fn find(body: &str, which: &str) -> Result<Compaction, CompactError> {
    let parts = compactions(body);
    let found = match which.trim().trim_start_matches('#').parse::<usize>() {
        Ok(n) => parts.iter().find(|p| p.number == n),
        Err(_) => {
            let key = heading_key(which);
            parts
                .iter()
                .find(|p| p.heading.as_deref().is_some_and(|h| heading_key(h) == key))
        }
    };
    found.cloned().ok_or(CompactError::NoCompaction(parts))
}

/// Opens a compacted part again: its text goes back in place, and its
/// summary and markers go. Returns the new body.
pub fn uncompact(body: &str, which: &str) -> Result<String, CompactError> {
    let part = find(body, which)?;
    let mut out = String::with_capacity(body.len());
    out.push_str(&body[..part.span.start]);
    out.push_str(part.text(body));
    out.push('\n');
    out.push_str(&body[part.span.end..]);
    Ok(out)
}

/// The body with each compacted part's text swapped for one line made by
/// `pointer`. Summaries stay.
pub fn shorten(body: &str, pointer: impl Fn(&Compaction) -> String) -> String {
    let mut out = String::with_capacity(body.len());
    let mut at = 0;
    for part in compactions(body) {
        let marker = part.hidden.start - (COMPACT_START.len() + 1);
        let start = body[..part.hidden.start].rfind(COMPACT_START).unwrap_or(marker);
        out.push_str(&body[at..start]);
        out.push_str(&pointer(&part));
        out.push('\n');
        at = part.span.end;
    }
    out.push_str(&body[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = "## Run 1\n\nrows\nmore rows\n\n### Detail\n\nx\n\n## Run 2\n\nlatest\n";

    #[test]
    fn a_section_compacts_behind_its_summary_and_opens_again() {
        let body = compact(BODY, Some("run 1"), Some("Two rows; superseded by run 2."), "A").unwrap();
        assert_eq!(
            body,
            "## Run 1\n\n> **Compacted:** Two rows; superseded by run 2.\n\n<!-- kb:compacted -->\nrows\nmore rows\n\n### Detail\n\nx\n<!-- kb:/compacted -->\n\n## Run 2\n\nlatest\n"
        );
        let parts = compactions(&body);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].heading.as_deref(), Some("Run 1"));
        assert_eq!(parts[0].summary.as_deref(), Some("Two rows; superseded by run 2."));
        assert_eq!(parts[0].lines, 4);
        assert_eq!(parts[0].text(&body), "rows\nmore rows\n\n### Detail\n\nx");
        let short = shorten(&body, |p| format!("[{} lines]", p.lines));
        assert_eq!(
            short,
            "## Run 1\n\n> **Compacted:** Two rows; superseded by run 2.\n\n[4 lines]\n\n## Run 2\n\nlatest\n"
        );
        assert_eq!(
            uncompact(&body, "Run 1").unwrap(),
            "## Run 1\n\nrows\nmore rows\n\n### Detail\n\nx\n\n## Run 2\n\nlatest\n"
        );
        assert_eq!(uncompact(&body, "1").unwrap(), uncompact(&body, "run 1").unwrap());
    }

    #[test]
    fn compacting_again_changes_the_summary() {
        let once = compact(BODY, Some("Run 2"), None, "A").unwrap();
        assert!(compactions(&once)[0].summary.is_none());
        let twice = compact(&once, Some("Run 2"), Some("Done."), "A").unwrap();
        assert_eq!(compactions(&twice).len(), 1);
        assert_eq!(compactions(&twice)[0].summary.as_deref(), Some("Done."));
        assert_eq!(compactions(&twice)[0].text(&twice), "latest");
    }

    #[test]
    fn everything_so_far_compacts_and_new_writing_follows() {
        let body = "# A\n\nold\n\n## Run 1\n\nrows\n";
        let part = compact(body, Some("Run 1"), Some("Rows."), "A").unwrap();
        let all = compact(&part, None, Some("Tried runs 1 and 2."), "A").unwrap();
        let parts = compactions(&all);
        assert_eq!(parts.len(), 1, "{all}");
        assert_eq!(parts[0].heading.as_deref(), Some("A"));
        assert!(
            all.starts_with("# A\n\n> **Compacted:** Tried runs 1 and 2.\n\n<!-- kb:compacted -->\nold\n"),
            "{all}"
        );
        // The earlier summary stays, inside, as text.
        assert!(parts[0].text(&all).contains("> **Compacted:** Rows."));
        let more = format!("{all}\n## Run 3\n\nnew\n");
        assert_eq!(compactions(&more).len(), 1);
    }

    #[test]
    fn says_what_there_is_when_nothing_matches() {
        assert_eq!(
            compact(BODY, Some("Nope"), None, "A"),
            Err(CompactError::NoHeading(vec![
                "Run 1".into(),
                "Detail".into(),
                "Run 2".into()
            ]))
        );
        assert!(matches!(uncompact(BODY, "1"), Err(CompactError::NoCompaction(parts)) if parts.is_empty()));
        assert_eq!(
            compact("## Empty\n\n## Next\n\nx\n", Some("Empty"), None, "A"),
            Err(CompactError::Empty)
        );
    }

    #[test]
    fn a_section_inside_a_compacted_part_opens_first() {
        let body = compact(BODY, Some("Run 1"), None, "A").unwrap();
        assert!(matches!(compact(&body, Some("Detail"), None, "A"), Err(CompactError::Inside(p)) if p.number == 1));
    }

    #[test]
    fn markers_in_code_blocks_are_text() {
        let body = "```\n<!-- kb:compacted -->\n<!-- kb:/compacted -->\n```\n";
        assert!(compactions(body).is_empty());
    }
}
