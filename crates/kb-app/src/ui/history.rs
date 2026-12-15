//! A note's history: its versions on the left, what the selected one
//! changed on the right, and the buttons that undo that change or bring the
//! version back.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;
use crate::assets::icon;
use crate::backend::{Revision, actor_name};
use crate::diff::{self, Kind, Line, Pair, Row};
use crate::format::{self, plural};
use crate::markdown::Block;
use crate::model::{Action, DiffMode, History, HistoryFilter, State, event_word};
use crate::syntax::Token;
use crate::theme::*;

impl Shown {
    /// The highlighted runs of a line of the change.
    fn runs(&self, line: &Line) -> &[(std::ops::Range<usize>, Token)] {
        let lines = if line.kind == Kind::Removed {
            &self.before
        } else {
            &self.after
        };
        line.number
            .checked_sub(1)
            .and_then(|n| lines.get(n))
            .map_or(&[], Vec::as_slice)
    }
}

const LIST_WIDTH: f32 = 300.;
const LINE_HEIGHT: f32 = 21.;
const NUMBER: u32 = 0xAEAEB2;
const ADDED: u32 = 0xE6F4EA;
const ADDED_INK: u32 = 0x1F8A3E;
const REMOVED: u32 = 0xFCE9E8;
const SELECTED_ROW: u32 = 0xE5F0FB;
const SELECTED_BORDER: u32 = 0xB9D6F5;
const ROW_HOVER: u32 = 0xF5F5F7;
const AUTO_AVATAR: u32 = 0xE3E3E8;

/// The selected version's change, worked out once per version.
pub struct Shown {
    pub commit: String,
    pub rows: Rc<Vec<Row>>,
    /// The highlighted runs of each line before the version, and after it.
    pub before: Rc<crate::syntax::Lines>,
    pub after: Rc<crate::syntax::Lines>,
    /// The version's body, for the rendered view.
    pub blocks: Rc<Vec<Block>>,
}

pub fn view(state: &State, history: &History, shown: Option<&Shown>, cx: &mut Context<Workspace>) -> impl IntoElement {
    let me = state.library.as_ref().map(|l| l.actor.as_str()).unwrap_or_default();
    let title = state
        .library
        .as_ref()
        .and_then(|l| l.note(&history.note))
        .map(|n| n.summary.title.clone())
        .unwrap_or_default();
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .child(list(
            history,
            super::edits::section(&history.note, state.edits.get(&history.note), cx),
            me,
            &title,
            cx,
        ))
        .child(change(history, shown, &title, cx))
}

fn list(
    history: &History,
    edits: Option<AnyElement>,
    me: &str,
    title: &str,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let now = format::now();
    let total = history.revisions.as_ref().map_or(0, Vec::len);
    let rows: Vec<AnyElement> = history
        .visible(me)
        .map(|revision| {
            let selected = history.selected.as_ref() == Some(&revision.commit.id);
            version_row(revision, selected, me, title, &now, cx).into_any_element()
        })
        .collect();
    let empty = rows.is_empty() && history.revisions.is_some();
    div()
        .w(px(LIST_WIDTH))
        .flex_none()
        .flex()
        .flex_col()
        .border_r_1()
        .border_color(color(HAIRLINE))
        .children(edits)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(14.))
                .pt(px(14.))
                .pb(px(8.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(14.))
                        .child("Versions"),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(color(MUTED))
                        .child(plural(total, "version", "versions")),
                ),
        )
        .child(filters(history.filter, cx))
        .child(
            div()
                .id("versions")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(8.))
                .pb(px(8.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(rows)
                .when(empty, |d| {
                    d.child(
                        div()
                            .p(px(10.))
                            .text_color(color(MUTED))
                            .child("No versions match this filter."),
                    )
                }),
        )
}

