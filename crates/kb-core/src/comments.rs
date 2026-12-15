//! Comment threads on a note, anchored to a quoted passage. Each thread is
//! an append-only log in `.kb/comments/<note id>/<thread id>.jsonl`, so two
//! devices adding replies merge cleanly.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::actor::Actor;
use crate::error::Error;

pub(crate) const COMMENTS_DIR: &str = ".kb/comments";

/// How much text around a quote is kept to find it again after edits.
const CONTEXT: usize = 32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommentEvent {
    pub at: Timestamp,
    pub actor: Actor,
    #[serde(flatten)]
    pub kind: CommentEventKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum CommentEventKind {
    Created {
        quote: String,
        prefix: String,
        suffix: String,
        comment: String,
        body: String,
        /// Where in a diff the quote is, for a comment on code rather than
        /// on the note's text. Threads written before this field read as
        /// comments on the note.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<CodeAnchor>,
    },
    Replied {
        comment: String,
        body: String,
    },
    Edited {
        comment: String,
        body: String,
    },
    Resolved {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    Reopened,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThreadState {
    Open,
    Resolved,
    /// Open, but its quote is no longer in the note.
    Outdated,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    pub actor: Actor,
    pub at: Timestamp,
    pub body: String,
    /// Earlier versions, oldest first, if the comment was edited.
    pub earlier: Vec<String>,
}

/// Which side of a diff a line is on: the old file or the new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Old,
    #[default]
    New,
}

impl Side {
    pub fn word(self) -> &'static str {
        match self {
            Side::Old => "old",
            Side::New => "new",
        }
    }
}

impl std::str::FromStr for Side {
    type Err = String;

    fn from_str(text: &str) -> Result<Side, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "old" | "left" | "original" | "-" => Ok(Side::Old),
            "new" | "right" | "modified" | "+" => Ok(Side::New),
            other => Err(format!("`{other}` isn't a side of a diff: use old or new.")),
        }
    }
}

/// Where a comment on code sits: lines of one file in a diff attached to the
/// note (a `.diff` or `.patch` file, a code file's change, or a pull
/// request), numbered as they read on one side.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CodeAnchor {
    /// The attachment whose diff the lines are in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<String>,
    /// The file's path as the diff names it.
    pub path: String,
    #[serde(default)]
    pub side: Side,
    /// The first and last line, from 1, both included.
    pub start: usize,
    pub end: usize,
}

impl CodeAnchor {
    /// `src/sync.rs:12-14`, with `(old)` for lines on the old side.
    pub fn label(&self) -> String {
        let lines = if self.start == self.end {
            self.start.to_string()
        } else {
            format!("{}-{}", self.start, self.end)
        };
        match self.side {
            Side::New => format!("{}:{lines}", self.path),
            Side::Old => format!("{}:{lines} (old)", self.path),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    /// The id of the note it's on.
    pub note: String,
    pub quote: String,
    /// For a comment on code, where in which diff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<CodeAnchor>,
    /// Where the quote starts in the note's body now, in bytes, if it's
    /// still there.
    pub position: Option<usize>,
    pub state: ThreadState,
    pub comments: Vec<Comment>,
}

pub(crate) struct Comments {
    dir: PathBuf,
}

impl Comments {
    pub(crate) fn new(root: &Path) -> Comments {
        Comments {
            dir: root.join(COMMENTS_DIR),
        }
    }

    pub(crate) fn file(note: &str, thread: &str) -> String {
        format!("{COMMENTS_DIR}/{note}/{thread}.jsonl")
    }

    /// Appends one event to a thread and returns the file it went into,
    /// relative to the vault root.
    pub(crate) fn append(&self, note: &str, thread: &str, event: &CommentEvent) -> Result<String, Error> {
        let dir = self.dir.join(note);
        fs::create_dir_all(&dir).map_err(|source| Error::Io {
            path: dir.clone(),
            source,
        })?;
        let path = dir.join(format!("{thread}.jsonl"));
        let mut line = serde_json::to_string(event).map_err(Error::EventEncode)?;
        line.push('\n');
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| f.write_all(line.as_bytes()))
            .map_err(|source| Error::Io { path, source })?;
        Ok(Self::file(note, thread))
    }

    pub(crate) fn events(&self, note: &str, thread: &str) -> Result<Vec<CommentEvent>, Error> {
        let path = self.dir.join(note).join(format!("{thread}.jsonl"));
        let text = fs::read_to_string(&path).map_err(|source| Error::Io { path, source })?;
        Ok(text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
    }

    /// The ids of the threads on a note.
    pub(crate) fn thread_ids(&self, note: &str) -> Result<Vec<String>, Error> {
        let dir = self.dir.join(note);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => return Err(Error::Io { path: dir, source }),
        };
        let mut ids: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(".jsonl").map(str::to_string))
            .collect();
        ids.sort();
        Ok(ids)
    }

