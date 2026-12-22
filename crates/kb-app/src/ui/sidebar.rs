//! The sidebar: a filter and a new note button, the library, the statuses,
//! and the notes as a tree. Each section folds away, the arrow keys move
//! through the tree, and the filter narrows it to the notes whose titles
//! have its words. Dragging a note onto another puts it under that note,
//! and dragging it onto the Notes heading or the space below the tree puts
//! it at the top level.

use std::collections::HashMap;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_core::screens::AgentChange;
use kb_core::{Status, TreeNode, UnreadableNote};

use tca::LocalStore;

use super::{
    ClearFilter, SIDEBAR as SIDEBAR_CONTEXT, SIDEBAR_TREE, TreeClose, TreeDown, TreeEnter, TreeFirst, TreeLast,
    TreeOpen, TreeUp, Watched, Workspace,
};
use crate::assets::icon;
use crate::format::count;
use crate::model::{Action, Route, Scope, Section, State, TreeRow, tree_rows};
use crate::theme::*;

/// How far each level of the tree is indented: a child's arrow sits under
/// its parent's status dot.
const INDENT: f32 = 16.;
/// The fill of the row the keyboard is on, when it isn't the open note.
const CURSOR: u32 = 0xDCE8F8;

/// A note being dragged in the tree.
#[derive(Clone)]
pub struct TreeDrag {
    id: String,
    title: String,
    parent: Option<String>,
}

impl TreeDrag {
    /// Whether dropping it on the row of `target`, whose ancestors are
    /// `above`, would move it: not onto itself, not under one of its own
    /// children, and not where it already is.
    fn fits_under(&self, target: &str, above: &[String]) -> bool {
        target != self.id && self.parent.as_deref() != Some(target) && !above.contains(&self.id)
    }
}

/// What the mark on a row says under the pointer: which agent changed
/// the note, and how long ago.
pub(super) struct AgentTip {
    text: String,
}

