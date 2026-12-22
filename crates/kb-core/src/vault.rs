//! A vault: a folder of markdown notes, its `.kb/` folder and its git
//! history. The files are the truth; everything else is computed from them.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde_yaml_ng::Value;

use serde::Serialize;
use serde_yaml_ng::Mapping;

use crate::actor::Actor;
use crate::attachments::{self, Attachment, Place};
use crate::comments::{self, CommentEvent, CommentEventKind, Comments, Thread, ThreadState};
use crate::compact::{self, CompactError};
use crate::error::Error;
use crate::events::{Event, EventKind, EventLog};
use crate::graph::{Graph, Lookup};
use crate::history::{Commit, History, unified_diff};
use crate::note::{Note, NoteSummary, RESERVED_FIELDS};
use crate::search::{SearchHit, search};
use crate::settings::Settings;
use crate::status::Status;
use crate::view::NoteView;

#[cfg(all(feature = "git", feature = "global"))]
mod memory;
mod review;
#[cfg(all(feature = "git", feature = "global"))]
mod sessions;

/// The section `kb shelve` appends handoffs to.
pub const HANDOFF_SECTION: &str = "Where I left off";

/// The file that limits what agents may do.
pub const AGENTS_FILE: &str = ".kb/agents.yaml";

/// The folder that marks a vault's root.
pub const KB_DIR: &str = ".kb";

/// A note as read from disk.
#[derive(Debug, Clone)]
pub struct StoredNote {
    pub summary: NoteSummary,
    pub note: Note,
}

/// What to create.
#[derive(Debug, Clone, Default)]
pub struct NewNote {
    pub title: String,
    pub kind: Option<String>,
    pub status: Option<Status>,
    pub tags: Vec<String>,
    /// A folder inside the vault to put the file in.
    pub folder: Option<String>,
    /// The note to put this one under in the tree.
    pub parent: Option<String>,
    /// The body after the `# Title` heading.
    pub body: Option<String>,
    /// Notes to link to.
    pub links: Vec<String>,
    /// The day it's due.
    pub due: Option<jiff::civil::Date>,
}

/// A markdown file kb can't read as a note, such as one whose frontmatter
/// isn't valid YAML. It's left out of the vault's notes, and the rest load.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct UnreadableNote {
    /// The file, relative to the vault's root.
    pub path: String,
    /// What's wrong with it, and how to fix it where that's known.
    pub problem: String,
}

/// Which notes to list.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub status: Option<Status>,
    pub kind: Option<String>,
    pub tag: Option<String>,
}

impl Filter {
    /// With no status asked for, archived notes are left out: they show
    /// only when you ask for the archive.
    fn matches(&self, note: &NoteSummary) -> bool {
        self.status
            .map_or(note.status != Status::Archived, |s| note.status == s)
            && self.kind.as_deref().is_none_or(|k| note.kind.as_deref() == Some(k))
            && self.tag.as_deref().is_none_or(|t| note.tags.iter().any(|x| x == t))
    }
}

/// The result of a change: the note after it and the commit that recorded
/// it (`None` when nothing changed or on a dry run). On a dry run, `diff`
/// shows what would have been written.
#[derive(Debug, Clone)]
pub struct Change {
    pub note: StoredNote,
    pub commit: Option<String>,
    pub diff: Option<String>,
}

impl Change {
    fn unchanged(note: StoredNote) -> Change {
        Change {
            note,
            commit: None,
            diff: None,
        }
    }
}

/// What `kb handoff` records.
#[derive(Debug, Clone, Default)]
pub struct Handoff {
    pub title: String,
    pub summary: String,
    pub next: Option<String>,
    pub body: Option<String>,
    pub tags: Vec<String>,
    pub parent: Option<String>,
    pub links: Vec<String>,
    pub meta: Vec<(String, String)>,
    /// The type for a new work note; `work` if not given.
    pub kind: Option<String>,
    /// The status to leave the note in. Without one, a new note or an
    /// active one goes to `todo`, so someone picks it up, and any other
    /// keeps its status.
    pub status: Option<Status>,
}

/// A note at the other end of an edge.
#[derive(Debug, Clone, Serialize)]
pub struct LinkedNote {
    #[serde(flatten)]
    pub note: NoteSummary,
    pub label: Option<String>,
}

/// What `kb resume` hands an agent.
#[derive(Debug, Clone, Serialize)]
pub struct ResumePack {
    pub note: NoteSummary,
    pub body: String,
    pub meta: Mapping,
    pub parent: Option<NoteSummary>,
    /// The newest entry under "Where I left off".
    pub handoff: Option<String>,
    pub links: Vec<LinkedNote>,
    pub backlinks: Vec<LinkedNote>,
    pub comments: Vec<Thread>,
    pub history: Vec<Commit>,
    /// The commit that set the note to active, if it wasn't already.
    pub commit: Option<String>,
}

/// What agents may do, from `.kb/agents.yaml`. Agents can never delete.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct AgentLimits {
    /// Folders agents may not write in, such as `personal/`.
    deny_paths: Vec<String>,
}

pub struct Vault {
    root: PathBuf,
    actor: Actor,
    history: History,
    events: EventLog,
    comments: Comments,
    dry_run: bool,
    settings: Settings,
    /// What the last read of every note left out.
    unreadable: Mutex<Vec<UnreadableNote>>,
}

impl Vault {
    /// Makes `root` a vault: a `.kb/` folder and a git repository (reusing
    /// one that's there), with a first commit.
    pub fn init(root: &Path, actor: Actor) -> Result<Vault, Error> {
        let kb = root.join(KB_DIR);
        if kb.is_dir() {
            return Err(Error::AlreadyAVault {
                path: root.to_path_buf(),
            });
        }
        fs::create_dir_all(kb.join("events")).map_err(|source| Error::Io {
            path: kb.clone(),
            source,
        })?;
        write(&kb.join(".gitignore"), "cache/\n")?;
        write(&kb.join("events").join(".gitkeep"), "")?;
        write(
            &root.join(AGENTS_FILE),
            "# What agents using the kb CLI may do. Agents can never delete notes.\n\
             # Folders agents may not write in, for example: [personal/]\n\
             deny_paths: []\n",
        )?;
        let vault = Vault::at(root, actor)?;
        vault.history.commit_all("init: vault", &vault.actor)?;
        Ok(vault)
    }

    /// Opens the vault whose root is `root`.
    pub fn open(root: &Path, actor: Actor) -> Result<Vault, Error> {
        if !root.join(KB_DIR).is_dir() {
            return Err(Error::NotAVault {
                path: root.to_path_buf(),
            });
        }
        Vault::at(root, actor)
    }

    /// Opens the vault that `start` is in, looking in each folder above it.
    pub fn discover(start: &Path, actor: Actor) -> Result<Vault, Error> {
        let root = find_root(start).ok_or_else(|| Error::NotAVault {
            path: start.to_path_buf(),
        })?;
        Vault::at(&root, actor)
    }

    fn at(root: &Path, actor: Actor) -> Result<Vault, Error> {
        Ok(Vault {
            root: root.to_path_buf(),
            history: History::open_or_init(root)?,
            events: EventLog::new(root),
            comments: Comments::new(root),
            actor,
            dry_run: false,
            settings: Settings::default(),
            unreadable: Mutex::default(),
        })
    }

    /// Uses these settings, as the global store holds them; the defaults
    /// until set.
    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// With dry run on, changes are worked out and returned with a diff,
    /// but nothing is written or committed.
    pub fn set_dry_run(&mut self, dry_run: bool) {
        self.dry_run = dry_run;
    }

