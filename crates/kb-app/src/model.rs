//! The app's state and everything that changes it. Views read the state and
//! send actions; nothing here knows about GPUI, so it's tested on its own.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kb_core::layers::{Layer, Setup, SetupChange, VaultMemory};
use kb_core::ops::Op;
use kb_core::{SearchHit, Status, ThreadState, TreeNode};
use tca::{Effect, Reducer};

use crate::backend::{Backend, Detail, Library, NoteRow, Revision, Version};

/// Which notes the board and the sidebar's filters show.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    All,
    Pinned,
    Status(Status),
    Tag(String),
}

impl Scope {
    /// Whether the scope lists `note`. Only the archive's own lists archived
    /// notes.
    pub fn includes(&self, note: &NoteRow) -> bool {
        if note.summary.status == Status::Archived && *self != Scope::Status(Status::Archived) {
            return false;
        }
        match self {
            Scope::All => true,
            Scope::Pinned => note.pinned,
            Scope::Status(status) => note.summary.status == *status,
            Scope::Tag(tag) => note.summary.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)),
        }
    }

    pub fn title(&self) -> String {
        match self {
            Scope::All => "All notes".into(),
            Scope::Pinned => "Pinned".into(),
            Scope::Status(Status::Archived) => "Archive".into(),
            Scope::Status(status) => status_label(*status).into(),
            Scope::Tag(tag) => format!("#{tag}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Route {
    #[default]
    Note,
    Board,
    History,
    Graph,
    /// An attached diff on a screen of its own, to read and comment on.
    Diff,
}

/// Whether the graph shows the whole vault or the notes around one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GraphScope {
    Local,
    #[default]
    Global,
}

/// The most links out the graph reaches from the notes it starts from.
pub const MAX_DEPTH: usize = 3;

/// What the graph screen shows and where it's looking.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphView {
    pub scope: GraphScope,
    /// The note a local graph is centred on.
    pub focus: Option<String>,
    /// Only notes in this status, or all.
    pub status: Option<Status>,
    /// Only notes of these types, or all when empty.
    pub kinds: BTreeSet<String>,
    /// Only notes with this tag, and the notes `depth` links from them.
    pub tag: Option<String>,
    /// How many links out from the focus, or from the tagged notes.
    pub depth: usize,
    /// Draws each note's line to its parent too.
    pub tree_lines: bool,
    /// The note whose card shows.
    pub selected: Option<String>,
    pub zoom: f32,
    /// How far the graph is dragged from the centre, in screen pixels.
    pub pan: (f32, f32),
}

impl Default for GraphView {
    fn default() -> GraphView {
        GraphView {
            scope: GraphScope::Global,
            focus: None,
            status: None,
            kinds: BTreeSet::new(),
            tag: None,
            depth: 2,
            tree_lines: false,
            selected: None,
            zoom: 1.,
            pan: (0., 0.),
        }
    }
}

impl GraphView {
    pub const MIN_ZOOM: f32 = 0.2;
    pub const MAX_ZOOM: f32 = 3.;
}

/// Which of a note's versions the history screen lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryFilter {
    #[default]
    All,
    /// Changes made from this app's person.
    Me,
    Agents,
    /// Changes to the note's status, tags, links or place rather than its
    /// text.
    Events,
}

impl HistoryFilter {
    pub const ALL: [HistoryFilter; 4] = [
        HistoryFilter::All,
        HistoryFilter::Me,
        HistoryFilter::Agents,
        HistoryFilter::Events,
    ];

    pub fn label(self) -> &'static str {
        match self {
            HistoryFilter::All => "All",
            HistoryFilter::Me => "Me",
            HistoryFilter::Agents => "Agents",
            HistoryFilter::Events => "Events",
        }
    }

    /// Whether the list shows `revision`, for the app's person `me`.
    pub fn includes(self, revision: &Revision, me: &str) -> bool {
        let actor = revision.commit.actor.as_deref();
        match self {
            HistoryFilter::All => true,
            HistoryFilter::Me => actor == Some(me),
            HistoryFilter::Agents => actor.is_some_and(|a| a.starts_with("agent:")),
            HistoryFilter::Events => event_word(&revision.commit.summary).is_some(),
        }
    }
}

/// For a commit that changed a note's metadata rather than its text, the
/// word the history list shows for it: `status`, `tag`, `link`.
pub fn event_word(subject: &str) -> Option<&'static str> {
    let verb = subject.split_once(": ")?.0;
    ["status", "tag", "link", "unlink", "move", "meta", "rename", "comment"]
        .into_iter()
        .find(|v| *v == verb)
}

/// How the history screen shows a version's change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffMode {
    #[default]
    Unified,
    SideBySide,
    /// The note as it read at that version.
    Rendered,
}

/// The history screen of one note.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct History {
    pub note: String,
    /// The note's commits, newest first, once they're read.
    pub revisions: Option<Vec<Revision>>,
    pub filter: HistoryFilter,
    /// The version looked at, by commit id.
    pub selected: Option<String>,
    /// The selected version's text, once it's read.
    pub version: Option<Version>,
    pub mode: DiffMode,
    /// A restore or undo is on its way: the newest commit before it, so the
    /// list moves to the new one once it shows.
    pub pending: Option<String>,
}

impl History {
    /// The listed revisions, for the app's person `me`.
    pub fn visible<'a>(&'a self, me: &'a str) -> impl Iterator<Item = &'a Revision> + 'a {
        self.revisions
            .iter()
            .flatten()
            .filter(move |r| self.filter.includes(r, me))
    }

    pub fn selected_revision(&self) -> Option<&Revision> {
        let id = self.selected.as_ref()?;
        self.revisions.as_ref()?.iter().find(|r| &r.commit.id == id)
    }

    /// The revision just older than the selected one: what it's compared
    /// with.
    pub fn previous(&self) -> Option<&Revision> {
        let id = self.selected.as_ref()?;
        let revisions = self.revisions.as_ref()?;
        let at = revisions.iter().position(|r| &r.commit.id == id)?;
        revisions.get(at + 1)
    }

    /// Whether the selected version is the note as it is now.
    pub fn is_newest(&self) -> bool {
        self.revisions
            .as_ref()
            .and_then(|r| r.first())
            .is_some_and(|r| Some(&r.commit.id) == self.selected.as_ref())
    }
}

/// The command palette while it's open.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Palette {
    pub query: String,
    pub selected: usize,
    /// The person moved the selection since the query last changed. Until
    /// they do, the first row stays picked as matches come in.
    pub moved: bool,
    /// Full-text matches for the query, once the search returns.
    pub hits: Vec<SearchHit>,
    /// The status a note made from here starts in: the board column the
    /// palette was opened from.
    pub status: Option<Status>,
    /// The palette picks a note for the open one, rather than opening it.
    pub pick: Option<Pick>,
}

/// What the palette picks a note for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// The open note's parent, which places it in the tree.
    Parent,
    /// A note for the open one to link to, with an optional label typed
    /// before a colon: `blocked by: Sync engine`.
    Link,
    /// Not a note: a web address, such as a pull request, to attach.
    Url,
    /// Not a note: the day the open note is due.
    Due,
}

/// The open note's attached diff on its own screen: a patch, a code file's
/// last change, or a pull request.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Review {
    pub note: String,
    /// The attachment, by name.
    pub name: String,
    /// The diff, once it's read.
    pub diff: Option<kb_core::attachments::code::AttachmentDiff>,
    /// It's being read, or fetched again.
    pub loading: bool,
    /// Shown side by side rather than unified.
    pub split: bool,
    /// The lines to bring into view: a thread's, once it's picked.
    pub focus: Option<kb_core::CodeAnchor>,
}

impl Review {
    /// The lines of the diff at `anchor`, as one quote.
    pub fn quote(&self, anchor: &kb_core::CodeAnchor) -> Option<String> {
        let files = kb_core::attachments::code::parse_diff(&self.diff.as_ref()?.text);
        let file = kb_core::attachments::code::find_file(&files, &anchor.path).ok()?;
        file.lines(anchor.side, anchor.start, anchor.end)
    }
}

/// The Memory sheet, open over the window.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MemorySheet {
    /// How memory is set up, once it's read.
    pub setup: Option<Setup>,
    /// The place of the vault picked, or none for the one that's open.
    pub vault: Option<String>,
    pub menu: Option<MemoryMenu>,
    /// Turning history on for this vault waits for a yes.
    pub confirm: Option<String>,
    /// History is to be turned on for the open vault once it's known.
    pub ask: bool,
    /// The agent kb is being set up in.
    pub connecting: Option<String>,
}

impl MemorySheet {
    /// The vault it shows: the one picked, else the one that's open, else
    /// the first there is.
    pub fn shown(&self) -> Option<&VaultMemory> {
        let setup = self.setup.as_ref()?;
        let place = self.vault.as_ref().or(setup.open.as_ref());
        place.and_then(|p| setup.vault(p)).or(setup.vaults.first())
    }
}

/// The menu open on the Memory sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryMenu {
    /// Which vault to show.
    Vault,
    /// Which vault a folder's agents save to, by its row.
    Folder(usize),
}

/// The comments panel beside a note.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommentsView {
    /// The panel shows in place of the inspector.
    pub open: bool,
    /// It lists resolved threads rather than open ones.
    pub resolved: bool,
    /// The thread picked in the panel or on its passage in the note.
    pub picked: Option<String>,
    /// A passage chosen for a new comment, until it's posted or dropped.
    pub quote: Option<String>,
    /// The lines of an attached diff the new comment is on, when it's on
    /// code rather than the note's text.
    pub code: Option<kb_core::CodeAnchor>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub library: Option<Library>,
    pub route: Route,
    pub scope: Scope,
    /// The open note's id.
    pub selected: Option<String>,
    pub detail: Option<Detail>,
    /// Tree rows that show their children.
    pub expanded: BTreeSet<String>,
    pub sidebar: bool,
    pub inspector: bool,
    /// The sidebar's width, as dragged.
    pub sidebar_width: f32,
    /// The sidebar's sections that are folded away.
    pub folded: BTreeSet<Section>,
    /// The words the sidebar's filter narrows the notes to.
    pub filter: String,
    /// The tree row the keyboard is on, when it's moved off the open note.
    pub cursor: Option<String>,
    pub palette: Option<Palette>,
    /// A failure to show until it's dismissed or the next success.
    pub error: Option<String>,
    /// News that isn't a failure, like what installing the skills did,
    /// shown until it's dismissed.
    pub notice: Option<String>,
    /// The palette offers to install kb for the coding agents here.
    pub can_install_skills: bool,
    /// The palette offers to set memory up on this computer.
    pub can_set_memory: bool,
    pub memory: Option<MemorySheet>,
    /// The error is the library failing to load, so the next load that
    /// works clears it. A failed write stays until it's dismissed.
    pub load_failed: bool,
    /// The board shows as a table.
    pub table: bool,
    /// The board shows as an outline: the tree, with how far along each
    /// branch is. It wins over `table`.
    pub outline: bool,
    /// Items folded in the outline, by note id.
    pub outline_folded: BTreeSet<String>,
    /// How the board and the table order notes.
    pub sort: Sort,
    /// A note being made, by title, to open once it's read.
    pub opening: Option<String>,
    pub history: Option<History>,
    /// The attached diff open on its own screen.
    pub review: Option<Review>,
    /// Each note's edits in the app this session, by note id.
    pub edits: BTreeMap<String, crate::edits::EditTree>,
    pub graph: GraphView,
    pub comments: CommentsView,
    /// How the open note shows: rendered to read and comment on, as source
    /// preview to edit in place, or as its markdown source.
    pub mode: NoteMode,
    /// The inspector's sections that are folded away.
    pub panel_folded: BTreeSet<Panel>,
    /// When you last opened each note an agent changed, by note id: its
    /// mark in the sidebar goes once you have, until an agent changes it
    /// again.
    pub seen: BTreeMap<String, jiff::Timestamp>,
    /// The attached file picked in the inspector or the note.
    pub attachment: Option<String>,
    /// Attached diffs shown side by side rather than unified, by name.
    pub split: BTreeSet<String>,
    /// Attached images' bytes, by [`image_key`].
    pub images: BTreeMap<String, Arc<Vec<u8>>>,
    /// Files being attached, by name, to show while they upload.
    pub attaching: Vec<String>,
    /// The commits that undid changes made here, newest last: what redo
    /// puts back. A new change empties it.
    pub redo: Vec<String>,
}

