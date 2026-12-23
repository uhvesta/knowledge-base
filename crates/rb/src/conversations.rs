//! Every conversation in the reviews a filter picks, as one list: grouped
//! by review, each with its diff hunk. rb web's Comments view, `rb
//! comments` and the `list_comments` tool all read it from here.
//!
//! The filter is the lists' own, with a few words about conversations
//! rather than reviews (see [`rb_query::Conversations`]). An order, by
//! review number, sorts the reviews and fails open: numbers it can't use
//! are skipped and named, and reviews it leaves out follow in the usual
//! order.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::comments;
use crate::lists::Facts;
use crate::review;
use crate::store::{Comment, Review, ReviewKind, Side, State};

/// Lines of context around a change, as GitHub shows them.
const CONTEXT: u32 = 3;

/// What the comments view lists for a filter and an order.
pub fn page(state: &State, query: &str, order: &str) -> Value {
    let filter = rb_query::Conversations::parse(query);
    let resolved_word = filter.resolved();
    // The same filter with each resolved state, for the counts.
    let either =
        |resolved: bool| rb_query::Conversations::parse(&rb_query::Conversations::with_resolved(query, Some(resolved)));
    let (open_filter, done_filter) = (either(false), either(true));
    let mut counts = (0usize, 0usize, 0usize);
    let mut groups: Vec<(u64, Value)> = Vec::new();
    for (i, r) in state.reviews.iter().enumerate() {
        if !filter.reviews.matches(&Facts::of(r).item()) {
            continue;
        }
        let placed: HashMap<u64, Value> = comments::list(r, true)
            .into_iter()
            .filter_map(|v| Some((v["id"].as_u64()?, v)))
            .collect();
        let mut hunks = Hunks::default();
        let mut shown = Vec::new();
        for c in &r.comments {
            let note = Note::of(r, c);
            let note = note.view();
            if open_filter.matches(&note) {
                counts.0 += 1;
                if note.pending {
                    counts.1 += 1;
                }
            }
            if done_filter.matches(&note) {
                counts.2 += 1;
            }
            if !filter.matches(&note) {
                continue;
            }
            let mut value = placed.get(&c.id).cloned().unwrap_or_else(|| json!(c));
            let line = value["line"].as_u64().unwrap_or(c.line as u64) as u32;
            value["pending"] = json!(note.pending);
            value["hunk"] = hunks.around(r, &c.path, c.side, line, 0, 0);
            shown.push(value);
        }
        if shown.is_empty() {
            continue;
        }
        let mut about = review::about_at(r, None);
        crate::lists::describe(state, i, &mut about);
        about["conversations"] = json!(shown);
        groups.push((r.number, about));
    }
    let numbers: Vec<u64> = groups.iter().map(|(n, _)| *n).collect();
    let (wanted, junk) = rb_query::parse_order(order);
    let arranged = rb_query::arrange(&numbers, &wanted);
    let mut slots: Vec<Option<Value>> = groups.into_iter().map(|(_, g)| Some(g)).collect();
    let reviews: Vec<Value> = arranged.order.iter().filter_map(|i| slots[*i].take()).collect();
    json!({
        "query": query,
        "resolved": resolved_word,
        "reviews": reviews,
        "counts": { "unresolved": counts.0, "pending": counts.1, "resolved": counts.2 },
        "order": {
            "asked": !order.trim().is_empty(),
            "placed": arranged.placed,
            "skipped": arranged.skipped,
            "unread": junk,
        },
    })
}

/// One conversation's hunk, with more lines above or below it.
pub fn hunk(review: &Review, id: u64, above: u32, below: u32) -> Option<Value> {
    let c = review.comments.iter().find(|c| c.id == id)?;
    let placed = comments::list(review, true)
        .into_iter()
        .find(|v| v["id"].as_u64() == Some(id))
        .and_then(|v| v["line"].as_u64())
        .unwrap_or(c.line as u64) as u32;
    Some(Hunks::default().around(review, &c.path, c.side, placed, above, below))
}

