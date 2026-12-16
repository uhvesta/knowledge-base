//! Every write as one value: what the web API takes as `POST /api/op`
//! and what the app sends to its backend.

use std::collections::BTreeMap;

use crate::compact::Selection;
use crate::{Change, Error, Handoff, NewNote, Status, Vault};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// One write.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Create {
        title: String,
        #[serde(default, rename = "type")]
        kind: Option<String>,
        #[serde(default)]
        status: Option<Status>,
        #[serde(default)]
        tags: Vec<String>,
        #[serde(default)]
        folder: Option<String>,
        #[serde(default)]
        parent: Option<String>,
        #[serde(default)]
        body: Option<String>,
        #[serde(default)]
        links: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        due: Option<jiff::civil::Date>,
    },
    SetStatus {
        note: String,
        status: Status,
        #[serde(default)]
        reason: Option<String>,
    },
    /// Sets the day a note is due, or with none takes it away.
    SetDue {
        note: String,
        #[serde(default)]
        due: Option<jiff::civil::Date>,
    },
    /// Adds an item to a note's to-do list.
    AddTodo {
        note: String,
        text: String,
    },
    /// Ticks or unticks a to-do item, counted from 0.
    SetTodo {
        note: String,
        index: usize,
        done: bool,
    },
    /// Takes a to-do item off the list, counted from 0.
    RemoveTodo {
        note: String,
        index: usize,
    },
    /// Squashes a note's ticked to-dos into one pill at the top of its list.
    CompactTodos {
        note: String,
    },
    /// Changes a setting in the global store, for every vault on this
    /// computer: `todos` `on` or `off`.
    Setting {
        key: String,
        value: String,
    },
    /// Compacts everything in the note so far into a pill at its bottom
    /// that says the summary. Given `text`, `lines` or `span`, it compacts
    /// that run of the body where it is, and the pill takes its place.
    Compact {
        note: String,
        #[serde(default)]
        summary: Option<String>,
        /// Exact text of the body to compact.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        /// Which time `text` is in the body, from 1, when it's there more
        /// than once.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        occurrence: Option<usize>,
        /// Whole lines of the body, from 1, both included.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<(usize, usize)>,
        /// Bytes of the body, start and end.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        span: Option<(usize, usize)>,
        /// The body as it reads now, with edits not yet saved, which are
        /// saved with the pill. `span` counts in it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
    },
    /// Puts a pill's text back where the pill is, by its id or its label.
    Uncompact {
        note: String,
        which: String,
    },
    /// Takes a note out of the archive, back to its status before.
    Unarchive {
        note: String,
    },
    AddTags {
        note: String,
        tags: Vec<String>,
    },
    RemoveTags {
        note: String,
        tags: Vec<String>,
    },
    Link {
        from: String,
        to: String,
        #[serde(default)]
        label: Option<String>,
    },
    Unlink {
        from: String,
        to: String,
        #[serde(default)]
        label: Option<String>,
    },
    Move {
        note: String,
        /// None puts the note at the top level.
        parent: Option<String>,
    },
    SetMeta {
        note: String,
        /// An empty value removes the field.
        fields: BTreeMap<String, String>,
    },
    Append {
        note: String,
        section: String,
        text: String,
    },
    Write {
        note: String,
        text: String,
    },
    /// Replace the body and keep the frontmatter.
    WriteBody {
        note: String,
        body: String,
    },
    Rename {
        note: String,
        path: String,
    },
    Delete {
        note: String,
    },
    Restore {
        note: String,
        at: String,
    },
    Undo,
    /// Puts back the change an undo commit took out.
    Redo {
        at: String,
    },
    /// Reverts one commit, whoever made it.
    Revert {
        at: String,
    },
    /// Writes a handoff on a note. `shelve` is its older name.
    #[serde(alias = "shelve")]
    Handoff {
        title: String,
        summary: String,
        #[serde(default)]
        next: Option<String>,
        #[serde(default)]
        body: Option<String>,
        #[serde(default)]
        tags: Vec<String>,
        #[serde(default)]
        parent: Option<String>,
        #[serde(default)]
        links: Vec<String>,
        #[serde(default)]
        meta: BTreeMap<String, String>,
        #[serde(default)]
        status: Option<Status>,
    },
    Resume {
        note: String,
    },
    Comment {
        note: String,
        quote: String,
        body: String,
    },
    Reply {
        thread: String,
        body: String,
        #[serde(default)]
        resolve: bool,
    },
    ResolveThread {
        thread: String,
        resolved: bool,
        #[serde(default)]
        note: Option<String>,
    },
    /// Removes an attached file. Files go on with `POST /api/attach`, which
    /// takes the bytes as they are.
    Detach {
        note: String,
        name: String,
    },
    /// Starts a thread on lines of code in one of the note's attached
    /// diffs: a `.diff` or `.patch` file, a code file's change, or a pull
    /// request.
    CodeComment {
        note: String,
        #[serde(flatten)]
        at: crate::CodeAnchor,
        body: String,
    },
    /// Attaches a web link, such as a pull request.
    AttachLink {
        note: String,
        url: String,
        #[serde(default)]
        name: Option<String>,
        /// Listed with the note unless this says otherwise.
        #[serde(default = "no_place")]
        place: crate::Place,
    },
}

impl Op {
    /// Compacts everything in the note so far.
    pub fn compact_all(note: String, summary: Option<String>) -> Op {
        Op::Compact {
            note,
            summary,
            text: None,
            occurrence: None,
            lines: None,
            span: None,
            body: None,
        }
    }

