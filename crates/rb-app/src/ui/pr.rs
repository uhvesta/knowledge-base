//! The editor's side bar in pull request mode, as VS Code's GitHub Pull
//! Requests shows a pull request: what it is, its description, and its
//! changed files as a tree, each file with a box to tick once you've
//! viewed it. Folders have no box: only files are viewed.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::tree::{Talk, marker, tally};
use super::{SIDEBAR_WIDTH, Workbench, icons};
use crate::api::{Change, Status};
use crate::model::{Action, Command, Panel, State, Tab, TreeRow, View, pull_rows};
use crate::theme::*;

const ROW: f32 = 22.;
/// How far in each folder's insides are, as the explorer's.
const INDENT: f32 = 8.;
/// Where the first folder's guide line is.
const GUIDE: f32 = 16.;

pub fn view(workbench: &Workbench, state: &State, cx: &mut Context<Workbench>) -> impl IntoElement {
    let detail = state.detail();
    let changes: Rc<HashMap<String, Change>> = Rc::new(
        detail
            .map(|d| d.files.iter().map(|c| (c.path.clone(), c.clone())).collect())
            .unwrap_or_default(),
    );
    let paths: Vec<String> = detail.map_or_else(Vec::new, |d| d.files.iter().map(|c| c.path.clone()).collect());
    let rows: Rc<Vec<TreeRow>> = Rc::new(pull_rows(&paths, &state.pull_closed, state.pull_list));
    let talk: Rc<HashMap<String, Talk>> = Rc::new(tally(detail.map(|d| d.comments.as_slice()).unwrap_or_default()));
    let shown = state.shown_path().map(String::from);
    let total = changes.len();
    let viewed = changes.values().filter(|c| c.seen).count();
    let (added, removed) = detail.map_or((0, 0), |d| d.lines());
    let count = rows.len();
    let me = cx.entity().downgrade();
    let calls = me.clone();
    div()
        .id("pull-panel")
        .test_support()
        .role(Role::Navigation)
        .aria_label("Pull request")
        .flex_none()
        .w(px(SIDEBAR_WIDTH))
        .h_full()
        .flex()
        .flex_col()
        .bg(color(SIDEBAR))
        .child(
            div()
                .flex_none()
                .h(px(32.))
                .flex()
                .items_center()
                .pl(px(12.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(TEXT))
                .child("PULL REQUEST"),
        )
        .child(summary(state, cx))
        .child(description(state, cx))
        .child(section(state, total, cx))
        .when(!state.pull_files_shut, |d| {
            d.child(progress(viewed, total, added, removed)).child(
                uniform_list("pull-tree", count, move |range, _, _| {
                    range
                        .map(|i| {
                            let row = &rows[i];
                            let change = changes.get(&row.path);
                            let talk = talk.get(&row.path).copied().unwrap_or_default();
                            let picked = shown.as_deref() == Some(row.path.as_str());
                            file_row(row, change, talk, picked, me.clone())
                        })
                        .collect()
                })
                .track_scroll(&workbench.pull_tree_scroll)
                .group("pull-tree")
                .flex_1()
                .min_h_0()
                .text_size(px(13.)),
            )
        })
        .when(
            state.pull_files_shut && !(state.has_calls() && state.calls.shown),
            |d| {
                // The headings under it stay at the bottom.
                d.child(div().flex_1())
            },
        )
        .when(state.has_calls(), |d| {
            d.child(super::calls::section(workbench, state, &calls))
        })
        .child(footer(state, cx))
}

/// The pull request at the top: open, its number and title, which branch
/// goes into which, and the agent sessions that worked on it.
fn summary(state: &State, cx: &mut Context<Workbench>) -> impl IntoElement {
    let detail = state.detail();
    let row = detail.map(|d| &d.review);
    let title = row
        .map(|r| {
            let title = r.title.clone().unwrap_or_else(|| r.name.clone());
            if r.number > 0 {
                format!("#{} {title}", r.number)
            } else {
                title
            }
        })
        .unwrap_or_else(|| "Loading…".into());
    let commits = detail.map_or(0, |d| d.commits.len());
    let branch = row.and_then(|r| r.branch.clone());
    let base = row.map(|r| r.base.clone()).unwrap_or_default();
    let sessions: Vec<String> = detail.map_or_else(Vec::new, |d| d.sessions.iter().map(|s| s.id.clone()).collect());
    let me = cx.entity().downgrade();
    // Changes that an app shows and that nobody asks to merge.
    let plain = state.piece && base.is_empty();
    div()
        .flex_none()
        .px(px(14.))
        .pb(px(10.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .children((!plain).then(|| {
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .px(px(8.))
                        .rounded_full()
                        .bg(color(0x238636))
                        .text_color(color(ON_ACCENT))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(icons::glyph("git-pull-request", ON_ACCENT).size(px(12.)))
                        .child(match row.filter(|_| state.piece).map(|r| r.status.as_str()) {
                            Some("merged") => "Merged",
                            Some("closed") => "Closed",
                            Some("draft") => "Draft",
                            _ => "Open",
                        })
                }))
                .child(
                    div()
                        .id("pull-title")
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(color(BRIGHT))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                ),
        )
        .children((!plain).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .text_size(px(11.))
                .text_color(color(MUTED))
                .child(match row {
                    Some(row) if state.piece => row.merges(commits),
                    _ => format!("{commits} {} into", if commits == 1 { "commit" } else { "commits" }),
                })
                .child(
                    div()
                        .font_family(crate::skin::mono())
                        .text_color(color(LINK))
                        .child(base),
                )
                .when_some(branch, |d, branch| {
                    d.child("from").child(
                        div()
                            .font_family(crate::skin::mono())
                            .text_color(color(LINK))
                            .child(branch),
                    )
                })
        }))
        .when(!sessions.is_empty(), |d| {
            d.child(
                div().flex().flex_wrap().gap(px(6.)).pt(px(2.)).children(
                    sessions
                        .iter()
                        .map(|s| super::code::session_chip(format!("pull-session-{s}"), s, &me)),
                ),
            )
        })
}

