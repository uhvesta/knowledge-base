//! The editor's state and everything that changes it. Views read the state
//! and send actions; nothing here knows about GPUI, so it's tested with
//! tca-rust's TestStore.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use tca::{Effect, Reducer};

use crate::api::{Api, ContextItem, Detail, Reviews, Side, Symbols, Verdict, Write};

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
}

impl Route {
    /// Reads an address's path and the part after `#`: `/pulls`,
    /// `/pull/7`, `/pull/7/files` with `#src/sync.rs:9`, and
    /// `/pull/7/code`, the editor in pull request mode. Anything else is
    /// the editor.
    pub fn parse(path: &str, hash: &str) -> Route {
        let parts: Vec<&str> = path.trim_matches('/').split('/').filter(|p| !p.is_empty()).collect();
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
            },
            _ => Route::default(),
        }
    }

    /// The address for this route, as the browser shows it.
    pub fn address(&self) -> String {
        let n = self.number.unwrap_or(0);
        let mut address = match self.view {
            View::Editor if self.number.is_some() => format!("/pull/{n}/code"),
            View::Editor => "/".to_string(),
            View::Pulls => "/pulls".to_string(),
            View::Conversation => format!("/pull/{n}"),
            View::Commits => format!("/pull/{n}/commits"),
            View::Files => format!("/pull/{n}/files"),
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
    ];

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
    /// The pull request's changes as a flat list, not a tree.
    pub pull_list: bool,
    /// An address to open in a new browser tab.
    pub new_tab: Option<String>,
    /// Where things are defined in the checkout, and who calls them.
    pub symbols: Option<Known>,
    pub symbols_loading: bool,
    /// The word clicked in the editor: its other places light up, and F12
    /// goes to its definition.
    pub highlight: Option<Word>,
    /// A list of places open under a line of the editor, as VS Code's
    /// peek: a name's definitions, or who calls it.
    pub peek: Option<Peek>,
    /// A line for the focused editor to scroll to, with the jump it's for.
    pub goto: Option<(String, u32, u64)>,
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

/// A word of a file, at a line as the file is now (1-based).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub path: String,
    pub line: u32,
    pub word: String,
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
    /// Old and new side by side, not one above the other.
    pub split: bool,
    /// Only the changes and a few lines around them, not the whole file.
    pub changes_only: bool,
    /// Lines that differ only in spaces and tabs count as the same.
    pub hide_whitespace: bool,
}

