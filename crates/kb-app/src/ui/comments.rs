//! The comments panel: a note's threads, each on a passage of its text,
//! with replies, resolving, and a field for a new comment on the text
//! selected in the note.

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_core::{Comment, Thread, ThreadState};

use super::Workspace;
use super::note::{Hue, thread_hues};
use crate::assets::icon;
use crate::backend::{Detail, actor_name};
use crate::format;
use crate::markdown::{self, Block};
use crate::model::{Action, State};
use crate::theme::*;

/// The panel's width, the inspector's place beside the note.
pub const WIDTH: f32 = 340.;

/// How much of a thread's quote its card shows.
const QUOTE: usize = 48;

/// A resolved thread's colour, where an open one has a hue.
const RESOLVED_LINE: u32 = 0xC7C7CC;

const RESOLVE: u32 = 0x1F8A3E;

pub fn view(
    state: &State,
    detail: &Detail,
    comment_input: Option<&Entity<InputState>>,
    reply: Option<(&str, &Entity<InputState>)>,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    // Beside a diff, the panel lists the threads on that diff.
    let review = state
        .review
        .as_ref()
        .filter(|r| state.route == crate::model::Route::Diff && r.note == detail.view.note.id);
    let on_diff: Vec<Thread>;
    let threads: &[Thread] = match review {
        Some(review) => {
            on_diff = super::review::threads(&detail.threads, review)
                .into_iter()
                .cloned()
                .collect();
            &on_diff
        }
        None => &detail.threads,
    };
    let open = threads.iter().filter(|t| t.state != ThreadState::Resolved).count();
    let resolved = threads.len() - open;
    let view = &state.comments;
    let me = state.library.as_ref().map(|l| actor_name(&l.actor)).unwrap_or_default();
    let hues = thread_hues(&detail.threads);
    // Which file a code thread is in, by the name the inspector shows. On
    // the diff's own screen it goes without saying.
    let place = |code: Option<&kb_core::CodeAnchor>| -> Option<String> {
        let name = code?.attachment.as_ref()?;
        if review.is_some() {
            return None;
        }
        Some(
            detail
                .attachments
                .iter()
                .find(|f| &f.name == name)
                .map_or_else(|| name.clone(), |f| f.label()),
        )
    };
    let shown: Vec<&Thread> = threads
        .iter()
        .filter(|t| (t.state == ThreadState::Resolved) == view.resolved)
        .collect();

    let mut list: Vec<AnyElement> = Vec::new();
    if let (Some(quote), Some(input)) = (view.quote.as_ref(), comment_input)
        && !view.resolved
    {
        let place = place(view.code.as_ref());
        list.push(composer(quote, view.code.as_ref(), place, input, &me, cx).into_any_element());
    }
    for thread in &shown {
        let hue = hues.get(&thread.id).copied();
        let replying = reply.filter(|(id, _)| *id == thread.id).map(|(_, input)| input);
        list.push(
            card(
                thread,
                place(thread.code.as_ref()),
                hue,
                view.picked.as_deref() == Some(&thread.id),
                replying,
                &me,
                cx,
            )
            .into_any_element(),
        );
    }
    if shown.is_empty() && view.quote.is_none() {
        list.push(
            div()
                .id("comments-empty")
                .test_support()
                .px(px(4.))
                .py(px(8.))
                .text_size(px(12.))
                .text_color(color(MUTED))
                .child(match (view.resolved, review.is_some()) {
                    (true, false) => "No resolved comments on this note.",
                    (false, false) => "No open comments. Select text in the note to comment on it.",
                    (true, true) => "No resolved comments on this diff.",
                    (false, true) => {
                        "No comments on this diff yet. Drag down line numbers to pick lines, then press + to comment."
                    }
                })
                .into_any_element(),
        );
    }
    if !view.resolved
        && let Some(last) = threads.iter().rfind(|t| t.state == ThreadState::Resolved)
    {
        let by = last
            .comments
            .first()
            .map(|c| actor_name(&c.actor.to_string()))
            .unwrap_or_default();
        list.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(4.))
                .py(px(8.))
                .border_t_1()
                .border_color(color(PALETTE_LINE))
                .text_size(px(12.))
                .text_color(color(MUTED))
                .child(
                    svg()
                        .path(icon("check"))
                        .size(px(14.))
                        .flex_none()
                        .text_color(color(RESOLVE)),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(format!("{resolved} resolved · “{}” by {by}", clip(&last.quote, 24))),
                )
                .child(
                    div()
                        .id("show-resolved")
                        .test_support()
                        .role(Role::Button)
                        .aria_label("Show resolved comments")
                        .ml_auto()
                        .flex_none()
                        .cursor_pointer()
                        .text_color(color(LINK))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ShowResolved(true), cx)))
                        .child("Show"),
                )
                .into_any_element(),
        );
    }

    div()
        .id("comments")
        .test_support()
        .aria_label("Comments")
        .w(px(WIDTH))
        .flex_none()
        .flex()
        .flex_col()
        .border_l_1()
        .border_color(color(HAIRLINE))
        .bg(color(INSPECTOR))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(16.))
                .pt(px(14.))
                .pb(px(10.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(14.))
                        .child("Comments"),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .flex()
                        .p(px(2.))
                        .rounded(px(7.))
                        .bg(color(SEGMENTED))
                        .text_size(px(12.))
                        .child(segment(
                            "comments-open",
                            format!("Open {open}"),
                            !view.resolved,
                            cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ShowResolved(false), cx)),
                        ))
                        .child(segment(
                            "comments-resolved",
                            format!("Resolved {resolved}"),
                            view.resolved,
                            cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ShowResolved(true), cx)),
                        )),
                ),
        )
        .child(
            div()
                .id("comments-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(12.))
                .pb(px(12.))
                .flex()
                .flex_col()
                .gap(px(10.))
                // Each card keeps its height, so a long list scrolls rather
                // than squeezing the cards into each other.
                .children(list.into_iter().map(|item| div().flex_none().child(item))),
        )
        .child(
            div()
                .px(px(16.))
                .py(px(12.))
                .border_t_1()
                .border_color(color(HAIRLINE))
                .text_size(px(11.))
                .line_height(relative(1.5))
                .text_color(color(MUTED))
                .child(footnote()),
        )
}

