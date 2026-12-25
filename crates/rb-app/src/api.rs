//! What `rb web` answers, and how the editor asks it. The browser build
//! asks with `fetch`; tests answer from a fixture.

use std::sync::Arc;

use kb_app::backend::Reply;
use kb_app::remote::{Response, Transport};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// One review, as the switcher lists it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct ReviewRow {
    pub name: String,
    /// rb's own number for it, as in `/pull/7`.
    pub number: u64,
    /// Its link in rb web.
    pub link: Option<String>,
    /// Who opened it, when anyone said.
    pub opened_by: Option<String>,
    pub opened_at: u64,
    pub path: String,
    pub repo: Option<String>,
    pub pr: Option<u64>,
    pub title: Option<String>,
    pub url: Option<String>,
    pub branch: Option<String>,
    pub base: String,
    pub kb: Option<String>,
    pub local: bool,
    /// Files changed and not yet marked as seen.
    pub open: Option<usize>,
    /// Open comments.
    pub comments: usize,
    /// Threads someone else answered since the reviewer last did.
    pub new: usize,
    /// The agent session that opened it, when it said.
    pub opened_meta: Option<Meta>,
    /// How many agent sessions worked on it.
    pub sessions: usize,
    /// Which list it's in: self or external.
    pub kind: String,
    /// `owner/name`, or `local/folder`, as its addresses name it.
    pub slug: String,
    /// open, closed or archived.
    pub status: String,
    pub tags: Vec<TagRow>,
    /// Comments of an external review not yet posted to GitHub.
    pub pending: usize,
    pub stack: Option<StackRow>,
}

/// Every conversation a filter keeps, grouped by review: rb web's
/// `/api/comments`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct CommentsPage {
    pub query: String,
    pub reviews: Vec<CommentsReview>,
    pub counts: CommentCounts,
    pub order: OrderNote,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct CommentCounts {
    pub unresolved: usize,
    pub pending: usize,
    pub resolved: usize,
}

/// What an order in the address did.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct OrderNote {
    /// The address had one.
    pub asked: bool,
    /// How many reviews it placed.
    pub placed: usize,
    /// Numbers it named that aren't in the list.
    pub skipped: Vec<u64>,
    /// Words in it that weren't review numbers.
    pub unread: usize,
}

/// A review in the comments view, with its conversations.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct CommentsReview {
    pub name: String,
    pub number: u64,
    pub title: Option<String>,
    pub repo: Option<String>,
    pub pr: Option<u64>,
    pub slug: String,
    pub kind: String,
    pub status: String,
    pub tags: Vec<TagRow>,
    pub stack: Option<StackRow>,
    pub conversations: Vec<Conversation>,
}

/// A conversation with its diff hunk.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct Conversation {
    #[serde(flatten)]
    pub comment: Comment,
    #[serde(default)]
    pub pending: bool,
    #[serde(default)]
    pub hunk: Hunk,
}

/// The lines of a diff around a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Hunk {
    /// `@@ -10,9 +10,14 @@ …`, or the lines it shows, outside the diff.
    pub header: String,
    pub lines: Vec<HunkLine>,
    /// Lines of the file hidden above it, and below.
    pub above: u32,
    pub below: u32,
    /// It's a change; otherwise lines of a file around a comment off the
    /// diff.
    pub in_diff: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct HunkLine {
    /// " ", "+" or "-".
    pub kind: String,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
}

/// A tag on a review.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct TagRow {
    pub key: String,
    pub value: String,
    pub by: String,
    pub at: u64,
    pub meta: Option<Meta>,
}

/// The stack a review is in, bottom first.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct StackRow {
    pub trunk: String,
    /// Where this review is, from 1 at the bottom.
    pub position: usize,
    pub size: usize,
    /// GitHub's stack of pull requests, not only rb's own reviews.
    pub github: bool,
    /// How many repositories it spans: more than one when a pull request
    /// depends on one in another repository.
    pub repos: usize,
    pub layers: Vec<LayerRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct LayerRow {
    pub position: usize,
    pub pr: Option<u64>,
    pub title: String,
    pub branch: String,
    pub state: String,
    pub decision: Option<String>,
    /// Its review in rb, by number, when it's here.
    pub review: Option<u64>,
    pub pending: usize,
    pub url: Option<String>,
    /// Its repository, in a stack across more than one.
    pub repo: Option<String>,
    /// The branch the repository's bottom one merges into, on that layer.
    pub trunk: Option<String>,
    /// The pull request in another repository that has to merge first.
    pub waits_on: Option<String>,
    /// What links it to that one, such as a line in its description.
    pub linked: Option<String>,
}

