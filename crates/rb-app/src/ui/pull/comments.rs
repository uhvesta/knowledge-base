//! The comments view: every conversation in the reviews the list's filter
//! keeps, grouped by review, each with its whole diff hunk. Reviews and
//! conversations fold, a hunk shows more lines above and below, and the
//! order of the reviews can come from the address.

use super::lists::{pending, stack_pill, tag_chip};
use super::*;
use crate::api::{CommentsPage, CommentsReview, Conversation, Hunk};
use gpui_kit::component::input::Textarea;

/// Reviews and Comments, side by side above the search bar.
pub(crate) fn switch(state: &State, send: &Send) -> impl IntoElement {
    let on_comments = state.view == View::Comments;
    let reviews = match &state.reviews {
        Some(Ok(_)) => state.pulls_shown().len(),
        _ => 0,
    };
    let comments = match &state.comments {
        Some(Ok(page)) => Some(page.reviews.iter().map(|r| r.conversations.len()).sum::<usize>()),
        _ => None,
    };
    let half = |id: &'static str, icon: &'static str, text: &'static str, n: Option<usize>, on: bool, left: bool| {
        div()
            .id(id)
            .test_support()
            .role(Role::Tab)
            .aria_label(text)
            .h_full()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(6.))
            .when(!left, |d| d.border_l_1().border_color(ink(BORDER)))
            .when(on, |d| d.bg(ink(CONTROL)).font_weight(FontWeight::SEMIBOLD))
            .cursor_pointer()
            .hover(|s| s.bg(ink(CONTROL_HOVER)))
            .on_click(send(Action::ShowComments(!left)))
            .child(octicon(icon, FG_MUTED))
            .child(text)
            .when_some(n, |d, n| d.child(counter(n)))
    };
    div()
        .flex_none()
        .h(px(32.))
        .flex()
        .rounded(px(6.))
        .border_1()
        .border_color(ink(BORDER))
        .overflow_hidden()
        .child(half(
            "show-reviews",
            "git-pull-request",
            "Reviews",
            (!on_comments).then_some(reviews),
            !on_comments,
            true,
        ))
        .child(half(
            "show-comments",
            "comment-discussion",
            "Comments",
            comments.filter(|_| on_comments),
            on_comments,
            false,
        ))
}

