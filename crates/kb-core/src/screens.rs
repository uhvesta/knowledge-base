//! What the app's screens show of a vault: the notes as lists, the board
//! and the graph show them, one note open, and a note's versions. The
//! desktop app reads them from the vault itself; the browser asks `kb
//! serve`, which reads them the same way.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};

use crate::{Commit, Edge, Error, NoteSummary, NoteView, Thread, ThreadState, TreeNode, Vault};

/// How many of a note's commits the inspector lists.
const HISTORY: usize = 200;

/// A note as the sidebar, lists and board show it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteRow {
    pub summary: NoteSummary,
    /// When the file last changed.
    pub updated: Option<Timestamp>,
    pub pinned: bool,
    pub open_comments: usize,
    /// The newest handoff, for a note waiting to be picked up: to do,
    /// shelved or blocked.
    pub handoff: Option<Handoff>,
    /// How far along its to-do list is, if it has one.
    #[serde(default)]
    pub todo: Option<TodoCount>,
    /// Its latest change, when an agent made it in the last
    /// [`AGENT_CHANGE_WINDOW`], with each of the agents' changes since
    /// anyone else last changed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_change: Option<AgentChange>,
}

/// How far back the sidebar counts agents' changes to a note.
pub const AGENT_CHANGE_WINDOW: jiff::SignedDuration = jiff::SignedDuration::from_hours(7 * 24);

/// An agent's change to a note: who and when, and when each change by
/// agents was made since anyone else changed it, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentChange {
    /// The agent, as commits name it: `agent:claude-code`.
    pub by: String,
    pub at: Timestamp,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<Timestamp>,
}

impl AgentChange {
    /// How many of the agents' changes came after `seen`, at least one.
    pub fn since(&self, seen: Option<Timestamp>) -> usize {
        self.edits
            .iter()
            .filter(|at| seen.is_none_or(|seen| **at > seen))
            .count()
            .max(1)
    }
}

/// The notes, by id, whose latest change since `since` an agent made,
/// with every change agents made after anyone else's last one.
/// Comments aren't changes to the note: they don't count.
fn agent_changes(vault: &Vault, since: Timestamp) -> BTreeMap<String, AgentChange> {
    // Without its event log a vault still lists its notes, just unmarked.
    let events = crate::events::EventLog::new(vault.root())
        .since(since)
        .unwrap_or_default();
    let mut runs: BTreeMap<String, Option<AgentChange>> = BTreeMap::new();
    // Oldest first, so the last one wins, even at the same time.
    for event in &events {
        let comment = matches!(
            event.kind,
            crate::EventKind::CommentAdded { .. }
                | crate::EventKind::CommentReplied { .. }
                | crate::EventKind::CommentResolved { .. }
                | crate::EventKind::CommentReopened { .. }
        );
        if comment {
            continue;
        }
        let run = runs.entry(event.note.clone()).or_default();
        if matches!(event.actor, crate::Actor::Agent { .. }) {
            let change = run.get_or_insert_with(|| AgentChange {
                by: String::new(),
                at: event.at,
                edits: Vec::new(),
            });
            change.by = event.actor.author_name();
            change.at = event.at;
            change.edits.push(event.at);
        } else {
            *run = None;
        }
    }
    runs.into_iter()
        .filter_map(|(note, change)| Some((note, change?)))
        .collect()
}

/// How many of a note's to-dos are ticked, of how many.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoCount {
    pub done: usize,
    pub total: usize,
}

impl TodoCount {
    pub fn of(todos: &[crate::Todo]) -> Option<TodoCount> {
        (!todos.is_empty()).then(|| TodoCount {
            done: todos.iter().filter(|t| t.done).count(),
            total: todos.len(),
        })
    }
}

/// A handoff as a card shows it: who handed the note off, when, and where to
/// pick it up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handoff {
    pub by: String,
    pub on: Option<jiff::civil::Date>,
    pub resume: String,
}

