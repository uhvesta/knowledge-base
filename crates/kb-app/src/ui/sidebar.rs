//! The sidebar: the library, the statuses, and the notes as a tree.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_core::{Status, TreeNode};

use tca::LocalStore;

use super::{SIDEBAR_WIDTH, Watched, Workspace, listener};
use crate::assets::icon;
use crate::format::count;
use crate::model::{Action, Route, Scope, State};
use crate::theme::*;

fn header(text: &'static str, first: bool) -> impl IntoElement {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color(MUTED))
        .px(px(8.))
        .pt(px(if first { 6. } else { 14. }))
        .pb(px(6.))
        .child(text)
}

/// A row's frame: its padding, its corners, and its fill when it's chosen.
fn row(
    id: impl Into<ElementId>,
    label: String,
    selected: bool,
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
        .py(px(5.))
        .pr(px(8.))
        .rounded(px(6.))
        .cursor_pointer()
        .when(selected, |d| {
            d.bg(color(SELECTION))
                .text_color(color(WHITE))
                .font_weight(FontWeight::MEDIUM)
        })
        .when(!selected, |d| d.hover(|s| s.bg(color(HOVER))))
}

fn count_label(n: usize, selected: bool) -> impl IntoElement {
    div()
        .ml_auto()
        .pl(px(8.))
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

/// The sidebar as a view of its own, drawn again only when the state
/// changes: a key typed in the note's source or a field draws the workspace
/// again, and the sidebar lists every note.
pub struct SidebarView {
    workspace: WeakEntity<Workspace>,
    store: LocalStore<Watched>,
}

impl SidebarView {
    pub(super) fn new(workspace: WeakEntity<Workspace>, store: LocalStore<Watched>) -> SidebarView {
        SidebarView { workspace, store }
    }
}

impl Render for SidebarView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        super::SIDEBAR_DRAWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.store
            .with_state(|state| view(state, &self.workspace).into_any_element())
    }
}

pub fn view(state: &State, cx: &WeakEntity<Workspace>) -> impl IntoElement {
    let board = state.route == Route::Board;
    let scope_row = |scope: Scope, id: &'static str, cx: &WeakEntity<Workspace>| {
        let selected = board && state.scope == scope;
        let n = state.count(&scope);
        let dot = match &scope {
            Scope::Status(which) => Some(crate::theme::status(*which).dot),
            _ => None,
        };
        let title = scope.title();
        row(id, title.clone(), selected)
            .pl(px(8.))
            .gap(px(8.))
            .on_click(listener(cx, move |this, _, _, cx| {
                this.send(Action::ShowScope(scope.clone()), cx)
            }))
            .when_some(dot, |d, dot| {
                d.child(div().size(px(8.)).flex_none().rounded(px(4.)).bg(color(dot)))
            })
            .child(label(title))
            .child(count_label(n, selected))
    };
    let mut rows: Vec<AnyElement> = vec![
        header("Library", true).into_any_element(),
        scope_row(Scope::All, "scope-all", cx).into_any_element(),
        scope_row(Scope::Pinned, "scope-pinned", cx).into_any_element(),
        header("Status", false).into_any_element(),
    ];
    for status in Status::ALL {
        let id = match status {
            Status::Inbox => "scope-inbox",
            Status::Active => "scope-active",
            Status::Shelved => "scope-shelved",
            Status::Blocked => "scope-blocked",
            Status::Done => "scope-done",
        };
        rows.push(scope_row(Scope::Status(status), id, cx).into_any_element());
    }
    rows.push(header("Notes", false).into_any_element());
    if let Some(library) = &state.library {
        let selected = (!board).then_some(state.selected.as_deref()).flatten();
        for node in &library.tree {
            tree(node, 1, selected, state, cx, &mut rows);
        }
    }
    div()
        .id("sidebar")
        .test_support()
        .role(Role::Navigation)
        .aria_label("Library")
        .w(px(SIDEBAR_WIDTH))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(2.))
        .px(px(10.))
        .py(px(12.))
        .bg(color(SIDEBAR))
        .border_r_1()
        .border_color(color(HAIRLINE))
        .overflow_y_scroll()
        .children(rows)
}

fn descendants(node: &TreeNode) -> usize {
    node.children.iter().map(|c| 1 + descendants(c)).sum()
}

fn tree(
    node: &TreeNode,
    level: usize,
    selected: Option<&str>,
    state: &State,
    cx: &WeakEntity<Workspace>,
    rows: &mut Vec<AnyElement>,
) {
    let id = node.note.id.clone();
    let open = state.expanded.contains(&id);
    let chosen = selected == Some(id.as_str());
    let has_children = !node.children.is_empty();
    let indent = 4. + 14. * (level - 1) as f32;
    let toggle = {
        let id = id.clone();
        listener(cx, move |this, _: &ClickEvent, _, cx| {
            cx.stop_propagation();
            this.send(Action::ToggleExpanded(id.clone()), cx)
        })
    };
    let select = {
        let id = id.clone();
        listener(cx, move |this, _: &ClickEvent, _, cx| {
            this.send(Action::Select(id.clone()), cx)
        })
    };
    let chevron: AnyElement = if has_children {
        div()
            .id(SharedString::from(format!("toggle-{id}")))
            .test_support()
            .role(Role::Button)
            .aria_label(if open { "Collapse" } else { "Expand" })
            .size(px(10.))
            .flex_none()
            .on_click(toggle)
            .child(
                svg()
                    .path(icon(if open { "chevron-down" } else { "chevron-right" }))
                    .size(px(10.))
                    .text_color(color(if chosen { WHITE } else { NODE_BORDER })),
            )
            .into_any_element()
    } else {
        div().w(px(10.)).flex_none().into_any_element()
    };
    rows.push(
        row(
            SharedString::from(format!("note-{id}")),
            node.note.title.clone(),
            chosen,
        )
        .pl(px(indent))
        .gap(px(6.))
        .on_click(select)
        .child(chevron)
        .child(label(node.note.title.clone()))
        .when(level == 1 && has_children, |d| {
            d.child(count_label(descendants(node), chosen))
        })
        .into_any_element(),
    );
    if open {
        for child in &node.children {
            tree(child, level + 1, selected, state, cx, rows);
        }
    }
}