    fn limits(&self) -> AgentLimits {
        fs::read_to_string(self.root.join(AGENTS_FILE))
            .ok()
            .and_then(|text| serde_yaml_ng::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Refuses a write an agent isn't allowed to make.
    fn check_write(&self, note: &StoredNote) -> Result<(), Error> {
        if !matches!(self.actor, Actor::Agent { .. }) {
            return Ok(());
        }
        for denied in self.limits().deny_paths {
            let denied = denied.trim_matches('/');
            if !denied.is_empty()
                && (note.summary.path == denied || note.summary.path.starts_with(&format!("{denied}/")))
            {
                return Err(Error::Refused(format!(
                    "{AGENTS_FILE} doesn't let agents write in {denied}/."
                )));
            }
        }
        Ok(())
    }

    /// Refuses a change to an archived note: it's read-only until it's
    /// unarchived. Its status can still change, and it can be deleted.
    fn check_open(&self, note: &StoredNote) -> Result<(), Error> {
        if note.summary.status != Status::Archived {
            return Ok(());
        }
        Err(Error::Refused(format!(
            "{title} is archived, so it can't be changed. Unarchive it first: kb unarchive \"{title}\".",
            title = note.summary.title
        )))
    }

    /// Holds off other writes to this vault, from any process, until the
    /// guard drops. A dry run writes nothing, so it doesn't wait.
    fn lock(&self) -> Result<Option<crate::lock::WriteLock>, Error> {
        if self.dry_run {
            return Ok(None);
        }
        crate::lock::WriteLock::acquire(&self.root).map(Some)
    }

    /// Whether writes only report what they would change.
    pub fn is_dry_run(&self) -> bool {
        self.dry_run
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn actor(&self) -> &Actor {
        &self.actor
    }

    /// Every note in the vault, sorted by path. Hidden folders such as
    /// `.git` and `.kb` are skipped. A file that can't be read as a note is
    /// left out, so it never hides the others; [`Vault::unreadable`] says
    /// which.
    pub fn notes(&self) -> Result<Vec<StoredNote>, Error> {
        let mut notes = Vec::new();
        let mut unreadable = Vec::new();
        for path in self.note_paths()? {
            let problem = match self.read(&path) {
                Ok(note) => {
                    notes.push(note);
                    continue;
                }
                // Deleted since the folder was listed.
                Err(Error::Io { source, .. }) if source.kind() == ErrorKind::NotFound => continue,
                Err(Error::Io { source, .. }) if source.kind() == ErrorKind::InvalidData => {
                    "it isn't UTF-8 text.".to_string()
                }
                Err(Error::Io { source, .. }) => source.to_string(),
                Err(Error::Parse { source, .. }) => source.to_string(),
                Err(Error::BadStatus { source, .. }) => source.to_string(),
                Err(other) => return Err(other),
            };
            unreadable.push(UnreadableNote { path, problem });
        }
        *self.unreadable.lock().unwrap_or_else(PoisonError::into_inner) = unreadable;
        Ok(notes)
    }

    /// The files the last read of the vault's notes left out, sorted by path.
    pub fn unreadable(&self) -> Vec<UnreadableNote> {
        self.unreadable.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The note `query` names among `notes`, just read. When it names a file
    /// that couldn't be read, the error says what's wrong with the file, not
    /// that there's no such note.
    pub(crate) fn find_in<'a>(&self, notes: &'a [StoredNote], query: &str) -> Result<&'a StoredNote, Error> {
        resolve_in(notes, query).map_err(|err| {
            let Error::NotFound { .. } = err else { return err };
            let q = query.trim();
            let named = |path: &str| {
                let stem = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".md");
                path.eq_ignore_ascii_case(q) || stem.eq_ignore_ascii_case(q) || stem == slug(q)
            };
            self.unreadable()
                .iter()
                .find(|n| named(&n.path))
                .and_then(|n| self.read(&n.path).err())
                .unwrap_or(err)
        })
    }

    /// The paths of every note, relative to the root, with `/` separators,
    /// sorted. Hidden folders such as `.kb/` and `.git/` are skipped.
    pub fn note_paths(&self) -> Result<Vec<String>, Error> {
        let mut paths = Vec::new();
        collect_markdown(&self.root, &self.root, &mut paths)?;
        paths.sort();
        Ok(paths)
    }

    /// A note with everything a reader needs: its frontmatter, body, place
    /// in the tree, links and backlinks.
    pub fn view(&self, query: &str) -> Result<NoteView, Error> {
        let stored = self.resolve(query)?;
        Ok(NoteView::build(&stored, &self.graph()?))
    }

    /// Reads one note by its path relative to the root.
    pub fn read(&self, path: &str) -> Result<StoredNote, Error> {
        let full = self.root.join(path);
        let text = fs::read_to_string(&full).map_err(|source| Error::Io { path: full, source })?;
        let note = Note::parse(&text).map_err(|source| Error::Parse {
            path: path.to_string(),
            source,
        })?;
        summarize(path, note)
    }

    /// Notes matching a filter, sorted by title.
    pub fn list(&self, filter: &Filter) -> Result<Vec<NoteSummary>, Error> {
        let mut notes: Vec<NoteSummary> = self
            .notes()?
            .into_iter()
            .map(|n| n.summary)
            .filter(|n| filter.matches(n))
            .collect();
        notes.sort_by_key(|n| n.title.to_lowercase());
        Ok(notes)
    }

    /// Finds one note by id, path, title or file name, ignoring case. A
    /// title fragment works too when exactly one note's title contains it.
    pub fn resolve(&self, query: &str) -> Result<StoredNote, Error> {
        let notes = self.notes()?;
        self.find_in(&notes, query).cloned()
    }

    pub fn graph(&self) -> Result<Graph, Error> {
        Ok(Graph::build(&self.notes()?))
    }

    pub fn search(&self, query: &str) -> Result<Vec<SearchHit>, Error> {
        Ok(search(&self.notes()?, query))
    }

    pub fn events(&self, note: Option<&str>) -> Result<Vec<Event>, Error> {
        let events = self.events.read()?;
        Ok(match note {
            Some(id) => events.into_iter().filter(|e| e.note == id).collect(),
            None => events,
        })
    }

    /// Commits newest first, for the whole vault or one note. A note's
    /// commits include the ones that changed its attachments.
    pub fn log(&self, note: Option<&StoredNote>, limit: usize) -> Result<Vec<Commit>, Error> {
        match note {
            Some(n) => {
                let files = attachments_dir(&n.summary.id);
                let compacted = format!("{}/{}", compact::COMPACTED_DIR, n.summary.id);
                self.history
                    .log_any(&[n.summary.path.as_str(), files.as_str(), compacted.as_str()], limit)
            }
            None => self.history.log(None, limit),
        }
    }

    /// The checked-out git branch, if HEAD is on one.
    pub fn branch(&self) -> Option<String> {
        self.history.branch()
    }

    /// How many files have changes that aren't committed yet.
    pub fn uncommitted(&self) -> Result<usize, Error> {
        self.history.uncommitted()
    }

    /// The note's text at a commit.
    pub fn note_at(&self, note: &StoredNote, rev: &str) -> Result<Option<String>, Error> {
        self.history.file_at(rev, &note.summary.path)
    }

    /// What changed in a note since a commit (by default, the last one).
    pub fn diff(&self, note: &StoredNote, rev: Option<&str>) -> Result<String, Error> {
        let old = match rev {
            Some(rev) => self.history.file_at(rev, &note.summary.path)?,
            // By default, the change the note's last commit made.
            None => match self.history.log(Some(&note.summary.path), 2)?.get(1) {
                Some(before) => self.history.file_at(&before.id, &note.summary.path)?,
                None => None,
            },
        }
        .unwrap_or_default();
        let new = note.note.to_markdown();
        Ok(unified_diff(
            &old,
            &new,
            &format!("a/{}", note.summary.path),
            &format!("b/{}", note.summary.path),
        ))
    }

    pub fn create(&self, new: NewNote) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let title = new.title.trim();
        if title.is_empty() {
            return Err(Error::Invalid("a note needs a title.".into()));
        }
        let notes = self.notes()?;
        let id = crate::clock::new_id();
        let today = crate::clock::zoned_now().date().to_string();
        let mut note = Note::new(&id, title, new.status.unwrap_or_default(), &today);
        if let Some(kind) = &new.kind {
            note.set("type", Value::from(kind.as_str()));
        }
        if new.due.is_some() {
            note.set_due(new.due);
        }
        note.add_tags(new.tags.iter().map(String::as_str));
        for link in &new.links {
            let target = self.find_in(&notes, link)?;
            note.add_link(&target.summary.title, None);
        }
        if let Some(parent) = &new.parent {
            let parent = self.find_in(&notes, parent)?;
            self.check_open(parent)?;
            note.set_parent(&parent.summary.title);
        }
        if let Some(body) = &new.body {
            note.set_body(format!("# {title}\n\n{}\n", body.trim_end()));
        }
        let folder = new.folder.as_deref().unwrap_or("").trim_matches('/');
        let path = self.free_path(folder, &slug(title));
        let stored = summarize(&path, note)?;
        self.check_write(&stored)?;
        let event = self.event(
            &stored,
            EventKind::Created {
                title: title.to_string(),
                path: path.clone(),
            },
        );
        self.save(stored, None, vec![event], &format!("new: {title}"))
    }

    fn free_path(&self, folder: &str, stem: &str) -> String {
        let join = |name: String| {
            if folder.is_empty() {
                name
            } else {
                format!("{folder}/{name}")
            }
        };
        let mut candidate = join(format!("{stem}.md"));
        let mut n = 2;
        while self.root.join(&candidate).exists() {
            candidate = join(format!("{stem}-{n}.md"));
            n += 1;
        }
        candidate
    }

