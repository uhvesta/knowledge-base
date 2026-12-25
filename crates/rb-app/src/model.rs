//! The editor's state and everything that changes it. Views read the state
//! and send actions; nothing here knows about GPUI, so it's tested with
//! tca-rust's TestStore.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use tca::{Effect, Reducer};

use crate::api::{Api, ContextItem, Detail, Reviews, Side, Symbols, Verdict, Write};
use crate::calls::{Scope, Tests};
use crate::names::{Asked, At, Named, Names, Said, Slot, Uses, Why};

/// Which of rb web's two looks shows: the editor, or the pull request
/// view, drawn like GitHub's, with its own pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum View {
    /// The editor, at `/`.
    #[default]
    Editor,
    /// Every review, as pull requests, at `/pulls`.
    Pulls,
    /// One review's conversation, at `/pull/7`.
    Conversation,
    /// Its commits, at `/pull/7/commits`.
    Commits,
    /// Its files changed, at `/pull/7/files`.
    Files,
    /// Every conversation in the reviews the list's filter keeps, grouped
    /// by review, at `/pulls/comments`.
    Comments,
}

/// A file's kind for the File filter menu: its extension, as GitHub
/// lists them, or "No extension".
pub fn kind(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!(".{ext}"),
        _ => "No extension".to_string(),
    }
}

/// A menu open on Files changed's toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Menu {
    /// Which files show: viewed ones, and each kind of file.
    FileFilter,
    /// Every open thread, to go to its line.
    Conversations,
    /// Every file, to go to it.
    JumpTo,
}

/// Where the browser's address says to be: a view, the review it shows by
/// rb's number, and a file and line in it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Route {
    pub view: View,
    pub number: Option<u64>,
    pub file: Option<String>,
    pub line: Option<u32>,
    /// The repository in the address: `acme/api` in `/acme/api/pulls`.
    pub repo: Option<String>,
    /// A list's filter, from `?q=`.
    pub query: Option<String>,
    /// A list's order, from `?order=`: review numbers, first to last.
    pub order: Option<String>,
}

impl Route {
    /// Reads an address's path and the part after `#`: `/pulls`,
    /// `/pull/7`, `/pull/7/files` with `#src/sync.rs:9`, and
    /// `/pull/7/code`, the editor in pull request mode. Anything else is
    /// the editor.
    pub fn parse(path: &str, hash: &str) -> Route {
        // `/pulls?q=is:open`: the filter after the path.
        let (path, query, order) = match path.split_once('?') {
            Some((path, search)) => (path, rb_query::query_of(search), rb_query::order_of(search)),
            None => (path, None, None),
        };
        let parts: Vec<&str> = path.trim_matches('/').split('/').filter(|p| !p.is_empty()).collect();
        // `/acme/api/pulls` and `/acme/api/pull/7`: the same with the
        // repository in front.
        let (repo, parts) = match parts[..] {
            [owner, name, "pulls" | "pull", ..] => (Some(format!("{owner}/{name}")), parts[2..].to_vec()),
            _ => (None, parts),
        };
        let hash = hash.trim_start_matches('#');
        let hash = percent_decode(hash);
        let (file, line) = match hash.rsplit_once(':') {
            Some((file, line)) if line.parse::<u32>().is_ok() => (Some(file.to_string()), line.parse().ok()),
            _ if !hash.is_empty() => (Some(hash.clone()), None),
            _ => (None, None),
        };
        match parts[..] {
            ["pulls"] => Route {
                view: View::Pulls,
                repo,
                query,
                order,
                ..Route::default()
            },
            ["pulls", "comments"] => Route {
                view: View::Comments,
                repo,
                query,
                order,
                ..Route::default()
            },
            ["pull", n, ..] if n.parse::<u64>().is_ok() => Route {
                view: match parts.get(2).copied() {
                    Some("files") => View::Files,
                    Some("code") => View::Editor,
                    Some("commits") => View::Commits,
                    _ => View::Conversation,
                },
                number: n.parse().ok(),
                file,
                line,
                repo,
                query: None,
                order: None,
            },
            _ => Route::default(),
        }
    }

    /// The address for this route, as the browser shows it.
    pub fn address(&self) -> String {
        let n = self.number.unwrap_or(0);
        let at = match &self.repo {
            Some(repo) => format!("/{repo}/pull/{n}"),
            None => format!("/pull/{n}"),
        };
        let mut address = match self.view {
            View::Editor if self.number.is_some() => format!("{at}/code"),
            View::Editor => "/".to_string(),
            View::Pulls | View::Comments => rb_query::address(
                self.repo.as_deref(),
                self.query.as_deref().unwrap_or(""),
                &rb_query::parse_order(self.order.as_deref().unwrap_or("")).0,
                self.view == View::Comments,
            ),
            View::Conversation => at,
            View::Commits => format!("{at}/commits"),
            View::Files => format!("{at}/files"),
        };
        if matches!(self.view, View::Files | View::Editor)
            && self.number.is_some()
            && let Some(file) = &self.file
        {
            address.push('#');
            address.push_str(file);
            if let Some(line) = self.line {
                address.push_str(&format!(":{line}"));
            }
        }
        address
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = text.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What a tab shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Tab {
    File(String),
    /// About this review: the description and what's attached.
    Context,
}

impl Tab {
    pub fn title(&self) -> String {
        match self {
            Tab::File(path) => path.rsplit('/').next().unwrap_or(path).to_string(),
            Tab::Context => "About this review".into(),
        }
    }
}

/// One editor group: its tabs, and which shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pane {
    pub tabs: Vec<Tab>,
    pub active: usize,
}

impl Pane {
    pub fn shown(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }
}

/// A file's text, as it is now and at the base, as far as it's read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Text {
    pub head: Option<Result<String, String>>,
    pub base: Option<Result<String, String>>,
    /// The review's hash for the file when it was read, to read it again
    /// when it changes.
    pub hash: String,
}

/// What floats over the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Overlay {
    /// ⇧⌘P: commands.
    Commands { query: String, selected: usize },
    /// ⇧⌘O or ⌘P: a file by name.
    Files { query: String, selected: usize },
    /// The review switcher.
    Reviews { query: String, selected: usize },
    /// ⌃Tab: the open editors, most recent first.
    Editors { selected: usize },
    /// Asks before a review is removed, since a pull request's checkout goes
    /// with any changes made in it.
    Remove { review: String, selected: usize },
}

/// A comment or reply being written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composer {
    pub path: String,
    pub side: Side,
    pub from: u32,
    pub line: u32,
    /// The comment this answers.
    pub reply_to: Option<u64>,
    pub text: String,
    pub sending: bool,
}

/// What the palette runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    OpenFile,
    SwitchReview,
    About,
    SplitRight,
    CloseEditor,
    ToggleSidebar,
    ToggleTerminal,
    NextChange,
    MarkSeen,
    MarkAllSeen,
    CopyPrompt,
    CopySelfReview,
    CopyLink,
    Refresh,
    Find,
    RemoveReview,
    OpenAsPullRequest,
    ShowPullRequests,
    BackToCode,
    ToggleUh,
}

impl Command {
    pub const ALL: &[Command] = &[
        Command::OpenFile,
        Command::SwitchReview,
        Command::About,
        Command::SplitRight,
        Command::CloseEditor,
        Command::ToggleSidebar,
        Command::ToggleTerminal,
        Command::NextChange,
        Command::MarkSeen,
        Command::MarkAllSeen,
        Command::CopyPrompt,
        Command::CopySelfReview,
        Command::CopyLink,
        Command::Refresh,
        Command::Find,
        Command::RemoveReview,
        Command::OpenAsPullRequest,
        Command::ShowPullRequests,
        Command::BackToCode,
        Command::ToggleUh,
    ];

    /// Whether it means anything in a piece of another app's window.
    pub fn in_piece(self) -> bool {
        !matches!(
            self,
            Command::SwitchReview
                | Command::ToggleTerminal
                | Command::CopyPrompt
                | Command::CopySelfReview
                | Command::CopyLink
                | Command::RemoveReview
                | Command::ShowPullRequests
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Command::OpenFile => "Go to File…",
            Command::SwitchReview => "Switch Review…",
            Command::About => "Show About This Review",
            Command::SplitRight => "Split Editor Right",
            Command::CloseEditor => "Close Editor",
            Command::ToggleSidebar => "Toggle Folders",
            Command::ToggleTerminal => "Toggle Terminal",
            Command::NextChange => "Go to Next Changed File",
            Command::MarkSeen => "Mark File as Seen",
            Command::MarkAllSeen => "Mark All Files as Seen",
            Command::CopyPrompt => "Copy Comments as Prompt",
            Command::CopySelfReview => "Copy Self-Review Prompt",
            Command::CopyLink => "Copy Link to Pull Request",
            Command::Refresh => "Refresh",
            Command::Find => "Find in File",
            Command::RemoveReview => "Remove This Review…",
            Command::OpenAsPullRequest => "Open as Pull Request",
            Command::ShowPullRequests => "Show Pull Requests",
            Command::BackToCode => "Open in Editor",
            Command::ToggleUh => "Turn uh On or Off (Go to Definition)",
        }
    }

    /// Its keys, as the palette shows them, with ⌘ for Ctrl off a Mac.
    pub fn keys(self, mac: bool) -> &'static str {
        match (self, mac) {
            (Command::OpenFile, true) => "⇧⌘O",
            (Command::OpenFile, false) => "Ctrl+Shift+O",
            (Command::SwitchReview, true) => "⌘R",
            (Command::SwitchReview, false) => "Ctrl+R",
            (Command::SplitRight, true) => "⌘\\",
            (Command::SplitRight, false) => "Ctrl+\\",
            (Command::CloseEditor, true) => "⌘W",
            (Command::CloseEditor, false) => "Ctrl+W",
            (Command::ToggleSidebar, true) => "⌘B",
            (Command::ToggleSidebar, false) => "Ctrl+B",
            (Command::ToggleTerminal, _) => "⌃`",
            (Command::Find, true) => "⌘F",
            (Command::Find, false) => "Ctrl+F",
            _ => "",
        }
    }
}

/// The find bar: what it looks for, and which match is current. `at`
/// counts moves, and the window wraps it to the matches it finds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Find {
    pub query: String,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    /// The window is a piece of another app's: one review, with both looks,
    /// and without rb web's own bars, lists and terminal. The app sends the
    /// comments to the agent itself, when asked to.
    pub piece: bool,
    pub reviews: Option<Result<Reviews, String>>,
    /// The review that's open.
    pub review: Option<String>,
    pub detail: Option<Result<Detail, String>>,
    pub texts: HashMap<String, Text>,
    pub panes: Vec<Pane>,
    pub focused: usize,
    /// Open editors, most recently shown first.
    pub recent: Vec<(usize, Tab)>,
    /// Folders open in the tree.
    pub open_folders: BTreeSet<String>,
    pub sidebar: bool,
    pub overlay: Option<Overlay>,
    pub composer: Option<Composer>,
    /// Lines picked to comment on, before the composer opens.
    pub notice: Option<String>,
    /// The terminal shows, when rb web was started with --terminal.
    pub terminal: bool,
    /// rb web lets this page open a terminal.
    pub terminal_allowed: bool,
    /// The comments as a prompt, for the window to copy.
    pub prompt: Option<String>,
    /// The prompt being copied asks the agent to review its own change.
    pub self_review: bool,
    /// What the find bar looks for in the focused editor's file.
    pub find: Option<Find>,
    pub mac: bool,
    /// The editor, or a page of the pull request view.
    pub view: View,
    /// An address to go to once the reviews are read, to find its number.
    pub wanted: Option<Route>,
    /// The file and line Files changed is at.
    pub at_file: Option<(String, Option<u32>)>,
    /// The line gone to last, in Files changed or the editor, is a removed
    /// one, numbered as the base has it.
    pub at_base: bool,
    /// Lines of a file, as it is now, that Files changed shows though
    /// they're away from its changes, since something went to them.
    pub revealed: HashMap<String, Vec<(u32, u32)>>,
    /// Files folded away in Files changed.
    pub folded: BTreeSet<String>,
    /// Whether Files changed shows its tree of files.
    pub file_tree: bool,
    /// What to say once the text being copied is on the clipboard.
    pub copied: Option<String>,
    /// Files changed shows only files whose path has this in it.
    pub file_filter: String,
    /// Files changed leaves out files marked viewed.
    pub hide_viewed: bool,
    /// Kinds of file, by extension, that Files changed leaves out.
    pub hidden_kinds: BTreeSet<String>,
    /// The toolbar menu that's open.
    pub menu: Option<Menu>,
    /// Counts going to a file or line, so going to the same one again
    /// scrolls to it again.
    pub jumps: u64,
    /// The agent session whose card is open, by its id.
    pub session_card: Option<String>,
    /// The conversation shows only what this agent session did.
    pub session_filter: Option<String>,
    /// What the editor's side bar shows: its folders, or the pull
    /// request's changes, as VS Code's GitHub Pull Requests.
    pub panel: Panel,
    /// How the editor shows a file's changes.
    pub diff: DiffOptions,
    /// Folders closed in the pull request's tree of changes.
    pub pull_closed: BTreeSet<String>,
    /// The side bar's list of changed files is folded away, for the Calls
    /// panel under it.
    pub pull_files_shut: bool,
    /// The pull request's changes as a flat list, not a tree.
    pub pull_list: bool,
    /// An address to open in a new browser tab.
    pub new_tab: Option<String>,
    /// Where things are defined in the checkout, and what each name means.
    pub symbols: Option<Known>,
    pub symbols_loading: bool,
    /// uh turned on or off in the editor; `None` leaves it to rb web.
    pub uh: Option<bool>,
    /// rb web was started with --uh, so uh is on until it's turned off.
    pub uh_started: bool,
    /// `rb config` leaves uh's extras in: the Calls panel, peek, go to
    /// definition and the uh button.
    pub uh_extras: bool,
    /// `rb config` leaves the Calls panel in.
    pub calls_panel: bool,
    pub calls: crate::calls::View,
    /// The word clicked in the editor: its other places light up, and F12
    /// goes to its definition.
    pub highlight: Option<Word>,
    /// A list of places open under a line of the editor, as VS Code's
    /// peek: a name's definitions.
    pub peek: Option<Peek>,
    /// A definition shown under its name's line.
    pub def_peek: Option<DefPeek>,
    /// The checkout's definitions as they were at the base, for removed
    /// lines, asked for the first time one is needed.
    pub base_symbols: Option<Known>,
    pub base_symbols_loading: bool,
    /// A go to definition or peek waiting for definitions to arrive, and
    /// whether it's a peek.
    pub pending_def: Option<(Word, bool)>,
    /// The view it was asked in. It's dropped when you've left that.
    pub pending_view: View,
    /// The line a go to definition or Back landed on, marked
    /// until you go on: its file, side and number.
    pub landed: Option<(String, Side, u32)>,
    /// Where the names in the review's files are defined.
    pub names: HashMap<Slot, Asked>,
    /// Goes up when `names` is let go, as [`Self::symbols_version`] does.
    pub names_version: u64,
    /// Goes up each time what's known of where things are defined is let go,
    /// so an answer asked for before that isn't taken for the new one.
    pub symbols_version: u64,
    /// The last time it was asked for failed.
    pub symbols_failed: bool,
    /// Where each go to definition came from, newest last.
    pub back: Vec<Back>,
    /// A line for the focused editor to scroll to, with the jump it's for.
    pub goto: Option<(String, u32, u64)>,
    /// The list's filter, as the search bar holds it; `None` until set,
    /// for the list that has reviews.
    pub pulls_query: Option<String>,
    /// The repository the list keeps to, or every one.
    pub pulls_repo: Option<String>,
    /// The search bar's suggestions show.
    pub pulls_suggest: bool,
    /// A menu open over the list.
    pub pulls_menu: Option<PullsMenu>,
    /// New review's list and what was typed.
    pub new_review: NewReview,
    /// The tag box is open, with what's typed in it.
    pub tag_editor: Option<String>,
    /// Finish your review is open.
    pub finish: Option<Finish>,
    /// A step on GitHub or the stack, waiting for a yes.
    pub pull_confirm: Option<PullConfirm>,
    /// The lists' order from the address: review numbers, first to last.
    pub pulls_order: Option<String>,
    /// The comments view's conversations, as last read.
    pub comments: Option<Result<crate::api::CommentsPage, String>>,
    /// Reviews folded in the comments view, by number.
    pub comments_folded: HashSet<u64>,
    /// Conversations folded there, by review number and comment.
    pub threads_folded: HashSet<(u64, u64)>,
    /// Conversations shown with more lines: above and below, and the hunk
    /// read with them.
    pub more_lines: HashMap<(u64, u64), (u32, u32, Option<crate::api::Hunk>)>,
    /// A reply being written in the comments view: review, comment, text.
    pub reply_in: Option<(u64, u64, String)>,
}