/// What an agent said about the session it worked in.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Meta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub extra: std::collections::BTreeMap<String, String>,
}

impl Meta {
    /// The session id, when there is one: what a chip shows.
    pub fn id(&self) -> Option<&str> {
        self.session.as_deref().filter(|s| !s.is_empty())
    }
}

/// A session id short enough for a chip: its first 9 and last 3
/// characters.
pub fn short_id(id: &str) -> String {
    let chars: Vec<char> = id.chars().collect();
    if chars.len() <= 14 {
        return id.to_string();
    }
    let head: String = chars[..9].iter().collect();
    let tail: String = chars[chars.len() - 3..].iter().collect();
    format!("{head}…{tail}")
}

/// An agent session that worked on the review, and what it did.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Session {
    pub id: String,
    pub short: String,
    /// The name it wrote as, such as Claude.
    pub agent: String,
    pub meta: Meta,
    pub first_seen: Option<u64>,
    pub last_seen: Option<u64>,
    pub opened: bool,
    pub commits: Vec<String>,
    pub comments: usize,
    pub replies: usize,
    pub resolved: usize,
}

impl Session {
    /// What it did, in a few words: "opened · 2 commits · 3 comments".
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.opened {
            parts.push("opened".to_string());
        }
        for (n, one, many) in [
            (self.commits.len(), "commit", "commits"),
            (self.comments, "comment", "comments"),
            (self.replies, "reply", "replies"),
            (self.resolved, "resolve", "resolves"),
        ] {
            match n {
                0 => {}
                1 => parts.push(format!("1 {one}")),
                k => parts.push(format!("{k} {many}")),
            }
        }
        parts.join(" · ")
    }

    /// The tool and model, as one line: "Claude Code · opus 5.5".
    pub fn about(&self) -> String {
        [self.meta.tool.as_deref(), self.meta.model.as_deref()]
            .into_iter()
            .flatten()
            .filter(|t| *t != self.agent)
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// Everything known about it, as JSON, for Copy as JSON.
    pub fn json(&self) -> String {
        let mut value = serde_json::to_value(&self.meta).unwrap_or_default();
        value["session"] = json!(self.id);
        value["agent"] = json!(self.agent);
        serde_json::to_string_pretty(&value).unwrap_or_default()
    }
}

impl ReviewRow {
    /// What the switcher and the title bar call it: rb's number and the
    /// title.
    pub fn label(&self) -> String {
        let title = self.title.clone().unwrap_or_else(|| self.name.clone());
        if self.number > 0 {
            format!("#{} {title}", self.number)
        } else {
            match self.pr {
                Some(pr) => format!("#{pr} {title}"),
                None => title,
            }
        }
    }

    /// The pull request on GitHub this reviews, as `acme/sync#42`.
    pub fn github(&self) -> Option<String> {
        Some(format!("{}#{}", self.repo.as_ref()?, self.pr?))
    }

    /// Its repository as addresses name it: `owner/name`, or
    /// `local/folder` for one with no GitHub remote.
    pub fn slug(&self) -> String {
        if self.slug.is_empty() {
            rb_query::slug(self.repo.as_deref(), &self.path)
        } else {
            self.slug.clone()
        }
    }

    pub fn external(&self) -> bool {
        self.kind == "external" || (self.kind.is_empty() && self.pr.is_some() && !self.local)
    }

    /// How many commits it brings, and into what: "3 commits into". One
    /// whose changes aren't committed has none.
    pub fn merges(&self, commits: usize) -> String {
        match commits {
            0 => "changes into".to_string(),
            n => format!("{} into", crate::model::plural(n, "commit")),
        }
    }

    pub fn status(&self) -> rb_query::Status {
        rb_query::Status::from_word(&self.status).unwrap_or_default()
    }

