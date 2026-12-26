//! The window, as VS Code draws it: the review's folders on the left, its
//! files in tabs in the middle, split into groups, and the comments under
//! the lines they're on. ⇧⌘P lists commands, ⇧⌘O opens a file, ⌃Tab moves
//! between open editors, and the title bar switches reviews.

mod about;
mod calls;
pub mod code;
pub mod icons;
pub mod markdown;
mod overlay;
mod pr;
mod pull;

/// The rows a comment box starts at and grows to as you write, so every
/// line you typed stays in view; past the last it scrolls.
pub(crate) const GROW: (usize, usize) = (3, 30);

pub mod select;
mod seti;
pub mod terminal;
mod tree;

pub use pull::primer;

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::base::input::SelectAll;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use tca::{Effect, LocalStore, Reducer};
use tokio::sync::Notify;

use crate::model::{Action, Command, Editor, Overlay, Pane, Panel, State, Tab, View};
use crate::terminal::Shell;
use crate::theme::*;
use terminal::TerminalView;

actions!(
    rb,
    [
        ShowCommands,
        ShowFiles,
        ShowReviews,
        ShowEditors,
        ToggleSidebar,
        ToggleTerminal,
        SplitRight,
        CloseEditor,
        NextChange,
        Dismiss,
        SelectUp,
        SelectDown,
        Choose,
        SendComment,
        CopyPrompt,
        Find,
        FindNext,
        FindPrevious,
        Definition,
        PeekDefinition,
        GoBack
    ]
);

const WORKBENCH: &str = "Workbench";
const PIECE: &str = "ReviewPiece";
const QUICK_INPUT: &str = "QuickInput";
/// Not only "Composer", which an app that draws a piece of this may have too.
const COMPOSER: &str = "ReviewComposer";
const SWITCHER: &str = "Switcher";
const CONFIRM: &str = "Confirm";
const FIND: &str = "Find";

pub const TITLEBAR_HEIGHT: f32 = 35.;
pub const STATUSBAR_HEIGHT: f32 = 28.;
pub const TABS_HEIGHT: f32 = 32.;
pub const SIDEBAR_WIDTH: f32 = 299.;
pub const ACTIVITYBAR_WIDTH: f32 = 44.;

/// A key with `cmd-` on a Mac, `ctrl-` elsewhere.
fn primary(mac: bool, key: &str) -> &'static str {
    // Bound once, when the window opens.
    Box::leak(
        if mac {
            format!("cmd-{key}")
        } else {
            format!("ctrl-{key}")
        }
        .into_boxed_str(),
    )
}

/// The keys of a [`Workbench::piece`]: what sends and drops a comment, and
/// what the editor's own do in it.
/// Everything else stays with the app it's in.
pub fn piece_keys(mac: bool, cx: &mut App) {
    let p = |key: &str| primary(mac, key);
    cx.bind_keys([
        KeyBinding::new(primary(mac, "enter"), SendComment, Some(COMPOSER)),
        KeyBinding::new("escape", Dismiss, Some(COMPOSER)),
        KeyBinding::new("escape", Dismiss, Some(PIECE)),
        KeyBinding::new(p("f"), Find, Some(PIECE)),
        KeyBinding::new(p("p"), ShowFiles, Some(PIECE)),
        KeyBinding::new(p("shift-o"), ShowFiles, Some(PIECE)),
        KeyBinding::new(p("\\"), SplitRight, Some(PIECE)),
        KeyBinding::new("alt-f5", NextChange, Some(PIECE)),
        KeyBinding::new(p("a"), SelectAll, Some(PIECE)),
        KeyBinding::new("escape", Dismiss, Some(QUICK_INPUT)),
        KeyBinding::new("up", SelectUp, Some(QUICK_INPUT)),
        KeyBinding::new("down", SelectDown, Some(QUICK_INPUT)),
        KeyBinding::new("enter", Choose, Some(QUICK_INPUT)),
        KeyBinding::new("escape", Dismiss, Some(FIND)),
        KeyBinding::new("enter", FindNext, Some(FIND)),
        KeyBinding::new("shift-enter", FindPrevious, Some(FIND)),
    ]);
}

/// Sets the editor up after `gpui_kit::init`: the dark theme, the app's
/// fonts in it, and the keys. `mac` says whether ⌘ or Ctrl is the
/// command key.
pub fn init(mac: bool, cx: &mut App) {
    component::Theme::change(component::ThemeMode::Dark, None, cx);
    let theme = component::Theme::global_mut(cx);
    theme.mono_font_family = crate::skin::mono().into();
    theme.font_family = crate::skin::sans().into();
    theme.background = color(EDITOR).into();
    theme.foreground = color(TEXT).into();
    theme.border = color(BORDER).into();
    theme.input = color(0x3C3C3C).into();
    theme.ring = color(FOCUS).into();
    theme.caret = color(0xAEAFAD).into();
    theme.selection = alpha(0x264F78, 1.0);
    // As VS Code's editor: Menlo 12 on 18 on a Mac; line numbers, and the
    // bars beside changed lines, in Dark Modern's colours.
    theme.mono_font_size = px(12.);
    theme.muted_foreground = color(FAINT).into();
    theme.success = color(0x2EA043).into();
    theme.danger = color(0xF85149).into();
    let p = |key: &str| primary(mac, key);
    cx.bind_keys([
        KeyBinding::new(p("shift-p"), ShowCommands, Some(WORKBENCH)),
        KeyBinding::new("f1", ShowCommands, Some(WORKBENCH)),
        KeyBinding::new(p("shift-o"), ShowFiles, Some(WORKBENCH)),
        KeyBinding::new(p("p"), ShowFiles, Some(WORKBENCH)),
        KeyBinding::new(p("r"), ShowReviews, Some(WORKBENCH)),
        // ⌃Tab, as VS Code; browsers keep ⌃Tab for their own tabs, so
        // ⌥Tab (Alt+Tab off a Mac is the system's) and ⌃` do it there too.
        KeyBinding::new("ctrl-tab", ShowEditors, Some(WORKBENCH)),
        KeyBinding::new("alt-`", ShowEditors, Some(WORKBENCH)),
        KeyBinding::new("ctrl-tab", ShowEditors, Some(SWITCHER)),
        KeyBinding::new("alt-`", ShowEditors, Some(SWITCHER)),
        KeyBinding::new(p("b"), ToggleSidebar, Some(WORKBENCH)),
        KeyBinding::new("ctrl-`", ToggleTerminal, Some(WORKBENCH)),
        KeyBinding::new(p("\\"), SplitRight, Some(WORKBENCH)),
        KeyBinding::new(p("w"), CloseEditor, Some(WORKBENCH)),
        KeyBinding::new("alt-f5", NextChange, Some(WORKBENCH)),
        KeyBinding::new(p("alt-c"), CopyPrompt, Some(WORKBENCH)),
        KeyBinding::new(p("a"), SelectAll, Some(WORKBENCH)),
        KeyBinding::new("escape", Dismiss, Some(WORKBENCH)),
        KeyBinding::new("up", SelectUp, Some(QUICK_INPUT)),
        KeyBinding::new("down", SelectDown, Some(QUICK_INPUT)),
        KeyBinding::new("ctrl-p", SelectUp, Some(QUICK_INPUT)),
        KeyBinding::new("ctrl-n", SelectDown, Some(QUICK_INPUT)),
        KeyBinding::new("enter", Choose, Some(QUICK_INPUT)),
        KeyBinding::new("escape", Dismiss, Some(QUICK_INPUT)),
        KeyBinding::new("up", SelectUp, Some(SWITCHER)),
        KeyBinding::new("down", SelectDown, Some(SWITCHER)),
        KeyBinding::new("enter", Choose, Some(SWITCHER)),
        KeyBinding::new("up", SelectUp, Some(CONFIRM)),
        KeyBinding::new("down", SelectDown, Some(CONFIRM)),
        KeyBinding::new("enter", Choose, Some(CONFIRM)),
        KeyBinding::new(p("enter"), SendComment, Some(COMPOSER)),
        KeyBinding::new("escape", Dismiss, Some(COMPOSER)),
        KeyBinding::new(p("f"), Find, Some(WORKBENCH)),
        KeyBinding::new("f3", FindNext, Some(WORKBENCH)),
        KeyBinding::new("shift-f3", FindPrevious, Some(WORKBENCH)),
        KeyBinding::new(p("g"), FindNext, Some(WORKBENCH)),
        KeyBinding::new(p("shift-g"), FindPrevious, Some(WORKBENCH)),
        KeyBinding::new("escape", Dismiss, Some(FIND)),
        KeyBinding::new("f12", Definition, Some(WORKBENCH)),
        KeyBinding::new("alt-f12", PeekDefinition, Some(WORKBENCH)),
        KeyBinding::new("ctrl--", GoBack, Some(WORKBENCH)),
    ]);
    // In the terminal, the keys a shell needs go to the shell: Escape, and
    // off a Mac, Ctrl with P, R, B, W and \. ⇧ with them still reaches the
    // editor, as VS Code leaves them.
    let mut shell_keys = vec![KeyBinding::new("escape", NoAction, Some(terminal::CONTEXT))];
    if !mac {
        for key in ["p", "r", "b", "w", "\\", "alt-c", "a"] {
            shell_keys.push(KeyBinding::new(p(key), NoAction, Some(terminal::CONTEXT)));
        }
    }
    cx.bind_keys(shell_keys);
}