/// The sidebar's width as it starts, and the range it can be dragged across.
pub const SIDEBAR_WIDTH: f32 = 232.;
pub const SIDEBAR_MIN: f32 = 180.;
pub const SIDEBAR_MAX: f32 = 440.;

/// How long the layout waits after a change before it's kept, so a drag
/// of the sidebar's edge is kept once, where it stops.
pub const LAYOUT_PAUSE: std::time::Duration = std::time::Duration::from_millis(300);

/// The sidebar's sections, each of which folds away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Section {
    Library,
    Status,
    Notes,
}

impl Section {
    pub const ALL: [Section; 3] = [Section::Library, Section::Status, Section::Notes];

    pub fn title(self) -> &'static str {
        match self {
            Section::Library => "Library",
            Section::Status => "Status",
            Section::Notes => "Notes",
        }
    }
}

/// How the open note shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NoteMode {
    /// Drawn from its markdown, to read and comment on. Nothing changes the
    /// note here but comments.
    #[default]
    Rendered,
    /// Drawn the same way, but a click on a block opens its markdown to
    /// edit where it was drawn, and tasks tick.
    Preview,
    /// The whole file as markdown, saved as you type.
    Source,
}

impl NoteMode {
    pub const ALL: [NoteMode; 3] = [NoteMode::Source, NoteMode::Preview, NoteMode::Rendered];

    pub fn label(self) -> &'static str {
        match self {
            NoteMode::Rendered => "Rendered",
            NoteMode::Preview => "Source preview",
            NoteMode::Source => "Source",
        }
    }

    /// The mode ⌘E moves to: the source, and back to rendered from it.
    pub fn next(self) -> NoteMode {
        match self {
            NoteMode::Source => NoteMode::Rendered,
            _ => NoteMode::Source,
        }
    }

    /// The mode ⌘⇧E moves to: source preview, and back to rendered from it.
    pub fn preview(self) -> NoteMode {
        match self {
            NoteMode::Preview => NoteMode::Rendered,
            _ => NoteMode::Preview,
        }
    }

    /// The shortcut that moves from `self` to `to`, for the palette.
    pub fn shortcut_to(self, to: NoteMode) -> &'static str {
        if self.next() == to {
            "⌘E"
        } else if self.preview() == to {
            "⌘⇧E"
        } else {
            ""
        }
    }
}

/// The inspector's sections, each of which folds away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Panel {
    Attachments,
    Status,
    Tags,
    Todo,
    Parent,
    Links,
    Backlinks,
    History,
}

impl Panel {
    /// The section's name in ids, as saved: `attachments`, `todo`, …
    pub fn key(self) -> &'static str {
        match self {
            Panel::Attachments => "attachments",
            Panel::Status => "status",
            Panel::Tags => "tags",
            Panel::Todo => "todo",
            Panel::Parent => "parent",
            Panel::Links => "links",
            Panel::Backlinks => "backlinks",
            Panel::History => "history",
        }
    }
}

/// How the window was laid out, kept between runs: by the desktop app in
/// the vault's `.kb/cache/`, by the browser in its local storage.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Layout {
    pub sidebar: bool,
    pub inspector: bool,
    pub sidebar_width: f32,
    pub folded: BTreeSet<Section>,
    pub table: bool,
    pub outline: bool,
    pub outline_folded: BTreeSet<String>,
    pub sort: Sort,
    pub panel_folded: BTreeSet<Panel>,
    pub seen: BTreeMap<String, jiff::Timestamp>,
}

/// How the board and the table order notes, newest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    /// By when the note last changed.
    #[default]
    Updated,
    /// By the day it was made.
    Created,
    /// By the day it's due, soonest first; notes with none come last.
    Due,
}

impl Sort {
    /// Orders `notes` newest first, by title where they tie.
    pub fn apply(self, notes: &mut [&NoteRow]) {
        notes.sort_by(|a, b| {
            let by = match self {
                Sort::Updated => b.updated.cmp(&a.updated),
                Sort::Created => b
                    .summary
                    .created
                    .cmp(&a.summary.created)
                    .then_with(|| b.updated.cmp(&a.updated)),
                Sort::Due => match (a.summary.due, b.summary.due) {
                    (Some(a), Some(b)) => a.cmp(&b),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => b.updated.cmp(&a.updated),
                },
            };
            by.then_with(|| a.summary.title.cmp(&b.summary.title))
        });
    }
}

/// The statuses outside the archive: the board's columns. Archived notes
/// show only in the archive's own list.
pub const SHOWN: [Status; 5] = [
    Status::Todo,
    Status::Active,
    Status::Shelved,
    Status::Blocked,
    Status::Done,
];

impl Default for Layout {
    fn default() -> Layout {
        Layout {
            sidebar: true,
            inspector: true,
            sidebar_width: SIDEBAR_WIDTH,
            folded: BTreeSet::new(),
            table: false,
            outline: false,
            outline_folded: BTreeSet::new(),
            sort: Sort::Updated,
            panel_folded: BTreeSet::new(),
            seen: BTreeMap::new(),
        }
    }
}

/// A row of the sidebar's note tree, as it shows now.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeRow<'a> {
    pub node: &'a TreeNode,
    /// 1 for a note at the top of the tree.
    pub level: usize,
    /// It shows its children.
    pub open: bool,
    pub parent: Option<&'a str>,
    /// Its title has every word of the filter; false for a row that shows
    /// only because a note under it matched.
    pub matched: bool,
}

impl TreeRow<'_> {
    pub fn id(&self) -> &str {
        &self.node.note.id
    }

    pub fn has_children(&self) -> bool {
        !self.node.children.is_empty()
    }
}

/// The filter's words, lowercased.
pub fn filter_words(filter: &str) -> Vec<String> {
    filter.split_whitespace().map(str::to_lowercase).collect()
}

/// The title has every one of the words.
pub fn matches_words(title: &str, words: &[String]) -> bool {
    let title = title.to_lowercase();
    words.iter().all(|w| title.contains(w.as_str()))
}

/// The rows the sidebar's tree shows, top to bottom. With a filter, the
/// notes whose titles match and the notes above them, opened to show them.
pub fn tree_rows(state: &State) -> Vec<TreeRow<'_>> {
    let Some(library) = &state.library else {
        return Vec::new();
    };
    let words = filter_words(&state.filter);
    if words.is_empty() && state.folded.contains(&Section::Notes) {
        return Vec::new();
    }
    fn shows(node: &TreeNode, words: &[String]) -> bool {
        matches_words(&node.note.title, words) || node.children.iter().any(|c| shows(c, words))
    }
    fn walk<'a>(
        nodes: &'a [TreeNode],
        level: usize,
        parent: Option<&'a str>,
        state: &State,
        words: &[String],
        rows: &mut Vec<TreeRow<'a>>,
    ) {
        for node in nodes {
            if !words.is_empty() && !shows(node, words) {
                continue;
            }
            let open = if words.is_empty() {
                !node.children.is_empty() && state.expanded.contains(&node.note.id)
            } else {
                node.children.iter().any(|c| shows(c, words))
            };
            rows.push(TreeRow {
                node,
                level,
                open,
                parent,
                matched: words.is_empty() || matches_words(&node.note.title, words),
            });
            if open {
                walk(&node.children, level + 1, Some(&node.note.id), state, words, rows);
            }
        }
    }
    let mut rows = Vec::new();
    walk(&library.tree, 1, None, state, &words, &mut rows);
    rows
}

/// Where an attached image's bytes are kept: the note, the name and the
/// size, so a replaced file is read again.
pub fn image_key(note: &str, file: &kb_core::Attachment) -> String {
    format!("{note}/{}/{}", file.name, file.size)
}

impl Default for State {
    fn default() -> State {
        State {
            library: None,
            route: Route::Note,
            scope: Scope::All,
            selected: None,
            detail: None,
            expanded: BTreeSet::new(),
            sidebar: true,
            inspector: true,
            sidebar_width: SIDEBAR_WIDTH,
            folded: BTreeSet::new(),
            filter: String::new(),
            cursor: None,
            palette: None,
            error: None,
            notice: None,
            can_install_skills: false,
            can_set_memory: false,
            memory: None,
            load_failed: false,
            table: false,
            outline: false,
            outline_folded: BTreeSet::new(),
            sort: Sort::Updated,
            opening: None,
            history: None,
            review: None,
            edits: BTreeMap::new(),
            graph: GraphView::default(),
            comments: CommentsView::default(),
            mode: NoteMode::Rendered,
            panel_folded: BTreeSet::new(),
            seen: BTreeMap::new(),
            attachment: None,
            split: BTreeSet::new(),
            images: BTreeMap::new(),
            attaching: Vec::new(),
            redo: Vec::new(),
        }
    }
}

impl State {
    /// Takes the whole file just written for `note` as the open note's text
    /// at once, so a tick or a block edit made before the reload edits
    /// this text and doesn't write back the text before it.
    fn wrote(&mut self, note: &str, text: &str) {
        let Some(detail) = self.detail.as_mut().filter(|d| d.view.note.id == note) else {
            return;
        };
        if let Ok(parsed) = kb_core::Note::parse(text) {
            detail.view.body = parsed.body().to_string();
            detail.source = text.to_string();
        }
    }

    /// The open note and its edit tree, when the undo keys walk the tree:
    /// after an edit in the app, or a step through the tree.
    pub fn walking(&self) -> Option<(String, &crate::edits::EditTree)> {
        let id = self.open_detail()?.view.note.id.clone();
        let tree = self.edits.get(&id).filter(|t| t.active)?;
        Some((id, tree))
    }

    /// The parts of the layout kept between runs.
    pub fn layout(&self) -> Layout {
        Layout {
            sidebar: self.sidebar,
            inspector: self.inspector,
            sidebar_width: self.sidebar_width,
            folded: self.folded.clone(),
            table: self.table,
            outline: self.outline,
            outline_folded: self.outline_folded.clone(),
            sort: self.sort,
            panel_folded: self.panel_folded.clone(),
            seen: self.seen.clone(),
        }
    }

    /// The state with a kept layout put back.
    pub fn with_layout(mut self, layout: Layout) -> State {
        self.sidebar = layout.sidebar;
        self.inspector = layout.inspector;
        self.sidebar_width = if layout.sidebar_width.is_finite() {
            layout.sidebar_width.clamp(SIDEBAR_MIN, SIDEBAR_MAX)
        } else {
            SIDEBAR_WIDTH
        };
        self.folded = layout.folded;
        self.table = layout.table;
        self.outline = layout.outline;
        self.outline_folded = layout.outline_folded;
        self.sort = layout.sort;
        self.panel_folded = layout.panel_folded;
        self.seen = layout.seen;
        self
    }

