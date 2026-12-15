//! The event log: one append-only JSON line per event in
//! `.kb/events/<year>-<month>.jsonl`, committed with the change it records.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::actor::Actor;
use crate::error::Error;
use crate::status::Status;

/// Something that happened to a note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub at: Timestamp,
    pub actor: Actor,
    /// The note's id.
    pub note: String,
    #[serde(flatten)]
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum EventKind {
    Created {
        title: String,
        path: String,
    },
    Edited {
        title: String,
    },
    StatusChanged {
        from: Option<Status>,
        to: Status,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    Tagged {
        tags: Vec<String>,
    },
    Untagged {
        tags: Vec<String>,
    },
    /// An edge to another note (by id) was added.
    Linked {
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    Unlinked {
        target: String,
    },
    /// The note moved in the tree. Ids of the old and new parents.
    ParentChanged {
        from: Option<String>,
        to: Option<String>,
    },
    MetaChanged {
        fields: Vec<String>,
    },
    /// The file was renamed or moved on disk.
    Renamed {
        from: String,
        to: String,
    },
    Deleted {
        title: String,
    },
    Restored {
        from_commit: String,
    },
    /// The day the note is due changed, or it was taken away.
    DueChanged {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<jiff::civil::Date>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<jiff::civil::Date>,
    },
    /// A handoff was written. Older logs call it `shelved`.
    #[serde(alias = "shelved")]
    HandedOff {
        summary: String,
        next: Option<String>,
    },
    Resumed,
    CommentAdded {
        thread: String,
    },
    CommentReplied {
        thread: String,
    },
    CommentResolved {
        thread: String,
    },
    CommentReopened {
        thread: String,
    },
    Undone {
        commit: String,
    },
    /// A file was attached to the note.
    Attached {
        name: String,
        size: u64,
    },
    /// An attached file was removed.
    Detached {
        name: String,
    },
}

pub(crate) const EVENTS_DIR: &str = ".kb/events";

pub(crate) struct EventLog {
    dir: PathBuf,
}

impl EventLog {
    pub(crate) fn new(root: &Path) -> EventLog {
        EventLog {
            dir: root.join(EVENTS_DIR),
        }
    }

    /// Appends events and returns the file they went into, relative to the
    /// vault root.
    pub(crate) fn append(&self, events: &[Event]) -> Result<Vec<String>, Error> {
        fs::create_dir_all(&self.dir).map_err(|source| Error::Io {
            path: self.dir.clone(),
            source,
        })?;
        let mut files = Vec::new();
        for event in events {
            let name = format!("{}.jsonl", event.at.strftime("%Y-%m"));
            let path = self.dir.join(&name);
            let mut line = serde_json::to_string(event).map_err(Error::EventEncode)?;
            line.push('\n');
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .and_then(|mut file| file.write_all(line.as_bytes()))
                .map_err(|source| Error::Io {
                    path: path.clone(),
                    source,
                })?;
            let relative = format!("{EVENTS_DIR}/{name}");
            if !files.contains(&relative) {
                files.push(relative);
            }
        }
        Ok(files)
    }

    /// Every event, oldest first. Lines that don't parse are skipped, so
    /// one bad line can't hide the rest.
    pub(crate) fn read(&self) -> Result<Vec<Event>, Error> {
        self.read_from(None)
    }

    /// The events at or after `at`, oldest first. Only the months from
    /// `at`'s on are read, so this costs a month or two of events however
    /// old the vault is.
    pub(crate) fn since(&self, at: Timestamp) -> Result<Vec<Event>, Error> {
        let mut events = self.read_from(Some(&format!("{}.jsonl", at.strftime("%Y-%m"))))?;
        events.retain(|e| e.at >= at);
        Ok(events)
    }

    /// The events in the files named `first` or later.
    fn read_from(&self, first: Option<&str>) -> Result<Vec<Event>, Error> {
        let mut events = Vec::new();
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(events),
            Err(source) => {
                return Err(Error::Io {
                    path: self.dir.clone(),
                    source,
                });
            }
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
            .filter(|p| first.is_none_or(|first| p.file_name().is_some_and(|name| name >= first)))
            .collect();
        files.sort();
        for file in files {
            let text = fs::read_to_string(&file).map_err(|source| Error::Io {
                path: file.clone(),
                source,
            })?;
            events.extend(text.lines().filter_map(|line| serde_json::from_str::<Event>(line).ok()));
        }
        events.sort_by_key(|e| e.at);
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appended_events_read_back_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let log = EventLog::new(dir.path());
        let actor = Actor::Cli { machine: "m".into() };
        let first = Event {
            at: "2026-11-30T10:00:00Z".parse().unwrap(),
            actor: actor.clone(),
            note: "a".into(),
            kind: EventKind::StatusChanged {
                from: None,
                to: Status::Active,
                reason: None,
            },
        };
        let second = Event {
            at: "2026-12-01T10:00:00Z".parse().unwrap(),
            actor,
            note: "a".into(),
            kind: EventKind::Tagged { tags: vec!["x".into()] },
        };
        let files = log.append(&[second.clone(), first.clone()]).unwrap();
        assert_eq!(files, [".kb/events/2026-12.jsonl", ".kb/events/2026-11.jsonl"]);
        assert_eq!(log.read().unwrap(), [first, second]);
    }

    #[test]
    fn since_reads_the_months_from_then_on() {
        let dir = tempfile::tempdir().unwrap();
        let log = EventLog::new(dir.path());
        let event = |at: &str| Event {
            at: at.parse().unwrap(),
            actor: Actor::Cli { machine: "m".into() },
            note: "a".into(),
            kind: EventKind::Resumed,
        };
        let (old, before, after) = (
            event("2026-10-31T23:00:00Z"),
            event("2026-11-30T09:00:00Z"),
            event("2026-11-30T11:00:00Z"),
        );
        log.append(&[old.clone(), before, after.clone()]).unwrap();
        assert_eq!(log.since("2026-11-30T10:00:00Z".parse().unwrap()).unwrap(), [after]);
        assert_eq!(
            log.since("2026-10-01T00:00:00Z".parse().unwrap()).unwrap().first(),
            Some(&old)
        );
        assert!(
            EventLog::new(&dir.path().join("none"))
                .since(Timestamp::UNIX_EPOCH)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_vault_without_events_has_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(EventLog::new(dir.path()).read().unwrap().is_empty());
    }
}