impl Render for AgentTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // The tooltip opens at the pointer, on the row's own title: the
        // clear top moves what it says to below the row.
        div().pt(px(14.)).child(
            div()
                .px(px(8.))
                .py(px(4.))
                .rounded(px(6.))
                .bg(color(WHITE))
                .border_1()
                .border_color(color(CONTROL))
                .font_family(sans())
                .text_size(px(12.))
                .text_color(color(TEXT))
                .whitespace_nowrap()
                .shadow(vec![BoxShadow {
                    color: shadow(0.12),
                    offset: point(px(0.), px(4.)),
                    blur_radius: px(12.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .child(self.text.clone()),
        )
    }
}

/// The row under the pointer while a note is dragged.
struct TreeGhost {
    title: String,
}

impl Render for TreeGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(220.))
            .px(px(10.))
            .py(px(5.))
            .rounded(px(6.))
            .bg(color(WHITE))
            .border_1()
            .border_color(color(CONTROL))
            .font_family(sans())
            .text_size(px(13.))
            .text_color(color(TEXT))
            .opacity(0.92)
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .shadow(vec![BoxShadow {
                color: shadow(0.16),
                offset: point(px(0.), px(6.)),
                blur_radius: px(16.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(self.title.clone())
    }
}

/// Where a dragged note goes to the top level: the Notes heading and the
/// space under the tree.
fn top_level_drop<E: InteractiveElement + Styled>(el: E, cx: &mut Context<SidebarView>) -> E {
    el.drag_over::<TreeDrag>(|style, dragged, _, _| {
        if dragged.parent.is_some() {
            style.bg(color(CURSOR))
        } else {
            style
        }
    })
    .on_drop(cx.listener(|this, dragged: &TreeDrag, _, cx| {
        if dragged.parent.is_some() {
            this.send(
                Action::MoveNote {
                    note: dragged.id.clone(),
                    parent: None,
                },
                cx,
            );
        }
    }))
}

/// The sidebar as a view of its own, drawn again only when the state
/// changes: a key typed in the note's source or a field draws the workspace
/// again, and the sidebar lists every note.
pub struct SidebarView {
    workspace: WeakEntity<Workspace>,
    store: LocalStore<Watched>,
    filter: Entity<InputState>,
    /// The tree's focus, where the arrow keys open and close rows.
    tree: FocusHandle,
    scroll: ScrollHandle,
    /// The keyboard moved: the next draw scrolls its row into view.
    follow: bool,
    _subscription: Subscription,
}

impl SidebarView {
    pub(super) fn new(
        workspace: WeakEntity<Workspace>,
        store: LocalStore<Watched>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SidebarView {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter notes"));
        let _subscription = cx.subscribe_in(&filter, window, |this, input, event: &InputEvent, _, cx| match event {
            InputEvent::Change => {
                let value = input.read(cx).value().to_string();
                this.send(Action::FilterNotes(value), cx);
            }
            InputEvent::PressEnter { .. } => this.send(Action::OpenCursor, cx),
            _ => {}
        });
        SidebarView {
            workspace,
            store,
            filter,
            tree: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            follow: false,
            _subscription,
        }
    }

    /// Sends an action to the store through the workspace, which draws
    /// what it changes, and keeps the keyboard's row in view.
    fn send(&mut self, action: Action, cx: &mut Context<Self>) {
        self.follow = true;
        self.workspace.update(cx, |w, cx| w.send(action, cx)).ok();
        cx.notify();
    }

    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let empty = self.filter.read(cx).value().is_empty();
        if empty {
            self.tree.focus(window, cx);
        } else {
            self.filter.update(cx, |input, cx| input.set_value("", window, cx));
            self.send(Action::FilterNotes(String::new()), cx);
        }
    }
}

impl Render for SidebarView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::SIDEBAR_DRAWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let follow = std::mem::take(&mut self.follow);
        let store = self.store.clone();
        store.with_state(|state| {
            let (rows, cursor_at) = rows(state, &self.tree, cx);
            if follow && let Some(at) = cursor_at {
                self.scroll.scroll_to_item(at);
            }
            let filtering = !state.filter.trim().is_empty();
            div()
                .id("sidebar")
                .test_support()
                .role(Role::Navigation)
                .aria_label("Library")
                .key_context(SIDEBAR_CONTEXT)
                .on_action(cx.listener(|this, _: &TreeUp, _, cx| this.send(Action::MoveCursor(-1), cx)))
                .on_action(cx.listener(|this, _: &TreeDown, _, cx| this.send(Action::MoveCursor(1), cx)))
                .on_action(cx.listener(|this, _: &ClearFilter, window, cx| this.clear_filter(window, cx)))
                .size_full()
                .flex()
                .flex_col()
                .bg(color(SIDEBAR))
                .border_r_1()
                .border_color(color(HAIRLINE))
                .child(top(&self.filter, filtering, cx))
                .children(state.library.as_ref().and_then(|l| unreadable(&l.unreadable)))
                .child(
                    div()
                        .id("sidebar-rows")
                        .test_support()
                        .role(Role::Tree)
                        .aria_label("Notes")
                        .key_context(SIDEBAR_TREE)
                        .track_focus(&self.tree)
                        .on_action(
                            cx.listener(|this, _: &TreeFirst, _, cx| this.send(Action::MoveCursor(isize::MIN), cx)),
                        )
                        .on_action(
                            cx.listener(|this, _: &TreeLast, _, cx| this.send(Action::MoveCursor(isize::MAX), cx)),
                        )
                        .on_action(cx.listener(|this, _: &TreeOpen, _, cx| this.send(Action::FoldCursor(true), cx)))
                        .on_action(cx.listener(|this, _: &TreeClose, _, cx| this.send(Action::FoldCursor(false), cx)))
                        .on_action(cx.listener(|this, _: &TreeEnter, _, cx| this.send(Action::OpenCursor, cx)))
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .px(px(10.))
                        .pb(px(12.))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .children(rows)
                        .when(!filtering, |d| {
                            d.child(top_level_drop(
                                div()
                                    .id("tree-end")
                                    .test_support()
                                    .aria_label("Top level")
                                    .flex_1()
                                    .min_h(px(28.))
                                    .rounded(px(6.)),
                                cx,
                            ))
                        }),
                )
                .into_any_element()
        })
    }
}

/// The filter field and the new note button, above the scrolling rows.
fn top(filter: &Entity<InputState>, filtering: bool, cx: &mut Context<SidebarView>) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .pt(px(10.))
        .pb(px(6.))
        .child(
            div()
                .id("sidebar-filter")
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(6.))
                .h(px(28.))
                .pl(px(8.))
                .pr(px(4.))
                .rounded(px(7.))
                .bg(color(SEARCH_FIELD))
                .child(
                    svg()
                        .path(icon("search"))
                        .size(px(13.))
                        .flex_none()
                        .text_color(color(MUTED)),
                )
                .child(
                    div().flex_1().min_w_0().text_size(px(13.)).child(
                        Input::new(filter)
                            .id("filter-input")
                            .aria_label("Filter notes")
                            .appearance(false),
                    ),
                )
                .when(filtering, |d| {
                    d.child(
                        div()
                            .id("clear-filter")
                            .test_support()
                            .role(Role::Button)
                            .aria_label("Clear filter")
                            .size(px(20.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(color(HOVER)))
                            .on_click(cx.listener(|this, _, window, cx| this.clear_filter(window, cx)))
                            .child(svg().path(icon("close")).size(px(10.)).text_color(color(MUTED))),
                    )
                }),
        )
        .child(
            div()
                .id("new-note")
                .test_support()
                .role(Role::Button)
                .aria_label("New note")
                .size(px(28.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .cursor_pointer()
                .hover(|s| s.bg(color(HOVER)))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.workspace
                        .update(cx, |w, cx| w.new_note(Status::Todo, window, cx))
                        .ok();
                }))
                .child(svg().path(icon("plus")).size(px(14.)).text_color(color(SOFT))),
        )
}