    /// The note a thread is on, found by the thread's id or a unique prefix.
    pub(crate) fn find(&self, thread: &str) -> Result<(String, String), Error> {
        let mut found = Vec::new();
        if let Ok(notes) = fs::read_dir(&self.dir) {
            for note in notes.filter_map(|e| e.ok()) {
                let note_id = note.file_name().to_string_lossy().into_owned();
                for id in self.thread_ids(&note_id)? {
                    if id.eq_ignore_ascii_case(thread) {
                        return Ok((note_id, id));
                    }
                    if id.to_lowercase().starts_with(&thread.to_lowercase()) {
                        found.push((note_id.clone(), id));
                    }
                }
            }
        }
        match found.len() {
            1 => Ok(found.remove(0)),
            0 => Err(Error::NotFound {
                query: thread.to_string(),
            }),
            _ => Err(Error::Ambiguous {
                query: thread.to_string(),
                candidates: found.into_iter().map(|(_, id)| id).collect(),
            }),
        }
    }
}

/// The text around `start..end` in `body`, to find the quote again later.
pub(crate) fn context(body: &str, start: usize, end: usize) -> (String, String) {
    let mut from = start.saturating_sub(CONTEXT);
    while !body.is_char_boundary(from) {
        from -= 1;
    }
    let mut to = (end + CONTEXT).min(body.len());
    while !body.is_char_boundary(to) {
        to += 1;
    }
    (body[from..start].to_string(), body[end..to].to_string())
}

