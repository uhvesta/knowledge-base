//! Where rb keeps things: one partial clone per repository, a git worktree
//! per pull request on it, and `state.json`, the list of reviews with the
//! files marked as seen in each.
//!
//! ```text
//! ~/.rb/
//!   repos/<owner>/<repo>.git        one blobless clone per repository
//!   checkouts/<owner>-<repo>/pr-12  a worktree per pull request
//!   state.json
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Error;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub reviews: Vec<Review>,
    /// The last number given to a review. Numbers aren't given twice, so a
    /// link to `/pull/7` never opens some other review later.
    #[serde(default)]
    pub last_number: u64,
}

/// One checkout under review: a pull request's worktree, or a repository
/// of the person's own reviewed against a branch with `rb local`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Review {
    /// `owner/repo#12`, or the folder's name for a local review.
    pub name: String,
    /// rb's own number for the review, from 1, like a pull request's: what
    /// `rb link 7` and `localhost:7420/pull/7` name. It stays until the
    /// review is removed.
    #[serde(default)]
    pub number: u64,
    /// Who opened it: the agent or person who ran `rb submit`, or git's
    /// user.name for a pull request checked out or a repository reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_by: Option<String>,
    /// When it was opened, in seconds since 1970.
    #[serde(default)]
    pub opened_at: u64,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// What the changes are measured against: a ref in the checkout, such
    /// as `refs/rb/base/main` or `origin/main`. The review shows what
    /// changed since this and HEAD's merge base.
    pub base: String,
    /// The pull request's branch, for showing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The Knowledge Base note this review belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kb: Option<String>,
    /// Files marked as seen, with what they held then: a blob id, or
    /// `deleted`. A file that changes again is marked again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub seen: BTreeMap<String, String>,
    /// Deleted files rb wrote back, read-only, so the editor's tree shows
    /// them. git ignores them through info/exclude.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ghosts: Vec<String>,
    /// Whether to write deleted files back at all.
    #[serde(default)]
    pub show_deleted: bool,
    #[serde(default)]
    pub local: bool,
    /// Comments on lines of the review's files, from people and agents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<Comment>,
    /// What the review is about: the pull request's description, and
    /// notes, links and files people or agents attached.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<Context>,
    /// The agent session that opened it with `rb submit`, when it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_meta: Option<Meta>,
    /// Each later `rb submit` from a tagged agent session: which commits it
    /// brought, so the page can say which session made each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pushes: Vec<Push>,
    /// Which list it's in. Unset, a pull request checked out with `rb pr`
    /// is external and anything else is a self review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ReviewKind>,
    /// key:value tags, such as jira:SYNC-412, from people and agents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Tag>,
    /// Put away in rb, when, in seconds since 1970. Nothing on GitHub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<u64>,
    /// Closed, in rb or on GitHub, or merged on GitHub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<Closed>,
    /// The pull requests it's stacked with on GitHub, bottom first, as
    /// GitHub last said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<Stack>,
    /// Pull requests in other repositories this one waits on, as
    /// `owner/repo#12`, linked with `rb stack link`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    /// Hunk notes as 0.3.42 kept them, apart from the comments. They're
    /// read once and become comments marked as notes.
    #[serde(default, skip_serializing)]
    pub annotations: Vec<Annotation>,
}

/// A hunk note as 0.3.42 kept it: what is true once the lines are in, and
/// why. Read only to make it a comment.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Annotation {
    pub id: u64,
    /// The file, relative to the checkout.
    pub path: String,
    /// The removed lines are on the base, the added lines on the head.
    #[serde(default, skip_serializing_if = "Side::is_head")]
    pub side: Side,
    /// The lines it's on, counted from 1, first to last.
    pub from: u32,
    pub line: u32,
    /// What it does: the outcome, in a sentence or two.
    pub what: String,
    /// Why, from what the change records. Empty when nothing records it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// Where the why comes from: the description, a commit, a note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub author: String,
    /// Seconds since 1970.
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Meta>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReviewKind {
    #[serde(rename = "self")]
    Own,
    External,
}

impl Review {
    /// Which list it's in: as set, or by how it came.
    pub fn kind(&self) -> ReviewKind {
        self.kind.unwrap_or(if self.pr.is_some() && !self.local {
            ReviewKind::External
        } else {
            ReviewKind::Own
        })
    }

