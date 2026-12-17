//! The review's folders and files, VS Code's Explorer: changed files in
//! their colours with their letter, deleted ones crossed out, and the
//! folders that hold changes tinted.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{SIDEBAR_WIDTH, Workbench};
use crate::api::Status;
use crate::model::{Action, State, TreeRow, tree_rows};
use crate::theme::*;

const ROW: f32 = 22.;

pub fn view(workbench: &Workbench, state: &State, cx: &mut Context<Workbench>) -> impl IntoElement {
    let detail = state.detail();
    let rows: Rc<Vec<TreeRow>> = Rc::new(detail.map_or_else(Vec::new, |d| tree_rows(&d.tree, &state.open_folders)));
    let statuses: Rc<HashMap<String, Status>> = Rc::new(
        detail
            .map(|d| d.files.iter().map(|c| (c.path.clone(), c.status)).collect())
            .unwrap_or_default(),
    );
    // Folders holding a change take its colour, as VS Code tints them:
    // the one colour when every change inside is alike, else modified's.
    let tinted: Rc<HashMap<String, Status>> = Rc::new({
        let mut tinted: HashMap<String, Status> = HashMap::new();
        for (path, status) in statuses.iter() {
            let mut dir = path.as_str();
            while let Some((up, _)) = dir.rsplit_once('/') {
                tinted
                    .entry(up.to_string())
                    .and_modify(|was| {
                        if *was != *status {
                            *was = Status::Modified;
                        }
                    })
                    .or_insert(*status);
                dir = up;
            }
        }
        tinted
    });
    let shown = state.shown_path().map(String::from);
    let name = detail
        .map(|d| d.review.name.to_uppercase())
        .unwrap_or_else(|| "REVIEW".into());
    let has_context = detail.is_some_and(|d| !d.context.is_empty());
    let count = rows.len();
    let me = cx.entity().downgrade();
    div()
        .id("sidebar")
        .test_support()
        .role(Role::Navigation)
        .aria_label("Folders")
        .flex_none()
        .w(px(SIDEBAR_WIDTH))
        .h_full()
        .flex()
        .flex_col()
        .bg(color(SIDEBAR))
        .border_r_1()
        .border_color(color(BORDER))
        .child(
            div()
                .flex_none()
                .h(px(35.))
                .flex()
                .items_center()
                .px(px(20.))
                .text_size(px(11.))
                .text_color(color(TEXT))
                .child("EXPLORER"),
        )
        .child(
            div()
                .flex_none()
                .h(px(22.))
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(4.))
                .text_size(px(11.))
                .font_weight(FontWeight::BOLD)
                .text_color(color(TEXT))
                .child(
                    svg()
                        .flex_none()
                        .path(kb_app::assets::icon("chevron-down"))
                        .size(px(14.))
                        .text_color(color(TEXT)),
                )
                .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().child(name)),
        )
        .when(has_context, |d| {
            d.child(
                div()
                    .id("tree-about")
                    .test_support()
                    .role(Role::TreeItem)
                    .aria_label("About this review")
                    .flex_none()
                    .h(px(ROW))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(22.))
                    .text_color(color(LINK))
                    .cursor_pointer()
                    .hover(|s| s.bg(color(HOVER)))
                    .when(matches!(state.shown(), Some(crate::model::Tab::Context)), |d| {
                        d.bg(color(SELECTED_DIM))
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ShowAbout, cx)))
                    .child(
                        svg()
                            .flex_none()
                            .path(kb_app::assets::icon("note"))
                            .size(px(14.))
                            .text_color(color(LINK)),
                    )
                    .child("About this review"),
            )
        })
        .child(
            uniform_list("tree", count, move |range, _, _| {
                range
                    .map(|i| {
                        let row = &rows[i];
                        let status = if row.folder {
                            tinted.get(&row.path).copied()
                        } else {
                            statuses.get(&row.path).copied()
                        };
                        let ink = match status {
                            Some(Status::Added) => ADDED,
                            Some(Status::Deleted) => DELETED,
                            Some(_) => MODIFIED,
                            None => TEXT,
                        };
                        let picked = shown.as_deref() == Some(row.path.as_str());
                        let path = row.path.clone();
                        let folder = row.folder;
                        let me = me.clone();
                        div()
                            .id(SharedString::from(format!("tree-{}", row.path)))
                            .test_support()
                            .role(Role::TreeItem)
                            .aria_label(row.path.clone())
                            .aria_selected(picked)
                            .h(px(ROW))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .pl(px(8. + row.depth as f32 * 8.))
                            .pr(px(10.))
                            .text_color(color(ink))
                            .cursor_pointer()
                            .hover(|s| s.bg(color(HOVER)))
                            .when(picked, |d| d.bg(color(SELECTED)).border_1().border_color(color(FOCUS)))
                            .on_click(move |_, _, cx| {
                                let path = path.clone();
                                me.update(cx, |this, cx| {
                                    this.send(
                                        if folder {
                                            Action::ToggleFolder(path)
                                        } else {
                                            Action::OpenFile(path)
                                        },
                                        cx,
                                    )
                                })
                                .ok();
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(16.))
                                    .flex()
                                    .justify_center()
                                    .when(row.folder, |d| {
                                        d.child(
                                            svg()
                                                .flex_none()
                                                .path(kb_app::assets::icon(if row.open {
                                                    "chevron-down"
                                                } else {
                                                    "chevron-right"
                                                }))
                                                .size(px(14.))
                                                .text_color(color(TEXT)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .when(status == Some(Status::Deleted) && !row.folder, |d| d.line_through())
                                    .child(row.name.clone()),
                            )
                            .when_some(status.filter(|_| !row.folder), |d, status| {
                                d.child(div().flex_none().text_size(px(11.)).child(status.letter()))
                            })
                            .when(row.folder && status.is_some(), |d| {
                                d.child(div().flex_none().size(px(6.)).rounded_full().bg(color(ink)))
                            })
                    })
                    .collect()
            })
            .track_scroll(&workbench.tree_scroll)
            .flex_1()
            .text_size(px(13.)),
        )
}