/// A menu over the list of reviews.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PullsMenu {
    /// Which repository the list keeps to.
    Repos,
    NewReview,
}

/// What New review adds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewReview {
    pub external: bool,
    /// A pull request's address, `owner/repo#12`, or a folder.
    pub target: String,
    pub adding: bool,
}

/// Finish your review, as GitHub's: a summary and a verdict.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Finish {
    /// COMMENT, APPROVE or REQUEST_CHANGES.
    pub event: String,
    pub body: String,
    pub sending: bool,
}

/// A step that reaches GitHub or rewrites branches, which asks first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PullConfirm {
    Close,
    Reopen,
    RebaseStack,
    MergeStack,
}

/// How many reviews each tab and each place would show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PullsCounts {
    pub own: usize,
    pub external: usize,
    pub open: usize,
    pub closed: usize,
    pub archived: usize,
}

/// The checkout's [`Symbols`], shared, and equal only to themselves, so
/// comparing states doesn't compare thousands of them.
#[derive(Debug, Clone)]
pub struct Known(pub Arc<Symbols>);

impl PartialEq for Known {
    fn eq(&self, other: &Known) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Known {}

/// A word of a file, at a line as the file is now (1-based), or for a
/// removed line, as it was at the base.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Word {
    pub path: String,
    pub line: u32,
    pub word: String,
    /// Base for a removed line: its line counts in the base's file, and its
    /// names mean what they meant before the change.
    pub side: Side,
    /// Where in the line it starts, in bytes, when that's known: two names
    /// on a line can be the same word, as in `Shop { name: name }`.
    pub col: Option<u32>,
}

/// A definition shown under the line its name is on, as ⌥-click shows it,
/// in Files changed and in the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefPeek {
    /// The name, and the line it was asked on.
    pub word: Word,
    pub places: Vec<Place>,
    pub why: Why,
    /// Where it's used, when it was asked on the definition itself; `None`
    /// until that's read.
    pub uses: Option<Option<Result<Uses, String>>>,
    /// Which of the places shows.
    pub at: usize,
    /// The file the shown place is in, once read.
    pub text: Option<Result<String, String>>,
}

/// Where Back returns to, after a go to definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Back {
    pub view: View,
    pub path: String,
    pub line: u32,
    /// The base's line for a removed one.
    pub side: Side,
}

const FINDING: &str = "Still finding where things are defined. One moment.";

/// Why a name has no definition: uh reads only the review's checkout, so a
/// name from a library, such as std's Duration, has none, and with uh off
/// rb only guesses by name.
pub fn not_found(word: &Word, symbols: &Symbols) -> String {
    if !symbols.failed.is_empty() {
        return format!(
            "No definition found for {}. {}, so rb only looked for a definition with this name.",
            word.word, symbols.failed
        );
    }
    let uh = if symbols.uh {
        "uh reads only the files in this review's checkout, so a name from a library or the standard library has no definition here."
    } else {
        "uh is off, so rb only looked for a definition with this name in the checkout. Turning uh on resolves names the way the compiler does, within the checkout."
    };
    format!("No definition found for {}. {uh}", word.word)
}

/// Places listed under a line of the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peek {
    pub path: String,
    pub line: u32,
    pub title: String,
    pub places: Vec<Place>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The definition's or the caller's name.
    pub name: String,
    pub path: String,
    pub line: u32,
    /// Base for a definition as a changed file had it before the change.
    pub side: Side,
}

/// What the editor's side bar shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Panel {
    /// The review's folders and files.
    #[default]
    Explorer,
    /// The pull request: its description, its changed files with a Viewed
    /// box each, and going back to the GitHub view.
    Pull,
}

/// How the editor shows a file's changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiffOptions {
    /// Old and new side by side, not one above the other, in the editor
    /// and in Files changed alike.
    pub split: bool,
    /// Only the changes and a few lines around them, not the whole file.
    pub changes_only: bool,
    /// Lines that differ only in spaces and tabs count as the same.
    pub hide_whitespace: bool,
    /// Leave the notes on what each hunk does and why out of Files changed.
    pub hide_annotations: bool,
}

impl State {
    /// What rb's reading of the code says of a word.
    pub fn said_of(&self, word: &Word) -> Said {
        let Some(col) = word.col else { return Said::Unread };
        let changed = self
            .detail()
            .is_some_and(|d| d.files.iter().any(|f| f.path == word.path));
        let slot = (word.side, (!changed).then(|| word.path.clone()));
        match self.names.get(&slot) {
            Some(Asked::Waiting) => Said::Waiting,
            Some(Asked::Here(names)) => names.0.at(&word.path, word.line, col),
            Some(Asked::Failed(_)) | None => Said::Unread,
        }
    }

    /// Whether a go to definition on a word leads anywhere, as far as that's
    /// known: with `None`, asking is the way to find out.
    pub fn leads(&self, word: &Word) -> Option<bool> {
        match self.said_of(word) {
            Said::Name(_, places) => Some(!places.is_empty()),
            Said::Waiting | Said::Unread | Said::Blank => None,
        }
    }

    pub fn new(mac: bool) -> State {
        State {
            panes: vec![Pane::default()],
            sidebar: true,
            file_tree: true,
            uh_extras: true,
            calls_panel: true,
            mac,
            ..State::default()
        }
    }

    /// The files Files changed shows, after its filters.
    pub fn shown_files<'a>(&self, detail: &'a crate::api::Detail) -> Vec<&'a crate::api::Change> {
        let filter = self.file_filter.trim().to_lowercase();
        detail
            .files
            .iter()
            .filter(|c| filter.is_empty() || c.path.to_lowercase().contains(&filter))
            .filter(|c| !(self.hide_viewed && c.seen))
            .filter(|c| !self.hidden_kinds.contains(&kind(&c.path)))
            .collect()
    }

    /// Every review, in either list and any repository.
    pub fn reviews_all(&self) -> &[crate::api::ReviewRow] {
        self.review_rows()
    }

    fn review_rows(&self) -> &[crate::api::ReviewRow] {
        match &self.reviews {
            Some(Ok(r)) => &r.reviews,
            _ => &[],
        }
    }

    /// The list's filter: as typed, or open self reviews, or open external
    /// ones when there are no self reviews but there are external ones.
    pub fn pulls_filter(&self) -> String {
        if let Some(q) = &self.pulls_query {
            return q.clone();
        }
        let rows = self.scoped();
        let own = rows
            .iter()
            .any(|r| !r.external() && r.status() == rb_query::Status::Open);
        let external = rows
            .iter()
            .any(|r| r.external() && r.status() == rb_query::Status::Open);
        if !own && external {
            "is:open is:external".into()
        } else {
            "is:open is:self".into()
        }
    }

    /// Reviews in the repository the list keeps to.
    fn scoped(&self) -> Vec<&crate::api::ReviewRow> {
        self.review_rows()
            .iter()
            .filter(|r| {
                self.pulls_repo
                    .as_deref()
                    .is_none_or(|repo| r.slug().eq_ignore_ascii_case(repo))
            })
            .collect()
    }

    /// The reviews the list shows, in the address's order when it has one.
    pub fn pulls_shown(&self) -> Vec<&crate::api::ReviewRow> {
        let query = rb_query::Query::parse(&self.pulls_filter());
        let shown: Vec<&crate::api::ReviewRow> =
            self.scoped().into_iter().filter(|r| query.matches(&r.item())).collect();
        match self.pulls_arranged(&shown) {
            Some(arranged) => arranged.order.iter().map(|i| shown[*i]).collect(),
            None => shown,
        }
    }

    /// What the address's order does to a list, when it has one.
    fn pulls_arranged(&self, shown: &[&crate::api::ReviewRow]) -> Option<rb_query::Arranged> {
        let order = self.pulls_order.as_deref()?;
        let numbers: Vec<u64> = shown.iter().map(|r| r.number).collect();
        Some(rb_query::arrange(&numbers, &rb_query::parse_order(order).0))
    }

    /// The order the list of reviews is in, when the address gave one: the
    /// numbers it placed, and those it skipped.
    pub fn pulls_order_note(&self) -> Option<(Vec<u64>, Vec<u64>, usize)> {
        let order = self.pulls_order.as_deref()?;
        let query = rb_query::Query::parse(&self.pulls_filter());
        let shown: Vec<&crate::api::ReviewRow> =
            self.scoped().into_iter().filter(|r| query.matches(&r.item())).collect();
        let arranged = self.pulls_arranged(&shown)?;
        let placed = arranged.order[..arranged.placed]
            .iter()
            .map(|i| shown[*i].number)
            .collect();
        Some((placed, arranged.skipped, rb_query::parse_order(order).1))
    }

    /// The tabs' counts, open reviews of each list, and how many each place
    /// would show with the rest of the filter as it is.
    pub fn pulls_counts(&self) -> PullsCounts {
        let query = rb_query::Query::parse(&self.pulls_filter());
        let scoped = self.scoped();
        let count = |q: &rb_query::Query| scoped.iter().filter(|r| q.matches(&r.item())).count();
        let open = rb_query::Query::parse("is:open");
        PullsCounts {
            own: count(&open.with_kind(Some(rb_query::Kind::Own))),
            external: count(&open.with_kind(Some(rb_query::Kind::External))),
            open: count(&query.with_status(rb_query::Status::Open)),
            closed: count(&query.with_status(rb_query::Status::Closed)),
            archived: count(&query.with_status(rb_query::Status::Archived)),
        }
    }

    /// Each repository with reviews, and its open ones.
    pub fn repositories(&self) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = Vec::new();
        for r in self.review_rows() {
            let slug = r.slug();
            let open = usize::from(r.status() == rb_query::Status::Open);
            match out.iter_mut().find(|(s, _)| s.eq_ignore_ascii_case(&slug)) {
                Some((_, n)) => *n += open,
                None => out.push((slug, open)),
            }
        }
        out.sort_by_key(|a| a.0.to_lowercase());
        out
    }

    /// What the search bar offers for what's typed in it.
    pub fn suggestions(&self) -> Vec<rb_query::Suggestion> {
        let items: Vec<rb_query::Item> = self.scoped().into_iter().map(|r| r.item()).collect();
        let typed = self.pulls_filter();
        rb_query::suggest(&typed, &items, 8)
    }

    /// Where the browser's address should say the window is.
    pub fn route(&self) -> Route {
        let row = self.review.as_deref().and_then(|n| self.review_row(n));
        let number = row.map(|r| r.number);
        let repo = row.map(crate::api::ReviewRow::slug).filter(|s| !s.is_empty());
        match self.view {
            View::Editor if self.panel == Panel::Pull && number.is_some_and(|n| n > 0) => Route {
                view: View::Editor,
                number,
                file: self.shown_path().map(String::from),
                line: None,
                repo,
                query: None,
                order: None,
            },
            View::Pulls | View::Comments => Route {
                view: self.view,
                repo: self.pulls_repo.clone(),
                query: self.pulls_query.clone(),
                order: self.pulls_order.clone(),
                ..Route::default()
            },
            View::Editor => Route {
                view: self.view,
                ..Route::default()
            },
            view => match number.filter(|n| *n > 0) {
                Some(number) => Route {
                    view,
                    number: Some(number),
                    file: self.at_file.as_ref().map(|(f, _)| f.clone()),
                    // An address counts lines as the file is now.
                    line: self.at_file.as_ref().and_then(|(_, l)| *l).filter(|_| !self.at_base),
                    repo,
                    query: None,
                    order: None,
                },
                None => Route::default(),
            },
        }
    }

    /// The review with rb's number `n`.
    pub fn numbered(&self, n: u64) -> Option<&crate::api::ReviewRow> {
        match &self.reviews {
            Some(Ok(r)) => r.reviews.iter().find(|r| r.number == n),
            _ => None,
        }
    }

    pub fn detail(&self) -> Option<&Detail> {
        self.detail.as_ref().and_then(|d| d.as_ref().ok())
    }

    pub fn shown(&self) -> Option<&Tab> {
        self.panes.get(self.focused).and_then(Pane::shown)
    }

    pub fn shown_path(&self) -> Option<&str> {
        match self.shown()? {
            Tab::File(path) => Some(path),
            Tab::Context => None,
        }
    }

    /// The overlay's rows, as they show.
    pub fn rows(&self) -> Vec<Row> {
        match &self.overlay {
            Some(Overlay::Commands { query, .. }) => {
                let mut hits: Vec<(i64, Command)> = Command::ALL
                    .iter()
                    .filter(|c| self.uh_extras || **c != Command::ToggleUh)
                    .filter(|c| !self.piece || c.in_piece())
                    .filter_map(|c| score(query, c.label()).map(|s| (s, *c)))
                    .collect();
                hits.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
                hits.into_iter()
                    .map(|(_, c)| Row {
                        label: c.label().into(),
                        detail: c.keys(self.mac).into(),
                        pick: Pick::Command(c),
                    })
                    .collect()
            }
            Some(Overlay::Files { query, .. }) => {
                let Some(detail) = self.detail() else {
                    return Vec::new();
                };
                let changed: HashMap<&str, &str> = detail
                    .files
                    .iter()
                    .map(|c| (c.path.as_str(), c.status.letter()))
                    .collect();
                let mut hits: Vec<(i64, &String)> = detail
                    .tree
                    .iter()
                    .filter_map(|path| {
                        let name = path.rsplit('/').next().unwrap_or(path);
                        let best = score(query, name).map(|s| s + 1000).or_else(|| score(query, path))?;
                        // Changed files first when nothing's typed.
                        let bonus = if changed.contains_key(path.as_str()) { 500 } else { 0 };
                        Some((best + bonus, path))
                    })
                    .collect();
                hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
                hits.into_iter()
                    .take(200)
                    .map(|(_, path)| Row {
                        label: path.rsplit('/').next().unwrap_or(path).to_string(),
                        detail: format!(
                            "{}{}",
                            path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or(""),
                            changed.get(path.as_str()).map(|l| format!("  {l}")).unwrap_or_default()
                        ),
                        pick: Pick::File(path.clone()),
                    })
                    .collect()
            }
            Some(Overlay::Reviews { query, .. }) => {
                let Some(Ok(reviews)) = &self.reviews else {
                    return Vec::new();
                };
                // A number typed is that review, ahead of the rest.
                let number: Option<u64> = query.trim().trim_start_matches('#').parse().ok();
                let mut list: Vec<&crate::api::ReviewRow> = reviews
                    .reviews
                    .iter()
                    .filter(|r| {
                        Some(r.number) == number || score(query, &format!("{} {}", r.label(), r.name)).is_some()
                    })
                    .collect();
                list.sort_by_key(|r| Some(r.number) != number);
                list.into_iter()
                    .map(|r| Row {
                        label: r.label(),
                        detail: {
                            let mut bits = vec![r.github().unwrap_or_else(|| r.name.clone())];
                            if let Some(open) = r.open.filter(|n| *n > 0) {
                                bits.push(format!("{open} to look at"));
                            }
                            if r.new > 0 {
                                bits.push(format!("{} new", r.new));
                            }
                            if r.comments > 0 {
                                bits.push(plural(r.comments, "comment"));
                            }
                            bits.join(" · ")
                        },
                        pick: Pick::Review(r.name.clone()),
                    })
                    .collect()
            }
            Some(Overlay::Remove { review, .. }) => {
                let row = self.review_row(review);
                vec![
                    Row {
                        label: format!("Remove {}", row.map_or_else(|| review.clone(), |r| r.label())),
                        detail: if row.is_some_and(|r| r.local) {
                            "Only rb's marks and comments go; your files stay".into()
                        } else {
                            "Deletes its folder, with any changes you made in it".into()
                        },
                        pick: Pick::Remove(review.clone()),
                    },
                    Row {
                        label: "Cancel".into(),
                        detail: String::new(),
                        pick: Pick::Cancel,
                    },
                ]
            }
            Some(Overlay::Editors { .. }) => self
                .editors()
                .iter()
                .map(|(pane, tab)| Row {
                    label: tab.title(),
                    detail: match tab {
                        Tab::File(path) => path.clone(),
                        Tab::Context => String::new(),
                    } + &if self.panes.len() > 1 {
                        format!("  · group {}", pane + 1)
                    } else {
                        String::new()
                    },
                    pick: Pick::Editor(*pane, tab.clone()),
                })
                .collect(),
            None => Vec::new(),
        }
    }

    pub fn selected(&self) -> usize {
        match &self.overlay {
            Some(Overlay::Commands { selected, .. })
            | Some(Overlay::Files { selected, .. })
            | Some(Overlay::Reviews { selected, .. })
            | Some(Overlay::Editors { selected })
            | Some(Overlay::Remove { selected, .. }) => *selected,
            None => 0,
        }
    }

    /// The switcher's row for a review.
    pub fn review_row(&self, name: &str) -> Option<&crate::api::ReviewRow> {
        match &self.reviews {
            Some(Ok(r)) => r.reviews.iter().find(|r| r.name == name),
            _ => None,
        }
    }

    /// Threads someone else answered since you last did, or acked.
    pub fn new_comments(&self) -> usize {
        self.detail().map_or(0, |d| d.comments.iter().filter(|c| c.new).count())
    }

    pub fn open_comments(&self) -> usize {
        self.detail().map_or(0, |d| {
            d.comments.iter().filter(|c| !c.resolved && !c.untouched_note()).count()
        })
    }

    /// Open editors, the most recently shown first, as ⌃Tab lists them.
    pub fn editors(&self) -> Vec<(usize, Tab)> {
        let mut all = self.recent.clone();
        for (i, pane) in self.panes.iter().enumerate() {
            for tab in &pane.tabs {
                let at = (i, tab.clone());
                if !all.contains(&at) {
                    all.push(at);
                }
            }
        }
        all
    }

    /// Whether go to definition comes from uh: as the editor set it, else
    /// as rb web last answered, else off, as rb web starts.
    pub fn uh_on(&self) -> bool {
        self.uh
            .or_else(|| self.symbols.as_ref().map(|k| k.0.uh))
            .unwrap_or(self.uh_started)
    }

    /// Whether the Calls panel is offered at all.
    pub fn has_calls(&self) -> bool {
        self.uh_extras && self.calls_panel
    }

    /// The file the Calls panel's This file is about: the one Files changed
    /// is showing, or the one open in the editor.
    pub fn calls_file(&self) -> Option<&str> {
        if self.view == View::Editor {
            return self.shown_path();
        }
        let detail = self.detail()?;
        let shown = self.shown_files(detail);
        let there = |path: &str| shown.iter().any(|f| f.path == path);
        self.calls
            .file
            .as_deref()
            .filter(|f| there(f))
            .or(self.at_file.as_ref().map(|(f, _)| f.as_str()).filter(|f| there(f)))
            .or_else(|| shown.first().map(|f| f.path.as_str()))
    }

    /// The Calls panel's answer for what it shows now, once there is one.
    pub fn calls_slot(&self) -> Option<&crate::calls::Slot> {
        self.calls.slots.get(match self.calls.scope {
            Scope::Review => "",
            Scope::File => self.calls_file()?,
        })
    }

    /// The Calls panel's rows.
    pub fn calls_rows(&self) -> Vec<crate::calls::Row> {
        let Some(Ok(panel)) = self.calls_slot().and_then(|s| s.panel.as_ref()) else {
            return Vec::new();
        };
        match self.calls.scope {
            Scope::File => crate::calls::file_rows(&panel.0, &self.calls),
            Scope::Review => crate::calls::review_rows(&panel.0, &self.calls, &self.pull_closed),
        }
    }

    fn remember(&mut self) {
        let Some(tab) = self.shown().cloned() else { return };
        let at = (self.focused, tab);
        self.recent.retain(|r| *r != at);
        self.recent.insert(0, at);
    }

    fn forget_missing(&mut self) {
        let panes = self.panes.clone();
        self.recent
            .retain(|(pane, tab)| panes.get(*pane).is_some_and(|p| p.tabs.contains(tab)));
    }
}