/// The description, as its own row, and how many comments the review has.
fn description(state: &State, cx: &mut Context<Workbench>) -> impl IntoElement {
    let comments = state.detail().map_or(0, |d| d.comments.len());
    let picked = matches!(state.shown(), Some(Tab::Context));
    div()
        .id("pull-description")
        .test_support()
        .role(Role::Button)
        .aria_label("Description")
        .flex_none()
        .h(px(ROW + 4.))
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .border_t_1()
        .border_color(color(BORDER))
        .text_color(color(TEXT))
        .cursor_pointer()
        .hover(|s| s.bg(color(HOVER)))
        .when(picked, |d| d.bg(color(SELECTED)))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ShowAbout, cx)))
        .child(icons::glyph("comment", MUTED))
        .child(div().flex_1().child("Description"))
        .child(div().text_size(px(11.)).text_color(color(MUTED)).child(format!(
            "{comments} {}",
            if comments == 1 { "comment" } else { "comments" }
        )))
}

/// The heading over the files, with its buttons: tree or list, and
/// closing every folder.
fn section(state: &State, total: usize, cx: &mut Context<Workbench>) -> impl IntoElement {
    let list = state.pull_list;
    let action = |id: &'static str, label: &'static str, icon: &'static str, on: bool| {
        div()
            .id(id)
            .test_support()
            .role(Role::Button)
            .aria_label(label)
            .size(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_pointer()
            .when(on, |d| d.bg(alpha(0xFFFFFF, 0.1)))
            .hover(|s| s.bg(alpha(0xFFFFFF, 0.1)))
            .child(icons::glyph(icon, if on { TEXT } else { MUTED }).size(px(14.)))
    };
    div()
        .flex_none()
        .h(px(ROW + 2.))
        .flex()
        .items_center()
        .gap(px(2.))
        .pl(px(8.))
        .pr(px(8.))
        .border_t_1()
        .border_color(color(BORDER))
        .text_size(px(11.))
        .font_weight(FontWeight::BOLD)
        .text_color(color(TEXT))
        .child(
            div()
                .id("pull-files-heading")
                .test_support()
                .role(Role::Button)
                .aria_label("Changes in pull request")
                .aria_expanded(!state.pull_files_shut)
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .gap(px(2.))
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::TogglePullFiles, cx)))
                .child(
                    icons::glyph(
                        if state.pull_files_shut {
                            "chevron-right"
                        } else {
                            "chevron-down"
                        },
                        TEXT,
                    )
                    .size(px(14.)),
                )
                .child(format!("CHANGES IN PULL REQUEST ({total})")),
        )
        .child(
            action("pull-as-tree", "View as Tree", "list-tree", !list)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::SetPullList(false), cx))),
        )
        .child(
            action("pull-as-list", "View as List", "list-flat", list)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::SetPullList(true), cx))),
        )
        .when(!list, |d| {
            d.child(
                action("pull-collapse", "Collapse All", "collapse-all", false)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::CollapsePullFolders, cx))),
            )
        })
}