    /// The agent's change to mark on a note's row: none once you've opened
    /// the note since, or while it's open.
    pub fn agent_mark<'a>(&self, note: &'a NoteRow) -> Option<&'a kb_core::screens::AgentChange> {
        let change = note.agent_change.as_ref()?;
        let id = &note.summary.id;
        let seen = self.selected.as_ref() == Some(id) || self.seen.get(id).is_some_and(|at| *at >= change.at);
        (!seen).then_some(change)
    }

    /// How many changes agents made to a note since you last opened it, or
    /// 0 when it has none to show.
    pub fn agent_edits(&self, note: &NoteRow) -> usize {
        self.agent_mark(note)
            .map_or(0, |change| change.since(self.seen.get(&note.summary.id).copied()))
    }

    /// Notes that the open note's agent change is seen, and forgets notes
    /// with no change left to mark. True when that changed what's kept.
    fn see(&mut self) -> bool {
        let Some(library) = &self.library else {
            return false;
        };
        let before = self.seen.len();
        self.seen
            .retain(|id, _| library.note(id).is_some_and(|n| n.agent_change.is_some()));
        let mut changed = self.seen.len() != before;
        if let Some(change) = self.selected_row().and_then(|n| n.agent_change.clone()) {
            let id = self.selected.clone().unwrap_or_default();
            if self.seen.get(&id).is_none_or(|at| *at < change.at) {
                self.seen.insert(id, change.at);
                changed = true;
            }
        }
        changed
    }

    /// The tree row the keyboard works on: the one it moved to, or the open
    /// note's.
    pub fn cursor_or_selected(&self) -> Option<&str> {
        self.cursor.as_deref().or(self.selected.as_deref())
    }

    /// The open note is archived, so it shows rendered and nothing in the
    /// window changes it until it's unarchived.
    pub fn read_only(&self) -> bool {
        self.selected_row()
            .is_some_and(|row| row.summary.status == Status::Archived)
    }

    /// How the open note shows now: always rendered while it's archived.
    pub fn note_mode(&self) -> NoteMode {
        if self.read_only() {
            NoteMode::Rendered
        } else {
            self.mode
        }
    }

    /// The open note shows as its markdown source.
    pub fn source(&self) -> bool {
        self.note_mode() == NoteMode::Source
    }

    pub fn selected_row(&self) -> Option<&NoteRow> {
        let id = self.selected.as_deref()?;
        self.library.as_ref()?.note(id)
    }

    /// The open note's detail, if it's the selected note's.
    pub fn open_detail(&self) -> Option<&Detail> {
        self.detail
            .as_ref()
            .filter(|d| Some(&d.view.note.id) == self.selected.as_ref())
    }

    pub fn count(&self, scope: &Scope) -> usize {
        self.library
            .as_ref()
            .map_or(0, |l| l.notes.iter().filter(|n| scope.includes(n)).count())
    }
}

#[derive(Debug, Clone, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "each action is moved once, into the reducer; boxing the loaded library and note buys nothing"
)]
pub enum Action {
    /// Read the library (on start, and after any change).
    Load,
    Loaded(Result<Library, String>),
    /// Files changed outside the app.
    VaultChanged,
    Select(String),
    /// Open a note by its title, once the library has it.
    Open(String),
    /// Open the note a wikilink names.
    Follow(String),
    DetailLoaded(String, Result<Detail, String>),
    ToggleExpanded(String),
    ToggleSidebar,
    ToggleInspector,
    /// Folds a section of the sidebar away, or opens it.
    FoldSection(Section),
    /// Narrows the sidebar's notes to those whose titles have these words.
    FilterNotes(String),
    /// Moves the keyboard down the sidebar's tree by rows (up when
    /// negative), stopping at either end.
    MoveCursor(isize),
    /// Opens the tree row under the keyboard (true) or closes it, or moves
    /// to its first child or its parent when there's nothing to open or
    /// close.
    FoldCursor(bool),
    /// Opens the note under the keyboard.
    OpenCursor,
    /// Sets the sidebar's width, kept within its range.
    ResizeSidebar(f32),
    ShowScope(Scope),
    ShowNote,
    SetStatus(String, Status),
    /// Sets the day a note is due, or with none takes it away.
    SetDue(String, Option<jiff::civil::Date>),
    /// Puts a note under another, or at the top level with `None`: a note
    /// dragged onto a row of the sidebar's tree. A note can't go under
    /// itself or one of its own children, and dropping it where it already
    /// is changes nothing.
    MoveNote {
        note: String,
        parent: Option<String>,
    },
    /// Ticks or unticks the task on a body line (0-based).
    ToggleTask(String, usize),
    /// A block of the open note edited in place: the markdown at `range`
    /// of its body, which read `original`, becomes `text`. An empty range at
    /// the body's end adds `text` as a new paragraph.
    EditBlock {
        note: String,
        range: std::ops::Range<usize>,
        original: String,
        text: String,
    },
    Apply(Op),
    /// Writes one after another, stopping at the first that fails.
    ApplyAll(Vec<Op>),
    Applied(Result<(), String>),
    /// Undoes this person's last change to the vault that isn't undone yet.
    UndoChange,
    /// Puts back the change the last undo took out.
    RedoChange,
    /// Goes back to one of a note's edits this session: its text becomes
    /// the note's newest version.
    JumpToEdit {
        note: String,
        node: usize,
    },
    /// An undo made this commit, which a redo can revert.
    ChangeUndone(Result<String, String>),
    /// A redo went through, or didn't.
    ChangeRedone(Result<(), String>),
    /// Shows or hides the comments panel.
    ToggleComments,
    /// Lists resolved threads (true) or open ones.
    ShowResolved(bool),
    PickThread(Option<String>),
    /// Starts a comment on a passage of the open note.
    StartComment(String),
    CancelComment,
    /// Posts the started comment.
    PostComment(String),
    ReplyTo {
        thread: String,
        body: String,
    },
    ResolveThread {
        thread: String,
        resolved: bool,
    },
    /// Shows the open note as its source, or rendered.
    SetMode(NoteMode),
    /// Fold or open one of the inspector's sections.
    FoldPanel(Panel),
    /// Saves the source of a note, as the whole file.
    SaveSource {
        note: String,
        text: String,
    },
    OpenPalette,
    /// Opens the palette to make a note in a status.
    NewNote(Status),
    /// Opens the palette to pick the open note's parent or a note to link to.
    PickNote(Pick),
    ClosePalette,
    SetTable(bool),
    /// Shows the board as the outline, or not.
    SetOutline(bool),
    /// Folds or unfolds an item in the outline, by note id.
    FoldItem(String),
    /// Orders the board and the table by when notes changed or were made.
    SetSort(Sort),
    PaletteQuery(String),
    /// Moves the palette's selection by rows, wrapping round at either end.
    PaletteMove(isize),
    /// Selects the palette's row at an index, or its last row past the end.
    PaletteSelect(usize),
    /// Moves the palette's selection by pages of [`PALETTE_ROWS`], stopping
    /// at either end.
    PalettePage(isize),
    PaletteRun,
    PalettePick(usize),
    PaletteHits(String, Vec<SearchHit>),
    DismissError,
    SkillsInstalled(Result<String, String>),
    /// Shows the open note's history, at a commit or its newest version.
    ShowHistory(Option<String>),
    RevisionsLoaded(String, Result<Vec<Revision>, String>),
    FilterHistory(HistoryFilter),
    SelectVersion(String),
    VersionLoaded(String, Result<Version, String>),
    SetDiffMode(DiffMode),
    /// Puts the note back as it was at the selected version.
    RestoreVersion,
    /// Reverts the selected version's change, keeping later ones.
    UndoVersion,
    /// Shows the graph, with the open note picked.
    ShowGraph,
    SetGraphScope(GraphScope),
    FilterGraphStatus(Option<Status>),
    /// Adds a type to the graph's filter, or takes it off.
    ToggleGraphKind(String),
    /// Shows every type again.
    ClearGraphKinds,
    FilterGraphTag(Option<String>),
    SetGraphDepth(usize),
    ToggleTreeLines,
    /// Picks a note on the graph, or none.
    SelectNode(Option<String>),
    /// Shows the graph around a note.
    LocalGraph(String),
    /// Drags the graph by this many screen pixels.
    PanGraph(f32, f32),
    /// Zooms the graph by this factor.
    ZoomGraph(f32),
    /// Picks an attached file of the open note, or none.
    PickAttachment(Option<String>),
    /// Shows an attached diff side by side (true) or unified.
    SplitDiff(String, bool),
    /// Attaches files, by name and bytes, to a note.
    Attach {
        note: String,
        files: Vec<(String, Vec<u8>)>,
    },
    /// Removes an attached file from a note.
    Detach {
        note: String,
        name: String,
    },
    ImageLoaded(String, Result<Vec<u8>, String>),
    /// Opens an attachment of the open note as a diff on its own screen.
    ShowDiff(String),
    /// Fetches the open pull request's diff again.
    RefreshDiff,
    DiffLoaded {
        note: String,
        name: String,
        diff: Result<kb_core::attachments::code::AttachmentDiff, String>,
    },
    /// Shows the open diff side by side (true) or unified.
    SplitReview(bool),
    /// Starts a comment on lines of the open diff.
    StartCodeComment(kb_core::CodeAnchor),
    /// Opens the Memory sheet, asking first whether to turn history on
    /// (true) for the open vault.
    OpenMemory(bool),
    CloseMemory,
    MemoryLoaded(Result<Setup, String>),
    /// Shows another vault's switches, by its place.
    ShowMemoryOf(String),
    OpenMemoryMenu(Option<MemoryMenu>),
    /// Changes how memory is set up. Turning history on asks first.
    ChangeMemory(SetupChange),
    /// Yes or no to turning history on.
    AnswerMemory(bool),
}

/// What the palette can do besides opening a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Makes a note with this title.
    Create(String),
    SetStatus(Status),
    Open(Scope),
    ShowBoard,
    ShowGraph,
    ShowHistory,
    ShowComments,
    ToggleSource,
    SetMode(NoteMode),
    ToggleSidebar,
    ToggleInspector,
    /// Opens the palette's note picker.
    Pick(Pick),
    /// Puts the open note under this one, or at the top level.
    MoveUnder(Option<String>),
    /// Links the open note to this one.
    LinkTo {
        to: String,
        label: Option<String>,
    },
    /// Attaches a web link to the open note.
    AttachUrl(String),
    /// Installs kb for the coding agents on this computer.
    InstallSkills,
    /// Opens the Memory sheet.
    Memory,
    /// Turns a part of memory on or off for the open vault.
    Switch(Layer, bool),
    /// Compacts the text selected in the open note into a pill where it
    /// is. The window runs it, since it knows the selection.
    CompactSelection,
    /// Turns to-do lists on or off for every vault on this computer.
    SetTodos(bool),
    /// Sets the open note's due date, or with none takes it away.
    SetDue(Option<jiff::civil::Date>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemKind {
    Command(Command),
    Note(String),
}

/// One row of the palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: ItemKind,
    pub label: String,
    pub detail: String,
    pub shortcut: &'static str,
}

pub fn status_label(status: Status) -> &'static str {
    match status {
        Status::Todo => "Todo",
        Status::Active => "Active",
        Status::Shelved => "Shelved",
        Status::Blocked => "Blocked",
        Status::Done => "Done",
        Status::Archived => "Archived",
    }
}

/// How many rows the palette shows at once, and how far Page Up and Page
/// Down move.
pub const PALETTE_ROWS: usize = 8;

/// How many rows the palette lists at most; the rest are a scroll away.
pub const PALETTE_LIMIT: usize = 50;

/// The palette's rows for its query: commands after `>`, tags after `#`,
/// notes otherwise, [`PALETTE_LIMIT`] at most.
pub fn palette_items(state: &State) -> Vec<Item> {
    let mut items = all_items(state);
    items.truncate(PALETTE_LIMIT);
    items
}