impl Handoff {
    /// Reads an entry of the "Where I left off" section: a `### date ·
    /// actor` heading, then `**Summary:**` and maybe `**Next:**`.
    pub fn parse(entry: &str) -> Option<Handoff> {
        let mut lines = entry.lines();
        let (date, actor) = lines.next()?.strip_prefix("### ")?.split_once(" · ")?;
        let field = |name: &str| {
            entry.lines().find_map(|l| {
                l.trim()
                    .strip_prefix(&format!("**{name}:**"))
                    .map(|v| v.trim().to_string())
            })
        };
        let resume = field("Next").or_else(|| field("Summary")).filter(|r| !r.is_empty())?;
        Some(Handoff {
            by: actor_name(actor.trim()),
            on: date.trim().parse().ok(),
            resume,
        })
    }
}

/// An actor as a person reads it: `Claude Code via cli`, `cli on laptop`,
/// `Jeff`.
pub fn actor_name(actor: &str) -> String {
    fn words(name: &str) -> String {
        name.split(['-', '_', ' '])
            .filter(|w| !w.is_empty())
            .map(|w| {
                let mut chars = w.chars();
                chars
                    .next()
                    .map(|c| c.to_uppercase().chain(chars).collect::<String>())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
    if let Some(rest) = actor.strip_prefix("agent:") {
        let name = rest.split(" via ").next().unwrap_or(rest);
        return format!("{} via cli", words(name));
    }
    if let Some(machine) = actor.strip_prefix("cli:") {
        return format!("cli on {machine}");
    }
    words(actor.strip_prefix("human:").unwrap_or(actor))
}

/// Everything the window shows that isn't one note.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Library {
    /// The vault's folder name.
    pub name: String,
    pub notes: Vec<NoteRow>,
    pub tree: Vec<TreeNode>,
    /// The links between notes, as the graph draws them.
    pub links: Vec<Edge>,
    /// Each note's parent, by id.
    pub parents: BTreeMap<String, String>,
    pub branch: Option<String>,
    /// Who the app writes as, as commits record it (`human:jeff`).
    pub actor: String,
    /// Files changed since the last commit.
    pub uncommitted: usize,
    /// The settings in use, from the global store.
    #[serde(default)]
    pub settings: crate::Settings,
}

impl Library {
    pub fn note(&self, id: &str) -> Option<&NoteRow> {
        self.notes.iter().find(|n| n.summary.id == id)
    }

    pub fn by_title(&self, title: &str) -> Option<&NoteRow> {
        self.notes.iter().find(|n| n.summary.title.eq_ignore_ascii_case(title))
    }
}

/// One note, open.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Detail {
    pub view: NoteView,
    /// The note's commits, newest first.
    pub history: Vec<Commit>,
    /// For each backlink, by the linking note's id, the words around the
    /// link.
    pub snippets: BTreeMap<String, String>,
    /// The comment threads on the note, open ones first.
    pub threads: Vec<Thread>,
    /// The note's whole file, frontmatter and all, as the vault writes it.
    pub source: String,
    /// The files attached to the note.
    #[serde(default)]
    pub attachments: Vec<crate::Attachment>,
    /// Its to-do list, in order.
    #[serde(default)]
    pub todos: Vec<crate::Todo>,
    /// The pills in its to-do list, such as its finished items compacted.
    #[serde(default)]
    pub todo_pills: Vec<crate::Pill>,
    /// The text each of its pills points to, by pill id.
    #[serde(default)]
    pub compacted: BTreeMap<String, String>,
}

/// One commit of a note, with how many of its lines it changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    pub commit: Commit,
    pub added: usize,
    pub removed: usize,
}

/// A note's text at a commit, and at the commit before that one changed
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub commit: String,
    /// Empty for the note's first version.
    pub before: String,
    pub after: String,
}