/// The reducer, with a nudge to draw the window again after each change.
pub struct Watched {
    editor: Editor,
    wake: Arc<Notify>,
    /// Counts the actions reduced, so a page can tell its state is unchanged.
    revision: Arc<std::sync::atomic::AtomicU64>,
}

impl Reducer for Watched {
    type State = State;
    type Action = Action;

    fn reduce(&self, state: &mut State, action: Action) -> Effect<Action> {
        let effect = self.editor.reduce(state, action);
        self.revision.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.wake.notify_one();
        effect
    }
}

/// A file's diff as a pane draws it, made again when the file changes.
struct Shown {
    key: String,
    state: Entity<DiffState>,
}

use gpui_kit::component::diff::{DiffLinePosition, DiffSide, DiffState};

/// The comment being written, and its field.
struct ComposerField {
    key: (String, u32, Option<u64>),
    input: Entity<TextareaState>,
    _subscription: Subscription,
}

/// A find: the pane, its file, what's looked for, and which match.
type Found = (usize, String, String, i64);

/// Puts an address in the browser's bar.
pub type Go = Arc<dyn Fn(String)>;

pub struct Workbench {
    store: LocalStore<Watched>,
    focus: FocusHandle,
    /// The question asked before a review is removed.
    confirm: FocusHandle,
    /// The quick input's field.
    query: Entity<InputState>,
    /// The find bar's field.
    find: Entity<InputState>,
    /// Whether the find bar showed when last drawn, to move focus.
    find_shown: bool,
    /// The match the focused editor last scrolled to.
    found: Option<Found>,
    /// The name under the pointer in the editor, and whether its card
    /// shows yet.
    hover: Option<code::Hover>,
    /// A name in Files changed under the pointer with ⌘, Ctrl or ⌥ down.
    pub(crate) pull_hover: Option<pull::PullHover>,
    /// The page that Select All took, whole.
    selected: Option<(View, Option<String>)>,
    _hover_wait: Option<Task<()>>,
    /// The last go to definition the editor scrolled for.
    went: u64,
    /// What the quick input showed when last drawn, to clear its field.
    overlay_kind: Option<std::mem::Discriminant<Overlay>>,
    composer: Option<ComposerField>,
    /// Each pane's open file, by pane and path.
    diffs: HashMap<(usize, String), Shown>,
    tree_scroll: UniformListScrollHandle,
    pull_tree_scroll: UniformListScrollHandle,
    calls_scroll: UniformListScrollHandle,
    /// The file and line Files changed is showing at its top, for the Calls
    /// panel's This file and for Back.
    files_at: std::cell::RefCell<Option<(String, u32)>>,
    /// The pull request view's page.
    pull_scroll: ScrollHandle,
    /// Files changed, as one list of rows, and the rows it last drew.
    files_list: ListState,
    /// How many actions the store has reduced, from [`Watched`].
    revision: Arc<std::sync::atomic::AtomicU64>,
    /// The diff line under the pointer in Files changed: its file and its
    /// index in the diff, so only that line draws its +.
    hover_line: std::cell::RefCell<Option<(String, usize)>>,
    /// The filters Files changed last drew with, and whether the page has
    /// settled since they changed.
    files_filter: std::cell::RefCell<Option<(String, bool)>>,
    /// The menu a press outside it just closed, and where, so that a press
    /// on that menu's own button doesn't open it again.
    menu_closed: std::cell::Cell<Option<(crate::model::Menu, Point<Pixels>)>>,
    files_rows_at: std::cell::Cell<Option<u64>>,
    files_rows: std::cell::RefCell<std::rc::Rc<Vec<pull::files::Row>>>,
    /// The file or line Files changed last went to, and whether it has
    /// finished moving there.
    files_jump: std::cell::RefCell<Option<(pull::files::Jump, bool)>>,
    /// Set when you scroll Files changed yourself, so a jump lets go.
    files_scrolled: std::rc::Rc<std::cell::Cell<bool>>,
    /// Where the jump's row was last frame, from the top of the page.
    files_pin_top: std::cell::Cell<Option<f32>>,
    /// How wide this is, where it's a piece of another app's window.
    width: std::cell::Cell<f32>,
    /// Files changed's filter field.
    file_filter: Entity<InputState>,
    /// The lists' search bar.
    pulls_search: Entity<InputState>,
    /// The tag box's field.
    tag_input: Entity<InputState>,
    /// New review's pull request or folder.
    new_review_input: Entity<InputState>,
    /// Finish your review's summary.
    finish_input: Entity<TextareaState>,
    /// A reply written in the comments view.
    reply_in_input: Entity<TextareaState>,
    /// The conversation it was last for.
    reply_in_for: Option<(u64, u64)>,
    /// The list's menu a press outside it just closed, and where.
    pulls_menu_closed: std::cell::Cell<Option<(crate::model::PullsMenu, Point<Pixels>)>>,
    /// Whether the tag box and Finish your review showed when last drawn,
    /// to focus their fields as they open.
    tag_shown: bool,
    finish_shown: bool,
    /// Whatever tells the window the review changed, kept while it's open.
    watch: Option<Box<dyn std::any::Any>>,
    /// The browser's clipboard, where GPUI's can't reach.
    clipboard: Option<Arc<dyn Fn(String)>>,
    /// Puts an address in the browser's bar, and the address it shows.
    router: Option<(Go, String)>,
    /// Opens an address in a new browser tab.
    new_tab: Option<Go>,
    /// Opens the terminal's shells, when rb web allows it.
    shell: Option<Arc<dyn Shell>>,
    /// Each review's terminal, kept while the window is open.
    terminals: HashMap<String, Entity<TerminalView>>,
    /// Whether the terminal showed when last drawn, to move focus.
    terminal_shown: bool,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// The lines shown above one a go to definition went to.
const ABOVE: u32 = 6;

impl Workbench {
    pub fn new(
        editor: Editor,
        start: State,
        spawn: kb_app::Spawner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let wake = Arc::new(Notify::new());
        let revision = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let model = Watched {
            editor,
            wake: wake.clone(),
            revision: revision.clone(),
        };
        let store = LocalStore::with_spawner(move |future| spawn(future), start, model);
        let reduce = store.run();
        let tasks = vec![
            cx.spawn(async move |_, _| reduce.await),
            cx.spawn(async move |this, cx| {
                loop {
                    wake.notified().await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }),
        ];
        let query = cx.new(|cx| InputState::new(window, cx));
        let subscriptions =
            vec![
                cx.subscribe_in(&query, window, |this, input, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        this.send(Action::Query(text), cx);
                    }
                    InputEvent::PressEnter { .. } => this.send(Action::Choose, cx),
                    _ => {}
                }),
            ];
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
        let mut subscriptions = subscriptions;
        subscriptions.push(
            cx.subscribe_in(&find, window, |this, input, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    this.send(Action::FindQuery(text), cx);
                }
                InputEvent::PressEnter { shift, .. } => this.send(Action::FindMove(if *shift { -1 } else { 1 }), cx),
                _ => {}
            }),
        );
        let file_filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter changed files"));
        subscriptions.push(
            cx.subscribe_in(&file_filter, window, |this, input, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    let text = input.read(cx).value().to_string();
                    this.send(Action::FilterFiles(text), cx);
                }
            }),
        );
        let pulls_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search all reviews, or type a tag"));
        subscriptions.push(cx.subscribe_in(
            &pulls_search,
            window,
            |this, input, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    if this.read(|s| s.pulls_filter()) != text {
                        this.send(Action::PullsQuery(text), cx);
                    }
                }
                InputEvent::Focus => this.send(Action::PullsSuggest(true), cx),
                InputEvent::PressEnter { .. } => this.send(Action::PullsSuggest(false), cx),
                _ => {}
            },
        ));
        let tag_input = cx.new(|cx| InputState::new(window, cx).placeholder("key:value, such as jira:SYNC-412"));
        subscriptions.push(
            cx.subscribe_in(&tag_input, window, |this, input, event: &InputEvent, _, cx| {
                let text = input.read(cx).value().to_string();
                match event {
                    InputEvent::Change => this.send(Action::TagEditor(Some(text)), cx),
                    InputEvent::PressEnter { .. } => this.send(Action::AddTag(text), cx),
                    _ => {}
                }
            }),
        );
        let new_review_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("owner/repo#12, a link, or ~/src/folder"));
        subscriptions.push(
            cx.subscribe_in(
                &new_review_input,
                window,
                |this, input, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        this.send(Action::NewReviewTarget(text), cx);
                    }
                    InputEvent::PressEnter { .. } => this.send(Action::AddReview, cx),
                    _ => {}
                },
            ),
        );
        let finish_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .soft_wrap(true)
                .auto_grow(GROW.0, GROW.1)
                .placeholder("Leave a comment for the review. Markdown works.")
        });
        subscriptions.push(
            cx.subscribe_in(&finish_input, window, |this, input, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    let text = input.read(cx).value().to_string();
                    this.send(Action::FinishBody(text), cx);
                }
            }),
        );
        let reply_in_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .soft_wrap(true)
                .auto_grow(GROW.0, GROW.1)
                .placeholder("Reply")
        });
        subscriptions.push(
            cx.subscribe_in(&reply_in_input, window, |this, input, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    let text = input.read(cx).value().to_string();
                    this.send(Action::ReplyInText(text), cx);
                }
            }),
        );
        store.send(Action::Load);
        let files_scrolled = std::rc::Rc::new(std::cell::Cell::new(false));
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Workbench {
            store,
            focus,
            confirm: cx.focus_handle(),
            query,
            find,
            find_shown: false,
            found: None,
            hover: None,
            pull_hover: None,
            selected: None,
            _hover_wait: None,
            went: 0,
            overlay_kind: None,
            composer: None,
            diffs: HashMap::new(),
            tree_scroll: UniformListScrollHandle::new(),
            pull_tree_scroll: UniformListScrollHandle::new(),
            calls_scroll: UniformListScrollHandle::new(),
            files_at: Default::default(),
            pull_scroll: ScrollHandle::new(),
            // Little more than what shows is laid out, since every frame of a
            // scroll lays all of it out again. The rows just above the top are,
            // so a jump can move down past the bar that stays at the top.
            files_list: {
                let list = ListState::new(0, ListAlignment::Top, px(120.));
                let scrolled = files_scrolled.clone();
                list.set_scroll_handler(move |_, _, _| scrolled.set(true));
                list
            },
            menu_closed: Default::default(),
            revision,
            hover_line: Default::default(),
            files_filter: Default::default(),
            files_rows_at: Default::default(),
            files_rows: Default::default(),
            files_jump: Default::default(),
            files_scrolled,
            files_pin_top: Default::default(),
            width: Default::default(),
            file_filter,
            pulls_search,
            tag_input,
            new_review_input,
            finish_input,
            reply_in_input,
            reply_in_for: None,
            pulls_menu_closed: Default::default(),
            tag_shown: false,
            finish_shown: false,
            watch: None,
            clipboard: None,
            router: None,
            new_tab: None,
            shell: None,
            terminals: HashMap::new(),
            terminal_shown: false,
            _tasks: tasks,
            _subscriptions: subscriptions,
        }
    }

    /// Files changed alone, for another app to draw in its own window: the
    /// file tree, the diffs and the comments on their lines, without the
    /// page's header, title and toolbar. `editor` asks for the review and
    /// takes what's written on it, as it does from `rb web`; the app says
    /// what's changed with [`Workbench::listen`] or `Action::Changed`,
    /// and does what its own toolbar offers by sending actions.
    pub fn piece(
        editor: Editor,
        review: &str,
        view: View,
        mac: bool,
        spawn: kb_app::Spawner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let start = State {
            piece: true,
            uh_extras: false,
            calls_panel: false,
            view,
            review: Some(review.into()),
            ..State::new(mac)
        };
        let mut piece = Self::new(editor, start, spawn, window, cx);
        piece.send(Action::Load, cx);
        piece
    }

    /// Whether Escape has something to close here.
    fn dismisses(state: &State) -> bool {
        state.session_card.is_some() || state.overlay.is_some() || state.composer.is_some() || state.notice.is_some()
    }

    pub fn send(&mut self, action: Action, cx: &mut Context<Self>) {
        // The code comes first where a piece has no room for the files beside it.
        let alone = matches!(action, Action::OpenPullMode(_) | Action::OpenInEditor(_)) && self.width.get() < 640.;
        self.store.send(action);
        if alone && self.read(|s| s.piece && s.sidebar) {
            self.store.send(Action::ToggleSidebar);
        }
        cx.notify();
    }

    /// Where Files changed is, when it shows: the file and line at its top.
    pub(crate) fn files_at(&self) -> Option<(String, u32)> {
        if self.read(|s| s.view == View::Files) {
            self.files_at.borrow().clone()
        } else {
            None
        }
    }

    /// Selects all text of the page that shows, as far as it goes. The
    /// editor's panes aren't one text, so there it does nothing.
    pub fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let page = self.page();
        if page.0 == View::Editor {
            return false;
        }
        gpui_kit::base::TextSelection::clear(window, cx);
        self.selected = Some(page);
        cx.notify();
        true
    }

    /// Takes that back. Says whether there was anything to take back.
    pub fn deselect(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.all_selected();
        if self.selected.take().is_some() {
            cx.notify();
        }
        had
    }

    /// Whether the page that shows is selected whole.
    pub fn all_selected(&self) -> bool {
        self.selected.is_some() && self.selected == Some(self.page())
    }

    /// What that says, as it's copied.
    pub fn all_text(&self, cx: &mut Context<Self>) -> String {
        let store = self.store.clone();
        store.with_state(|state| match state.detail() {
            Some(detail) if state.view == View::Files => pull::files::text(self, state, detail, cx),
            _ => select::said(|| {
                select::begin(0);
                drop(pull::view(self, state, cx));
            }),
        })
    }

    fn page(&self) -> (View, Option<String>) {
        self.read(|s| (s.view, s.review.clone()))
    }

    pub fn read<T>(&self, read: impl FnOnce(&State) -> T) -> T {
        self.store.with_state(read)
    }

    /// Reloads a review each time `changes` names one, keeping `watch`,
    /// which sends them, while the window is open.
    pub fn listen(
        &mut self,
        watch: Box<dyn std::any::Any>,
        mut changes: tokio::sync::mpsc::UnboundedReceiver<String>,
        cx: &mut Context<Self>,
    ) {
        self.watch = Some(watch);
        self._tasks.push(cx.spawn(async move |this, cx| {
            while let Some(review) = changes.recv().await {
                if this
                    .update(cx, |this, cx| this.send(Action::Changed(review), cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// The pull request view's page, for tests to scroll.
    pub fn pull_scroll(&self) -> &ScrollHandle {
        &self.pull_scroll
    }

    /// The name under the pointer in an editor, and whether its card shows.
    pub fn hovered_word(&self) -> Option<(&str, bool)> {
        self.hover.as_ref().map(|h| (h.word.as_str(), h.card))
    }

    /// The line of the name the pointer is on, 1-based.
    pub fn hovered_line(&self) -> Option<u32> {
        self.hover.as_ref().map(|h| h.position.line() as u32)
    }

    /// Files changed's page, one row at a time. Taking it to scroll it
    /// yourself lets go of the place a jump keeps.
    pub fn files_list(&self) -> &ListState {
        self.files_scrolled.set(true);
        &self.files_list
    }

    /// Keeps the browser's address in step with the view, starting from
    /// the address it shows.
    pub fn use_router(&mut self, go: Go, at: String) {
        self.router = Some((go, at));
    }

    /// Lets `>` open pull request mode in a new browser tab. Without it,
    /// `>` opens it here, as `.` does.
    pub fn use_new_tab(&mut self, open: Go) {
        self.new_tab = Some(open);
    }

    /// The browser went back or forward to an address.
    pub fn arrived(&mut self, at: String) {
        if let Some((_, shown)) = &mut self.router {
            *shown = at;
        }
    }

    pub fn use_clipboard(&mut self, write: Arc<dyn Fn(String)>) {
        self.clipboard = Some(write);
    }

    /// Lets the terminal open shells.
    pub fn use_shell(&mut self, shell: Arc<dyn Shell>) {
        self.shell = Some(shell);
    }

    /// The review's terminal, once it has been opened.
    pub fn terminal(&self, review: &str) -> Option<Entity<TerminalView>> {
        self.terminals.get(review).cloned()
    }

    /// The terminal to show, if any: the review's, made the first time.
    fn shown_terminal(&mut self, cx: &mut Context<Self>) -> Option<(String, Entity<TerminalView>)> {
        let review = self.read(|s| (s.terminal && s.terminal_allowed).then(|| s.review.clone()).flatten())?;
        let shell = self.shell.clone()?;
        let view = self
            .terminals
            .entry(review.clone())
            .or_insert_with(|| {
                let review = review.clone();
                cx.new(|cx| TerminalView::new(review, shell, cx))
            })
            .clone();
        Some((review, view))
    }

    /// Keeps the window's own parts in step with the state: the quick
    /// input's field, the comment field, and each pane's diff.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The quick input: cleared and focused as it opens.
        let kind = self.read(|s| s.overlay.as_ref().map(std::mem::discriminant));
        let typed = self.read(|s| {
            !matches!(
                s.overlay,
                Some(Overlay::Editors { .. }) | Some(Overlay::Remove { .. }) | None
            )
        });
        let confirm = self.read(|s| matches!(s.overlay, Some(Overlay::Remove { .. })));
        if kind != self.overlay_kind {
            self.overlay_kind = kind;
            if confirm {
                self.confirm.focus(window, cx);
            } else if kind.is_some() && typed {
                self.query.update(cx, |q, cx| {
                    q.set_value("", window, cx);
                    q.focus(window, cx);
                });
            } else if kind.is_none()
                && let Some(field) = &self.composer
            {
                // Back to the comment that was being written.
                field.input.update(cx, |i, cx| i.focus(window, cx));
            } else {
                self.focus.focus(window, cx);
            }
        }
        // The comment field.
        let want = self.read(|s| s.composer.as_ref().map(|c| (c.path.clone(), c.line, c.reply_to)));
        match (want, self.composer.as_ref()) {
            (None, Some(_)) => {
                self.composer = None;
                self.focus.focus(window, cx);
            }
            (Some(key), current) if current.is_none_or(|c| c.key != key) => {
                let placeholder = if key.2.is_some() {
                    "Reply"
                } else {
                    "Add a comment. Markdown works."
                };
                let input = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .soft_wrap(true)
                        .auto_grow(GROW.0, GROW.1)
                        .placeholder(placeholder)
                });
                input.update(cx, |i, cx| i.focus(window, cx));
                let subscription = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, _, cx| {
                    if let InputEvent::Change = event {
                        let text = input.read(cx).value().to_string();
                        this.store.send(Action::Compose(text));
                    }
                });
                self.composer = Some(ComposerField {
                    key,
                    input,
                    _subscription: subscription,
                });
            }
            _ => {}
        }
        // The browser's address, as the view changes. Not while an address
        // waits for the reviews to be read, which would lose it.
        if let Some((go, shown)) = &mut self.router {
            let at = self
                .store
                .with_state(|s| s.wanted.is_none().then(|| s.route().address()));
            if let Some(at) = at
                && at != *shown
            {
                *shown = at.clone();
                go(at);
            }
        }
        // An address for a new browser tab.
        if let Some(address) = self.read(|s| s.new_tab.clone()) {
            self.store.send(Action::TabOpened);
            match &self.new_tab {
                Some(open) => open(address),
                None => self.store.send(Action::OpenPullMode(false)),
            }
        }
        // The prompt, onto the clipboard.
        if let Some(prompt) = self.read(|s| s.prompt.clone()) {
            match &self.clipboard {
                Some(write) => write(prompt),
                None => cx.write_to_clipboard(ClipboardItem::new_string(prompt)),
            }
            self.store.send(Action::Copied);
        }
        // The terminal: focused as it opens, and focus back as it closes.
        let shown = self.shown_terminal(cx);
        if shown.is_some() != self.terminal_shown {
            self.terminal_shown = shown.is_some();
            match shown {
                Some((_, view)) => view.read(cx).focus.clone().focus(window, cx),
                None => self.focus.focus(window, cx),
            }
        }
        // The Calls panel's This file: the file Files changed is showing.
        if let Some((file, _)) = self.files_at()
            && self.read(|s| s.calls.shown && s.calls.file.as_ref() != Some(&file))
        {
            self.store.send(Action::CallsFile(file));
        }
        self.sync_pulls(window, cx);
        code::sync(self, cx);
        self.go_to_line(cx);
        // The find bar: focused as it opens, and the editor shows the match.
        let find = self.read(|s| s.find.clone());
        if find.is_some() != self.find_shown {
            self.find_shown = find.is_some();
            if let Some(find) = &find {
                self.focus_find(&find.query, window, cx);
            } else {
                self.found = None;
                self.focus.focus(window, cx);
            }
        }
        self.show_match(cx);
    }

    /// The lists' fields: the search bar holds the filter, and the tag box,
    /// New review and Finish your review hold what the state says.
    fn sync_pulls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (filter, tag, target, finish) = self.read(|s| {
            (
                s.pulls_filter(),
                s.tag_editor.clone(),
                s.new_review.target.clone(),
                s.finish.as_ref().map(|f| f.body.clone()),
            )
        });
        let set = |field: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut Context<Self>| {
            if field.read(cx).value() != text {
                let text = text.to_string();
                field.update(cx, |f, cx| f.set_value(text, window, cx));
            }
        };
        set(&self.pulls_search, &filter, window, cx);
        set(&self.new_review_input, &target, window, cx);
        if let Some(tag) = &tag {
            set(&self.tag_input, tag, window, cx);
        }
        if tag.is_some() != self.tag_shown {
            self.tag_shown = tag.is_some();
            if self.tag_shown {
                self.tag_input.update(cx, |f, cx| f.focus(window, cx));
            } else {
                self.focus.focus(window, cx);
            }
        }
        if let Some(body) = &finish
            && self.finish_input.read(cx).value() != body.as_str()
        {
            let body = body.clone();
            self.finish_input.update(cx, |f, cx| f.set_value(body, window, cx));
        }
        let reply = self.read(|s| s.reply_in.as_ref().map(|(n, id, _)| (*n, *id)));
        if reply != self.reply_in_for {
            self.reply_in_for = reply;
            if reply.is_some() {
                self.reply_in_input.update(cx, |f, cx| {
                    f.set_value("", window, cx);
                    f.focus(window, cx);
                });
            }
        }
        if finish.is_some() != self.finish_shown {
            self.finish_shown = finish.is_some();
            if finish.is_some() {
                self.finish_input.update(cx, |f, cx| f.focus(window, cx));
            } else {
                self.focus.focus(window, cx);
            }
        }
    }

    /// Puts the find bar's text back, all of it picked, and the caret there.
    fn focus_find(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        let query = query.to_string();
        self.find.update(cx, |field, cx| {
            if field.value() != query.as_str() {
                field.set_value(query, window, cx);
            }
            field.focus(window, cx);
            field.select_all(window, cx);
        });
    }

    /// Scrolls the focused editor to the find bar's match when it moves.
    fn show_match(&mut self, cx: &mut Context<Self>) {
        let wanted = self.read(|s| {
            let find = s.find.as_ref()?;
            Some((s.focused, s.shown_path()?.to_string(), find.query.clone(), find.at))
        });
        if wanted == self.found {
            return;
        }
        self.found = wanted.clone();
        let Some((pane, path, query, at)) = wanted else { return };
        let Some(shown) = self.diffs.get(&(pane, path)) else {
            // Not read yet: tried again once it is.
            self.found = None;
            return;
        };
        let state = shown.state.clone();
        let Some(file) = state.read(cx).files().first().cloned() else {
            return;
        };
        let matches = code::find(&file, &query);
        if let Some((position, _)) = matches.get(code::current(at, matches.len())) {
            let position = position.clone();
            state.update(cx, |s, cx| s.scroll_to_line(position, cx));
        }
    }

    /// Scrolls the focused editor to the line a go to definition went to,
    /// once its file is read.
    fn go_to_line(&mut self, cx: &mut Context<Self>) {
        let wanted = self.read(|s| s.goto.clone().map(|g| (s.focused, g)));
        let Some((pane, (path, line, jump))) = wanted else {
            return;
        };
        let side = if self.read(|s| s.at_base) {
            DiffSide::Original
        } else {
            DiffSide::Modified
        };
        if jump == self.went {
            return;
        }
        let Some(shown) = self.diffs.get(&(pane, path.clone())) else {
            return;
        };
        self.went = jump;
        let at = |line: u32| DiffLinePosition::new(path.clone(), side, line as usize);
        shown.state.update(cx, |s, cx| {
            s.scroll_to_line(at(line), cx);
            // With what's above it in sight, as an editor shows it.
            s.scroll_to_line(at(line.saturating_sub(ABOVE).max(1)), cx);
        });
    }

    /// The pointer moved over the editor's text: a name defined in the
    /// checkout lights up as a link while ⌘ (Ctrl) is down, and its card
    /// shows once the pointer rests.
    pub(crate) fn hovered(&mut self, hover: Option<code::Hover>, cx: &mut Context<Self>) {
        // Only over a name that leads somewhere.
        let hover = hover.filter(|h| {
            self.read(|s| {
                s.leads(&h.as_word()).unwrap_or_else(|| {
                    s.symbols
                        .as_ref()
                        .is_some_and(|k| !k.0.named_at(&h.word, &h.path).is_empty())
                })
            })
        });
        let same = match (&self.hover, &hover) {
            (Some(a), Some(b)) => a.same_word(b),
            (None, None) => true,
            _ => false,
        };
        if same {
            if let (Some(now), Some(new)) = (&mut self.hover, hover)
                && now.link != new.link
            {
                now.link = new.link;
                cx.notify();
            }
            return;
        }
        self.hover = hover;
        self._hover_wait = None;
        cx.notify();
        if self.hover.is_some() {
            self._hover_wait = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(450))
                    .await;
                this.update(cx, |this, cx| {
                    if let Some(hover) = &mut this.hover {
                        hover.card = true;
                        cx.notify();
                    }
                })
                .ok();
            }));
        }
    }

    fn on_action<A: gpui_kit::Action>(action: Action) -> impl Fn(&mut Self, &A, &mut Window, &mut Context<Self>) {
        move |this, _, _, cx| this.send(action.clone(), cx)
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(window, cx);
        // Text on the page is numbered in reading order from the top.
        select::begin(0);
        let selection = gpui_kit::base::Theme::global(cx).tokens.colors.selection;
        select::cover(self.all_selected().then_some(selection));
        let store = self.store.clone();
        store.with_state(|state| self.draw(state, window, cx))
    }
}

