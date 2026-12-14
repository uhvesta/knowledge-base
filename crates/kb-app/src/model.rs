//! The app's state and everything that changes it. Views read the state and
//! send actions; nothing here knows about GPUI, so it's tested on its own.

use std::collections::BTreeSet;
use std::sync::Arc;

use kb_core::ops::Op;
use kb_core::{SearchHit, Status, TreeNode};
use tca::{Effect, Reducer};

use crate::backend::{Backend, Detail, Library, NoteRow};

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
    pub fn includes(&self, note: &NoteRow) -> bool {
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
}

/// The command palette while it's open.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Palette {
    pub query: String,
    pub selected: usize,
    /// Full-text matches for the query, once the search returns.
    pub hits: Vec<SearchHit>,
    /// The status a note made from here starts in: the board column the
    /// palette was opened from.
    pub status: Option<Status>,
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
    pub palette: Option<Palette>,
    /// A failure to show until it's dismissed or the next success.
    pub error: Option<String>,
    /// The error is the library failing to load, so the next load that
    /// works clears it. A failed write stays until it's dismissed.
    pub load_failed: bool,
    /// The board shows as a table.
    pub table: bool,
    /// A note being made, by title, to open once it's read.
    pub opening: Option<String>,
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
            palette: None,
            error: None,
            load_failed: false,
            table: false,
            opening: None,
        }
    }
}

impl State {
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
    ShowScope(Scope),
    ShowNote,
    SetStatus(String, Status),
    /// Ticks or unticks the task on a body line (0-based).
    ToggleTask(String, usize),
    Apply(Op),
    Applied(Result<(), String>),
    OpenPalette,
    /// Opens the palette to make a note in a status.
    NewNote(Status),
    ClosePalette,
    SetTable(bool),
    PaletteQuery(String),
    PaletteMove(isize),
    PaletteRun,
    PalettePick(usize),
    PaletteHits(String, Vec<SearchHit>),
    DismissError,
}

/// What the palette can do besides opening a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Makes a note with this title.
    Create(String),
    SetStatus(Status),
    Open(Scope),
    ShowBoard,
    ToggleSidebar,
    ToggleInspector,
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
        Status::Inbox => "Inbox",
        Status::Active => "Active",
        Status::Shelved => "Shelved",
        Status::Blocked => "Blocked",
        Status::Done => "Done",
    }
}

/// How many rows the palette shows.
pub const PALETTE_ROWS: usize = 8;