fn filters(current: HistoryFilter, cx: &mut Context<Workspace>) -> impl IntoElement {
    div()
        .flex()
        .gap(px(6.))
        .px(px(14.))
        .pb(px(10.))
        .text_size(px(12.))
        .children(HistoryFilter::ALL.into_iter().map(|filter| {
            let pressed = filter == current;
            div()
                .id(SharedString::from(format!("filter-{}", filter.label().to_lowercase())))
                .test_support()
                .role(Role::Button)
                .aria_label(filter.label())
                .aria_selected(pressed)
                .px(px(10.))
                .py(px(3.))
                .rounded(px(12.))
                .cursor_pointer()
                .when(pressed, |d| {
                    d.bg(color(ACCENT))
                        .text_color(color(WHITE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .border_1()
                        .border_color(color(ACCENT))
                })
                .when(!pressed, |d| {
                    d.border_1()
                        .border_color(color(CONTROL))
                        .hover(|s| s.bg(color(ROW_HOVER)))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.send(Action::FilterHistory(filter), cx)))
                .child(filter.label())
        }))
}

/// Who made a version, as its avatar shows them.
enum Who {
    Agent,
    Person(char),
    /// Changed outside the app, with no actor recorded.
    Outside,
}

fn who(revision: &Revision) -> Who {
    match revision.commit.actor.as_deref() {
        Some(actor) if actor.starts_with("agent:") => Who::Agent,
        Some(actor) => Who::Person(actor_name(actor).chars().next().unwrap_or('?')),
        None => Who::Outside,
    }
}

fn avatar(who: Who) -> impl IntoElement {
    let base = div().size(px(22.)).flex_none().flex().items_center().justify_center();
    match who {
        Who::Agent => base
            .rounded(px(6.))
            .bg(color(SOFT))
            .child(svg().path(icon("terminal")).size(px(11.)).text_color(color(WHITE))),
        Who::Person(initial) => base
            .rounded_full()
            .bg(color(ACCENT))
            .text_color(color(WHITE))
            .text_size(px(10.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(initial.to_uppercase().to_string()),
        Who::Outside => base
            .rounded_full()
            .bg(color(AUTO_AVATAR))
            .child(svg().path(icon("clock")).size(px(12.)).text_color(color(MUTED))),
    }
}

/// Who made a version, in words.
fn author(revision: &Revision, me: &str) -> String {
    match revision.commit.actor.as_deref() {
        Some(actor) if actor == me => format!("{} · this app", actor_name(actor)),
        Some(actor) => actor_name(actor),
        None if revision.commit.author.is_empty() => "Outside the app".into(),
        None => revision.commit.author.clone(),
    }
}

/// `+12 −3`, or the kind of change when it isn't to the text.
fn size(revision: &Revision) -> String {
    let subject = &revision.commit.summary;
    if subject.starts_with("new: ") {
        return "new".into();
    }
    if let Some(word) = event_word(subject) {
        return word.into();
    }
    match (revision.added, revision.removed) {
        (0, 0) => "no change".into(),
        (added, 0) => format!("+{added}"),
        (0, removed) => format!("−{removed}"),
        (added, removed) => format!("+{added} −{removed}"),
    }
}

fn version_row(
    revision: &Revision,
    selected: bool,
    me: &str,
    title: &str,
    now: &jiff::Zoned,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let id = revision.commit.id.clone();
    let label = format::change(&revision.commit.summary, title);
    div()
        .id(SharedString::from(format!("version-{}", revision.commit.short_id)))
        .test_support()
        .role(Role::Row)
        .aria_label(label.clone())
        .aria_selected(selected)
        .flex()
        .gap(px(10.))
        .p(px(10.))
        .rounded(px(8.))
        .border_1()
        .cursor_pointer()
        .when(selected, |d| {
            d.bg(color(SELECTED_ROW)).border_color(color(SELECTED_BORDER))
        })
        .when(!selected, |d| {
            d.border_color(transparent_black()).hover(|s| s.bg(color(ROW_HOVER)))
        })
        .on_click(cx.listener(move |this, _, _, cx| this.send(Action::SelectVersion(id.clone()), cx)))
        .child(avatar(who(revision)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(color(MUTED))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(author(revision, me)),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_size(px(11.5))
                        .text_color(color(MUTED))
                        .child(format::stamp(revision.commit.at, now))
                        .child(div().font_family(mono()).child(size(revision))),
                ),
        )
}

fn change(history: &History, shown: Option<&Shown>, title: &str, cx: &mut Context<Workspace>) -> impl IntoElement {
    let revision = history.selected_revision();
    let now = format::now();
    let heading = revision.map(|r| format::change(&r.commit.summary, title));
    let me_hint = |r: &Revision| match r.commit.actor.as_deref() {
        Some(actor) => actor_name(actor),
        None => "Outside the app".into(),
    };
    let detail = revision.map(|r| {
        let compared = match history.previous() {
            Some(before) => format!("compared with {}", format::when(before.commit.at, &now)),
            None => "the first version".into(),
        };
        format!("{} · commit {} · {compared}", me_hint(r), r.commit.short_id)
    });
    let first = history.previous().is_none();
    let newest = history.is_newest();
    let body: AnyElement = match (shown, revision) {
        (Some(shown), Some(revision)) if shown.commit == revision.commit.id => match history.mode {
            DiffMode::Unified => unified(shown).into_any_element(),
            DiffMode::SideBySide => side_by_side(shown, &diff::side_by_side(&shown.rows)).into_any_element(),
            DiffMode::Rendered => rendered(&shown.blocks, cx).into_any_element(),
        },
        (_, None) if history.revisions.is_some() => message("Pick a version to see what it changed."),
        _ => message("Reading this version…"),
    };
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(12.))
                .px(px(20.))
                .py(px(14.))
                .border_b_1()
                .border_color(color(PALETTE_LINE))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .id("version-title")
                                .test_support()
                                .aria_label(heading.clone().unwrap_or_default())
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(14.))
                                .child(heading.unwrap_or_default()),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(color(MUTED))
                                .child(detail.unwrap_or_default()),
                        ),
                )
                .child(modes(history.mode, cx))
                .child(div().flex_1())
                .child(button(
                    "undo-version",
                    "Undo this change",
                    false,
                    revision.is_some() && !first,
                    Action::UndoVersion,
                    cx,
                ))
                .child(button(
                    "restore-version",
                    "Restore this version",
                    true,
                    revision.is_some() && !newest,
                    Action::RestoreVersion,
                    cx,
                )),
        )
        .child(body)
        .child(
            div()
                .px(px(20.))
                .py(px(10.))
                .border_t_1()
                .border_color(color(PALETTE_LINE))
                .bg(color(INSPECTOR))
                .text_size(px(12.))
                .text_color(color(MUTED))
                .child("Every change is a git commit. Restoring makes a new commit, so nothing is lost."),
        )
}

