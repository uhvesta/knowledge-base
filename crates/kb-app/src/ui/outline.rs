//! The outline: the board's notes as the tree they're in, one row each,
//! with how far along each branch is, when it's due, and how many changes
//! agents made since you looked. A row's circle ticks it done, its arrow
//! folds what's under it, and its plus adds an item under it in place.

use std::collections::HashMap;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_core::screens::AgentChange;
use kb_core::{Status, TreeNode};

use super::Workspace;
use super::sidebar::{agent_badge, agent_change_label, agent_changes, hidden_edits};
use crate::assets::icon;
use crate::backend::NoteRow;
use crate::format;
use crate::model::{Action, Scope, State};
use crate::theme::*;

/// How far each level steps in.
const STEP: f32 = 22.;

/// The row a new item is being typed in: under which note, or at the top.
pub struct Adding<'a> {
    pub input: &'a Entity<InputState>,
    pub parent: Option<&'a str>,
}

struct Ctx<'a> {
    state: &'a State,
    rows: HashMap<&'a str, &'a NoteRow>,
    changes: HashMap<&'a str, (&'a AgentChange, usize)>,
    now: jiff::Zoned,
    adding: Option<&'a Adding<'a>>,
    read_only: bool,
}

/// Whether the outline shows `node`: it's in scope, or something under it
/// is.
fn shown(node: &TreeNode, cx: &Ctx) -> bool {
    cx.rows
        .get(node.note.id.as_str())
        .is_some_and(|row| cx.state.scope.includes(row))
        || node.children.iter().any(|child| shown(child, cx))
}

/// The items under a node that are done, and all of them.
pub fn progress(node: &TreeNode) -> (usize, usize) {
    node.children.iter().fold((0, 0), |(done, total), child| {
        let (d, t) = progress(child);
        (done + d + usize::from(child.note.status == Status::Done), total + t + 1)
    })
}

fn count_under(node: &TreeNode) -> usize {
    node.children.iter().map(|c| 1 + count_under(c)).sum()
}

pub fn view(state: &State, adding: Option<&Adding>, cx: &mut Context<Workspace>) -> impl IntoElement {
    let Some(library) = state.library.as_ref() else {
        return div().id("outline").flex_1().into_any_element();
    };
    let ctx = Ctx {
        state,
        rows: library.notes.iter().map(|n| (n.summary.id.as_str(), n)).collect(),
        changes: agent_changes(state),
        now: format::now(),
        adding,
        // The archive is for reading: nothing in it changes from here.
        read_only: state.scope == Scope::Status(Status::Archived),
    };
    let mut rows: Vec<AnyElement> = Vec::new();
    for node in &library.tree {
        if shown(node, &ctx) {
            walk(node, 0, &ctx, &mut rows, cx);
        }
    }
    if rows.is_empty() && adding.is_none() {
        rows.push(
            div()
                .px(px(20.))
                .py(px(16.))
                .text_size(px(13.))
                .text_color(color(MUTED))
                .child("Nothing here yet.")
                .into_any_element(),
        );
    }
    if let Some(adding) = adding.filter(|a| a.parent.is_none()) {
        rows.push(input_row(adding.input, 0));
    }
    let add = (!ctx.read_only && adding.is_none_or(|a| a.parent.is_some())).then(|| {
        div()
            .id("outline-add")
            .test_support()
            .role(Role::Button)
            .aria_label("Add an item")
            .flex()
            .items_center()
            .gap(px(6.))
            .ml(px(20.))
            .mt(px(6.))
            .px(px(8.))
            .py(px(5.))
            .rounded(px(6.))
            .text_size(px(13.))
            .text_color(color(MUTED))
            .cursor_pointer()
            .hover(|s| s.bg(color(PRESSED)).text_color(color(TEXT)))
            .on_click(cx.listener(|this, _, window, cx| this.start_item(None, window, cx)))
            .child(svg().path(icon("plus")).size(px(12.)).text_color(color(MUTED)))
            .child("Add item")
    });
    div()
        .id("outline")
        .test_support()
        .role(Role::Tree)
        .aria_label("Outline")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .pb(px(24.))
        .child(
            div()
                .flex()
                .items_center()
                .px(px(20.))
                .py(px(6.))
                .border_b_1()
                .border_color(color(HAIRLINE))
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color(MUTED))
                .child(div().flex_1().child("ITEM"))
                .child(div().w(px(130.)).child("PROGRESS"))
                .child(div().w(px(110.)).flex().justify_end().child("DUE")),
        )
        .children(rows)
        .children(add)
        .into_any_element()
}