/// How many unreadable files the sidebar names before it only counts them.
const UNREADABLE_SHOWN: usize = 3;

/// The files the vault holds that can't be read as notes, and what's wrong
/// with each. They aren't in the tree, so without this a note would just be
/// gone.
fn unreadable(files: &[UnreadableNote]) -> Option<AnyElement> {
    if files.is_empty() {
        return None;
    }
    let heading = match files.len() {
        1 => "1 note can't be read".to_string(),
        n => format!("{n} notes can't be read"),
    };
    let more = files.len().saturating_sub(UNREADABLE_SHOWN);
    let names: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    Some(
        div()
            .id("unreadable")
            .test_support()
            .role(Role::Status)
            .aria_label(format!("{heading}: {}", names.join(", ")))
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(4.))
            .mx(px(10.))
            .mb(px(6.))
            .px(px(10.))
            .py(px(8.))
            .rounded(px(7.))
            .bg(color(WHITE))
            .border_1()
            .border_color(color(CONTROL))
            .text_size(px(12.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color(PENDING))
                    .child(heading),
            )
            .children(files.iter().take(UNREADABLE_SHOWN).map(|file| {
                div()
                    .flex()
                    .flex_col()
                    .child(label(file.path.clone()))
                    .child(div().text_color(color(MUTED)).child(file.problem.clone()))
            }))
            .when(more > 0, |d| {
                d.child(div().text_color(color(MUTED)).child(format!("and {more} more")))
            })
            .into_any_element(),
    )
}

/// A section's title, which folds the section away or opens it.
fn header(section: Section, folded: bool, first: bool, cx: &mut Context<SidebarView>) -> AnyElement {
    let id = match section {
        Section::Library => "section-library",
        Section::Status => "section-status",
        Section::Notes => "section-notes",
    };
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(section.title())
        .aria_expanded(!folded)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .px(px(4.))
        .mt(px(if first { 4. } else { 12. }))
        .mb(px(2.))
        .py(px(3.))
        .rounded(px(5.))
        .cursor_pointer()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color(MUTED))
        .hover(|s| s.text_color(color(SOFT)))
        .on_click(cx.listener(move |this, _, _, cx| this.send(Action::FoldSection(section), cx)))
        .map(|d| {
            if section == Section::Notes {
                top_level_drop(d, cx)
            } else {
                d
            }
        })
        .child(
            svg()
                .path(icon(if folded { "chevron-right" } else { "chevron-down" }))
                .size(px(9.))
                .flex_none()
                .text_color(color(NODE_BORDER)),
        )
        .child(section.title())
        .into_any_element()
}