/// A row the overlay lists, and what picking it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub detail: String,
    pub pick: Pick,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Command(Command),
    File(String),
    Review(String),
    Editor(usize, Tab),
    Remove(String),
    Cancel,
}

#[derive(Debug, Clone, PartialEq)]
// A review's detail rides in an action once, as it arrives; boxing it buys nothing.
#[allow(clippy::large_enum_variant)]
pub enum Action {
    /// Go where an address says: at start, and when the browser goes back
    /// or forward.
    Navigate(Route),
    /// Show the editor or a page of the pull request view, for the open
    /// review.
    ShowView(View),
    /// Open a review in the pull request view, from the list.
    OpenPull(String),
    /// Go to a file in Files changed, at a line.
    JumpTo(String, Option<u32>),
    /// Go back to the editor, on a file.
    OpenInEditor(String),
    /// The editor in pull request mode, as pressing `.` on GitHub: the
    /// pull request's changes in the side bar and the file at hand open.
    /// In a new browser tab with `true`, as `>`.
    OpenPullMode(bool),
    /// The browser opened the new tab.
    TabOpened,
    /// Show this in the side bar; the one already shown hides it.
    ShowPanel(Panel),
    /// How the editor shows changes.
    SetDiff(DiffOptions),
    /// Open or close a folder in the pull request's tree of changes.
    TogglePullFolder(String),
    /// Fold the side bar's list of changed files away, or open it.
    TogglePullFiles,
    /// Close every folder there, or open them all again.
    CollapsePullFolders,
    /// The pull request's changes as a flat list, or as a tree.
    SetPullList(bool),
    /// rb web's answer to where things are defined.
    /// Which side, and which file or all of the review's; the review and
    /// [`State::names_version`] when it was asked; the answer.
    NamesLoaded(Slot, String, u64, Result<Names, String>),
    UsesLoaded(Word, Result<Uses, String>),
    /// Goes to a line that uses the definition a peek lists the uses of.
    GoToUse(usize),
    /// The review, [`State::symbols_version`] when it was asked, the answer.
    SymbolsLoaded(String, u64, Result<Symbols, String>),
    /// A word was clicked in the editor, or the click was elsewhere.
    HighlightWord(Option<Word>),
    /// Go to where a word is defined, as F12 and ⌘-click.
    GoToDefinition(Word),
    /// Ask uh where things are defined, or only guess by name.
    SetUh(bool),
    /// The Files or Calls tab, or in the editor, the CALLS section open or
    /// closed.
    ShowCalls(bool),
    CallsScope(Scope),
    CallsTests(Tests),
    CallsChangedOnly(bool),
    /// Open a row of the Calls panel, or close it, by its key.
    CallsToggle(String),
    /// The file Files changed is showing, as it scrolls.
    CallsFile(String),
    /// rb web's answer for the Calls panel: a review, its version, and the
    /// file it's for or "" for all of them.
    CallsLoaded(String, u64, String, Result<crate::calls::Panel, String>),
    /// Go to the code a row of the Calls panel names, by the row's key,
    /// leaving Back to return to the file and line given.
    CallsGo(String, Option<(String, u32)>),
    /// What `rb config` and rb web's own options allow.
    Settings {
        terminal: bool,
        uh: bool,
        uh_extras: bool,
        calls_panel: bool,
    },
    /// Go to a line of a file, from a peek's list.
    GoToLine(String, u32),
    ClosePeek,
    /// Show where a word is defined under its line, as ⌥-click and ⌥F12.
    PeekDefinition(Word),
    /// The file a peek's place is in, read.
    DefPeekText(String, Side, Result<String, String>),
    /// Show another of a peek's places.
    DefPeekPick(usize),
    /// Go to the definition the peek shows.
    DefPeekGo,
    CloseDefPeek,
    /// Back to where the last go to definition left from, as ⌃-.
    GoBack,
    /// To Files changed, where a go to definition left it if one did.
    BackToFiles,
    /// The definitions as they were at the base, for removed lines.
    BaseSymbolsLoaded(String, u64, Result<Symbols, String>),
    /// Say something in the status bar.
    Notice(String),
    /// Fold a file away in Files changed, or open it again.
    FoldFile(String),
    /// Show or hide Files changed's tree of files.
    ToggleFileTree,
    /// Files changed's filter field changed.
    FilterFiles(String),
    ToggleHideViewed,
    /// Shows or leaves out a kind of file, by extension.
    ToggleKind(String),
    /// Opens a toolbar menu, or closes it with `None`.
    ShowMenu(Option<Menu>),
    /// Opens an agent session's card, by its id, or closes it with `None`.
    ShowSession(Option<String>),
    /// Shows only what one agent session did, or everything with `None`.
    FilterSession(Option<String>),
    /// Start a comment on the whole pull request, at the foot of its
    /// conversation.
    StartPullComment,
    /// The list's search bar changed.
    PullsQuery(String),
    /// A suggestion was picked: the bar takes it.
    PullsPick(rb_query::Suggestion),
    /// Shows the search bar's suggestions, or hides them.
    PullsSuggest(bool),
    /// The Self reviews or External reviews tab.
    PullsKind(rb_query::Kind),
    /// Open, Closed or Archived.
    PullsStatus(rb_query::Status),
    /// Keep the list to a repository, or show every one.
    PullsRepo(Option<String>),
    PullsMenu(Option<PullsMenu>),
    /// The list of every review with this tag, from a tag's chip.
    FilterTag(String, String),
    /// New review's list: external, or self.
    NewReviewExternal(bool),
    NewReviewTarget(String),
    AddReview,
    ReviewAdded(Result<serde_json::Value, String>),
    /// Opens the tag box, or closes it with `None`; what's typed in it.
    TagEditor(Option<String>),
    AddTag(String),
    RemoveTag(String, String),
    /// Moves the open review to self or external.
    SetKind(String),
    /// Puts the open review away, or brings it back with `true`.
    Archive(bool),
    /// Asks before a step on GitHub or the stack, or stops asking.
    AskPull(Option<PullConfirm>),
    /// Does the step asked about.
    ConfirmPull,
    /// Opens Finish your review with a verdict, or closes it.
    Finish(Option<String>),
    FinishBody(String),
    SubmitReview,
    /// Goes up or down the stack the open review is in.
    StackMove(i32),
    /// A change rb web made, and what to say when it worked.
    Said(Result<serde_json::Value, String>, String),
    /// The comments view, or back to the list of reviews.
    ShowComments(bool),
    CommentsLoaded(Result<crate::api::CommentsPage, String>),
    /// Folds a review in the comments view, or opens it.
    FoldReview(u64),
    /// Folds a conversation there, or opens it.
    FoldThread(u64, u64),
    /// Opens every review and conversation there, or folds them all.
    FoldAll(bool),
    /// Shows more lines above a conversation's hunk, or below it.
    MoreLines(u64, u64, bool),
    HunkLoaded(u64, u64, Result<crate::api::Hunk, String>),
    /// Drops the order the address gave.
    UsualOrder,
    /// Starts a reply in the comments view, or stops.
    ReplyIn(Option<(u64, u64)>),
    ReplyInText(String),
    SendReplyIn,
    /// Resolves a conversation in the comments view, or opens it again.
    ResolveIn(u64, u64, bool),
    /// A change from the comments view, done.
    ChangedIn(Result<serde_json::Value, String>),
    Load,
    Loaded(Result<Reviews, String>),
    /// rb web says a review changed.
    Changed(String),
    OpenReview(String),
    DetailLoaded(String, Result<Detail, String>),
    TextLoaded {
        review: String,
        path: String,
        side: Side,
        hash: String,
        text: Result<String, String>,
    },
    ToggleFolder(String),
    /// Opens a file in the focused group, or shows it where it's open.
    OpenFile(String),
    ShowAbout,
    ShowTab {
        pane: usize,
        index: usize,
    },
    CloseTab {
        pane: usize,
        index: usize,
    },
    CloseEditor,
    SplitRight,
    FocusPane(usize),
    ToggleSidebar,
    ToggleTerminal,
    AllowTerminal(bool),
    NextChange,
    /// Opens an overlay; ⌃Tab again moves down its list.
    ShowCommands,
    ShowFiles,
    ShowReviews,
    ShowEditors,
    Query(String),
    Move(i32),
    Choose,
    /// Picks a row by its place in the list.
    ChooseRow(usize),
    Run(Command),
    Dismiss,
    /// Starts a comment on lines of a file.
    StartComment {
        path: String,
        side: Side,
        from: u32,
        line: u32,
    },
    StartReply(u64),
    Compose(String),
    Send,
    Written(Result<(), String>),
    Resolve(u64, bool),
    /// Accept or dismiss a comment from a self-review, or take the call back.
    Judge(u64, Option<Verdict>),
    /// Marks a thread as read, or as new again.
    Ack(u64, bool),
    /// Asks before removing a review.
    AskRemove(String),
    /// Removes a review, once asked.
    RemoveReview(String),
    Removed(String, Result<(), String>),
    MarkSeen(Vec<String>, bool),
    AttachNote {
        title: String,
        body: String,
    },
    AttachLink(String),
    Detach(u64),
    PromptLoaded(Result<String, String>),
    /// Puts text on the clipboard, and says so.
    Copy {
        text: String,
        notice: String,
    },
    /// The window copied the prompt.
    Copied,
    /// Opens the find bar, or focuses it again.
    ShowFind,
    FindQuery(String),
    /// To the next match, or back with a negative count.
    FindMove(i32),
}