/// How many files you've viewed, as a bar, and the lines the review adds
/// and takes out.
fn progress(viewed: usize, total: usize, added: u64, removed: u64) -> impl IntoElement {
    let share = if total == 0 { 0. } else { viewed as f32 / total as f32 };
    div()
        .id("pull-progress")
        .test_support()
        .aria_label(format!("{viewed} of {total} files viewed"))
        .flex_none()
        .pl(px(30.))
        .pr(px(12.))
        .pt(px(2.))
        .pb(px(6.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .justify_between()
                .text_size(px(11.))
                .text_color(color(MUTED))
                .child(format!("{viewed} of {total} files viewed"))
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .child(div().text_color(color(ADDED)).child(format!("+{added}")))
                        .child(div().text_color(color(DELETED)).child(format!("−{removed}"))),
                ),
        )
        .child(
            div()
                .h(px(4.))
                .rounded(px(2.))
                .bg(color(0x333333))
                .child(div().h_full().rounded(px(2.)).bg(color(ACCENT)).w(relative(share))),
        )
}

/// One row of the tree: a folder with its chevron, or a file with its
/// Viewed box, name, comments, lines and letter.
fn file_row(row: &TreeRow, change: Option<&Change>, talk: Talk, picked: bool, me: WeakEntity<Workbench>) -> AnyElement {
    let path = row.path.clone();
    let folder = row.folder;
    let status = change.map(|c| c.status);
    let seen = change.is_some_and(|c| c.seen);
    let ink = match status {
        _ if seen => MUTED,
        Some(Status::Added) => ADDED,
        Some(Status::Deleted) => DELETED,
        Some(_) => MODIFIED,
        None => TEXT,
    };
    let indent = row.depth as f32 * INDENT;
    let open = {
        let me = me.clone();
        let path = path.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let path = path.clone();
            me.update(cx, |this, cx| {
                this.send(
                    if folder {
                        Action::TogglePullFolder(path)
                    } else {
                        Action::OpenFile(path)
                    },
                    cx,
                )
            })
            .ok();
        }
    };
    let item = div()
        .id(SharedString::from(format!("pull-tree-{}", row.path)))
        .test_support()
        .role(Role::TreeItem)
        .aria_label(row.path.clone())
        .aria_selected(picked)
        .when(folder, |d| d.aria_expanded(row.open))
        .relative()
        .w_full()
        .h(px(ROW))
        .rounded(px(4.))
        .flex()
        .items_center()
        .gap(px(4.))
        .pl(px(indent + if folder { 11. } else { 4. }))
        .pr(px(9.))
        .text_color(color(if folder { TEXT } else { ink }))
        .cursor_pointer()
        .hover(|s| s.bg(color(HOVER)))
        .when(picked, |d| d.bg(color(SELECTED)).border_1().border_color(color(FOCUS)))
        .on_click(open)
        .children((0..row.depth).map(|level| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(GUIDE + level as f32 * INDENT))
                .w(px(1.))
                .bg(color(0x585858))
                .opacity(0.4)
        }))
        .map(|d| {
            if folder {
                d.child(icons::glyph(
                    if row.open { "chevron-down" } else { "chevron-right" },
                    TEXT,
                ))
            } else {
                d.child(viewed_box(&path, seen, me.clone())).child(icons::file(&path))
            }
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .when(status == Some(Status::Deleted), |d| d.line_through())
                .child(row.name.clone()),
        )
        .child(marker(talk, folder))
        .when_some(change, |d, change| {
            d.child(
                div()
                    .flex_none()
                    .flex()
                    .gap(px(3.))
                    .ml(px(6.))
                    .text_size(px(11.))
                    .child(
                        div()
                            .text_color(color(ADDED))
                            .child(format!("+{}", change.added.unwrap_or(0))),
                    )
                    .child(
                        div()
                            .text_color(color(DELETED))
                            .child(format!("−{}", change.removed.unwrap_or(0))),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(12.))
                    .ml(px(6.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(change.status.letter()),
            )
        });
    div().w_full().px(px(4.)).child(item).into_any_element()
}

/// A file's Viewed box. Ticking it marks the file seen; ticking it again
/// takes that back.
fn viewed_box(path: &str, seen: bool, me: WeakEntity<Workbench>) -> impl IntoElement {
    let path = path.to_string();
    div()
        .id(SharedString::from(format!("pull-viewed-{path}")))
        .test_support()
        .role(Role::CheckBox)
        .aria_label(if seen { "Viewed" } else { "Mark as viewed" })
        .flex_none()
        .size(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .border_1()
        .border_color(color(if seen { ACCENT } else { 0x6B6B6B }))
        .when(seen, |d| d.bg(color(ACCENT)))
        .cursor_pointer()
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            let action = Action::MarkSeen(vec![path.clone()], seen);
            me.update(cx, |this, cx| this.send(action, cx)).ok();
        })
        .when(seen, |d| d.child(icons::glyph("check", ON_ACCENT).size(px(12.))))
}

/// The two ways out at the bottom: back to the pull request as GitHub
/// shows it, and the comments copied as a prompt for the agent.
fn footer(state: &State, cx: &mut Context<Workbench>) -> impl IntoElement {
    let waits = state
        .review
        .as_deref()
        .and_then(|n| state.review_row(n))
        .map_or(0, |r| r.pending);
    let give = match (state.piece, waits) {
        (false, _) => Some("Copy for agent".to_string()),
        (true, 0) => None,
        (true, n) => Some(format!("Send {}", crate::model::plural(n, "comment"))),
    };
    let commits = state.detail().map_or(0, |d| d.commits.len());
    div()
        .flex_none()
        .flex()
        .flex_col()
        .child(
            div()
                .id("pull-commits")
                .test_support()
                .role(Role::Button)
                .aria_label("Commits")
                .h(px(ROW + 2.))
                .flex()
                .items_center()
                .gap(px(2.))
                .pl(px(8.))
                .pr(px(12.))
                .border_t_1()
                .border_color(color(BORDER))
                .text_size(px(11.))
                .font_weight(FontWeight::BOLD)
                .text_color(color(TEXT))
                .cursor_pointer()
                .hover(|s| s.bg(color(HOVER)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ShowView(View::Commits), cx)))
                .child(icons::glyph("chevron-right", TEXT).size(px(14.)))
                .child(div().flex_1().child("COMMITS"))
                .child(
                    div()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(color(MUTED))
                        .child(commits.to_string()),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .px(px(14.))
                .py(px(10.))
                .border_t_1()
                .border_color(color(BORDER))
                .child(
                    div()
                        .id("pull-back")
                        .test_support()
                        .role(Role::Button)
                        .aria_label("Back to the GitHub view")
                        .h(px(26.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .rounded(px(3.))
                        .bg(color(ACCENT))
                        .text_color(color(ON_ACCENT))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .hover(|s| s.bg(color(0x026EC1)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::BackToFiles, cx)))
                        .child(icons::glyph("git-pull-request", ON_ACCENT).size(px(13.)))
                        .child("Back to the GitHub view"),
                )
                .children(give.map(|give| {
                    div()
                        .id("pull-copy")
                        .test_support()
                        .role(Role::Button)
                        .aria_label(give.clone())
                        .h(px(26.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.))
                        .bg(color(0x313131))
                        .border_1()
                        .border_color(color(0x3C3C3C))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .hover(|s| s.bg(color(0x3C3C3C)))
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::Run(Command::CopyPrompt), cx)),
                        )
                        .child(give)
                })),
        )
}

/// Which side bar the activity bar's button stands for.
pub fn shows(state: &State, panel: Panel) -> bool {
    state.sidebar && state.panel == panel
}