/// A row's frame: its height, its corners, and its fill when it's chosen
/// or has the keyboard.
fn row(
    id: impl Into<ElementId>,
    label: String,
    selected: bool,
    cursor: bool,
) -> impl StatefulInteractiveElement + ParentElement + Styled + IntoElement + gpui_kit::prelude::FluentBuilder {
    div()
        .id(id)
        .test_support()
        .role(Role::TreeItem)
        .aria_label(label)
        .aria_selected(selected)
        .flex()
        .flex_none()
        .items_center()
        .h(px(28.))
        .pr(px(8.))
        .rounded(px(6.))
        .cursor_pointer()
        .when(selected, |d| {
            d.bg(color(SELECTION))
                .text_color(color(WHITE))
                .font_weight(FontWeight::MEDIUM)
        })
        .when(cursor && !selected, |d| d.bg(color(CURSOR)))
        .when(!selected && !cursor, |d| d.hover(|s| s.bg(color(HOVER))))
}

fn count_label(n: usize, selected: bool) -> impl IntoElement {
    div()
        .ml_auto()
        .pl(px(8.))
        .flex_none()
        .text_size(px(12.))
        .text_color(color(if selected { ON_SELECTION } else { MUTED }))
        .child(count(n))
}

fn label(text: String) -> impl IntoElement {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(text)
}

fn dot(status: Status, size: f32) -> Div {
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(size / 2.))
        .bg(color(crate::theme::status(status).dot))
}

/// How many changes agents made since you looked, by note id.
pub(super) fn agent_changes(state: &State) -> HashMap<&str, (&AgentChange, usize)> {
    state
        .library
        .iter()
        .flat_map(|library| &library.notes)
        .filter_map(|note| {
            let change = state.agent_mark(note)?;
            Some((note.summary.id.as_str(), (change, state.agent_edits(note))))
        })
        .collect()
}

/// "Changed by Claude Code 12 min ago", or with more than one change,
/// "3 changes by Claude Code, the last 12 min ago".
pub(super) fn agent_change_label(change: &AgentChange, edits: usize, now: &jiff::Zoned) -> String {
    let name = kb_core::screens::actor_name(&change.by);
    let name = name.strip_suffix(" via cli").unwrap_or(&name);
    let ago = crate::format::ago(change.at, now);
    if edits > 1 {
        format!("{edits} changes by {name}, the last {ago}")
    } else {
        format!("Changed by {name} {ago}")
    }
}

/// The changes agents made under a folded note, which its row counts.
pub(super) fn hidden_edits(node: &TreeNode, changes: &HashMap<&str, (&AgentChange, usize)>) -> usize {
    node.children
        .iter()
        .map(|child| changes.get(child.note.id.as_str()).map_or(0, |(_, n)| *n) + hidden_edits(child, changes))
        .sum()
}