    /// What filters read about it.
    pub fn item(&self) -> rb_query::Item<'_> {
        rb_query::Item {
            number: self.number,
            title: self.title.as_deref().unwrap_or(&self.name),
            words: [Some(self.name.as_str()), self.branch.as_deref()]
                .into_iter()
                .flatten()
                .collect(),
            repo: if self.slug.is_empty() {
                self.repo.as_deref().unwrap_or("")
            } else {
                &self.slug
            },
            kind: if self.external() {
                rb_query::Kind::External
            } else {
                rb_query::Kind::Own
            },
            status: self.status(),
            tags: self.tags.iter().map(|t| (t.key.as_str(), t.value.as_str())).collect(),
            sessions: self.opened_meta.as_ref().and_then(Meta::id).into_iter().collect(),
            author: self.opened_by.as_deref().unwrap_or(""),
            pending: self.pending > 0,
        }
    }

    /// The repository, as `owner / name` in the pull request view's bar:
    /// the GitHub repository, or the folder's name for one of your own.
    pub fn repository(&self) -> String {
        match &self.repo {
            Some(repo) => repo.clone(),
            None => self.path.rsplit('/').next().unwrap_or(&self.name).to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Reviews {
    pub reviews: Vec<ReviewRow>,
    pub host: String,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Modified,
    Added,
    Deleted,
    Renamed,
}

impl Status {
    pub fn letter(self) -> &'static str {
        match self {
            Status::Modified => "M",
            Status::Added => "A",
            Status::Deleted => "D",
            Status::Renamed => "R",
        }
    }
}

/// A file the review changes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Change {
    pub path: String,
    pub status: Status,
    /// A renamed file's old path.
    pub from: Option<String>,
    /// A deleted file rb wrote back so it can be opened.
    pub ghost: bool,
    /// Marked as seen, and unchanged since.
    pub seen: bool,
    pub hash: String,
    /// Lines added and removed, when git could count them.
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    #[default]
    Head,
    Base,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Answer {
    pub author: String,
    pub body: String,
    pub at: u64,
    /// This reply resolved the thread, and says why.
    pub resolves: bool,
    pub meta: Option<Meta>,
    /// Where the change is that it made.
    pub changed: Option<Changed>,
}

/// A place in the new version of a file.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Changed {
    pub path: String,
    pub line: u32,
}

/// A comment and its replies: a thread on lines of a file.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Comment {
    pub id: u64,
    pub path: String,
    /// The last line it's on, where the thread shows.
    pub line: u32,
    /// The first, for a comment on several lines.
    pub from: Option<u32>,
    pub side: Side,
    pub author: String,
    pub body: String,
    pub at: u64,
    pub resolved: bool,
    pub replies: Vec<Answer>,
    /// An agent left it on its own change, in a self-review.
    pub suggested: bool,
    /// What the reviewer made of a self-review comment.
    pub verdict: Option<Verdict>,
    /// The lines it was on are gone.
    pub outdated: bool,
    /// Someone else said the last word, and the reviewer hasn't answered
    /// or acked it since.
    pub new: bool,
    /// The agent session that left it, when it said.
    pub meta: Option<Meta>,
    /// When it went to GitHub with a review, for an external review.
    pub posted: Option<u64>,
    /// An agent's note on what a hunk does and why.
    pub note: bool,
    /// Written, and not given to anyone yet: an app that sends comments
    /// itself says so.
    pub draft: bool,
    /// Whoever it went to is at work on it.
    pub awaits: bool,
}

impl Comment {
    /// Whether `rb pull` gives it to the agent: the reviewer's own, and a
    /// self-review comment once accepted or answered, unless dismissed.
    /// A hunk note nobody but its writer has answered: it needs nobody.
    pub fn untouched_note(&self) -> bool {
        self.note && self.replies.iter().all(|r| r.author == self.author)
    }

    pub fn pulled(&self) -> bool {
        !self.resolved
            && !self.untouched_note()
            && (!self.suggested
                || match self.verdict {
                    Some(Verdict::Accepted) => true,
                    Some(Verdict::Dismissed) => false,
                    None => self.replies.iter().any(|r| r.author != self.author),
                })
    }

    pub fn first(&self) -> u32 {
        self.from.unwrap_or(self.line).min(self.line)
    }

    /// "line 14" or "lines 14 to 20".
    pub fn place(&self) -> String {
        if self.first() == self.line {
            format!("line {}", self.line)
        } else {
            format!("lines {} to {}", self.first(), self.line)
        }
    }
}