/// The editor's reducer, over `rb web`'s API.
pub struct Editor {
    api: Api,
}

impl Editor {
    pub fn new(api: Api) -> Editor {
        Editor { api }
    }

    /// The comments view's conversations, for the list's filter, its
    /// repository and its order.
    fn load_comments(&self, state: &State) -> Effect<Action> {
        let mut query = state.pulls_filter();
        if let Some(repo) = &state.pulls_repo {
            query = format!("{query} repo:{repo}");
        }
        let order = state.pulls_order.clone().unwrap_or_default();
        let api = self.api.clone();
        Effect::future(async move { Action::CommentsLoaded(api.comments(&query, &order).await) })
            .cancellable("comments", true)
    }

    fn load_reviews(&self) -> Effect<Action> {
        let api = self.api.clone();
        Effect::future(async move { Action::Loaded(api.reviews().await) }).cancellable("reviews", true)
    }

    fn load_detail(&self, name: String) -> Effect<Action> {
        let api = self.api.clone();
        Effect::future(async move {
            let detail = api.review(&name).await;
            Action::DetailLoaded(name, detail)
        })
        .cancellable("detail", true)
    }

    /// Reads what's missing of the files the panes show.
    fn read_shown(&self, state: &mut State) -> Effect<Action> {
        let Some(review) = state.review.clone() else {
            return Effect::none();
        };
        let Some(detail) = state.detail().cloned() else {
            return Effect::none();
        };
        let mut shown: BTreeSet<String> = state
            .panes
            .iter()
            .filter_map(|p| match p.shown()? {
                Tab::File(path) => Some(path.clone()),
                Tab::Context => None,
            })
            .collect();
        // Files changed shows every file's diff, and the conversation the
        // lines each thread is on.
        match state.view {
            View::Files => shown.extend(detail.files.iter().map(|c| c.path.clone())),
            View::Conversation => shown.extend(detail.comments.iter().map(|c| c.path.clone())),
            _ => {}
        }
        let mut effects = Vec::new();
        for path in shown {
            let change = detail.change(&path);
            let hash = change.map(|c| c.hash.clone()).unwrap_or_default();
            let text = state.texts.entry(path.clone()).or_default();
            if text.hash != hash {
                *text = Text {
                    hash: hash.clone(),
                    ..Text::default()
                };
            }
            let deleted = change.is_some_and(|c| c.status == crate::api::Status::Deleted);
            let added = change.is_some_and(|c| c.status == crate::api::Status::Added);
            let mut want = Vec::new();
            if text.head.is_none() {
                if deleted {
                    text.head = Some(Ok(String::new()));
                } else {
                    want.push((Side::Head, path.clone()));
                }
            }
            if text.base.is_none() {
                // A file the review doesn't change has no base to read.
                match change {
                    None => {}
                    Some(_) if added => text.base = Some(Ok(String::new())),
                    Some(c) => want.push((Side::Base, c.from.clone().unwrap_or_else(|| path.clone()))),
                }
            }
            for (side, at) in want {
                let api = self.api.clone();
                let (review, path, hash) = (review.clone(), path.clone(), hash.clone());
                effects.push(Effect::future(async move {
                    let text = api.file(&review, &at, side).await;
                    Action::TextLoaded {
                        review,
                        path,
                        side,
                        hash,
                        text,
                    }
                }));
            }
        }
        Effect::merge(effects)
    }

    /// A write that says what it did when it's done.
    fn write_saying(&self, state: &State, write: Write, ok: String) -> Effect<Action> {
        let Some(review) = state.review.clone() else {
            return Effect::none();
        };
        let api = self.api.clone();
        Effect::future(async move { Action::Said(api.write(&review, &write).await, ok) })
    }

    fn write(&self, state: &State, write: Write) -> Effect<Action> {
        let Some(review) = state.review.clone() else {
            return Effect::none();
        };
        let api = self.api.clone();
        Effect::future(async move { Action::Written(api.write(&review, &write).await.map(|_| ())) })
    }

    fn open(&self, state: &mut State, tab: Tab) -> Effect<Action> {
        if state.panes.is_empty() {
            state.panes.push(Pane::default());
        }
        state.focused = state.focused.min(state.panes.len() - 1);
        let pane = &mut state.panes[state.focused];
        match pane.tabs.iter().position(|t| *t == tab) {
            Some(i) => pane.active = i,
            None => {
                let at = (pane.active + 1).min(pane.tabs.len());
                pane.tabs.insert(at, tab.clone());
                pane.active = at;
            }
        }
        if let Tab::File(path) = &tab {
            // Its folders open in the tree, as VS Code reveals a file.
            let mut dir = String::new();
            for part in path.split('/').collect::<Vec<_>>().iter().rev().skip(1).rev() {
                if !dir.is_empty() {
                    dir.push('/');
                }
                dir.push_str(part);
                state.open_folders.insert(dir.clone());
            }
        }
        state.overlay = None;
        state.remember();
        self.read_shown(state)
    }

    fn run(&self, state: &mut State, command: Command) -> Effect<Action> {
        state.overlay = None;
        match command {
            Command::OpenFile => self.reduce(state, Action::ShowFiles),
            Command::SwitchReview => self.reduce(state, Action::ShowReviews),
            Command::About => self.reduce(state, Action::ShowAbout),
            Command::SplitRight => self.reduce(state, Action::SplitRight),
            Command::CloseEditor => self.reduce(state, Action::CloseEditor),
            Command::ToggleSidebar => self.reduce(state, Action::ToggleSidebar),
            Command::ToggleTerminal => self.reduce(state, Action::ToggleTerminal),
            Command::NextChange => self.reduce(state, Action::NextChange),
            Command::MarkSeen => match state.shown_path() {
                Some(path) => {
                    let path = path.to_string();
                    self.reduce(state, Action::MarkSeen(vec![path], false))
                }
                None => Effect::none(),
            },
            Command::MarkAllSeen => self.reduce(state, Action::MarkSeen(Vec::new(), false)),
            Command::CopyPrompt if state.piece => self.write(state, Write::Give),
            Command::CopyPrompt => {
                let Some(review) = state.review.clone() else {
                    return Effect::none();
                };
                state.self_review = false;
                let api = self.api.clone();
                Effect::future(async move { Action::PromptLoaded(api.prompt(&review).await) })
            }
            Command::CopySelfReview => {
                let Some(review) = state.review.clone() else {
                    return Effect::none();
                };
                state.self_review = true;
                let api = self.api.clone();
                Effect::future(async move { Action::PromptLoaded(api.self_review(&review).await) })
            }
            Command::CopyLink => {
                let row = state.review.as_deref().and_then(|n| state.review_row(n));
                match row.and_then(|r| r.link.clone()) {
                    Some(link) => self.reduce(
                        state,
                        Action::Copy {
                            text: link.clone(),
                            notice: format!("Copied {link}."),
                        },
                    ),
                    None => Effect::none(),
                }
            }
            Command::Refresh => self.reduce(state, Action::Load),
            Command::Find => self.reduce(state, Action::ShowFind),
            Command::RemoveReview => match state.review.clone() {
                Some(name) => self.reduce(state, Action::AskRemove(name)),
                None => Effect::none(),
            },
            Command::OpenAsPullRequest => self.reduce(state, Action::ShowView(View::Conversation)),
            Command::ShowPullRequests => self.reduce(state, Action::ShowView(View::Pulls)),
            Command::BackToCode => self.reduce(state, Action::ShowView(View::Editor)),
            Command::ToggleUh => {
                let on = state.uh_on();
                self.reduce(state, Action::SetUh(!on))
            }
        }
    }
}

impl Reducer for Editor {
    type State = State;
    type Action = Action;

    fn reduce(&self, state: &mut State, action: Action) -> Effect<Action> {
        let effect = self.step(state, action);
        // The editor asks where things are defined once it shows.
        let symbols = self.load_symbols(state);
        let calls = self.load_calls(state);
        let names = self.load_names(state);
        effect.and(symbols).and(calls).and(names)
    }
}

/// What a go to definition finds.
enum Looked {
    /// It isn't known yet: the jump waits for this.
    Wait(Box<Effect<Action>>),
    Found(Why, Vec<Place>),
    /// It's on the definition itself.
    Itself,
}

impl Editor {
    fn load_symbols(&self, state: &mut State) -> Effect<Action> {
        // After a failure, only another go to definition asks again.
        if state.view != View::Editor || state.symbols_failed {
            return Effect::none();
        }
        self.load_symbols_now(state)
    }

    /// Reads where the names in the review's files are defined as soon as its
    /// code shows, so a jump needn't wait: all the changed files' at once, and
    /// any other file's when the editor opens it.
    fn load_names(&self, state: &mut State) -> Effect<Action> {
        if !state.uh_extras || !matches!(state.view, View::Files | View::Editor) {
            return Effect::none();
        }
        let (Some(review), Some(detail)) = (state.review.clone(), state.detail()) else {
            return Effect::none();
        };
        let mut wanted: Vec<Slot> = vec![(Side::Head, None), (Side::Base, None)];
        if state.view == View::Editor
            && let Some(path) = state.shown_path()
            && !detail.files.iter().any(|f| f.path == path)
        {
            wanted.push((Side::Head, Some(path.to_string())));
        }
        wanted.retain(|slot| !state.names.contains_key(slot));
        let version = state.names_version;
        Effect::merge(wanted.into_iter().map(|slot| {
            state.names.insert(slot.clone(), Asked::Waiting);
            let (api, review) = (self.api.clone(), review.clone());
            Effect::future(async move {
                let names = api.names(&review, slot.1.as_deref(), slot.0).await;
                Action::NamesLoaded(slot, review, version, names)
            })
        }))
    }

    /// Finds what a word is defined by. rb's own reading of the code comes
    /// first; uh, or a search by name, answers for files it doesn't read.
    fn look_up(&self, state: &mut State, word: &Word, peek: bool) -> Looked {
        let said = state.said_of(word);
        let place = |at: At, detail: Option<&Detail>| Place {
            // At the base, a file the review doesn't change is the one there
            // is now.
            side: match detail.and_then(|d| d.files.iter().find(|f| f.path == at.0)) {
                Some(f) if word.side == Side::Base && f.status != crate::api::Status::Added => Side::Base,
                _ => Side::Head,
            },
            name: at.4,
            path: at.0,
            line: at.1,
        };
        match said {
            Said::Waiting => {
                state.pending_def = Some((word.clone(), peek));
                state.pending_view = state.view;
                return Looked::Wait(Box::new(Effect::none()));
            }
            Said::Name(Why::Sure, places) => {
                let itself = |at: &At| at.0 == word.path && at.1 == word.line && Some(at.2) == word.col;
                if places.iter().all(itself) {
                    return Looked::Itself;
                }
                let detail = state.detail();
                return Looked::Found(Why::Sure, places.into_iter().map(|at| place(at, detail)).collect());
            }
            Said::Name(Why::Outside, _) => return Looked::Found(Why::Outside, Vec::new()),
            Said::Name(why, places) => {
                // uh may know what this didn't work out.
                let known = if word.side == Side::Base {
                    &state.base_symbols
                } else {
                    &state.symbols
                };
                if let Some(Known(symbols)) = known.clone()
                    && symbols.resolved(&word.path, word.line, &word.word).is_some()
                {
                    return Looked::Found(Why::Sure, Self::definitions(state, &symbols, word));
                }
                let detail = state.detail();
                return Looked::Found(why, places.into_iter().map(|at| place(at, detail)).collect());
            }
            Said::Unread | Said::Blank => {}
        }
        let (symbols, effect) = self.symbols_for(state, word, peek);
        let Some(symbols) = symbols else {
            return Looked::Wait(Box::new(effect));
        };
        let resolved = symbols.resolved(&word.path, word.line, &word.word).is_some();
        let found = Self::definitions(state, &symbols, word);
        Looked::Found(if resolved { Why::Sure } else { Why::ByName }, found)
    }

    /// Shows where the definition a word is on is used.
    fn show_uses(&self, state: &mut State, word: Word) -> Effect<Action> {
        let (Some(review), Some(col)) = (state.review.clone(), word.col) else {
            return Effect::none();
        };
        state.def_peek = Some(DefPeek {
            word: word.clone(),
            places: Vec::new(),
            why: Why::Sure,
            uses: Some(None),
            at: 0,
            text: None,
        });
        let api = self.api.clone();
        Effect::future(async move {
            let uses = api.uses(&review, &word.path, word.line, col, word.side).await;
            Action::UsesLoaded(word, uses)
        })
        .cancellable("uses", true)
    }

    /// [`Self::load_symbols`] in any view, as a go to definition in Files
    /// changed asks.
    fn load_symbols_now(&self, state: &mut State) -> Effect<Action> {
        if !state.uh_extras || state.symbols.is_some() || state.symbols_loading || state.detail().is_none() {
            return Effect::none();
        }
        let Some(name) = state.review.clone() else {
            return Effect::none();
        };
        state.symbols_loading = true;
        let api = self.api.clone();
        let (uh, version) = (state.uh, state.symbols_version);
        Effect::future(async move {
            let symbols = api.symbols(&name, uh).await;
            Action::SymbolsLoaded(name, version, symbols)
        })
        .cancellable("symbols", true)
    }