impl State {
    pub fn new(mac: bool) -> State {
        State {
            panes: vec![Pane::default()],
            sidebar: true,
            file_tree: true,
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

    /// Where the browser's address should say the window is.
    pub fn route(&self) -> Route {
        let number = self
            .review
            .as_deref()
            .and_then(|n| self.review_row(n))
            .map(|r| r.number);
        match self.view {
            View::Editor if self.panel == Panel::Pull && number.is_some_and(|n| n > 0) => Route {
                view: View::Editor,
                number,
                file: self.shown_path().map(String::from),
                line: None,
            },
            View::Editor | View::Pulls => Route {
                view: self.view,
                ..Route::default()
            },
            view => match number.filter(|n| *n > 0) {
                Some(number) => Route {
                    view,
                    number: Some(number),
                    file: self.at_file.as_ref().map(|(f, _)| f.clone()),
                    line: self.at_file.as_ref().and_then(|(_, l)| *l),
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
        self.detail()
            .map_or(0, |d| d.comments.iter().filter(|c| !c.resolved).count())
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
    /// Close every folder there, or open them all again.
    CollapsePullFolders,
    /// The pull request's changes as a flat list, or as a tree.
    SetPullList(bool),
    /// rb web's answer to where things are defined.
    SymbolsLoaded(String, Result<Symbols, String>),
    /// A word was clicked in the editor, or the click was elsewhere.
    HighlightWord(Option<Word>),
    /// Go to where a word is defined, as F12 and ⌘-click.
    GoToDefinition(Word),
    /// List who calls what a word names, as Shift-F12.
    ShowCallers(Word),
    /// Go to a line of a file, from a peek's list.
    GoToLine(String, u32),
    ClosePeek,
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
        effect.and(symbols)
    }
}

impl Editor {
    fn load_symbols(&self, state: &mut State) -> Effect<Action> {
        if state.view != View::Editor || state.symbols.is_some() || state.symbols_loading || state.detail().is_none() {
            return Effect::none();
        }
        let Some(name) = state.review.clone() else {
            return Effect::none();
        };
        state.symbols_loading = true;
        let api = self.api.clone();
        Effect::future(async move {
            let symbols = api.symbols(&name).await;
            Action::SymbolsLoaded(name, symbols)
        })
        .cancellable("symbols", true)
    }

    /// Opens a file in the focused editor and scrolls it to a line.
    fn go_to(&self, state: &mut State, path: String, line: u32) -> Effect<Action> {
        state.peek = None;
        state.jumps += 1;
        state.goto = Some((path.clone(), line, state.jumps));
        self.open(state, Tab::File(path))
    }

    /// The definitions a word names, leaving out the one it's on when
    /// others are found.
    fn definitions(symbols: &Symbols, word: &Word) -> Vec<Place> {
        let all: Vec<Place> = symbols
            .named(&word.word, &word.path)
            .into_iter()
            .map(|s| Place {
                name: if s.qualified.is_empty() {
                    s.name.clone()
                } else {
                    s.qualified.clone()
                },
                path: s.file.clone(),
                line: s.line,
            })
            .collect();
        let elsewhere: Vec<Place> = all
            .iter()
            .filter(|p| !(p.path == word.path && p.line == word.line))
            .cloned()
            .collect();
        if elsewhere.is_empty() { all } else { elsewhere }
    }

    fn step(&self, state: &mut State, action: Action) -> Effect<Action> {
        match action {
            Action::Navigate(route) => {
                state.overlay = None;
                let Some(number) = route.number else {
                    if route.view == View::Editor {
                        state.panel = Panel::Explorer;
                    }
                    state.view = route.view;
                    state.wanted = None;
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
                if view == View::Files && state.view != View::Files {
                    state.at_file = state.shown_path().map(|p| (p.to_string(), None));
                }
                if view != View::Files {
                    state.at_file = None;
                }
                state.view = view;
                if view == View::Pulls {
                    self.load_reviews()
                } else {
                    self.read_shown(state)
                }
            }
            Action::OpenPull(name) => {
                state.view = View::Conversation;
                state.at_file = None;
                self.reduce(state, Action::OpenReview(name))
            }
            Action::JumpTo(path, line) => {
                state.menu = None;
                state.jumps += 1;
                state.view = View::Files;
                state.folded.remove(&path);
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
                    state.symbols = None;
                    state.symbols_loading = false;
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
                state.symbols = None;
                state.symbols_loading = false;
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
            Action::SymbolsLoaded(name, symbols) => {
                if state.review.as_deref() != Some(name.as_str()) {
                    return Effect::none();
                }
                state.symbols_loading = false;
                // A failure counts as nothing found, so it isn't asked again
                // until the review changes.
                state.symbols = Some(Known(Arc::new(symbols.unwrap_or_default())));
                Effect::none()
            }
            Action::HighlightWord(word) => {
                state.highlight = word;
                Effect::none()
            }
            Action::GoToDefinition(word) => {
                let Some(Known(symbols)) = state.symbols.clone() else {
                    state.notice = Some("Still finding where things are defined. Try again in a moment.".into());
                    return Effect::none();
                };
                state.highlight = Some(word.clone());
                let mut found = Self::definitions(&symbols, &word);
                match found.len() {
                    0 => {
                        state.notice = Some(format!("No definition found for {}.", word.word));
                        Effect::none()
                    }
                    1 => {
                        let place = found.remove(0);
                        self.go_to(state, place.path, place.line)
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
            Action::ShowCallers(word) => {
                let Some(Known(symbols)) = state.symbols.clone() else {
                    state.notice = Some("Still finding where things are defined. Try again in a moment.".into());
                    return Effect::none();
                };
                state.highlight = Some(word.clone());
                if !symbols.has_calls() {
                    state.notice = Some("Callers come from uh. Install it where rb web runs to see them.".into());
                    return Effect::none();
                }
                // The definition the word is on, or every one it names.
                let named: Vec<usize> = {
                    let here = symbols.defined_at(&word.path, word.line);
                    let here: Vec<usize> = here
                        .into_iter()
                        .filter(|&i| symbols.symbols[i].name == word.word)
                        .collect();
                    if here.is_empty() {
                        symbols.named_at(&word.word, &word.path)
                    } else {
                        here
                    }
                };
                let mut places: Vec<Place> = Vec::new();
                for i in named {
                    for (caller, lines) in symbols.callers(i) {
                        let lines: Vec<u32> = if lines.is_empty() {
                            vec![caller.line]
                        } else {
                            lines.to_vec()
                        };
                        for line in lines {
                            let place = Place {
                                name: caller.name.clone(),
                                path: caller.file.clone(),
                                line,
                            };
                            if !places.contains(&place) {
                                places.push(place);
                            }
                        }
                    }
                }
                let count = places.len();
                state.peek = Some(Peek {
                    path: word.path,
                    line: word.line,
                    title: match count {
                        0 => format!("Nothing calls {}", word.word),
                        1 => format!("1 call of {}", word.word),
                        n => format!("{n} calls of {}", word.word),
                    },
                    places,
                });
                Effect::none()
            }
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
