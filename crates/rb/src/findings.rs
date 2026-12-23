//! Findings from another review, put on their lines in rb: each becomes a
//! self-review comment the reviewer accepts, dismisses or answers, and one
//! with no line goes on the review itself. Nothing goes to GitHub.
//!
//! Findings come as JSON, a list or an object holding one, as one JSON
//! object a line, or as plain lines like `src/main.rs:12: Why retry here?`,
//! so a review that knows nothing about rb can hand over what it found.

use serde_json::{Value, json};

use crate::Error;
use crate::comments;
use crate::context;
use crate::store::{ContextKind, Meta, Side, State};

/// One thing another review found.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub path: Option<String>,
    pub from: Option<u32>,
    pub line: Option<u32>,
    pub side: Side,
    pub body: String,
}

/// Reads findings from what a review wrote.
pub fn parse(text: &str) -> Result<Vec<Finding>, Error> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::new("There are no findings to add."));
    }
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        return from_json(&value);
    }
    let mut out = Vec::new();
    // One JSON object a line, or plain `file:line: text` lines.
    let objects: Vec<Value> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map_while(|l| serde_json::from_str::<Value>(l.trim()).ok().filter(Value::is_object))
        .collect();
    if !objects.is_empty() && objects.len() == text.lines().filter(|l| !l.trim().is_empty()).count() {
        for o in &objects {
            out.push(one(o)?);
        }
        return Ok(out);
    }
    let mut current: Option<Finding> = None;
    for line in text.lines() {
        // Headings and fences say nothing on their own.
        if line.trim_start().starts_with('#') || line.trim_start().starts_with("```") {
            out.extend(current.take());
            continue;
        }
        let trimmed = list_marker(line.trim()).trim();
        if let Some(found) = plain(trimmed) {
            out.extend(current.take());
            current = Some(found);
        } else if let Some(f) = current.as_mut().filter(|_| line.starts_with(char::is_whitespace)) {
            // An indented line goes on from the one before.
            f.body.push('\n');
            f.body.push_str(line.trim_end());
        } else if !trimmed.is_empty() {
            out.extend(current.take());
            current = Some(Finding {
                path: None,
                from: None,
                line: None,
                side: Side::Head,
                body: trimmed.to_string(),
            });
        }
    }
    out.extend(current);
    for f in &mut out {
        f.body = f.body.trim().to_string();
    }
    out.retain(|f| !f.body.is_empty());
    if out.is_empty() {
        return Err(Error::new("There are no findings to add."));
    }
    Ok(out)
}

fn from_json(value: &Value) -> Result<Vec<Finding>, Error> {
    let list = match value {
        Value::Array(list) => list.clone(),
        Value::Object(o) => ["findings", "comments", "issues", "results"]
            .iter()
            .find_map(|k| o.get(*k).and_then(Value::as_array).cloned())
            .unwrap_or_else(|| vec![value.clone()]),
        Value::String(s) => return parse(s),
        _ => return Err(Error::new("Findings are a list of objects with file, line and body.")),
    };
    list.iter().map(one).collect::<Result<Vec<_>, _>>().map(|mut v| {
        v.retain(|f| !f.body.is_empty());
        v
    })
}

/// One finding from JSON, taking the names review tools tend to use.
fn one(o: &Value) -> Result<Finding, Error> {
    if let Some(s) = o.as_str() {
        return parse(s).map(|mut v| v.remove(0));
    }
    let text = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| o.get(*k).and_then(Value::as_str))
            .map(str::trim)
    };
    let number = |keys: &[&str]| {
        keys.iter().find_map(|k| {
            let v = o.get(*k)?;
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                .map(|n| n as u32)
        })
    };
    let mut path = text(&["file", "path", "filename", "file_path"]).map(str::to_string);
    let mut line = number(&["line", "start_line", "end_line", "line_number"]);
    let mut from = None;
    if let (Some(start), Some(end)) = (number(&["start_line", "from"]), number(&["end_line", "to"])) {
        from = Some(start).filter(|s| *s < end);
        line = Some(end);
    }
    if let Some(at) = text(&["location", "at", "where"])
        && let Some((p, f, l)) = location(at)
    {
        path.get_or_insert(p);
        if line.is_none() {
            line = l;
            from = f;
        }
    }
    let side = match text(&["side"]).map(str::to_lowercase).as_deref() {
        Some("base" | "old" | "left" | "removed") => Side::Base,
        _ => Side::Head,
    };
    let mut body = text(&[
        "body",
        "message",
        "comment",
        "text",
        "description",
        "finding",
        "details",
    ])
    .unwrap_or_default()
    .to_string();
    if let Some(title) = text(&["title", "summary", "name"]).filter(|t| !t.is_empty() && !body.starts_with(*t)) {
        body = if body.is_empty() {
            title.to_string()
        } else {
            format!("**{title}**\n\n{body}")
        };
    }
    if let Some(severity) = text(&["severity", "priority", "level"]).filter(|s| !s.is_empty()) {
        body = format!("[{severity}] {body}");
    }
    if let Some(fix) = text(&["suggestion", "fix", "recommendation"]).filter(|s| !s.is_empty()) {
        body.push_str(&format!("\n\nSuggestion: {fix}"));
    }
    Ok(Finding {
        path: path.filter(|p| !p.is_empty()),
        from,
        line: line.filter(|l| *l > 0),
        side,
        body: body.trim().to_string(),
    })
}

