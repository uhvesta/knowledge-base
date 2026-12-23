//! Notes on what each hunk of a review does and why, for reading a change
//! rather than answering it. An agent lists the hunks, writes a note on
//! each one's removed lines and on its added lines, and lists them again
//! to see that none is left. They live beside the comments, not among
//! them, so `rb pull`, the counts of what needs you and posting to GitHub
//! never see them.

use serde_json::{Value, json};

use crate::Error;
use crate::comments;
use crate::conversations::{Hunk, parse_hunks};
use crate::review::{self, Kind};
use crate::store::{Annotation, Meta, Review, Side, State};

/// GitHub's three lines around each change, so the hunks are the ones the
/// page shows.
const CONTEXT: &str = "-U3";
/// The most lines of a hunk `list_hunks` gives in full; past that, its
/// start and end.
const SHOWN: usize = 160;
/// The longest note: a few sentences each for the what and the why.
pub const LIMIT: usize = 1200;

/// One hunk, and the lines each side of it covers.
pub struct Part {
    pub path: String,
    pub status: Kind,
    pub hunk: Hunk,
    /// The removed lines, first to last, on the base.
    pub removed: Option<(u32, u32)>,
    /// The added lines, first to last, on the head.
    pub added: Option<(u32, u32)>,
}

/// Every hunk of the review, file by file, as the page shows them.
pub fn hunks(review: &Review) -> Result<Vec<Part>, Error> {
    let base = review::merge_base(review)?;
    let mut out = Vec::new();
    for change in review::changes_from(review, &base)? {
        let mut args = vec![
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "-M",
            CONTEXT,
            &base,
            "--",
        ];
        if let Some(from) = &change.from {
            args.push(from);
        }
        args.push(&change.path);
        let Ok(text) = crate::git::run(&review.path, &args) else {
            continue;
        };
        for hunk in parse_hunks(&text) {
            let span = |sign: char| {
                let lines: Vec<u32> = hunk
                    .lines
                    .iter()
                    .filter(|l| l.0 == sign)
                    .filter_map(|l| if sign == '-' { l.1 } else { l.2 })
                    .collect();
                Some((*lines.first()?, *lines.last()?))
            };
            let removed = span('-');
            let added = span('+');
            if removed.is_none() && added.is_none() {
                continue;
            }
            out.push(Part {
                path: change.path.clone(),
                status: change.status,
                removed,
                added,
                hunk,
            });
        }
    }
    Ok(out)
}

fn overlaps(a: (u32, u32), from: u32, line: u32) -> bool {
    from <= a.1 && a.0 <= line
}

/// The note on one side of a hunk, if there is one.
fn note_on<'a>(review: &'a Review, path: &str, side: Side, span: Option<(u32, u32)>) -> Option<&'a Annotation> {
    let span = span?;
    review
        .annotations
        .iter()
        .find(|a| a.path == path && a.side == side && overlaps(span, a.from, a.line))
}

/// `list_hunks`: every hunk with its lines, the note on each of its sides
/// or that it still needs one, what the change records about why, and who
/// should write the notes.
pub fn list(review: &Review, only_missing: bool) -> Result<Value, Error> {
    let parts = hunks(review)?;
    let mut sides = 0;
    let mut done = 0;
    let mut shown = Vec::new();
    for (n, p) in parts.iter().enumerate() {
        let removed = note_on(review, &p.path, Side::Base, p.removed);
        let added = note_on(review, &p.path, Side::Head, p.added);
        let needs = p.removed.is_some() as usize + p.added.is_some() as usize;
        let has = removed.is_some() as usize + added.is_some() as usize;
        sides += needs;
        done += has;
        if only_missing && has == needs {
            continue;
        }
        let side = |span: Option<(u32, u32)>, note: Option<&Annotation>, side: &str| match span {
            None => Value::Null,
            Some((from, to)) => json!({
                "side": side,
                "from": from,
                "to": to,
                "annotation": note.map(|a| json!({ "id": a.id, "what": a.what, "why": a.why })),
            }),
        };
        let lines: Vec<String> = p
            .hunk
            .lines
            .iter()
            .map(|(sign, _, _, text)| format!("{sign}{text}"))
            .collect();
        let lines = if lines.len() > SHOWN {
            let mut cut = lines[..SHOWN / 2].to_vec();
            cut.push(format!("… {} lines …", lines.len() - SHOWN));
            cut.extend_from_slice(&lines[lines.len() - SHOWN / 2..]);
            cut
        } else {
            lines
        };
        shown.push(json!({
            "hunk": n + 1,
            "path": p.path,
            "status": p.status,
            "header": p.hunk.header,
            "removed": side(p.removed, removed, "base"),
            "added": side(p.added, added, "head"),
            "lines": lines,
        }));
    }
    // Notes on lines no hunk has any more, from an earlier version.
    let stale: Vec<u64> = review
        .annotations
        .iter()
        .filter(|a| {
            !parts.iter().any(|p| {
                p.path == a.path
                    && match a.side {
                        Side::Base => p.removed.is_some_and(|s| overlaps(s, a.from, a.line)),
                        Side::Head => p.added.is_some_and(|s| overlaps(s, a.from, a.line)),
                    }
            })
        })
        .map(|a| a.id)
        .collect();
    Ok(json!({
        "review": review.name,
        "folder": review.path,
        "hunks": shown,
        "counts": { "hunks": parts.len(), "sides": sides, "annotated": done, "missing": sides - done },
        "stale": stale,
        "why_from": why_from(review),
        "annotator": annotator(),
    }))
}