/// Where comments live, with the command agents use set in code, as one
/// run of text so it wraps like a sentence.
fn footnote() -> StyledText {
    let before = "Comments are kept with the note and versioned in git. Agents read them with ";
    let command = "kb comments list";
    let run = |len, family: &'static str, text| TextRun {
        len,
        font: font(family),
        color: color(text).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    StyledText::new(format!("{before}{command}.")).with_runs(vec![
        run(before.len(), sans(), MUTED),
        run(command.len(), mono(), TEXT),
        run(1, sans(), MUTED),
    ])
}

/// One half of a two-way switch.
pub(super) fn segment(
    id: &'static str,
    label: String,
    on: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Tab)
        .aria_label(label.clone())
        .aria_selected(on)
        .px(px(9.))
        .py(px(2.))
        .rounded(px(5.))
        .cursor_pointer()
        .when(on, |d| {
            d.bg(color(WHITE))
                .font_weight(FontWeight::MEDIUM)
                .shadow(vec![BoxShadow {
                    color: hsla(0., 0., 0., 0.12),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(2.),
                    spread_radius: px(0.),
                    inset: false,
                }])
        })
        .on_click(on_click)
        .child(label)
}

/// A new comment on the passage selected in the note, or on lines of a
/// diff.
fn composer(
    quote: &str,
    code: Option<&kb_core::CodeAnchor>,
    place: Option<String>,
    input: &Entity<InputState>,
    me: &str,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let post = input.clone();
    div()
        .id("new-comment")
        .test_support()
        .aria_label(quote.to_string())
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(12.))
        .rounded(px(9.))
        .bg(color(WHITE))
        .border_1()
        .border_color(color(ACCENT))
        .map(|d| match code {
            Some(code) => d.child(code_quote(code, place, quote)),
            None => d.child(quote_line(quote)),
        })
        .child(
            div().flex().items_center().gap(px(8.)).child(avatar(me, true)).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(input).id("comment-input").aria_label("Comment")),
            ),
        )
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(button(
                    "post-comment",
                    "Comment",
                    Style::Primary,
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let body = post.read(cx).value().to_string();
                        this.post_comment(body, window, cx);
                    }),
                ))
                .child(button(
                    "cancel-comment",
                    "Cancel",
                    Style::Plain,
                    cx.listener(|this, _: &ClickEvent, window, cx| this.cancel_comment(window, cx)),
                )),
        )
}