fn walk(node: &TreeNode, depth: usize, ctx: &Ctx, rows: &mut Vec<AnyElement>, cx: &mut Context<Workspace>) {
    let id = node.note.id.as_str();
    let children: Vec<&TreeNode> = node.children.iter().filter(|c| shown(c, ctx)).collect();
    let folded = ctx.state.outline_folded.contains(id);
    rows.push(item(node, depth, !children.is_empty(), folded, ctx, cx));
    if let Some(adding) = ctx.adding.filter(|a| a.parent == Some(id)) {
        rows.push(input_row(adding.input, depth + 1));
    }
    if !folded {
        for child in children {
            walk(child, depth + 1, ctx, rows, cx);
        }
    }
}

fn input_row(input: &Entity<InputState>, depth: usize) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(px(20. + STEP * depth as f32 + 22.))
        .pr(px(20.))
        .py(px(3.))
        .child(
            div()
                .size(px(13.))
                .flex_none()
                .rounded_full()
                .border_1()
                .border_color(color(CONTROL)),
        )
        .child(
            div()
                .flex_1()
                .child(Input::new(input).id("item-input").aria_label("New item").small()),
        )
        .child(
            div()
                .text_size(px(11.))
                .text_color(color(MUTED))
                .child("Enter adds, Esc stops"),
        )
        .into_any_element()
}

fn chip(text: String, fill: u32, ink: u32) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(4.))
        .text_size(px(11.))
        .bg(color(fill))
        .text_color(color(ink))
        .child(text)
}