    /// `owner/name`, or `local/folder` with no GitHub remote: what its
    /// addresses name.
    pub fn slug(&self) -> String {
        rb_query::slug(self.repo.as_deref(), &self.path.to_string_lossy())
    }

    pub fn status(&self) -> rb_query::Status {
        if self.archived.is_some() {
            rb_query::Status::Archived
        } else if self.closed.is_some() {
            rb_query::Status::Closed
        } else {
            rb_query::Status::Open
        }
    }

    /// Comments of an external review that haven't gone to GitHub yet.
    pub fn pending(&self) -> usize {
        if self.kind() != ReviewKind::External || self.pr.is_none() {
            return 0;
        }
        self.comments
            .iter()
            .filter(|c| c.posted.is_none() && !c.resolved && !c.note)
            .count()
    }
}

/// A tag on a review.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Tag {
    /// In lower case, such as `jira`.
    pub key: String,
    /// As first written, such as `SYNC-412`.
    pub value: String,
    pub by: String,
    /// Seconds since 1970.
    pub at: u64,
    /// The agent session that added it, when it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Meta>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Closed {
    pub at: u64,
    pub by: String,
    /// Closed on GitHub too, not only in rb.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub github: bool,
    /// Merged on GitHub.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub merged: bool,
}

/// Pull requests on GitHub that each merge into the one below, bottom
/// first, down to the trunk.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Stack {
    /// The branch the bottom one merges into, such as `main`.
    pub trunk: String,
    pub layers: Vec<Layer>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Layer {
    /// Its number on GitHub, or 0 for a branch with none.
    #[serde(default)]
    pub pr: u64,
    #[serde(default)]
    pub title: String,
    pub branch: String,
    /// open, closed or merged.
    #[serde(default)]
    pub state: String,
    /// GitHub's review decision: APPROVED, CHANGES_REQUESTED, REVIEW_REQUIRED.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
}

/// What an agent says about the session it works in, so the person can
/// trace a comment, commit or review back to it and resume that session.
/// All of it optional; rb stores only what it's given.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Meta {
    /// The agent's session id: what groups its work and what the person
    /// copies to resume it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The agent's program, such as Claude Code 2.3.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The folder the agent works in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// A link that opens the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// The command that resumes the session, such as `claude --resume ID`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    /// Any other key=value the agent gave, shown as it is.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, String>,
}

/// A later `rb submit` by a tagged agent session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Push {
    pub author: String,
    /// Seconds since 1970.
    pub at: u64,
    /// The commits it brought that no earlier submit had, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commits: Vec<String>,
    pub meta: Meta,
}

/// One thing attached to a review.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Context {
    pub id: u64,
    pub kind: ContextKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The note's name, the URL or the file, relative to the checkout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Markdown: a note's text, or a few words about a link or file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    pub author: String,
    /// Seconds since 1970.
    pub at: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ContextKind {
    /// The pull request's own description, kept in step with GitHub.
    Description,
    /// A Knowledge Base note, with a copy of its text.
    Kb,
    Url,
    File,
    /// Markdown written for the review.
    Note,
}

/// A comment on a line or several, with its replies. The editors and rb web show it
/// on that line; resolving it folds it away everywhere.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Comment {
    pub id: u64,
    /// The file, relative to the checkout, with `/` between folders.
    pub path: String,
    /// The line, counted from 1, in the file as it is now, or at the base
    /// for a comment on a removed line. For a comment on several lines,
    /// the last of them, where the editors show it.
    pub line: u32,
    /// The first line, for a comment on several lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u32>,
    #[serde(default, skip_serializing_if = "Side::is_head")]
    pub side: Side,
    /// What the line held when the comment was made, so it can follow the
    /// line when lines above it move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub author: String,
    pub body: String,
    /// Seconds since 1970.
    pub at: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resolved: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<Reply>,
    /// An agent left it on its own change, in a self-review. It goes to the
    /// agent with `rb pull` only once the reviewer accepts it or replies.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub suggested: bool,
    /// What the reviewer made of a self-review comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    /// How many messages the thread held, the comment and its replies,
    /// when the reviewer acked it, so a later reply makes it new again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acked: Option<usize>,
    /// The agent session that left it, when it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Meta>,
    /// When it was posted to the pull request on GitHub, for an external
    /// review. Until then it's pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub posted: Option<u64>,
    /// An agent's note on what a hunk does and why, from `rb annotate`.
    /// Until someone answers it, it needs nobody, `rb pull` leaves it out,
    /// and it isn't posted to GitHub unless asked for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub note: bool,
}