/// A line without its list marker: `-`, `*`, `1.` or `1)`.
fn list_marker(line: &str) -> &str {
    let line = line.trim_start_matches(['-', '+']).trim_start();
    let line = line.strip_prefix("* ").unwrap_or(line);
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    match line[digits..].chars().next() {
        Some('.' | ')') if digits > 0 => &line[digits + 1..],
        _ => line,
    }
}

/// `src/main.rs:12: text`, `src/main.rs:12-18 text` or `src/main.rs line 12: text`.
fn plain(line: &str) -> Option<Finding> {
    let line = line.trim_start_matches(['`', '*', '[']);
    let (head, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let head = head.trim_end_matches([':', '`', ',', '*', ']']);
    let (path, from, at) = location(head)?;
    let at = at?;
    let body = rest
        .trim()
        .trim_start_matches(['*', '`', ']', ':', '-', '—', '–'])
        .trim();
    Some(Finding {
        path: Some(path),
        from,
        line: Some(at),
        side: Side::Head,
        body: body.to_string(),
    })
}

/// A file and line, like `src/main.rs:12`, `src/main.rs:12-18` or
/// `src/main.rs#L12`.
fn location(at: &str) -> Option<(String, Option<u32>, Option<u32>)> {
    let at = at.trim().trim_matches('`');
    let (path, lines) = at
        .split_once("#L")
        .or_else(|| at.rsplit_once(':'))
        .or_else(|| at.split_once(" line "))?;
    let lines = lines.trim().trim_start_matches('L');
    let (from, line) = match lines.split_once('-') {
        Some((a, b)) => (Some(a.parse().ok()?), b.trim_start_matches('L').parse().ok()?),
        None => (None, lines.split(':').next()?.parse().ok()?),
    };
    let looks_like_file = path.contains('.') || path.contains('/');
    (looks_like_file && !path.contains(' ')).then(|| (path.to_string(), from.filter(|f| *f < line), Some(line)))
}

/// Puts findings in review `i`, as `author`. A finding already there, on the
/// same line with the same words, isn't added again, nor one that was
/// dismissed. Returns what happened, for the CLI and MCP to say.
pub fn add(state: &mut State, i: usize, found: Vec<Finding>, author: &str, meta: Option<Meta>) -> Result<Value, Error> {
    let inside = crate::lists::commentable(&state.reviews[i]);
    let fits = |path: &str, side: Side, line: u32| {
        inside.get(path).is_some_and(|(old, new)| {
            let ranges = if side == Side::Base { old } else { new };
            ranges.iter().any(|(a, b)| *a <= line && line <= *b)
        })
    };
    let same = |a: &str, b: &str| a.split_whitespace().eq(b.split_whitespace());
    let mut added = Vec::new();
    let mut again = 0;
    let mut outside = 0;
    let mut loose: Vec<String> = Vec::new();
    for f in found {
        let (Some(path), Some(line)) = (f.path.clone(), f.line) else {
            loose.push(f.body.clone());
            continue;
        };
        let review = &state.reviews[i];
        // Named from the checkout's top, as reviews name files, or from the
        // folder rb runs in.
        let joined = review.path.join(&path);
        let full = if std::path::Path::new(&path).is_relative() && joined.exists() {
            joined.to_string_lossy().into_owned()
        } else {
            path.clone()
        };
        let relative = crate::review::relative(&review.path, &full).unwrap_or(path.clone());
        if review
            .comments
            .iter()
            .any(|c| c.path == relative && c.line == line && c.side == f.side && same(&c.body, &f.body))
        {
            again += 1;
            continue;
        }
        let new = comments::New {
            path: full,
            line,
            from: f.from,
            side: f.side,
            author: author.to_string(),
            body: f.body.clone(),
            suggested: true,
            note: false,
            meta: meta.clone(),
        };
        match comments::add(state, i, new) {
            Ok(id) => {
                if !fits(&relative, f.side, line) {
                    outside += 1;
                }
                added.push(id);
            }
            // A file or line that isn't there: on the review, with where
            // it said.
            Err(e) => loose.push(format!("`{path}:{line}` ({e}) {}", f.body)),
        }
    }
    let on_review = put_on_review(state, i, &loose, author)?;
    let review = &state.reviews[i];
    Ok(json!({
        "review": review.number,
        "added": added,
        "already_there": again,
        "outside_diff": outside,
        "on_review": on_review,
        "link": crate::review::link_for(review, None),
    }))
}

/// Findings with no line, as one note on the review from `author`, kept
/// up to date: only ones not in it yet are added.
fn put_on_review(state: &mut State, i: usize, loose: &[String], author: &str) -> Result<usize, Error> {
    if loose.is_empty() {
        return Ok(0);
    }
    let title = format!("Findings from {author} with no line");
    let review = &mut state.reviews[i];
    let item = |body: &str| format!("- {}", body.trim().replace('\n', "\n  "));
    if let Some(note) = review
        .context
        .iter_mut()
        .find(|c| c.kind == ContextKind::Note && c.title.as_deref() == Some(title.as_str()))
    {
        let body = note.body.get_or_insert_with(String::new);
        let mut n = 0;
        for f in loose {
            let line = item(f);
            if !body.contains(&line) {
                body.push('\n');
                body.push_str(&line);
                n += 1;
            }
        }
        if n > 0 {
            note.at = comments::now();
        }
        return Ok(n);
    }
    let mut seen: Vec<String> = Vec::new();
    for f in loose {
        let line = item(f);
        if !seen.contains(&line) {
            seen.push(line);
        }
    }
    let n = seen.len();
    context::add(
        state,
        i,
        context::New {
            kind: ContextKind::Note,
            target: None,
            title: Some(title),
            body: Some(seen.join("\n")),
            author: author.to_string(),
        },
    )?;
    Ok(n)
}

/// What the CLI says about what [`add`] did.
pub fn said(report: &Value) -> String {
    let n = |k: &str| report[k].as_u64().unwrap_or(0);
    let added = report["added"].as_array().map_or(0, Vec::len) as u64;
    let review = n("review");
    let mut parts = vec![match added {
        0 => format!("No new findings for #{review}."),
        1 => format!("Put 1 finding on its line in #{review}."),
        k => format!("Put {k} findings on their lines in #{review}."),
    }];
    if n("outside_diff") > 0 {
        parts.push(format!("{} of them on lines outside the diff.", n("outside_diff")));
    }
    if n("already_there") > 0 {
        parts.push(format!("{} were there already.", n("already_there")));
    }
    if n("on_review") > 0 {
        parts.push(format!("{} with no line went on the review itself.", n("on_review")));
    }
    if added > 0 {
        parts.push("They wait for you to accept, dismiss or answer, and nothing went to GitHub.".into());
    }
    format!("{}\n{}", parts.join(" "), report["link"].as_str().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_shapes_reviews_write() {
        let list = parse(
            r#"{"findings": [
                {"file": "src/a.rs", "line": 12, "severity": "high", "title": "Off by one", "body": "The loop stops early."},
                {"path": "src/b.rs", "start_line": 3, "end_line": 5, "message": "Unused."},
                {"location": "src/c.rs:9", "comment": "Name it."},
                {"body": "No tests for the retry."}
            ]}"#,
        )
        .unwrap();
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].line, Some(12));
        assert_eq!(list[0].body, "[high] **Off by one**\n\nThe loop stops early.");
        assert_eq!((list[1].from, list[1].line), (Some(3), Some(5)));
        assert_eq!(list[2].path.as_deref(), Some("src/c.rs"));
        assert_eq!(list[3].path, None);

        let lines = parse("- src/a.rs:12: The loop stops early.\n  It skips the last item.\nsrc/b.rs:3-5 Unused.\nThe tests don't cover retries.").unwrap();
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert_eq!(lines[0].body, "The loop stops early.\n  It skips the last item.");
        assert_eq!((lines[1].from, lines[1].line), (Some(3), Some(5)));
        assert_eq!(lines[2].path, None);

        let jsonl =
            parse("{\"file\":\"x.py\",\"line\":1,\"body\":\"a\"}\n{\"file\":\"x.py\",\"line\":2,\"body\":\"b\"}")
                .unwrap();
        assert_eq!(jsonl.len(), 2);
        assert!(parse("  ").is_err());
    }
}