/// The red count beside a row's fold arrow: how many changes agents made
/// to the note, and under it while it's folded, since you last looked.
pub(super) fn agent_badge(key: String, edits: usize, label: String, chosen: bool) -> impl IntoElement {
    let tip = label.clone();
    div()
        .id(SharedString::from(key))
        .test_support()
        .aria_label(label)
        .flex_none()
        .h(px(15.))
        .min_w(px(15.))
        .px(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .when(chosen, |d| d.border_1().border_color(color(WHITE)))
        .bg(color(AGENT_CHANGE))
        .text_color(color(WHITE))
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(if edits > 99 {
            "99+".to_string()
        } else {
            edits.to_string()
        })
        .tooltip(move |_, cx| {
            let text = tip.clone();
            cx.new(|_| AgentTip { text }).into()
        })
}

/// Every row the sidebar shows, top to bottom, and where the keyboard's
/// row is among them.
fn rows(state: &State, tree_focus: &FocusHandle, cx: &mut Context<SidebarView>) -> (Vec<AnyElement>, Option<usize>) {
    let board = state.route == Route::Board;
    let filtering = !state.filter.trim().is_empty();
    let mut rows: Vec<AnyElement> = Vec::new();
    let scope_row = |scope: Scope, id: &'static str, cx: &mut Context<SidebarView>| {
        let selected = board && state.scope == scope;
        let n = state.count(&scope);
        let empty = n == 0 && !selected;
        let status = match &scope {
            Scope::Status(which) => Some(*which),
            _ => None,
        };
        let title = scope.title();
        row(id, title.clone(), selected, false)
            .pl(px(8.))
            .gap(px(8.))
            .on_click(cx.listener(move |this, _, _, cx| this.send(Action::ShowScope(scope.clone()), cx)))
            .when(empty, |d| d.text_color(color(MUTED)))
            .when_some(status, |d, status| {
                d.child(dot(status, 8.).when(empty, |d| d.opacity(0.45)))
            })
            .child(label(title))
            .when(!empty, |d| d.child(count_label(n, selected)))
            .into_any_element()
    };
    if !filtering {
        let folded = state.folded.contains(&Section::Library);
        rows.push(header(Section::Library, folded, true, cx));
        if !folded {
            rows.push(scope_row(Scope::All, "scope-all", cx));
            rows.push(scope_row(Scope::Pinned, "scope-pinned", cx));
        }
        let folded = state.folded.contains(&Section::Status);
        rows.push(header(Section::Status, folded, false, cx));
        if !folded {
            for status in Status::ALL {
                let id = match status {
                    Status::Todo => "scope-todo",
                    Status::Active => "scope-active",
                    Status::Shelved => "scope-shelved",
                    Status::Blocked => "scope-blocked",
                    Status::Done => "scope-done",
                    Status::Archived => "scope-archived",
                };
                rows.push(scope_row(Scope::Status(status), id, cx));
            }
        }
        let folded = state.folded.contains(&Section::Notes);
        rows.push(header(Section::Notes, folded, false, cx));
    }
    let selected = (!board).then_some(state.selected.as_deref()).flatten();
    let cursor = state.cursor.as_deref();
    let mut cursor_at = None;
    let tree = tree_rows(state);
    if filtering && tree.is_empty() {
        rows.push(
            div()
                .id("no-matches")
                .test_support()
                .aria_label("No notes match")
                .px(px(8.))
                .py(px(10.))
                .text_color(color(MUTED))
                .child("No notes match")
                .into_any_element(),
        );
    }
    let agent_changes = agent_changes(state);
    let now_zoned = crate::format::now();
    // The ids above each row, so a drop can't put a note under its own child.
    let mut above: Vec<String> = Vec::new();
    for item in &tree {
        if cursor == Some(item.id()) {
            cursor_at = Some(rows.len());
        }
        above.truncate(item.level - 1);
        let own = agent_changes.get(item.id()).copied();
        let hidden = if item.open {
            0
        } else {
            hidden_edits(item.node, &agent_changes)
        };
        let edits = own.map_or(0, |(_, n)| n) + hidden;
        let agent = (edits > 0).then(|| {
            let label = match own {
                Some((change, n)) if hidden == 0 => agent_change_label(change, n, &now_zoned),
                _ => format!("{edits} changes by agents in here since you looked"),
            };
            (edits, label)
        });
        rows.push(note_row(item, &above, selected, cursor, agent, tree_focus, cx));
        above.push(item.id().to_string());
    }
    (rows, cursor_at)
}

fn descendants(node: &TreeNode) -> usize {
    node.children.iter().map(|c| 1 + descendants(c)).sum()
}

