//! The window: the title bar, the sidebar, the open note or the board, the
//! inspector, and the palette over them.
//!
//! The app's state lives in a tca-rust store on GPUI's thread. Views read it
//! and send actions; the store reduces each action at once, and actions its
//! effects send later are reduced by a task on GPUI's foreground executor.
//! Either way the window redraws once for the change.

mod attachments;
mod board;
mod comments;
mod copy;
mod edit;
mod edits;
mod graph;
mod history;
mod inspector;
mod memory;
mod note;
mod outline;
mod palette;
mod review;
mod sidebar;
#[cfg(not(target_family = "wasm"))]
pub mod welcome;

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_core::TreeNode;
use tca::{Effect, LocalStore, Reducer};
use tokio::sync::Notify;

use crate::assets::icon;
use crate::backend::Backend;
use crate::format::plural;
use crate::markdown::{self, Block};
use crate::model::{Action, App as Model, Route, State};
use crate::theme::*;

actions!(
    kb,
    [
        OpenPalette,
        OpenCommands,
        ToggleSidebar,
        ToggleInspector,
        ShowBoard,
        ShowNote,
        ShowHistory,
        ShowGraph,
        ShowComments,
        ToggleSource,
        TogglePreview,
        Save,
        Dismiss,
        CopyMarkdown,
        CopyLink,
        CopyForAgent,
        CompactSelection,
        CopySelection,
        UndoChange,
        RedoChange
    ]
);
actions!(
    kb_sidebar,
    [
        TreeUp,
        TreeDown,
        TreeFirst,
        TreeLast,
        TreeOpen,
        TreeClose,
        TreeEnter,
        ClearFilter
    ]
);
actions!(
    kb_palette,
    [
        SelectUp,
        SelectDown,
        SelectFirst,
        SelectLast,
        SelectPageUp,
        SelectPageDown,
        RunSelected,
        ClosePalette
    ]
);

const WORKSPACE: &str = "Workspace";
const PALETTE: &str = "Palette";
/// The sidebar, its filter field included.
const SIDEBAR: &str = "Sidebar";
/// The sidebar's note tree, where the arrows open and close rows.
const SIDEBAR_TREE: &str = "SidebarTree";
/// The sidebar's filter field.
const SIDEBAR_FIELD: &str = "Sidebar > Input";
/// The palette's search field, inside the palette.
const PALETTE_FIELD: &str = "Palette > Input";
/// Any text field or text area.
const TEXT_FIELD: &str = "Input";

/// The window's sizes, from the mockups.
pub const TITLEBAR: f32 = 52.;
pub use crate::model::SIDEBAR_WIDTH;
/// How long the sidebar takes to slide in or out.
pub const SLIDE: std::time::Duration = std::time::Duration::from_millis(180);
pub const INSPECTOR_WIDTH: f32 = 272.;
pub const FOOTER: f32 = 28.;
/// What comes before the sidebar's button in the title bar (its padding,
/// the window's buttons and a gap), so the button lands at the sidebar's
/// edge.
const TITLEBAR_LEAD: f32 = 100.;