/// The words around the first mention of `title` in `body`, as
/// `…words [[title]] words…` reads without its brackets.
pub fn snippet(body: &str, title: &str) -> Option<String> {
    const AROUND: usize = 40;
    let plain: String = body
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ")
        .replace("[[", "")
        .replace("]]", "");
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let at = plain.to_lowercase().find(&title.to_lowercase())?;
    let mut start = at.saturating_sub(AROUND);
    while !plain.is_char_boundary(start) {
        start -= 1;
    }
    if start > 0 {
        start = plain[start..at].find(' ').map_or(start, |space| start + space + 1);
    }
    let mut end = (at + title.len() + AROUND).min(plain.len());
    while !plain.is_char_boundary(end) {
        end += 1;
    }
    if end < plain.len() {
        end = plain[..end]
            .rfind(' ')
            .filter(|&space| space > at + title.len())
            .unwrap_or(end);
    }
    let text = plain[start..end].trim().trim_end_matches(['.', ',', ';', ':']);
    let lead = if start > 0 { "…" } else { "" };
    let tail = if end < plain.len() { "…" } else { "" };
    Some(format!("{lead}{text}{tail}"))
}

/// The notes, tree, links and state of `vault`.
pub fn library(vault: &Vault) -> Result<Library, Error> {
    // Every note is read once: the graph, the rows and their comments all
    // come from this one read.
    let stored_notes = vault.notes()?;
    let graph = crate::Graph::build(&stored_notes);
    let mut agent_changes = agent_changes(vault, crate::clock::now() - AGENT_CHANGE_WINDOW);
    let todos = vault.settings().todos;
    let notes = stored_notes
        .into_iter()
        .map(|stored| {
            let updated = std::fs::metadata(vault.root().join(&stored.summary.path))
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| jiff::Timestamp::try_from(t).ok())
                // With the clock frozen for screenshots, a note edited while
                // they're taken reads as edited at that frozen time, not on
                // whatever day the screenshots happen to run.
                .map(|t| {
                    if crate::clock::is_frozen() {
                        t.min(crate::clock::now())
                    } else {
                        t
                    }
                });
            let pinned = stored.note.get_str("pinned").is_some_and(|v| v == "true")
                || stored
                    .note
                    .frontmatter()
                    .get("pinned")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
            let open_comments = vault
                .threads_on(&stored)
                .map(|threads| threads.iter().filter(|t| t.state == crate::ThreadState::Open).count())
                .unwrap_or(0);
            let handoff = matches!(
                stored.summary.status,
                crate::Status::Todo | crate::Status::Shelved | crate::Status::Blocked
            )
            .then(|| crate::latest_handoff(stored.note.body()))
            .flatten()
            .and_then(|entry| Handoff::parse(&entry));
            let todo = todos.then(|| TodoCount::of(&stored.note.todos())).flatten();
            let agent_change = agent_changes.remove(&stored.summary.id);
            NoteRow {
                todo,
                summary: stored.summary,
                updated,
                pinned,
                open_comments,
                handoff,
                agent_change,
            }
        })
        .collect();
    Ok(Library {
        name: vault
            .root()
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        notes,
        tree: graph.tree(),
        links: graph.edges,
        parents: graph.parents,
        branch: vault.branch(),
        actor: vault.actor().to_string(),
        uncommitted: vault.uncommitted()?,
        settings: vault.settings(),
    })
}

/// One note, open: `note` is its id, path or title.
pub fn detail(vault: &Vault, note: &str) -> Result<Detail, Error> {
    // The vault's notes are read once, and everything below is found in
    // that one read.
    let notes = vault.notes()?;
    let stored = crate::vault::resolve_in(&notes, note)?;
    let history = vault.log(Some(stored), HISTORY)?;
    let view = crate::NoteView::build(stored, &crate::Graph::build(&notes));
    let snippets = view
        .backlinks
        .iter()
        .filter_map(|link| {
            let other = notes.iter().find(|n| n.summary.id == link.note.id)?;
            let text = snippet(other.note.body(), &view.note.title)?;
            Some((link.note.id.clone(), text))
        })
        .collect();
    let mut threads = vault.threads_on(stored)?;
    threads.sort_by_key(|t| (t.state == ThreadState::Resolved, t.position.unwrap_or(usize::MAX)));
    Ok(Detail {
        view,
        history,
        snippets,
        threads,
        source: stored.note.to_markdown(),
        attachments: vault.attachments_of(stored)?,
        compacted: vault.compacted_of(stored)?,
        todos: if vault.settings().todos {
            stored.note.todos()
        } else {
            Vec::new()
        },
        todo_pills: if vault.settings().todos {
            stored.note.todo_pills()
        } else {
            Vec::new()
        },
    })
}