/// The page as text, for `rb comments`.
pub fn text(page: &Value) -> String {
    let mut out = String::new();
    for r in page["reviews"].as_array().into_iter().flatten() {
        let title = r["title"].as_str().or(r["name"].as_str()).unwrap_or_default();
        let place = r["slug"].as_str().unwrap_or_default();
        let kind = r["kind"].as_str().unwrap_or_default();
        out.push_str(&format!("#{} {title} ({place}, {kind})\n", r["number"]));
        for c in r["conversations"].as_array().into_iter().flatten() {
            let state = if c["resolved"] == true {
                "resolved"
            } else if c["suggested"] == true {
                "self-review"
            } else if c["pending"] == true {
                "pending"
            } else if !c["posted"].is_null() {
                "posted"
            } else {
                "open"
            };
            let first: String = c["body"]
                .as_str()
                .unwrap_or_default()
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(60)
                .collect();
            out.push_str(&format!(
                "  {}:{}  {}  {state}  {first}\n",
                c["path"].as_str().unwrap_or_default(),
                c["line"],
                c["author"].as_str().unwrap_or_default()
            ));
        }
    }
    let counts = &page["counts"];
    out.push_str(&format!(
        "{} unresolved, {} pending, {} resolved\n",
        counts["unresolved"], counts["pending"], counts["resolved"]
    ));
    if let Some(skipped) = page["order"]["skipped"].as_array().filter(|s| !s.is_empty()) {
        let skipped: Vec<String> = skipped.iter().map(|n| format!("#{n}")).collect();
        out.push_str(&format!("Skipped from the order: {}\n", skipped.join(", ")));
    }
    out
}

/// What a conversation is, for the filter.
struct Note {
    path: String,
    people: Vec<String>,
    sessions: Vec<String>,
    resolved: bool,
    posted: bool,
    pending: bool,
    self_review: bool,
    hunk_note: bool,
}

impl Note {
    fn of(review: &Review, c: &Comment) -> Note {
        let mut people = vec![c.author.clone()];
        let mut sessions = Vec::new();
        if let Some(s) = c.meta.as_ref().and_then(|m| m.session.clone()) {
            sessions.push(s);
        }
        for reply in &c.replies {
            people.push(reply.author.clone());
            if let Some(s) = reply.meta.as_ref().and_then(|m| m.session.clone()) {
                sessions.push(s);
            }
        }
        let external = review.kind() == ReviewKind::External && review.pr.is_some();
        Note {
            path: c.path.clone(),
            people,
            sessions,
            resolved: c.resolved,
            posted: c.posted.is_some(),
            pending: external && c.posted.is_none() && !c.resolved && !c.suggested && !c.note,
            self_review: c.suggested,
            hunk_note: c.note,
        }
    }

    fn view(&self) -> rb_query::Note<'_> {
        rb_query::Note {
            path: &self.path,
            people: self.people.iter().map(String::as_str).collect(),
            sessions: self.sessions.iter().map(String::as_str).collect(),
            resolved: self.resolved,
            posted: self.posted,
            pending: self.pending,
            self_review: self.self_review,
            hunk_note: self.hunk_note,
        }
    }
}

/// A file's diff, read once for each file and context.
#[derive(Default)]
struct Hunks {
    diffs: HashMap<(String, u32), Vec<Hunk>>,
    files: HashMap<(String, Side), Vec<String>>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Hunk {
    pub(crate) header: String,
    old_start: u32,
    new_start: u32,
    /// Each line: ' ', '+' or '-', its old and new numbers, and its text.
    pub(crate) lines: Vec<(char, Option<u32>, Option<u32>, String)>,
}

impl Hunks {
    fn diff(&mut self, review: &Review, path: &str, context: u32) -> &[Hunk] {
        self.diffs
            .entry((path.to_string(), context))
            .or_insert_with(|| read_hunks(review, path, context))
    }

    fn file(&mut self, review: &Review, path: &str, side: Side) -> &[String] {
        self.files
            .entry((path.to_string(), side))
            .or_insert_with(|| comments::file_lines(review, path, side).unwrap_or_default())
    }