/// A key with `cmd-` on a Mac, `ctrl-` elsewhere.
macro_rules! primary {
    ($key:literal) => {
        if crate::mac_keys() {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

/// A shortcut as the window prints it.
pub fn shortcut(key: &str) -> String {
    if crate::mac_keys() {
        format!("⌘{key}")
    } else {
        format!("Ctrl {key}")
    }
}

/// Sets the app up after `gpui_kit::init`: its fonts in gpui-kit's theme,
/// and its keys.
pub fn init(cx: &mut gpui_kit::App) {
    // gpui-kit's components draw code in the theme's monospace family, which
    // it otherwise picks from what each computer has installed; the app's own
    // keeps the diff view the same on every computer and in the browser.
    gpui_kit::component::Theme::global_mut(cx).mono_font_family = crate::theme::mono().into();
    bind_keys(cx);
}

pub fn bind_keys(cx: &mut gpui_kit::App) {
    cx.bind_keys([
        KeyBinding::new(primary!("k"), OpenPalette, Some(WORKSPACE)),
        // As in VS Code: Shift-O finds a note, Shift-P lists the commands.
        KeyBinding::new(primary!("shift-o"), OpenPalette, Some(WORKSPACE)),
        KeyBinding::new(primary!("shift-p"), OpenCommands, Some(WORKSPACE)),
        KeyBinding::new(primary!("b"), ToggleSidebar, Some(WORKSPACE)),
        KeyBinding::new(primary!("\\"), ToggleSidebar, Some(WORKSPACE)),
        KeyBinding::new(primary!("i"), ToggleInspector, Some(WORKSPACE)),
        KeyBinding::new(primary!("shift-b"), ShowBoard, Some(WORKSPACE)),
        KeyBinding::new(primary!("y"), ShowHistory, Some(WORKSPACE)),
        KeyBinding::new(primary!("g"), ShowGraph, Some(WORKSPACE)),
        KeyBinding::new(primary!("shift-m"), ShowComments, Some(WORKSPACE)),
        KeyBinding::new(primary!("e"), ToggleSource, Some(WORKSPACE)),
        KeyBinding::new(primary!("shift-e"), TogglePreview, Some(WORKSPACE)),
        KeyBinding::new(primary!("s"), Save, Some(WORKSPACE)),
        KeyBinding::new("up", SelectUp, Some(PALETTE)),
        KeyBinding::new("down", SelectDown, Some(PALETTE)),
        KeyBinding::new("ctrl-p", SelectUp, Some(PALETTE)),
        KeyBinding::new("ctrl-n", SelectDown, Some(PALETTE)),
        KeyBinding::new("shift-tab", SelectUp, Some(PALETTE)),
        KeyBinding::new("tab", SelectDown, Some(PALETTE)),
        KeyBinding::new("pageup", SelectPageUp, Some(PALETTE)),
        KeyBinding::new("pagedown", SelectPageDown, Some(PALETTE)),
        // Bound on the field itself, so they outrank its own Home and End,
        // which have nothing to do in a field of one short line.
        KeyBinding::new("home", SelectFirst, Some(PALETTE_FIELD)),
        KeyBinding::new("end", SelectLast, Some(PALETTE_FIELD)),
        KeyBinding::new("enter", RunSelected, Some(PALETTE)),
        KeyBinding::new("escape", ClosePalette, Some(PALETTE)),
        KeyBinding::new("escape", Dismiss, Some(WORKSPACE)),
        KeyBinding::new(primary!("shift-c"), CopyMarkdown, Some(WORKSPACE)),
        // Copy, undo and redo. A text field has its own, which win inside
        // it: these copy the text selected in the note, and undo or redo
        // the last change to the vault made here.
        KeyBinding::new(primary!("c"), CopySelection, Some(WORKSPACE)),
        KeyBinding::new(primary!("z"), UndoChange, Some(WORKSPACE)),
        KeyBinding::new(primary!("shift-z"), RedoChange, Some(WORKSPACE)),
        KeyBinding::new(primary!("alt-l"), CopyLink, Some(WORKSPACE)),
        KeyBinding::new(primary!("alt-c"), CopyForAgent, Some(WORKSPACE)),
        KeyBinding::new(primary!("shift-k"), CompactSelection, Some(WORKSPACE)),
        // Up and down move through the notes from the filter field as well
        // as the tree, so a filtered note is a few keys away; the rest are
        // the tree's alone, and leave the field's caret its own keys.
        KeyBinding::new("up", TreeUp, Some(SIDEBAR)),
        KeyBinding::new("down", TreeDown, Some(SIDEBAR)),
        KeyBinding::new("home", TreeFirst, Some(SIDEBAR_TREE)),
        KeyBinding::new("end", TreeLast, Some(SIDEBAR_TREE)),
        KeyBinding::new("right", TreeOpen, Some(SIDEBAR_TREE)),
        KeyBinding::new("left", TreeClose, Some(SIDEBAR_TREE)),
        KeyBinding::new("enter", TreeEnter, Some(SIDEBAR_TREE)),
        KeyBinding::new("escape", ClearFilter, Some(SIDEBAR_FIELD)),
    ]);
    // A text field copies, undoes and redoes its own text with the same
    // keys, whatever the field binds itself (in the browser on a Mac it
    // binds Ctrl), so they never reach the vault's undo while typing.
    // Ctrl-Y, a field's redo away from a Mac, stays Show history outside one.
    cx.bind_keys([
        KeyBinding::new(primary!("c"), component::input::Copy, Some(TEXT_FIELD)),
        KeyBinding::new(primary!("z"), component::input::Undo, Some(TEXT_FIELD)),
        KeyBinding::new(primary!("shift-z"), component::input::Redo, Some(TEXT_FIELD)),
    ]);
}

/// The reducer, with a nudge to redraw after every change: the palette
/// alone for what only the palette shows, so typing there doesn't build the
/// rest of the window again, and the whole window for anything else.
struct Watched {
    model: Model,
    wake: Arc<Notify>,
    palette_wake: Arc<Notify>,
}

/// Changes only the palette shows.
fn palette_only(action: &Action) -> bool {
    matches!(
        action,
        Action::PaletteQuery(_)
            | Action::PaletteMove(_)
            | Action::PaletteSelect(_)
            | Action::PalettePage(_)
            | Action::PaletteHits(..)
    )
}

impl Reducer for Watched {
    type State = State;
    type Action = Action;

    fn reduce(&self, state: &mut State, action: Action) -> Effect<Action> {
        let quiet = palette_only(&action);
        let effect = self.model.reduce(state, action);
        if quiet {
            self.palette_wake.notify_one();
        } else {
            self.wake.notify_one();
        }
        effect
    }
}

/// Where the text selected in the rendered note is in the note's body.
/// Within one block it's the selected words, with any link or bold run it
/// cuts through taken whole. Across blocks, a block selected from its
/// first word or to its last goes whole, with its list marker or heading
/// marks, so the pill can take its own line.
fn selected_span(parsed: &Parsed, selection: &note::Selection) -> Option<std::ops::Range<usize>> {
    let (start, end) = selection.ends();
    let text = |index: usize| {
        let lines = parsed.ranges.get(index)?.clone();
        let source = parsed.body.get(lines.clone())?;
        let plain = parsed
            .blocks
            .get(index)
            .and_then(note::block_spans)
            .map(crate::markdown::plain);
        Some((lines, source, plain))
    };
    let (lines, source, plain) = text(start.0)?;
    if start.0 == end.0 {
        let plain = plain?;
        let span = crate::markdown::source_span(source, &plain, start.1..end.1);
        return Some(lines.start + span.start..lines.start + span.end);
    }
    let from = match plain {
        Some(plain) if start.1 > 0 && start.1 < plain.len() => {
            lines.start + crate::markdown::source_span(source, &plain, start.1..plain.len()).start
        }
        Some(plain) if start.1 >= plain.len() => parsed.ranges.get(start.0 + 1)?.start,
        _ => lines.start,
    };
    let (lines, source, plain) = text(end.0)?;
    let to = match plain {
        Some(_) if end.1 == 0 => {
            let lines = parsed.ranges.get(end.0 - 1)?;
            lines.start + parsed.body.get(lines.clone())?.trim_end().len()
        }
        Some(plain) if end.1 < plain.len() => lines.start + crate::markdown::source_span(source, &plain, 0..end.1).end,
        // A whole block ends at its last character, not at the blank lines
        // after it, so whatever follows keeps its own line.
        _ => lines.start + source.trim_end().len(),
    };
    (from < to).then_some(from..to)
}

/// The open note's body, parsed once per change.
struct Parsed {
    id: String,
    body: String,
    blocks: Rc<Vec<Block>>,
    /// Where each block's markdown is in the body.
    ranges: Vec<std::ops::Range<usize>>,
}

pub struct Workspace {
    store: LocalStore<Watched>,
    focus: FocusHandle,
    /// The palette's text field.
    query: Entity<InputState>,
    /// The palette, drawn as a view of its own so that typing in it draws
    /// only the palette again.
    palette: Entity<palette::PaletteView>,
    /// The sidebar, drawn as a view of its own and kept as it was drawn
    /// until the state changes.
    sidebar: Entity<sidebar::SidebarView>,
    /// Whether the sidebar showed when last drawn, and how many times it
    /// has slid in or out since the window opened: each slide is an
    /// animation of its own.
    sidebar_shown: bool,
    sidebar_slides: usize,
    /// The sidebar is sliding out, and stays drawn until it's gone.
    sidebar_leaving: Option<Task<()>>,
    /// The palette took a `>`: it lists commands, and shows the `>` beside
    /// the field.
    commands: bool,
    parsed: Option<Parsed>,
    /// The history screen's selected version, worked out.
    shown: Option<history::Shown>,
    /// The graph's notes and their places.
    laid: Option<graph::Laid>,
    /// The attached diff open on its own screen.
    review: Option<review::Shown>,
    /// The graph's open filter menu.
    graph_menu: Option<graph::Menu>,
    /// Where a drag on the graph last was, and whether it has moved.
    graph_drag: Option<(Point<Pixels>, bool)>,
    /// Text being selected in the open note, to comment on.
    selection: Option<note::Selection>,
    /// The field for a new comment on the selected text.
    comment_input: Option<(Entity<InputState>, Subscription)>,
    /// The field for a reply, and the thread it's on.
    reply_input: Option<(String, Entity<InputState>, Subscription)>,
    /// The open note's source, while it shows as source.
    source: Option<SourceEditor>,
    /// The block of the rendered note being edited in place.
    editing: Option<edit::BlockEditor>,
    /// The open note's sections: where the headings were drawn, and which
    /// pills are open.
    sections: note::Sections,
    /// The inspector's status menu is open.
    status_menu: bool,
    /// The title bar's Copy menu is open.
    copy_menu: bool,
    /// Where the press that last closed the Copy menu from outside was.
    copy_closed_at: Option<Point<Pixels>>,
    /// The Copy button says "Copied" for a moment after a copy.
    copied: Option<Task<()>>,
    /// The inspector's field for a new tag, while it's open.
    tag_input: Option<Entity<InputState>>,
    tag_subscription: Option<Subscription>,
    /// The inspector's field for a new to-do, while it's open.
    todo_input: Option<Entity<InputState>>,
    /// The outline's row for a new item, and the note it goes under.
    item_input: Option<(Entity<InputState>, Option<String>)>,
    item_subscription: Option<Subscription>,
    todo_subscription: Option<Subscription>,
    /// The title bar was pressed somewhere other than a control, so moving
    /// the pointer moves the window.
    titlebar_press: bool,
    /// What tells the window the vault changed (a file watch, a live
    /// connection to the server), kept for as long as the window is open.
    watch: Option<Box<dyn std::any::Any>>,
    /// Pictures of the open note's attached images, made once each.
    pictures: std::collections::HashMap<String, Arc<Image>>,
    /// Opens the browser's file chooser, on the web, where GPUI has none;
    /// the files come back through `take_files`.
    picker: Option<Rc<dyn Fn()>>,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(backend: Arc<dyn Backend>, spawn: crate::Spawner, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let layout = backend.layout();
        let can_install_skills = backend.can_install_skills();
        let can_set_memory = backend.can_set_memory();
        let wake = Arc::new(Notify::new());
        let palette_wake = Arc::new(Notify::new());
        let model = Watched {
            model: Model::new(backend).with_pause({
                let executor = cx.background_executor().clone();
                Arc::new(move |pause| Box::pin(executor.timer(pause)))
            }),
            wake: wake.clone(),
            palette_wake: palette_wake.clone(),
        };
        let mut start = match layout {
            Some(layout) => State::default().with_layout(layout),
            None => State::default(),
        };
        start.can_install_skills = can_install_skills;
        start.can_set_memory = can_set_memory;
        let sidebar_shown = start.sidebar;
        let store = LocalStore::with_spawner(move |future| spawn(future), start, model);
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search notes"));
        let me = cx.weak_entity();
        let palette = cx.new(|cx| palette::PaletteView::new(me.clone(), store.clone(), query.clone(), window, cx));
        let sidebar = cx.new(|cx| sidebar::SidebarView::new(me, store.clone(), window, cx));
        let reduce = store.run();
        let tasks = vec![
            cx.spawn(async move |_, _| reduce.await),
            {
                let sidebar = sidebar.downgrade();
                cx.spawn(async move |this, cx| {
                    loop {
                        wake.notified().await;
                        if this.update(cx, |_, cx| cx.notify()).is_err() {
                            break;
                        }
                        sidebar.update(cx, |_, cx| cx.notify()).ok();
                    }
                })
            },
            {
                let palette = palette.downgrade();
                cx.spawn(async move |_, cx| {
                    loop {
                        palette_wake.notified().await;
                        if palette.update(cx, |_, cx| cx.notify()).is_err() {
                            break;
                        }
                    }
                })
            },
        ];
        let subscriptions = Vec::new();
        store.send(Action::Load);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Workspace {
            store,
            focus,
            query,
            palette,
            sidebar,
            sidebar_shown,
            sidebar_slides: 0,
            sidebar_leaving: None,
            commands: false,
            parsed: None,
            shown: None,
            laid: None,
            review: None,
            graph_menu: None,
            graph_drag: None,
            selection: None,
            comment_input: None,
            reply_input: None,
            source: None,
            editing: None,
            sections: note::Sections::default(),
            status_menu: false,
            copy_menu: false,
            copy_closed_at: None,
            copied: None,
            tag_input: None,
            tag_subscription: None,
            todo_input: None,
            item_input: None,
            item_subscription: None,
            todo_subscription: None,
            titlebar_press: false,
            watch: None,
            pictures: Default::default(),
            picker: None,
            _tasks: tasks,
            _subscriptions: subscriptions,
        }
    }

    /// Opens the inspector's field for a new tag on the open note.
    pub fn start_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.read(|s| s.selected.clone()) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Tag"));
        input.update(cx, |input, cx| input.focus(window, cx));
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                move |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        let tags: Vec<String> = input
                            .read(cx)
                            .value()
                            .split([',', ' '])
                            .map(|t| t.trim().trim_start_matches('#').to_string())
                            .filter(|t| !t.is_empty())
                            .collect();
                        if !tags.is_empty() {
                            this.send(
                                Action::Apply(kb_core::ops::Op::AddTags {
                                    note: note.clone(),
                                    tags,
                                }),
                                cx,
                            );
                        }
                        this.end_tag(window, cx);
                    }
                    InputEvent::Blur => this.end_tag(window, cx),
                    _ => {}
                },
            );
        self.tag_subscription = Some(subscription);
        self.tag_input = Some(input);
        cx.notify();
    }

    /// Opens the inspector's field for a new to-do on the open note. Enter
    /// adds it and leaves the field open for the next; Escape or a click
    /// away closes it.
    pub fn start_todo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.read(|s| s.selected.clone()) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Something to do"));
        input.update(cx, |input, cx| input.focus(window, cx));
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                move |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        let text = input.read(cx).value().trim().to_string();
                        if text.is_empty() {
                            this.end_todo(window, cx);
                            return;
                        }
                        this.send(
                            Action::Apply(kb_core::ops::Op::AddTodo {
                                note: note.clone(),
                                text,
                            }),
                            cx,
                        );
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    InputEvent::Blur => this.end_todo(window, cx),
                    _ => {}
                },
            );
        self.todo_subscription = Some(subscription);
        self.todo_input = Some(input);
        cx.notify();
    }

    /// Opens a row in the outline to type a new item in, under `parent` or
    /// at the top. Enter adds it and leaves the row open for the next one.
    pub fn start_item(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("New item"));
        input.update(cx, |input, cx| input.focus(window, cx));
        if let Some(parent) = &parent {
            // Show where it goes.
            if self.read(|s| s.outline_folded.contains(parent)) {
                self.send(Action::FoldItem(parent.clone()), cx);
            }
        }
        let under = parent.clone();
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                move |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        let title = input.read(cx).value().trim().to_string();
                        if title.is_empty() {
                            this.end_item(window, cx);
                            return;
                        }
                        let status = this.read(|s| match s.scope {
                            crate::model::Scope::Status(status) if status != kb_core::Status::Archived => Some(status),
                            _ => None,
                        });
                        this.send(
                            Action::Apply(kb_core::ops::Op::Create {
                                title,
                                kind: None,
                                status,
                                tags: Vec::new(),
                                folder: None,
                                parent: under.clone(),
                                body: None,
                                links: Vec::new(),
                                due: None,
                            }),
                            cx,
                        );
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    InputEvent::Blur => this.end_item(window, cx),
                    _ => {}
                },
            );
        self.item_subscription = Some(subscription);
        self.item_input = Some((input, parent));
        cx.notify();
    }

    fn end_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.item_input.take().is_some() {
            self.item_subscription = None;
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    fn end_todo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.todo_input.take().is_some() {
            self.todo_subscription = None;
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    fn end_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tag_input.take().is_some() {
            self.tag_subscription = None;
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Reloads the vault each time `changes` gets a message, keeping
    /// `watch`, which sends them, for as long as the window is open.
    pub fn listen(
        &mut self,
        watch: Box<dyn std::any::Any>,
        mut changes: tokio::sync::mpsc::UnboundedReceiver<()>,
        cx: &mut Context<Self>,
    ) {
        self.watch = Some(watch);
        self._tasks.push(cx.spawn(async move |this, cx| {
            while changes.recv().await.is_some() {
                if this.update(cx, |this, cx| this.send(Action::VaultChanged, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    /// Has "Add file…" open the browser's chooser, and attaches the files
    /// that `files` gets, from it or dropped on the page, to the open note.
    pub fn take_files(
        &mut self,
        picker: Rc<dyn Fn()>,
        mut files: tokio::sync::mpsc::UnboundedReceiver<Vec<(String, Vec<u8>)>>,
        cx: &mut Context<Self>,
    ) {
        self.picker = Some(picker);
        self._tasks.push(cx.spawn(async move |this, cx| {
            while let Some(files) = files.recv().await {
                if this.update(cx, |this, cx| this.attach_files(files, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    /// Attaches files to the open note.
    pub fn attach_files(&mut self, files: Vec<(String, Vec<u8>)>, cx: &mut Context<Self>) {
        let Some(note) = self.read(|s| s.open_detail().map(|d| d.view.note.id.clone())) else {
            return;
        };
        if !files.is_empty() {
            self.send(Action::Attach { note, files }, cx);
        }
    }

    /// "Add file…": the system's file chooser, then the files it picked.
    pub fn add_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        if let Some(picker) = self.picker.clone() {
            picker();
            return;
        }
        let Some(note) = self.read(|s| s.open_detail().map(|d| d.view.note.id.clone())) else {
            return;
        };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            this.update(cx, |this, cx| this.attach_paths(note, paths, cx)).ok();
        })
        .detach();
    }

    /// "Add a folder…" on the Memory sheet: the system's chooser, then the
    /// folder it picked, saving to the vault the sheet shows until another
    /// is picked for it.
    fn add_memory_folder(&mut self, cx: &mut Context<Self>) {
        let vault = self.read(|s| Some(s.memory.as_ref()?.shown()?.place.clone()));
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(folder) = paths.into_iter().next() else { return };
            let change = kb_core::layers::SetupChange::SaveTo {
                folder: Some(folder.to_string_lossy().into_owned()),
                vault,
            };
            this.update(cx, |this, cx| this.send(Action::ChangeMemory(change), cx))
                .ok();
        })
        .detach();
    }

    /// Reads files from disk and attaches them to `note`.
    pub fn attach_paths(&mut self, note: String, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let read = cx.background_executor().spawn(async move {
            paths
                .into_iter()
                .filter(|path| path.is_file())
                .filter_map(|path| {
                    let name = path.file_name()?.to_string_lossy().into_owned();
                    Some((name, std::fs::read(&path).ok()?))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let files = read.await;
            if !files.is_empty() {
                this.update(cx, |this, cx| this.send(Action::Attach { note, files }, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Sends an action to the store, and redraws.
    pub fn send(&mut self, action: Action, cx: &mut Context<Self>) {
        self.store.send(action);
        cx.notify();
    }

    /// Reads the state.
    pub fn read<T>(&self, read: impl FnOnce(&State) -> T) -> T {
        self.store.with_state(read)
    }

    /// Puts the open note's markdown, link or agent line on the clipboard,
    /// and has the Copy button say so for a moment.
    fn copy(&mut self, what: copy::Copy, cx: &mut Context<Self>) {
        let text = self.read(|state| {
            state
                .open_detail()
                .map(|detail| what.text(&detail.source, &detail.view.note.id, &detail.view.note.title))
        });
        let Some(text) = text else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copy_menu = false;
        self.copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The open note's blocks, parsed again only when its body changed.
    fn blocks(&mut self) -> Option<Rc<Vec<Block>>> {
        // Compared where it is, and copied out only when it changed: this
        // runs on every frame.
        let parsed = &self.parsed;
        let changed = self.store.with_state(|s| {
            let d = s.open_detail()?;
            match parsed {
                Some(p) if p.id == d.view.note.id && p.body == d.view.body => Some(None),
                _ => Some(Some((d.view.note.id.clone(), d.view.body.clone()))),
            }
        })?;
        let Some((id, body)) = changed else {
            return self.parsed.as_ref().map(|p| p.blocks.clone());
        };
        let (blocks, ranges) = markdown::parse_with_ranges(&body);
        let blocks = Rc::new(blocks);
        self.parsed = Some(Parsed {
            id,
            body,
            blocks: blocks.clone(),
            ranges,
        });
        Some(blocks)
    }

    /// The history screen's selected version, diffed again only when it
    /// changed.
    fn shown(&mut self) -> Option<&history::Shown> {
        let shown = self.shown.as_ref().map(|s| s.commit.clone());
        let version = self.store.with_state(|s| {
            s.history
                .as_ref()
                .filter(|_| s.route == Route::History)
                .and_then(|h| h.version.as_ref())
                .map(|v| (shown.as_ref() != Some(&v.commit)).then(|| v.clone()))
        })?;
        if let Some(version) = version {
            let body = kb_core::Note::parse(&version.after)
                .map(|n| n.body().to_string())
                .unwrap_or_else(|_| version.after.clone());
            let lines = |text: &str| crate::syntax::by_line(text, &crate::syntax::highlight("markdown", text));
            self.shown = Some(history::Shown {
                commit: version.commit.clone(),
                rows: Rc::new(crate::diff::unified(&version.before, &version.after)),
                before: Rc::new(lines(&version.before)),
                after: Rc::new(lines(&version.after)),
                blocks: Rc::new(markdown::parse(&body)),
            });
        }
        self.shown.as_ref()
    }

    /// The graph's notes and places, laid out again only when the notes or
    /// lines it shows changed.
    fn laid(&mut self) -> Option<&graph::Laid> {
        let shown = self.store.with_state(|s| {
            let library = s.library.as_ref().filter(|_| s.route == Route::Graph)?;
            Some(crate::graph::visible(library, &s.graph))
        })?;
        if self.laid.as_ref().map(|l| &*l.shown) != Some(&shown) {
            let at = crate::graph::layout(&shown);
            self.laid = Some(graph::Laid {
                shown: Rc::new(shown),
                at: Rc::new(at),
            });
        }
        self.laid.as_ref()
    }

    fn open_palette(&mut self, _: &OpenPalette, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette_with("", window, cx);
    }

    pub fn open_palette_with(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.commands = text.starts_with('>');
        let value = text.trim_start_matches('>').to_string();
        self.send(Action::OpenPalette, cx);
        self.palette.update(cx, |palette, _| palette.opened(window));
        self.query.update(cx, |input, cx| {
            input.set_value(value.clone(), window, cx);
            input.focus(window, cx);
        });
        if !text.is_empty() {
            self.send(Action::PaletteQuery(text.to_string()), cx);
        }
    }

    fn close_palette(&mut self, _: &ClosePalette, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Action::ClosePalette, cx);
        self.commands = false;
        self.focus.focus(window, cx);
    }

    fn run_selected(&mut self, _: &RunSelected, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.read(|s| s.palette.as_ref().map_or(0, |p| p.selected));
        let compact = self.compacts(selected);
        self.send(Action::PaletteRun, cx);
        self.after_palette(window, cx);
        if compact {
            self.compact_selection(window, cx);
        }
    }

    pub fn pick(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let compact = self.compacts(index);
        self.send(Action::PalettePick(index), cx);
        self.after_palette(window, cx);
        if compact {
            self.compact_selection(window, cx);
        }
    }

    /// Whether the palette's row `index` compacts the selection, which the
    /// window does rather than the store, since it knows what's selected.
    fn compacts(&self, index: usize) -> bool {
        self.read(|s| {
            crate::model::palette_items(s)
                .into_iter()
                .nth(index)
                .is_some_and(|item| {
                    item.kind == crate::model::ItemKind::Command(crate::model::Command::CompactSelection)
                })
        })
    }

    /// Gives the keyboard back to the window once the palette closed.
    fn after_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.read(|s| s.palette.as_ref().map(|p| (p.pick.is_some(), p.query.is_empty()))) {
            None => {
                self.commands = false;
                self.focus.focus(window, cx);
            }
            // A command opened the note picker: start it empty.
            Some((true, true)) if self.commands || !self.query.read(cx).value().is_empty() => {
                self.commands = false;
                self.query.update(cx, |input, cx| {
                    input.set_value(String::new(), window, cx);
                    input.focus(window, cx);
                });
            }
            Some(_) => {}
        }
    }

    /// Opens the palette to pick the open note's parent or a note to link to.
    pub fn pick_note(&mut self, pick: crate::model::Pick, window: &mut Window, cx: &mut Context<Self>) {
        self.commands = false;
        self.send(Action::PickNote(pick), cx);
        self.query.update(cx, |input, cx| {
            input.set_value(String::new(), window, cx);
            input.focus(window, cx);
        });
    }
}

impl Workspace {
    /// Opens the open note's history, or goes back to the note from it.
    pub fn toggle_history(&mut self, cx: &mut Context<Self>) {
        if self.read(|s| s.route) == Route::History {
            self.send(Action::ShowNote, cx)
        } else {
            self.send(Action::ShowHistory(None), cx)
        }
    }

    /// Opens the graph, or goes back to the open note from it.
    pub fn toggle_graph(&mut self, cx: &mut Context<Self>) {
        self.graph_menu = None;
        if self.read(|s| s.route) == Route::Graph {
            self.send(Action::ShowNote, cx)
        } else {
            self.send(Action::ShowGraph, cx)
        }
    }
}

impl Workspace {
    /// Shows or hides the open note's comments.
    pub fn toggle_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.read(|s| s.route), Route::Note | Route::Diff) {
            self.send(Action::ShowNote, cx);
            if self.read(|s| s.comments.open) {
                return;
            }
        }
        self.end_comment(window, cx);
        self.reply_input = None;
        self.send(Action::ToggleComments, cx);
    }

    /// The text selected in the rendered note, as it reads there, with a
    /// blank line between blocks. A block with no text of its own, such as
    /// code, comes as its markdown.
    fn selected_text(&self, selection: &note::Selection) -> Option<String> {
        let parsed = self.parsed.as_ref()?;
        let (first, last) = selection.blocks();
        let mut parts = Vec::new();
        for index in first..=last {
            let block = parsed.blocks.get(index)?;
            let part = match note::block_spans(block) {
                Some(spans) => {
                    let text = crate::markdown::plain(spans);
                    let Some(range) = selection.range_in(index, text.len()) else {
                        continue;
                    };
                    text.get(range)?.to_string()
                }
                None => parsed
                    .ranges
                    .get(index)
                    .and_then(|lines| parsed.body.get(lines.clone()))
                    .map(|source| source.trim_end().to_string())
                    .unwrap_or_default(),
            };
            if !part.is_empty() {
                parts.push(part);
            }
        }
        Some(parts.join("\n\n")).filter(|text| !text.is_empty())
    }

    /// Puts the text selected in the note on the clipboard. The selection
    /// stays, as it does in any app.
    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let text = self.selection.as_ref().and_then(|s| self.selected_text(s));
        match text {
            Some(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            None => cx.propagate(),
        }
    }

    /// Starts a comment on the text selected in the note: the panel opens
    /// with a field for it.
    pub fn comment_on_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selection) = self.selection.take() else {
            return;
        };
        let quote = self.selected_text(&selection);
        let Some(quote) = quote else {
            cx.notify();
            return;
        };
        self.send(Action::StartComment(quote), cx);
        self.open_composer(window, cx);
    }

    /// Opens the field for the comment just started, focused.
    fn open_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Add a comment"));
        input.update(cx, |input, cx| input.focus(window, cx));
        let subscription = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let body = input.read(cx).value().to_string();
                this.post_comment(body, window, cx);
            }
        });
        self.comment_input = Some((input, subscription));
    }

    /// Compacts the text selected in the open note into a pill right where
    /// it was: in the source, in the block being edited, or in the rendered
    /// note. What's typed and not yet saved is saved with it.
    pub fn compact_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.read(|s| {
            s.open_detail()
                .filter(|_| s.route == Route::Note && !s.read_only())
                .map(|d| (d.view.note.id.clone(), d.view.body.clone()))
        });
        let Some((note, saved_body)) = open else {
            return;
        };
        let compact = |span, body| kb_core::ops::Op::compact_span(note.clone(), span, body);
        const NOTHING: &str = "Select the text to compact first.";
        if let Some(editor) = self.source.as_mut().filter(|e| e.note == note) {
            let (text, range) = {
                let input = editor.input.read(cx);
                (input.value().to_string(), input.selected_range())
            };
            if range.is_empty() {
                return self.send(Action::Applied(Err(NOTHING.into())), cx);
            }
            let Ok(parsed) = kb_core::Note::parse(&text) else {
                return self.send(
                    Action::Applied(Err("The frontmatter doesn't read, so nothing was compacted.".into())),
                    cx,
                );
            };
            let start = text.len() - parsed.body().len();
            if range.start < start {
                return self.send(
                    Action::Applied(Err("Select text in the note's body, under its frontmatter.".into())),
                    cx,
                );
            }
            let span = range.start - start..range.end - start;
            if let Err(error) = kb_core::compact::cut_span(parsed.body(), span.clone(), "check", None) {
                return self.send(Action::Applied(Err(error.why())), cx);
            }
            // What's typed goes in first, then the pill.
            let mut ops = Vec::new();
            if text != editor.saved {
                ops.push(kb_core::ops::Op::Write {
                    note: note.clone(),
                    text: text.clone(),
                });
            }
            editor.saved = text;
            editor.pending = None;
            ops.push(compact(span, None));
            return self.send(Action::ApplyAll(ops), cx);
        }
        if let Some(editor) = self.editing.as_ref().filter(|e| e.note == note) {
            let (text, range) = {
                let input = editor.input.read(cx);
                (input.value().to_string(), input.selected_range())
            };
            if range.is_empty() {
                return self.send(Action::Applied(Err(NOTHING.into())), cx);
            }
            let Some((body, at)) = crate::model::splice_block_at(&saved_body, editor.range(), editor.original(), &text)
            else {
                return self.send(
                    Action::Applied(Err(
                        "The note changed while you were editing it, so nothing was compacted.".into(),
                    )),
                    cx,
                );
            };
            // The block goes in without blank lines at its ends.
            let lead = text.len() - text.trim_start_matches(['\n', '\r']).len();
            let kept = text.trim_start_matches(['\n', '\r']).trim_end().len();
            let place = |i: usize| at + i.saturating_sub(lead).min(kept);
            let span = place(range.start)..place(range.end);
            // Checked first, so a part that can't go leaves the field open
            // with what's typed in it.
            if let Err(error) = kb_core::compact::cut_span(&body, span.clone(), "check", None) {
                return self.send(Action::Applied(Err(error.why())), cx);
            }
            // Its text goes with the pill, so the field closes unsaved.
            self.editing = None;
            self.focus.focus(window, cx);
            let body = (body != saved_body).then_some(body);
            return self.send(Action::Apply(compact(span, body)), cx);
        }
        let Some(selection) = self.selection.take() else {
            return self.send(Action::Applied(Err(NOTHING.into())), cx);
        };
        let span = self
            .parsed
            .as_ref()
            .filter(|p| p.id == note)
            .and_then(|parsed| selected_span(parsed, &selection));
        match span {
            Some(span) => self.send(Action::Apply(compact(span, None)), cx),
            None => self.send(Action::Applied(Err(NOTHING.into())), cx),
        }
    }

    fn post_comment(&mut self, body: String, window: &mut Window, cx: &mut Context<Self>) {
        if body.trim().is_empty() {
            return;
        }
        self.send(Action::PostComment(body), cx);
        self.end_comment(window, cx);
    }

    fn cancel_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Action::CancelComment, cx);
        self.end_comment(window, cx);
    }

    fn end_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.comment_input.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Opens a field for a reply on a thread.
    fn start_reply(&mut self, thread: String, window: &mut Window, cx: &mut Context<Self>) {
        let me = self
            .read(|s| s.library.as_ref().map(|l| crate::backend::actor_name(&l.actor)))
            .unwrap_or_default();
        let placeholder = if me.is_empty() {
            "Reply".to_string()
        } else {
            format!("Reply as {me}")
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        input.update(cx, |input, cx| input.focus(window, cx));
        let on = thread.clone();
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                move |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        let body = input.read(cx).value().to_string();
                        if !body.trim().is_empty() {
                            this.send(
                                Action::ReplyTo {
                                    thread: on.clone(),
                                    body,
                                },
                                cx,
                            );
                        }
                        this.end_reply(window, cx);
                    }
                    InputEvent::Blur if input.read(cx).value().trim().is_empty() => this.end_reply(window, cx),
                    _ => {}
                },
            );
        self.send(Action::PickThread(Some(thread.clone())), cx);
        self.reply_input = Some((thread, input, subscription));
    }

    fn end_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reply_input.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }
}

/// How many earlier saves the source field remembers.
const EARLIER: usize = 8;

/// How long typing in the source pauses before it's saved.
const SAVE_AFTER: std::time::Duration = std::time::Duration::from_millis(1500);

/// The field holding a note's source, and the text the vault has for it.
struct SourceEditor {
    note: String,
    /// The text last read from the vault or sent to it.
    saved: String,
    /// What was saved before, until the vault's copy of the newest save
    /// is read back: a read that comes back with one of these started
    /// before that save.
    earlier: Vec<String>,
    /// The edit tree's count of steps back, as last taken into the field.
    jumps: u64,
    input: Entity<TextareaState>,
    /// The save that waits for typing to pause.
    pending: Option<Task<()>>,
    _subscription: Subscription,
}

impl Workspace {
    /// Keeps the source field in step with the open note: made when the
    /// note shows as source, given the vault's text when it changes and
    /// nothing is unsaved, and saved and dropped when the note changes or
    /// shows rendered again.
    fn sync_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What the field should hold, copied out only when it isn't what
        // was last saved: this runs on every frame, as the person types.
        let current = self.source.as_ref().map(|e| (&e.note, &e.saved));
        let want = self.store.with_state(|s| {
            if !s.source() || s.route != Route::Note {
                return None;
            }
            s.open_detail().map(|d| match &current {
                Some((note, saved)) if **note == d.view.note.id && **saved == d.source => ((*note).clone(), None),
                _ => (d.view.note.id.clone(), Some(d.source.clone())),
            })
        });
        let Some((note, text)) = want else {
            if self.source.is_some() {
                self.save_source(cx);
                self.source = None;
            }
            return;
        };
        // A step through the edit tree puts its text in the field at once.
        let jumped = self
            .store
            .with_state(|s| s.edits.get(&note).map(|t| (t.jumps, t.nodes[t.current].text.clone())));
        if let Some(editor) = self.source.as_mut()
            && editor.note == note
            && let Some((jumps, text)) = jumped
            && jumps != editor.jumps
        {
            editor.jumps = jumps;
            editor.pending = None;
            if text != editor.saved {
                let before = std::mem::replace(&mut editor.saved, text.clone());
                editor.earlier.push(before);
                if editor.earlier.len() > EARLIER {
                    editor.earlier.remove(0);
                }
                editor.input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
            return;
        }
        if let Some(editor) = self.source.as_mut()
            && editor.note == note
        {
            match text {
                // A read that started before the last save comes back with
                // text the field held earlier: it's out of date, and taking
                // it would throw away what was typed since.
                Some(text) if editor.earlier.contains(&text) => {}
                Some(text) => {
                    let value = editor.input.read(cx).value().to_string();
                    if value == editor.saved && value != text {
                        editor
                            .input
                            .update(cx, |input, cx| input.set_value(text.clone(), window, cx));
                    }
                    editor.saved = text;
                    editor.earlier.clear();
                }
                None => editor.earlier.clear(),
            }
            return;
        }
        let text = text.unwrap_or_default();
        self.save_source(cx);
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .soft_wrap(true)
                .default_value(text.clone())
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let task = cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(SAVE_AFTER).await;
                    this.update(cx, |this, cx| this.send_source(cx)).ok();
                });
                if let Some(editor) = this.source.as_mut() {
                    editor.pending = Some(task);
                }
            }
            InputEvent::Blur => this.save_source(cx),
            _ => {}
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        let jumps = self.store.with_state(|s| s.edits.get(&note).map_or(0, |t| t.jumps));
        self.source = Some(SourceEditor {
            note,
            jumps,
            earlier: Vec::new(),
            saved: text,
            input,
            pending: None,
            _subscription: subscription,
        });
    }

    /// Saves the source now, if it has changed.
    fn save_source(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.source.as_mut() {
            editor.pending = None;
        }
        self.send_source(cx);
    }

    fn send_source(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.source.as_mut() else {
            return;
        };
        let text = editor.input.read(cx).value().to_string();
        if text == editor.saved {
            return;
        }
        let before = std::mem::replace(&mut editor.saved, text.clone());
        editor.earlier.push(before);
        if editor.earlier.len() > EARLIER {
            editor.earlier.remove(0);
        }
        let note = editor.note.clone();
        self.send(Action::SaveSource { note, text }, cx);
    }

    /// The text in the source field, while the note shows as source.
    pub fn source_text(&self, cx: &gpui_kit::App) -> Option<String> {
        self.source.as_ref().map(|e| e.input.read(cx).value().to_string())
    }

    /// Moves the open note to its next way of showing.
    fn toggle_source(&mut self, cx: &mut Context<Self>) {
        let next = self.read(|s| {
            if s.route == Route::Note {
                s.note_mode().next()
            } else {
                crate::model::NoteMode::Source
            }
        });
        self.set_mode(next, cx);
    }

    /// Shows the open note as `mode`, saving what's typed in the way it
    /// showed before.
    pub(super) fn set_mode(&mut self, mode: crate::model::NoteMode, cx: &mut Context<Self>) {
        if self.read(|s| s.source() && s.route == Route::Note) {
            self.save_source(cx);
        }
        self.commit_block(cx);
        self.selection = None;
        self.send(Action::SetMode(mode), cx);
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}

/// How many times any workspace, and any sidebar, has been drawn, for the
/// tests that check typing draws only what it changes.
static DRAWN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub(super) static SIDEBAR_DRAWN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[doc(hidden)]
pub fn workspace_draws() -> usize {
    DRAWN.load(std::sync::atomic::Ordering::Relaxed)
}

#[doc(hidden)]
pub fn sidebar_draws() -> usize {
    SIDEBAR_DRAWN.load(std::sync::atomic::Ordering::Relaxed)
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        DRAWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.sync_source(window, cx);
        self.sync_editing(cx);
        let blocks = self.blocks();
        self.shown();
        self.laid();
        self.sync_review(cx);
        // Drawn from the state where it is: a copy of it, every note in the
        // library included, on every frame, is a frame's worth of time on
        // its own with thousands of notes.
        let store = self.store.clone();
        store.with_state(|state| self.draw(state, blocks, window, cx))
    }
}

impl Workspace {
    fn draw(
        &mut self,
        state: &State,
        blocks: Option<Rc<Vec<Block>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let main = match (state.route, &state.history) {
            (Route::Graph, _) => match &self.laid {
                Some(laid) => graph::view(state, laid, self.graph_menu, cx).into_any_element(),
                None => div().flex_1().bg(color(FIGURE)).into_any_element(),
            },
            (Route::History, Some(history)) => {
                history::view(state, history, self.shown.as_ref(), cx).into_any_element()
            }
            (Route::Board, _) => {
                let adding = self.item_input.as_ref().map(|(input, parent)| outline::Adding {
                    input,
                    parent: parent.as_deref(),
                });
                board::view(state, adding.as_ref(), cx).into_any_element()
            }
            (Route::Diff, _) if state.review.is_some() => match &state.review {
                Some(open) => review::view(state, open, self.review.as_ref(), cx).into_any_element(),
                None => div().into_any_element(),
            },
            _ => {
                let picked = state.comments.picked.as_deref();
                let marks = match (&blocks, state.open_detail()) {
                    (Some(blocks), Some(detail)) => {
                        note::marks(blocks, &detail.threads, picked, self.selection.as_ref())
                    }
                    _ => Default::default(),
                };
                let source = self.source.as_ref().map(|e| &e.input);
                attachments::pictures(state, &mut self.pictures);
                note::view(
                    state,
                    blocks,
                    &marks,
                    source,
                    self.editing.as_ref(),
                    &self.pictures,
                    &self.sections,
                    self.todo_input.as_ref(),
                    cx,
                )
                .into_any_element()
            }
        };
        div()
            .id("workspace")
            .key_context(WORKSPACE)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::open_palette))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.send(Action::ToggleSidebar, cx)))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<SidebarEdge>, _, cx| {
                // The sidebar starts at the window's left edge, so its width
                // is where the pointer is.
                this.send(Action::ResizeSidebar(f32::from(event.event.position.x)), cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleInspector, _, cx| this.send(Action::ToggleInspector, cx)))
            .on_action(
                cx.listener(|this, _: &ShowBoard, _, cx| this.send(Action::ShowScope(crate::model::Scope::All), cx)),
            )
            .on_action(cx.listener(|this, _: &ShowNote, _, cx| this.send(Action::ShowNote, cx)))
            .on_action(cx.listener(|this, _: &ShowHistory, _, cx| this.toggle_history(cx)))
            .on_action(cx.listener(|this, _: &ShowGraph, _, cx| this.toggle_graph(cx)))
            .on_action(cx.listener(|this, _: &ShowComments, window, cx| this.toggle_comments(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleSource, _, cx| this.toggle_source(cx)))
            .on_action(cx.listener(|this, _: &TogglePreview, _, cx| {
                let to = this.read(|s| {
                    if s.route == Route::Note {
                        s.note_mode().preview()
                    } else {
                        crate::model::NoteMode::Preview
                    }
                });
                this.set_mode(to, cx)
            }))
            .on_action(cx.listener(|this, _: &Save, _, cx| {
                this.commit_block(cx);
                this.save_source(cx);
            }))
            .on_action(cx.listener(|this, _: &CopyMarkdown, _, cx| this.copy(copy::Copy::Markdown, cx)))
            .on_action(cx.listener(|this, _: &CopyLink, _, cx| this.copy(copy::Copy::Link, cx)))
            .on_action(cx.listener(|this, _: &CopyForAgent, _, cx| this.copy(copy::Copy::Agent, cx)))
            .on_action(cx.listener(|this, _: &CompactSelection, window, cx| this.compact_selection(window, cx)))
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &UndoChange, _, cx| this.send(Action::UndoChange, cx)))
            .on_action(cx.listener(|this, _: &RedoChange, _, cx| this.send(Action::RedoChange, cx)))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| {
                // Escape closes whichever small menu is open, or the block
                // being edited, and otherwise lets the key go on to
                // whatever else wants it.
                if let Some((menu, asking)) =
                    this.read(|s| s.memory.as_ref().map(|m| (m.menu.is_some(), m.confirm.is_some())))
                {
                    this.send(
                        match (menu, asking) {
                            (true, _) => Action::OpenMemoryMenu(None),
                            (_, true) => Action::AnswerMemory(false),
                            _ => Action::CloseMemory,
                        },
                        cx,
                    );
                } else if this.cancel_block(window, cx) {
                } else if this.status_menu || this.copy_menu || this.graph_menu.is_some() {
                    this.status_menu = false;
                    this.copy_menu = false;
                    this.graph_menu = None;
                    cx.notify();
                } else {
                    cx.propagate();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    // A press anywhere but on the note's text or the
                    // selection's toolbar drops the selection.
                    if this.selection.as_ref().is_some_and(|s| s.at.is_some()) {
                        this.selection = None;
                        cx.notify();
                    }
                }),
            )
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(color(WHITE))
            .font_family(sans())
            .text_size(px(13.))
            .line_height(relative(1.25))
            .text_color(color(TEXT))
            .child(titlebar(
                state,
                self.copy_menu,
                self.copied.is_some(),
                self.slide(state),
                window,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(self.sidebar_slot(state, cx))
                    .child(main)
                    .when(
                        state.comments.open && matches!(state.route, Route::Note | Route::Diff),
                        |d| {
                            d.when_some(state.open_detail(), |d, detail| {
                                d.child(comments::view(
                                    state,
                                    detail,
                                    self.comment_input.as_ref().map(|(input, _)| input),
                                    self.reply_input
                                        .as_ref()
                                        .map(|(thread, input, _)| (thread.as_str(), input)),
                                    cx,
                                ))
                            })
                        },
                    )
                    .when(
                        state.inspector && !state.comments.open && state.route == Route::Note,
                        |d| {
                            d.when_some(state.open_detail(), |d, detail| {
                                d.child(inspector::view(
                                    state,
                                    detail,
                                    self.status_menu,
                                    self.tag_input.as_ref(),
                                    cx,
                                ))
                            })
                        },
                    ),
            )
            .when_some(
                self.selection
                    .as_ref()
                    .filter(|_| state.route == Route::Note)
                    .and_then(|s| s.at),
                |d, at| d.child(selection_toolbar(at, cx)),
            )
            .when_some(state.memory.as_ref(), |d, sheet| d.child(memory::view(sheet, cx)))
            .when_some(state.error.clone(), |d, error| d.child(error_banner(error, DANGER, cx)))
            .when(state.error.is_none(), |d| {
                d.when_some(state.notice.clone(), |d, notice| {
                    d.child(error_banner(notice, ACCENT, cx))
                })
            })
            .into_any_element()
    }
}