fn card(
    thread: &Thread,
    place: Option<String>,
    hue: Option<Hue>,
    picked: bool,
    replying: Option<&Entity<InputState>>,
    me: &str,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let id = thread.id.clone();
    let line = hue.map_or(RESOLVED_LINE, |h| h.line);
    let mut comments = thread.comments.iter();
    let first = comments.next();
    let replies: Vec<&Comment> = comments.collect();
    let pick = id.clone();
    let first = first.map(|c| entry(&id, 0, c, cx).into_any_element());
    let replies: Vec<AnyElement> = replies
        .iter()
        .enumerate()
        .map(|(n, c)| entry(&id, n + 1, c, cx).into_any_element())
        .collect();
    div()
        .id(SharedString::from(format!("thread-{id}")))
        .test_support()
        .role(Role::Group)
        .aria_label(thread.quote.clone())
        .aria_selected(picked)
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(12.))
        .rounded(px(9.))
        .bg(color(WHITE))
        .relative()
        .overflow_hidden()
        .pl(px(14.))
        .border_1()
        .border_color(color(HAIRLINE))
        .when(picked, |d| {
            d.shadow(vec![BoxShadow {
                color: color(ON_SELECTION).into(),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: false,
            }])
        })
        .cursor_pointer()
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.send(Action::PickThread(Some(pick.clone())), cx)))
        // The thread's colour, as a strip down its left edge.
        .child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(color(line)))
        .map(|d| match &thread.code {
            Some(code) => d.child(code_quote(code, place, &thread.quote)),
            None => d.child(quote_line(&thread.quote)),
        })
        .when(thread.state == ThreadState::Outdated, |d| {
            d.child(
                div()
                    .text_size(px(11.))
                    .text_color(color(PENDING))
                    .child("The passage has changed since, so this no longer marks it."),
            )
        })
        .children(first)
        .when(!replies.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .pt(px(10.))
                    .border_t_1()
                    .border_color(color(PALETTE_LINE))
                    .children(replies),
            )
        })
        .child(match (replying, thread.state) {
            (Some(input), _) => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(32.))
                .px(px(10.))
                .rounded(px(7.))
                .border_1()
                .border_color(color(ACCENT))
                .shadow(vec![BoxShadow {
                    color: color(ON_SELECTION).into(),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(3.),
                    inset: false,
                }])
                .child(avatar(me, true))
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(input)
                            .id("reply-input")
                            .aria_label("Reply")
                            .appearance(false),
                    ),
                )
                .into_any_element(),
            (None, ThreadState::Resolved) => {
                let reopen = id.clone();
                div()
                    .flex()
                    .gap(px(8.))
                    .child(button(
                        format!("reopen-{id}"),
                        "Reopen",
                        Style::Plain,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.send(
                                Action::ResolveThread {
                                    thread: reopen.clone(),
                                    resolved: false,
                                },
                                cx,
                            )
                        }),
                    ))
                    .into_any_element()
            }
            (None, _) => {
                let (reply, resolve) = (id.clone(), id.clone());
                div()
                    .flex()
                    .gap(px(8.))
                    .child(button(
                        format!("reply-{id}"),
                        "Reply",
                        Style::Plain,
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.start_reply(reply.clone(), window, cx);
                        }),
                    ))
                    .child(button(
                        format!("resolve-{id}"),
                        "Resolve",
                        Style::Resolve,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.send(
                                Action::ResolveThread {
                                    thread: resolve.clone(),
                                    resolved: true,
                                },
                                cx,
                            )
                        }),
                    ))
                    .into_any_element()
            }
        })
}

