//! Agent sessions in the pull request view: a chip on each thing an agent
//! session did, a Sessions box in the sidebar, and the card a chip opens,
//! with the session's id to copy so the person can resume it.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::primer::*;
use super::{Send, ago, ink, octicon, tint};
use crate::api::{Detail, Meta, Session, short_id};
use crate::model::{Action, State};

/// The session's colour, the same wherever it shows: one of a few, picked
/// by its id.
pub(crate) fn hue(id: &str) -> u32 {
    const HUES: [u32; 5] = [DONE, ACCENT, 0x3FB9B0, ATTENTION, 0xDB61A2];
    let sum = id.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    HUES[(sum as usize) % HUES.len()]
}

/// A chip naming the agent session that did something. A click opens the
/// session's card. Nothing when no session was given.
pub(crate) fn chip(key: impl Into<SharedString>, meta: Option<&Meta>, send: &Send) -> Option<AnyElement> {
    let id = meta?.id()?.to_string();
    let color = hue(&id);
    Some(
        div()
            .id(key.into())
            .test_support()
            .role(Role::Button)
            .aria_label(format!("Agent session {id}"))
            .flex_none()
            .h(px(22.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded_full()
            .border_1()
            .border_color(tint(color, 0.5))
            .bg(tint(color, 0.12))
            .text_size(px(12.))
            .font_family(kb_app::theme::mono())
            .text_color(ink(FG))
            .cursor_pointer()
            .hover(|s| s.bg(tint(color, 0.24)))
            .on_click(send(Action::ShowSession(Some(id.clone()))))
            .child(octicon("cpu", color).size(px(12.)))
            .child(short_id(&id))
            .into_any_element(),
    )
}

/// Whether something with these tags was done in the session shown.
pub(crate) fn shown(filter: Option<&str>, meta: Option<&Meta>) -> bool {
    match filter {
        None => true,
        Some(id) => meta.and_then(Meta::id) == Some(id),
    }
}

/// A button on the card or in the Sessions box: an icon and a word.
fn action(id: impl Into<SharedString>, icon: &'static str, text: &str, on_click: super::OnClick) -> impl IntoElement {
    div()
        .id(id.into())
        .test_support()
        .role(Role::Button)
        .aria_label(text.to_string())
        .h(px(30.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(6.))
        .border_1()
        .border_color(ink(BORDER))
        .bg(ink(CONTROL))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(|s| s.bg(ink(CONTROL_HOVER)))
        .on_click(on_click)
        .child(octicon(icon, FG_MUTED))
        .child(text.to_string())
}

/// Copies text and says so.
fn copy(send: &Send, text: &str, notice: &str) -> super::OnClick {
    send(Action::Copy {
        text: text.to_string(),
        notice: notice.to_string(),
    })
}

/// The Sessions box in the sidebar: one row per session that worked on the
/// review, each with its id to copy.
pub(crate) fn sidebar_box(detail: &Detail, send: &Send) -> AnyElement {
    let hint = div()
        .text_size(px(12.))
        .text_color(ink(FG_MUTED))
        .child("Agents add these with --meta, RB_AGENT_SESSION or the MCP meta field.");
    if detail.sessions.is_empty() {
        return div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().text_size(px(12.)).text_color(ink(FG_MUTED)).child("None yet"))
            .child(hint)
            .into_any_element();
    }
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .children(detail.sessions.iter().enumerate().map(|(i, s)| row(i, s, send)))
        .child(hint)
        .into_any_element()
}

fn row(i: usize, s: &Session, send: &Send) -> impl IntoElement {
    let color = hue(&s.id);
    let about = s.about();
    div()
        .id(SharedString::from(format!("session-{i}")))
        .test_support()
        .role(Role::Button)
        .aria_label(format!("Agent session {}", s.id))
        .p(px(8.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .rounded(px(6.))
        .border_1()
        .border_color(ink(BORDER))
        .text_size(px(12.))
        .cursor_pointer()
        .hover(|d| d.border_color(tint(color, 0.8)))
        .on_click(send(Action::ShowSession(Some(s.id.clone()))))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().size(px(8.)).rounded_full().bg(ink(color)))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(s.agent.clone()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(ink(FG_MUTED))
                        .child(about),
                ),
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
                        .font_family(kb_app::theme::mono())
                        .text_color(ink(FG_MUTED))
                        .child(s.short.clone()),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("copy-session-{i}")))
                        .test_support()
                        .role(Role::Button)
                        .aria_label(format!("Copy session id {}", s.id))
                        .p(px(2.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|d| d.bg(ink(CONTROL_HOVER)))
                        .on_click(copy(send, &s.id, "Copied the session id."))
                        .child(octicon("copy", FG_MUTED)),
                ),
        )
        .child(div().text_color(ink(FG_MUTED)).child(format!(
            "{}{}",
            s.summary(),
            s.last_seen.map(|at| format!(" · {}", ago(at))).unwrap_or_default()
        )))
}