impl Workspace {
    /// Which way the sidebar last slid, and the slide's number, once it has
    /// slid at all: the window opens with the sidebar as it was left,
    /// without a slide.
    fn slide(&self, state: &State) -> Option<(bool, usize)> {
        (self.sidebar_slides > 0).then_some((state.sidebar, self.sidebar_slides))
    }

    /// The sidebar, at its width, sliding in or out when it has just been
    /// shown or hidden, with the edge that drags its width.
    fn sidebar_slot(&mut self, state: &State, cx: &mut Context<Self>) -> Option<AnyElement> {
        if state.sidebar != self.sidebar_shown {
            self.sidebar_shown = state.sidebar;
            self.sidebar_slides += 1;
            self.sidebar_leaving = (!state.sidebar).then(|| {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SLIDE).await;
                    this.update(cx, |this, cx| {
                        this.sidebar_leaving = None;
                        cx.notify();
                    })
                    .ok();
                })
            });
        }
        if !state.sidebar && self.sidebar_leaving.is_none() {
            return None;
        }
        let width = state.sidebar_width;
        // The sidebar keeps its width while the slot around it grows or
        // shrinks, so it's drawn once for the slide, not once a frame.
        let slot = div()
            .id("sidebar-slot")
            .relative()
            .h_full()
            .flex_none()
            .overflow_hidden()
            .child(
                self.sidebar
                    .clone()
                    .cached(StyleRefinement::default().w(px(width)).h_full().flex_none()),
            )
            .when(state.sidebar, |d| d.child(sidebar_edge(cx)));
        Some(match self.slide(state) {
            Some((true, n)) => slot
                .with_animation(("sidebar-in", n), slide_animation(), move |d, t| d.w(px(width * t)))
                .into_any_element(),
            Some((false, n)) => slot
                .with_animation(("sidebar-out", n), slide_animation(), move |d, t| {
                    d.w(px(width * (1. - t)))
                })
                .into_any_element(),
            None => slot.w(px(width)).into_any_element(),
        })
    }
}