fn all_items(state: &State) -> Vec<Item> {
    let Some(palette) = &state.palette else {
        return Vec::new();
    };
    let query = palette.query.trim_start();
    if let Some(pick) = palette.pick {
        return picks(state, pick, query);
    }
    if let Some(rest) = query.strip_prefix('>') {
        return commands(state, rest);
    }
    let Some(library) = &state.library else {
        return Vec::new();
    };
    if let Some(tag) = query.strip_prefix('#') {
        return tags(library, tag);
    }
    let mut items = notes(library, query, &palette.hits);
    let title = query.trim();
    if !title.is_empty() && library.by_title(title).is_none() {
        let create = Item {
            kind: ItemKind::Command(Command::Create(title.to_string())),
            label: format!("New note: {title}"),
            detail: format!("in {}", status_label(palette.status.unwrap_or(Status::Todo))),
            shortcut: "",
        };
        // Opened from a board column, making a note is the point. Either
        // way it stays in the list, however many notes match.
        items.truncate(PALETTE_LIMIT - 1);
        if palette.status.is_some() {
            items.insert(0, create)
        } else {
            items.push(create)
        }
    }
    items
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// How many of the query's words start a word of `text`.
fn score(query: &[String], text: &str) -> usize {
    let haystack = words(text);
    query
        .iter()
        .filter(|q| haystack.iter().any(|w| w.starts_with(q.as_str())))
        .count()
}

fn commands(state: &State, query: &str) -> Vec<Item> {
    let has_note = state.selected.is_some();
    let mut all: Vec<(Item, &str)> = Vec::new();
    for status in Status::ALL {
        let label = status_label(status);
        if has_note {
            all.push((
                Item {
                    kind: ItemKind::Command(Command::SetStatus(status)),
                    label: format!("Set status: {label}"),
                    detail: "this note".into(),
                    shortcut: match status {
                        Status::Shelved => "⌘⇧S",
                        _ => "",
                    },
                },
                "status",
            ));
        }
    }
    for status in Status::ALL {
        let scope = Scope::Status(status);
        let count = state.count(&scope);
        all.push((
            Item {
                kind: ItemKind::Command(Command::Open(scope)),
                label: format!("Open: {} items", status_label(status)),
                detail: format!("{count} note{}", if count == 1 { "" } else { "s" }),
                shortcut: "",
            },
            "status board filter",
        ));
    }
    all.push((
        Item {
            kind: ItemKind::Command(Command::ShowBoard),
            label: "Show board".into(),
            detail: String::new(),
            shortcut: "⌘⇧B",
        },
        "kanban status",
    ));
    all.push((
        Item {
            kind: ItemKind::Command(Command::ShowGraph),
            label: "Show graph".into(),
            detail: String::new(),
            shortcut: "⌘G",
        },
        "links map connections network",
    ));
    if has_note {
        all.push((
            Item {
                kind: ItemKind::Command(Command::ShowHistory),
                label: "Show history".into(),
                detail: "this note".into(),
                shortcut: "⌘Y",
            },
            "versions changes diff restore undo",
        ));
        all.push((
            Item {
                kind: ItemKind::Command(Command::ShowComments),
                label: "Show comments".into(),
                detail: "this note".into(),
                shortcut: "⌘⇧M",
            },
            "threads replies discuss review resolve",
        ));
        all.push((
            Item {
                kind: ItemKind::Command(Command::Pick(Pick::Parent)),
                label: "Move under…".into(),
                detail: "this note".into(),
                shortcut: "",
            },
            "parent tree folder move nest",
        ));
        all.push((
            Item {
                kind: ItemKind::Command(Command::Pick(Pick::Link)),
                label: "Link to…".into(),
                detail: "this note".into(),
                shortcut: "",
            },
            "link connect relate edge blocked depends label graph",
        ));
        if !state.read_only() {
            all.push((
                Item {
                    kind: ItemKind::Command(Command::Pick(Pick::Due)),
                    label: "Set due date…".into(),
                    detail: "this note".into(),
                    shortcut: "",
                },
                "due date deadline when by day schedule calendar",
            ));
            if state.selected_row().is_some_and(|n| n.summary.due.is_some()) {
                all.push((
                    Item {
                        kind: ItemKind::Command(Command::SetDue(None)),
                        label: "Clear due date".into(),
                        detail: "this note".into(),
                        shortcut: "",
                    },
                    "due date deadline remove clear none",
                ));
            }
        }
        all.push((
            Item {
                kind: ItemKind::Command(Command::Pick(Pick::Url)),
                label: "Attach URL…".into(),
                detail: "this note".into(),
                shortcut: "",
            },
            "attach url link web pull request pr issue github address",
        ));
        if !state.read_only() {
            all.push((
                Item {
                    kind: ItemKind::Command(Command::CompactSelection),
                    label: "Compact selection".into(),
                    detail: "this note".into(),
                    shortcut: "⌘⇧K",
                },
                "compact compress fold collapse hide pill selection highlighted text",
            ));
        }
        let now = state.note_mode();
        for mode in NoteMode::ALL.into_iter().filter(|m| *m != now) {
            all.push((
                Item {
                    kind: ItemKind::Command(Command::SetMode(mode)),
                    label: format!("Show {}", mode.label().to_lowercase()),
                    detail: "this note".into(),
                    shortcut: now.shortcut_to(mode),
                },
                "markdown source raw text frontmatter edit write rendered preview mode",
            ));
        }
    }
    all.push((
        Item {
            kind: ItemKind::Command(Command::ToggleSidebar),
            label: "Toggle sidebar".into(),
            detail: String::new(),
            shortcut: "⌘B",
        },
        "hide show library",
    ));
    all.push((
        Item {
            kind: ItemKind::Command(Command::ToggleInspector),
            label: "Toggle inspector".into(),
            detail: String::new(),
            shortcut: "⌘I",
        },
        "hide show details",
    ));
    if let Some(library) = &state.library {
        let on = library.settings.todos;
        all.push((
            Item {
                kind: ItemKind::Command(Command::SetTodos(!on)),
                label: if on {
                    "Turn off to-do lists"
                } else {
                    "Turn on to-do lists"
                }
                .into(),
                detail: "every vault on this computer".into(),
                shortcut: "",
            },
            "todo to-do checklist checkbox tasks disable enable hide show switch setting",
        ));
    }
    if state.can_set_memory {
        all.extend(memory_commands(state));
    }
    if state.can_install_skills {
        all.push((
            Item {
                kind: ItemKind::Command(Command::InstallSkills),
                label: "Install agent skills".into(),
                detail: "Claude Code, Codex, Copilot, Antigravity".into(),
                shortcut: "",
            },
            "skills plugin agents claude codex copilot antigravity gemini ai install update",
        ));
    }
    let query = words(query);
    if query.is_empty() {
        return all.into_iter().map(|(item, _)| item).collect();
    }
    let mut scored: Vec<(usize, usize, Item)> = all
        .into_iter()
        .enumerate()
        .map(|(order, (item, keywords))| (score(&query, &format!("{} {keywords}", item.label)), order, item))
        .filter(|(score, _, _)| *score > 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, item)| item).collect()
}

/// What the palette offers for memory: its sheet, and the open vault's
/// switches.
fn memory_commands(state: &State) -> Vec<(Item, &'static str)> {
    let item = |command, label: String, detail: String, shortcut| Item {
        kind: ItemKind::Command(command),
        label,
        detail,
        shortcut,
    };
    let mut out = vec![(
        item(
            Command::Memory,
            "Memory settings…".into(),
            "Lessons, history, vaults and agents".into(),
            "",
        ),
        "memory settings remember recall agents lessons history speak vault",
    )];
    if let Some(library) = &state.library {
        for (layer, on) in [
            (Layer::Lessons, library.settings.memory),
            (Layer::History, library.settings.history),
        ] {
            out.push((
                item(
                    Command::Switch(layer, !on),
                    format!("Turn {} {layer}", if on { "off" } else { "on" }),
                    format!("in {}", library.name),
                    if on { "on" } else { "off" },
                ),
                "memory remember recall agents enable disable switch setting",
            ));
        }
    }
    out.push((
        item(
            Command::Memory,
            "Choose where agents save…".into(),
            "a vault for each folder".into(),
            "",
        ),
        "memory save vault folder agents",
    ));
    out
}

/// A typed link's label and the note it names: `blocked by: Sync` is
/// the label "blocked by" and the query "Sync".
pub fn split_label(query: &str) -> (Option<String>, &str) {
    match query.split_once(':') {
        Some((label, rest)) if !label.trim().is_empty() => (Some(label.trim().to_string()), rest.trim_start()),
        _ => (None, query.trim_start()),
    }
}

/// The notes under `id` in the tree, at any depth.
fn descendants(tree: &[TreeNode], id: &str) -> Vec<String> {
    fn all(nodes: &[TreeNode], out: &mut Vec<String>) {
        for node in nodes {
            out.push(node.note.id.clone());
            all(&node.children, out);
        }
    }
    fn find<'a>(nodes: &'a [TreeNode], id: &str) -> Option<&'a TreeNode> {
        nodes.iter().find_map(|n| {
            if n.note.id == id {
                Some(n)
            } else {
                find(&n.children, id)
            }
        })
    }
    let mut out = Vec::new();
    if let Some(node) = find(tree, id) {
        all(&node.children, &mut out);
    }
    out
}

/// Whether `note` can go under `parent` (the top level for `None`): not
/// under itself or anything under it, and not where it already is.
pub fn can_move_under(library: &Library, note: &str, parent: Option<&str>) -> bool {
    if library.parents.get(note).map(String::as_str) == parent {
        return false;
    }
    match parent {
        None => true,
        Some(parent) => parent != note && !descendants(&library.tree, note).iter().any(|d| d == parent),
    }
}

/// The palette's rows while it picks the open note's due date: what was
/// typed, read as a date, or with nothing typed a few days to pick from.
fn due_picks(state: &State, query: &str) -> Vec<Item> {
    let today = kb_core::clock::zoned_now().date();
    let has = state.selected_row().and_then(|n| n.summary.due);
    let item = |date: jiff::civil::Date, label: String| Item {
        detail: if has == Some(date) {
            "its due date now".into()
        } else {
            date.strftime("%a, %b %-d, %Y").to_string()
        },
        kind: ItemKind::Command(Command::SetDue(Some(date))),
        label,
        shortcut: "",
    };
    let query = query.trim();
    let mut items = Vec::new();
    if query.is_empty() {
        for (text, label) in [
            ("today", "Today"),
            ("tomorrow", "Tomorrow"),
            ("mon", "Next Monday"),
            ("+1w", "In a week"),
            ("+2w", "In two weeks"),
        ] {
            if let Ok(date) = kb_core::due::parse(text, today) {
                items.push(item(date, label.into()));
            }
        }
    } else if let Ok(date) = kb_core::due::parse(query, today) {
        items.push(item(date, kb_core::due::describe(date, today)));
    }
    if has.is_some() {
        items.push(Item {
            kind: ItemKind::Command(Command::SetDue(None)),
            label: "Clear due date".into(),
            detail: "no due date".into(),
            shortcut: "",
        });
    }
    items
}

/// The palette's rows while it picks a note for the open one.
fn picks(state: &State, pick: Pick, query: &str) -> Vec<Item> {
    let (Some(library), Some(open)) = (&state.library, state.selected.as_deref()) else {
        return Vec::new();
    };
    let (label, query) = match pick {
        Pick::Parent => (None, query),
        Pick::Link => split_label(query),
        Pick::Url => {
            return match kb_core::attachments::check_url(query) {
                Ok(url) => {
                    let info = kb_core::LinkInfo::of(url);
                    vec![Item {
                        kind: ItemKind::Command(Command::AttachUrl(url.to_string())),
                        label: info.label,
                        detail: info.detail,
                        shortcut: "",
                    }]
                }
                Err(_) => Vec::new(),
            };
        }
        Pick::Due => return due_picks(state, query),
    };
    let hits = state.palette.as_ref().map_or(&[][..], |p| &p.hits[..]);
    let hits: Vec<SearchHit> = if label.is_some() { Vec::new() } else { hits.to_vec() };
    let mut skip = descendants(&library.tree, open);
    skip.push(open.to_string());
    let parent = library.parents.get(open);
    let mut items: Vec<Item> = notes(library, query, &hits)
        .into_iter()
        .filter_map(|item| {
            let ItemKind::Note(id) = &item.kind else { return None };
            match pick {
                Pick::Parent if skip.contains(id) => None,
                Pick::Parent => Some(Item {
                    detail: if parent == Some(id) {
                        "its parent now".into()
                    } else {
                        item.detail.clone()
                    },
                    kind: ItemKind::Command(Command::MoveUnder(Some(id.clone()))),
                    ..item
                }),
                Pick::Url | Pick::Due => None,
                Pick::Link if id == open => None,
                Pick::Link => Some(Item {
                    detail: match &label {
                        Some(label) => format!("as “{label}”"),
                        None => item.detail.clone(),
                    },
                    kind: ItemKind::Command(Command::LinkTo {
                        to: id.clone(),
                        label: label.clone(),
                    }),
                    ..item
                }),
            }
        })
        .collect();
    if pick == Pick::Parent
        && parent.is_some()
        && score(&words(query), "top level no parent none") == words(query).len()
    {
        items.insert(
            0,
            Item {
                kind: ItemKind::Command(Command::MoveUnder(None)),
                label: "Top level".into(),
                detail: "no parent".into(),
                shortcut: "",
            },
        );
    }
    items
}