/// The line that says the order came from the address, and what it
/// skipped.
pub(crate) fn order_note(placed: &[u64], skipped: &[u64], unread: usize, send: &Send) -> impl IntoElement + use<> {
    let numbers = |list: &[u64]| list.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ");
    let mut text = if placed.is_empty() {
        "The order in the link names none of these reviews, so they're in the usual order.".to_string()
    } else {
        format!("In the order from the link: {}.", numbers(placed))
    };
    if !skipped.is_empty() {
        text.push_str(&format!(
            " Skipped {}: {} in this list.",
            numbers(skipped),
            if skipped.len() == 1 { "it isn't" } else { "they aren't" }
        ));
    }
    if unread > 0 {
        text.push_str(&format!(
            " {} in it weren't review numbers.",
            crate::model::plural(unread, "word")
        ));
    }
    div()
        .id("order-note")
        .test_support()
        .aria_label(text.clone())
        .px(px(14.))
        .py(px(8.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(6.))
        .border_1()
        .border_color(ink(BORDER))
        .bg(tint(0x388BFD, 0.08))
        .text_size(px(13.))
        .child(octicon("sort-desc", ACCENT))
        .child(div().flex_1().min_w_0().child(text))
        .child(
            div()
                .id("usual-order")
                .test_support()
                .role(Role::Button)
                .aria_label("Use the usual order")
                .text_color(ink(ACCENT))
                .cursor_pointer()
                .hover(|s| s.underline())
                .on_click(send(Action::UsualOrder))
                .child("Use the usual order"),
        )
}

/// The page under the search bar.
pub(crate) fn body(workbench: &Workbench, state: &State, send: &Send) -> AnyElement {
    let page = match &state.comments {
        Some(Ok(page)) => page,
        Some(Err(e)) => {
            return div()
                .p(px(24.))
                .text_color(ink(FG_MUTED))
                .child(e.clone())
                .into_any_element();
        }
        None => {
            return div()
                .p(px(24.))
                .text_color(ink(FG_MUTED))
                .child("Loading…")
                .into_any_element();
        }
    };
    let filter = state.pulls_filter();
    let resolved = rb_query::Conversations::parse(&filter).resolved();
    let place = |id: &'static str, icon: Option<&'static str>, n: usize, what: &'static str, on: bool, to: String| {
        div()
            .id(id)
            .test_support()
            .role(Role::Button)
            .aria_label(format!("{n} {what}"))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_color(ink(if on { FG } else { FG_MUTED }))
            .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
            .cursor_pointer()
            .hover(|s| s.text_color(ink(FG)))
            .on_click(send(Action::PullsQuery(to)))
            .when_some(icon, |d, icon| d.child(octicon(icon, if on { FG } else { FG_MUTED })))
            .when(icon.is_none(), |d| d.child(pending(n.to_string())))
            .child(if icon.is_some() {
                format!("{n} {what}")
            } else {
                what.to_string()
            })
    };
    let pending_on = filter.split_whitespace().any(|w| w.eq_ignore_ascii_case("is:pending"));
    let with_pending = if pending_on {
        filter
            .split_whitespace()
            .filter(|w| !w.eq_ignore_ascii_case("is:pending"))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        format!("{filter} is:pending")
    };
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(18.))
                .child(place(
                    "show-unresolved",
                    Some("comment-discussion"),
                    page.counts.unresolved,
                    "Unresolved",
                    resolved == Some(false),
                    rb_query::Conversations::with_resolved(&filter, Some(false)),
                ))
                .child(place(
                    "show-pending",
                    None,
                    page.counts.pending,
                    "Pending",
                    pending_on,
                    with_pending,
                ))
                .child(place(
                    "show-resolved",
                    Some("check"),
                    page.counts.resolved,
                    "Resolved",
                    resolved == Some(true),
                    rb_query::Conversations::with_resolved(&filter, Some(true)),
                ))
                .child(div().flex_1())
                .child(small_button("expand-all", "Expand all", send(Action::FoldAll(true))))
                .child(small_button(
                    "collapse-all",
                    "Collapse all",
                    send(Action::FoldAll(false)),
                )),
        )
        .when(page.order.asked, |d| {
            let placed: Vec<u64> = page.reviews.iter().take(page.order.placed).map(|r| r.number).collect();
            d.child(order_note(&placed, &page.order.skipped, page.order.unread, send))
        })
        .when(page.reviews.is_empty(), |d| {
            d.child(
                div()
                    .id("comments-empty")
                    .test_support()
                    .py(px(48.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(ink(BORDER))
                    .child(octicon("comment-discussion", FG_MUTED).size(px(24.)))
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("No conversations here"),
                    )
                    .child(
                        div()
                            .text_color(ink(FG_MUTED))
                            .child("Nothing in these reviews matches. Try is:resolved, or fewer words."),
                    ),
            )
        })
        .children(page.reviews.iter().map(|r| cluster(workbench, state, page, r, send)))
        .into_any_element()
}