/// The banner over the conversation while it shows one session.
pub(crate) fn filter_banner(state: &State, send: &Send) -> Option<AnyElement> {
    let id = state.session_filter.clone()?;
    Some(
        div()
            .id("session-filter")
            .test_support()
            .mb(px(16.))
            .px(px(16.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(tint(hue(&id), 0.6))
            .bg(tint(hue(&id), 0.08))
            .text_size(px(13.))
            .child(octicon("filter", FG_MUTED))
            .child(
                div()
                    .flex_1()
                    .child(format!("Showing only what session {} did", short_id(&id))),
            )
            .child(action(
                "session-filter-clear",
                "x",
                "Show everything",
                send(Action::FilterSession(None)),
            ))
            .into_any_element(),
    )
}

/// The card a chip opens: everything the session said about itself, what
/// it did here, and its id to copy.
pub(crate) fn card(state: &State, send: &Send) -> Option<AnyElement> {
    let id = state.session_card.clone()?;
    let detail = state.detail()?;
    let session = detail.session(&id).cloned().unwrap_or_else(|| Session {
        id: id.clone(),
        short: short_id(&id),
        ..Session::default()
    });
    let meta = &session.meta;
    let color = hue(&id);
    let title = match meta.tool.as_deref() {
        Some(tool) => format!(
            "{} session",
            tool.split_whitespace()
                .take_while(|w| !w.starts_with(|c: char| c.is_ascii_digit()))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        None => "Agent session".to_string(),
    };
    let mut seen = format!("as \u{201c}{}\u{201d}", session.agent);
    if let Some(first) = session.first_seen {
        seen.push_str(&format!(" · first seen {}", ago(first)));
    }
    if let Some(last) = session.last_seen.filter(|l| Some(*l) != session.first_seen) {
        seen.push_str(&format!(" · last {}", ago(last)));
    }
    let mut fields: Vec<(&str, String)> = vec![("Session", id.clone())];
    for (name, value) in [
        ("Tool", &meta.tool),
        ("Model", &meta.model),
        ("Folder", &meta.cwd),
        ("Branch", &meta.branch),
        ("Link", &meta.link),
        ("Resume", &meta.resume),
    ] {
        if let Some(v) = value {
            fields.push((name, v.clone()));
        }
    }
    if !meta.extra.is_empty() {
        fields.push((
            "Extra",
            meta.extra
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(", "),
        ));
    }
    let mut did: Vec<(&'static str, String)> = Vec::new();
    if session.opened {
        did.push(("git-pull-request", format!("Opened #{}", detail.review.number)));
    }
    if !session.commits.is_empty() {
        let shas: Vec<String> = session.commits.iter().map(|c| c.chars().take(7).collect()).collect();
        did.push((
            "git-commit",
            format!(
                "Pushed {}: {}",
                crate::model::plural(session.commits.len(), "commit"),
                shas.join(", ")
            ),
        ));
    }
    let talk: Vec<String> = [
        (session.comments, "comment", "comments"),
        (session.replies, "reply", "replies"),
        (session.resolved, "resolve", "resolves"),
    ]
    .into_iter()
    .filter(|(n, _, _)| *n > 0)
    .map(|(n, one, many)| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    })
    .collect();
    if !talk.is_empty() {
        did.push(("comment", talk.join(", ")));
    }
    let link = meta
        .link
        .clone()
        .filter(|l| l.starts_with("https://") || l.starts_with("http://"));
    let card = div()
        .id("session-card")
        .test_support()
        .role(Role::Dialog)
        .aria_label(format!("Agent session {id}"))
        .occlude()
        .w(px(560.))
        .max_w_full()
        .rounded(px(12.))
        .border_1()
        .border_color(ink(BORDER))
        .bg(ink(BG_MUTED))
        .shadow_lg()
        .text_size(px(13.))
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            div()
                .p(px(16.))
                .flex()
                .items_start()
                .gap(px(12.))
                .child(
                    div()
                        .size(px(36.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(8.))
                        .bg(tint(color, 0.18))
                        .child(octicon("cpu", color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(div().text_size(px(12.)).text_color(ink(FG_MUTED)).child(seen)),
                )
                .child(
                    div()
                        .id("session-card-close")
                        .test_support()
                        .role(Role::Button)
                        .aria_label("Close")
                        .p(px(4.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(ink(CONTROL_HOVER)))
                        .on_click(send(Action::ShowSession(None)))
                        .child(octicon("x", FG_MUTED)),
                ),
        )
        .child(
            div()
                .px(px(16.))
                .pb(px(12.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(fields.into_iter().map(|(name, value)| {
                    let session = name == "Session";
                    div()
                        .flex()
                        .items_start()
                        .gap(px(12.))
                        .child(div().w(px(80.)).flex_none().text_color(ink(FG_MUTED)).child(name))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(kb_app::theme::mono())
                                .text_size(px(12.))
                                .text_color(ink(if name == "Link" { ACCENT } else { FG }))
                                .child(value.clone()),
                        )
                        .when(session, |d| {
                            d.child(
                                div()
                                    .id("session-card-copy-icon")
                                    .test_support()
                                    .role(Role::Button)
                                    .aria_label("Copy session id")
                                    .p(px(2.))
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(ink(CONTROL_HOVER)))
                                    .on_click(copy(send, &value, "Copied the session id."))
                                    .child(octicon("copy", FG_MUTED)),
                            )
                        })
                })),
        )
        .when(!did.is_empty(), |d| {
            d.child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .border_t_1()
                    .border_color(ink(BORDER))
                    .child(div().text_color(ink(FG_MUTED)).child("In this review"))
                    .children(did.into_iter().map(|(icon, text)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(octicon(icon, FG_MUTED))
                            .child(text)
                    })),
            )
        })
        .child(
            div()
                .p(px(12.))
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .border_t_1()
                .border_color(ink(BORDER))
                .child(action(
                    "session-copy-id",
                    "copy",
                    "Copy id",
                    copy(send, &id, "Copied the session id."),
                ))
                .when_some(meta.resume.clone(), |d, resume| {
                    d.child(action(
                        "session-copy-resume",
                        "copy",
                        "Copy resume command",
                        copy(send, &resume, "Copied the command that resumes the session."),
                    ))
                })
                .child(action(
                    "session-copy-json",
                    "copy",
                    "Copy as JSON",
                    copy(send, &session.json(), "Copied the session as JSON."),
                ))
                .child(action(
                    "session-filter-button",
                    "filter",
                    "Show only this session",
                    send(Action::FilterSession(Some(id.clone()))),
                ))
                .when_some(link, |d, link| {
                    d.child(action(
                        "session-open",
                        "link",
                        "Open session",
                        Box::new(move |_, _, cx: &mut App| cx.open_url(&link)),
                    ))
                }),
        );
    Some(
        div()
            .id("session-card-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.))
            .bg(tint(0x010409, 0.6))
            .on_click(send(Action::ShowSession(None)))
            .child(card)
            .into_any_element(),
    )
}