fn tags(library: &Library, query: &str) -> Vec<Item> {
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    for note in &library.notes {
        for tag in &note.summary.tags {
            *counts.entry(tag.to_lowercase()).or_default() += 1;
        }
    }
    let query = query.trim().to_lowercase();
    counts
        .into_iter()
        .filter(|(tag, _)| tag.contains(&query))
        .map(|(tag, n)| Item {
            label: format!("#{tag}"),
            detail: format!("{n} note{}", if n == 1 { "" } else { "s" }),
            kind: ItemKind::Command(Command::Open(Scope::Tag(tag))),
            shortcut: "",
        })
        .collect()
}

fn notes(library: &Library, query: &str, hits: &[SearchHit]) -> Vec<Item> {
    let terms = words(query);
    let item = |note: &NoteRow, detail: String| Item {
        kind: ItemKind::Note(note.summary.id.clone()),
        label: note.summary.title.clone(),
        detail,
        shortcut: "",
    };
    let path = |note: &NoteRow| note.summary.path.trim_end_matches(".md").to_string();
    let live = |note: &&NoteRow| note.summary.status != Status::Archived;
    if terms.is_empty() {
        let mut recent: Vec<&NoteRow> = library.notes.iter().filter(live).collect();
        recent.sort_by_key(|n| std::cmp::Reverse(n.updated));
        return recent.into_iter().map(|n| item(n, path(n))).collect();
    }
    // Titles first, as the person types; full-text matches follow.
    let mut by_title: Vec<(usize, &NoteRow)> = library
        .notes
        .iter()
        .filter(live)
        .map(|n| (score(&terms, &n.summary.title), n))
        .filter(|(s, _)| *s == terms.len())
        .collect();
    by_title.sort_by_key(|a| a.1.summary.title.len());
    let mut items: Vec<Item> = by_title.into_iter().map(|(_, n)| item(n, path(n))).collect();
    for hit in hits {
        if items.iter().any(|i| i.kind == ItemKind::Note(hit.note.id.clone())) {
            continue;
        }
        if let Some(note) = library.note(&hit.note.id).filter(live) {
            items.push(item(note, hit.snippet.clone().unwrap_or_else(|| path(note))));
        }
    }
    items
}

/// Waits a while, on whatever clock the window runs.
pub type Pause = Arc<dyn Fn(std::time::Duration) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// How long the palette waits after the last key before it searches the
/// notes' text, so a word typed quickly is one search, not one a letter.
pub const SEARCH_PAUSE: std::time::Duration = std::time::Duration::from_millis(120);

/// The reducer, with the backend its effects call.
pub struct App {
    backend: Arc<dyn Backend>,
    pause: Option<Pause>,
}

impl App {
    pub fn new(backend: Arc<dyn Backend>) -> App {
        App { backend, pause: None }
    }

    /// Waits [`SEARCH_PAUSE`] on `pause` before each search of the notes'
    /// text. Without it, each change searches at once.
    pub fn with_pause(self, pause: Pause) -> App {
        App {
            pause: Some(pause),
            ..self
        }
    }

    fn load(&self) -> Effect<Action> {
        let backend = self.backend.clone();
        Effect::future(async move { Action::Loaded(backend.library().await) }).cancellable("load", true)
    }

    /// Keeps the layout for next time, once it has stopped changing.
    fn keep(&self, state: &State) -> Effect<Action> {
        let backend = self.backend.clone();
        let layout = state.layout();
        let pause = self.pause.clone();
        Effect::run(move |_| async move {
            if let Some(pause) = pause {
                pause(LAYOUT_PAUSE).await;
            }
            // Losing the layout costs nothing that matters, so a failed
            // write isn't worth an error over the note.
            let _ = backend.keep_layout(layout).await;
        })
        .cancellable("layout", true)
    }

    fn fetch(&self, id: String) -> Effect<Action> {
        let backend = self.backend.clone();
        Effect::future(async move {
            let detail = backend.detail(id.clone()).await;
            Action::DetailLoaded(id, detail)
        })
        .cancellable("detail", true)
    }

    fn revisions(&self, note: String) -> Effect<Action> {
        let backend = self.backend.clone();
        Effect::future(async move {
            let revisions = backend.revisions(note.clone()).await;
            Action::RevisionsLoaded(note, revisions)
        })
        .cancellable("revisions", true)
    }

    fn version(&self, note: String, commit: String) -> Effect<Action> {
        let backend = self.backend.clone();
        Effect::future(async move {
            let version = backend.version(note.clone(), commit).await;
            Action::VersionLoaded(note, version)
        })
        .cancellable("version", true)
    }

    fn attachment_diff(&self, note: String, name: String, refresh: bool) -> Effect<Action> {
        let backend = self.backend.clone();
        Effect::future(async move {
            let diff = backend.attachment_diff(note.clone(), name.clone(), refresh).await;
            Action::DiffLoaded { note, name, diff }
        })
        .cancellable("attachment-diff", true)
    }

    /// Selects the newest listed version if the selected one isn't listed.
    fn keep_listed(&self, state: &mut State) -> Effect<Action> {
        let me = state.library.as_ref().map(|l| l.actor.clone()).unwrap_or_default();
        let Some(history) = &mut state.history else {
            return Effect::none();
        };
        let listed = history
            .selected
            .as_ref()
            .is_some_and(|id| history.visible(&me).any(|r| &r.commit.id == id));
        if listed {
            return Effect::none();
        }
        let first = history.visible(&me).next().map(|r| r.commit.id.clone());
        match first {
            Some(id) => {
                history.selected = Some(id.clone());
                self.version(history.note.clone(), id)
            }
            None => {
                history.selected = None;
                history.version = None;
                Effect::none()
            }
        }
    }

    fn select(&self, state: &mut State, id: String) -> Effect<Action> {
        state.route = Route::Note;
        reveal(state, &id);
        state.cursor = None;
        let changed = state.selected.as_ref() != Some(&id);
        if changed {
            state.comments.picked = None;
            state.comments.quote = None;
            state.comments.code = None;
        }
        state.selected = Some(id.clone());
        let fetch = if changed || state.open_detail().is_none() {
            self.fetch(id)
        } else {
            Effect::none()
        };
        if state.see() {
            Effect::merge(vec![fetch, self.keep(state)])
        } else {
            fetch
        }
    }

    fn run(&self, state: &mut State, item: Item) -> Effect<Action> {
        let palette = state.palette.take();
        match item.kind {
            ItemKind::Note(id) => self.select(state, id),
            ItemKind::Command(Command::Create(title)) => {
                let status = palette.and_then(|p| p.status);
                state.opening = Some(title.clone());
                let op = Op::Create {
                    due: None,
                    title,
                    kind: None,
                    status,
                    tags: Vec::new(),
                    folder: None,
                    parent: None,
                    body: None,
                    links: Vec::new(),
                };
                self.reduce(state, Action::Apply(op))
            }
            ItemKind::Command(Command::SetStatus(status)) => match state.selected.clone() {
                Some(id) => self.reduce(state, Action::SetStatus(id, status)),
                None => Effect::none(),
            },
            ItemKind::Command(Command::SetDue(due)) => match state.selected.clone() {
                Some(id) => self.reduce(state, Action::SetDue(id, due)),
                None => Effect::none(),
            },
            ItemKind::Command(Command::Open(scope)) => self.reduce(state, Action::ShowScope(scope)),
            ItemKind::Command(Command::ShowBoard) => {
                state.route = Route::Board;
                Effect::none()
            }
            ItemKind::Command(Command::ShowGraph) => self.reduce(state, Action::ShowGraph),
            ItemKind::Command(Command::ShowHistory) => self.reduce(state, Action::ShowHistory(None)),
            ItemKind::Command(Command::ShowComments) => {
                state.route = Route::Note;
                state.comments.open = true;
                Effect::none()
            }
            ItemKind::Command(Command::ToggleSource) => {
                let next = state.note_mode().next();
                self.reduce(state, Action::SetMode(next))
            }
            ItemKind::Command(Command::SetMode(mode)) => self.reduce(state, Action::SetMode(mode)),
            ItemKind::Command(Command::ToggleSidebar) => self.reduce(state, Action::ToggleSidebar),
            ItemKind::Command(Command::ToggleInspector) => self.reduce(state, Action::ToggleInspector),
            ItemKind::Command(Command::Pick(pick)) => self.reduce(state, Action::PickNote(pick)),
            ItemKind::Command(Command::MoveUnder(parent)) => match state.selected.clone() {
                Some(note) => self.reduce(state, Action::Apply(Op::Move { note, parent })),
                None => Effect::none(),
            },
            ItemKind::Command(Command::LinkTo { to, label }) => match state.selected.clone() {
                Some(from) => self.reduce(state, Action::Apply(Op::Link { from, to, label })),
                None => Effect::none(),
            },
            ItemKind::Command(Command::AttachUrl(url)) => match state.selected.clone() {
                Some(note) => {
                    let op = Op::AttachLink {
                        note,
                        url,
                        name: None,
                        place: kb_core::Place::None,
                    };
                    self.reduce(state, Action::Apply(op))
                }
                None => Effect::none(),
            },
            ItemKind::Command(Command::CompactSelection) => Effect::none(),
            ItemKind::Command(Command::SetTodos(on)) => self.reduce(
                state,
                Action::Apply(Op::Setting {
                    key: "todos".into(),
                    value: if on { "on" } else { "off" }.into(),
                }),
            ),
            ItemKind::Command(Command::Memory) => self.reduce(state, Action::OpenMemory(false)),
            ItemKind::Command(Command::Switch(Layer::History, true)) => self.reduce(state, Action::OpenMemory(true)),
            ItemKind::Command(Command::Switch(layer, on)) => {
                let change = SetupChange::Turn {
                    vault: String::new(),
                    layer,
                    on,
                };
                self.reduce(state, Action::ChangeMemory(change))
            }
            ItemKind::Command(Command::InstallSkills) => {
                let backend = self.backend.clone();
                Effect::future(async move { Action::SkillsInstalled(backend.install_skills().await) })
            }
        }
    }

    /// Changes how memory is set up, then reads the library again, whose
    /// settings say what's on in the open vault.
    fn change_memory(&self, change: SetupChange) -> Effect<Action> {
        let backend = self.backend.clone();
        let changed = Effect::future(async move { Action::MemoryLoaded(backend.change_memory(change).await) });
        Effect::concat([changed, Effect::send(Action::Load)])
    }

    fn search(&self, query: String) -> Effect<Action> {
        let words = words(&query);
        if words.is_empty() || query.starts_with(['>', '#']) {
            return Effect::cancel("search");
        }
        let backend = self.backend.clone();
        let pause = self.pause.clone();
        Effect::future(async move {
            if let Some(pause) = pause {
                pause(SEARCH_PAUSE).await;
            }
            let hits = backend.search(query.clone()).await.unwrap_or_default();
            Action::PaletteHits(query, hits)
        })
        .cancellable("search", true)
    }
}