/// A note's commits, newest first, with what each changed.
pub fn revisions(vault: &Vault, note: &str) -> Result<Vec<Revision>, Error> {
    let stored = vault.resolve(note)?;
    let commits = vault.log(Some(&stored), HISTORY)?;
    let texts = commits
        .iter()
        .map(|c| Ok(vault.note_at(&stored, &c.id)?.unwrap_or_default()))
        .collect::<Result<Vec<String>, crate::Error>>()?;
    Ok(commits
        .into_iter()
        .enumerate()
        .map(|(i, commit)| {
            let before = texts.get(i + 1).map_or("", String::as_str);
            let (added, removed) = line_stat(before, &texts[i]);
            Revision { commit, added, removed }
        })
        .collect())
}

/// A note at one of its commits, beside the version before it.
pub fn version(vault: &Vault, note: &str, commit: &str) -> Result<Version, Error> {
    let stored = vault.resolve(note)?;
    let commits = vault.log(Some(&stored), HISTORY)?;
    let at = commits
        .iter()
        .position(|c| c.id == commit || c.short_id == commit)
        .ok_or_else(|| crate::Error::NotFound {
            query: format!("version {commit} of {}", stored.summary.title),
        })?;
    let after = vault.note_at(&stored, &commits[at].id)?.unwrap_or_default();
    let before = match commits.get(at + 1) {
        Some(older) => vault.note_at(&stored, &older.id)?.unwrap_or_default(),
        None => String::new(),
    };
    Ok(Version {
        commit: commits[at].id.clone(),
        before,
        after,
    })
}

/// How many lines `new` adds to `old`, and how many it takes out.
pub fn line_stat(old: &str, new: &str) -> (usize, usize) {
    TextDiff::from_lines(old, new)
        .iter_all_changes()
        .fold((0, 0), |(added, removed), change| match change.tag() {
            ChangeTag::Insert => (added + 1, removed),
            ChangeTag::Delete => (added, removed + 1),
            ChangeTag::Equal => (added, removed),
        })
}

#[cfg(test)]
mod tests {
    use super::snippet;

    #[test]
    fn handoffs_read_their_heading_and_next_step() {
        let entry = "### 2026-12-14 · agent:claude-code via cli:laptop\n\n**Summary:** Wired the resolver.\n\n**Next:** wire the merge driver into the commit loop.";
        let handoff = super::Handoff::parse(entry).unwrap();
        assert_eq!(handoff.by, "Claude Code via cli");
        assert_eq!(handoff.on, Some(jiff::civil::date(2026, 12, 14)));
        assert_eq!(handoff.resume, "wire the merge driver into the commit loop.");
        assert_eq!(super::actor_name("human:jeff"), "Jeff");
        assert_eq!(super::actor_name("cli:laptop"), "cli on laptop");
        assert!(super::Handoff::parse("no heading").is_none());
    }

    #[test]
    fn snippets_show_the_words_around_a_link() {
        let body = "# Weekly review\n\nA long and busy week with plenty going on. In the end I moved the [[Sync engine design]] to active after the spike landed and the plan was clear.";
        let got = snippet(body, "sync engine design").unwrap();
        assert!(got.starts_with('…') && got.ends_with('…'), "{got}");
        assert!(got.contains("moved the Sync engine design to active"), "{got}");
        assert_eq!(
            snippet("See [[Git primer]].", "Git primer").as_deref(),
            Some("See Git primer")
        );
        assert_eq!(snippet("nothing here", "Git primer"), None);
    }
}