/// A note's row in the tree. `agent` is how many changes agents made to it,
/// or under it while it's folded, since you looked, and what that says.
fn note_row(
    item: &TreeRow,
    above: &[String],
    selected: Option<&str>,
    cursor: Option<&str>,
    agent: Option<(usize, String)>,
    tree_focus: &FocusHandle,
    cx: &mut Context<SidebarView>,
) -> AnyElement {
    let id = item.id().to_string();
    let chosen = selected == Some(id.as_str());
    let on_cursor = cursor == Some(id.as_str());
    let has_children = item.has_children();
    let beside_count = item.level == 1 && has_children;
    let indent = 4. + INDENT * (item.level - 1) as f32;
    let note = &item.node.note;
    let chevron: AnyElement = if has_children {
        let id = id.clone();
        div()
            .id(SharedString::from(format!("toggle-{id}")))
            .test_support()
            .role(Role::Button)
            .aria_label(if item.open { "Collapse" } else { "Expand" })
            .size(px(16.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .when(!chosen, |d| d.hover(|s| s.bg(color(PRESSED))))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.send(Action::ToggleExpanded(id.clone()), cx)
            }))
            .child(
                svg()
                    .path(icon(if item.open { "chevron-down" } else { "chevron-right" }))
                    .size(px(10.))
                    .text_color(color(if chosen { WHITE } else { NODE_BORDER })),
            )
            .into_any_element()
    } else {
        div().w(px(16.)).flex_none().into_any_element()
    };
    let select = {
        let id = id.clone();
        let focus = tree_focus.clone();
        cx.listener(move |this, _: &ClickEvent, window, cx| {
            focus.focus(window, cx);
            this.send(Action::Select(id.clone()), cx)
        })
    };
    row(
        SharedString::from(format!("note-{id}")),
        note.title.clone(),
        chosen,
        on_cursor,
    )
    .pl(px(indent))
    .gap(px(5.))
    .on_click(select)
    .on_drag(
        TreeDrag {
            id: id.clone(),
            title: note.title.clone(),
            parent: item.parent.map(str::to_string),
        },
        |dragged, _, _, cx| {
            cx.new(|_| TreeGhost {
                title: dragged.title.clone(),
            })
        },
    )
    .drag_over::<TreeDrag>({
        let id = id.clone();
        let above = above.to_vec();
        move |style, dragged, _, _| {
            if dragged.fits_under(&id, &above) {
                style.bg(color(CURSOR)).text_color(color(TEXT))
            } else {
                style
            }
        }
    })
    .on_drop({
        let id = id.clone();
        let above = above.to_vec();
        cx.listener(move |this, dragged: &TreeDrag, _, cx| {
            if dragged.fits_under(&id, &above) {
                this.send(
                    Action::MoveNote {
                        note: dragged.id.clone(),
                        parent: Some(id.clone()),
                    },
                    cx,
                );
            }
        })
    })
    .when(!item.matched && !chosen, |d| d.text_color(color(MUTED)))
    .child(chevron)
    // In the fold arrow's place on a note with nothing under it, and off
    // the arrow's left on one with notes under it, so the row's title stays
    // where its siblings' are. A top-level arrow has the sidebar's margin
    // to its left.
    // A top-level note with notes under it shows its edits beside the
    // count, at the row's right end, not off the fold arrow.
    .when_some(agent.clone().filter(|_| !beside_count), |d, (edits, label)| {
        let left = if has_children {
            (indent - 17.).max(-11.)
        } else {
            indent + 0.5
        };
        d.relative()
            .child(div().absolute().top(px(6.5)).left(px(left)).child(agent_badge(
                format!("agent-change-{id}"),
                edits,
                label,
                chosen,
            )))
    })
    .child(
        div()
            .id(SharedString::from(format!("status-dot-{id}")))
            .test_support()
            .aria_label(crate::model::status_label(note.status))
            .relative()
            .flex_none()
            .p(px(1.))
            .rounded(px(4.))
            .when(chosen, |d| d.bg(color(WHITE)))
            .child(dot(note.status, 6.)),
    )
    .child(div().ml(px(2.)).min_w_0().child(label(note.title.clone())))
    .when(beside_count, |d| {
        d.child(
            div()
                .ml_auto()
                .pl(px(8.))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .when_some(agent, |d, (edits, label)| {
                    d.child(agent_badge(format!("agent-change-{id}"), edits, label, chosen))
                })
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(color(if chosen { ON_SELECTION } else { MUTED }))
                        .child(count(descendants(item.node))),
                ),
        )
    })
    .into_any_element()
}