fn slide_animation() -> Animation {
    Animation::new(SLIDE).with_easing(ease_out_quint())
}

/// What a drag of the sidebar's edge carries.
#[derive(Clone)]
pub struct SidebarEdge;

impl Render for SidebarEdge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The sidebar's right edge, which drags its width, and puts it back on a
/// double click.
fn sidebar_edge(cx: &mut Context<Workspace>) -> impl IntoElement {
    div()
        .id("sidebar-edge")
        .test_support()
        .role(Role::Splitter)
        .aria_label("Resize sidebar")
        .group("sidebar-edge")
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .w(px(6.))
        .cursor(CursorStyle::ResizeLeftRight)
        .on_drag(SidebarEdge, |edge, _, _, cx| {
            cx.stop_propagation();
            cx.new(|_| edge.clone())
        })
        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
            if event.click_count() == 2 {
                this.send(Action::ResizeSidebar(SIDEBAR_WIDTH), cx);
            }
        }))
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(2.))
                .group_hover("sidebar-edge", |s| s.bg(color(ACCENT))),
        )
}

/// A listener on an element of a view of its own, such as the palette or
/// the sidebar, that works on the workspace.
pub(super) fn listener<E: ?Sized>(
    workspace: &WeakEntity<Workspace>,
    f: impl Fn(&mut Workspace, &E, &mut Window, &mut Context<Workspace>) + 'static,
) -> impl Fn(&E, &mut Window, &mut App) + 'static {
    let workspace = workspace.clone();
    move |event, window, cx| {
        workspace.update(cx, |this, cx| f(this, event, window, cx)).ok();
    }
}