/// Something attached to say what the review is about.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct ContextItem {
    pub id: u64,
    /// description, kb, url, file or note.
    pub kind: String,
    pub title: Option<String>,
    pub target: Option<String>,
    pub body: Option<String>,
    pub author: String,
    pub at: u64,
    /// An attached file's text, as it is now.
    pub text: Option<String>,
}

impl ContextItem {
    pub fn heading(&self) -> String {
        self.title
            .clone()
            .or_else(|| self.target.clone())
            .unwrap_or_else(|| match self.kind.as_str() {
                "description" => "Description".into(),
                other => other.to_string(),
            })
    }

    /// What it is and who attached it, under its heading.
    pub fn byline(&self) -> String {
        let what = match self.kind.as_str() {
            "description" => "Pull request description".to_string(),
            "kb" => "Knowledge Base note".to_string(),
            "url" => self.target.clone().unwrap_or_else(|| "Link".into()),
            "file" => format!("File {}", self.target.clone().unwrap_or_default()),
            _ => "Note".to_string(),
        };
        format!("{what} · {}", self.author)
    }

    /// The text to show under it.
    pub fn text(&self) -> &str {
        self.text.as_deref().or(self.body.as_deref()).unwrap_or("")
    }
}

/// A commit on the review's branch.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Commit {
    pub sha: String,
    pub author: String,
    pub at: u64,
    pub subject: String,
    /// The agent session whose `rb submit` brought it, when it said.
    pub meta: Option<Meta>,
}

/// Everything about the open review.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Detail {
    pub review: ReviewRow,
    pub files: Vec<Change>,
    /// Every file in the checkout, the review's own included.
    pub tree: Vec<String>,
    pub comments: Vec<Comment>,
    pub context: Vec<ContextItem>,
    /// The branch's commits since the base, oldest first.
    pub commits: Vec<Commit>,
    /// The agent sessions that worked on it, oldest first.
    pub sessions: Vec<Session>,
}

impl Detail {
    pub fn session(&self, id: &str) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }
}

impl Detail {
    /// Lines added and removed across the review.
    pub fn lines(&self) -> (u64, u64) {
        self.files.iter().fold((0, 0), |(a, r), c| {
            (a + c.added.unwrap_or(0), r + c.removed.unwrap_or(0))
        })
    }

    pub fn change(&self, path: &str) -> Option<&Change> {
        self.files.iter().find(|c| c.path == path)
    }
}

/// The reviewer's call on a comment from a self-review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Accepted,
    Dismissed,
}

impl Verdict {
    fn name(self) -> &'static str {
        match self {
            Verdict::Accepted => "accepted",
            Verdict::Dismissed => "dismissed",
        }
    }
}

/// A new comment, a reply or a resolve, as the page sends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Write {
    Comment {
        path: String,
        from: u32,
        line: u32,
        side: Side,
        body: String,
    },
    Reply {
        id: u64,
        body: String,
    },
    Resolve {
        id: u64,
        resolved: bool,
    },
    Judge {
        id: u64,
        verdict: Option<Verdict>,
    },
    Clear {
        paths: Vec<String>,
        undo: bool,
    },
    AddContext {
        kind: String,
        target: Option<String>,
        title: Option<String>,
        body: Option<String>,
    },
    RemoveContext {
        id: u64,
    },
    /// Marks a thread as read, or as new again.
    Ack {
        id: u64,
        undo: bool,
    },
    /// Takes the review off, as `rb rm` does.
    RemoveReview,
    Tag {
        add: Vec<String>,
        remove: Vec<String>,
    },
    /// Moves it to the other list: self or external.
    Kind(String),
    Archive {
        undo: bool,
    },
    /// Closes it; a pull request on GitHub closes there too.
    Close {
        reopen: bool,
    },
    /// Gives the agent the comments that wait. Only an app that sends them
    /// itself has this.
    Give,
    /// On the whole change, for an app that keeps such a comment as any
    /// other: with no file and no line.
    Remark {
        body: String,
    },
    /// Finishes the review in the app's own way.
    Finish,
    /// Posts its pending comments to GitHub, with a summary and a verdict.
    Post {
        body: String,
        event: String,
    },
    /// `gh stack` on your own stack: rebase or merge.
    Stack {
        action: String,
    },
}