    /// The hunk a line is in, with `above` and `below` more lines than
    /// GitHub's three; or, for a line outside the diff, the lines around
    /// it.
    fn around(&mut self, review: &Review, path: &str, side: Side, line: u32, above: u32, below: u32) -> Value {
        let context = CONTEXT + above.max(below);
        let hunks = self.diff(review, path, context).to_vec();
        let inside = hunks.iter().find(|h| {
            h.lines.iter().any(|(_, old, new, _)| match side {
                Side::Head => *new == Some(line),
                Side::Base => *old == Some(line),
            })
        });
        let head_len = self.file(review, path, Side::Head).len() as u32;
        let base_len = self.file(review, path, Side::Base).len() as u32;
        match inside {
            Some(h) => {
                // Trim the context to what was asked for on each side.
                let first = h.lines.iter().position(|l| l.0 != ' ').unwrap_or(0);
                let last = h
                    .lines
                    .iter()
                    .rposition(|l| l.0 != ' ')
                    .unwrap_or(h.lines.len().saturating_sub(1));
                let from = first.saturating_sub((CONTEXT + above) as usize);
                let to = (last + 1 + (CONTEXT + below) as usize).min(h.lines.len());
                let lines = &h.lines[from..to];
                let top_new = lines.iter().find_map(|l| l.2).unwrap_or(h.new_start);
                let top_old = lines.iter().find_map(|l| l.1).unwrap_or(h.old_start);
                let end_new = lines.iter().rev().find_map(|l| l.2).unwrap_or(top_new);
                let end_old = lines.iter().rev().find_map(|l| l.1).unwrap_or(top_old);
                json!({
                    "header": h.header,
                    "lines": lines.iter().map(line_value).collect::<Vec<_>>(),
                    "above": top_new.saturating_sub(1).min(top_old.saturating_sub(1)),
                    "below": head_len.saturating_sub(end_new).min(base_len.saturating_sub(end_old)),
                    "in_diff": true,
                })
            }
            None => {
                let text = self.file(review, path, side).to_vec();
                let len = text.len() as u32;
                let start = line.saturating_sub(CONTEXT + above).max(1);
                let end = (line + CONTEXT + below).min(len);
                let lines: Vec<Value> = (start..=end)
                    .filter_map(|n| {
                        let t = text.get(n as usize - 1)?.clone();
                        let (old, new) = match side {
                            Side::Head => (None, Some(n)),
                            Side::Base => (Some(n), None),
                        };
                        Some(line_value(&(' ', old, new, t)))
                    })
                    .collect();
                json!({
                    "header": format!("Lines {start} to {end}"),
                    "lines": lines,
                    "above": start.saturating_sub(1),
                    "below": len.saturating_sub(end),
                    "in_diff": false,
                })
            }
        }
    }
}

fn line_value(l: &(char, Option<u32>, Option<u32>, String)) -> Value {
    json!({ "kind": l.0.to_string(), "old": l.1, "new": l.2, "text": l.3 })
}

/// A file's hunks between the review's base and its checkout, with
/// `context` lines around each change.
fn read_hunks(review: &Review, path: &str, context: u32) -> Vec<Hunk> {
    let Ok(base) = review::merge_base(review) else {
        return Vec::new();
    };
    let context = format!("-U{context}");
    let Ok(text) = crate::git::run(&review.path, &["diff", "--no-color", &context, &base, "--", path]) else {
        return Vec::new();
    };
    parse_hunks(&text)
}

pub(crate) fn parse_hunks(text: &str) -> Vec<Hunk> {
    let mut out: Vec<Hunk> = Vec::new();
    let (mut old, mut new) = (0u32, 0u32);
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("@@ ") {
            let mut parts = rest.split_whitespace();
            let start = |s: &str| s.split(',').next().unwrap_or("0").parse::<u32>().unwrap_or(0);
            old = start(parts.next().unwrap_or("-0").trim_start_matches('-'));
            new = start(parts.next().unwrap_or("+0").trim_start_matches('+'));
            out.push(Hunk {
                header: line.to_string(),
                old_start: old,
                new_start: new,
                lines: Vec::new(),
            });
            continue;
        }
        let Some(h) = out.last_mut() else { continue };
        match line.chars().next() {
            Some('+') if !line.starts_with("+++") => {
                h.lines.push(('+', None, Some(new), line[1..].to_string()));
                new += 1;
            }
            Some('-') if !line.starts_with("---") => {
                h.lines.push(('-', Some(old), None, line[1..].to_string()));
                old += 1;
            }
            Some(' ') => {
                h.lines.push((' ', Some(old), Some(new), line[1..].to_string()));
                old += 1;
                new += 1;
            }
            Some('\\') => {}
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hunks_number_their_lines() {
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,4 @@ fn main\n a\n-b\n+c\n+d\n e\n";
        let hunks = parse_hunks(diff);
        assert_eq!(hunks.len(), 1);
        let lines: Vec<_> = hunks[0].lines.iter().map(|l| (l.0, l.1, l.2)).collect();
        assert_eq!(
            lines,
            vec![
                (' ', Some(1), Some(1)),
                ('-', Some(2), None),
                ('+', None, Some(2)),
                ('+', None, Some(3)),
                (' ', Some(3), Some(4))
            ]
        );
    }
}