impl Workbench {
    fn draw(&mut self, state: &State, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let page: Vec<AnyElement> = if state.view == View::Editor {
            self.editor_page(state, window, cx)
        } else {
            vec![pull::view(self, state, cx)]
        };
        div()
            .id("workbench")
            .key_context(if state.piece { PIECE } else { WORKBENCH })
            .track_focus(&self.focus)
            // Copying selected text keeps the empty lines of code in it,
            // which the window's own copy drops.
            .on_action(cx.listener(|this, _: &gpui_kit::base::input::Copy, window, cx| {
                let text = if this.all_selected() {
                    this.all_text(cx)
                } else {
                    select::copied(&gpui_kit::base::TextSelection::selected_text(window, cx))
                };
                if text.is_empty() {
                    cx.propagate();
                } else {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
                if !this.select_all(window, cx) {
                    cx.propagate();
                }
            }))
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                this.deselect(cx);
            }))
            .on_action(cx.listener(Self::on_action::<ShowCommands>(Action::ShowCommands)))
            .on_action(cx.listener(Self::on_action::<ShowFiles>(Action::ShowFiles)))
            .on_action(cx.listener(Self::on_action::<ShowReviews>(Action::ShowReviews)))
            .on_action(cx.listener(Self::on_action::<ShowEditors>(Action::ShowEditors)))
            .on_action(cx.listener(Self::on_action::<ToggleSidebar>(Action::ToggleSidebar)))
            .on_action(cx.listener(Self::on_action::<ToggleTerminal>(Action::ToggleTerminal)))
            .on_action(cx.listener(Self::on_action::<SplitRight>(Action::SplitRight)))
            .on_action(cx.listener(Self::on_action::<CloseEditor>(Action::CloseEditor)))
            .on_action(cx.listener(Self::on_action::<NextChange>(Action::NextChange)))
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| {
                if this.deselect(cx) {
                    return;
                }
                // In a piece, Escape is the app's once nothing here is open.
                if this.read(|s| s.piece && !Self::dismisses(s)) {
                    return cx.propagate();
                }
                this.send(Action::Dismiss, cx);
            }))
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                this.send(Action::ShowFind, cx);
                // Again with the bar open: back to its field, as VS Code.
                if this.find_shown {
                    let query = this
                        .read(|s| s.find.as_ref().map(|f| f.query.clone()))
                        .unwrap_or_default();
                    this.focus_find(&query, window, cx);
                }
            }))
            .on_action(cx.listener(Self::on_action::<FindNext>(Action::FindMove(1))))
            .on_action(cx.listener(Self::on_action::<FindPrevious>(Action::FindMove(-1))))
            .on_action(cx.listener(Self::on_action::<SelectUp>(Action::Move(-1))))
            .on_action(cx.listener(Self::on_action::<SelectDown>(Action::Move(1))))
            .on_action(cx.listener(Self::on_action::<Choose>(Action::Choose)))
            .on_action(cx.listener(Self::on_action::<SendComment>(Action::Send)))
            .on_action(cx.listener(Self::on_action::<CopyPrompt>(Action::Run(Command::CopyPrompt))))
            // F12 acts on the name last clicked, as VS Code's
            // act on the one the cursor is in.
            .on_action(cx.listener(|this, _: &Definition, _, cx| {
                // In a peek, F12 goes to the definition it shows, unless
                // you've clicked another name since.
                if this.read(|s| {
                    s.def_peek
                        .as_ref()
                        .is_some_and(|p| !p.places.is_empty() && s.highlight.as_ref().is_none_or(|w| *w == p.word))
                }) {
                    return this.send(Action::DefPeekGo, cx);
                }
                match this.read(|s| s.highlight.clone()) {
                    _ if !this.read(|s| s.uh_extras) => {}
                    Some(word) => this.send(Action::GoToDefinition(word), cx),
                    None => this.send(Action::Notice("Click a name, then press F12.".into()), cx),
                }
            }))
            .on_action(cx.listener(
                |this, _: &PeekDefinition, _, cx| match this.read(|s| s.highlight.clone()) {
                    _ if !this.read(|s| s.uh_extras) => {}
                    Some(word) => this.send(Action::PeekDefinition(word), cx),
                    None => this.send(Action::Notice("Click a name, then press ⌥F12.".into()), cx),
                },
            ))
            .on_action(cx.listener(Self::on_action::<GoBack>(Action::GoBack)))
            // `.` on the GitHub view opens the editor in pull request mode,
            // and `>` does in a new tab, as on GitHub. Only while nothing
            // that takes typing has focus, so `.` still types in a field.
            .when(state.view != View::Editor && state.review.is_some(), |d| {
                d.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    let keys = &event.keystroke;
                    if !this.focus.is_focused(window)
                        || keys.modifiers.control
                        || keys.modifiers.platform
                        || keys.modifiers.alt
                    {
                        return;
                    }
                    // Shift-J and Shift-K go down and up the review's stack.
                    if keys.modifiers.shift && matches!(keys.key.as_str(), "j" | "k" | "J" | "K") {
                        cx.stop_propagation();
                        let by = if keys.key.eq_ignore_ascii_case("j") { -1 } else { 1 };
                        this.send(Action::StackMove(by), cx);
                        return;
                    }
                    let new_tab = match (keys.key.as_str(), keys.key_char.as_deref(), keys.modifiers.shift) {
                        (_, Some(">"), _) | (">", _, _) | (".", _, true) => true,
                        (".", _, false) | (_, Some("."), _) => false,
                        _ => return,
                    };
                    cx.stop_propagation();
                    this.send(Action::OpenPullMode(new_tab), cx);
                }))
            })
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(color(SHELL))
            .font_family(crate::skin::sans())
            .text_size(px(13.))
            .line_height(relative(1.4))
            .text_color(color(TEXT))
            .children(page)
            .when(state.piece, |d| d.child(self.measure(cx)))
            .when(state.view == View::Editor, |d| {
                d.children(pull::session_card(state, cx))
            })
            .when(state.overlay.is_some(), |d| d.child(overlay::view(self, state, cx)))
            .into_any_element()
    }

    /// Notes how wide a piece is, which its app decides.
    fn measure(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity().downgrade();
        gpui_kit::canvas(
            move |bounds, _, cx| {
                let width = f32::from(bounds.size.width);
                let changed = |this: &mut Self, cx: &mut Context<Self>| {
                    if this.width.replace(width) != width {
                        cx.notify();
                    }
                };
                me.update(cx, changed).ok();
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// Whether the editors of a piece have too little room for the words on
    /// their bars.
    fn is_narrow(&self, state: &State) -> bool {
        let bars = 46. + if state.sidebar { SIDEBAR_WIDTH } else { 0. };
        state.piece && self.width.get() - bars < 800.
    }

    /// The editor: the title bar, the folders, the editors and the status
    /// bar.
    fn editor_page(&mut self, state: &State, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let count = state.panes.len();
        let editors = card()
            .id("editors")
            .flex_1()
            .min_w_0()
            .flex()
            .bg(color(EDITOR))
            .children(
                state
                    .panes
                    .iter()
                    .enumerate()
                    .map(|(i, pane)| self.pane(state, i, count, pane, window, cx)),
            );
        vec![
            if state.piece {
                // The app has its own bar over it.
                div().flex_none().h(px(4.)).into_any_element()
            } else {
                self.titlebar(state, cx).into_any_element()
            },
            // Each part a card, as VS Code's Modern layout: the activity
            // bar and the explorer, the editors, and the terminal.
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .gap(px(4.))
                .px(px(4.))
                .pb(px(4.))
                .child(
                    card()
                        .flex_none()
                        .flex()
                        .bg(color(SIDEBAR))
                        .child(self.activitybar(state, cx))
                        .when(state.sidebar, |d| {
                            d.child(div().w(px(1.)).h_full().bg(color(CARD_BORDER)))
                                .map(|d| match state.panel {
                                    Panel::Explorer => d.child(tree::view(self, state, cx).into_any_element()),
                                    Panel::Pull => d.child(pr::view(self, state, cx).into_any_element()),
                                })
                        }),
                )
                .child(editors)
                .when_some(self.shown_terminal(cx), |d, (review, view)| {
                    let me = cx.entity().downgrade();
                    d.child(terminal::panel(&view, &review, move |_, cx| {
                        if let Some(me) = me.upgrade() {
                            me.update(cx, |this, cx| this.send(Action::ToggleTerminal, cx));
                        }
                    }))
                })
                .into_any_element(),
            self.statusbar(state, cx).into_any_element(),
        ]
    }

    fn titlebar(&self, state: &State, cx: &mut Context<Self>) -> impl IntoElement {
        let label = state
            .detail()
            .map(|d| d.review.label())
            .or_else(|| state.review.clone())
            .unwrap_or_else(|| "No reviews yet".into());
        div()
            .id("titlebar")
            .flex_none()
            .h(px(TITLEBAR_HEIGHT))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .bg(color(SHELL))
            .child(
                div()
                    .id("review-switcher")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(format!("Switch review: {label}"))
                    .w(relative(0.38))
                    .min_w(px(240.))
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .pl(px(9.))
                    .pr(px(8.))
                    .rounded(px(6.))
                    .bg(alpha(0xFFFFFF, 0.05))
                    .border_1()
                    .border_color(alpha(0xCCCCCC, 0.2))
                    .text_color(color(TEXT))
                    .cursor_pointer()
                    .hover(|s| s.bg(alpha(0xFFFFFF, 0.08)).border_color(alpha(0xCCCCCC, 0.3)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ShowReviews, cx)))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(label),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .right(px(6.))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(tool(
                        "toggle-sidebar",
                        "Toggle Primary Side Bar",
                        if state.sidebar {
                            "layout-sidebar-left"
                        } else {
                            "layout-sidebar-left-off"
                        },
                        cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ToggleSidebar, cx)),
                    ))
                    .when(state.terminal_allowed, |d| {
                        d.child(tool(
                            "toggle-terminal",
                            "Toggle Terminal",
                            if state.terminal {
                                "layout-sidebar-right"
                            } else {
                                "layout-sidebar-right-off"
                            },
                            cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ToggleTerminal, cx)),
                        ))
                    }),
            )
    }

    /// The bar of icons on the far left, as VS Code's: the menu, the
    /// explorer, and going to a file.
    fn activitybar(&self, state: &State, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: &'static str, label: &'static str, icon: &'static str, on: bool| {
            div()
                .id(id)
                .test_support()
                .role(Role::Button)
                .aria_label(label)
                .size(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .cursor_pointer()
                .when(on, |d| d.bg(alpha(0xFFFFFF, 0.06)))
                .hover(|s| s.bg(alpha(0xFFFFFF, 0.08)))
                .child(
                    svg()
                        .flex_none()
                        .path(icons::codicon(icon))
                        .size(px(24.))
                        .text_color(color(if on { ICON } else { ICON_DIM })),
                )
        };
        div()
            .id("activitybar")
            .flex_none()
            .w(px(ACTIVITYBAR_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(7.))
            .pt(px(3.))
            .when(!state.piece, |d| {
                d.child(
                    item("activity-menu", "Show All Commands", "menu", false)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ShowCommands, cx))),
                )
            })
            .child(
                item(
                    "activity-explorer",
                    "Explorer",
                    "files",
                    pr::shows(state, Panel::Explorer),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ShowPanel(Panel::Explorer), cx))),
            )
            .child(
                item("activity-search", "Go to File", "search", false)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ShowFiles, cx))),
            )
            .when(state.detail().is_some(), |d| {
                d.child(
                    item(
                        "activity-pull",
                        "Pull Request",
                        "git-pull-request",
                        pr::shows(state, Panel::Pull),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ShowPanel(Panel::Pull), cx))),
                )
            })
    }

    fn statusbar(&self, state: &State, cx: &mut Context<Self>) -> impl IntoElement {
        let detail = state.detail();
        let branch = detail.and_then(|d| d.review.branch.clone());
        let changed = detail.map_or(0, |d| d.files.len());
        let comments = state.open_comments();
        let new = state.new_comments();
        let host = match &state.reviews {
            Some(Ok(r)) if !r.host.is_empty() => Some(r.host.clone()),
            _ => None,
        };
        let error = match (&state.reviews, &state.detail) {
            (Some(Err(e)), _) | (_, Some(Err(e))) => Some(e.clone()),
            _ => None,
        };
        let item = |id: &'static str, icon: Option<&'static str>, text: String| {
            div()
                .id(id)
                .test_support()
                .aria_label(text.clone())
                .flex()
                .items_center()
                .gap(px(4.))
                .h_full()
                .px(px(6.))
                .rounded(px(4.))
                .hover(|s| s.bg(alpha(0xFFFFFF, 0.12)))
                .when_some(icon, |d, icon| d.child(icons::glyph(icon, TEXT).size(px(14.))))
                .child(text)
        };
        div()
            .id("statusbar")
            .flex_none()
            .h(px(STATUSBAR_HEIGHT))
            .px(px(12.))
            .pb(px(4.))
            .flex()
            .items_center()
            .gap(px(2.))
            .bg(color(SHELL))
            .text_size(px(12.))
            .text_color(color(TEXT))
            .when_some(host, |d, host| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .h_full()
                        .px(px(6.))
                        .rounded(px(4.))
                        .bg(color(ACCENT))
                        .text_color(color(BRIGHT))
                        .child(icons::glyph("remote", BRIGHT).size(px(14.)))
                        .child(format!("rb: {host}")),
                )
            })
            .when_some(branch, |d, branch| {
                d.child(item("status-branch", Some("git-branch"), branch))
            })
            .child(item(
                "status-changed",
                None,
                crate::model::plural(changed, "changed file"),
            ))
            .child(
                item(
                    "status-comments",
                    Some("comment"),
                    if new > 0 {
                        format!("{new} new · {}", crate::model::plural(comments, "open comment"))
                    } else {
                        crate::model::plural(comments, "open comment")
                    },
                )
                .when(!state.piece, |d| {
                    d.cursor_pointer().on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::Run(Command::CopyPrompt), cx)),
                    )
                }),
            )
            .when(state.view == View::Editor && state.uh_extras, |d| {
                let on = state.uh_on();
                d.child(
                    item(
                        "status-uh",
                        Some("symbol-method"),
                        if on { "uh: on" } else { "uh: off" }.into(),
                    )
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.send(Action::SetUh(!on), cx))),
                )
            })
            .child(div().flex_1())
            .when_some(state.notice.clone().or(error), |d, notice| {
                d.child(
                    div()
                        .id("status-notice")
                        .test_support()
                        .aria_label(notice.clone())
                        .px(px(6.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(notice),
                )
            })
    }

    fn pane(
        &mut self,
        state: &State,
        index: usize,
        count: usize,
        pane: &Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focused = index == state.focused;
        let first = index == 0;
        let last = index + 1 == count;
        let tabs = div()
            .id(SharedString::from(format!("tabs-{index}")))
            .flex_none()
            .h(px(TABS_HEIGHT))
            .flex()
            .bg(color(TABS))
            .when(first, |d| d.rounded_tl(px(CARD_RADIUS - 1.)))
            .when(last, |d| d.rounded_tr(px(CARD_RADIUS - 1.)))
            .child(
                div()
                    .id(SharedString::from(format!("tab-strip-{index}")))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .overflow_x_scroll()
                    .children(pane.tabs.iter().enumerate().map(|(i, tab)| {
                        let active = i == pane.active;
                        let status = match tab {
                            Tab::File(path) => state.detail().and_then(|d| d.change(path)).map(|c| c.status),
                            Tab::Context => None,
                        };
                        let ink = match status {
                            Some(crate::api::Status::Added) => ADDED,
                            Some(crate::api::Status::Deleted) => DELETED,
                            Some(_) => MODIFIED,
                            None if active => TEXT,
                            None => MUTED,
                        };
                        let title = tab.title();
                        let icon = match tab {
                            Tab::File(path) => icons::file(path),
                            Tab::Context => div().flex_none().child(icons::glyph("info", LINK)),
                        };
                        div()
                            .id(SharedString::from(format!("tab-{index}-{i}")))
                            .test_support()
                            .role(Role::Tab)
                            .aria_label(title.clone())
                            .aria_selected(active)
                            .group(SharedString::from(format!("tab-{index}-{i}")))
                            .relative()
                            .flex_none()
                            .h_full()
                            .flex()
                            .items_center()
                            .pl(px(10.))
                            .pr(px(6.))
                            .when(active, |d| {
                                d.bg(color(TAB_ACTIVE))
                                    .when(!(first && i == 0), |d| d.rounded_tl(px(7.)))
                                    .rounded_tr(px(7.))
                                    .when(!(first && i == 0), |d| d.child(shoulder(true)))
                                    .child(shoulder(false))
                            })
                            .when(active && !focused, |d| d.opacity(0.9))
                            .text_color(color(ink))
                            .when(!active, |d| d.opacity(0.75))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.send(Action::ShowTab { pane: index, index: i }, cx)
                            }))
                            .child(icon)
                            .child(
                                div()
                                    .ml(px(6.))
                                    .when(status == Some(crate::api::Status::Deleted), |d| d.line_through())
                                    .child(title),
                            )
                            .when_some(
                                match tab {
                                    Tab::File(path) => Some(tree::talk_for(state, path)),
                                    Tab::Context => None,
                                },
                                |d, talk| d.child(tree::marker(talk, false)),
                            )
                            .when_some(status, |d, status| {
                                d.child(
                                    div()
                                        .ml(px(6.))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(status.letter()),
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("tab-close-{index}-{i}")))
                                    .test_support()
                                    .role(Role::Button)
                                    .aria_label("Close")
                                    .ml(px(4.))
                                    .size(px(20.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .when(!active, |d| {
                                        d.opacity(0.).group_hover(format!("tab-{index}-{i}"), |s| s.opacity(1.))
                                    })
                                    .hover(|s| s.bg(alpha(0xFFFFFF, 0.1)))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.send(Action::CloseTab { pane: index, index: i }, cx)
                                    }))
                                    .child(icons::glyph("close", TEXT)),
                            )
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .px(px(6.))
                    .when(index == 0 && state.review.is_some(), |d| {
                        d.child(
                            div()
                                .id("open-as-pull-request")
                                .test_support()
                                .role(Role::Button)
                                .aria_label("Open as Pull Request")
                                .h(px(24.))
                                .px(px(6.))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .rounded(px(4.))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .text_color(color(TEXT))
                                .hover(|s| s.bg(alpha(0xFFFFFF, 0.1)))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.send(Action::ShowView(View::Conversation), cx)
                                }))
                                .child(
                                    svg()
                                        .flex_none()
                                        .path("kb/octicon/git-pull-request.svg")
                                        .size(px(14.))
                                        .text_color(color(ICON)),
                                )
                                .child(
                                    state
                                        .review
                                        .as_deref()
                                        .and_then(|n| state.review_row(n))
                                        .filter(|r| r.number > 0)
                                        .map(|r| format!("#{}", r.number))
                                        .unwrap_or_else(|| "Pull request".into()),
                                ),
                        )
                    })
                    .child(tool(
                        "split-right",
                        "Split Editor Right",
                        "split-horizontal",
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if this.read(|s| s.focused) != index {
                                this.send(Action::FocusPane(index), cx);
                            }
                            this.send(Action::SplitRight, cx)
                        }),
                    )),
            );
        let body: AnyElement = match pane.shown() {
            Some(Tab::File(path)) => code::view(self, state, index, path, window, cx).into_any_element(),
            Some(Tab::Context) => about::view(state, cx).into_any_element(),
            None => empty(state).into_any_element(),
        };
        div()
            .id(SharedString::from(format!("pane-{index}")))
            .test_support()
            .role(Role::Group)
            .aria_label(format!("Editor group {}", index + 1))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .when(index > 0, |d| d.border_l_1().border_color(color(BORDER)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    if this.read(|s| s.focused) != index {
                        this.send(Action::FocusPane(index), cx);
                    }
                }),
            )
            .child(tabs)
            .when(pane.tabs.is_empty(), |d| d.child(empty(state)))
            .when(!pane.tabs.is_empty(), |d| d.child(body))
            .into_any_element()
    }
}

