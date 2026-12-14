//! The JSON API: reads as GETs, every write as one `POST /api/op`.

use std::collections::BTreeMap;

use kb_core::{Change, Error, Filter, Handoff, NewNote, Status, Vault};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// One write, as the web app sends it.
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
    },
    SetStatus {
        note: String,
        status: Status,
        #[serde(default)]
        reason: Option<String>,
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
    Shelve {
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
}

fn change(change: Change) -> Value {
    json!({ "note": change.note.summary, "commit": change.commit, "diff": change.diff })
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
        } => change(vault.create(NewNote {
            title,
            kind,
            status,
            tags,
            folder,
            parent,
            body,
            links,
        })?),
        Op::SetStatus { note, status, reason } => change(vault.set_status(&note, status, reason.as_deref())?),
        Op::AddTags { note, tags } => change(vault.add_tags(&note, &tags)?),
        Op::RemoveTags { note, tags } => change(vault.remove_tags(&note, &tags)?),
        Op::Link { from, to, label } => change(vault.link(&from, &to, label.as_deref())?),
        Op::Unlink { from, to, label } => change(vault.unlink(&from, &to, label.as_deref())?),
        Op::Move { note, parent } => change(vault.move_to(&note, parent.as_deref())?),
        Op::SetMeta { note, fields } => change(vault.set_meta(&note, &fields.into_iter().collect::<Vec<_>>())?),
        Op::Append { note, section, text } => change(vault.append(&note, &section, &text)?),
        Op::Write { note, text } => change(vault.write(&note, &text)?),
        Op::Rename { note, path } => change(vault.rename(&note, &path)?),
        Op::Delete { note } => change(vault.delete(&note)?),
        Op::Restore { note, at } => change(vault.restore(&note, &at)?),
        Op::Undo => json!({ "commit": vault.undo()? }),
        Op::Shelve {
            title,
            summary,
            next,
            body,
            tags,
            parent,
            links,
            meta,
        } => change(vault.shelve(Handoff {
            title,
            summary,
            next,
            body,
            tags,
            parent,
            links,
            meta: meta.into_iter().collect(),
            kind: None,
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
    })
}

/// The query string of `GET /api/notes`.
#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    pub status: Option<Status>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub tag: Option<String>,
}

impl From<ListQuery> for Filter {
    fn from(q: ListQuery) -> Filter {
        Filter {
            status: q.status,
            kind: q.kind,
            tag: q.tag,
        }
    }
}