impl Write {
    fn call(&self, review: &str) -> (&'static str, Value) {
        match self {
            Write::Comment {
                path,
                from,
                line,
                side,
                body,
            } => (
                "/api/comment",
                json!({
                    "review": review, "path": path, "line": line,
                    "from": (from < line).then_some(from),
                    "side": if *side == Side::Base { "base" } else { "head" },
                    "body": body,
                }),
            ),
            Write::Reply { id, body } => ("/api/reply", json!({ "review": review, "id": id, "body": body })),
            Write::Resolve { id, resolved } => (
                "/api/resolve",
                json!({ "review": review, "id": id, "resolved": resolved }),
            ),
            Write::Judge { id, verdict } => (
                "/api/verdict",
                json!({ "review": review, "id": id, "verdict": verdict.map(Verdict::name) }),
            ),
            Write::Clear { paths, undo } => ("/api/clear", json!({ "review": review, "paths": paths, "undo": undo })),
            Write::AddContext {
                kind,
                target,
                title,
                body,
            } => (
                "/api/context",
                json!({ "review": review, "kind": kind, "target": target, "title": title, "body": body }),
            ),
            Write::RemoveContext { id } => ("/api/context/remove", json!({ "review": review, "id": id })),
            Write::Ack { id, undo } => ("/api/ack", json!({ "review": review, "id": id, "undo": undo })),
            Write::RemoveReview => ("/api/remove", json!({ "review": review })),
            Write::Tag { add, remove } => ("/api/tag", json!({ "review": review, "add": add, "remove": remove })),
            Write::Kind(kind) => ("/api/kind", json!({ "review": review, "kind": kind })),
            Write::Archive { undo } => ("/api/archive", json!({ "review": review, "undo": undo })),
            Write::Give => ("/api/give", json!({ "review": review })),
            Write::Remark { body } => ("/api/remark", json!({ "review": review, "body": body })),
            Write::Finish => ("/api/finish", json!({ "review": review })),
            Write::Close { reopen } => ("/api/close", json!({ "review": review, "reopen": reopen })),
            Write::Post { body, event } => ("/api/post", json!({ "review": review, "body": body, "event": event })),
            Write::Stack { action } => ("/api/stack", json!({ "review": review, "action": action })),
        }
    }
}

/// One definition in the checkout.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Symbol {
    pub name: String,
    pub qualified: String,
    pub kind: String,
    pub file: String,
    /// 1-based.
    pub line: u32,
    pub end: u32,
}

/// A name used at a line of a file, and the definitions uh resolved it
/// to, by their places in [`Symbols::symbols`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Ref {
    pub file: String,
    /// 1-based.
    pub line: u32,
    pub name: String,
    pub to: Vec<usize>,
}

/// The checkout's definitions and resolved names, as `/api/symbols` gives them,
/// with each name's definitions at hand.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Symbols {
    /// "uh", "scan", or "none".
    pub source: String,
    /// Whether rb web asked uh.
    pub uh: bool,
    /// Why uh gave nothing when it was asked: these are then a scan's.
    pub failed: String,
    pub symbols: Vec<Symbol>,
    pub refs: Vec<Ref>,
    /// Each (file, line, name)'s place in [`Self::refs`].
    #[serde(skip)]
    by_ref: std::collections::HashMap<(String, u32, String), usize>,
    #[serde(skip)]
    by_name: std::collections::HashMap<String, Vec<usize>>,
    /// Each file's definitions, by their places, in line order.
    #[serde(skip)]
    by_file: std::collections::HashMap<String, Vec<usize>>,
}

impl Symbols {
    pub fn new(source: &str, symbols: Vec<Symbol>, refs: Vec<Ref>) -> Symbols {
        Symbols {
            source: source.into(),
            uh: source == "uh",
            symbols,
            refs,
            ..Symbols::default()
        }
        .indexed()
    }

    fn indexed(mut self) -> Symbols {
        let len = self.symbols.len();
        for r in &mut self.refs {
            r.to.retain(|&i| i < len);
        }
        self.refs.retain(|r| !r.to.is_empty());
        for (i, r) in self.refs.iter().enumerate() {
            self.by_ref.insert((r.file.clone(), r.line, r.name.clone()), i);
        }
        for (i, symbol) in self.symbols.iter().enumerate() {
            self.by_name.entry(symbol.name.clone()).or_default().push(i);
            self.by_file.entry(symbol.file.clone()).or_default().push(i);
        }
        for places in self.by_file.values_mut() {
            places.sort_by_key(|&i| self.symbols[i].line);
        }
        self
    }