    pub fn set_status(&self, query: &str, status: Status, reason: Option<&str>) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        let from = stored.note.status().ok().flatten();
        if from == Some(status) {
            return Ok(Change::unchanged(stored));
        }
        if status == Status::Archived {
            self.check_children_archived(&stored)?;
        }
        stored.note.set_status(status);
        let event = self.event(
            &stored,
            EventKind::StatusChanged {
                from,
                to: status,
                reason: reason.map(str::to_string),
            },
        );
        let title = stored.summary.title.clone();
        self.save(stored, None, vec![event], &format!("status: {title} -> {status}"))
    }

    /// Sets the day a note is due, or with `None` takes its due date away.
    pub fn set_due(&self, query: &str, due: Option<jiff::civil::Date>) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let from = stored.note.due();
        if from == due {
            return Ok(Change::unchanged(stored));
        }
        stored.note.set_due(due);
        let event = self.event(&stored, EventKind::DueChanged { from, to: due });
        let title = stored.summary.title.clone();
        let message = match due {
            Some(due) => format!("due: {title} -> {due}"),
            None => format!("due: {title} -> none"),
        };
        let stored = summarize(&stored.summary.path, stored.note)?;
        self.save(stored, None, vec![event], &message)
    }

    /// A note is archived only after every note under it, so no note is
    /// left under one that's out of sight.
    fn check_children_archived(&self, stored: &StoredNote) -> Result<(), Error> {
        let notes = self.notes()?;
        let graph = Graph::build(&notes);
        let under = graph.descendants(&stored.summary.id);
        let mut open: Vec<&str> = notes
            .iter()
            .filter(|n| under.contains(&n.summary.id) && n.summary.status != Status::Archived)
            .map(|n| n.summary.title.as_str())
            .collect();
        if open.is_empty() {
            return Ok(());
        }
        open.sort_unstable();
        let count = open.len();
        let names = if count > 5 {
            format!("{} and {} more", open[..5].join(", "), count - 5)
        } else {
            open.join(", ")
        };
        Err(Error::Invalid(format!(
            "{} has {} under it that {} archived: {names}. Archive {} first, or move {} out from under it.",
            stored.summary.title,
            if count == 1 { "a note" } else { "notes" },
            if count == 1 { "isn't" } else { "aren't" },
            if count == 1 { "it" } else { "them" },
            if count == 1 { "it" } else { "them" },
        )))
    }

    /// Archives a note: it leaves the tree, the board and the graph, and
    /// can't be changed until it's unarchived. Every note under it has to
    /// be archived first.
    pub fn archive(&self, query: &str) -> Result<Change, Error> {
        self.set_status(query, Status::Archived, None)
    }

    /// Takes a note out of the archive, back to the status it had before it
    /// was archived (todo if that isn't recorded).
    pub fn unarchive(&self, query: &str) -> Result<Change, Error> {
        let stored = self.resolve(query)?;
        if stored.summary.status != Status::Archived {
            return Ok(Change::unchanged(stored));
        }
        let before = self
            .events(Some(&stored.summary.id))?
            .into_iter()
            .rev()
            .find_map(|e| match e.kind {
                EventKind::StatusChanged {
                    from,
                    to: Status::Archived,
                    ..
                } => Some(from),
                _ => None,
            })
            .flatten()
            .filter(|s| *s != Status::Archived)
            .unwrap_or_default();
        self.set_status(&stored.summary.id, before, None)
    }

    pub fn add_tags(&self, query: &str, tags: &[String]) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let added = stored.note.add_tags(tags.iter().map(String::as_str));
        if added.is_empty() {
            return Ok(Change::unchanged(stored));
        }
        let message = format!("tag: {} +{}", stored.summary.title, added.join(" +"));
        let event = self.event(&stored, EventKind::Tagged { tags: added });
        self.save(stored, None, vec![event], &message)
    }

    pub fn remove_tags(&self, query: &str, tags: &[String]) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let removed = stored.note.remove_tags(tags.iter().map(String::as_str));
        if removed.is_empty() {
            return Ok(Change::unchanged(stored));
        }
        let message = format!("tag: {} -{}", stored.summary.title, removed.join(" -"));
        let event = self.event(&stored, EventKind::Untagged { tags: removed });
        self.save(stored, None, vec![event], &message)
    }

    /// Adds an edge from one note to another, with an optional label such
    /// as "blocked by". Edges show in the graph and as backlinks.
    pub fn link(&self, from: &str, to: &str, label: Option<&str>) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let notes = self.notes()?;
        let mut stored = self.find_in(&notes, from)?.clone();
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let target = self.find_in(&notes, to)?;
        if target.summary.id == stored.summary.id {
            return Err(Error::Invalid("a note can't link to itself.".into()));
        }
        let label = label.map(str::trim).filter(|l| !l.is_empty()).map(str::to_string);
        let lookup = Lookup::new(&notes);
        let names_target = |name: &str| {
            lookup
                .find(name)
                .iter()
                .any(|&i| notes[i].summary.id == target.summary.id)
        };
        if stored
            .note
            .body_links()
            .iter()
            .any(|l| l.label == label && names_target(&l.target))
        {
            return Ok(Change::unchanged(stored));
        }
        let title = target.summary.title.clone();
        stored.note.add_link(&title, label.as_deref());
        let message = match &label {
            Some(label) => format!("link: {} -> {title} ({label})", stored.summary.title),
            None => format!("link: {} -> {title}", stored.summary.title),
        };
        let event = self.event(
            &stored,
            EventKind::Linked {
                target: target.summary.id.clone(),
                label,
            },
        );
        self.save(stored, None, vec![event], &message)
    }

    /// Removes the links from one note to another written in its Links
    /// section (or the old frontmatter `links:` list): all of them, or only
    /// the one with `label`. Links in the rest of the text stay, since
    /// they're part of what it says.
    pub fn unlink(&self, from: &str, to: &str, label: Option<&str>) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let notes = self.notes()?;
        let mut stored = self.find_in(&notes, from)?.clone();
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let target = self.find_in(&notes, to)?;
        let lookup = Lookup::new(&notes);
        let mut written: Vec<String> = stored
            .note
            .links()
            .into_iter()
            .map(|l| l.target)
            .chain(stored.note.body_links().into_iter().map(|l| l.target))
            .filter(|t| lookup.find(t).iter().any(|&i| notes[i].summary.id == target.summary.id))
            .collect();
        written.sort();
        written.dedup();
        let mut removed = 0;
        for title in &written {
            removed += stored.note.remove_link(title, label);
        }
        if removed == 0 {
            return Ok(Change::unchanged(stored));
        }
        let message = format!("unlink: {} -> {}", stored.summary.title, target.summary.title);
        let event = self.event(
            &stored,
            EventKind::Unlinked {
                target: target.summary.id.clone(),
            },
        );
        self.save(stored, None, vec![event], &message)
    }

    /// Moves the links every note keeps in the old frontmatter `links:`
    /// list into its body's Links section, in one commit. Returns how many
    /// links moved.
    pub fn move_links_to_body(&self) -> Result<(usize, Option<String>), Error> {
        let _lock = self.lock()?;
        let mut moved = 0;
        let mut paths = Vec::new();
        for mut stored in self.notes()? {
            if stored.note.links().is_empty() && stored.note.frontmatter().get(crate::note::LINKS_FIELD).is_none() {
                continue;
            }
            if self.check_write(&stored).is_err() {
                continue;
            }
            moved += stored.note.move_links_to_body();
            if !self.dry_run {
                write(&self.root.join(&stored.summary.path), &stored.note.to_markdown())?;
            }
            paths.push(stored.summary.path.clone());
        }
        if paths.is_empty() || self.dry_run {
            return Ok((moved, None));
        }
        let commit = self.history.commit(&paths, "links: move into note text", &self.actor)?;
        Ok((moved, commit))
    }

    /// Places a note under a parent in the tree, or at the top with `None`.
    /// The file stays where it is. A parent that would make a loop is
    /// refused.
    pub fn move_to(&self, query: &str, parent: Option<&str>) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let notes = self.notes()?;
        let mut stored = self.find_in(&notes, query)?.clone();
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let graph = Graph::build(&notes);
        let old_parent = graph.parents.get(&stored.summary.id).cloned();
        let new_parent = match parent {
            None => None,
            Some(parent) => {
                let parent = self.find_in(&notes, parent)?;
                if parent.summary.id == stored.summary.id {
                    return Err(Error::Invalid("a note can't be its own parent.".into()));
                }
                self.check_open(parent)?;
                if graph.descendants(&stored.summary.id).contains(&parent.summary.id) {
                    return Err(Error::Invalid(format!(
                        "{} is under {}, so it can't also be its parent. Move it somewhere else first.",
                        parent.summary.title, stored.summary.title
                    )));
                }
                Some(parent)
            }
        };
        let new_id = new_parent.map(|p| p.summary.id.clone());
        if new_id == old_parent && (new_id.is_some() || stored.note.parent().is_none()) {
            return Ok(Change::unchanged(stored));
        }
        let message = match new_parent {
            Some(p) => {
                stored.note.set_parent(&p.summary.title);
                format!("move: {} under {}", stored.summary.title, p.summary.title)
            }
            None => {
                stored.note.clear_parent();
                format!("move: {} to the top", stored.summary.title)
            }
        };
        let event = self.event(
            &stored,
            EventKind::ParentChanged {
                from: old_parent,
                to: new_id,
            },
        );
        self.save(stored, None, vec![event], &message)
    }

    /// Sets free metadata fields such as `repo` or `due`. An empty value
    /// removes the field. Fields kb manages, such as `status`, have their
    /// own commands and are refused here.
    pub fn set_meta(&self, query: &str, fields: &[(String, String)]) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let mut changed = Vec::new();
        for (key, value) in fields {
            let key = key.trim();
            if key.is_empty() || RESERVED_FIELDS.contains(&key) {
                return Err(Error::Invalid(format!(
                    "`{key}` can't be set as metadata. Use kb's own command for it, such as kb status set or kb move."
                )));
            }
            let before = stored.note.frontmatter().get(key).cloned();
            let after = scalar(value);
            match &after {
                None => {
                    stored.note.remove(key);
                }
                Some(v) => stored.note.set(key, v.clone()),
            }
            if before != after {
                changed.push(key.to_string());
            }
        }
        if changed.is_empty() {
            return Ok(Change::unchanged(stored));
        }
        let message = format!("meta: {} {}", stored.summary.title, changed.join(", "));
        let event = self.event(&stored, EventKind::MetaChanged { fields: changed });
        self.save(stored, None, vec![event], &message)
    }

    /// Adds text under a heading in the body.
    pub fn append(&self, query: &str, heading: &str, text: &str) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        stored.note.append_to_section(heading, text);
        let event = self.event(
            &stored,
            EventKind::Edited {
                title: stored.summary.title.clone(),
            },
        );
        let message = format!("edit: {} ({heading})", stored.summary.title);
        self.save(stored, None, vec![event], &message)
    }

    /// Adds an item to a note's to-do list.
    pub fn add_todo(&self, query: &str, text: &str) -> Result<Change, Error> {
        if text.trim().is_empty() {
            return Err(Error::Invalid("a to-do needs some text.".into()));
        }
        self.change_todos(query, "add", None, |note| {
            note.add_todo(text);
            true
        })
    }

    /// Ticks or unticks item `index` (from 0) of a note's to-do list.
    pub fn set_todo(&self, query: &str, index: usize, done: bool) -> Result<Change, Error> {
        self.change_todos(query, if done { "tick" } else { "untick" }, Some(index), |note| {
            note.set_todo(index, done)
        })
    }

    /// Takes item `index` (from 0) off a note's to-do list.
    pub fn remove_todo(&self, query: &str, index: usize) -> Result<Change, Error> {
        self.change_todos(query, "remove", Some(index), |note| note.remove_todo(index))
    }

    /// Squashes the ticked items of a note's to-do list into one pill at
    /// the top of the list, taking in the pill earlier ones went into, so
    /// the list keeps its open items and new ones go on after them.
    pub fn compact_todos(&self, query: &str) -> Result<Change, Error> {
        self.settings.check_todos()?;
        let _lock = self.lock()?;
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let title = stored.summary.title.clone();
        let heap = self.compacted_of(&stored)?;
        let id = loop {
            let id = crate::clock::new_id().to_lowercase()[20..].to_string();
            if !heap.contains_key(&id) && !stored.note.body().contains(&id) {
                break id;
            }
        };
        let cut = compact::cut_done_todos(stored.note.body(), &id, |pill| heap.get(pill).cloned())
            .map_err(|_| Error::Invalid(format!("{title} has no finished to-dos to compact.")))?;
        stored.note.set_body(cut.body);
        let relative = compact::path(&stored.summary.id, &id);
        let mut files = vec![relative.clone()];
        if !self.dry_run {
            self.write_aside(&relative, &cut.text)?;
        }
        for old in &cut.merged {
            let old = compact::path(&stored.summary.id, old);
            if !self.dry_run {
                let full = self.root.join(&old);
                match fs::remove_file(&full) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(source) => return Err(Error::Io { path: full, source }),
                }
            }
            files.push(old);
        }
        let event = self.event(&stored, EventKind::Edited { title: title.clone() });
        let message = format!("compact: {title} ({})", cut.label);
        self.save_with(stored, None, vec![event], &message, files)
    }

    /// Compacts part of a note into a pill: the section under `heading`,
    /// or with no heading everything so far, moves out of the note into a
    /// file kept beside it, and a pill at the bottom of the note points to
    /// it. The pill says `summary`, or the heading. Compacting everything
    /// takes earlier pills along, so pills end up inside pills.
    pub fn compact(&self, query: &str, summary: Option<&str>) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let title = stored.summary.title.clone();
        let cut = compact::cut(stored.note.body(), &title)
            .map_err(|_| Error::Invalid(format!("{title} has nothing to compact.")))?;
        let heap = self.compacted_of(&stored)?;
        let id = loop {
            let id = crate::clock::new_id().to_lowercase()[20..].to_string();
            if !heap.contains_key(&id) && compact::find(stored.note.body(), &id).is_none() {
                break id;
            }
        };
        let label = summary
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| "Compacted".to_string());
        stored
            .note
            .set_body(compact::place(&cut.body, &compact::token(&id, &label)));
        let relative = compact::path(&stored.summary.id, &id);
        if !self.dry_run {
            self.write_aside(&relative, &cut.text)?;
        }
        let event = self.event(&stored, EventKind::Edited { title: title.clone() });
        self.save_with(stored, None, vec![event], &format!("compact: {title}"), vec![relative])
    }

    /// Compacts a run of a note's body into a pill right where it was: a
    /// few words inside a sentence, or whole lines. `body`, when given, is
    /// the body as it reads now with edits not yet saved: it's saved along
    /// with the pill, and the selection counts in it. The pill says
    /// `summary`, or the text's first words.
    pub fn compact_selection(
        &self,
        query: &str,
        selection: &compact::Selection,
        summary: Option<&str>,
        body: Option<&str>,
    ) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let title = stored.summary.title.clone();
        let base = body.unwrap_or(stored.note.body()).to_string();
        let heap = self.compacted_of(&stored)?;
        let id = loop {
            let id = crate::clock::new_id().to_lowercase()[20..].to_string();
            if !heap.contains_key(&id) && !base.contains(&id) {
                break id;
            }
        };
        let cut = selection
            .locate(&base)
            .and_then(|span| compact::cut_span(&base, span, &id, summary))
            .map_err(|error| {
                Error::Invalid(match error {
                    CompactError::NotFound => match selection {
                        compact::Selection::Text { text, .. } => {
                            format!("{title} has no text \"{}\" to compact.", text.trim())
                        }
                        _ => format!("{title} has no such text to compact."),
                    },
                    CompactError::Many(n) => match selection {
                        compact::Selection::Text {
                            occurrence: Some(at), ..
                        } => format!("That text is in {title} {n} times, so there's no occurrence {at}."),
                        _ => format!(
                            "That text is in {title} {n} times. Say which with an occurrence from 1 to {n}, or give more of it."
                        ),
                    },
                    CompactError::NoLines(n) => {
                        format!("{title}'s body has {n} lines: give lines from 1 to {n}, the first no later than the last.")
                    }
                    other => other.why(),
                })
            })?;
        stored.note.set_body(cut.body);
        let relative = compact::path(&stored.summary.id, &id);
        if !self.dry_run {
            self.write_aside(&relative, &cut.text)?;
        }
        let event = self.event(&stored, EventKind::Edited { title: title.clone() });
        let message = format!("compact: {title} ({})", cut.label);
        self.save_with(stored, None, vec![event], &message, vec![relative])
    }

    /// Puts a pill's text back where the pill is, by its id or its label,
    /// and drops the file that kept it. A pill inside another pill opens
    /// back into that one's text.
    pub fn uncompact(&self, query: &str, which: &str) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let title = stored.summary.title.clone();
        let heap = self.compacted_of(&stored)?;
        let (host, pill) = self.locate(&stored, &heap, which)?;
        let content = heap.get(&pill.id).ok_or_else(|| {
            Error::Invalid(format!(
                "The text of {title}'s pill \"{}\" isn't in the vault any more.",
                pill.label
            ))
        })?;
        let mut files = Vec::new();
        match &host {
            None => stored
                .note
                .set_body(compact::restore(stored.note.body(), &pill, content)),
            Some(parent) => {
                let relative = compact::path(&stored.summary.id, parent);
                if !self.dry_run {
                    self.write_aside(&relative, &compact::restore(&heap[parent], &pill, content))?;
                }
                files.push(relative);
            }
        }
        let relative = compact::path(&stored.summary.id, &pill.id);
        if !self.dry_run {
            let full = self.root.join(&relative);
            fs::remove_file(&full).map_err(|source| Error::Io { path: full, source })?;
        }
        files.push(relative);
        let event = self.event(&stored, EventKind::Edited { title: title.clone() });
        let message = format!("uncompact: {title} ({})", pill.label);
        self.save_with(stored, None, vec![event], &message, files)
    }

    /// The text a pill points to, by its id or its label, one level down:
    /// pills inside it stay pills.
    pub fn expand(&self, query: &str, which: &str) -> Result<(compact::Pill, String), Error> {
        let stored = self.resolve(query)?;
        let heap = self.compacted_of(&stored)?;
        let (_, pill) = self.locate(&stored, &heap, which)?;
        let text = heap.get(&pill.id).cloned().ok_or_else(|| {
            Error::Invalid(format!(
                "The text of {}'s pill \"{}\" isn't in the vault any more.",
                stored.summary.title, pill.label
            ))
        })?;
        Ok((pill, text))
    }

    /// The text each of a note's pills points to, by pill id.
    pub fn compacted_of(&self, stored: &StoredNote) -> Result<BTreeMap<String, String>, Error> {
        let dir = self.root.join(compact::COMPACTED_DIR).join(&stored.summary.id);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
            Err(source) => return Err(Error::Io { path: dir, source }),
        };
        let mut out = BTreeMap::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".md") else { continue };
            let path = entry.path();
            let text = fs::read_to_string(&path).map_err(|source| Error::Io { path, source })?;
            out.insert(id.to_string(), text);
        }
        Ok(out)
    }

    /// Finds a pill in a note, or inside one of its pills: where it is
    /// (`None` for the note itself, or the id of the pill holding it) and
    /// the pill.
    fn locate(
        &self,
        stored: &StoredNote,
        heap: &BTreeMap<String, String>,
        which: &str,
    ) -> Result<(Option<String>, compact::Pill), Error> {
        if let Some(pill) = compact::find(stored.note.body(), which) {
            return Ok((None, pill));
        }
        for (id, text) in heap {
            if let Some(pill) = compact::find(text, which) {
                return Ok((Some(id.clone()), pill));
            }
        }
        let title = &stored.summary.title;
        let all = compact::pills(stored.note.body());
        Err(Error::Invalid(if all.is_empty() && heap.is_empty() {
            format!("{title} has nothing compacted.")
        } else {
            format!(
                "{title} has no pill \"{}\". Its pills: {}.",
                which.trim(),
                all.iter()
                    .map(|p| format!("{} ({})", p.id, p.label))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }))
    }

    fn write_aside(&self, relative: &str, text: &str) -> Result<(), Error> {
        let full = self.root.join(relative);
        if let Some(dir) = full.parent() {
            fs::create_dir_all(dir).map_err(|source| Error::Io {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        write(&full, &format!("{}\n", text.trim_matches('\n')))
    }

    fn change_todos(
        &self,
        query: &str,
        verb: &str,
        index: Option<usize>,
        change: impl FnOnce(&mut Note) -> bool,
    ) -> Result<Change, Error> {
        self.settings.check_todos()?;
        let _lock = self.lock()?;
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        if let Some(index) = index {
            let count = stored.note.todos().len();
            if index >= count {
                return Err(Error::Invalid(match count {
                    0 => format!("{} has no to-do list.", stored.summary.title),
                    n => format!(
                        "{} has {n} to-dos; there's no number {}.",
                        stored.summary.title,
                        index + 1
                    ),
                }));
            }
        }
        if !change(&mut stored.note) {
            return Ok(Change::unchanged(stored));
        }
        let event = self.event(
            &stored,
            EventKind::Edited {
                title: stored.summary.title.clone(),
            },
        );
        let message = format!("todo: {} ({verb})", stored.summary.title);
        self.save(stored, None, vec![event], &message)
    }

    /// Replaces a note's body and keeps its frontmatter, as the app saves a
    /// ticked task.
    pub fn write_body(&self, query: &str, body: &str) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        if stored.note.body() == body {
            return Ok(Change::unchanged(stored));
        }
        let message = edit_message(&stored.summary.title, stored.note.body(), body);
        stored.note.set_body(body);
        let event = self.event(
            &stored,
            EventKind::Edited {
                title: stored.summary.title.clone(),
            },
        );
        self.save(stored, None, vec![event], &message)
    }

    /// Replaces a note's whole text, as an editor saves it. The id stays
    /// the same even if the new text drops it.
    pub fn write(&self, query: &str, text: &str) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let mut note = Note::parse(text).map_err(|source| Error::Parse {
            path: stored.summary.path.clone(),
            source,
        })?;
        if note.id() != Some(stored.summary.id.as_str()) {
            note.set("id", Value::from(stored.summary.id.as_str()));
        }
        if note.to_markdown() == stored.note.to_markdown() {
            return Ok(Change::unchanged(stored));
        }
        let before = stored.note.status().ok().flatten();
        let after = note.status().map_err(|source| Error::BadStatus {
            path: stored.summary.path.clone(),
            source,
        })?;
        let message = edit_message(&stored.summary.title, stored.note.body(), note.body());
        let updated = summarize(&stored.summary.path, note)?;
        let mut events = vec![self.event(
            &updated,
            EventKind::Edited {
                title: updated.summary.title.clone(),
            },
        )];
        if let Some(after) = after.filter(|a| Some(*a) != before) {
            events.push(self.event(
                &updated,
                EventKind::StatusChanged {
                    from: before,
                    to: after,
                    reason: None,
                },
            ));
        }
        self.save(updated, None, events, &message)
    }

    /// Renames or moves a note's file on disk. Links by title and id keep
    /// working, and its place in the tree doesn't change.
    pub fn rename(&self, query: &str, new_path: &str) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let mut new_path = new_path.trim_start_matches("./").trim_start_matches('/').to_string();
        if !new_path.ends_with(".md") {
            new_path.push_str(".md");
        }
        if new_path.split('/').any(|part| part.is_empty() || part.starts_with('.')) {
            return Err(Error::Invalid(format!(
                "{new_path} isn't a path kb can use. Avoid hidden folders and `..`."
            )));
        }
        if new_path == stored.summary.path {
            return Ok(Change::unchanged(stored));
        }
        if self.root.join(&new_path).exists() {
            return Err(Error::Invalid(format!("{new_path} exists already. Pick another name.")));
        }
        let old = stored.summary.path.clone();
        let moved = summarize(&new_path, stored.note.clone())?;
        self.check_write(&moved)?;
        let event = self.event(
            &moved,
            EventKind::Renamed {
                from: old.clone(),
                to: new_path.clone(),
            },
        );
        self.save(moved, Some(&old), vec![event], &format!("rename: {old} -> {new_path}"))
    }

    /// Deletes a note. Its history stays in git, so it can be restored.
    /// Agents can't delete.
    pub fn delete(&self, query: &str) -> Result<Change, Error> {
        let _lock = self.lock()?;
        if matches!(self.actor, Actor::Agent { .. }) {
            return Err(Error::Refused(
                "agents can't delete notes. Set the status to done instead.".into(),
            ));
        }
        let stored = self.resolve(query)?;
        self.check_write(&stored)?;
        if self.dry_run {
            let diff = unified_diff(&stored.note.to_markdown(), "", &stored.summary.path, "/dev/null");
            return Ok(Change {
                note: stored,
                commit: None,
                diff: Some(diff),
            });
        }
        let full = self.root.join(&stored.summary.path);
        fs::remove_file(&full).map_err(|source| Error::Io { path: full, source })?;
        let event = self.event(
            &stored,
            EventKind::Deleted {
                title: stored.summary.title.clone(),
            },
        );
        let mut paths = self.events.append(&[event])?;
        paths.push(stored.summary.path.clone());
        let commit = self
            .history
            .commit(&paths, &format!("delete: {}", stored.summary.title), &self.actor)?;
        Ok(Change {
            note: stored,
            commit,
            diff: None,
        })
    }

    /// Puts back a note's text from an earlier commit, as a new commit.
    pub fn restore(&self, query: &str, rev: &str) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let full_rev = self.history.resolve(rev)?;
        let text = self
            .history
            .file_at(&full_rev, &stored.summary.path)?
            .ok_or_else(|| Error::Invalid(format!("{} didn't exist at {rev}.", stored.summary.path)))?;
        let note = Note::parse(&text).map_err(|source| Error::Parse {
            path: stored.summary.path.clone(),
            source,
        })?;
        let restored = summarize(&stored.summary.path, note)?;
        // The files it had then come back too, as they were; ones attached
        // since stay.
        let folders = [
            attachments_dir(&stored.summary.id),
            format!("{}/{}", compact::COMPACTED_DIR, stored.summary.id),
        ];
        let mut files = Vec::new();
        let then = folders
            .iter()
            .map(|folder| self.history.files_under(&full_rev, folder))
            .collect::<Result<Vec<_>, _>>()?;
        for (path, bytes) in then.into_iter().flatten() {
            let full = self.root.join(&path);
            if fs::read(&full).ok().as_deref() == Some(bytes.as_slice()) {
                continue;
            }
            if !self.dry_run {
                if let Some(dir) = full.parent() {
                    fs::create_dir_all(dir).map_err(|source| Error::Io {
                        path: dir.to_path_buf(),
                        source,
                    })?;
                }
                write_file(&full, &bytes)?;
            }
            files.push(path);
        }
        let event = self.event(
            &restored,
            EventKind::Restored {
                from_commit: full_rev.clone(),
            },
        );
        let message = format!("restore: {} (from {})", restored.summary.title, &full_rev[..7]);
        self.save_with(restored, None, vec![event], &message, files)
    }

    /// Records a handoff: finds the work note by title, or makes one in
    /// `work/`, appends a dated "Where I left off" entry and leaves it in
    /// the status [`Handoff::status`] says, all in one commit.
    pub fn handoff(&self, handoff: Handoff) -> Result<Change, Error> {
        if handoff.status == Some(Status::Archived) {
            return Err(Error::Invalid(
                "a handoff is for work someone picks up, so it can't archive the note.".into(),
            ));
        }
        let _lock = self.lock()?;
        let notes = self.notes()?;
        let (mut stored, created) = match self.find_in(&notes, &handoff.title) {
            Ok(found) => (found.clone(), false),
            Err(Error::NotFound { .. }) => {
                let title = handoff.title.trim();
                if title.is_empty() {
                    return Err(Error::Invalid("a handoff needs a title.".into()));
                }
                let id = crate::clock::new_id();
                let mut note = Note::new(
                    &id,
                    title,
                    handoff.status.unwrap_or(Status::Todo),
                    &crate::clock::zoned_now().date().to_string(),
                );
                note.set("type", Value::from(handoff.kind.as_deref().unwrap_or("work")));
                let path = self.free_path("work", &slug(title));
                (summarize(&path, note)?, true)
            }
            Err(other) => return Err(other),
        };
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let mut events = Vec::new();
        if created {
            events.push(self.event(
                &stored,
                EventKind::Created {
                    title: stored.summary.title.clone(),
                    path: stored.summary.path.clone(),
                },
            ));
        }
        let from = stored.note.status().ok().flatten();
        let to = handoff.status.unwrap_or(match from {
            None | Some(Status::Active) => Status::Todo,
            Some(other) => other,
        });
        if !created && from != Some(to) {
            stored.note.set_status(to);
            events.push(self.event(&stored, EventKind::StatusChanged { from, to, reason: None }));
        }
        let added = stored.note.add_tags(handoff.tags.iter().map(String::as_str));
        if !added.is_empty() {
            events.push(self.event(&stored, EventKind::Tagged { tags: added }));
        }
        if let Some(parent) = &handoff.parent {
            let parent = self.find_in(&notes, parent)?;
            let graph = Graph::build(&notes);
            if parent.summary.id == stored.summary.id
                || graph.descendants(&stored.summary.id).contains(&parent.summary.id)
            {
                return Err(Error::Invalid(format!(
                    "{} can't be the parent of {}: it would make a loop.",
                    parent.summary.title, stored.summary.title
                )));
            }
            if stored.note.parent().as_deref() != Some(parent.summary.title.as_str()) {
                let old = graph.parents.get(&stored.summary.id).cloned();
                stored.note.set_parent(&parent.summary.title);
                events.push(self.event(
                    &stored,
                    EventKind::ParentChanged {
                        from: old,
                        to: Some(parent.summary.id.clone()),
                    },
                ));
            }
        }
        for link in &handoff.links {
            let target = self.find_in(&notes, link)?;
            if target.summary.id != stored.summary.id && stored.note.add_link(&target.summary.title, None) {
                events.push(self.event(
                    &stored,
                    EventKind::Linked {
                        target: target.summary.id.clone(),
                        label: None,
                    },
                ));
            }
        }
        let mut meta_changed = Vec::new();
        for (key, value) in &handoff.meta {
            if RESERVED_FIELDS.contains(&key.as_str()) {
                return Err(Error::Invalid(format!("`{key}` can't be set as metadata.")));
            }
            if let Some(v) = scalar(value) {
                stored.note.set(key, v);
                meta_changed.push(key.clone());
            }
        }
        if !meta_changed.is_empty() {
            events.push(self.event(&stored, EventKind::MetaChanged { fields: meta_changed }));
        }
        let mut entry = format!(
            "### {} · {}\n\n**Summary:** {}",
            crate::clock::zoned_now().date(),
            self.actor,
            handoff.summary.trim()
        );
        if let Some(next) = &handoff.next {
            entry.push_str(&format!("\n\n**Next:** {}", next.trim()));
        }
        if let Some(body) = handoff.body.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
            entry.push_str("\n\n");
            entry.push_str(&nest_headings(body));
        }
        stored.note.append_to_section(HANDOFF_SECTION, &entry);
        events.push(self.event(
            &stored,
            EventKind::HandedOff {
                summary: handoff.summary.clone(),
                next: handoff.next.clone(),
            },
        ));
        let message = format!("handoff: {}", stored.summary.title);
        let stored = summarize(&stored.summary.path, stored.note)?;
        self.save(stored, None, events, &message)
    }

    /// Everything an agent needs to pick work back up: the note, its newest
    /// handoff, its links both ways, open comments and recent history. Sets
    /// the note to active.
    pub fn resume(&self, query: &str) -> Result<ResumePack, Error> {
        let notes = self.notes()?;
        let mut stored = self.find_in(&notes, query)?.clone();
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let graph = Graph::build(&notes);
        let title_of = |id: &str| notes.iter().find(|n| n.summary.id == id).map(|n| n.summary.clone());
        let links = graph
            .outgoing(&stored.summary.id)
            .filter_map(|e| {
                Some(LinkedNote {
                    note: title_of(&e.to)?,
                    label: e.label.clone(),
                })
            })
            .collect();
        let backlinks = graph
            .backlinks(&stored.summary.id)
            .filter_map(|e| {
                Some(LinkedNote {
                    note: title_of(&e.from)?,
                    label: e.label.clone(),
                })
            })
            .collect();
        let parent = graph.parents.get(&stored.summary.id).and_then(|id| title_of(id));
        let handoff = latest_handoff(stored.note.body());
        let comments = self
            .threads_on(&stored)?
            .into_iter()
            .filter(|t| t.state != ThreadState::Resolved)
            .collect();
        let history = self.log(Some(&stored), 10)?;
        let from = stored.note.status().ok().flatten();
        let mut commit = None;
        if from != Some(Status::Active) {
            stored.note.set_status(Status::Active);
            let events = vec![
                self.event(
                    &stored,
                    EventKind::StatusChanged {
                        from,
                        to: Status::Active,
                        reason: Some("resumed".into()),
                    },
                ),
                self.event(&stored, EventKind::Resumed),
            ];
            let message = format!("resume: {}", stored.summary.title);
            let refreshed = summarize(&stored.summary.path, stored.note)?;
            let change = self.save(refreshed, None, events, &message)?;
            stored = change.note;
            commit = change.commit;
        }
        Ok(ResumePack {
            note: stored.summary.clone(),
            body: stored.note.body().to_string(),
            meta: stored.note.meta(),
            parent,
            handoff,
            links,
            backlinks,
            comments,
            history,
            commit,
        })
    }

    /// Comment threads on a note, oldest first.
    pub fn comments(&self, query: &str) -> Result<Vec<Thread>, Error> {
        let stored = self.resolve(query)?;
        self.threads_on(&stored)
    }

    pub(crate) fn threads_on(&self, stored: &StoredNote) -> Result<Vec<Thread>, Error> {
        let mut threads = Vec::new();
        for id in self.comments.thread_ids(&stored.summary.id)? {
            let events = self.comments.events(&stored.summary.id, &id)?;
            threads.extend(comments::fold(&stored.summary.id, &id, &events, stored.note.body()));
        }
        Ok(threads)
    }

    /// One thread, by id or a unique prefix of it.
    pub fn thread(&self, thread: &str) -> Result<(Thread, Vec<CommentEvent>), Error> {
        let (note_id, id) = self.comments.find(thread)?;
        let events = self.comments.events(&note_id, &id)?;
        let body = self
            .resolve(&note_id)
            .map(|n| n.note.body().to_string())
            .unwrap_or_default();
        let folded = comments::fold(&note_id, &id, &events, &body).ok_or_else(|| Error::NotFound {
            query: thread.to_string(),
        })?;
        Ok((folded, events))
    }

    /// Starts a thread on a passage of a note. The quote must be in the
    /// note's body as written.
    pub fn add_comment(&self, query: &str, quote: &str, body: &str) -> Result<Thread, Error> {
        let _lock = self.lock()?;
        let stored = self.resolve(query)?;
        self.check_open(&stored)?;
        let text = stored.note.body();
        let start = text.find(quote).filter(|_| !quote.trim().is_empty()).ok_or_else(|| {
            Error::Invalid(format!(
                "the quote isn't in {} as written. Copy the exact text from the note.",
                stored.summary.title
            ))
        })?;
        if body.trim().is_empty() {
            return Err(Error::Invalid("a comment needs some text.".into()));
        }
        let (prefix, suffix) = comments::context(text, start, start + quote.len());
        let id = crate::clock::new_id();
        let event = CommentEvent {
            at: crate::clock::now(),
            actor: self.actor.clone(),
            kind: CommentEventKind::Created {
                quote: quote.to_string(),
                prefix,
                suffix,
                comment: crate::clock::new_id(),
                body: body.trim().to_string(),
                code: None,
            },
        };
        let note_event = self.event(&stored, EventKind::CommentAdded { thread: id.clone() });
        self.comment(
            &stored.summary.id,
            &id,
            &[event],
            note_event,
            &format!("comment: {}", stored.summary.title),
        )?;
        Ok(self.thread(&id)?.0)
    }

    /// Replies to a thread, and resolves it with `resolve`.
    pub fn reply(&self, thread: &str, body: &str, resolve: bool) -> Result<Thread, Error> {
        let _lock = self.lock()?;
        if body.trim().is_empty() {
            return Err(Error::Invalid("a reply needs some text.".into()));
        }
        let (note_id, id) = self.comments.find(thread)?;
        self.check_open(&self.resolve(&note_id)?)?;
        let now = crate::clock::now();
        let mut events = vec![CommentEvent {
            at: now,
            actor: self.actor.clone(),
            kind: CommentEventKind::Replied {
                comment: crate::clock::new_id(),
                body: body.trim().to_string(),
            },
        }];
        if resolve {
            events.push(CommentEvent {
                at: now,
                actor: self.actor.clone(),
                kind: CommentEventKind::Resolved { note: None },
            });
        }
        let kind = if resolve {
            EventKind::CommentResolved { thread: id.clone() }
        } else {
            EventKind::CommentReplied { thread: id.clone() }
        };
        let note_event = Event {
            at: now,
            actor: self.actor.clone(),
            note: note_id.clone(),
            kind,
        };
        self.comment(&note_id, &id, &events, note_event, &format!("comment: reply on {id}"))?;
        Ok(self.thread(&id)?.0)
    }

    /// Resolves a thread, with an optional closing note, or reopens it.
    pub fn resolve_thread(&self, thread: &str, resolved: bool, note: Option<&str>) -> Result<Thread, Error> {
        let _lock = self.lock()?;
        let (note_id, id) = self.comments.find(thread)?;
        self.check_open(&self.resolve(&note_id)?)?;
        let now = crate::clock::now();
        let (kind, note_kind) = if resolved {
            (
                CommentEventKind::Resolved {
                    note: note.map(str::to_string),
                },
                EventKind::CommentResolved { thread: id.clone() },
            )
        } else {
            (
                CommentEventKind::Reopened,
                EventKind::CommentReopened { thread: id.clone() },
            )
        };
        let event = CommentEvent {
            at: now,
            actor: self.actor.clone(),
            kind,
        };
        let note_event = Event {
            at: now,
            actor: self.actor.clone(),
            note: note_id.clone(),
            kind: note_kind,
        };
        let verb = if resolved { "resolve" } else { "reopen" };
        self.comment(&note_id, &id, &[event], note_event, &format!("comment: {verb} {id}"))?;
        Ok(self.thread(&id)?.0)
    }

    /// The files attached to a note, by name.
    pub fn attachments(&self, query: &str) -> Result<Vec<Attachment>, Error> {
        let stored = self.resolve(query)?;
        self.attachments_of(&stored)
    }

    pub fn attachments_of(&self, stored: &StoredNote) -> Result<Vec<Attachment>, Error> {
        let folder = attachments_dir(&stored.summary.id);
        let dir = self.root.join(&folder);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => return Err(Error::Io { path: dir, source }),
        };
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            if !meta.is_file() || name.starts_with('.') {
                continue;
            }
            let size = meta.len();
            let kind = attachments::Kind::of(&name);
            let read = match kind {
                attachments::Kind::Image => size <= attachments::MAX_SIZE,
                attachments::Kind::Diff | attachments::Kind::Text => size <= attachments::PREVIEW_LIMIT,
                attachments::Kind::Link => size <= 16 * 1024,
                attachments::Kind::File => false,
            };
            let bytes = if read { fs::read(entry.path()).ok() } else { None };
            files.push(attachments::describe(
                &name,
                format!("{folder}/{name}"),
                size,
                bytes.as_deref(),
                stored.note.body(),
            ));
        }
        // In the order the body mentions them, then by name.
        let body = stored.note.body();
        files.sort_by_key(|a| {
            (
                attachments::first_mention(body, &a.name).unwrap_or(usize::MAX),
                a.name.clone(),
            )
        });
        Ok(files)
    }

    /// The bytes of a file attached to a note.
    pub fn read_attachment(&self, query: &str, name: &str) -> Result<Vec<u8>, Error> {
        let stored = self.resolve(query)?;
        let name = attachments::check_name(name).map_err(Error::Invalid)?;
        let path = self.root.join(attachments_dir(&stored.summary.id)).join(name);
        fs::read(&path).map_err(|source| match source.kind() {
            std::io::ErrorKind::NotFound => Error::NotFound {
                query: format!("{name} on {}", stored.summary.title),
            },
            _ => Error::Io { path, source },
        })
    }

    /// Attaches a file to a note, replacing one with the same name, and
    /// mentions it in the body as `place` says.
    pub fn attach(&self, query: &str, name: &str, bytes: &[u8], place: Place) -> Result<Change, Error> {
        let _lock = self.lock()?;
        self.attach_as(query, name, bytes, place, None)
    }

    /// [`Vault::attach`], with what the commit calls the file, if not its
    /// name: a link goes by what it points at.
    fn attach_as(
        &self,
        query: &str,
        name: &str,
        bytes: &[u8],
        place: Place,
        shown: Option<&str>,
    ) -> Result<Change, Error> {
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        let name = attachments::check_name(name).map_err(Error::Invalid)?.to_string();
        let size = bytes.len() as u64;
        if size > attachments::MAX_SIZE {
            return Err(Error::Invalid(format!(
                "{name} is {}, and a note takes files up to {}.",
                attachments::human_size(size),
                attachments::human_size(attachments::MAX_SIZE)
            )));
        }
        let body = attachments::with_reference(stored.note.body(), &name, place);
        stored.note.set_body(body);
        let relative = format!("{}/{name}", attachments_dir(&stored.summary.id));
        if !self.dry_run {
            let full = self.root.join(&relative);
            if let Some(dir) = full.parent() {
                fs::create_dir_all(dir).map_err(|source| Error::Io {
                    path: dir.to_path_buf(),
                    source,
                })?;
            }
            write_file(&full, bytes)?;
        }
        let event = self.event(
            &stored,
            EventKind::Attached {
                name: name.clone(),
                size,
            },
        );
        let message = format!("attach: {} {}", stored.summary.title, shown.unwrap_or(&name));
        self.save_with(stored, None, vec![event], &message, vec![relative])
    }

    /// Attaches a web link, such as a pull request, as a `.url` file named
    /// for what it points at (or `name`), and mentions it as `place` says.
    /// Attaching the same address again changes nothing. Returns the
    /// change and the name it's under.
    pub fn attach_link(
        &self,
        query: &str,
        url: &str,
        name: Option<&str>,
        place: Place,
    ) -> Result<(Change, String), Error> {
        let _lock = self.lock()?;
        let stored = self.resolve(query)?;
        let url = attachments::check_url(url).map_err(Error::Invalid)?.to_string();
        let existing = self.attachments_of(&stored)?;
        let name = match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(name) if name.to_ascii_lowercase().ends_with(".url") => name.to_string(),
            Some(name) => format!("{name}.url"),
            None => {
                if let Some(same) = existing.iter().find(|f| f.url.as_deref() == Some(url.as_str())) {
                    let name = same.name.clone();
                    let body = stored.note.body();
                    if attachments::with_reference(body, &name, place) == body {
                        let change = Change {
                            note: stored,
                            commit: None,
                            diff: None,
                        };
                        return Ok((change, name));
                    }
                    let label = attachments::LinkInfo::of(&url).label;
                    let change = self.attach_as(query, &name, &attachments::link_file(&url), place, Some(&label))?;
                    return Ok((change, name));
                }
                let base = attachments::LinkInfo::of(&url).name;
                let stem = base.trim_end_matches(".url").to_string();
                let mut name = base;
                let mut n = 2;
                while existing.iter().any(|f| f.name == name) {
                    name = format!("{stem}-{n}.url");
                    n += 1;
                }
                name
            }
        };
        let label = attachments::LinkInfo::of(&url).label;
        let change = self.attach_as(query, &name, &attachments::link_file(&url), place, Some(&label))?;
        Ok((change, name))
    }

    /// Removes an attached file, and the body's mentions of it.
    pub fn detach(&self, query: &str, name: &str) -> Result<Change, Error> {
        let _lock = self.lock()?;
        Ok(self.detach_all(query, &[name.to_string()])?.0)
    }

    /// Removes attached files, and the body's mentions of them, in one
    /// change. A link can go by its address as well as its name. History
    /// keeps every file, so undoing the change, or restoring the note to an
    /// earlier version, brings them back. Returns the change and the names
    /// it removed.
    pub fn detach_all(&self, query: &str, names: &[String]) -> Result<(Change, Vec<String>), Error> {
        let _lock = self.lock()?;
        let mut stored = self.resolve(query)?;
        self.check_write(&stored)?;
        self.check_open(&stored)?;
        if names.is_empty() {
            return Err(Error::Invalid("name the attachments to remove.".into()));
        }
        let files = self.attachments_of(&stored)?;
        let mut picked: Vec<String> = Vec::new();
        let mut shown: Vec<String> = Vec::new();
        for wanted in names {
            let wanted = wanted.trim();
            let found = files
                .iter()
                .find(|f| f.name == wanted)
                .or_else(|| files.iter().find(|f| f.url.as_deref() == Some(wanted)));
            let Some(file) = found else {
                attachments::check_name(wanted).map_err(Error::Invalid)?;
                return Err(Error::NotFound {
                    query: format!("{wanted} on {}", stored.summary.title),
                });
            };
            if !picked.contains(&file.name) {
                picked.push(file.name.clone());
                shown.push(file.label());
            }
        }
        let mut body = stored.note.body().to_string();
        let mut events = Vec::new();
        let mut paths = Vec::new();
        for name in &picked {
            body = attachments::without_reference(&body, name);
            let relative = format!("{}/{name}", attachments_dir(&stored.summary.id));
            if !self.dry_run {
                let full = self.root.join(&relative);
                fs::remove_file(&full).map_err(|source| Error::Io { path: full, source })?;
            }
            events.push(self.event(&stored, EventKind::Detached { name: name.clone() }));
            paths.push(relative);
        }
        stored.note.set_body(body);
        let message = format!("detach: {} {}", stored.summary.title, shown.join(", "));
        Ok((self.save_with(stored, None, events, &message, paths)?, picked))
    }

    fn comment(
        &self,
        note: &str,
        thread: &str,
        events: &[CommentEvent],
        note_event: Event,
        message: &str,
    ) -> Result<(), Error> {
        if self.dry_run {
            return Ok(());
        }
        let mut paths = Vec::new();
        for event in events {
            paths.push(self.comments.append(note, thread, event)?);
        }
        paths.dedup();
        paths.extend(self.events.append(&[note_event])?);
        self.history.commit(&paths, message, &self.actor)?;
        Ok(())
    }

    /// Reverts this actor's most recent change that isn't undone yet, as a
    /// new commit. Undo commits are never undone this way: undoing twice
    /// undoes the two changes before, and [`Vault::redo`] puts one back.
    pub fn undo(&self) -> Result<Commit, Error> {
        let _lock = self.lock()?;
        let mine = self.actor.to_string();
        let log = self.history.log(None, 200)?;
        let undone = self.history.reverted(200)?;
        let last = log
            .into_iter()
            .find(|c| {
                c.actor.as_deref() == Some(mine.as_str()) && !c.summary.starts_with("undo:") && !undone.contains(&c.id)
            })
            .ok_or_else(|| Error::Invalid(format!("there's no change made as {mine} left to undo.")))?;
        if self.dry_run {
            return Ok(last);
        }
        self.revert_commit(&last)
    }

    /// Puts back a change that an undo took out, by reverting that undo
    /// commit as a new commit.
    pub fn redo(&self, undo: &str) -> Result<Commit, Error> {
        let _lock = self.lock()?;
        let commit = self.find_commit(undo)?;
        if !commit.summary.starts_with("undo:") {
            return Err(Error::Invalid(format!(
                "{} isn't an undo, so there's nothing to redo.",
                commit.short_id
            )));
        }
        if self.history.reverted(200)?.contains(&commit.id) {
            return Err(Error::Invalid("that change is already redone.".into()));
        }
        if self.dry_run {
            return Ok(commit);
        }
        self.revert_commit(&commit)
    }

    /// Reverts one commit, whoever made it, as a new commit. Fails if
    /// later changes touch the same lines.
    pub fn revert(&self, rev: &str) -> Result<Commit, Error> {
        let _lock = self.lock()?;
        let commit = self.find_commit(rev)?;
        if self.dry_run {
            return Ok(commit);
        }
        self.revert_commit(&commit)
    }

    fn find_commit(&self, rev: &str) -> Result<Commit, Error> {
        let full = self.history.resolve(rev)?;
        self.history
            .log(None, usize::MAX)?
            .into_iter()
            .find(|c| c.id == full)
            .ok_or_else(|| Error::NotFound { query: rev.to_string() })
    }

    /// Reverts `commit` as a new commit headed `undo: ` and what the
    /// change was, with the line that names the commit it reverts.
    /// Reverting an undo reads as `redo: ` the change, and undoing a redo as
    /// undoing the change again.
    fn revert_commit(&self, commit: &Commit) -> Result<Commit, Error> {
        let (verb, what) = match commit.summary.strip_prefix("undo: ") {
            Some(what) => ("redo", what),
            None => ("undo", commit.summary.strip_prefix("redo: ").unwrap_or(&commit.summary)),
        };
        let message = format!("{verb}: {what}\n\n{}", crate::history::reverts_line(&commit.id));
        self.history.revert(&commit.id, &message, &self.actor)?;
        Ok(self.history.log(None, 1)?.remove(0))
    }

    /// Commits whatever changed in the folder outside kb, such as edits made
    /// in another editor.
    pub fn commit_outside_changes(&self, message: &str) -> Result<Option<String>, Error> {
        let _lock = self.lock()?;
        self.history.commit_all(message, &self.actor)
    }

    fn event(&self, stored: &StoredNote, kind: EventKind) -> Event {
        Event {
            at: crate::clock::now(),
            actor: self.actor.clone(),
            note: stored.summary.id.clone(),
            kind,
        }
    }

    fn save(
        &self,
        stored: StoredNote,
        old_path: Option<&str>,
        events: Vec<Event>,
        message: &str,
    ) -> Result<Change, Error> {
        self.save_with(stored, old_path, events, message, Vec::new())
    }

    /// Saves a note, and commits `extra` files with it.
    fn save_with(
        &self,
        stored: StoredNote,
        old_path: Option<&str>,
        events: Vec<Event>,
        message: &str,
        extra: Vec<String>,
    ) -> Result<Change, Error> {
        let text = stored.note.to_markdown();
        if self.dry_run {
            let before =
                fs::read_to_string(self.root.join(old_path.unwrap_or(&stored.summary.path))).unwrap_or_default();
            let old_name = old_path.unwrap_or(&stored.summary.path);
            let diff = unified_diff(
                &before,
                &text,
                &format!("a/{old_name}"),
                &format!("b/{}", stored.summary.path),
            );
            return Ok(Change {
                note: stored,
                commit: None,
                diff: Some(diff),
            });
        }
        let full = self.root.join(&stored.summary.path);
        if let Some(dir) = full.parent() {
            fs::create_dir_all(dir).map_err(|source| Error::Io {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        write(&full, &text)?;
        let mut paths = vec![stored.summary.path.clone()];
        if let Some(old) = old_path {
            let old_full = self.root.join(old);
            fs::remove_file(&old_full).map_err(|source| Error::Io { path: old_full, source })?;
            paths.push(old.to_string());
        }
        paths.extend(extra);
        paths.extend(self.events.append(&events)?);
        let commit = self.history.commit(&paths, message, &self.actor)?;
        Ok(Change {
            note: stored,
            commit,
            diff: None,
        })
    }
}

/// The folder of a note's attachments, relative to the vault root.
fn attachments_dir(id: &str) -> String {
    format!("{}/{id}", attachments::ATTACHMENTS_DIR)
}

/// A frontmatter value from `key=value` text: numbers and true/false keep
/// their type, anything else is text. Empty means remove.
fn scalar(text: &str) -> Option<Value> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    match serde_yaml_ng::from_str::<Value>(text) {
        Ok(v @ (Value::Number(_) | Value::Bool(_))) => Some(v),
        _ => Some(Value::from(text)),
    }
}

/// `edit: Title (Section)` when the change is under one heading,
/// otherwise `edit: Title`.
fn edit_message(title: &str, old: &str, new: &str) -> String {
    match changed_section(old, new) {
        Some(section) => format!("edit: {title} ({section})"),
        None => format!("edit: {title}"),
    }
}

/// The `##` (or deeper) heading the changed lines sit under, if they all sit
/// under the same one.
fn changed_section(old: &str, new: &str) -> Option<String> {
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let room = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    let heading = |line: &&str| {
        let text = line.trim_start();
        let hashes = text.chars().take_while(|c| *c == '#').count();
        (hashes >= 2 && text[hashes..].starts_with(' ')).then(|| text[hashes..].trim().to_string())
    };
    // A heading among the changed lines means more than one section changed.
    let changed = |lines: &[&str]| lines[prefix..lines.len() - suffix].iter().any(|l| heading(l).is_some());
    if changed(&old) || changed(&new) {
        return None;
    }
    new[..prefix].iter().rev().find_map(heading)
}

/// The newest entry in the "Where I left off" section of a note's body.
pub fn latest_handoff(body: &str) -> Option<String> {
    let marker = format!("## {HANDOFF_SECTION}");
    let start = body.lines().position(|l| l.trim() == marker)?;
    let lines: Vec<&str> = body
        .lines()
        .skip(start + 1)
        .take_while(|l| !l.starts_with("## ") && !l.starts_with("# "))
        .collect();
    let entry_start = lines.iter().rposition(|l| is_handoff_heading(l))?;
    Some(lines[entry_start..].join("\n").trim().to_string())
}

/// A handoff entry's heading: `### <date> · <actor>`.
fn is_handoff_heading(line: &str) -> bool {
    line.strip_prefix("### ")
        .and_then(|rest| rest.split_once(" · "))
        .is_some_and(|(date, _)| date.parse::<jiff::civil::Date>().is_ok())
}

/// Moves headings in a handoff's body below the entry's own `###` heading,
/// so they stay inside the entry and the "Where I left off" section.
fn nest_headings(body: &str) -> String {
    let mut in_fence = false;
    body.lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                in_fence = !in_fence;
            }
            let level = line.chars().take_while(|&c| c == '#').count();
            if !in_fence && (1..4).contains(&level) && line[level..].starts_with(' ') {
                format!("####{}", &line[level..])
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn resolve_in<'a>(notes: &'a [StoredNote], query: &str) -> Result<&'a StoredNote, Error> {
    let q = crate::share::link_id(query).unwrap_or(query).trim();
    let lookup = Lookup::new(notes);
    let exact = lookup.find(q);
    match exact.len() {
        1 => return Ok(&notes[exact[0]]),
        n if n > 1 => {
            // An id or path match beats a shared title.
            if let Some(&i) = exact.iter().find(|&&i| {
                notes[i].summary.id.eq_ignore_ascii_case(q) || notes[i].summary.path.eq_ignore_ascii_case(q)
            }) {
                return Ok(&notes[i]);
            }
            return Err(Error::Ambiguous {
                query: q.to_string(),
                candidates: exact.iter().map(|&i| candidate(&notes[i])).collect(),
            });
        }
        _ => {}
    }
    let lower = q.to_lowercase();
    let partial: Vec<&StoredNote> = notes
        .iter()
        .filter(|n| !lower.is_empty() && n.summary.title.to_lowercase().contains(&lower))
        .collect();
    match partial.as_slice() {
        [one] => Ok(one),
        [] => Err(Error::NotFound { query: q.to_string() }),
        many => Err(Error::Ambiguous {
            query: q.to_string(),
            candidates: many.iter().map(|n| candidate(n)).collect(),
        }),
    }
}

