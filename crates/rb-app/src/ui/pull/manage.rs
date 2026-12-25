//! What a review's page adds for the lists: its tags, its stack, Finish
//! your review for an external review's pending comments, and closing and
//! archiving, each asking first when it reaches GitHub or rewrites branches.

use super::lists::{key_color, pending, stack_pill, tag_chip};
use super::*;
use crate::api::StackRow;
use crate::model::PullConfirm;
use gpui_kit::component::input::Input;
use rb_query::Status;

/// GitHub's state mark: Open, Closed or Archived.
pub(crate) fn state_badge(row: &ReviewRow) -> impl IntoElement {
    let (text, icon, bg) = match row.status() {
        // What GitHub says of a pull request, from an app that knows it.
        _ if row.status == "merged" => ("Merged", "git-merge", DONE),
        _ if row.status == "draft" => ("Draft", "git-pull-request-draft", NEUTRAL_MUTED),
        Status::Open => ("Open", "git-pull-request", SUCCESS_EMPHASIS),
        Status::Closed => ("Closed", "git-pull-request-closed", 0xDA3633),
        Status::Archived => ("Archived", "archive", NEUTRAL_MUTED),
    };
    div()
        .id("state")
        .test_support()
        .aria_label(text)
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded_full()
        .bg(ink(bg))
        .text_color(ink(ON_COLOR))
        .font_weight(FontWeight::MEDIUM)
        .child(octicon(icon, ON_COLOR))
        .child(text)
}

/// The marks after the state: where it sits in its stack.
pub(crate) fn head_marks(row: &ReviewRow) -> Option<impl IntoElement> {
    row.stack.as_ref().map(stack_pill)
}

/// Whether Finish your review applies: an external review of a pull
/// request on GitHub, still open.
pub(crate) fn can_post(row: &ReviewRow) -> bool {
    row.external() && row.github().is_some() && row.status() == Status::Open
}

/// Finish your review, green while comments wait to be posted.
pub(crate) fn finish_button(id: &'static str, row: &ReviewRow, send: &Send) -> Button {
    let n = row.pending;
    styled_button(
        id,
        "Finish your review",
        None,
        send(Action::Finish(Some("COMMENT".into()))),
        n > 0,
    )
    .h(px(28.))
    .px(px(10.))
    .text_size(px(12.))
    .when(n > 0, |d| {
        d.child(
            div()
                .px(px(6.))
                .rounded_full()
                .bg(tint(0xFFFFFF, 0.2))
                .text_size(px(12.))
                .line_height(px(18.))
                .child(n.to_string()),
        )
    })
    .child(octicon("triangle-down", if n > 0 { 0xFFFFFF } else { FG_MUTED }))
}