/// The window's top view: the workspace, with the palette over it while
/// it's open. The palette sits beside the workspace rather than inside it,
/// and the workspace is kept as it was last drawn until it changes itself,
/// so a key typed in the palette draws the palette alone again, not every
/// note in the sidebar.
pub struct Shell {
    workspace: Entity<Workspace>,
    palette: Entity<palette::PaletteView>,
    store: LocalStore<Watched>,
}

impl Shell {
    pub fn new(workspace: Entity<Workspace>, cx: &App) -> Shell {
        let (palette, store) = {
            let workspace = workspace.read(cx);
            (workspace.palette.clone(), workspace.store.clone())
        };
        Shell {
            workspace,
            palette,
            store,
        }
    }

    /// The workspace inside.
    pub fn workspace(&self) -> &Entity<Workspace> {
        &self.workspace
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.store.with_state(|s| s.palette.is_some());
        let workspace = self.workspace.clone();
        div()
            .relative()
            .size_full()
            .font_family(sans())
            .text_size(px(13.))
            .line_height(relative(1.25))
            .text_color(color(TEXT))
            // Shortcuts that open the palette, or work on the open note,
            // still work while the palette has the keys.
            .key_context(WORKSPACE)
            .on_action(cx.listener(move |this, action: &OpenPalette, window, cx| {
                this.workspace.update(cx, |w, cx| w.open_palette(action, window, cx));
            }))
            .on_action(cx.listener(move |this, _: &OpenCommands, window, cx| {
                this.workspace.update(cx, |w, cx| w.open_palette_with(">", window, cx));
            }))
            .child(workspace.cached(StyleRefinement::default().size_full()))
            .when(open, |d| d.child(self.palette.clone()))
    }
}