/// A part of the window, as VS Code's Modern layout draws it: a rounded
/// card with a faint edge.
fn card() -> Div {
    div()
        .h_full()
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(color(CARD_BORDER))
        .overflow_hidden()
}

/// A small icon button, as on VS Code's title bars.
fn tool(
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|s| s.bg(alpha(0xFFFFFF, 0.1)))
        .on_click(on_click)
        .child(icons::glyph(icon, ICON))
}

/// The curve where the active tab meets the strip, on its left or right.
fn shoulder(left: bool) -> Div {
    let size = px(7.);
    div()
        .absolute()
        .bottom_0()
        .size(size)
        .when(left, |d| d.left(-size))
        .when(!left, |d| d.right(-size))
        .bg(color(TAB_ACTIVE))
        .child(
            div()
                .size_full()
                .bg(color(TABS))
                .when(left, |d| d.rounded_br(size))
                .when(!left, |d| d.rounded_bl(size)),
        )
}

/// An editor group with nothing open: the keys to open something.
fn empty(state: &State) -> impl IntoElement {
    let keys = |label: &'static str, keys: &str| {
        div()
            .flex()
            .gap(px(16.))
            .child(div().w(px(140.)).text_right().child(label))
            .child(div().text_color(color(TEXT)).child(keys.to_string()))
    };
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .text_color(color(MUTED))
        .child(keys(
            "Show All Commands",
            Command::OpenFile.keys(state.mac).replace('O', "P").as_str(),
        ))
        .child(keys("Go to File", Command::OpenFile.keys(state.mac)))
        .child(keys("Switch Review", Command::SwitchReview.keys(state.mac)))
}

/// "3 min ago" from seconds since 1970, and nothing for a time nobody
/// kept.
pub fn ago(at: u64) -> String {
    if at == 0 {
        return String::new();
    }
    match jiff::Timestamp::from_second(at as i64) {
        Ok(at) => kb_app::format::ago(at, &kb_app::format::now()),
        Err(_) => String::new(),
    }
}