/// What the change records about why: its title and description, the
/// commits' messages, and the notes attached to it. The why in each note
/// comes from these, or says nothing records it.
fn why_from(review: &Review) -> Value {
    let base = review::merge_base(review).unwrap_or_default();
    let commits: Vec<Value> = if base.is_empty() {
        Vec::new()
    } else {
        crate::git::run(
            &review.path,
            &[
                "log",
                "--reverse",
                "--max-count=100",
                "--format=%h%x1f%B%x1e",
                &format!("{base}..HEAD"),
            ],
        )
        .map(|text| {
            text.split('\u{1e}')
                .filter_map(|c| {
                    let (sha, message) = c.trim().split_once('\u{1f}')?;
                    let message: String = message.trim().chars().take(2000).collect();
                    Some(json!({ "sha": sha, "message": message }))
                })
                .collect()
        })
        .unwrap_or_default()
    };
    json!({
        "title": review.title,
        "kb": review.kb,
        "context": crate::context::list(review),
        "commits": commits,
    })
}

/// Who writes the notes when the person names nobody: what `rb install
/// --annotator` set, or rb's own helper agent.
pub fn annotator() -> Value {
    let set = settings();
    json!({
        "agent": set.get("agent").and_then(Value::as_str).unwrap_or(DEFAULT_AGENT),
        "model": set.get("model").and_then(Value::as_str),
    })
}

/// The helper agent `rb install` sets up in each agent it finds.
pub const DEFAULT_AGENT: &str = "rb-annotator";

fn settings_file() -> Option<std::path::PathBuf> {
    agent_setup::mode_file("rb").map(|f| f.with_file_name("annotator.json"))
}

pub fn settings() -> Value {
    settings_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

/// Keeps who writes the notes for later, as `rb install --annotator` asks.
pub fn remember(agent: Option<&str>, model: Option<&str>) -> Result<(), Error> {
    let Some(file) = settings_file() else {
        return Err(Error::new("Couldn't find a home folder to keep the setting in."));
    };
    let mut set = settings();
    if !set.is_object() {
        set = json!({});
    }
    if let Some(agent) = agent {
        set["agent"] = json!(agent);
    }
    if let Some(model) = model {
        set["model"] = json!(model);
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Error::new(format!("Couldn't write {}: {e}", dir.display())))?;
    }
    std::fs::write(
        &file,
        format!("{}\n", serde_json::to_string_pretty(&set).unwrap_or_default()),
    )
    .map_err(|e| Error::new(format!("Couldn't write {}: {e}", file.display())))
}

/// What a note is put on, and what it says.
pub struct New {
    pub path: String,
    pub side: Side,
    pub from: u32,
    pub line: u32,
    pub what: String,
    pub why: String,
    pub source: Option<String>,
    pub author: String,
    pub meta: Option<Meta>,
}