    /// Asks for what the Calls panel shows, when it shows and there's no
    /// answer yet for the review as it is.
    fn load_calls(&self, state: &mut State) -> Effect<Action> {
        let showing = match state.view {
            View::Files => state.file_tree,
            View::Editor => state.sidebar && state.panel == Panel::Pull,
            _ => false,
        };
        if !(showing && state.calls.shown && state.has_calls() && state.uh_on()) || state.detail().is_none() {
            return Effect::none();
        }
        let key = match state.calls.scope {
            Scope::Review => String::new(),
            Scope::File => match state.calls_file() {
                Some(path) => path.to_string(),
                None => return Effect::none(),
            },
        };
        let Some(name) = state.review.clone() else {
            return Effect::none();
        };
        let version = state.calls.version;
        match state.calls.slots.get_mut(&key) {
            Some(slot) if slot.asked == version => return Effect::none(),
            Some(slot) => slot.asked = version,
            None => {
                let slot = crate::calls::Slot {
                    panel: None,
                    asked: version,
                };
                state.calls.slots.insert(key.clone(), slot);
            }
        }
        let api = self.api.clone();
        Effect::future(async move {
            let path = (!key.is_empty()).then_some(key.as_str());
            let panel = api.calls(&name, path).await;
            Action::CallsLoaded(name, version, key, panel)
        })
    }

    /// Has Files changed show a definition's lines, and the few above them,
    /// when the diff leaves them out. A long one shows its start.
    fn reveal(state: &mut State, path: &str, line: u32, end: u32) {
        let lines = (line.saturating_sub(3).max(1), end.clamp(line, line + 40));
        let shown = state.revealed.entry(path.to_string()).or_default();
        if !shown.iter().any(|(a, b)| *a <= lines.0 && lines.1 <= *b) {
            shown.push(lines);
        }
    }

    /// Goes to a definition the Calls panel lists. A removed one is a
    /// removed line of the diff, in Files changed and in the editor alike.
    fn go_to_call(&self, state: &mut State, key: String, from: Option<(String, u32)>) -> Effect<Action> {
        let Some(crate::calls::What::Node(i)) = state.calls_rows().into_iter().find(|r| r.key == key).map(|r| r.what)
        else {
            return Effect::none();
        };
        let Some(Ok(panel)) = state.calls_slot().and_then(|s| s.panel.clone()) else {
            return Effect::none();
        };
        let node = &panel.0.nodes[i];
        let removed = node.edit == Some(crate::calls::Edit::Removed);
        state.calls.at = Some(crate::calls::At {
            key,
            file: node.file.clone(),
            line: node.line,
            name: node.name.clone(),
        });
        let from = from.or_else(|| {
            // Where the editor last went, or the name last clicked in it.
            let path = state.shown_path()?;
            let line = match (&state.goto, &state.highlight) {
                (Some((file, line, _)), _) if file == path => *line,
                (_, Some(word)) if word.path == path => word.line,
                _ => 1,
            };
            Some((path.to_string(), line))
        });
        let (path, line) = from.unwrap_or_else(|| (node.file.clone(), 1));
        let word = Word {
            path,
            line,
            word: node.name.clone(),
            side: Side::Head,
            col: None,
        };
        let place = Place {
            name: node.name.clone(),
            path: node.file.clone(),
            line: node.line,
            side: if removed && state.view == View::Files {
                Side::Base
            } else {
                Side::Head
            },
        };
        if state.view == View::Files && !removed {
            Self::reveal(state, &node.file, node.line, node.end);
        }
        let effect = self.go_to_place(state, &word, place);
        state.at_base = removed;
        effect
    }

    /// Opens a file in the focused editor and scrolls it to a line.
    fn go_to(&self, state: &mut State, path: String, line: u32) -> Effect<Action> {
        state.peek = None;
        state.at_base = false;
        state.jumps += 1;
        state.goto = Some((path.clone(), line, state.jumps));
        state.landed = Some((path.clone(), Side::Head, line));
        self.open(state, Tab::File(path))
    }

    /// The definitions a word names, leaving out the one it's on when
    /// others are found. For a removed line, as they were at the base: a
    /// changed file's definition then sits in its base version.
    fn definitions(state: &State, symbols: &Symbols, word: &Word) -> Vec<Place> {
        let changed: HashSet<&str> = state
            .detail()
            .map(|d| {
                d.files
                    .iter()
                    .filter(|f| f.status != crate::api::Status::Added)
                    .map(|f| f.path.as_str())
                    .collect()
            })
            .unwrap_or_default();
        symbols
            .definition(&word.path, word.line, &word.word)
            .into_iter()
            .map(|i| {
                let s = &symbols.symbols[i];
                Place {
                    name: if s.qualified.is_empty() {
                        s.name.clone()
                    } else {
                        s.qualified.clone()
                    },
                    path: s.file.clone(),
                    line: s.line,
                    side: if word.side == Side::Base && changed.contains(s.file.as_str()) {
                        Side::Base
                    } else {
                        Side::Head
                    },
                }
            })
            .collect()
    }

    /// The definitions a word's side reads, asking for them when they
    /// haven't come yet; `None` until they do, with `pending` kept to run
    /// once they arrive.
    fn symbols_for(&self, state: &mut State, word: &Word, peek: bool) -> (Option<Arc<Symbols>>, Effect<Action>) {
        let have = if word.side == Side::Base {
            state.base_symbols.clone()
        } else {
            state.symbols.clone()
        };
        if let Some(Known(symbols)) = have {
            return (Some(symbols), Effect::none());
        }
        state.pending_def = Some((word.clone(), peek));
        state.pending_view = state.view;
        let effect = if word.side == Side::Base {
            self.load_base_symbols(state)
        } else {
            self.load_symbols_now(state)
        };
        (None, effect)
    }

    fn load_base_symbols(&self, state: &mut State) -> Effect<Action> {
        if state.base_symbols.is_some() || state.base_symbols_loading {
            return Effect::none();
        }
        let Some(name) = state.review.clone() else {
            return Effect::none();
        };
        state.base_symbols_loading = true;
        let api = self.api.clone();
        let (uh, version) = (state.uh, state.symbols_version);
        Effect::future(async move {
            let symbols = api.symbols_at(&name, uh, Side::Base).await;
            Action::BaseSymbolsLoaded(name, version, symbols)
        })
        .cancellable("base-symbols", true)
    }

    /// Forgets where things are defined, on both sides: what was read is no
    /// longer so, and an answer still on its way isn't either.
    fn forget_symbols(state: &mut State) {
        state.symbols_version += 1;
        state.symbols_failed = false;
        state.symbols = None;
        state.symbols_loading = false;
        state.base_symbols = None;
        state.base_symbols_loading = false;
    }

    /// Forgets where names are defined, as the files they're in changed.
    fn forget_names(state: &mut State) {
        state.names_version += 1;
        state.names.clear();
    }

    /// Asks again for what a go to definition is waiting for, after
    /// [`Self::forget_symbols`].
    fn ask_pending(&self, state: &mut State) -> Effect<Action> {
        match state.pending_def.clone() {
            Some((word, _)) if word.side == Side::Base => self.load_base_symbols(state),
            Some(_) => self.load_symbols_now(state),
            None => Effect::none(),
        }
    }

    /// Reading where things are defined failed. It isn't kept as an answer
    /// with nothing in it, so the next go to definition asks again.
    fn symbols_error(state: &mut State, error: &str) {
        state.symbols_failed = true;
        if state.pending_def.take().is_some() {
            state.notice = Some(format!(
                "Couldn't read where things are defined: {}. Try again.",
                error.trim_end_matches('.')
            ));
        }
    }

    /// A go to definition or peek asked before the definitions came.
    fn run_pending(&self, state: &mut State) -> Effect<Action> {
        if state.pending_def.is_some() && state.view != state.pending_view {
            // You went on to something else: don't pull the page back.
            state.pending_def = None;
        }
        let (head, base) = (state.symbols.is_some(), state.base_symbols.is_some());
        let ready = |w: &Word| match state.said_of(w) {
            Said::Waiting => false,
            Said::Name(..) => true,
            // Asked again, the jump asks for the definitions itself.
            Said::Unread | Said::Blank if w.side == Side::Base => base || !state.base_symbols_loading,
            Said::Unread | Said::Blank => head || !state.symbols_loading,
        };
        match state.pending_def.clone() {
            Some((word, peek)) if ready(&word) => {
                state.pending_def = None;
                state.notice = None;
                self.reduce(
                    state,
                    if peek {
                        Action::PeekDefinition(word)
                    } else {
                        Action::GoToDefinition(word)
                    },
                )
            }
            _ => Effect::none(),
        }
    }

    /// Reads the file the peek's place is in.
    fn read_peek(&self, state: &mut State) -> Effect<Action> {
        let (Some(peek), Some(name)) = (state.def_peek.as_mut(), state.review.clone()) else {
            return Effect::none();
        };
        let Some(place) = peek.places.get(peek.at).cloned() else {
            return Effect::none();
        };
        peek.text = None;
        let api = self.api.clone();
        Effect::future(async move {
            let text = api.file(&name, &place.path, place.side).await;
            Action::DefPeekText(place.path, place.side, text)
        })
    }

    /// Where a line of a file's base version is now, if the change kept it.
    fn kept_line(state: &State, path: &str, line: u32) -> Option<u32> {
        let text = state.texts.get(path)?;
        let read = |side: &Option<Result<String, String>>| side.as_ref()?.as_ref().ok().cloned();
        let (base, head) = (read(&text.base)?, read(&text.head)?);
        similar::TextDiff::from_lines(base.as_str(), head.as_str())
            .iter_all_changes()
            .find(|c| c.old_index() == Some(line as usize - 1))?
            .new_index()
            .map(|i| i as u32 + 1)
    }

    /// Scrolls Files changed to a line of a file, as it is now or as it was
    /// at the base, with `below` lines after it, showing the file when a
    /// filter hides it.
    fn show_in_files(&self, state: &mut State, path: String, line: u32, side: Side, below: u32) -> Effect<Action> {
        let hidden = state
            .detail()
            .is_some_and(|d| !state.shown_files(d).iter().any(|f| f.path == path));
        if hidden {
            state.file_filter.clear();
            state.hide_viewed = false;
            state.hidden_kinds.clear();
            state.notice = Some(format!("Took the file filter off to show {path}."));
        }
        let now = match side {
            Side::Head => Some(line),
            Side::Base => Self::kept_line(state, &path, line),
        };
        if let Some(now) = now {
            Self::reveal(state, &path, now, now + below);
        }
        let effect = self.reduce(state, Action::JumpTo(path.clone(), Some(line)));
        state.at_base = side == Side::Base;
        state.landed = Some((path, side, line));
        effect
    }

    /// Goes to a definition, leaving Back to return to the word. In Files
    /// changed it scrolls there when the file is among the changes, and
    /// otherwise opens it in the editor.
    fn go_to_place(&self, state: &mut State, word: &Word, place: Place) -> Effect<Action> {
        state.def_peek = None;
        let in_review = state
            .detail()
            .is_some_and(|d| d.files.iter().any(|f| f.path == place.path));
        state.back.push(Back {
            view: state.view,
            path: word.path.clone(),
            line: word.line,
            side: word.side,
        });
        if state.view == View::Files && in_review {
            return self.show_in_files(state, place.path, place.line, place.side, 12);
        }
        if state.view != View::Editor {
            state.overlay = None;
            state.view = View::Editor;
            state.at_file = None;
        }
        // A definition as the base had it: the editor shows the file as it
        // is now, so go to the one there with the same name.
        let line = match place.side {
            Side::Head => place.line,
            Side::Base => {
                let now = state.symbols.as_ref().and_then(|k| {
                    k.0.symbols
                        .iter()
                        .find(|s| s.file == place.path && s.name == word.word)
                        .map(|s| s.line)
                });
                match now {
                    Some(line) => line,
                    None if Self::kept_line(state, &place.path, place.line).is_some() => {
                        Self::kept_line(state, &place.path, place.line).unwrap_or(1)
                    }
                    None => {
                        state.notice = Some(format!(
                            "{} isn't in {} any more; the peek shows it as it was.",
                            word.word, place.path
                        ));
                        state.back.pop();
                        return Effect::none();
                    }
                }
            }
        };
        self.go_to(state, place.path, line)
    }