fn modes(current: DiffMode, cx: &mut Context<Workspace>) -> impl IntoElement {
    let option = |id: &'static str, label: &'static str, mode: DiffMode, cx: &mut Context<Workspace>| {
        let pressed = mode == current;
        div()
            .id(id)
            .test_support()
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(pressed)
            .px(px(10.))
            .py(px(3.))
            .rounded(px(5.))
            .cursor_pointer()
            .when(pressed, |d| {
                d.bg(color(WHITE))
                    .font_weight(FontWeight::MEDIUM)
                    .shadow(vec![BoxShadow {
                        color: shadow(0.12),
                        offset: point(px(0.), px(1.)),
                        blur_radius: px(2.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
            })
            .on_click(cx.listener(move |this, _, _, cx| this.send(Action::SetDiffMode(mode), cx)))
            .child(label)
    };
    div()
        .flex()
        .flex_none()
        .p(px(2.))
        .rounded(px(7.))
        .bg(color(SEGMENTED))
        .text_size(px(12.))
        .child(option("mode-unified", "Unified", DiffMode::Unified, cx))
        .child(option("mode-side", "Side by side", DiffMode::SideBySide, cx))
        .child(option("mode-rendered", "Rendered", DiffMode::Rendered, cx))
}

fn button(
    id: &'static str,
    label: &'static str,
    primary: bool,
    enabled: bool,
    action: Action,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .h(px(28.))
        .px(px(12.))
        .flex()
        .flex_none()
        .items_center()
        .rounded(px(7.))
        .text_size(px(12.))
        .when(primary, |d| {
            d.bg(color(ACCENT))
                .text_color(color(WHITE))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(!primary, |d| d.border_1().border_color(color(CONTROL)))
        .when(!enabled, |d| d.opacity(0.45))
        .when(enabled, |d| {
            d.cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.send(action.clone(), cx)))
        })
        .child(label)
}

fn message(text: &'static str) -> AnyElement {
    div()
        .flex_1()
        .p(px(20.))
        .text_color(color(MUTED))
        .child(text)
        .into_any_element()
}

fn number(n: Option<usize>) -> impl IntoElement {
    div()
        .w(px(40.))
        .flex_none()
        .pr(px(8.))
        .flex()
        .justify_end()
        .text_color(color(NUMBER))
        .child(n.map(|n| n.to_string()).unwrap_or_default())
}

fn fill(kind: Kind) -> Option<u32> {
    match kind {
        Kind::Same => None,
        Kind::Added => Some(ADDED),
        Kind::Removed => Some(REMOVED),
    }
}

fn gap(lines: usize) -> impl IntoElement {
    div()
        .h(px(LINE_HEIGHT))
        .flex()
        .items_center()
        .pl(px(58.))
        .bg(color(INSPECTOR))
        .text_color(color(MUTED))
        .gap(px(5.))
        .font_family(sans())
        .text_size(px(11.5))
        .child(
            svg()
                .path(icon("more"))
                .size(px(10.))
                .flex_none()
                .text_color(color(MUTED)),
        )
        .child(plural(lines, "unchanged line", "unchanged lines"))
}

fn code() -> Stateful<Div> {
    div()
        .id("diff")
        .flex_1()
        .min_h_0()
        .overflow_scroll()
        .py(px(14.))
        .font_family(mono())
        .text_size(px(12.5))
        .line_height(px(LINE_HEIGHT))
}

fn unified(shown: &Shown) -> impl IntoElement {
    let rows = &shown.rows;
    if rows.is_empty() {
        return message("This version didn't change the note's text.");
    }
    code()
        .child(
            div()
                .min_w_full()
                .flex()
                .flex_col()
                .children(rows.iter().enumerate().map(|(i, row)| match row {
                    Row::Gap(lines) => gap(*lines).into_any_element(),
                    Row::Line(line) => {
                        let (marker, ink) = match line.kind {
                            Kind::Same => ("", NUMBER),
                            Kind::Added => ("+", ADDED_INK),
                            Kind::Removed => ("-", DANGER),
                        };
                        div()
                            .id(("diff-line", i))
                            .test_support()
                            .role(Role::Row)
                            .aria_label(format!("{marker}{}", line.text))
                            .flex()
                            .min_h(px(LINE_HEIGHT))
                            .when_some(fill(line.kind), |d, fill| d.bg(color(fill)))
                            .child(number(Some(line.number)))
                            .child(div().w(px(18.)).flex_none().text_color(color(ink)).child(marker))
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .pr(px(20.))
                                    .child(super::review::styled(&line.text, shown.runs(line))),
                            )
                            .into_any_element()
                    }
                })),
        )
        .into_any_element()
}

fn half(shown: &Shown, line: &Option<Line>) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .min_h(px(LINE_HEIGHT))
        .overflow_hidden()
        .when_some(line.as_ref().and_then(|l| fill(l.kind)), |d, fill| d.bg(color(fill)))
        .child(number(line.as_ref().map(|l| l.number)))
        .child(
            div()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .pr(px(12.))
                .children(line.as_ref().map(|l| super::review::styled(&l.text, shown.runs(l)))),
        )
}

fn side_by_side(shown: &Shown, pairs: &[Pair]) -> impl IntoElement {
    if pairs.is_empty() {
        return message("This version didn't change the note's text.");
    }
    code()
        .child(
            div()
                .flex()
                .flex_col()
                .children(pairs.iter().enumerate().map(|(i, pair)| {
                    match pair {
                        Pair::Gap(lines) => gap(*lines).into_any_element(),
                        Pair::Lines(left, right) => div()
                            .id(("diff-pair", i))
                            .test_support()
                            .role(Role::Row)
                            .aria_label(format!(
                                "{} | {}",
                                left.as_ref().map_or("", |l| l.text.as_str()),
                                right.as_ref().map_or("", |l| l.text.as_str())
                            ))
                            .flex()
                            .child(half(shown, left))
                            .child(div().w(px(1.)).flex_none().bg(color(HAIRLINE)))
                            .child(half(shown, right))
                            .into_any_element(),
                    }
                })),
        )
        .into_any_element()
}

fn rendered(blocks: &[Block], cx: &mut Context<Workspace>) -> impl IntoElement {
    let children: Vec<AnyElement> = blocks
        .iter()
        .enumerate()
        .map(|(index, block)| super::note::block(None, false, index, block, &[], cx))
        .collect();
    div()
        .id("rendered")
        .test_support()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(48.))
        .py(px(28.))
        .child(
            div()
                .max_w(px(640.))
                .w_full()
                .mx_auto()
                .flex()
                .flex_col()
                .gap(px(14.))
                .children(children),
        )
}