/// The titles above a note: its parents, outermost first.
pub fn ancestors(tree: &[TreeNode], id: &str) -> Vec<String> {
    fn walk(nodes: &[TreeNode], id: &str, trail: &mut Vec<String>) -> bool {
        for node in nodes {
            if node.note.id == id {
                return true;
            }
            trail.push(node.note.title.clone());
            if walk(&node.children, id, trail) {
                return true;
            }
            trail.pop();
        }
        false
    }
    let mut trail = Vec::new();
    walk(tree, id, &mut trail);
    trail
}

fn toolbar_button(
    id: &'static str,
    name: &'static str,
    label: &'static str,
    pressed: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .aria_selected(pressed)
        .size(px(28.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .when(pressed, |d| d.bg(color(PRESSED)))
        .hover(|s| s.bg(color(PRESSED)))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(on_click)
        .child(
            svg()
                .path(icon(name))
                .size(px(18.))
                .text_color(color(if pressed { TEXT } else { MUTED })),
        )
}

fn titlebar(
    state: &State,
    copy_menu: bool,
    copied: bool,
    slide: Option<(bool, usize)>,
    _window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let (title, crumbs) = match state.route {
        Route::Board => (
            state.scope.title(),
            state.library.as_ref().map(|l| l.name.clone()).unwrap_or_default(),
        ),
        Route::Graph => {
            let vault = state.library.as_ref().map(|l| l.name.clone()).unwrap_or_default();
            let focus = state
                .graph
                .focus
                .as_ref()
                .and_then(|id| state.library.as_ref()?.note(id))
                .map(|n| n.summary.title.clone());
            let crumbs = match (state.graph.scope, focus, &state.graph.tag) {
                (crate::model::GraphScope::Local, Some(title), _) => format!("{vault} · Around {title}"),
                (_, _, Some(tag)) => format!("{vault} · #{tag}"),
                _ => vault,
            };
            ("Graph".into(), crumbs)
        }
        Route::History => match (state.selected_row(), &state.history) {
            (Some(row), Some(history)) => (
                row.summary.title.clone(),
                format!(
                    "History · {}",
                    plural(history.revisions.as_ref().map_or(0, Vec::len), "version", "versions")
                ),
            ),
            _ => ("History".into(), String::new()),
        },
        Route::Diff => match (state.selected_row(), &state.review) {
            (Some(row), Some(review)) => {
                let label = state
                    .open_detail()
                    .and_then(|d| d.attachments.iter().find(|a| a.name == review.name))
                    .map_or_else(|| review.name.clone(), |a| a.label());
                (row.summary.title.clone(), format!("Review · {label}"))
            }
            _ => ("Review".into(), String::new()),
        },
        Route::Note => match (state.selected_row(), &state.library) {
            (Some(row), Some(library)) => {
                let trail = ancestors(&library.tree, &row.summary.id);
                let mut crumbs = if trail.is_empty() {
                    library.name.clone()
                } else {
                    trail.join(" / ")
                };
                let open = state.open_detail().map_or(0, |d| {
                    d.threads
                        .iter()
                        .filter(|t| t.state != kb_core::ThreadState::Resolved)
                        .count()
                });
                if open > 0 {
                    crumbs.push_str(&format!(" · {}", plural(open, "open comment", "open comments")));
                }
                let files = state.open_detail().map_or(0, |d| d.attachments.len());
                if files > 0 {
                    crumbs.push_str(&format!(" · {}", plural(files, "attachment", "attachments")));
                }
                (row.summary.title.clone(), crumbs)
            }
            _ => ("Knowledge Base".into(), String::new()),
        },
    };
    let workspace = cx.entity().downgrade();
    let open = move |_: &ClickEvent, window: &mut Window, cx: &mut gpui_kit::App| {
        if let Some(workspace) = workspace.upgrade() {
            workspace.update(cx, |this, cx| this.open_palette_with("", window, cx));
        }
    };
    div()
        .id("titlebar")
        .h(px(TITLEBAR))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(16.))
        .pl(px(20.))
        .pr(px(16.))
        .bg(color(CHROME))
        .border_b_1()
        .border_color(color(HAIRLINE))
        // On macOS the app draws the title bar, so it moves the window and
        // zooms it on a double click, as the system's would.
        // A press on a control prevents the default, so its click never
        // turns into a window move.
        .when(cfg!(target_os = "macos"), |d| {
            d.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, _| {
                    this.titlebar_press = false;
                    if window.default_prevented() {
                        return;
                    }
                    match event.click_count {
                        1 => this.titlebar_press = true,
                        2 => window.titlebar_double_click(),
                        _ => {}
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.titlebar_press = false),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, _| {
                if std::mem::take(&mut this.titlebar_press) && event.pressed_button == Some(MouseButton::Left) {
                    window.start_window_move();
                }
            }))
        })
        // Room for the window's own buttons.
        .child(div().w(px(52.)).h(px(12.)).flex_none())
        // The sidebar's button keeps to the sidebar's edge, and slides
        // with it.
        .child({
            let room = (state.sidebar_width - TITLEBAR_LEAD).max(0.);
            let spacer = div().h(px(1.)).flex_none();
            match slide {
                Some((true, n)) => spacer
                    .with_animation(("titlebar-in", n), slide_animation(), move |d, t| d.w(px(room * t)))
                    .into_any_element(),
                Some((false, n)) => spacer
                    .with_animation(("titlebar-out", n), slide_animation(), move |d, t| {
                        d.w(px(room * (1. - t)))
                    })
                    .into_any_element(),
                None => spacer.w(px(if state.sidebar { room } else { 0. })).into_any_element(),
            }
        })
        .child(div().ml(px(-16.)).child(toolbar_button(
            "toggle-sidebar",
            "sidebar",
            "Toggle sidebar",
            false,
            cx.listener(|this, _, _, cx| this.send(Action::ToggleSidebar, cx)),
        )))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .line_height(relative(1.2))
                .child(
                    div()
                        .id("title")
                        .test_support()
                        .aria_label(title.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(title),
                )
                .when(!crumbs.is_empty(), |d| {
                    d.child(
                        div()
                            .id("crumbs")
                            .test_support()
                            .aria_label(crumbs.clone())
                            .text_size(px(11.))
                            .text_color(color(MUTED))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(crumbs),
                    )
                }),
        )
        .when_some(
            state
                .open_detail()
                .filter(|_| state.route == Route::Note)
                .map(|d| (d.view.note.id.clone(), d.view.note.title.clone())),
            |d, (id, title)| d.child(copy::button(copy_menu, copied, &id, &title, cx)),
        )
        .child(div().flex_1())
        .child(
            div()
                .id("search")
                .test_support()
                .role(Role::Button)
                .aria_label("Search notes")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .w(px(220.))
                .h(px(28.))
                .px(px(8.))
                .rounded(px(7.))
                .bg(color(SEARCH_FIELD))
                .text_color(color(MUTED))
                .cursor_text()
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(open)
                .child(svg().path(icon("search")).size(px(14.)).text_color(color(MUTED)))
                .child("Search notes")
                .child(div().ml_auto().child(shortcut("K"))),
        )
        .when(state.open_detail().is_some(), |d| {
            d.child(toolbar_button(
                "show-comments",
                "comment",
                "Comments",
                state.comments.open && matches!(state.route, Route::Note | Route::Diff),
                cx.listener(|this, _, window, cx| this.toggle_comments(window, cx)),
            ))
        })
        .child(toolbar_button(
            "show-graph",
            "graph",
            "Graph",
            state.route == Route::Graph,
            cx.listener(|this, _, _, cx| this.toggle_graph(cx)),
        ))
        .child(toolbar_button(
            "show-history",
            "history",
            "History",
            state.route == Route::History,
            cx.listener(|this, _, _, cx| this.toggle_history(cx)),
        ))
        .child(toolbar_button(
            "toggle-inspector",
            "inspector",
            "Inspector",
            state.inspector && !state.comments.open && state.route == Route::Note,
            cx.listener(|this, _, window, cx| {
                if this.read(|s| s.comments.open) {
                    this.toggle_comments(window, cx);
                    if !this.read(|s| s.inspector) {
                        this.send(Action::ToggleInspector, cx)
                    }
                } else if this.read(|s| s.route) == Route::Note {
                    this.send(Action::ToggleInspector, cx)
                } else {
                    this.send(Action::ShowNote, cx)
                }
            }),
        ))
}