    /// The definitions uh resolved a name at a line of a file to, if it
    /// resolved it.
    pub fn resolved(&self, file: &str, line: u32, name: &str) -> Option<&[usize]> {
        let i = self.by_ref.get(&(file.to_string(), line, name.to_string()))?;
        Some(self.refs[*i].to.as_slice())
    }

    /// Where a name at a line of a file is defined: what uh resolved it
    /// to, or else every definition of the name, the ones in `file` first
    /// and not the one this very line starts when there are others.
    pub fn definition(&self, file: &str, line: u32, name: &str) -> Vec<usize> {
        if let Some(to) = self.resolved(file, line, name) {
            return to.to_vec();
        }
        let all = self.named_at(name, file);
        let elsewhere: Vec<usize> = all
            .iter()
            .copied()
            .filter(|&i| !(self.symbols[i].file == file && self.symbols[i].line == line))
            .collect();
        if elsewhere.is_empty() { all } else { elsewhere }
    }

    /// The definitions of a name, the ones in `file` first.
    pub fn named(&self, name: &str, file: &str) -> Vec<&Symbol> {
        self.named_at(name, file)
            .into_iter()
            .map(|i| &self.symbols[i])
            .collect()
    }

    /// [`Self::named`], as places in [`Self::symbols`].
    pub fn named_at(&self, name: &str, file: &str) -> Vec<usize> {
        let mut found: Vec<usize> = self.by_name.get(name).cloned().unwrap_or_default();
        found.sort_by_key(|&i| {
            let s = &self.symbols[i];
            (s.file != file, s.file.clone(), s.line)
        });
        found
    }

    /// The definition a line of a file sits in, the innermost one.
    pub fn around(&self, file: &str, line: u32) -> Option<usize> {
        self.by_file
            .get(file)?
            .iter()
            .copied()
            .filter(|&i| self.symbols[i].line <= line && line <= self.symbols[i].end.max(self.symbols[i].line))
            .min_by_key(|&i| self.symbols[i].end.saturating_sub(self.symbols[i].line))
    }

    /// The definitions a line of a file starts.
    pub fn defined_at(&self, file: &str, line: u32) -> Vec<usize> {
        self.by_file
            .get(file)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&i| self.symbols[i].line == line)
            .collect()
    }
}

/// `rb web`'s API, over whatever carries the requests.
#[derive(Clone)]
pub struct Api {
    transport: Arc<dyn Transport>,
}

impl Api {
    pub fn new(transport: impl Transport) -> Api {
        Api {
            transport: Arc::new(transport),
        }
    }