/// One comment: who wrote it, when, and what it says.
fn entry(thread: &str, n: usize, comment: &Comment, cx: &mut Context<Workspace>) -> impl IntoElement {
    let actor = comment.actor.to_string();
    let name = actor_name(&actor);
    let (name, via) = match name.strip_suffix(" via cli") {
        Some(name) => (name.to_string(), true),
        None => (name, false),
    };
    let human = actor.starts_with("human:");
    let when = format::when(comment.at, &format::now());
    let meta = format!("{} · {when}", actor.replace(" via ", " · "));
    let blocks = markdown::parse(&comment.body);
    div()
        .id(SharedString::from(format!("comment-{thread}-{n}")))
        .test_support()
        .aria_label(comment.body.clone())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(avatar(&name, human))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .line_height(relative(1.25))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(name)
                                .when(via, |d| {
                                    d.child(
                                        div()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .bg(color(SEGMENTED))
                                            .text_color(color(SOFT))
                                            .text_size(px(10.))
                                            .font_family(mono())
                                            .child("via cli"),
                                    )
                                }),
                        )
                        .child(div().text_size(px(11.)).text_color(color(MUTED)).child(meta)),
                ),
        )
        .children(
            blocks
                .iter()
                .enumerate()
                .filter(|(_, b)| !matches!(b, Block::Rule))
                .map(|(i, block)| match block {
                    Block::Paragraph(spans) => div()
                        .text_size(px(13.))
                        .line_height(relative(1.45))
                        .child(super::note::inline(
                            SharedString::from(format!("comment-text-{thread}-{n}-{i}")),
                            spans,
                            cx,
                        ))
                        .into_any_element(),
                    block => super::note::block(None, false, n * 100 + i, block, &[], cx),
                }),
        )
}

/// The file and lines a thread on code is on, and the first of them.
fn code_quote(code: &kb_core::CodeAnchor, place: Option<String>, quote: &str) -> impl IntoElement {
    let first = quote.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().trim();
    let more = quote.lines().count().saturating_sub(1);
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(11.))
                .child(
                    div()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(color(SEGMENTED))
                        .font_family(mono())
                        .text_color(color(SOFT))
                        .child(code.label()),
                )
                .when_some(place, |d, name| {
                    d.child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(color(MUTED))
                            .child(format!("in {name}")),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(mono())
                        .text_size(px(11.5))
                        .text_color(color(SOFT))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(clip(first, QUOTE)),
                )
                .when(more > 0, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(color(MUTED))
                            .child(format!("+{more} more")),
                    )
                }),
        )
}

fn quote_line(quote: &str) -> impl IntoElement {
    div()
        .text_size(px(12.))
        .text_color(color(MUTED))
        .italic()
        .child(format!("“{}”", clip(quote, QUOTE)))
}

/// The first `max` characters of a quote, on one line.
fn clip(quote: &str, max: usize) -> String {
    let line = quote.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        return line;
    }
    let cut: String = line.chars().take(max).collect();
    format!("{}…", cut.trim_end())
}

fn avatar(name: &str, human: bool) -> impl IntoElement {
    let base = div().size(px(24.)).flex_none().flex().items_center().justify_center();
    if human {
        base.rounded(px(12.))
            .bg(color(ACCENT))
            .text_color(color(WHITE))
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                name.chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_default(),
            )
    } else {
        base.rounded(px(6.))
            .bg(color(SOFT))
            .child(svg().path(icon("terminal")).size(px(12.)).text_color(color(WHITE)))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Plain,
    Primary,
    Resolve,
}

fn button(
    id: impl Into<SharedString>,
    label: &'static str,
    style: Style,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id.into())
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .h(px(26.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .text_size(px(12.))
        .cursor_pointer()
        .map(|d| match style {
            Style::Plain => d
                .bg(color(WHITE))
                .border_1()
                .border_color(color(CONTROL))
                .hover(|s| s.bg(color(CHROME))),
            Style::Primary => d
                .bg(color(ACCENT))
                .text_color(color(WHITE))
                .font_weight(FontWeight::SEMIBOLD),
            Style::Resolve => d
                .bg(color(RESOLVE))
                .text_color(color(WHITE))
                .font_weight(FontWeight::SEMIBOLD),
        })
        .on_click(on_click)
        .child(label)
}

#[cfg(test)]
mod tests {
    #[test]
    fn long_quotes_are_clipped_on_one_line() {
        assert_eq!(super::clip("idle for\n3 seconds", 48), "idle for 3 seconds");
        assert_eq!(
            super::clip("idle for 3 seconds and commits all changed files together", 48),
            "idle for 3 seconds and commits all changed files…"
        );
    }
}