/// Puts a note on lines of a hunk, in place of any note already on that
/// side of it, so running the notes again leaves one each. Returns its id
/// and the ids it replaced.
pub fn add(state: &mut State, i: usize, new: New) -> Result<(u64, Vec<u64>), Error> {
    let what = new.what.trim().to_string();
    if what.is_empty() {
        return Err(Error::new("Give what: what's true once this part of the change is in."));
    }
    let why = new.why.trim().to_string();
    if what.chars().count() + why.chars().count() > LIMIT {
        return Err(Error::new(format!(
            "That's long for a note: keep the what and the why to {LIMIT} characters together."
        )));
    }
    if new.from == 0 || new.line == 0 {
        return Err(Error::new("Lines are counted from 1."));
    }
    let (from, line) = (new.from.min(new.line), new.from.max(new.line));
    let review = &state.reviews[i];
    let path = review::relative(&review.path, &new.path)?;
    let parts = hunks(review)?;
    let lands = parts.iter().any(|p| {
        p.path == path
            && match new.side {
                Side::Base => p.removed.is_some_and(|s| overlaps(s, from, line)),
                Side::Head => p.added.is_some_and(|s| overlaps(s, from, line)),
            }
    });
    if !lands {
        let which = match new.side {
            Side::Base => "removed",
            Side::Head => "added",
        };
        return Err(Error::new(format!(
            "No hunk in {path} has {which} lines at {from}-{line}. list_hunks gives each hunk's lines: removed lines are on side base, added on head."
        )));
    }
    let replaced: Vec<u64> = review
        .annotations
        .iter()
        .filter(|a| a.path == path && a.side == new.side && overlaps((from, line), a.from, a.line))
        .map(|a| a.id)
        .collect();
    let review = &mut state.reviews[i];
    review.annotations.retain(|a| !replaced.contains(&a.id));
    let id = review
        .annotations
        .iter()
        .map(|a| a.id)
        .chain(replaced.iter().copied())
        .max()
        .unwrap_or(0)
        + 1;
    review.annotations.push(Annotation {
        id,
        path,
        side: new.side,
        from,
        line,
        what,
        why,
        source: new.source.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        author: new.author,
        at: comments::now(),
        meta: new.meta,
    });
    review
        .annotations
        .sort_by(|a, b| (&a.path, a.side == Side::Head, a.from).cmp(&(&b.path, b.side == Side::Head, b.from)));
    Ok((id, replaced))
}

/// Takes notes off: the ones named, or all of them.
pub fn remove(state: &mut State, i: usize, ids: Option<&[u64]>) -> usize {
    let review = &mut state.reviews[i];
    let before = review.annotations.len();
    match ids {
        Some(ids) => review.annotations.retain(|a| !ids.contains(&a.id)),
        None => review.annotations.clear(),
    }
    before - review.annotations.len()
}

/// The notes as text, for `rb annotations`.
pub fn text(review: &Review) -> String {
    if review.annotations.is_empty() {
        return format!("{} has no annotations.\n", review.name);
    }
    let mut out = String::new();
    for a in &review.annotations {
        let side = match a.side {
            Side::Base => "removed",
            Side::Head => "added",
        };
        out.push_str(&format!(
            "#{} {}:{}-{} ({side})\n  What: {}\n",
            a.id, a.path, a.from, a.line, a.what
        ));
        match a.why.as_str() {
            "" => out.push_str("  Why: not recorded\n"),
            why => out.push_str(&format!("  Why: {why}\n")),
        }
    }
    out
}

/// `list_hunks` as text, for `rb hunks`.
pub fn hunks_text(listed: &Value) -> String {
    let mut out = String::new();
    let counts = &listed["counts"];
    out.push_str(&format!(
        "{} hunks; {} of {} sides annotated, {} to go.\n",
        counts["hunks"], counts["annotated"], counts["sides"], counts["missing"]
    ));
    for h in listed["hunks"].as_array().into_iter().flatten() {
        let side = |s: &Value, name: &str| match s {
            Value::Null => String::new(),
            s => format!(
                "  {name} {}-{}: {}\n",
                s["from"],
                s["to"],
                s["annotation"]["what"].as_str().unwrap_or("needs a note")
            ),
        };
        out.push_str(&format!(
            "{} {}\n{}{}",
            h["path"].as_str().unwrap_or(""),
            h["header"].as_str().unwrap_or(""),
            side(&h["removed"], "removed"),
            side(&h["added"], "added"),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_overlap_at_their_ends() {
        assert!(overlaps((3, 7), 7, 9));
        assert!(overlaps((3, 7), 1, 3));
        assert!(!overlaps((3, 7), 8, 9));
    }
}