    /// Compacts bytes `span` of a note's body where they are; of `body`
    /// when given, the body with edits not yet saved.
    pub fn compact_span(note: String, span: std::ops::Range<usize>, body: Option<String>) -> Op {
        Op::Compact {
            note,
            summary: None,
            text: None,
            occurrence: None,
            lines: None,
            span: Some((span.start, span.end)),
            body,
        }
    }
}

fn no_place() -> crate::Place {
    crate::Place::None
}

fn change(change: Change) -> Value {
    json!({ "note": change.note.summary, "commit": change.commit, "diff": change.diff })
}

#[cfg(feature = "global")]
fn setting(key: &str, value: &str) -> Result<Value, Error> {
    let settings = crate::global::Global::open()?.set(key, value)?;
    Ok(json!({ "settings": settings }))
}

#[cfg(not(feature = "global"))]
fn setting(_key: &str, _value: &str) -> Result<Value, Error> {
    Err(Error::Invalid("settings can't be changed from here.".into()))
}

/// Runs one write against the vault and returns what the CLI's `--json`
/// would print for it.
pub fn apply(vault: &Vault, op: Op) -> Result<Value, Error> {
    Ok(match op {
        Op::Create {
            title,
            kind,
            status,
            tags,
            folder,
            parent,
            body,
            links,
            due,
        } => change(vault.create(NewNote {
            title,
            kind,
            status,
            tags,
            folder,
            parent,
            body,
            links,
            due,
        })?),
        Op::SetDue { note, due } => change(vault.set_due(&note, due)?),
        Op::SetStatus { note, status, reason } => change(vault.set_status(&note, status, reason.as_deref())?),
        Op::AddTodo { note, text } => change(vault.add_todo(&note, &text)?),
        Op::SetTodo { note, index, done } => change(vault.set_todo(&note, index, done)?),
        Op::RemoveTodo { note, index } => change(vault.remove_todo(&note, index)?),
        Op::CompactTodos { note } => change(vault.compact_todos(&note)?),
        Op::Setting { key, value } => setting(&key, &value)?,
        Op::Unarchive { note } => change(vault.unarchive(&note)?),
        Op::Compact {
            note,
            summary,
            text,
            occurrence,
            lines,
            span,
            body,
        } => {
            let selection = match (text, lines, span) {
                (None, None, None) => None,
                (Some(text), None, None) => Some(Selection::Text { text, occurrence }),
                (None, Some((first, last)), None) => Some(Selection::Lines { first, last }),
                (None, None, Some((start, end))) => Some(Selection::Span(start..end)),
                _ => return Err(Error::Invalid("Compact one of text, lines or span, not more.".into())),
            };
            match selection {
                None if body.is_some() => {
                    return Err(Error::Invalid(
                        "A body to compact in goes with text, lines or span.".into(),
                    ));
                }
                Some(selection) => {
                    change(vault.compact_selection(&note, &selection, summary.as_deref(), body.as_deref())?)
                }
                None => change(vault.compact(&note, summary.as_deref())?),
            }
        }
        Op::Uncompact { note, which } => change(vault.uncompact(&note, &which)?),
        Op::AddTags { note, tags } => change(vault.add_tags(&note, &tags)?),
        Op::RemoveTags { note, tags } => change(vault.remove_tags(&note, &tags)?),
        Op::Link { from, to, label } => change(vault.link(&from, &to, label.as_deref())?),
        Op::Unlink { from, to, label } => change(vault.unlink(&from, &to, label.as_deref())?),
        Op::Move { note, parent } => change(vault.move_to(&note, parent.as_deref())?),
        Op::SetMeta { note, fields } => change(vault.set_meta(&note, &fields.into_iter().collect::<Vec<_>>())?),
        Op::Append { note, section, text } => change(vault.append(&note, &section, &text)?),
        Op::Write { note, text } => change(vault.write(&note, &text)?),
        Op::WriteBody { note, body } => change(vault.write_body(&note, &body)?),
        Op::Rename { note, path } => change(vault.rename(&note, &path)?),
        Op::Delete { note } => change(vault.delete(&note)?),
        Op::Restore { note, at } => change(vault.restore(&note, &at)?),
        Op::Undo => json!({ "commit": vault.undo()? }),
        Op::Redo { at } => json!({ "commit": vault.redo(&at)? }),
        Op::Revert { at } => json!({ "commit": vault.revert(&at)? }),
        Op::Handoff {
            title,
            summary,
            next,
            body,
            tags,
            parent,
            links,
            meta,
            status,
        } => change(vault.handoff(Handoff {
            title,
            summary,
            next,
            body,
            tags,
            parent,
            links,
            meta: meta.into_iter().collect(),
            kind: None,
            status,
        })?),
        Op::Resume { note } => serde_json::to_value(vault.resume(&note)?).unwrap_or(Value::Null),
        Op::Comment { note, quote, body } => {
            serde_json::to_value(vault.add_comment(&note, &quote, &body)?).unwrap_or(Value::Null)
        }
        Op::Reply { thread, body, resolve } => {
            serde_json::to_value(vault.reply(&thread, &body, resolve)?).unwrap_or(Value::Null)
        }
        Op::ResolveThread { thread, resolved, note } => {
            serde_json::to_value(vault.resolve_thread(&thread, resolved, note.as_deref())?).unwrap_or(Value::Null)
        }
        Op::CodeComment { note, at, body } => {
            serde_json::to_value(vault.add_code_comment(&note, at, &body)?).unwrap_or(Value::Null)
        }
        Op::Detach { note, name } => change(vault.detach(&note, &name)?),
        Op::AttachLink { note, url, name, place } => {
            let (done, name) = vault.attach_link(&note, &url, name.as_deref(), place)?;
            let mut out = change(done);
            out["name"] = json!(name);
            out
        }
    })
}