/// The sidebar's sections for the lists: which list, tags and the stack.
pub(crate) fn sidebar_sections(workbench: &Workbench, state: &State, row: &ReviewRow, send: &Send) -> Vec<AnyElement> {
    let heading = |title: &'static str, action: Option<(&'static str, &'static str, OnClick)>| {
        div()
            .flex()
            .items_center()
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ink(FG_MUTED))
            .child(div().flex_1().child(title))
            .when_some(action, |d, (id, label, on_click)| {
                d.child(
                    div()
                        .id(id)
                        .test_support()
                        .role(Role::Button)
                        .aria_label(label)
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(ink(CONTROL_HOVER)))
                        .on_click(on_click)
                        .child(octicon("gear", FG_MUTED)),
                )
            })
    };
    let section = |head: AnyElement, body: AnyElement| {
        div()
            .py(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .border_b_1()
            .border_color(ink(BORDER_MUTED))
            .child(head)
            .child(body)
            .into_any_element()
    };
    let mut out = Vec::new();
    // Which list it's in, and the move to the other.
    let (list, other, kind) = if row.external() {
        ("External reviews", "Move to Self reviews", "self")
    } else {
        ("Self reviews", "Move to External reviews", "external")
    };
    out.push(section(
        heading("List", None).into_any_element(),
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.))
            .child(octicon(if row.external() { "people" } else { "person" }, FG_MUTED))
            .child(div().flex_1().child(list))
            .child(
                div()
                    .id("move-list")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(other)
                    .text_color(ink(ACCENT))
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .on_click(send(Action::SetKind(kind.into())))
                    .child(other),
            )
            .into_any_element(),
    ));
    // Tags, where GitHub has Labels.
    let editing = state.tag_editor.is_some();
    let tags = div()
        .relative()
        .flex()
        .flex_wrap()
        .gap(px(4.))
        .children(row.tags.iter().enumerate().map(|(n, t)| {
            tag_chip(format!("tag-{n}"), &t.key, &t.value, t.meta.is_some())
                .role(Role::Link)
                .cursor_pointer()
                .on_click(send(Action::FilterTag(t.key.clone(), t.value.clone())))
        }))
        .when(row.tags.is_empty(), |d| {
            d.child(div().text_size(px(12.)).text_color(ink(FG_MUTED)).child("None yet"))
        })
        .when(editing, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(0.))
                    .right_0()
                    .child(deferred(anchored().child(tag_editor(workbench, state, row, send))).with_priority(2)),
            )
        });
    out.push(section(
        heading(
            "Tags",
            Some((
                "edit-tags",
                "Edit tags",
                send(Action::TagEditor(if editing { None } else { Some(String::new()) })),
            )),
        )
        .into_any_element(),
        tags.into_any_element(),
    ));
    if let Some(stack) = &row.stack {
        out.push(section(
            heading("Stack", None).into_any_element(),
            div()
                .text_size(px(12.))
                .child(format!("Layer {} of {}", stack.position, stack.size))
                .child(
                    div()
                        .text_color(ink(FG_MUTED))
                        .child("Shift-J and Shift-K go down and up it."),
                )
                .into_any_element(),
        ));
    }
    out
}