fn candidate(note: &StoredNote) -> String {
    format!("{} ({})", note.summary.title, note.summary.path)
}

fn summarize(path: &str, note: Note) -> Result<StoredNote, Error> {
    let stem = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".md");
    let status = note
        .status()
        .map_err(|source| Error::BadStatus {
            path: path.to_string(),
            source,
        })?
        .unwrap_or_default();
    Ok(StoredNote {
        summary: NoteSummary {
            id: note.id().map(str::to_string).unwrap_or_else(|| path.to_string()),
            title: note.title_or(stem),
            path: path.to_string(),
            kind: note.kind().map(str::to_string),
            status,
            tags: note.tags(),
            created: note.created(),
            due: note.due(),
        },
        note,
    })
}

fn collect_markdown(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), Error> {
    let entries = fs::read_dir(dir).map_err(|source| Error::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    for entry in entries {
        let entry = entry.map_err(|source| Error::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let kind = entry.file_type().map_err(|source| Error::Io {
            path: path.clone(),
            source,
        })?;
        if kind.is_dir() {
            collect_markdown(root, &path, out)?;
        } else if kind.is_file() && name.ends_with(".md") {
            let relative = path.strip_prefix(root).unwrap_or(&path);
            let parts: Vec<String> = relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            out.push(parts.join("/"));
        }
    }
    Ok(())
}

fn write(path: &Path, text: &str) -> Result<(), Error> {
    write_file(path, text.as_bytes())
}

/// Writes a file whole or not at all: the bytes go to a hidden file beside
/// it, which then takes its place. The app, the CLI and the server read
/// the same folder, and none of them should see half a note.
pub(crate) fn write_file(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let io = |source| Error::Io {
        path: path.to_path_buf(),
        source,
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporary = path.with_file_name(format!(".{name}.kb-writing"));
    fs::write(&temporary, bytes).map_err(io)?;
    fs::rename(&temporary, path).map_err(|source| {
        let _ = fs::remove_file(&temporary);
        io(source)
    })
}

/// A file name from a title: lower case, with dashes between words.
pub fn slug(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_alphanumeric() {
            slug.extend(c.to_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-').to_string();
    if slug.is_empty() { "note".to_string() } else { slug }
}

/// The root of the vault that `start` is in: `start` or the first folder
/// above it that has a `.kb` folder.
pub fn find_root(start: &Path) -> Option<std::path::PathBuf> {
    let start = start.canonicalize().unwrap_or_else(|_| start.to_path_buf());
    start
        .ancestors()
        .find(|dir| dir.join(KB_DIR).is_dir())
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_titles_for_file_names() {
        assert_eq!(slug("Sync engine: design (v2)"), "sync-engine-design-v2");
        assert_eq!(slug("!!!"), "note");
        assert_eq!(slug("Café notes"), "café-notes");
    }
}