    fn step(&self, state: &mut State, action: Action) -> Effect<Action> {
        match action {
            Action::Navigate(route) => {
                state.overlay = None;
                if matches!(route.view, View::Pulls | View::Comments) {
                    state.pulls_repo = route.repo.clone();
                    state.pulls_query = route.query.clone();
                    state.pulls_order = route.order.clone();
                    state.pulls_suggest = false;
                }
                let Some(number) = route.number else {
                    if route.view == View::Editor {
                        state.panel = Panel::Explorer;
                    }
                    state.view = route.view;
                    state.wanted = None;
                    if route.view == View::Comments {
                        return self.load_comments(state);
                    }
                    return Effect::none();
                };
                // The number is found once the list of reviews is read.
                let Some(name) = state.numbered(number).map(|r| r.name.clone()) else {
                    state.wanted = Some(route);
                    return Effect::none();
                };
                state.wanted = None;
                state.view = route.view;
                if route.view == View::Editor {
                    // `/pull/7/code`: the editor in pull request mode.
                    state.panel = Panel::Pull;
                    state.sidebar = true;
                    state.at_file = None;
                } else {
                    state.at_file = route.file.clone().map(|f| (f, route.line));
                }
                let mut effect = self.reduce(state, Action::OpenReview(name));
                if route.view == View::Editor
                    && let Some(file) = route.file
                {
                    effect = effect.and(self.reduce(state, Action::OpenFile(file)));
                }
                effect
            }
            Action::ShowView(view) => {
                state.overlay = None;
                state.menu = None;
                if state.view == View::Files
                    && view == View::Editor
                    && let Some((file, _)) = state.at_file.clone()
                {
                    // Code goes back to the editor on the file it was at.
                    state.view = view;
                    return self.reduce(state, Action::OpenFile(file));
                }
                // From the conversation a piece starts at the top, or where it was left.
                let from = if state.piece {
                    state.view == View::Editor
                } else {
                    state.view != View::Files
                };
                if view == View::Files && from {
                    state.at_file = state.shown_path().map(|p| (p.to_string(), None));
                }
                if view != View::Files {
                    state.at_file = None;
                }
                state.view = view;
                match view {
                    View::Pulls => self.load_reviews(),
                    View::Comments => self.load_comments(state),
                    _ => self.read_shown(state),
                }
            }
            Action::PullsQuery(text) => {
                state.pulls_suggest = state.pulls_query.as_deref() != Some(text.as_str()) || state.pulls_suggest;
                state.pulls_query = Some(text);
                if state.view == View::Comments {
                    self.load_comments(state)
                } else {
                    Effect::none()
                }
            }
            Action::ShowComments(on) => {
                if state.pulls_query.is_none() {
                    state.pulls_query = Some(state.pulls_filter());
                }
                state.pulls_suggest = false;
                state.pulls_menu = None;
                state.view = if on { View::Comments } else { View::Pulls };
                if on {
                    self.load_comments(state)
                } else {
                    self.load_reviews()
                }
            }
            Action::CommentsLoaded(page) => {
                state.comments = Some(page);
                Effect::none()
            }
            Action::FoldReview(n) => {
                if !state.comments_folded.remove(&n) {
                    state.comments_folded.insert(n);
                }
                Effect::none()
            }
            Action::FoldThread(n, id) => {
                if !state.threads_folded.remove(&(n, id)) {
                    state.threads_folded.insert((n, id));
                }
                Effect::none()
            }
            Action::FoldAll(open) => {
                state.comments_folded.clear();
                state.threads_folded.clear();
                if !open && let Some(Ok(page)) = &state.comments {
                    state.comments_folded = page.reviews.iter().map(|r| r.number).collect();
                }
                Effect::none()
            }
            Action::MoreLines(n, id, up) => {
                let Some(name) = state.numbered(n).map(|r| r.name.clone()) else {
                    return Effect::none();
                };
                let entry = state.more_lines.entry((n, id)).or_insert((0, 0, None));
                if up {
                    entry.0 += 20;
                } else {
                    entry.1 += 20;
                }
                let (above, below) = (entry.0, entry.1);
                let api = self.api.clone();
                Effect::future(async move { Action::HunkLoaded(n, id, api.hunk(&name, id, above, below).await) })
            }
            Action::HunkLoaded(n, id, hunk) => {
                match hunk {
                    Ok(hunk) => {
                        if let Some(entry) = state.more_lines.get_mut(&(n, id)) {
                            entry.2 = Some(hunk);
                        }
                    }
                    Err(e) => state.notice = Some(e),
                }
                Effect::none()
            }
            Action::UsualOrder => {
                state.pulls_order = None;
                if state.view == View::Comments {
                    self.load_comments(state)
                } else {
                    Effect::none()
                }
            }
            Action::ReplyIn(at) => {
                state.reply_in = at.map(|(n, id)| (n, id, String::new()));
                Effect::none()
            }
            Action::ReplyInText(text) => {
                if let Some(reply) = &mut state.reply_in {
                    reply.2 = text;
                }
                Effect::none()
            }
            Action::SendReplyIn => {
                let Some((n, id, text)) = state.reply_in.clone() else {
                    return Effect::none();
                };
                let Some(name) = state.numbered(n).map(|r| r.name.clone()) else {
                    return Effect::none();
                };
                if text.trim().is_empty() {
                    return Effect::none();
                }
                state.reply_in = None;
                let api = self.api.clone();
                let write = Write::Reply { id, body: text };
                Effect::future(async move { Action::ChangedIn(api.write(&name, &write).await) })
            }
            Action::ResolveIn(n, id, resolved) => {
                let Some(name) = state.numbered(n).map(|r| r.name.clone()) else {
                    return Effect::none();
                };
                let api = self.api.clone();
                let write = Write::Resolve { id, resolved };
                Effect::future(async move { Action::ChangedIn(api.write(&name, &write).await) })
            }
            Action::ChangedIn(result) => {
                if let Err(e) = result {
                    state.notice = Some(e);
                }
                self.load_comments(state).and(self.load_reviews())
            }
            Action::PullsPick(suggestion) => match suggestion {
                rb_query::Suggestion::Review { number, .. } => {
                    state.pulls_suggest = false;
                    match state.numbered(number).map(|r| r.name.clone()) {
                        Some(name) => self.reduce(state, Action::OpenPull(name)),
                        None => Effect::none(),
                    }
                }
                other => {
                    let next = other.apply(&state.pulls_filter());
                    // A key waits for its value; a whole word is done.
                    state.pulls_suggest = matches!(other, rb_query::Suggestion::Key { .. });
                    state.pulls_query = Some(next);
                    Effect::none()
                }
            },
            Action::PullsSuggest(on) => {
                state.pulls_suggest = on;
                Effect::none()
            }
            Action::PullsKind(kind) => {
                state.pulls_suggest = false;
                state.menu = None;
                if state.view == View::Comments {
                    // The words about conversations stay as they are.
                    let mut words: Vec<String> = rb_query::words(&state.pulls_filter())
                        .into_iter()
                        .filter(|w| !matches!(w.to_ascii_lowercase().as_str(), "is:self" | "is:external"))
                        .collect();
                    words.push(format!("is:{}", kind.word()));
                    state.pulls_query = Some(words.join(" "));
                    return self.load_comments(state);
                }
                let q = rb_query::Query::parse(&state.pulls_filter()).with_kind(Some(kind));
                state.pulls_query = Some(q.to_string());
                state.view = View::Pulls;
                self.load_reviews()
            }
            Action::PullsStatus(status) => {
                let q = rb_query::Query::parse(&state.pulls_filter()).with_status(status);
                state.pulls_query = Some(q.to_string());
                state.pulls_suggest = false;
                Effect::none()
            }
            Action::PullsRepo(repo) => {
                state.pulls_repo = repo;
                state.pulls_menu = None;
                if state.view == View::Comments {
                    return self.load_comments(state);
                }
                state.view = View::Pulls;
                Effect::none()
            }
            Action::PullsMenu(menu) => {
                state.pulls_menu = if state.pulls_menu == menu { None } else { menu };
                state.pulls_suggest = false;
                Effect::none()
            }
            Action::FilterTag(key, value) => {
                let kind = state
                    .review
                    .as_deref()
                    .and_then(|n| state.review_row(n))
                    .filter(|_| state.view != View::Pulls)
                    .map(|r| {
                        if r.external() {
                            rb_query::Kind::External
                        } else {
                            rb_query::Kind::Own
                        }
                    });
                let mut q = rb_query::Query::parse(&state.pulls_filter());
                if let Some(kind) = kind {
                    q = q.with_kind(Some(kind));
                }
                state.pulls_query = Some(q.with_tag(&key, &value).to_string());
                state.view = View::Pulls;
                state.pulls_suggest = false;
                Effect::none()
            }
            Action::NewReviewExternal(external) => {
                state.new_review.external = external;
                Effect::none()
            }
            Action::NewReviewTarget(text) => {
                state.new_review.target = text;
                Effect::none()
            }
            Action::AddReview => {
                let target = state.new_review.target.trim().to_string();
                if target.is_empty() || state.new_review.adding {
                    return Effect::none();
                }
                state.new_review.adding = true;
                let kind = if state.new_review.external { "external" } else { "self" };
                let api = self.api.clone();
                Effect::future(async move { Action::ReviewAdded(api.add_review(&target, kind).await) })
            }
            Action::ReviewAdded(result) => {
                state.new_review.adding = false;
                match result {
                    Ok(v) => {
                        state.pulls_menu = None;
                        state.new_review.target.clear();
                        state.notice = Some(format!("Added #{}.", v["number"]));
                        let kind = if state.new_review.external {
                            rb_query::Kind::External
                        } else {
                            rb_query::Kind::Own
                        };
                        let q = rb_query::Query::parse(&state.pulls_filter()).with_kind(Some(kind));
                        state.pulls_query = Some(q.to_string());
                    }
                    Err(e) => state.notice = Some(e),
                }
                self.load_reviews()
            }
            Action::TagEditor(text) => {
                state.tag_editor = text;
                Effect::none()
            }
            Action::AddTag(text) => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    return Effect::none();
                }
                if let Err(e) = rb_query::parse_tag(&text) {
                    state.notice = Some(e);
                    return Effect::none();
                }
                state.tag_editor = Some(String::new());
                self.write_saying(
                    state,
                    Write::Tag {
                        add: vec![text],
                        remove: Vec::new(),
                    },
                    String::new(),
                )
            }
            Action::RemoveTag(key, value) => self.write_saying(
                state,
                Write::Tag {
                    add: Vec::new(),
                    remove: vec![rb_query::tag_word(&key, &value)],
                },
                String::new(),
            ),
            Action::SetKind(kind) => {
                let what = if kind == "self" {
                    "Self reviews"
                } else {
                    "External reviews"
                };
                self.write_saying(state, Write::Kind(kind.clone()), format!("Moved to {what}."))
            }
            Action::Archive(undo) => self.write_saying(
                state,
                Write::Archive { undo },
                if undo {
                    "Brought back.".into()
                } else {
                    "Archived. Nothing changed on GitHub.".into()
                },
            ),
            Action::AskPull(confirm) => {
                state.pull_confirm = confirm;
                Effect::none()
            }
            Action::ConfirmPull => {
                let Some(confirm) = state.pull_confirm.take() else {
                    return Effect::none();
                };
                let write = match confirm {
                    PullConfirm::Close => Write::Close { reopen: false },
                    PullConfirm::Reopen => Write::Close { reopen: true },
                    PullConfirm::RebaseStack => Write::Stack {
                        action: "rebase".into(),
                    },
                    PullConfirm::MergeStack => Write::Stack { action: "merge".into() },
                };
                self.write_saying(state, write, String::new())
            }
            Action::Finish(Some(_)) if state.piece => self.write(state, Write::Finish),
            Action::Finish(event) => {
                state.finish = event.map(|event| Finish {
                    event,
                    body: state.finish.as_ref().map(|f| f.body.clone()).unwrap_or_default(),
                    sending: false,
                });
                Effect::none()
            }
            Action::FinishBody(text) => {
                if let Some(finish) = &mut state.finish {
                    finish.body = text;
                }
                Effect::none()
            }
            Action::SubmitReview => {
                let Some(finish) = &mut state.finish else {
                    return Effect::none();
                };
                if finish.sending {
                    return Effect::none();
                }
                finish.sending = true;
                let write = Write::Post {
                    body: finish.body.clone(),
                    event: finish.event.clone(),
                };
                self.write_saying(state, write, String::new())
            }
            Action::StackMove(by) => {
                let Some(row) = state.review.as_deref().and_then(|n| state.review_row(n)) else {
                    return Effect::none();
                };
                let Some(stack) = &row.stack else {
                    return Effect::none();
                };
                let to = stack.position as i64 + by as i64;
                let target = stack
                    .layers
                    .iter()
                    .find(|l| l.position as i64 == to)
                    .and_then(|l| l.review)
                    .and_then(|n| state.numbered(n))
                    .map(|r| r.name.clone());
                match target {
                    Some(name) => {
                        let view = state.view;
                        let effect = self.reduce(state, Action::OpenPull(name));
                        if matches!(view, View::Files | View::Commits) {
                            state.view = view;
                        }
                        effect
                    }
                    None => Effect::none(),
                }
            }
            Action::Said(result, ok) => {
                match result {
                    Ok(value) => {
                        state.finish = None;
                        let said = value["said"].as_str().map(String::from);
                        let posted = value["comments"].as_u64().zip(value["repo"].as_str()).map(|(n, repo)| {
                            format!(
                                "Posted your review with {} to {repo}#{}.",
                                plural(n as usize, "comment"),
                                value["pr"]
                            )
                        });
                        let message = said.or(posted).unwrap_or(ok);
                        state.notice = (!message.is_empty()).then_some(message);
                    }
                    Err(e) => {
                        if let Some(finish) = &mut state.finish {
                            finish.sending = false;
                        }
                        state.notice = Some(e);
                    }
                }
                match state.review.clone() {
                    Some(name) => self.load_detail(name).and(self.load_reviews()),
                    None => self.load_reviews(),
                }
            }
            Action::OpenPull(name) => {
                state.view = View::Conversation;
                state.at_file = None;
                self.reduce(state, Action::OpenReview(name))
            }
            Action::JumpTo(path, line) => {
                state.landed = None;
                state.menu = None;
                state.jumps += 1;
                state.view = View::Files;
                state.folded.remove(&path);
                state.at_base = false;
                state.at_file = Some((path, line));
                self.read_shown(state)
            }
            Action::OpenInEditor(path) => {
                state.overlay = None;
                state.view = View::Editor;
                state.at_file = None;
                self.reduce(state, Action::OpenFile(path))
            }
            Action::OpenPullMode(new_tab) => {
                let new_tab = new_tab && !state.piece;
                state.overlay = None;
                state.menu = None;
                let number = state
                    .review
                    .as_deref()
                    .and_then(|n| state.review_row(n))
                    .map(|r| r.number)
                    .filter(|n| *n > 0);
                // The file at hand: where Files changed is, the one shown,
                // or the first change not seen yet.
                let file = state
                    .at_file
                    .as_ref()
                    .map(|(f, _)| f.clone())
                    .or_else(|| state.shown_path().map(String::from))
                    .or_else(|| {
                        state
                            .detail()
                            .and_then(|d| d.files.iter().find(|c| !c.seen).or(d.files.first()))
                            .map(|c| c.path.clone())
                    });
                if new_tab {
                    if let Some(number) = number {
                        state.new_tab = Some(
                            Route {
                                view: View::Editor,
                                number: Some(number),
                                file,
                                line: None,
                                repo: state
                                    .review
                                    .as_deref()
                                    .and_then(|n| state.review_row(n))
                                    .map(crate::api::ReviewRow::slug),
                                query: None,
                                order: None,
                            }
                            .address(),
                        );
                    }
                    return Effect::none();
                }
                state.view = View::Editor;
                state.panel = Panel::Pull;
                state.sidebar = true;
                state.at_file = None;
                match file {
                    Some(file) => self.reduce(state, Action::OpenFile(file)),
                    None => self.read_shown(state),
                }
            }
            Action::TabOpened => {
                state.new_tab = None;
                Effect::none()
            }
            Action::ShowPanel(panel) => {
                if state.sidebar && state.panel == panel {
                    state.sidebar = false;
                } else {
                    state.sidebar = true;
                    state.panel = panel;
                }
                Effect::none()
            }
            Action::SetDiff(options) => {
                state.diff = options;
                Effect::none()
            }
            Action::TogglePullFolder(path) => {
                if !state.pull_closed.remove(&path) {
                    state.pull_closed.insert(path);
                }
                Effect::none()
            }
            Action::CollapsePullFolders => {
                let folders: BTreeSet<String> = state
                    .detail()
                    .map(|d| {
                        let paths: Vec<String> = d.files.iter().map(|c| c.path.clone()).collect();
                        pull_rows(&paths, &BTreeSet::new(), false)
                            .into_iter()
                            .filter(|r| r.folder)
                            .map(|r| r.path)
                            .collect()
                    })
                    .unwrap_or_default();
                if state.pull_closed.is_superset(&folders) {
                    state.pull_closed.clear();
                } else {
                    state.pull_closed = folders;
                }
                Effect::none()
            }
            Action::SetPullList(list) => {
                state.pull_list = list;
                Effect::none()
            }
            Action::FoldFile(path) => {
                if !state.folded.remove(&path) {
                    state.folded.insert(path);
                }
                Effect::none()
            }
            Action::ToggleFileTree => {
                state.file_tree = !state.file_tree;
                Effect::none()
            }
            Action::FilterFiles(text) => {
                state.file_filter = text;
                Effect::none()
            }
            Action::ToggleHideViewed => {
                state.hide_viewed = !state.hide_viewed;
                Effect::none()
            }
            Action::ToggleKind(kind) => {
                if !state.hidden_kinds.remove(&kind) {
                    state.hidden_kinds.insert(kind);
                }
                Effect::none()
            }
            Action::ShowMenu(menu) => {
                state.menu = if state.menu == menu { None } else { menu };
                Effect::none()
            }
            Action::ShowSession(id) => {
                state.session_card = id;
                state.menu = None;
                Effect::none()
            }
            Action::FilterSession(id) => {
                state.session_filter = id;
                state.session_card = None;
                if state.session_filter.is_some() && state.view != View::Conversation {
                    state.view = View::Conversation;
                }
                Effect::none()
            }
            Action::StartPullComment => {
                state.composer = Some(Composer {
                    path: String::new(),
                    side: Side::Head,
                    from: 0,
                    line: 0,
                    reply_to: None,
                    text: String::new(),
                    sending: false,
                });
                Effect::none()
            }
            Action::Load => {
                let mut effect = self.load_reviews();
                if let Some(name) = state.review.clone() {
                    effect = effect.and(self.load_detail(name));
                }
                effect
            }
            Action::Loaded(reviews) => {
                let first = reviews
                    .as_ref()
                    .ok()
                    .and_then(|r| r.reviews.first())
                    .map(|r| r.name.clone());
                let gone = match (&reviews, &state.review) {
                    (Ok(r), Some(name)) => !r.reviews.iter().any(|x| &x.name == name),
                    _ => false,
                };
                state.reviews = Some(reviews);
                if let Some(route) = state.wanted.take() {
                    if state.numbered(route.number.unwrap_or(0)).is_some() {
                        return self.reduce(state, Action::Navigate(route));
                    }
                    let n = route.number.unwrap_or(0);
                    state.notice = Some(format!("No review is number {n}. Pull requests lists them."));
                    state.view = View::Pulls;
                }
                if state.review.is_none() || gone {
                    if let Some(name) = first {
                        return self.reduce(state, Action::OpenReview(name));
                    }
                    if gone {
                        state.review = None;
                        state.detail = None;
                    }
                }
                Effect::none()
            }
            Action::Changed(name) => {
                let mut effect = self.load_reviews();
                if state.review.as_deref() == Some(name.as_str()) {
                    // Asked again once the review is read again.
                    Self::forget_symbols(state);
                    Self::forget_names(state);
                    effect = effect.and(self.ask_pending(state));
                    if !state.calls.slots.is_empty() {
                        state.calls.version += 1;
                    }
                    effect = effect.and(self.load_detail(name));
                }
                effect
            }
            Action::OpenReview(name) => {
                state.overlay = None;
                state.session_card = None;
                state.session_filter = None;
                if state.review.as_deref() == Some(name.as_str()) {
                    return Effect::none();
                }
                state.review = Some(name.clone());
                state.detail = None;
                state.texts.clear();
                state.panes = vec![Pane::default()];
                state.focused = 0;
                state.recent.clear();
                state.composer = None;
                state.open_folders.clear();
                state.pull_closed.clear();
                Self::forget_symbols(state);
                Self::forget_names(state);
                state.pending_def = None;
                state.def_peek = None;
                state.landed = None;
                state.revealed.clear();
                state.back.clear();
                state.calls.slots.clear();
                state.calls.file = None;
                state.calls.at = None;
                state.highlight = None;
                state.peek = None;
                state.goto = None;
                self.load_detail(name)
            }
            Action::DetailLoaded(name, detail) => {
                if state.review.as_deref() != Some(name.as_str()) {
                    return Effect::none();
                }
                let first = state.detail.is_none();
                state.detail = Some(detail);
                if first && state.panes.iter().all(|p| p.tabs.is_empty()) {
                    // A review opens on what it's about, then its first change.
                    let about = state.detail().is_some_and(|d| !d.context.is_empty());
                    let change = state
                        .detail()
                        .and_then(|d| d.files.iter().find(|c| !c.seen).or(d.files.first()))
                        .map(|c| c.path.clone());
                    if let Some(path) = change {
                        let effect = self.open(state, Tab::File(path));
                        if about {
                            state.panes[0].tabs.insert(0, Tab::Context);
                            state.panes[0].active = 1;
                        }
                        return effect;
                    }
                    if about {
                        return self.open(state, Tab::Context);
                    }
                }
                self.read_shown(state)
            }
            Action::TextLoaded {
                review,
                path,
                side,
                hash,
                text,
            } => {
                if state.review.as_deref() != Some(review.as_str()) {
                    return Effect::none();
                }
                if let Some(entry) = state.texts.get_mut(&path)
                    && entry.hash == hash
                {
                    match side {
                        Side::Head => entry.head = Some(text),
                        Side::Base => entry.base = Some(text),
                    }
                }
                Effect::none()
            }
            Action::ToggleFolder(path) => {
                if !state.open_folders.remove(&path) {
                    state.open_folders.insert(path);
                }
                Effect::none()
            }
            Action::OpenFile(path) => self.open(state, Tab::File(path)),
            Action::SymbolsLoaded(name, version, symbols) => {
                if state.review.as_deref() != Some(name.as_str()) || version != state.symbols_version {
                    return Effect::none();
                }
                state.symbols_loading = false;
                match symbols {
                    Ok(symbols) => {
                        let failed = symbols.failed.clone();
                        state.symbols = Some(Known(Arc::new(symbols)));
                        state.symbols_failed = false;
                        let effect = self.run_pending(state);
                        // After the jump, which takes older notices away.
                        if !failed.is_empty() {
                            state.notice = Some(format!("{failed}, so go to definition guesses by name here."));
                        }
                        effect
                    }
                    Err(e) => {
                        Self::symbols_error(state, &e);
                        Effect::none()
                    }
                }
            }
            Action::HighlightWord(word) => {
                state.landed = None;
                state.highlight = word;
                Effect::none()
            }
            Action::GoToDefinition(_) | Action::PeekDefinition(_) if !state.uh_extras => Effect::none(),
            Action::GoToDefinition(word) => {
                state.highlight = Some(word.clone());
                let (why, mut found) = match self.look_up(state, &word, false) {
                    Looked::Wait(effect) => {
                        state.notice = Some(FINDING.into());
                        return *effect;
                    }
                    Looked::Itself => return self.show_uses(state, word),
                    Looked::Found(why, found) => (why, found),
                };
                match found.len() {
                    1 if why != Why::Guess => {
                        let place = found.remove(0);
                        self.go_to_place(state, &word, place)
                    }
                    0 | 1 => self.reduce(state, Action::PeekDefinition(word)),
                    _ if state.view == View::Files || why == Why::Guess => {
                        self.reduce(state, Action::PeekDefinition(word))
                    }
                    n => {
                        state.peek = Some(Peek {
                            path: word.path,
                            line: word.line,
                            title: format!("{n} definitions of {}", word.word),
                            places: found,
                        });
                        Effect::none()
                    }
                }
            }
            Action::PeekDefinition(word) => {
                state.highlight = Some(word.clone());
                state.peek = None;
                let (why, places) = match self.look_up(state, &word, true) {
                    Looked::Wait(effect) => {
                        state.notice = Some(FINDING.into());
                        return *effect;
                    }
                    Looked::Itself => return self.show_uses(state, word),
                    Looked::Found(why, places) => (why, places),
                };
                state.def_peek = Some(DefPeek {
                    word,
                    places,
                    why,
                    uses: None,
                    at: 0,
                    text: None,
                });
                self.read_peek(state)
            }
            Action::NamesLoaded(slot, name, version, names) => {
                if state.review.as_deref() != Some(name.as_str()) || version != state.names_version {
                    return Effect::none();
                }
                let asked = match names {
                    Ok(names) if names.failed.is_empty() => Asked::Here(Named(Arc::new(names))),
                    Ok(names) => Asked::Failed(names.failed),
                    Err(e) => Asked::Failed(e),
                };
                state.names.insert(slot, asked);
                self.run_pending(state)
            }
            Action::UsesLoaded(word, uses) => {
                if let Some(peek) = state.def_peek.as_mut()
                    && peek.word == word
                    && peek.uses.is_some()
                {
                    peek.uses = Some(Some(uses));
                }
                Effect::none()
            }
            Action::GoToUse(i) => {
                let Some(peek) = state.def_peek.clone() else {
                    return Effect::none();
                };
                let Some(Some(Ok(uses))) = &peek.uses else {
                    return Effect::none();
                };
                let Some(at) = uses.uses.get(i) else {
                    return Effect::none();
                };
                let changed = state
                    .detail()
                    .and_then(|d| d.files.iter().find(|f| f.path == at.path))
                    .is_some_and(|f| f.status != crate::api::Status::Added);
                let place = Place {
                    name: peek.word.word.clone(),
                    path: at.path.clone(),
                    line: at.line,
                    side: if changed { peek.word.side } else { Side::Head },
                };
                self.go_to_place(state, &peek.word, place)
            }
            Action::DefPeekText(path, side, text) => {
                if let Some(peek) = state.def_peek.as_mut()
                    && peek
                        .places
                        .get(peek.at)
                        .is_some_and(|p| p.path == path && p.side == side)
                {
                    peek.text = Some(text);
                }
                Effect::none()
            }
            Action::DefPeekPick(i) => {
                match state.def_peek.as_mut() {
                    Some(peek) if i < peek.places.len() && i != peek.at => peek.at = i,
                    _ => return Effect::none(),
                }
                self.read_peek(state)
            }
            Action::DefPeekGo => {
                let Some(peek) = state.def_peek.clone() else {
                    return Effect::none();
                };
                match peek.places.get(peek.at).cloned() {
                    Some(place) => self.go_to_place(state, &peek.word, place),
                    None => Effect::none(),
                }
            }
            Action::CloseDefPeek => {
                state.def_peek = None;
                Effect::none()
            }
            Action::BackToFiles => {
                while let Some(back) = state.back.last() {
                    if back.view == View::Files {
                        return self.reduce(state, Action::GoBack);
                    }
                    state.back.pop();
                }
                self.reduce(state, Action::ShowView(View::Files))
            }
            Action::GoBack => {
                let Some(back) = state.back.pop() else {
                    state.notice = Some("Nothing to go back to.".into());
                    return Effect::none();
                };
                state.def_peek = None;
                if back.view == View::Files {
                    self.show_in_files(state, back.path, back.line, back.side, 0)
                } else {
                    if state.view != View::Editor {
                        state.view = View::Editor;
                        state.at_file = None;
                    }
                    self.go_to(state, back.path, back.line)
                }
            }
            Action::BaseSymbolsLoaded(name, version, symbols) => {
                if state.review.as_deref() != Some(name.as_str()) || version != state.symbols_version {
                    return Effect::none();
                }
                state.base_symbols_loading = false;
                match symbols {
                    Ok(symbols) => {
                        state.base_symbols = Some(Known(Arc::new(symbols)));
                        self.run_pending(state)
                    }
                    Err(e) => {
                        Self::symbols_error(state, &e);
                        Effect::none()
                    }
                }
            }
            Action::SetUh(_) if !state.uh_extras => Effect::none(),
            Action::SetUh(on) => {
                state.uh = Some(on);
                // Asked again, with uh or without, once the editor shows.
                Self::forget_symbols(state);
                state.peek = None;
                state.def_peek = None;
                state.notice = if on && state.calls.shown {
                    // The Calls panel filling in says it, and the notice
                    // would cover the end of it.
                    None
                } else {
                    Some(if on {
                        "uh is on: go to definition goes where uh resolves each name.".into()
                    } else {
                        "uh is off: go to definition guesses by name.".into()
                    })
                };
                Effect::none()
            }
            Action::TogglePullFiles => {
                state.pull_files_shut = !state.pull_files_shut;
                Effect::none()
            }
            Action::ShowCalls(on) => {
                state.calls.shown = on;
                Effect::none()
            }
            Action::CallsScope(scope) => {
                state.calls.scope = scope;
                Effect::none()
            }
            Action::CallsTests(tests) => {
                state.calls.tests = tests;
                Effect::none()
            }
            Action::CallsChangedOnly(on) => {
                state.calls.changed_only = on;
                Effect::none()
            }
            Action::CallsToggle(key) => {
                if !state.calls.open.remove(&key) {
                    state.calls.open.insert(key);
                }
                Effect::none()
            }
            Action::CallsFile(path) => {
                state.calls.file = Some(path);
                Effect::none()
            }
            Action::CallsLoaded(name, version, key, panel) => {
                if state.review.as_deref() == Some(name.as_str())
                    && let Some(slot) = state.calls.slots.get_mut(&key)
                    && slot.asked == version
                {
                    slot.panel = Some(panel.map(|p| crate::calls::Read(Arc::new(p))));
                }
                Effect::none()
            }
            Action::CallsGo(key, from) => self.go_to_call(state, key, from),
            Action::GoToLine(path, line) => self.go_to(state, path, line),
            Action::ClosePeek => {
                state.peek = None;
                Effect::none()
            }
            Action::Notice(text) => {
                state.notice = Some(text);
                Effect::none()
            }
            Action::ShowAbout => self.open(state, Tab::Context),
            Action::ShowTab { pane, index } => {
                if let Some(p) = state.panes.get_mut(pane)
                    && index < p.tabs.len()
                {
                    p.active = index;
                    state.focused = pane;
                    state.remember();
                }
                self.read_shown(state)
            }
            Action::CloseTab { pane, index } => {
                let Some(p) = state.panes.get_mut(pane) else {
                    return Effect::none();
                };
                if index >= p.tabs.len() {
                    return Effect::none();
                }
                p.tabs.remove(index);
                if p.active >= p.tabs.len() || p.active > index {
                    p.active = p.active.saturating_sub(1);
                }
                if p.tabs.is_empty() && state.panes.len() > 1 {
                    state.panes.remove(pane);
                    state.recent = state
                        .recent
                        .drain(..)
                        .filter(|(p, _)| *p != pane)
                        .map(|(p, t)| (if p > pane { p - 1 } else { p }, t))
                        .collect();
                    state.focused = state.focused.min(state.panes.len() - 1);
                }
                state.forget_missing();
                self.read_shown(state)
            }
            Action::CloseEditor => {
                let pane = state.focused;
                let index = state.panes.get(pane).map_or(0, |p| p.active);
                self.reduce(state, Action::CloseTab { pane, index })
            }
            Action::SplitRight => {
                let Some(tab) = state.shown().cloned() else {
                    return Effect::none();
                };
                let at = state.focused + 1;
                state.panes.insert(
                    at,
                    Pane {
                        tabs: vec![tab],
                        active: 0,
                    },
                );
                for (pane, _) in state.recent.iter_mut() {
                    if *pane >= at {
                        *pane += 1;
                    }
                }
                state.focused = at;
                state.remember();
                Effect::none()
            }
            Action::FocusPane(pane) => {
                if pane < state.panes.len() {
                    state.focused = pane;
                    state.remember();
                }
                Effect::none()
            }
            Action::ToggleSidebar => {
                state.sidebar = !state.sidebar;
                Effect::none()
            }
            Action::ToggleTerminal => {
                if state.terminal_allowed {
                    state.terminal = !state.terminal;
                } else {
                    state.notice =
                        Some("The terminal is off. Start rb web with --terminal to open one in the review.".into());
                }
                Effect::none()
            }
            Action::AllowTerminal(allowed) => {
                state.terminal_allowed = allowed;
                Effect::none()
            }
            Action::Settings {
                terminal,
                uh,
                uh_extras,
                calls_panel,
            } => {
                state.terminal_allowed = terminal;
                state.uh_started = uh && uh_extras;
                state.uh_extras = uh_extras;
                state.calls_panel = calls_panel;
                if !uh_extras {
                    // What came before the answer goes too.
                    state.uh = None;
                    Self::forget_symbols(state);
                    state.pending_def = None;
                    state.def_peek = None;
                    state.peek = None;
                    state.back.clear();
                }
                Effect::none()
            }
            Action::NextChange => {
                let Some(detail) = state.detail() else {
                    return Effect::none();
                };
                let files: Vec<String> = detail.files.iter().map(|c| c.path.clone()).collect();
                if files.is_empty() {
                    return Effect::none();
                }
                let now = state.shown_path().and_then(|p| files.iter().position(|f| f == p));
                let next = now.map_or(0, |i| (i + 1) % files.len());
                self.open(state, Tab::File(files[next].clone()))
            }
            Action::ShowCommands => {
                state.overlay = Some(Overlay::Commands {
                    query: String::new(),
                    selected: 0,
                });
                Effect::none()
            }
            Action::ShowFiles => {
                state.overlay = Some(Overlay::Files {
                    query: String::new(),
                    selected: 0,
                });
                Effect::none()
            }
            Action::ShowReviews => {
                let selected = match (&state.reviews, &state.review) {
                    (Some(Ok(r)), Some(name)) => r.reviews.iter().position(|x| &x.name == name).unwrap_or(0),
                    _ => 0,
                };
                state.overlay = Some(Overlay::Reviews {
                    query: String::new(),
                    selected,
                });
                self.load_reviews()
            }
            Action::ShowEditors => {
                let count = state.editors().len().max(1);
                match &mut state.overlay {
                    Some(Overlay::Editors { selected }) => {
                        *selected = (*selected + 1) % count;
                    }
                    _ => {
                        state.overlay = Some(Overlay::Editors {
                            selected: usize::from(count > 1),
                        })
                    }
                }
                Effect::none()
            }
            Action::Query(text) => {
                match &mut state.overlay {
                    Some(Overlay::Commands { query, selected })
                    | Some(Overlay::Files { query, selected })
                    | Some(Overlay::Reviews { query, selected }) => {
                        *query = text;
                        *selected = 0;
                    }
                    _ => {}
                }
                Effect::none()
            }
            Action::Move(by) => {
                let count = state.rows().len();
                if let Some(
                    Overlay::Commands { selected, .. }
                    | Overlay::Files { selected, .. }
                    | Overlay::Reviews { selected, .. }
                    | Overlay::Editors { selected }
                    | Overlay::Remove { selected, .. },
                ) = &mut state.overlay
                    && count > 0
                {
                    *selected = (*selected as i64 + i64::from(by)).rem_euclid(count as i64) as usize;
                }
                Effect::none()
            }
            Action::Choose => {
                let at = state.selected();
                self.reduce(state, Action::ChooseRow(at))
            }
            Action::ChooseRow(at) => {
                let Some(row) = state.rows().into_iter().nth(at) else {
                    state.overlay = None;
                    return Effect::none();
                };
                state.overlay = None;
                match row.pick {
                    Pick::Command(command) => self.run(state, command),
                    Pick::File(path) => self.open(state, Tab::File(path)),
                    Pick::Review(name) => self.reduce(state, Action::OpenReview(name)),
                    Pick::Remove(name) => self.reduce(state, Action::RemoveReview(name)),
                    Pick::Cancel => Effect::none(),
                    Pick::Editor(pane, tab) => {
                        let index = state
                            .panes
                            .get(pane)
                            .and_then(|p| p.tabs.iter().position(|t| *t == tab));
                        match index {
                            Some(index) => self.reduce(state, Action::ShowTab { pane, index }),
                            None => Effect::none(),
                        }
                    }
                }
            }
            Action::Run(command) => self.run(state, command),
            Action::Dismiss => {
                if state.session_card.take().is_none()
                    && state.overlay.take().is_none()
                    && state.composer.take().is_none()
                    && state.find.take().is_none()
                    && state.peek.take().is_none()
                    && state.def_peek.take().is_none()
                    && state.highlight.take().is_none()
                {
                    state.notice = None;
                }
                Effect::none()
            }
            Action::ShowFind => {
                state.overlay = None;
                if state.find.is_none() {
                    state.find = Some(Find::default());
                }
                Effect::none()
            }
            Action::FindQuery(query) => {
                if let Some(find) = &mut state.find
                    && find.query != query
                {
                    find.query = query;
                    find.at = 0;
                }
                Effect::none()
            }
            Action::FindMove(by) => {
                if let Some(find) = &mut state.find {
                    find.at += i64::from(by);
                }
                Effect::none()
            }
            Action::StartComment { path, side, from, line } => {
                state.composer = Some(Composer {
                    path,
                    side,
                    from: from.min(line),
                    line: line.max(from),
                    reply_to: None,
                    text: String::new(),
                    sending: false,
                });
                Effect::none()
            }
            Action::StartReply(id) => {
                let Some(comment) = state.detail().and_then(|d| d.comments.iter().find(|c| c.id == id)) else {
                    return Effect::none();
                };
                state.composer = Some(Composer {
                    path: comment.path.clone(),
                    side: comment.side,
                    from: comment.first(),
                    line: comment.line,
                    reply_to: Some(id),
                    text: String::new(),
                    sending: false,
                });
                Effect::none()
            }
            Action::Compose(text) => {
                if let Some(composer) = &mut state.composer {
                    composer.text = text;
                }
                Effect::none()
            }
            Action::Send => {
                let Some(composer) = state.composer.as_mut() else {
                    return Effect::none();
                };
                let body = composer.text.trim().to_string();
                if body.is_empty() || composer.sending {
                    return Effect::none();
                }
                composer.sending = true;
                let write = match composer.reply_to {
                    Some(id) => Write::Reply { id, body },
                    None if composer.path.is_empty() && state.piece => Write::Remark { body },
                    // On the whole pull request: a note in its conversation.
                    None if composer.path.is_empty() => Write::AddContext {
                        kind: "note".into(),
                        target: None,
                        title: None,
                        body: Some(body),
                    },
                    None => Write::Comment {
                        path: composer.path.clone(),
                        from: composer.from,
                        line: composer.line,
                        side: composer.side,
                        body,
                    },
                };
                self.write(state, write)
            }
            Action::Written(result) => {
                match result {
                    Ok(()) => {
                        if state.composer.as_ref().is_some_and(|c| c.sending) {
                            state.composer = None;
                        }
                        state.notice = None;
                    }
                    Err(error) => {
                        if let Some(composer) = &mut state.composer {
                            composer.sending = false;
                        }
                        state.notice = Some(error);
                    }
                }
                match state.review.clone() {
                    Some(name) => self.load_detail(name).and(self.load_reviews()),
                    None => Effect::none(),
                }
            }
            Action::Resolve(id, resolved) => self.write(state, Write::Resolve { id, resolved }),
            Action::Judge(id, verdict) => self.write(state, Write::Judge { id, verdict }),
            Action::Ack(id, undo) => self.write(state, Write::Ack { id, undo }),
            Action::AskRemove(review) => {
                // Cancel is picked to start with, so Enter alone keeps it.
                state.overlay = Some(Overlay::Remove { review, selected: 1 });
                Effect::none()
            }
            Action::RemoveReview(name) => {
                state.overlay = None;
                let api = self.api.clone();
                Effect::future(async move {
                    let done = api.write(&name, &Write::RemoveReview).await.map(|_| ());
                    Action::Removed(name, done)
                })
            }
            Action::Removed(name, result) => {
                match result {
                    Ok(()) => {
                        let label = state.review_row(&name).map_or_else(|| name.clone(), |r| r.label());
                        state.notice = Some(format!("Removed {label}."));
                        if state.review.as_deref() == Some(name.as_str()) {
                            // The next review opens once the list comes back.
                            state.review = None;
                            state.detail = None;
                            state.texts.clear();
                            state.panes = vec![Pane::default()];
                            state.focused = 0;
                            state.recent.clear();
                            state.composer = None;
                            state.open_folders.clear();
                            state.find = None;
                        }
                    }
                    Err(error) => state.notice = Some(error),
                }
                self.load_reviews()
            }
            Action::MarkSeen(paths, undo) => self.write(state, Write::Clear { paths, undo }),
            Action::AttachNote { title, body } => self.write(
                state,
                Write::AddContext {
                    kind: "note".into(),
                    target: None,
                    title: Some(title).filter(|t| !t.trim().is_empty()),
                    body: Some(body),
                },
            ),
            Action::AttachLink(url) => self.write(
                state,
                Write::AddContext {
                    kind: "url".into(),
                    target: Some(url),
                    title: None,
                    body: None,
                },
            ),
            Action::Detach(id) => self.write(state, Write::RemoveContext { id }),
            Action::PromptLoaded(prompt) => {
                match prompt {
                    Ok(prompt) => state.prompt = Some(prompt),
                    Err(error) => state.notice = Some(error),
                }
                Effect::none()
            }
            Action::Copy { text, notice } => {
                state.prompt = Some(text);
                state.copied = Some(notice);
                Effect::none()
            }
            Action::Copied => {
                if let Some(notice) = state.copied.take() {
                    state.prompt = None;
                    state.notice = Some(notice);
                } else if state.prompt.is_some() && state.self_review {
                    state.prompt = None;
                    state.notice = Some("Copied the self-review prompt. Paste it into your agent.".into());
                } else if state.prompt.take().is_some() {
                    let count = state
                        .detail()
                        .map_or(0, |d| d.comments.iter().filter(|c| c.pulled()).count());
                    state.notice = Some(format!(
                        "Copied {} as a prompt. Paste it into your agent.",
                        plural(count, "open comment")
                    ));
                }
                Effect::none()
            }
        }
    }
}