fn item(
    node: &TreeNode,
    depth: usize,
    has_children: bool,
    folded: bool,
    ctx: &Ctx,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let note = &node.note;
    let id = note.id.clone();
    let row = ctx.rows.get(id.as_str()).copied();
    let in_scope = row.is_some_and(|r| ctx.state.scope.includes(r));
    let done = note.status == Status::Done;
    let selected = ctx.state.selected.as_deref() == Some(id.as_str());

    let chevron: AnyElement = if has_children {
        let id = id.clone();
        div()
            .id(SharedString::from(format!("item-toggle-{id}")))
            .test_support()
            .role(Role::Button)
            .aria_label(if folded { "Unfold" } else { "Fold" })
            .aria_expanded(!folded)
            .size(px(16.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .hover(|s| s.bg(color(PRESSED)))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.send(Action::FoldItem(id.clone()), cx)
            }))
            .child(
                svg()
                    .path(icon(if folded { "chevron-right" } else { "chevron-down" }))
                    .size(px(10.))
                    .text_color(color(NODE_BORDER)),
            )
            .into_any_element()
    } else {
        div().w(px(16.)).flex_none().into_any_element()
    };

    let own = ctx.changes.get(id.as_str()).copied();
    let hidden = if folded { hidden_edits(node, &ctx.changes) } else { 0 };
    let edits = own.map_or(0, |(_, n)| n) + hidden;
    let badge = (edits > 0).then(|| {
        let label = match own {
            Some((change, n)) if hidden == 0 => agent_change_label(change, n, &ctx.now),
            _ => format!("{edits} changes by agents in here since you looked"),
        };
        // In the fold arrow's place on an item with nothing under it, and
        // off the arrow's left on one with items under it, so the row's
        // title stays where its siblings' are.
        let indent = 20. + STEP * depth as f32;
        div()
            .absolute()
            .top(px(5.5))
            .left(px(if has_children { indent - 18. } else { indent + 0.5 }))
            .child(agent_badge(format!("item-changes-{id}"), edits, label, false))
    });

    let tint = crate::theme::status(note.status).dot;
    let check = {
        let id = id.clone();
        let to = if done { Status::Todo } else { Status::Done };
        div()
            .id(SharedString::from(format!("item-done-{id}")))
            .test_support()
            .role(Role::CheckBox)
            .aria_label(if done { "Mark not done" } else { "Mark done" })
            .aria_toggled(if done { Toggled::True } else { Toggled::False })
            .size(px(14.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border(px(1.5))
            .border_color(color(tint))
            .when(done, |d| d.bg(color(tint)))
            .when(!ctx.read_only, |d| {
                d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.send(Action::SetStatus(id.clone(), to), cx)
                }))
            })
            .when(done, |d| {
                d.child(svg().path(icon("check")).size(px(9.)).text_color(color(WHITE)))
            })
            .when(!done && note.status == Status::Active, |d| {
                d.child(div().size(px(6.)).rounded_full().bg(color(tint)))
            })
    };

    let (done_under, total_under) = progress(node);
    let (done_n, total_n) = if total_under > 0 {
        (done_under, total_under)
    } else {
        row.and_then(|r| r.todo).map_or((0, 0), |t| (t.done, t.total))
    };
    let progress_cell = div()
        .w(px(130.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .when(total_n > 0, |d| {
            let fraction = done_n as f32 / total_n as f32;
            let full = done_n == total_n;
            d.child(
                div()
                    .id(SharedString::from(format!("item-progress-{id}")))
                    .test_support()
                    .aria_label(format!("{done_n} of {total_n} done"))
                    .w(px(72.))
                    .h(px(4.))
                    .rounded_full()
                    .bg(color(SEGMENTED))
                    .child(div().h_full().w(px(72. * fraction)).rounded_full().bg(color(if full {
                        crate::theme::status(Status::Done).dot
                    } else {
                        ACCENT
                    }))),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(color(MUTED))
                    .child(format!("{done_n}/{total_n}")),
            )
        });
    let due = row.and_then(|r| super::board::due_label(r, &ctx.now));
    let due_cell = div()
        .w(px(110.))
        .flex_none()
        .flex()
        .justify_end()
        .when_some(due, |d, (text, late)| {
            d.child(
                div()
                    .id(SharedString::from(format!("item-due-{id}")))
                    .test_support()
                    .aria_label(text.clone())
                    .px(px(7.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .bg(color(if late { 0xFCE8E6 } else { SEGMENTED }))
                    .text_color(color(if late { DANGER } else { SOFT }))
                    .child(text),
            )
        });

    let add = (!ctx.read_only).then(|| {
        let id = id.clone();
        div()
            .id(SharedString::from(format!("item-add-{id}")))
            .test_support()
            .role(Role::Button)
            .aria_label(format!("Add an item under {}", note.title))
            .size(px(18.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .opacity(0.)
            .group_hover(SharedString::from(format!("item-{id}")), |s| s.opacity(1.))
            .hover(|s| s.bg(color(PRESSED)))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.start_item(Some(id.clone()), window, cx)
            }))
            .child(svg().path(icon("plus")).size(px(11.)).text_color(color(MUTED)))
    });

    let select = {
        let id = id.clone();
        cx.listener(move |this, _: &ClickEvent, _, cx| this.send(Action::Select(id.clone()), cx))
    };
    div()
        .id(SharedString::from(format!("item-{id}")))
        .group(SharedString::from(format!("item-{id}")))
        .test_support()
        .role(Role::TreeItem)
        .aria_label(note.title.clone())
        .aria_selected(selected)
        .when(has_children, |d| d.aria_expanded(!folded))
        .relative()
        .flex()
        .items_center()
        .gap(px(6.))
        .pl(px(20. + STEP * depth as f32))
        .pr(px(20.))
        .py(px(4.))
        .text_size(px(13.))
        .when(selected, |d| d.bg(color(ON_SELECTION)))
        .hover(|s| s.bg(color(PRESSED)))
        .cursor_pointer()
        .on_click(select)
        .child(chevron)
        .children(badge)
        .child(check)
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .when(depth == 0, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .when(done, |d| d.line_through().text_color(color(MUTED)))
                        .when(!in_scope && !done, |d| d.text_color(color(MUTED)))
                        .child(note.title.clone()),
                )
                .when(folded && has_children, |d| {
                    d.child(chip(format!("{} inside", count_under(node)), SEGMENTED, SOFT))
                })
                .children(
                    note.tags
                        .iter()
                        .take(3)
                        .map(|tag| chip(format!("#{tag}"), SEGMENTED, SOFT)),
                )
                .when(note.status == Status::Blocked, |d| {
                    d.child(chip("blocked".into(), 0xFCE8E6, DANGER))
                })
                .children(add),
        )
        .child(div().flex_1())
        .child(progress_cell)
        .child(due_cell)
        .into_any_element()
}

/// The outline's place in the board's header switch.
pub fn scope_note(scope: &Scope) -> &'static str {
    match scope {
        Scope::All => "Every item in its tree. Red numbers count changes by agents since you looked.",
        _ => "The items in view, in their tree, with the items above them for where they sit.",
    }
}