/// The tag box: type a tag, with the ones in use offered, and remove one.
fn tag_editor(workbench: &Workbench, state: &State, row: &ReviewRow, send: &Send) -> impl IntoElement {
    let typed = state.tag_editor.clone().unwrap_or_default();
    let items: Vec<rb_query::Item> = state.reviews_all().iter().map(|r| r.item()).collect();
    let offered: Vec<(String, String, usize)> = rb_query::suggest(typed.trim(), &items, 12)
        .into_iter()
        .filter_map(|s| match s {
            rb_query::Suggestion::Word { key, value, count } if !rb_query::RESERVED.contains(&key.as_str()) => {
                Some((key, value, count))
            }
            _ => None,
        })
        .filter(|(k, v, _)| !row.tags.iter().any(|t| rb_query::same_tag((k, v), (&t.key, &t.value))))
        .take(5)
        .collect();
    let fresh = rb_query::parse_tag(typed.trim()).ok().filter(|(k, v)| {
        !offered.iter().any(|(ok, ov, _)| rb_query::same_tag((k, v), (ok, ov)))
            && !row.tags.iter().any(|t| rb_query::same_tag((k, v), (&t.key, &t.value)))
    });
    let me_close = send(Action::TagEditor(None));
    let row_item = |id: String, on_click: OnClick| {
        div()
            .id(SharedString::from(id))
            .test_support()
            .role(Role::MenuItem)
            .mx(px(6.))
            .min_h(px(30.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(ink(CONTROL_HOVER)))
            .on_click(on_click)
    };
    div()
        .id("tag-editor")
        .test_support()
        .occlude()
        .role(Role::Dialog)
        .aria_label("Tag this review")
        .w(px(320.))
        .pb(px(6.))
        .flex()
        .flex_col()
        .rounded(px(12.))
        .border_1()
        .border_color(ink(BORDER))
        .bg(ink(BG_MUTED))
        .shadow_lg()
        .text_size(px(13.))
        .child(
            div()
                .px(px(14.))
                .py(px(8.))
                .flex()
                .items_center()
                .border_b_1()
                .border_color(ink(BORDER))
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Tag this review"),
                )
                .child(
                    div()
                        .id("tag-editor-close")
                        .test_support()
                        .role(Role::Button)
                        .aria_label("Close")
                        .cursor_pointer()
                        .on_click(me_close)
                        .child(octicon("x", FG_MUTED)),
                ),
        )
        .child(
            div()
                .mx(px(14.))
                .my(px(10.))
                .h(px(30.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .border_1()
                .border_color(ink(ACCENT))
                .bg(ink(BG))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&workbench.tag_input).id("tag-input").appearance(false)),
                ),
        )
        .children(offered.into_iter().enumerate().map(|(i, (key, value, count))| {
            row_item(
                format!("tag-offer-{i}"),
                send(Action::AddTag(rb_query::tag_word(&key, &value))),
            )
            .child(octicon("tag", key_color(&key)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .child(div().text_color(ink(FG_MUTED)).child(format!("{key}:")))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(value)),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(ink(FG_MUTED))
                    .child(crate::model::plural(count, "review")),
            )
        }))
        .when_some(fresh, |d, (key, value)| {
            d.child(
                row_item(
                    "tag-create".into(),
                    send(Action::AddTag(rb_query::tag_word(&key, &value))),
                )
                .child(octicon("plus", FG_MUTED))
                .child(div().child("Add"))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(rb_query::tag_word(&key, &value)),
                ),
            )
        })
        .when(!row.tags.is_empty(), |d| {
            d.child(div().my(px(4.)).h(px(1.)).bg(ink(BORDER)))
                .children(row.tags.iter().enumerate().map(|(n, t)| {
                    let by = if t.meta.is_some() || is_agent(&t.by) {
                        format!("added by {}", t.by)
                    } else {
                        String::new()
                    };
                    div()
                        .mx(px(6.))
                        .min_h(px(30.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(tag_chip(format!("tag-editor-{n}"), &t.key, &t.value, t.meta.is_some()))
                        .child(div().flex_1().text_size(px(12.)).text_color(ink(FG_MUTED)).child(by))
                        .child(
                            div()
                                .id(SharedString::from(format!("tag-remove-{n}")))
                                .test_support()
                                .role(Role::Button)
                                .aria_label(format!("Remove {}", rb_query::tag_word(&t.key, &t.value)))
                                .cursor_pointer()
                                .on_click(send(Action::RemoveTag(t.key.clone(), t.value.clone())))
                                .child(octicon("x", FG_MUTED)),
                        )
                }))
        })
        .child(
            div()
                .px(px(14.))
                .pt(px(6.))
                .text_size(px(12.))
                .text_color(ink(FG_MUTED))
                .child("Any key:value, in any case: Jira:sync-412 is jira:SYNC-412. Tags stay in rb."),
        )
}

/// The stack map, at the foot of the conversation: every layer, top
/// first, down to the trunk.
pub(crate) fn stack_box(state: &State, row: &ReviewRow, send: &Send) -> Option<impl IntoElement + use<>> {
    let stack: &StackRow = row.stack.as_ref()?;
    let own = !row.external() && stack.github;
    let layers: Vec<_> = stack.layers.iter().rev().cloned().collect();
    let here = stack.position;
    let many = stack.repos > 1;
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut last_repo: Option<String> = None;
    for l in layers {
        let repo = l.repo.clone().unwrap_or_default();
        if many && last_repo.as_deref() != Some(repo.as_str()) {
            // What links this repository's part to the one below, from
            // whichever of its layers says.
            let group = stack.layers.iter().filter(|g| g.repo.as_deref() == Some(repo.as_str()));
            let linked = group.clone().find_map(|g| g.linked.clone());
            let waits = group.clone().find_map(|g| g.waits_on.clone());
            rows.push(repo_header(&repo, linked.as_deref(), waits.as_deref()).into_any_element());
            last_repo = Some(repo.clone());
        }
        let trunk = l.trunk.clone();
        rows.push(layer_row(state, &l, here, send).into_any_element());
        if let (true, Some(trunk)) = (many, trunk) {
            rows.push(trunk_row(&trunk, Some(&repo)).into_any_element());
        }
    }
    let footer = (!many).then(|| trunk_row(&stack.trunk, None));
    let summary = if many {
        format!(
            "{} in {} repositories",
            crate::model::plural(stack.size, "pull request"),
            stack.repos
        )
    } else {
        format!(
            "{} on {}",
            crate::model::plural(stack.size, "pull request"),
            stack.trunk
        )
    };
    Some(
        div()
            .id("stack-box")
            .test_support()
            .mt(px(16.))
            .mb(px(8.))
            .ml(px(72.))
            .rounded(px(6.))
            .border_1()
            .border_color(ink(BORDER))
            .overflow_hidden()
            .child(
                div()
                    .px(px(14.))
                    .py(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .bg(ink(BG_MUTED))
                    .border_b_1()
                    .border_color(ink(BORDER))
                    .child(octicon("stack", FG))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Stack"))
                    .child(div().text_color(ink(FG_MUTED)).child(summary))
                    .child(div().flex_1())
                    .when(own, |d| {
                        d.child(small_button(
                            "rebase-stack",
                            "Rebase stack",
                            send(Action::AskPull(Some(PullConfirm::RebaseStack))),
                        ))
                        .child(small_button(
                            "merge-stack",
                            if many { "Merge in order" } else { "Merge stack" },
                            send(Action::AskPull(Some(PullConfirm::MergeStack))),
                        ))
                    }),
            )
            .children(rows)
            .children(footer)
            .when(many, |d| {
                d.child(
                    div()
                        .px(px(14.))
                        .py(px(8.))
                        .border_t_1()
                        .border_color(ink(BORDER))
                        .text_size(px(12.))
                        .text_color(ink(FG_MUTED))
                        .child(
                            "GitHub merges one repository at a time, so Merge in order merges the lower repository's pull requests first, then the next one's, and stops at the first that can't go.",
                        ),
                )
            }),
    )
}

/// A repository's name over its layers, in a stack across repositories,
/// with what it waits on.
fn repo_header(repo: &str, linked: Option<&str>, waits_on: Option<&str>) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("stack-repo-{repo}")))
        .test_support()
        .px(px(14.))
        .py(px(6.))
        .flex()
        .items_center()
        .gap(px(8.))
        .border_t_1()
        .border_color(ink(BORDER))
        .bg(ink(BG_MUTED))
        .text_size(px(12.))
        .child(octicon("repo", FG_MUTED).size(px(14.)))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(repo.to_string()))
        .when_some(waits_on, |d, on| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_color(ink(ATTENTION))
                    .child(octicon("clock", ATTENTION).size(px(12.)))
                    .child(format!("waits on {on}")),
            )
        })
        .when_some(linked, |d, how| {
            d.child(div().text_color(ink(FG_MUTED)).child(format!("· {how}")))
        })
}