/// The palette's rows for its query: commands after `>`, tags after `#`,
/// notes otherwise.
pub fn palette_items(state: &State) -> Vec<Item> {
    let Some(palette) = &state.palette else {
        return Vec::new();
    };
    let query = palette.query.trim_start();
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
            detail: format!("in {}", status_label(palette.status.unwrap_or(Status::Inbox))),
            shortcut: "",
        };
        // Opened from a board column, making a note is the point.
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
            shortcut: "⌘B",
        },
        "kanban status",
    ));
    all.push((
        Item {
            kind: ItemKind::Command(Command::ToggleSidebar),
            label: "Toggle sidebar".into(),
            detail: String::new(),
            shortcut: "⌘\\",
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
    if terms.is_empty() {
        let mut recent: Vec<&NoteRow> = library.notes.iter().collect();
        recent.sort_by_key(|n| std::cmp::Reverse(n.updated));
        return recent.into_iter().map(|n| item(n, path(n))).collect();
    }
    // Titles first, as the person types; full-text matches follow.
    let mut by_title: Vec<(usize, &NoteRow)> = library
        .notes
        .iter()
        .map(|n| (score(&terms, &n.summary.title), n))
        .filter(|(s, _)| *s == terms.len())
        .collect();
    by_title.sort_by_key(|a| a.1.summary.title.len());
    let mut items: Vec<Item> = by_title.into_iter().map(|(_, n)| item(n, path(n))).collect();
    for hit in hits {
        if items.iter().any(|i| i.kind == ItemKind::Note(hit.note.id.clone())) {
            continue;
        }
        if let Some(note) = library.note(&hit.note.id) {
            items.push(item(note, hit.snippet.clone().unwrap_or_else(|| path(note))));
        }
    }
    items
}

/// The reducer, with the backend its effects call.
pub struct App {
    backend: Arc<dyn Backend>,
}

impl App {
    pub fn new(backend: Arc<dyn Backend>) -> App {
        App { backend }
    }

    fn load(&self) -> Effect<Action> {
        let backend = self.backend.clone();
        Effect::future(async move { Action::Loaded(backend.library().await) }).cancellable("load", true)
    }

    fn fetch(&self, id: String) -> Effect<Action> {
        let backend = self.backend.clone();
        Effect::future(async move {
            let detail = backend.detail(id.clone()).await;
            Action::DetailLoaded(id, detail)
        })
        .cancellable("detail", true)
    }

    fn select(&self, state: &mut State, id: String) -> Effect<Action> {
        state.route = Route::Note;
        reveal(state, &id);
        let changed = state.selected.as_ref() != Some(&id);
        state.selected = Some(id.clone());
        if changed || state.open_detail().is_none() {
            self.fetch(id)
        } else {
            Effect::none()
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
            ItemKind::Command(Command::Open(scope)) => self.reduce(state, Action::ShowScope(scope)),
            ItemKind::Command(Command::ShowBoard) => {
                state.route = Route::Board;
                Effect::none()
            }
            ItemKind::Command(Command::ToggleSidebar) => self.reduce(state, Action::ToggleSidebar),
            ItemKind::Command(Command::ToggleInspector) => self.reduce(state, Action::ToggleInspector),
        }
    }

    fn search(&self, query: String) -> Effect<Action> {
        let words = words(&query);
        if words.is_empty() || query.starts_with(['>', '#']) {
            return Effect::cancel("search");
        }
        let backend = self.backend.clone();
        Effect::future(async move {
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
                let reload = self.load();
                match state.selected.clone() {
                    Some(id) => reload.and(self.fetch(id)),
                    None => reload,
                }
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
                Effect::none()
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
                if state.selected.as_ref() == Some(&id) {
                    state.detail = Some(detail);
                }
                Effect::none()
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
                Effect::none()
            }
            Action::ToggleInspector => {
                state.inspector = !state.inspector;
                Effect::none()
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
            Action::ToggleTask(id, line) => {
                let Some(detail) = state.detail.as_mut().filter(|d| d.view.note.id == id) else {
                    return Effect::none();
                };
                let Some(body) = toggle_task(&detail.view.body, line) else {
                    return Effect::none();
                };
                detail.view.body = body.clone();
                self.reduce(state, Action::Apply(Op::WriteBody { note: id, body }))
            }
            Action::Apply(op) => {
                let backend = self.backend.clone();
                Effect::future(async move { Action::Applied(backend.apply(op).await) })
            }
            Action::Applied(Ok(())) => {
                if !state.load_failed {
                    state.error = None;
                }
                self.reduce(state, Action::VaultChanged)
            }
            Action::Applied(Err(error)) => {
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
            Action::SetTable(table) => {
                state.table = table;
                Effect::none()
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
                palette.hits.clear();
                self.search(query)
            }
            Action::PaletteMove(by) => {
                let count = palette_items(state).len().min(PALETTE_ROWS);
                if let Some(palette) = &mut state.palette
                    && count > 0
                {
                    palette.selected = (palette.selected as isize + by).rem_euclid(count as isize) as usize;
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
                if let Some(palette) = &mut state.palette
                    && palette.query == query
                {
                    palette.hits = hits;
                }
                Effect::none()
            }
            Action::DismissError => {
                state.error = None;
                Effect::none()
            }
        }
    }
}