/// Expands the tree rows above a note so it shows.
fn reveal(state: &mut State, id: &str) {
    fn path(nodes: &[TreeNode], id: &str, trail: &mut Vec<String>) -> bool {
        for node in nodes {
            if node.note.id == id {
                return true;
            }
            trail.push(node.note.id.clone());
            if path(&node.children, id, trail) {
                return true;
            }
            trail.pop();
        }
        false
    }
    let Some(library) = &state.library else { return };
    let mut trail = Vec::new();
    if path(&library.tree, id, &mut trail) {
        state.expanded.extend(trail);
    }
}

/// `body` with the block at `range`, which read `original`, made `text`.
/// When the body changed and the block moved, it's found by its text if
/// that's there once; otherwise `None`. An emptied block goes, with the
/// blank line after it, and an empty range at the end adds a paragraph.
pub fn splice_block(body: &str, range: std::ops::Range<usize>, original: &str, text: &str) -> Option<String> {
    splice_block_at(body, range, original, text).map(|(body, _)| body)
}

/// [`splice_block`], with where the block's text starts in the new body.
/// The block's text there is `text` without blank lines at either end.
pub fn splice_block_at(
    body: &str,
    range: std::ops::Range<usize>,
    original: &str,
    text: &str,
) -> Option<(String, usize)> {
    let text = text.trim_start_matches(['\n', '\r']).trim_end();
    if original.is_empty() {
        if text.is_empty() {
            return Some((body.to_string(), body.len()));
        }
        let base = body.trim_end();
        let gap = if base.is_empty() { "" } else { "\n\n" };
        return Some((format!("{base}{gap}{text}\n"), base.len() + gap.len()));
    }
    let range = if body.get(range.clone()) == Some(original) {
        range
    } else if body.matches(original).count() == 1 {
        let start = body.find(original)?;
        start..start + original.len()
    } else {
        return None;
    };
    let mut end = range.end;
    if text.is_empty() {
        // The line's own newline, and one blank line after it.
        for _ in 0..2 {
            if body[end..].starts_with("\r\n") {
                end += 2;
            } else if body[end..].starts_with('\n') {
                end += 1;
            } else {
                break;
            }
        }
    }
    Some((format!("{}{}{}", &body[..range.start], text, &body[end..]), range.start))
}

/// Ticks or unticks the markdown task on `line` of `body`; None if that
/// line isn't a task.
pub fn toggle_task(body: &str, line: usize) -> Option<String> {
    let mut lines: Vec<String> = body.split('\n').map(str::to_string).collect();
    let text = lines.get_mut(line)?;
    let indent = text.len() - text.trim_start().len();
    let rest = &text[indent..];
    let marker = ["- [ ] ", "* [ ] ", "- [x] ", "* [x] ", "- [X] ", "* [X] "]
        .into_iter()
        .find(|m| rest.starts_with(m))?;
    let ticked = !marker.contains("[ ]");
    let new = format!(
        "{}{}{}",
        &text[..indent],
        &marker[..2],
        if ticked { "[ ] " } else { "[x] " }
    );
    *text = format!("{new}{}", &rest[marker.len()..]);
    Some(lines.join("\n"))
}

impl Reducer for App {
    type State = State;
    type Action = Action;