/// How well `query` matches `text`: its letters in order, with more for
/// runs and word starts. `None` when they aren't all there.
pub fn score(query: &str, text: &str) -> Option<i64> {
    let query: Vec<char> = query
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if query.is_empty() {
        return Some(0);
    }
    let raw: Vec<char> = text.chars().collect();
    let lower: Vec<char> = raw.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    // The best of the matches that start at each place the first letter is.
    (0..lower.len())
        .filter(|i| lower[*i] == query[0])
        .filter_map(|start| from(&query, &lower, &raw, start))
        .max()
        .map(|s| s - lower.len() as i64 / 4)
}

fn from(query: &[char], lower: &[char], raw: &[char], start: usize) -> Option<i64> {
    let mut score = 0i64;
    let mut at = start;
    let mut last: Option<usize> = None;
    for q in query {
        let found = (at..lower.len()).find(|i| lower[*i] == *q)?;
        score += 10;
        if last == Some(found.wrapping_sub(1)) {
            score += 15;
        }
        let word = found == 0 || matches!(raw.get(found - 1), Some('/' | '_' | '-' | '.' | ' '));
        if word || raw[found].is_uppercase() {
            score += 20;
        }
        score -= (found - at) as i64;
        last = Some(found);
        at = found + 1;
    }
    Some(score)
}