/// The buttons over text selected in the note.
fn selection_toolbar(at: Point<Pixels>, cx: &mut Context<Workspace>) -> impl IntoElement {
    div()
        .id("selection-toolbar")
        .test_support()
        .role(Role::Toolbar)
        .aria_label("Selection")
        .occlude()
        .absolute()
        .left(at.x - px(8.))
        .top(at.y - px(44.))
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(4.))
        .rounded(px(9.))
        .bg(color(WHITE))
        .border_1()
        .border_color(color(CONTROL))
        .shadow(vec![BoxShadow {
            color: hsla(0., 0., 0., 0.14),
            offset: point(px(0.), px(6.)),
            blur_radius: px(20.),
            spread_radius: px(0.),
            inset: false,
        }])
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .id("selection-comment")
                .test_support()
                .role(Role::Button)
                .aria_label("Comment")
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .bg(color(ACCENT))
                .text_color(color(WHITE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.))
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.comment_on_selection(window, cx)))
                .child(svg().path(icon("comment")).size(px(13.)).text_color(color(WHITE)))
                .child("Comment"),
        )
        .child(
            div()
                .id("selection-compact")
                .test_support()
                .role(Role::Button)
                .aria_label("Compact")
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .text_color(color(TEXT))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.))
                .cursor_pointer()
                .hover(|style| style.bg(color(HOVER)))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.compact_selection(window, cx)))
                .child(svg().path(icon("chevron-down")).size(px(11.)).text_color(color(MUTED)))
                .child("Compact"),
        )
}

/// A message over the bottom of the window until it's dismissed: a failure,
/// with a red dot, or news, with a blue one.
fn error_banner(error: String, dot: u32, cx: &mut Context<Workspace>) -> impl IntoElement {
    div()
        .absolute()
        .bottom(px(FOOTER + 12.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .id(if dot == DANGER { "error" } else { "notice" })
                .test_support()
                .role(if dot == DANGER { Role::Alert } else { Role::Status })
                .aria_label(error.clone())
                .max_w(px(560.))
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(14.))
                .py(px(10.))
                .rounded(px(9.))
                .bg(color(WHITE))
                .border_1()
                .border_color(color(CONTROL))
                .shadow(vec![BoxShadow {
                    color: shadow(0.12),
                    offset: point(px(0.), px(8.)),
                    blur_radius: px(24.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .child(div().size(px(8.)).flex_none().rounded_full().bg(color(dot)))
                .child(div().flex_1().child(error))
                .child(
                    div()
                        .id("dismiss-error")
                        .text_color(color(LINK))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.send(Action::DismissError, cx)))
                        .child("Dismiss"),
                ),
        )
}