impl Comment {
    /// A hunk note nobody but its writer has answered.
    pub fn untouched_note(&self) -> bool {
        self.note && self.replies.iter().all(|r| r.author == self.author)
    }
}

/// The reviewer's call on a comment an agent left in a self-review.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// It's right: the agent should act on it.
    Accepted,
    /// It's wrong or not worth doing: it stays out of `rb pull`.
    Dismissed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Reply {
    pub author: String,
    pub body: String,
    pub at: u64,
    /// This reply resolved the thread: its body says why.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resolves: bool,
    /// The agent session that wrote it, when it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Meta>,
}

/// Which version of a file a comment's line is in.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    #[default]
    Head,
    Base,
}

impl Side {
    fn is_head(&self) -> bool {
        *self == Side::Head
    }
}

pub struct Store {
    pub home: PathBuf,
}

impl Review {
    /// Turns hunk notes kept apart, as 0.3.42 did, into comments marked as
    /// notes, so they can be answered and resolved like any other.
    pub fn notes_from_annotations(&mut self) {
        for a in std::mem::take(&mut self.annotations) {
            let id = self.comments.iter().map(|c| c.id).max().unwrap_or(0) + 1;
            self.comments.push(Comment {
                id,
                path: a.path,
                line: a.line,
                from: (a.from < a.line).then_some(a.from),
                side: a.side,
                text: None,
                author: a.author,
                body: crate::annotations::body(&a.what, &a.why, a.source.as_deref()),
                at: a.at,
                resolved: false,
                replies: Vec::new(),
                suggested: false,
                verdict: None,
                acked: None,
                meta: a.meta,
                posted: None,
                note: true,
            });
        }
    }
}