    fn reduce(&self, state: &mut State, action: Action) -> Effect<Action> {
        match action {
            Action::Load => self.load(),
            Action::VaultChanged => {
                let mut reload = self.load();
                if let Some(id) = state.selected.clone() {
                    reload = reload.and(self.fetch(id));
                }
                if let Some(history) = &state.history
                    && state.route == Route::History
                {
                    reload = reload.and(self.revisions(history.note.clone()));
                }
                reload
            }
            Action::Open(title) => {
                match state
                    .library
                    .as_ref()
                    .and_then(|l| l.by_title(&title))
                    .map(|n| n.summary.id.clone())
                {
                    Some(id) => self.select(state, id),
                    None => {
                        state.opening = Some(title);
                        Effect::none()
                    }
                }
            }
            Action::Loaded(Ok(library)) => {
                let first = state.selected.is_none();
                // A note deleted elsewhere closes.
                if let Some(id) = &state.selected
                    && library.note(id).is_none()
                {
                    state.selected = None;
                    state.detail = None;
                }
                let graph = &mut state.graph;
                for id in [&mut graph.selected, &mut graph.focus] {
                    if id.as_ref().is_some_and(|id| library.note(id).is_none()) {
                        *id = None;
                    }
                }
                if graph.scope == GraphScope::Local && graph.focus.is_none() {
                    graph.scope = GraphScope::Global;
                }
                state.library = Some(library);
                if state.load_failed {
                    state.error = None;
                    state.load_failed = false;
                }
                if let Some(title) = state.opening.take() {
                    match state
                        .library
                        .as_ref()
                        .and_then(|l| l.by_title(&title))
                        .map(|n| n.summary.id.clone())
                    {
                        Some(id) => return self.select(state, id),
                        None => state.opening = Some(title),
                    }
                }
                if first {
                    let open = state.library.as_ref().and_then(|l| {
                        l.notes
                            .iter()
                            .filter(|n| n.summary.status == Status::Active)
                            .chain(l.notes.iter())
                            .max_by_key(|n| (n.summary.status == Status::Active, n.updated))
                            .map(|n| n.summary.id.clone())
                    });
                    if let Some(id) = open {
                        return self.select(state, id);
                    }
                }
                if state.see() { self.keep(state) } else { Effect::none() }
            }
            Action::Loaded(Err(error)) => {
                state.error = Some(error);
                state.load_failed = true;
                Effect::none()
            }
            Action::Select(id) => self.select(state, id),
            Action::Follow(title) => {
                let id = state
                    .library
                    .as_ref()
                    .and_then(|l| l.by_title(&title))
                    .map(|n| n.summary.id.clone());
                match id {
                    Some(id) => self.select(state, id),
                    None => {
                        state.error = Some(format!("There's no note called “{title}” yet."));
                        Effect::none()
                    }
                }
            }
            Action::DetailLoaded(id, Ok(detail)) => {
                if state.selected.as_ref() != Some(&id) {
                    return Effect::none();
                }
                if state.detail.as_ref().map(|d| &d.view.note.id) != Some(&id) {
                    state.attachment = None;
                }
                let images: Vec<Effect<Action>> = detail
                    .attachments
                    .iter()
                    .filter(|file| file.kind == kb_core::AttachmentKind::Image)
                    .map(|file| (image_key(&id, file), file.name.clone()))
                    .filter(|(key, _)| !state.images.contains_key(key))
                    .map(|(key, name)| {
                        let backend = self.backend.clone();
                        let note = id.clone();
                        Effect::future(async move {
                            let bytes = backend.attachment(note, name).await;
                            Action::ImageLoaded(key, bytes)
                        })
                    })
                    .collect();
                match state.edits.get_mut(&id) {
                    Some(tree) => tree.observe(&detail.source),
                    None => {
                        state
                            .edits
                            .insert(id.clone(), crate::edits::EditTree::new(&detail.source));
                    }
                }
                state.detail = Some(detail);
                Effect::merge(images)
            }
            Action::DetailLoaded(id, Err(error)) => {
                if state.selected.as_ref() == Some(&id) {
                    state.error = Some(error);
                }
                Effect::none()
            }
            Action::ToggleExpanded(id) => {
                if !state.expanded.remove(&id) {
                    state.expanded.insert(id);
                }
                Effect::none()
            }
            Action::ToggleSidebar => {
                state.sidebar = !state.sidebar;
                self.keep(state)
            }
            Action::FoldSection(section) => {
                if !state.folded.remove(&section) {
                    state.folded.insert(section);
                }
                self.keep(state)
            }
            Action::FilterNotes(filter) => {
                if state.filter == filter {
                    return Effect::none();
                }
                state.filter = filter;
                let words = filter_words(&state.filter);
                state.cursor = if words.is_empty() {
                    None
                } else {
                    tree_rows(state)
                        .into_iter()
                        .find(|row| row.matched)
                        .map(|row| row.id().to_string())
                };
                Effect::none()
            }
            Action::MoveCursor(by) => {
                let rows = tree_rows(state);
                if rows.is_empty() {
                    return Effect::none();
                }
                let last = rows.len() as isize - 1;
                let at = state
                    .cursor_or_selected()
                    .and_then(|id| rows.iter().position(|r| r.id() == id));
                let to = match at {
                    Some(at) => (at as isize).saturating_add(by).clamp(0, last),
                    None if by > 0 => 0,
                    None => last,
                };
                state.cursor = Some(rows[to as usize].id().to_string());
                Effect::none()
            }
            Action::FoldCursor(open) => {
                let rows = tree_rows(state);
                let Some(at) = state
                    .cursor_or_selected()
                    .and_then(|id| rows.iter().position(|r| r.id() == id))
                else {
                    return Effect::none();
                };
                let row = &rows[at];
                let filtering = !state.filter.trim().is_empty();
                let id = row.id().to_string();
                let next = match (open, row.has_children(), row.open) {
                    (true, true, false) => {
                        state.expanded.insert(id.clone());
                        id
                    }
                    (true, true, true) => rows.get(at + 1).map_or(id, |r| r.id().to_string()),
                    (false, true, true) if !filtering => {
                        state.expanded.remove(&id);
                        id
                    }
                    (false, _, _) => row.parent.map_or(id, str::to_string),
                    _ => id,
                };
                state.cursor = Some(next);
                Effect::none()
            }
            Action::OpenCursor => match state.cursor.clone().or_else(|| {
                (!state.filter.trim().is_empty())
                    .then(|| tree_rows(state).into_iter().find(|r| r.matched))
                    .flatten()
                    .map(|r| r.id().to_string())
            }) {
                Some(id) => self.select(state, id),
                None => Effect::none(),
            },
            Action::ResizeSidebar(width) => {
                let width = if width.is_finite() {
                    width.clamp(SIDEBAR_MIN, SIDEBAR_MAX).round()
                } else {
                    SIDEBAR_WIDTH
                };
                if width == state.sidebar_width {
                    return Effect::none();
                }
                state.sidebar_width = width;
                self.keep(state)
            }
            Action::ToggleComments => {
                state.comments.open = !state.comments.open;
                if !state.comments.open {
                    state.comments.quote = None;
                    state.comments.code = None;
                }
                Effect::none()
            }
            Action::ShowResolved(resolved) => {
                state.comments.resolved = resolved;
                Effect::none()
            }
            Action::PickThread(thread) => {
                let mut code = None;
                if let Some(id) = &thread {
                    state.comments.open = true;
                    let found = state
                        .open_detail()
                        .and_then(|d| d.threads.iter().find(|t| &t.id == id))
                        .map(|t| (t.state == ThreadState::Resolved, t.code.clone()));
                    if let Some((resolved, anchor)) = found {
                        state.comments.resolved = resolved;
                        code = anchor;
                    }
                }
                state.comments.picked = thread;
                // A thread on code opens its diff at its lines.
                let Some(anchor) = code else {
                    return Effect::none();
                };
                let Some(name) = anchor.attachment.clone() else {
                    return Effect::none();
                };
                let effect = self.reduce(state, Action::ShowDiff(name));
                if let Some(review) = &mut state.review {
                    review.focus = Some(anchor);
                }
                effect
            }
            Action::StartComment(quote) => {
                let quote = quote.trim().to_string();
                if quote.is_empty() || state.open_detail().is_none() || state.read_only() {
                    return Effect::none();
                }
                state.comments.open = true;
                state.comments.resolved = false;
                state.comments.picked = None;
                state.comments.quote = Some(quote);
                state.comments.code = None;
                Effect::none()
            }
            Action::StartCodeComment(mut anchor) => {
                if state.open_detail().is_none() || state.read_only() || state.route != Route::Diff {
                    return Effect::none();
                }
                let Some(review) = state
                    .review
                    .as_ref()
                    .filter(|r| Some(&r.note) == state.selected.as_ref())
                else {
                    return Effect::none();
                };
                if anchor.start > anchor.end {
                    std::mem::swap(&mut anchor.start, &mut anchor.end);
                }
                anchor.attachment = Some(review.name.clone());
                let Some(quote) = review.quote(&anchor) else {
                    return Effect::none();
                };
                state.comments.open = true;
                state.comments.resolved = false;
                state.comments.picked = None;
                state.comments.quote = Some(quote);
                state.comments.code = Some(anchor);
                Effect::none()
            }
            Action::ShowDiff(name) => {
                let Some(note) = state.selected.clone() else {
                    return Effect::none();
                };
                state.route = Route::Diff;
                // A review is for commenting, so its comments show beside it.
                state.comments.open = true;
                if state.comments.code.is_none() {
                    state.comments.quote = None;
                }
                match &mut state.review {
                    Some(review) if review.note == note && review.name == name => {
                        review.focus = None;
                        if review.diff.is_some() || review.loading {
                            return Effect::none();
                        }
                        review.loading = true;
                    }
                    _ => {
                        state.comments.quote = None;
                        state.comments.code = None;
                        state.review = Some(Review {
                            note: note.clone(),
                            name: name.clone(),
                            loading: true,
                            ..Review::default()
                        });
                    }
                }
                self.attachment_diff(note, name, false)
            }
            Action::RefreshDiff => {
                let Some(review) = &mut state.review else {
                    return Effect::none();
                };
                review.loading = true;
                self.attachment_diff(review.note.clone(), review.name.clone(), true)
            }
            Action::DiffLoaded { note, name, diff } => {
                let Some(review) = state.review.as_mut().filter(|r| r.note == note && r.name == name) else {
                    return Effect::none();
                };
                review.loading = false;
                match diff {
                    Ok(diff) => {
                        review.diff = Some(diff);
                        if !state.load_failed {
                            state.error = None;
                        }
                    }
                    Err(error) => state.error = Some(error),
                }
                Effect::none()
            }
            Action::SplitReview(split) => {
                if let Some(review) = &mut state.review {
                    review.split = split;
                }
                Effect::none()
            }
            Action::CancelComment => {
                state.comments.quote = None;
                state.comments.code = None;
                Effect::none()
            }
            Action::SetMode(mode) => {
                state.mode = mode;
                if mode != NoteMode::Rendered {
                    state.route = Route::Note;
                    state.comments.quote = None;
                    state.comments.code = None;
                }
                Effect::none()
            }
            Action::FoldPanel(panel) => {
                if !state.panel_folded.remove(&panel) {
                    state.panel_folded.insert(panel);
                }
                self.keep(state)
            }
            Action::SaveSource { note, text } => {
                if let Some(tree) = state.edits.get_mut(&note) {
                    tree.edited(crate::edits::EditKind::Source);
                }
                state.wrote(&note, &text);
                self.reduce(state, Action::Apply(Op::Write { note, text }))
            }
            Action::PostComment(body) => {
                let body = body.trim().to_string();
                let Some(note) = state.open_detail().map(|d| d.view.note.id.clone()) else {
                    return Effect::none();
                };
                if body.is_empty() {
                    return Effect::none();
                }
                let Some(quote) = state.comments.quote.take() else {
                    return Effect::none();
                };
                if let Some(at) = state.comments.code.take() {
                    return self.reduce(state, Action::Apply(Op::CodeComment { note, at, body }));
                }
                self.reduce(state, Action::Apply(Op::Comment { note, quote, body }))
            }
            Action::ReplyTo { thread, body } => {
                let body = body.trim().to_string();
                if body.is_empty() {
                    return Effect::none();
                }
                state.comments.picked = Some(thread.clone());
                self.reduce(
                    state,
                    Action::Apply(Op::Reply {
                        thread,
                        body,
                        resolve: false,
                    }),
                )
            }
            Action::ResolveThread { thread, resolved } => {
                if state.comments.picked.as_ref() == Some(&thread) {
                    state.comments.picked = None;
                }
                self.reduce(
                    state,
                    Action::Apply(Op::ResolveThread {
                        thread,
                        resolved,
                        note: None,
                    }),
                )
            }
            Action::ToggleInspector => {
                state.inspector = !state.inspector;
                self.keep(state)
            }
            Action::ShowScope(scope) => {
                state.scope = scope;
                state.route = Route::Board;
                Effect::none()
            }
            Action::ShowNote => {
                state.route = Route::Note;
                Effect::none()
            }
            Action::MoveNote { note, parent } => {
                let Some(library) = &state.library else {
                    return Effect::none();
                };
                if !can_move_under(library, &note, parent.as_deref()) {
                    return Effect::none();
                }
                if let Some(parent) = &parent {
                    state.expanded.insert(parent.clone());
                }
                self.reduce(state, Action::Apply(Op::Move { note, parent }))
            }
            Action::SetStatus(id, status) => {
                // Shown at once; the reload after the write confirms it.
                if let Some(library) = &mut state.library
                    && let Some(row) = library.notes.iter_mut().find(|n| n.summary.id == id)
                {
                    if row.summary.status == status {
                        return Effect::none();
                    }
                    row.summary.status = status;
                }
                if let Some(detail) = &mut state.detail
                    && detail.view.note.id == id
                {
                    detail.view.note.status = status;
                }
                self.reduce(
                    state,
                    Action::Apply(Op::SetStatus {
                        note: id,
                        status,
                        reason: None,
                    }),
                )
            }
            Action::SetDue(id, due) => {
                if state.read_only() && state.selected.as_ref() == Some(&id) {
                    return Effect::none();
                }
                // Shown at once; the reload after the write confirms it.
                if let Some(library) = &mut state.library
                    && let Some(row) = library.notes.iter_mut().find(|n| n.summary.id == id)
                {
                    if row.summary.due == due {
                        return Effect::none();
                    }
                    row.summary.due = due;
                }
                self.reduce(state, Action::Apply(Op::SetDue { note: id, due }))
            }
            Action::ToggleTask(id, line) => {
                if state.read_only() {
                    return Effect::none();
                }
                let Some(detail) = state.detail.as_mut().filter(|d| d.view.note.id == id) else {
                    return Effect::none();
                };
                let Some(body) = toggle_task(&detail.view.body, line) else {
                    return Effect::none();
                };
                detail.view.body = body.clone();
                if let Some(tree) = state.edits.get_mut(&id) {
                    tree.edited(crate::edits::EditKind::Task);
                }
                self.reduce(state, Action::Apply(Op::WriteBody { note: id, body }))
            }
            Action::EditBlock {
                note,
                range,
                original,
                text,
            } => {
                if state.read_only() {
                    return Effect::none();
                }
                let Some(detail) = state.detail.as_mut().filter(|d| d.view.note.id == note) else {
                    return Effect::none();
                };
                let Some(body) = splice_block(&detail.view.body, range, &original, &text) else {
                    state.error = Some("The note changed while you were editing it, so that edit wasn't saved.".into());
                    return Effect::none();
                };
                if body == detail.view.body {
                    return Effect::none();
                }
                detail.view.body = body.clone();
                if let Some(tree) = state.edits.get_mut(&note) {
                    tree.edited(crate::edits::EditKind::Block);
                }
                self.reduce(state, Action::Apply(Op::WriteBody { note, body }))
            }
            Action::Apply(op) => {
                // A new change starts a new line of history: what was
                // undone before it can't be redone on top of it.
                state.redo.clear();
                let backend = self.backend.clone();
                Effect::future(async move { Action::Applied(backend.apply(op).await) })
            }
            Action::ApplyAll(ops) => {
                state.redo.clear();
                let backend = self.backend.clone();
                Effect::future(async move {
                    for op in ops {
                        if let Err(error) = backend.apply(op).await {
                            return Action::Applied(Err(error));
                        }
                    }
                    Action::Applied(Ok(()))
                })
            }
            Action::UndoChange if let Some((note, tree)) = state.walking() => match tree.undo_target() {
                Some(node) => self.reduce(state, Action::JumpToEdit { note, node }),
                None => Effect::none(),
            },
            Action::RedoChange if let Some((note, tree)) = state.walking() => match tree.redo_target() {
                Some(node) => self.reduce(state, Action::JumpToEdit { note, node }),
                None => Effect::none(),
            },
            Action::JumpToEdit { note, node } => {
                if state.read_only() {
                    return Effect::none();
                }
                let Some(text) = state.edits.get_mut(&note).and_then(|tree| tree.jump(node)) else {
                    return Effect::none();
                };
                state.wrote(&note, &text);
                self.reduce(state, Action::Apply(Op::Write { note, text }))
            }
            Action::UndoChange => {
                let backend = self.backend.clone();
                Effect::future(async move { Action::ChangeUndone(backend.undo(None).await.map(|commit| commit.id)) })
            }
            Action::RedoChange => {
                let Some(undo) = state.redo.pop() else {
                    return Effect::none();
                };
                let backend = self.backend.clone();
                Effect::future(async move { Action::ChangeRedone(backend.undo(Some(undo)).await.map(|_| ())) })
            }
            Action::ChangeUndone(Ok(undo)) => {
                state.redo.push(undo);
                self.reduce(state, Action::Applied(Ok(())))
            }
            Action::ChangeUndone(Err(error)) | Action::ChangeRedone(Err(error)) => {
                self.reduce(state, Action::Applied(Err(error)))
            }
            Action::ChangeRedone(Ok(())) => self.reduce(state, Action::Applied(Ok(()))),
            Action::PickAttachment(name) => {
                state.attachment = name;
                Effect::none()
            }
            Action::SplitDiff(name, split) => {
                if split {
                    state.split.insert(name);
                } else {
                    state.split.remove(&name);
                }
                Effect::none()
            }
            Action::Attach { note, files } => {
                if files.is_empty() {
                    return Effect::none();
                }
                state.redo.clear();
                state.attaching = files.iter().map(|(name, _)| name.clone()).collect();
                state.attachment = files.last().map(|(name, _)| name.clone());
                let backend = self.backend.clone();
                Effect::future(async move {
                    for (name, bytes) in files {
                        let place = match kb_core::AttachmentKind::of(&name) {
                            kb_core::AttachmentKind::Diff | kb_core::AttachmentKind::Image => kb_core::Place::Embed,
                            _ => kb_core::Place::Link,
                        };
                        if let Err(error) = backend.attach(note.clone(), name, bytes, place).await {
                            return Action::Applied(Err(error));
                        }
                    }
                    Action::Applied(Ok(()))
                })
            }
            Action::Detach { note, name } => {
                if state.attachment.as_ref() == Some(&name) {
                    state.attachment = None;
                }
                self.reduce(state, Action::Apply(Op::Detach { note, name }))
            }
            Action::ImageLoaded(key, Ok(bytes)) => {
                state.images.insert(key, Arc::new(bytes));
                Effect::none()
            }
            // The figure says the picture couldn't be read.
            Action::ImageLoaded(_, Err(_)) => Effect::none(),
            Action::Applied(Ok(())) => {
                state.attaching.clear();
                if !state.load_failed {
                    state.error = None;
                }
                self.reduce(state, Action::VaultChanged)
            }
            Action::Applied(Err(error)) => {
                state.attaching.clear();
                for tree in state.edits.values_mut() {
                    tree.failed();
                }
                state.error = Some(error);
                state.opening = None;
                // Put back what was shown ahead of the write.
                self.reduce(state, Action::VaultChanged)
            }
            Action::OpenPalette => {
                state.palette = Some(Palette::default());
                Effect::none()
            }
            Action::NewNote(status) => {
                state.palette = Some(Palette {
                    status: Some(status),
                    ..Palette::default()
                });
                Effect::none()
            }
            Action::PickNote(pick) => {
                if state.selected.is_none() {
                    return Effect::none();
                }
                state.palette = Some(Palette {
                    pick: Some(pick),
                    ..Palette::default()
                });
                Effect::none()
            }
            Action::SetTable(table) => {
                state.table = table;
                state.outline = false;
                self.keep(state)
            }
            Action::SetOutline(outline) => {
                state.outline = outline;
                self.keep(state)
            }
            Action::FoldItem(id) => {
                if !state.outline_folded.remove(&id) {
                    state.outline_folded.insert(id);
                }
                self.keep(state)
            }
            Action::SetSort(sort) => {
                state.sort = sort;
                self.keep(state)
            }
            Action::ClosePalette => {
                state.palette = None;
                Effect::cancel("search")
            }
            Action::PaletteQuery(query) => {
                let Some(palette) = &mut state.palette else {
                    return Effect::none();
                };
                if palette.query == query {
                    return Effect::none();
                }
                palette.query = query.clone();
                palette.selected = 0;
                palette.moved = false;
                if matches!(palette.pick, Some(Pick::Url | Pick::Due)) {
                    return Effect::none();
                }
                // The last search's matches stay until this one's come, so
                // the list doesn't empty and fill again with every key.
                if words(&query).is_empty() || query.starts_with(['>', '#']) {
                    palette.hits.clear();
                }
                self.search(query)
            }
            Action::PaletteMove(by) => {
                let count = palette_items(state).len();
                if let Some(palette) = &mut state.palette
                    && count > 0
                {
                    palette.selected = (palette.selected as isize + by).rem_euclid(count as isize) as usize;
                    palette.moved = true;
                }
                Effect::none()
            }
            Action::PaletteSelect(index) => {
                let count = palette_items(state).len();
                if let Some(palette) = &mut state.palette
                    && count > 0
                {
                    palette.selected = index.min(count - 1);
                    palette.moved = true;
                }
                Effect::none()
            }
            Action::PalettePage(pages) => {
                let count = palette_items(state).len();
                if let Some(palette) = &mut state.palette
                    && count > 0
                {
                    let to = palette.selected as isize + pages * PALETTE_ROWS as isize;
                    palette.selected = to.clamp(0, count as isize - 1) as usize;
                    palette.moved = true;
                }
                Effect::none()
            }
            Action::PaletteRun => {
                let selected = state.palette.as_ref().map_or(0, |p| p.selected);
                self.reduce(state, Action::PalettePick(selected))
            }
            Action::PalettePick(index) => match palette_items(state).into_iter().nth(index) {
                Some(item) => self.run(state, item),
                None => Effect::none(),
            },
            Action::PaletteHits(query, hits) => {
                if state.palette.as_ref().is_none_or(|p| p.query != query) {
                    return Effect::none();
                }
                // The row the person picked stays picked as the matches
                // come in around it; until they pick one, the first row.
                let selected = state.palette.as_ref().filter(|p| p.moved).map(|p| p.selected);
                let picked =
                    selected.and_then(|selected| palette_items(state).into_iter().nth(selected).map(|i| i.kind));
                if let Some(palette) = &mut state.palette {
                    palette.hits = hits;
                }
                let moved = picked.and_then(|kind| palette_items(state).into_iter().position(|i| i.kind == kind));
                if let Some(palette) = &mut state.palette {
                    palette.selected = moved.unwrap_or(0);
                }
                Effect::none()
            }
            Action::DismissError => {
                state.error = None;
                state.notice = None;
                Effect::none()
            }
            Action::SkillsInstalled(Ok(done)) => {
                state.notice = Some(done);
                Effect::none()
            }
            Action::SkillsInstalled(Err(e)) => {
                state.error = Some(e);
                Effect::none()
            }
            Action::OpenMemory(ask) => {
                state.memory = Some(MemorySheet {
                    ask,
                    ..MemorySheet::default()
                });
                let backend = self.backend.clone();
                Effect::future(async move { Action::MemoryLoaded(backend.memory().await) })
            }
            Action::CloseMemory => {
                state.memory = None;
                Effect::none()
            }
            Action::MemoryLoaded(Err(e)) => {
                state.error = Some(e);
                if let Some(sheet) = &mut state.memory {
                    sheet.connecting = None;
                    // With nothing to show there's no use for it.
                    if sheet.setup.is_none() {
                        state.memory = None;
                    }
                }
                Effect::none()
            }
            Action::MemoryLoaded(Ok(setup)) => {
                if let Some(sheet) = &mut state.memory {
                    sheet.setup = Some(setup);
                    sheet.connecting = None;
                    let off = sheet.shown().filter(|v| !v.switches.history).map(|v| v.place.clone());
                    if std::mem::take(&mut sheet.ask) {
                        sheet.confirm = off;
                    }
                }
                Effect::none()
            }
            Action::ShowMemoryOf(place) => {
                if let Some(sheet) = &mut state.memory {
                    sheet.vault = Some(place);
                    sheet.menu = None;
                }
                Effect::none()
            }
            Action::OpenMemoryMenu(menu) => {
                if let Some(sheet) = &mut state.memory {
                    sheet.menu = menu;
                }
                Effect::none()
            }
            Action::ChangeMemory(SetupChange::Turn {
                vault,
                layer: Layer::History,
                on: true,
            }) => {
                if let Some(sheet) = &mut state.memory {
                    sheet.confirm = Some(vault);
                    sheet.menu = None;
                }
                Effect::none()
            }
            Action::AnswerMemory(yes) => {
                let vault = state.memory.as_mut().and_then(|sheet| sheet.confirm.take());
                match vault.filter(|_| yes) {
                    Some(vault) => self.change_memory(SetupChange::Turn {
                        vault,
                        layer: Layer::History,
                        on: true,
                    }),
                    None => Effect::none(),
                }
            }
            Action::ChangeMemory(change) => {
                if let Some(sheet) = &mut state.memory {
                    sheet.menu = None;
                    if let SetupChange::Connect { agent } = &change {
                        if sheet.connecting.is_some() {
                            return Effect::none();
                        }
                        sheet.connecting = Some(agent.clone());
                    }
                }
                self.change_memory(change)
            }
            Action::ShowHistory(at) => {
                let Some(note) = state.selected.clone() else {
                    return Effect::none();
                };
                state.route = Route::History;
                match &mut state.history {
                    Some(history) if history.note == note => {
                        if at.is_some() {
                            history.selected = at.clone();
                        }
                    }
                    _ => {
                        state.history = Some(History {
                            note: note.clone(),
                            selected: at.clone(),
                            ..History::default()
                        })
                    }
                }
                let effect = self.revisions(note.clone());
                match at {
                    Some(commit) => effect.and(self.version(note, commit)),
                    None => effect,
                }
            }
            Action::RevisionsLoaded(note, Ok(revisions)) => {
                let Some(history) = state.history.as_mut().filter(|h| h.note == note) else {
                    return Effect::none();
                };
                let newest = revisions.first().map(|r| r.commit.id.clone());
                if let Some(before) = history.pending.take()
                    && newest.is_some()
                    && newest != Some(before)
                {
                    history.selected = newest;
                    history.filter = HistoryFilter::All;
                }
                history.revisions = Some(revisions);
                let effect = self.keep_listed(state);
                let Some(history) = &state.history else { return effect };
                match &history.selected {
                    Some(id) if history.version.as_ref().map(|v| &v.commit) != Some(id) => {
                        effect.and(self.version(history.note.clone(), id.clone()))
                    }
                    _ => effect,
                }
            }
            Action::RevisionsLoaded(note, Err(error)) => {
                if state.history.as_ref().is_some_and(|h| h.note == note) {
                    state.error = Some(error);
                }
                Effect::none()
            }
            Action::FilterHistory(filter) => {
                let Some(history) = &mut state.history else {
                    return Effect::none();
                };
                history.filter = filter;
                self.keep_listed(state)
            }
            Action::SelectVersion(commit) => {
                let Some(history) = &mut state.history else {
                    return Effect::none();
                };
                if history.selected.as_ref() == Some(&commit) {
                    return Effect::none();
                }
                history.selected = Some(commit.clone());
                self.version(history.note.clone(), commit)
            }
            Action::VersionLoaded(note, Ok(version)) => {
                if let Some(history) = &mut state.history
                    && history.note == note
                    && history.selected.as_ref() == Some(&version.commit)
                {
                    history.version = Some(version);
                }
                Effect::none()
            }
            Action::VersionLoaded(note, Err(error)) => {
                if state.history.as_ref().is_some_and(|h| h.note == note) {
                    state.error = Some(error);
                }
                Effect::none()
            }
            Action::SetDiffMode(mode) => {
                if let Some(history) = &mut state.history {
                    history.mode = mode;
                }
                Effect::none()
            }
            Action::RestoreVersion | Action::UndoVersion => {
                let Some(history) = &mut state.history else {
                    return Effect::none();
                };
                let Some(at) = history.selected.clone() else {
                    return Effect::none();
                };
                if matches!(action, Action::RestoreVersion) && history.is_newest() {
                    return Effect::none();
                }
                history.pending = history
                    .revisions
                    .as_ref()
                    .and_then(|r| r.first())
                    .map(|r| r.commit.id.clone());
                let op = match action {
                    Action::RestoreVersion => Op::Restore {
                        note: history.note.clone(),
                        at,
                    },
                    _ => Op::Revert { at },
                };
                self.reduce(state, Action::Apply(op))
            }
            Action::ShowGraph => {
                state.route = Route::Graph;
                let graph = &mut state.graph;
                // The graph opens on the note that's open.
                if state.selected.is_some() {
                    graph.selected = state.selected.clone();
                }
                if graph.focus.is_none() {
                    graph.focus = state.selected.clone();
                }
                Effect::none()
            }
            Action::SetGraphScope(scope) => {
                let graph = &mut state.graph;
                if scope == GraphScope::Local {
                    let Some(focus) = graph.selected.clone().or_else(|| state.selected.clone()) else {
                        return Effect::none();
                    };
                    graph.focus = Some(focus.clone());
                    graph.selected = Some(focus);
                }
                graph.scope = scope;
                graph.pan = (0., 0.);
                Effect::none()
            }
            Action::FilterGraphStatus(status) => {
                state.graph.status = status;
                Effect::none()
            }
            Action::ToggleGraphKind(kind) => {
                let kinds = &mut state.graph.kinds;
                if !kinds.remove(&kind) {
                    kinds.insert(kind);
                }
                Effect::none()
            }
            Action::ClearGraphKinds => {
                state.graph.kinds.clear();
                Effect::none()
            }
            Action::FilterGraphTag(tag) => {
                state.graph.tag = tag.map(|t| t.to_lowercase());
                Effect::none()
            }
            Action::SetGraphDepth(depth) => {
                state.graph.depth = depth.clamp(1, MAX_DEPTH);
                Effect::none()
            }
            Action::ToggleTreeLines => {
                state.graph.tree_lines = !state.graph.tree_lines;
                Effect::none()
            }
            Action::SelectNode(id) => {
                state.graph.selected = id;
                Effect::none()
            }
            Action::LocalGraph(id) => {
                let graph = &mut state.graph;
                graph.scope = GraphScope::Local;
                graph.focus = Some(id.clone());
                graph.selected = Some(id);
                graph.pan = (0., 0.);
                state.route = Route::Graph;
                Effect::none()
            }
            Action::PanGraph(dx, dy) => {
                let pan = &mut state.graph.pan;
                pan.0 += dx;
                pan.1 += dy;
                Effect::none()
            }
            Action::ZoomGraph(by) => {
                let graph = &mut state.graph;
                let zoom = (graph.zoom * by).clamp(GraphView::MIN_ZOOM, GraphView::MAX_ZOOM);
                // Keep the point at the centre where it is.
                let scale = zoom / graph.zoom;
                graph.pan = (graph.pan.0 * scale, graph.pan.1 * scale);
                graph.zoom = zoom;
                Effect::none()
            }
        }
    }
}