/// One review: its header, and its conversations unless it's folded.
fn cluster(
    workbench: &Workbench,
    state: &State,
    page: &CommentsPage,
    r: &CommentsReview,
    send: &Send,
) -> impl IntoElement {
    let _ = page;
    let n = r.number;
    let open = !state.comments_folded.contains(&n);
    let title = r.title.clone().unwrap_or_else(|| r.name.clone());
    let count = r.conversations.len();
    let pending_count = r.conversations.iter().filter(|c| c.pending).count();
    let posted = r.conversations.iter().filter(|c| c.comment.posted.is_some()).count();
    let self_reviews = r.conversations.iter().filter(|c| c.comment.suggested).count();
    div()
        .id(SharedString::from(format!("comments-review-{n}")))
        .test_support()
        .role(Role::Group)
        .aria_label(title.clone())
        .rounded(px(6.))
        .border_1()
        .border_color(ink(BORDER))
        .overflow_hidden()
        .child(
            div()
                .id(SharedString::from(format!("comments-review-head-{n}")))
                .test_support()
                .role(Role::Button)
                .aria_label(if open {
                    format!("Fold {title}")
                } else {
                    format!("Open {title}")
                })
                .px(px(14.))
                .py(px(10.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .bg(ink(BG_MUTED))
                .when(open, |d| d.border_b_1().border_color(ink(BORDER)))
                .cursor_pointer()
                .on_click(send(Action::FoldReview(n)))
                .child(octicon(if open { "chevron-down" } else { "chevron-right" }, FG_MUTED))
                .child(octicon("git-pull-request", SUCCESS))
                .child(div().text_color(ink(FG_MUTED)).child(r.slug.clone()))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_color(ink(FG_MUTED)).child(format!("#{n}")))
                .when_some(r.stack.as_ref(), |d, s| d.child(stack_pill(s)))
                .when(r.kind == "self", |d| d.child(label("self", 0x8B949E)))
                .children(
                    r.tags
                        .iter()
                        .enumerate()
                        .map(|(i, t)| tag_chip(format!("comments-{n}-tag-{i}"), &t.key, &t.value, t.meta.is_some())),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(ink(FG_MUTED))
                        .child(crate::model::plural(count, "conversation")),
                )
                .when(pending_count > 0, |d| {
                    d.child(pending(format!("{pending_count} pending")))
                })
                .when(posted > 0, |d| d.child(label(format!("{posted} posted"), SUCCESS)))
                .when(self_reviews > 0, |d| {
                    d.child(label(format!("{self_reviews} self-review"), ATTENTION))
                })
                .child(
                    div()
                        .id(SharedString::from(format!("comments-open-{n}")))
                        .test_support()
                        .role(Role::Link)
                        .aria_label("Open review")
                        .text_size(px(12.))
                        .text_color(ink(ACCENT))
                        .hover(|s| s.underline())
                        .on_click(send(Action::OpenPull(r.name.clone())))
                        .child("Open review"),
                ),
        )
        .when(open, |d| {
            d.pb(px(12.))
                .children(r.conversations.iter().map(|c| thread(workbench, state, r, c, send)))
        })
}

/// One conversation: its file and place, then its hunk, its messages and
/// what you can do, unless it's folded to one line.
fn thread(workbench: &Workbench, state: &State, r: &CommentsReview, c: &Conversation, send: &Send) -> impl IntoElement {
    let n = r.number;
    let comment = &c.comment;
    let id = comment.id;
    let open = !state.threads_folded.contains(&(n, id));
    let more = state.more_lines.get(&(n, id));
    let hunk: &Hunk = more.and_then(|m| m.2.as_ref()).unwrap_or(&c.hunk);
    let mark = if comment.resolved {
        Some(label("Resolved", 0x8B949E).into_any_element())
    } else if comment.suggested {
        Some(label("Self-review", ATTENTION).into_any_element())
    } else if c.pending {
        Some(pending("Pending").into_any_element())
    } else if comment.posted.is_some() {
        Some(label("Posted", SUCCESS).into_any_element())
    } else {
        None
    };
    let first: String = comment.body.lines().next().unwrap_or("").chars().take(90).collect();
    let lang = language(&comment.path);
    let replying = state.reply_in.as_ref().filter(|(rn, rid, _)| *rn == n && *rid == id);
    let mut messages = vec![(
        comment.author.clone(),
        comment.body.clone(),
        comment.at,
        comment.meta.clone(),
    )];
    messages.extend(
        comment
            .replies
            .iter()
            .map(|a| (a.author.clone(), a.body.clone(), a.at, a.meta.clone())),
    );
    div()
        .id(SharedString::from(format!("conversation-{n}-{id}")))
        .test_support()
        .role(Role::Group)
        .aria_label(format!("Comment on {} line {}", comment.path, comment.line))
        .mx(px(14.))
        .mt(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(ink(BORDER))
        .bg(ink(BG))
        .overflow_hidden()
        .child(
            div()
                .id(SharedString::from(format!("conversation-head-{n}-{id}")))
                .test_support()
                .role(Role::Button)
                .aria_label(if open { "Fold" } else { "Open" })
                .h(px(38.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .bg(ink(BG_MUTED))
                .when(open, |d| d.border_b_1().border_color(ink(BORDER)))
                .cursor_pointer()
                .on_click(send(Action::FoldThread(n, id)))
                .child(octicon(if open { "chevron-down" } else { "chevron-right" }, FG_MUTED))
                .child(
                    div()
                        .font_family(kb_app::theme::mono())
                        .text_size(px(12.))
                        .child(comment.path.clone()),
                )
                .child(
                    div()
                        .font_family(kb_app::theme::mono())
                        .text_size(px(12.))
                        .text_color(ink(FG_MUTED))
                        .child(format!("line {}", comment.line)),
                )
                .when(comment.outdated, |d| d.child(label("Outdated", ATTENTION)))
                .when(!open, |d| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(12.))
                            .text_color(ink(FG_MUTED))
                            .child(format!("{}: {first}", comment.author)),
                    )
                })
                .when(open, |d| d.child(div().flex_1()))
                .children(mark),
        )
        .when(open, |d| {
            d.child(hunk_lines(n, id, hunk, &lang, send))
                .children(messages.into_iter().enumerate().map(|(i, (author, body, at, meta))| {
                    div()
                        .px(px(14.))
                        .py(px(10.))
                        .flex()
                        .gap(px(10.))
                        .when(i > 0, |d| d.border_t_1().border_color(ink(BORDER_MUTED)))
                        .child(markdown::avatar(&author, 24.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(div().font_weight(FontWeight::SEMIBOLD).child(author.clone()))
                                        .child(div().text_size(px(12.)).text_color(ink(FG_MUTED)).child(ago(at)))
                                        .when(is_agent(&author) || meta.is_some(), |d| d.child(role("agent")))
                                        .children(sessions::chip(
                                            format!("conversation-chip-{n}-{id}-{i}"),
                                            meta.as_ref(),
                                            send,
                                        )),
                                )
                                .child(github_markdown(&body)),
                        )
                }))
                .child(match replying {
                    Some(_) => div()
                        .px(px(14.))
                        .pb(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_h(px(72.))
                                .p(px(8.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(ink(ACCENT))
                                .bg(ink(BG_INSET))
                                .child(
                                    Textarea::new(&workbench.reply_in_input)
                                        .min_h(px(56.))
                                        .max_h(px(200.))
                                        .appearance(false),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(small_button(
                                    format!("reply-cancel-{n}-{id}"),
                                    "Cancel",
                                    send(Action::ReplyIn(None)),
                                ))
                                .child(
                                    primary(format!("reply-send-{n}-{id}"), "Reply", None, send(Action::SendReplyIn))
                                        .h(px(28.))
                                        .px(px(10.))
                                        .text_size(px(12.)),
                                ),
                        )
                        .into_any_element(),
                    None => div()
                        .pl(px(48.))
                        .pr(px(14.))
                        .pb(px(12.))
                        .flex()
                        .gap(px(8.))
                        .child(small_button(
                            format!("reply-{n}-{id}"),
                            "Reply",
                            send(Action::ReplyIn(Some((n, id)))),
                        ))
                        .child(small_button(
                            format!("resolve-{n}-{id}"),
                            if comment.resolved {
                                "Unresolve"
                            } else {
                                "Resolve conversation"
                            },
                            send(Action::ResolveIn(n, id, !comment.resolved)),
                        ))
                        .child(small_button(
                            format!("view-in-files-{n}-{id}"),
                            "View in Files changed",
                            send(Action::Navigate(crate::model::Route {
                                view: View::Files,
                                number: Some(n),
                                file: Some(comment.path.clone()),
                                line: Some(comment.line),
                                repo: Some(r.slug.clone()).filter(|s| !s.is_empty()),
                                query: None,
                                order: None,
                            })),
                        ))
                        .into_any_element(),
                })
        })
}

/// A hunk's lines, with GitHub's rows to show more above and below.
fn hunk_lines(n: u64, id: u64, hunk: &Hunk, lang: &str, send: &Send) -> impl IntoElement {
    let expander = |up: bool, count: u32| {
        div()
            .id(SharedString::from(format!(
                "more-{}-{n}-{id}",
                if up { "above" } else { "below" }
            )))
            .test_support()
            .role(Role::Button)
            .aria_label(if up {
                "Show more lines above"
            } else {
                "Show more lines below"
            })
            .h(px(28.))
            .flex()
            .items_center()
            .bg(tint(0x388BFD, 0.1))
            .text_color(ink(FG_MUTED))
            .cursor_pointer()
            .hover(|s| s.bg(tint(0x388BFD, 0.2)))
            .on_click(send(Action::MoreLines(n, id, up)))
            .child(
                div()
                    .w(px(104.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(tint(0x388BFD, 0.2))
                    .child(octicon(if up { "chevron-up" } else { "chevron-down" }, FG_MUTED)),
            )
            .child(div().pl(px(10.)).child(format!(
                "Show {} {}",
                crate::model::plural(count.min(20) as usize, "line"),
                if up { "above" } else { "below" }
            )))
    };
    let lines: Vec<DiffLine> = std::iter::once(DiffLine {
        kind: LineKind::Hunk,
        old: None,
        new: None,
        text: hunk.header.clone(),
    })
    .filter(|_| hunk.in_diff)
    .chain(hunk.lines.iter().map(|l| DiffLine {
        kind: match l.kind.as_str() {
            "+" => LineKind::Added,
            "-" => LineKind::Removed,
            _ => LineKind::Same,
        },
        old: l.old,
        new: l.new,
        text: l.text.clone(),
    }))
    .collect();
    let (header, body) = lines.split_at(usize::from(hunk.in_diff));
    div()
        .font_family(kb_app::theme::mono())
        .text_size(px(12.))
        .line_height(px(20.))
        .border_b_1()
        .border_color(ink(BORDER))
        .children(header.iter().map(|l| diff_line(l, lang)))
        .when(hunk.above > 0, |d| d.child(expander(true, hunk.above)))
        .children(body.iter().map(|l| diff_line(l, lang)))
        .when(hunk.below > 0, |d| d.child(expander(false, hunk.below)))
}