/// The state held by [`Store::lock`].
pub struct Lock(#[allow(dead_code)] std::fs::File);

impl Store {
    /// `$RB_HOME`, or `~/.rb`.
    pub fn open() -> Result<Store, Error> {
        let home = match std::env::var_os("RB_HOME") {
            Some(home) if !home.is_empty() => PathBuf::from(home),
            _ => {
                let user = std::env::var_os("HOME")
                    .or_else(|| std::env::var_os("USERPROFILE"))
                    .ok_or_else(|| Error::new("Set HOME or RB_HOME so rb knows where to keep checkouts."))?;
                PathBuf::from(user).join(".rb")
            }
        };
        Ok(Store { home })
    }

    pub fn mirror(&self, repo: &str) -> PathBuf {
        let (owner, name) = repo.split_once('/').unwrap_or(("local", repo));
        self.home.join("repos").join(owner).join(format!("{name}.git"))
    }

    pub fn worktree(&self, repo: &str, pr: u64) -> PathBuf {
        self.home
            .join("checkouts")
            .join(repo.replace('/', "-"))
            .join(format!("pr-{pr}"))
    }

    fn file(&self) -> PathBuf {
        self.home.join("state.json")
    }

    pub fn load(&self) -> Result<State, Error> {
        match std::fs::read_to_string(self.file()) {
            Ok(text) => serde_json::from_str::<State>(&text)
                .map(|mut state| {
                    state.number();
                    state
                })
                .map_err(|e| Error::new(format!("{} isn't readable: {e}", self.file().display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(Error::new(format!("Couldn't read {}: {e}", self.file().display()))),
        }
    }

    /// Holds the state for one change, from load to save, so two rb
    /// processes changing it at once, such as agents annotating side by
    /// side, don't lose each other's work. Let go when dropped.
    pub fn lock(&self) -> Result<Lock, Error> {
        std::fs::create_dir_all(&self.home)
            .map_err(|e| Error::new(format!("Couldn't make {}: {e}", self.home.display())))?;
        let file = self.home.join("state.lock");
        let held = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&file)
            .and_then(|f| f.lock().map(|()| f))
            .map_err(|e| Error::new(format!("Couldn't lock {}: {e}", file.display())))?;
        Ok(Lock(held))
    }

    /// Writes the state whole, through a temporary file, so an editor that
    /// reads it mid-write never sees half of it.
    pub fn save(&self, state: &State) -> Result<(), Error> {
        std::fs::create_dir_all(&self.home)
            .map_err(|e| Error::new(format!("Couldn't make {}: {e}", self.home.display())))?;
        let text = serde_json::to_string_pretty(state).map_err(|e| Error::new(e.to_string()))?;
        let temp = self.home.join(format!("state.json.{}", std::process::id()));
        std::fs::write(&temp, text + "\n")
            .and_then(|()| std::fs::rename(&temp, self.file()))
            .map_err(|e| Error::new(format!("Couldn't save {}: {e}", self.file().display())))
    }
}

impl State {
    /// Gives each review without a number the next one, in list order, and
    /// a time it was opened if it has none. Runs on load and after a
    /// review is added.
    pub fn number(&mut self) {
        for review in &mut self.reviews {
            review.notes_from_annotations();
        }
        let highest = self.reviews.iter().map(|r| r.number).max().unwrap_or(0);
        let mut last = self.last_number.max(highest);
        let now = now();
        for review in &mut self.reviews {
            if review.number == 0 {
                last += 1;
                review.number = last;
            }
            if review.opened_at == 0 {
                review.opened_at = now;
            }
        }
        self.last_number = last;
    }

    /// The review with rb's number `n`.
    pub fn numbered(&self, n: u64) -> Option<usize> {
        self.reviews.iter().position(|r| r.number == n)
    }

    /// The review a path is in: the one whose checkout holds it, the
    /// deepest if they nest.
    pub fn containing(&self, path: &Path) -> Option<usize> {
        let path = canonical(path);
        self.reviews
            .iter()
            .enumerate()
            .filter(|(_, r)| path.starts_with(canonical(&r.path)))
            .max_by_key(|(_, r)| r.path.components().count())
            .map(|(i, _)| i)
    }

    /// A review by what a person would call it: `owner/repo#12`,
    /// `repo#12`, `#12` or `12` when only one repository has a 12, its
    /// name, or a path inside it.
    pub fn find(&self, what: &str) -> Result<usize, Error> {
        let what = what.trim();
        if let Some(i) = self.reviews.iter().position(|r| r.name == what) {
            return Ok(i);
        }
        // rb's own number: `7`, `#7`, `pull/7` or a link rb printed.
        if let Some(n) = own_number(what)
            && let Some(i) = self.numbered(n)
        {
            return Ok(i);
        }
        let number = what.rsplit_once('#').map_or(what, |(_, n)| n);
        let repo = what.rsplit_once('#').map(|(repo, _)| repo).filter(|r| !r.is_empty());
        if let Ok(number) = number.parse::<u64>() {
            let matches: Vec<usize> = self
                .reviews
                .iter()
                .enumerate()
                .filter(|(_, r)| r.pr == Some(number))
                .filter(|(_, r)| {
                    repo.is_none_or(|repo| {
                        r.repo
                            .as_deref()
                            .is_some_and(|full| full == repo || full.rsplit('/').next() == Some(repo))
                    })
                })
                .map(|(i, _)| i)
                .collect();
            match matches[..] {
                [one] => return Ok(one),
                [] => {}
                _ => {
                    let names: Vec<&str> = matches.iter().map(|i| self.reviews[*i].name.as_str()).collect();
                    return Err(Error::new(format!(
                        "More than one review is pull request {number}: {}. Say which, like {}.",
                        names.join(", "),
                        names[0]
                    )));
                }
            }
        }
        let path = Path::new(what);
        if path.exists()
            && let Some(i) = self.containing(path)
        {
            return Ok(i);
        }
        Err(Error::new(format!("No review is called {what}. `rb ls` lists them.")))
    }
}

/// rb's number in `7`, `#7`, `pull/7`, `/pull/7/files` or
/// `http://localhost:7420/pull/7`; not in `repo#7`, which is a pull
/// request's number on GitHub.
fn own_number(what: &str) -> Option<u64> {
    if let Some(n) = what.strip_prefix('#').or(Some(what)).and_then(|n| n.parse().ok()) {
        return Some(n);
    }
    let after = what.split("/pull/").nth(1).or_else(|| what.strip_prefix("pull/"))?;
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    if what.contains("github.com") {
        return None;
    }
    digits.parse().ok()
}

/// Seconds since 1970.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A path with links and `..` resolved, or as it is when it doesn't exist.
pub fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