    fn get<T: DeserializeOwned + 'static>(&self, path: String) -> Reply<T> {
        let reply = self.transport.get(path);
        Box::pin(async move { read(reply.await?) })
    }

    pub fn reviews(&self) -> Reply<Reviews> {
        self.get("/api/reviews".into())
    }

    pub fn review(&self, name: &str) -> Reply<Detail> {
        self.get(format!("/api/review?r={}", encode(name)))
    }

    /// A file's text as it is now, or at the base. `None` for a file that
    /// isn't text.
    pub fn file(&self, review: &str, path: &str, side: Side) -> Reply<String> {
        let mut url = format!("/api/file?r={}&p={}", encode(review), encode(path));
        if side == Side::Base {
            url.push_str("&side=base");
        }
        let reply = self.transport.get(url);
        Box::pin(async move {
            let response = reply.await?;
            if response.status != 200 {
                return Err(failure(&response));
            }
            String::from_utf8(response.body).map_err(|_| "This file isn't text.".to_string())
        })
    }

    /// Where things are defined in the review's checkout, and which
    /// definition each name means: from uh, or a scan for languages uh
    /// doesn't read.
    /// `uh` turns uh on or off for this answer; `None` leaves it to rb web.
    pub fn symbols(&self, review: &str, uh: Option<bool>) -> Reply<Symbols> {
        let mut url = format!("/api/symbols?r={}", encode(review));
        if let Some(uh) = uh {
            url.push_str(if uh { "&uh=1" } else { "&uh=0" });
        }
        let reply = self.get::<Symbols>(url);
        Box::pin(async move { reply.await.map(Symbols::indexed) })
    }

    /// [`Self::symbols`], for a side: at the base, the changed files'
    /// definitions are as they were before the change.
    pub fn symbols_at(&self, review: &str, uh: Option<bool>, side: Side) -> Reply<Symbols> {
        let mut url = format!("/api/symbols?r={}", encode(review));
        if let Some(uh) = uh {
            url.push_str(if uh { "&uh=1" } else { "&uh=0" });
        }
        if side == Side::Base {
            url.push_str("&side=base");
        }
        let reply = self.get::<Symbols>(url);
        Box::pin(async move { reply.await.map(Symbols::indexed) })
    }

    /// Where the names of a file are defined, or of every file the review
    /// changes.
    pub fn names(&self, review: &str, path: Option<&str>, side: Side) -> Reply<crate::names::Names> {
        let mut url = format!("/api/names?r={}", encode(review));
        if let Some(path) = path {
            url.push_str(&format!("&p={}", encode(path)));
        }
        if side == Side::Base {
            url.push_str("&side=base");
        }
        self.get(url)
    }

    /// The lines that use the definition at a line and column of a file.
    pub fn uses(&self, review: &str, path: &str, line: u32, col: u32, side: Side) -> Reply<crate::names::Uses> {
        let side = if side == Side::Base { "&side=base" } else { "" };
        self.get(format!(
            "/api/uses?r={}&p={}&line={line}&col={col}{side}",
            encode(review),
            encode(path)
        ))
    }

    /// The Calls panel's data: one file's outline, or with no path, what
    /// the review touched in every file.
    pub fn calls(&self, review: &str, path: Option<&str>) -> Reply<crate::calls::Panel> {
        let mut url = format!("/api/calls?r={}", encode(review));
        if let Some(path) = path {
            url.push_str(&format!("&p={}", encode(path)));
        }
        self.get(url)
    }

    pub fn prompt(&self, review: &str) -> Reply<String> {
        let reply = self.get::<Value>(format!("/api/prompt?r={}", encode(review)));
        Box::pin(async move { Ok(reply.await?["prompt"].as_str().unwrap_or_default().to_string()) })
    }

    /// The prompt that asks an agent to review its own change.
    pub fn self_review(&self, review: &str) -> Reply<String> {
        let reply = self.get::<Value>(format!("/api/self-review?r={}", encode(review)));
        Box::pin(async move { Ok(reply.await?["prompt"].as_str().unwrap_or_default().to_string()) })
    }

    /// Adds a review from a pull request's address or number, or a folder
    /// on this computer, to one list or the other.
    /// Every conversation a filter keeps, with the reviews in an order.
    pub fn comments(&self, query: &str, order: &str) -> Reply<CommentsPage> {
        self.get(format!("/api/comments?q={}&order={}", encode(query), encode(order)))
    }

    /// A conversation's hunk with more lines above and below it.
    pub fn hunk(&self, review: &str, id: u64, above: u32, below: u32) -> Reply<Hunk> {
        self.get(format!(
            "/api/hunk?r={}&id={id}&above={above}&below={below}",
            encode(review)
        ))
    }

    pub fn add_review(&self, target: &str, kind: &str) -> Reply<Value> {
        let body = json!({ "target": target, "kind": kind });
        let reply = self.transport.post(
            "/api/new".to_string(),
            body.to_string().into_bytes(),
            "application/json",
        );
        Box::pin(async move { read(reply.await?) })
    }

    pub fn write(&self, review: &str, write: &Write) -> Reply<Value> {
        let (path, body) = write.call(review);
        let reply = self
            .transport
            .post(path.to_string(), body.to_string().into_bytes(), "application/json");
        Box::pin(async move { read(reply.await?) })
    }
}

fn read<T: DeserializeOwned>(response: Response) -> Result<T, String> {
    if response.status != 200 {
        return Err(failure(&response));
    }
    serde_json::from_slice(&response.body).map_err(|e| format!("rb web answered with something unexpected ({e})."))
}

fn failure(response: &Response) -> String {
    serde_json::from_slice::<Value>(&response.body)
        .ok()
        .and_then(|v| v["error"].as_str().map(String::from))
        .unwrap_or_else(|| format!("rb web answered {}.", response.status))
}

/// Encodes a query parameter.
pub fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
