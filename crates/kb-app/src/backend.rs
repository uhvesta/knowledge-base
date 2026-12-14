//! Where the app reads and writes a vault. The desktop app reads the files
//! directly; the web app goes through `kb serve`.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

use jiff::Timestamp;
use kb_core::ops::Op;
use kb_core::{Commit, Edge, NoteSummary, NoteView, SearchHit, Thread, TreeNode};

/// A reply from the backend. Errors are messages for the person, written
/// to say what failed and what to do.
pub type Reply<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// A note as the sidebar, lists and board show it.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteRow {
    pub summary: NoteSummary,
    /// When the file last changed.
    pub updated: Option<Timestamp>,
    pub pinned: bool,
    pub open_comments: usize,
    /// The newest handoff, for a shelved note.
    pub handoff: Option<Handoff>,
}

/// A handoff as a card shows it: who shelved the note, when, and where to
/// pick it up.
#[derive(Debug, Clone, PartialEq, Eq)]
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
#[derive(Debug, Clone, PartialEq, Default)]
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
#[derive(Debug, Clone, PartialEq)]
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
}

/// One commit of a note, with how many of its lines it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub commit: Commit,
    pub added: usize,
    pub removed: usize,
}

/// A note's text at a commit, and at the commit before that one changed
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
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

pub trait Backend: Send + Sync + 'static {
    fn library(&self) -> Reply<Library>;
    fn detail(&self, note: String) -> Reply<Detail>;
    fn search(&self, query: String) -> Reply<Vec<SearchHit>>;
    fn apply(&self, op: Op) -> Reply<()>;
    /// A note's commits, newest first, with what each changed.
    fn revisions(&self, note: String) -> Reply<Vec<Revision>>;
    /// A note at one of its commits, beside the version before it.
    fn version(&self, note: String, commit: String) -> Reply<Version>;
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
