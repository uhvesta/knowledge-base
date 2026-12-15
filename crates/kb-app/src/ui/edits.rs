//! The history screen's "Edits": the open note's edits in the app this
//! session, drawn as a small tree, newest first. Clicking an edit goes back
//! to it.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;
use crate::edits::{EditKind, EditTree, Row};
use crate::model::Action;
use crate::theme::*;

const ROW: f32 = 30.;
const LANE: f32 = 12.;
const LINE: u32 = 0xC7C7CC;
const CURRENT_ROW: u32 = 0xE5F0FB;
const ROW_HOVER: u32 = 0xF5F5F7;
const ADDED_INK: u32 = 0x1F8A3E;
const REMOVED_INK: u32 = 0xC5221F;

/// The section, when the note has been edited in the app this session.
pub fn section(note: &str, tree: Option<&EditTree>, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let tree = tree.filter(|t| t.has_edits())?;
    let rows = tree.rows();
    let lanes = rows.iter().map(|r| r.width.max(r.lane + 1)).max().unwrap_or(1);
    let now = crate::format::now();
    let list: Vec<AnyElement> = rows
        .iter()
        .map(|row| edit_row(note, tree, row, lanes, &now, cx).into_any_element())
        .collect();
    Some(
        div()
            .flex()
            .flex_col()
            .flex_none()
            .border_b_1()
            .border_color(color(HAIRLINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(14.))
                    .pt(px(14.))
                    .pb(px(6.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .child("Edits"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(color(MUTED))
                            .child("this session, until you close the app"),
                    ),
            )
            .child(
                div()
                    .id("edits")
                    .test_support()
                    .role(Role::List)
                    .aria_label("Edits")
                    .max_h(px(ROW * 6.5))
                    .overflow_y_scroll()
                    .px(px(8.))
                    .pb(px(8.))
                    .flex()
                    .flex_col()
                    .children(list),
            )
            .into_any_element(),
    )
}

fn edit_row(
    note: &str,
    tree: &EditTree,
    row: &Row,
    lanes: usize,
    now: &jiff::Zoned,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let node = &tree.nodes[row.node];
    let current = row.node == tree.current;
    let label = node.kind.label();
    let jump = (note.to_string(), row.node);
    div()
        .id(("edit", row.node))
        .test_support()
        .role(Role::Row)
        .aria_label(label)
        .aria_selected(current)
        .h(px(ROW))
        .flex()
        .items_center()
        .gap(px(8.))
        .pr(px(8.))
        .rounded(px(6.))
        .when(current, |d| d.bg(color(CURRENT_ROW)))
        .when(!current, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(color(ROW_HOVER)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.send(
                        Action::JumpToEdit {
                            note: jump.0.clone(),
                            node: jump.1,
                        },
                        cx,
                    )
                }))
        })
        .child(lines(row, lanes, node.kind, current))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_baseline()
                .gap(px(6.))
                .text_size(px(12.5))
                .whitespace_nowrap()
                .map(|d| match node.line.is_empty() {
                    true => d.child(
                        div()
                            .when(current, |d| d.font_weight(FontWeight::MEDIUM))
                            .when(node.kind == EditKind::Outside, |d| d.text_color(color(MUTED)))
                            .child(label),
                    ),
                    false => d
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(color(MUTED))
                                .child(node.kind.word()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .when(current, |d| d.font_weight(FontWeight::MEDIUM))
                                .when(node.kind == EditKind::Outside, |d| d.text_color(color(MUTED)))
                                .child(node.line.clone()),
                        ),
                }),
        )
        .when(node.added + node.removed > 0, |d| {
            d.child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(4.))
                    .font_family(super::mono())
                    .text_size(px(11.))
                    .when(node.added > 0, |d| {
                        d.child(div().text_color(color(ADDED_INK)).child(format!("+{}", node.added)))
                    })
                    .when(node.removed > 0, |d| {
                        d.child(div().text_color(color(REMOVED_INK)).child(format!("−{}", node.removed)))
                    }),
            )
        })
        .child(
            div()
                .flex_none()
                .text_size(px(11.5))
                .text_color(color(MUTED))
                .child(if current {
                    "Now".to_string()
                } else {
                    node.at.to_zoned(now.time_zone().clone()).strftime("%H:%M").to_string()
                }),
        )
}

/// The tree's lines through one row, and the row's dot.
fn lines(row: &Row, lanes: usize, kind: EditKind, current: bool) -> impl IntoElement {
    let x = |lane: usize| px(10. + lane as f32 * LANE);
    let through = row.through.clone();
    let into = row.into.clone();
    let (lane, down) = (row.lane, row.down);
    let size = if current { 10. } else { 8. };
    let dot = div()
        .absolute()
        .top(px(ROW / 2. - size / 2.))
        .left(x(lane) - px(size / 2.))
        .size(px(size))
        .rounded_full()
        .map(|d| match (kind, current) {
            (_, true) => d.bg(color(ACCENT)).border_2().border_color(color(0xB9D6F5)),
            (EditKind::Outside, false) => d.bg(color(WHITE)).border_1().border_color(color(NODE_BORDER)),
            (EditKind::Opened, false) => d.bg(color(NODE_BORDER)),
            _ => d.bg(color(0x5A8FD0)),
        });
    div()
        .relative()
        .flex_none()
        .w(px(10. + lanes as f32 * LANE))
        .h(px(ROW))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let at = |x: Pixels, y: f32| point(bounds.origin.x + x, bounds.origin.y + px(y));
                    let mid = ROW / 2.;
                    let mut stroke = |from: Point<Pixels>, to: Point<Pixels>| {
                        let mut path = PathBuilder::stroke(px(1.5));
                        path.move_to(from);
                        path.line_to(to);
                        if let Ok(path) = path.build() {
                            window.paint_path(path, color(LINE));
                        }
                    };
                    for &l in &through {
                        stroke(at(x(l), 0.), at(x(l), ROW));
                    }
                    for &l in &into {
                        if l == lane {
                            stroke(at(x(l), 0.), at(x(lane), mid));
                        } else {
                            // A branch bends in to its fork.
                            stroke(at(x(l), 0.), at(x(l), mid - 6.));
                            stroke(at(x(l), mid - 6.), at(x(lane), mid));
                        }
                    }
                    if down {
                        stroke(at(x(lane), mid), at(x(lane), ROW));
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(dot)
}