/// Where the quote is in `body`: the occurrence whose surroundings best
/// match the saved context.
pub(crate) fn locate(body: &str, quote: &str, prefix: &str, suffix: &str) -> Option<usize> {
    if quote.is_empty() {
        return None;
    }
    body.match_indices(quote)
        .map(|(i, _)| {
            let (before, after) = context(body, i, i + quote.len());
            let score = common_suffix(&before, prefix) + common_prefix(&after, suffix);
            (score, i)
        })
        .max_by_key(|(score, i)| (*score, std::cmp::Reverse(*i)))
        .map(|(_, i)| i)
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

fn common_suffix(a: &str, b: &str) -> usize {
    a.chars().rev().zip(b.chars().rev()).take_while(|(x, y)| x == y).count()
}

/// Folds a thread's events into what the app shows.
pub(crate) fn fold(note: &str, id: &str, events: &[CommentEvent], body: &str) -> Option<Thread> {
    let mut thread: Option<Thread> = None;
    let mut anchor = (String::new(), String::new());
    let mut resolved = false;
    for event in events {
        match &event.kind {
            CommentEventKind::Created {
                quote,
                prefix,
                suffix,
                comment,
                body: text,
                code,
            } => {
                anchor = (prefix.clone(), suffix.clone());
                thread = Some(Thread {
                    id: id.to_string(),
                    note: note.to_string(),
                    quote: quote.clone(),
                    code: code.clone(),
                    position: None,
                    state: ThreadState::Open,
                    comments: vec![Comment {
                        id: comment.clone(),
                        actor: event.actor.clone(),
                        at: event.at,
                        body: text.clone(),
                        earlier: Vec::new(),
                    }],
                });
            }
            CommentEventKind::Replied { comment, body: text } => {
                if let Some(t) = thread.as_mut() {
                    t.comments.push(Comment {
                        id: comment.clone(),
                        actor: event.actor.clone(),
                        at: event.at,
                        body: text.clone(),
                        earlier: Vec::new(),
                    });
                }
            }
            CommentEventKind::Edited { comment, body: text } => {
                if let Some(c) = thread
                    .as_mut()
                    .and_then(|t| t.comments.iter_mut().find(|c| &c.id == comment))
                {
                    let old = std::mem::replace(&mut c.body, text.clone());
                    c.earlier.push(old);
                }
            }
            CommentEventKind::Resolved { .. } => resolved = true,
            CommentEventKind::Reopened => resolved = false,
        }
    }
    let mut thread = thread?;
    // A comment on code is on lines of a diff, not on the note's text.
    if thread.code.is_none() {
        thread.position = locate(body, &thread.quote, &anchor.0, &anchor.1);
    }
    thread.state = match (resolved, thread.position) {
        (true, _) => ThreadState::Resolved,
        (false, None) if thread.code.is_some() => ThreadState::Open,
        (false, Some(_)) => ThreadState::Open,
        (false, None) => ThreadState::Outdated,
    };
    Some(thread)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_occurrence_whose_context_matches() {
        let body = "alpha beta gamma. later: alpha beta delta.";
        let second = body.rfind("alpha beta").unwrap();
        let (prefix, suffix) = context(body, second, second + 10);
        assert_eq!(locate(body, "alpha beta", &prefix, &suffix), Some(second));
    }

    #[test]
    fn a_quote_that_is_gone_is_not_found() {
        assert_eq!(locate("new text", "old text", "", ""), None);
    }

    #[test]
    fn threads_written_before_code_comments_still_read() {
        let old = r#"{"at":"2026-12-14T09:53:00Z","actor":"human:jeff","event":"created","quote":"alpha","prefix":"","suffix":" beta","comment":"c1","body":"hi"}"#;
        let event: CommentEvent = serde_json::from_str(old).unwrap();
        let thread = fold("n", "t", &[event], "alpha beta").unwrap();
        assert_eq!(thread.code, None);
        assert_eq!(thread.state, ThreadState::Open);
        assert_eq!(thread.position, Some(0));
        // And a code anchor isn't written for a comment on the note.
        let text = serde_json::to_string(&thread).unwrap();
        assert!(!text.contains("\"code\""), "{text}");
    }

    #[test]
    fn a_code_comment_stays_open_whatever_the_note_says() {
        let event = CommentEvent {
            at: "2026-12-14T09:53:00Z".parse().unwrap(),
            actor: crate::Actor::Human("jeff".into()),
            kind: CommentEventKind::Created {
                quote: "fn main() {}".into(),
                prefix: String::new(),
                suffix: String::new(),
                comment: "c1".into(),
                body: "why?".into(),
                code: Some(CodeAnchor {
                    attachment: Some("fix.diff".into()),
                    path: "src/main.rs".into(),
                    side: Side::New,
                    start: 3,
                    end: 4,
                }),
            },
        };
        let line = serde_json::to_string(&event).unwrap();
        assert!(
            line.contains(r#""code":{"attachment":"fix.diff","path":"src/main.rs","side":"new","start":3,"end":4}"#),
            "{line}"
        );
        let back: CommentEvent = serde_json::from_str(&line).unwrap();
        let thread = fold("n", "t", &[back], "the note's text").unwrap();
        assert_eq!(thread.state, ThreadState::Open);
        assert_eq!(thread.position, None);
        assert_eq!(thread.code.as_ref().unwrap().label(), "src/main.rs:3-4");
    }

    #[test]
    fn context_stays_on_character_boundaries() {
        let body = "ééééééééééééééééééééééééééééééééééé quote ééééééééééééééééééééééééééé";
        let start = body.find("quote").unwrap();
        let (prefix, suffix) = context(body, start, start + 5);
        assert!(prefix.ends_with(' ') && suffix.starts_with(' '));
    }
}