/// The branch a stack, or one repository's part of it, merges into.
fn trunk_row(trunk: &str, repo: Option<&str>) -> impl IntoElement {
    div()
        .px(px(14.))
        .py(px(8.))
        .flex()
        .items_center()
        .gap(px(10.))
        .border_t_1()
        .border_color(ink(BORDER))
        .text_color(ink(FG_MUTED))
        .child(div().w(px(20.)))
        .child(octicon("git-branch", FG_MUTED))
        .child(
            div()
                .font_family(crate::skin::mono())
                .text_size(px(12.))
                .child(trunk.to_string()),
        )
        .child(div().text_size(px(12.)).child(match repo {
            Some(repo) => format!("trunk of {repo}"),
            None => "trunk".to_string(),
        }))
}

/// One pull request in a stack.
fn layer_row(state: &State, l: &crate::api::LayerRow, here: usize, send: &Send) -> impl IntoElement + use<> {
    let l = l.clone();
    {
        let current = l.position == here;
        let (status, color, icon) = match (l.state.as_str(), l.decision.as_deref()) {
            ("MERGED", _) => ("Merged".to_string(), DONE, "git-merge"),
            ("CLOSED", _) => ("Closed".to_string(), DANGER, "git-pull-request-closed"),
            _ if l.pending > 0 => (crate::model::plural(l.pending, "pending comment"), ATTENTION, "comment"),
            (_, Some("APPROVED")) => ("Approved".to_string(), SUCCESS, "check-circle-fill"),
            (_, Some("CHANGES_REQUESTED")) => ("Changes requested".to_string(), DANGER, "x-circle"),
            _ => ("Review required".to_string(), FG_MUTED, "dot-fill"),
        };
        let target = l.review.and_then(|n| state.numbered(n)).map(|r| r.name.clone());
        div()
            .id(SharedString::from(format!("stack-layer-{}", l.position)))
            .test_support()
            .role(Role::Link)
            .aria_label(l.title.clone())
            .px(px(14.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_l_4()
            .border_color(if current { ink(ACCENT).into() } else { tint(0, 0.) })
            .when(current, |d| d.bg(tint(0x388BFD, 0.1)))
            .when_some(target.clone(), |d, name| {
                d.cursor_pointer()
                    .hover(|s| s.bg(ink(BG_MUTED)))
                    .on_click(send(Action::OpenPull(name)))
            })
            .child(
                div()
                    .w(px(20.))
                    .font_family(crate::skin::mono())
                    .text_size(px(12.))
                    .text_color(ink(FG_MUTED))
                    .child(l.position.to_string()),
            )
            .child(octicon(
                "git-pull-request",
                if l.state == "OPEN" || l.state.is_empty() {
                    SUCCESS
                } else {
                    FG_MUTED
                },
            ))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .when(current, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(l.title.clone()),
            )
            .when_some(l.pr, |d, pr| {
                d.child(div().text_color(ink(FG_MUTED)).child(format!("#{pr}")))
            })
            .when(target.is_none(), |d| {
                d.child(div().text_size(px(12.)).text_color(ink(FG_MUTED)).child("not in rb"))
            })
            .child(div().flex_1())
            .when_some(l.waits_on.clone().filter(|_| l.state != "MERGED"), |d, on| {
                d.child(
                    div()
                        .id(SharedString::from(format!("stack-waits-{}", l.position)))
                        .test_support()
                        .px(px(6.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(ink(ATTENTION))
                        .text_size(px(11.))
                        .text_color(ink(ATTENTION))
                        .child(format!("waits on {on}")),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(ink(color))
                    .child(octicon(icon, color).size(px(14.)))
                    .child(status),
            )
    }
}

/// Close, reopen, archive: beside the comment button, as GitHub's.
pub(crate) fn foot_buttons(row: &ReviewRow, send: &Send) -> Vec<AnyElement> {
    let mut out = Vec::new();
    match row.status() {
        Status::Archived => {
            out.push(button("unarchive", "Unarchive", Some("archive"), send(Action::Archive(true))).into_any_element())
        }
        status => {
            out.push(button("archive", "Archive", Some("archive"), send(Action::Archive(false))).into_any_element());
            out.push(if status == Status::Closed {
                button(
                    "reopen",
                    "Reopen pull request",
                    Some("git-pull-request"),
                    send(Action::AskPull(Some(PullConfirm::Reopen))),
                )
                .into_any_element()
            } else {
                button(
                    "close-pull",
                    "Close pull request",
                    Some("git-pull-request-closed"),
                    send(Action::AskPull(Some(PullConfirm::Close))),
                )
                .into_any_element()
            });
        }
    }
    out
}

/// What shows over the page: Finish your review, or a question before a
/// step that reaches GitHub or rewrites branches.
pub(crate) fn dialogs(workbench: &Workbench, state: &State, send: &Send) -> Option<AnyElement> {
    let row = state.review.as_deref().and_then(|n| state.review_row(n))?;
    if state.view == View::Pulls || state.view == View::Editor {
        return None;
    }
    let body: AnyElement = if let Some(confirm) = state.pull_confirm {
        confirm_dialog(confirm, row, send).into_any_element()
    } else if state.finish.is_some() {
        finish_dialog(workbench, state, row, send).into_any_element()
    } else {
        return None;
    };
    Some(
        div()
            .id("pull-dialog-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(tint(0x010409, 0.6))
            .flex()
            .items_start()
            .justify_center()
            .pt(px(120.))
            .child(body)
            .into_any_element(),
    )
}

fn dialog(id: &'static str, title: String) -> Button {
    div()
        .id(id)
        .test_support()
        .role(Role::Dialog)
        .aria_label(title.clone())
        .w(px(560.))
        .h_auto()
        .flex()
        .flex_col()
        .rounded(px(12.))
        .border_1()
        .border_color(ink(BORDER))
        .bg(ink(BG_MUTED))
        .shadow_lg()
        .child(
            div()
                .px(px(16.))
                .py(px(12.))
                .border_b_1()
                .border_color(ink(BORDER))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
}

fn confirm_dialog(confirm: PullConfirm, row: &ReviewRow, send: &Send) -> impl IntoElement {
    let github = row.github();
    let (title, text, go): (String, String, &'static str) = match (confirm, &github) {
        (PullConfirm::Close, Some(g)) => (
            format!("Close {g} on GitHub?"),
            format!(
                "rb runs gh pr close as you. Everyone on {g} sees it closed. The review moves to Closed here, with its comments kept."
            ),
            "Close on GitHub",
        ),
        (PullConfirm::Close, None) => (
            "Close this review?".into(),
            "It moves to Closed in rb. Nothing outside rb changes.".into(),
            "Close review",
        ),
        (PullConfirm::Reopen, Some(g)) => (
            format!("Reopen {g} on GitHub?"),
            format!("rb runs gh pr reopen as you, and everyone on {g} sees it open again."),
            "Reopen on GitHub",
        ),
        (PullConfirm::Reopen, None) => (
            "Reopen this review?".into(),
            "It moves back to Open in rb.".into(),
            "Reopen review",
        ),
        (PullConfirm::RebaseStack, _) => (
            "Rebase the whole stack?".into(),
            format!(
                "rb runs gh stack rebase and gh stack push in {}, as you. Each branch in the stack is rebased onto the one below it and force-pushed to GitHub.",
                row.path
            ),
            "Rebase and push",
        ),
        (PullConfirm::MergeStack, _) if row.stack.as_ref().is_some_and(|s| s.repos > 1) => (
            "Merge the stack in order, up to here?".into(),
            "rb merges as you, one repository at a time, the lowest first: gh pr merge for a single pull request, gh stack merge for several. It waits until GitHub shows each one merged, and stops at the first that doesn't go, so nothing merges before what it waits on. This can't be undone from rb.".into(),
            "Merge in order",
        ),
        (PullConfirm::MergeStack, _) => (
            "Merge the stack up to here?".into(),
            "rb runs gh stack merge as you. GitHub merges this pull request and every one below it into the trunk. This can't be undone from rb.".into(),
            "Merge on GitHub",
        ),
    };
    dialog("pull-confirm", title)
        .child(div().px(px(16.)).py(px(12.)).min_w_0().text_size(px(13.)).child(text))
        .child(
            div()
                .px(px(16.))
                .pb(px(14.))
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(button("confirm-cancel", "Cancel", None, send(Action::AskPull(None))))
                .child(
                    button("confirm-go", go, None, send(Action::ConfirmPull))
                        .bg(ink(0xDA3633))
                        .border_color(ink(0xDA3633))
                        .text_color(ink(0xFFFFFF)),
                ),
        )
}

fn finish_dialog(workbench: &Workbench, state: &State, row: &ReviewRow, send: &Send) -> impl IntoElement {
    let Some(finish) = &state.finish else {
        return div().into_any_element();
    };
    let github = row.github().unwrap_or_default();
    let choice = |id: &'static str, event: &'static str, title: &'static str, about: &'static str| {
        let on = finish.event == event;
        div()
            .id(id)
            .test_support()
            .role(Role::RadioButton)
            .aria_label(title)
            .py(px(4.))
            .flex()
            .gap(px(10.))
            .cursor_pointer()
            .on_click(send(Action::Finish(Some(event.into()))))
            .child(
                div()
                    .mt(px(3.))
                    .size(px(16.))
                    .flex_none()
                    .rounded_full()
                    .border_color(ink(if on { ACCENT } else { 0x6E7681 }))
                    .map(|d| if on { d.border_4() } else { d.border_1() }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_size(px(12.)).text_color(ink(FG_MUTED)).child(about)),
            )
    };
    let n = row.pending;
    dialog("finish-review", "Finish your review".into())
        .child(
            div()
                .px(px(16.))
                .py(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .min_h(px(96.))
                        .p(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(ink(BORDER))
                        .bg(ink(BG))
                        .child(Textarea::new(&workbench.finish_input).appearance(false)),
                )
                .child(choice(
                    "finish-comment",
                    "COMMENT",
                    "Comment",
                    "Submit general feedback without explicit approval.",
                ))
                .child(choice(
                    "finish-approve",
                    "APPROVE",
                    "Approve",
                    "Submit feedback and approve merging these changes.",
                ))
                .child(choice(
                    "finish-request-changes",
                    "REQUEST_CHANGES",
                    "Request changes",
                    "Submit feedback that must be addressed before merging.",
                ))
                .child(
                    div()
                        .mt(px(6.))
                        .px(px(12.))
                        .py(px(10.))
                        .flex()
                        .gap(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(ink(BORDER))
                        .bg(ink(CONTROL))
                        .text_size(px(13.))
                        .child(octicon("git-pull-request", FG))
                        .child(div().flex_1().min_w_0().child(format!(
                            "Posts the review and its {} to {github} on GitHub, through gh, as you. Nothing reaches GitHub before this.",
                            crate::model::plural(n, "pending comment")
                        ))),
                ),
        )
        .child(
            div()
                .px(px(16.))
                .pb(px(14.))
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(button("finish-cancel", "Keep in rb", None, send(Action::Finish(None))))
                .child(primary(
                    "finish-submit",
                    if finish.sending { "Submitting…" } else { "Submit review to GitHub" },
                    None,
                    send(Action::SubmitReview),
                )),
        )
        .into_any_element()
}

/// The Pending mark on an external review's comment not yet posted.
pub(crate) fn pending_mark(state: &State, comment: &Comment) -> Option<AnyElement> {
    let row = state.review.as_deref().and_then(|n| state.review_row(n))?;
    let waiting =
        row.external() && comment.posted.is_none() && !comment.resolved && !comment.suggested && !comment.note;
    if comment.posted.is_some() {
        return Some(
            div()
                .id(SharedString::from(format!("posted-{}", comment.id)))
                .test_support()
                .aria_label("Posted to GitHub")
                .child(label("Posted", SUCCESS))
                .into_any_element(),
        );
    }
    waiting.then(|| {
        div()
            .id(SharedString::from(format!("pending-{}", comment.id)))
            .test_support()
            .aria_label("Pending")
            .child(pending("Pending"))
            .into_any_element()
    })
}