pub fn plural(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// The folders and files of the tree, as rows in order: folders first,
/// then files, each by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub folder: bool,
    pub open: bool,
}

/// The pull request's changed files as rows, as VS Code's GitHub Pull
/// Requests shows them: a tree with every folder open but those in
/// `closed`, and a folder with nothing in it but one folder shown with it
/// on one row, as `docs/guide`. Or with `list`, every file on its own row,
/// by path.
pub fn pull_rows(paths: &[String], closed: &BTreeSet<String>, list: bool) -> Vec<TreeRow> {
    if list {
        let mut paths: Vec<&String> = paths.iter().collect();
        paths.sort();
        return paths
            .into_iter()
            .map(|p| TreeRow {
                path: p.clone(),
                name: p.clone(),
                depth: 0,
                folder: false,
                open: false,
            })
            .collect();
    }
    #[derive(Default)]
    struct Node {
        folders: std::collections::BTreeMap<String, Node>,
        files: BTreeSet<String>,
    }
    let mut root = Node::default();
    for path in paths {
        let mut node = &mut root;
        let parts: Vec<&str> = path.split('/').collect();
        for part in &parts[..parts.len() - 1] {
            node = node.folders.entry((*part).to_string()).or_default();
        }
        node.files.insert(parts[parts.len() - 1].to_string());
    }
    fn join(prefix: &str, name: &str) -> String {
        if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        }
    }
    fn walk(node: &Node, prefix: &str, depth: usize, closed: &BTreeSet<String>, rows: &mut Vec<TreeRow>) {
        for (name, child) in &node.folders {
            let mut name = name.clone();
            let mut path = join(prefix, &name);
            let mut child = child;
            // A folder holding only one folder goes on one row with it.
            while child.files.is_empty() && child.folders.len() == 1 {
                let (next, inner) = child.folders.iter().next().expect("one folder");
                name = format!("{name}/{next}");
                path = join(&path, next);
                child = inner;
            }
            let open = !closed.contains(&path);
            rows.push(TreeRow {
                path: path.clone(),
                name,
                depth,
                folder: true,
                open,
            });
            if open {
                walk(child, &path, depth + 1, closed, rows);
            }
        }
        for name in &node.files {
            rows.push(TreeRow {
                path: join(prefix, name),
                name: name.clone(),
                depth,
                folder: false,
                open: false,
            });
        }
    }
    let mut rows = Vec::new();
    walk(&root, "", 0, closed, &mut rows);
    rows
}

pub fn tree_rows(paths: &[String], open: &BTreeSet<String>) -> Vec<TreeRow> {
    #[derive(Default)]
    struct Node {
        folders: std::collections::BTreeMap<String, Node>,
        files: BTreeSet<String>,
    }
    let mut root = Node::default();
    for path in paths {
        let mut node = &mut root;
        let parts: Vec<&str> = path.split('/').collect();
        for part in &parts[..parts.len() - 1] {
            node = node.folders.entry((*part).to_string()).or_default();
        }
        node.files.insert(parts[parts.len() - 1].to_string());
    }
    fn walk(node: &Node, prefix: &str, depth: usize, open: &BTreeSet<String>, rows: &mut Vec<TreeRow>) {
        for (name, child) in &node.folders {
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let is_open = open.contains(&path);
            rows.push(TreeRow {
                path: path.clone(),
                name: name.clone(),
                depth,
                folder: true,
                open: is_open,
            });
            if is_open {
                walk(child, &path, depth + 1, open, rows);
            }
        }
        for name in &node.files {
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            rows.push(TreeRow {
                path,
                name: name.clone(),
                depth,
                folder: false,
                open: false,
            });
        }
    }
    let mut rows = Vec::new();
    walk(&root, "", 0, open, &mut rows);
    rows
}

/// What's attached to the review, the description first.
pub fn context(detail: &Detail) -> Vec<&ContextItem> {
    let mut items: Vec<&ContextItem> = detail.context.iter().collect();
    items.sort_by_key(|c| (c.kind != "description", c.at));
    items
}
