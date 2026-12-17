//! The review's folders and files, VS Code's Explorer: changed files in
//! their colours with their letter, deleted ones crossed out, and the
//! folders that hold changes tinted.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{SIDEBAR_WIDTH, Workbench, icons};
use crate::api::{Comment, Status};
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
    // The comments on each file, and rolled up onto each folder above it.
    let talk: Rc<HashMap<String, Talk>> = Rc::new(tally(detail.map(|d| d.comments.as_slice()).unwrap_or_default()));
    let shown = state.shown_path().map(String::from);
    let name = detail.map(|d| d.review.name.clone()).unwrap_or_else(|| "Review".into());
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
        .child(
            div()
                .flex_none()
                .h(px(32.))
                .flex()
                .items_center()
                .pl(px(12.))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(TEXT))
                .child("Explorer"),
        )
        .child(
            div()
                .flex_none()
                .h(px(28.))
                .mx(px(4.))
                .pl(px(4.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .text_size(px(12.))
                .font_weight(FontWeight::BOLD)
                .text_color(color(TEXT))
                .child(icons::glyph("chevron-down", TEXT).mx(px(2.)))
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
                    .mx(px(4.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .text_size(px(13.))
                    .text_color(color(LINK))
                    .cursor_pointer()
                    .hover(|s| s.bg(color(HOVER)))
                    .when(matches!(state.shown(), Some(crate::model::Tab::Context)), |d| {
                        d.bg(color(SELECTED)).border_1().border_color(color(FOCUS))
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ShowAbout, cx)))
                    .child(
                        div()
                            .flex_none()
                            .w(px(LABEL))
                            .pl(px(9.))
                            .child(icons::glyph("info", LINK)),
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
                        let indent = row.depth as f32 * INDENT;
                        let talk = talk.get(&row.path).copied().unwrap_or_default();
                        let item = div()
                            .id(SharedString::from(format!("tree-{}", row.path)))
                            .test_support()
                            .role(Role::TreeItem)
                            .aria_label(row.path.clone())
                            .aria_selected(picked)
                            .relative()
                            .w_full()
                            .h(px(ROW))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .pl(px(indent))
                            .pr(px(9.))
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
                            // The lines that show what's inside which folder.
                            .children((0..row.depth).map(|level| {
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(px(GUIDE + level as f32 * INDENT))
                                    .w(px(1.))
                                    .bg(color(0x585858))
                                    .opacity(0.)
                                    .group_hover("tree", |s| s.opacity(0.4))
                            }))
                            .child(div().flex_none().w(px(LABEL)).h_full().flex().items_center().map(|d| {
                                if row.folder {
                                    d.pl(px(11.)).child(icons::glyph(
                                        if row.open { "chevron-down" } else { "chevron-right" },
                                        TEXT,
                                    ))
                                } else {
                                    d.pl(px(9.)).child(icons::file(&row.path))
                                }
                            }))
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
                            .child(marker(talk, row.folder))
                            .when_some(status.filter(|_| !row.folder), |d, status| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .ml(px(6.))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(status.letter()),
                                )
                            })
                            .when(row.folder && status.is_some(), |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .mr(px(1.))
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(alpha(ink, 0.6)),
                                )
                            });
                        // Edge to edge but for a little room, as VS Code's rows.
                        div().w_full().px(px(4.)).child(item)
                    })
                    .collect()
            })
            .track_scroll(&workbench.tree_scroll)
            .group("tree")
            .flex_1()
            .text_size(px(13.)),
        )
}

/// How far in each folder's insides are.
const INDENT: f32 = 8.;
/// Where a row's name starts, past its chevron or icon.
const LABEL: f32 = 30.;
/// Where the first folder's guide line is.
const GUIDE: f32 = 16.;

/// How many threads a file or folder holds, by whether they need you.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Talk {
    /// Threads someone else answered since you last did, or acked.
    pub new: usize,
    /// Of those, an agent's self-review comments waiting for you to accept
    /// or dismiss them.
    pub waiting: usize,
    /// Threads with nothing new for you: your own last word, acked, or
    /// resolved.
    pub read: usize,
}

/// The comment marker beside a name, left of its git letter: a speech
/// bubble and how many threads are new to you. Amber when some are a
/// self-review waiting on you to accept or dismiss, blue otherwise, and a
/// faint bubble with no number when there are threads but none new.
/// Folders show the total of what's inside, a little dimmer.
pub fn marker(talk: Talk, folder: bool) -> AnyElement {
    if talk.new == 0 && talk.read == 0 {
        return div().into_any_element();
    }
    let (icon, ink) = if talk.waiting > 0 {
        ("comment-discussion", WAITING)
    } else if talk.new > 0 {
        ("comment", LINK)
    } else {
        ("comment", FAINT)
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(3.))
        .ml(px(6.))
        .when(folder, |d| d.opacity(0.75))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color(ink))
        .child(icons::glyph(icon, ink).size(px(14.)))
        .when(talk.new > 0, |d| d.child(talk.new.to_string()))
        .into_any_element()
}

/// How many threads each file holds, with every folder above it holding
/// the total of what's inside.
pub fn tally(comments: &[Comment]) -> HashMap<String, Talk> {
    let mut talk: HashMap<String, Talk> = HashMap::new();
    for c in comments {
        let mut add = |at: &str| {
            let t = talk.entry(at.to_string()).or_default();
            if c.new {
                t.new += 1;
                if c.suggested && c.verdict.is_none() {
                    t.waiting += 1;
                }
            } else {
                t.read += 1;
            }
        };
        add(&c.path);
        let mut dir = c.path.as_str();
        while let Some((up, _)) = dir.rsplit_once('/') {
            add(up);
            dir = up;
        }
    }
    talk
}

/// The threads on one file, for its tab.
pub fn talk_for(state: &State, path: &str) -> Talk {
    let comments = state.detail().map(|d| d.comments.as_slice()).unwrap_or_default();
    let mine: Vec<Comment> = comments.iter().filter(|c| c.path == path).cloned().collect();
    tally(&mine).get(path).copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{Talk, tally};
    use crate::api::Comment;

    fn comment(path: &str, new: bool, suggested: bool, verdict: Option<&str>) -> Comment {
        serde_json::from_value(serde_json::json!({
            "id": 1, "path": path, "line": 1, "author": "a", "body": "b", "at": 0,
            "new": new, "suggested": suggested, "verdict": verdict,
        }))
        .unwrap()
    }

    #[test]
    fn counts_roll_up_onto_every_folder_above() {
        let talk = tally(&[
            comment("src/net/sync.rs", true, false, None),
            comment("src/net/sync.rs", true, true, None),
            comment("src/net/sync.rs", true, true, Some("accepted")),
            comment("src/lib.rs", false, false, None),
            comment("README.md", true, false, None),
        ]);
        assert_eq!(
            talk["src/net/sync.rs"],
            Talk {
                new: 3,
                waiting: 1,
                read: 0
            }
        );
        assert_eq!(
            talk["src/net"],
            Talk {
                new: 3,
                waiting: 1,
                read: 0
            }
        );
        assert_eq!(
            talk["src"],
            Talk {
                new: 3,
                waiting: 1,
                read: 1
            }
        );
        assert_eq!(
            talk["src/lib.rs"],
            Talk {
                new: 0,
                waiting: 0,
                read: 1
            }
        );
        assert_eq!(
            talk["README.md"],
            Talk {
                new: 1,
                waiting: 0,
                read: 0
            }
        );
        assert_eq!(talk.len(), 5);
    }
}
