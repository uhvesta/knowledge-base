//! The board: the notes in scope, a column per status. Dragging a card to
//! another column sets its status. The same notes show as a table too.
//! Shelved and done notes fold away into slim columns, which open their
//! own boards, and the notes sort by when they changed or were made.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_core::Status;

use super::Workspace;
use crate::assets::icon;
use crate::backend::NoteRow;
use crate::format::{self, count};
use crate::model::{Action, Scope, Sort, State, status_label};
use crate::theme::*;

const COLUMN: f32 = 186.;

/// What's being dragged: a card, by note id.
#[derive(Clone)]
pub struct Dragged {
    id: String,
    title: String,
    from: Status,
}

/// The card under the pointer while it's dragged.
struct Ghost {
    title: String,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(COLUMN))
            .px(px(11.))
            .py(px(10.))
            .rounded(px(9.))
            .bg(color(WHITE))
            .border_1()
            .border_color(color(CONTROL))
            .font_family(sans())
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color(TEXT))
            .opacity(0.92)
            .shadow(vec![BoxShadow {
                color: shadow(0.18),
                offset: point(px(0.), px(10.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(self.title.clone())
    }
}

fn subtitle(scope: &Scope) -> String {
    match scope {
        Scope::All => "Every note, grouped by status. Shelved and done fold away; click one to open it.".into(),
        Scope::Pinned => "Pinned notes, grouped by status. Shelved and done fold away; click one to open it.".into(),
        Scope::Status(status) => format!("Notes that are {}.", status_label(*status).to_lowercase()),
        Scope::Tag(tag) => format!("Notes tagged #{tag}, grouped by status. Drag a card to change it."),
    }
}

/// Two buttons in a track, one of them pressed, as the board and table
/// switch and the sort switch draw.
fn segmented(
    options: [(&'static str, &'static str, bool, Action); 2],
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let option = |id: &'static str, label: &'static str, pressed: bool, to: Action, cx: &mut Context<Workspace>| {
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
            .on_click(cx.listener(move |this, _, _, cx| this.send(to.clone(), cx)))
            .child(label)
    };
    let [a, b] = options;
    div()
        .flex()
        .flex_none()
        .p(px(2.))
        .rounded(px(7.))
        .bg(color(SEGMENTED))
        .text_size(px(12.))
        .child(option(a.0, a.1, a.2, a.3, cx))
        .child(option(b.0, b.1, b.2, b.3, cx))
}

/// A folded status on the board: a slim column with its count that opens
/// the status's own board, and still takes a dragged card.
fn folded_column(status: Status, n: usize, cx: &mut Context<Workspace>) -> impl IntoElement {
    let name = status_label(status);
    let fill = crate::theme::status(status).fill;
    let dot = crate::theme::status(status).dot;
    div()
        .id(SharedString::from(format!("column-{}", name.to_lowercase())))
        .test_support()
        .role(Role::Button)
        .aria_label(format!("Show {}", name.to_lowercase()))
        .w(px(118.))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(px(10.))
        .pt(px(1.))
        .pb(px(8.))
        .rounded(px(10.))
        .border_1()
        .border_color(color(HAIRLINE))
        .cursor_pointer()
        .hover(|s| s.bg(color(WHITE)))
        .drag_over::<Dragged>(move |style, dragged, _, _| {
            if dragged.from == status {
                style
            } else {
                style.bg(color(fill))
            }
        })
        .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
            if dragged.from != status {
                this.send(Action::SetStatus(dragged.id.clone(), status), cx);
            }
        }))
        .on_click(cx.listener(move |this, _, _, cx| this.send(Action::ShowScope(Scope::Status(status)), cx)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(div().size(px(8.)).flex_none().rounded(px(4.)).bg(color(dot)))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                .child(div().text_color(color(MUTED)).child(count(n))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(3.))
                .text_size(px(12.))
                .text_color(color(MUTED))
                .child(if n == 0 { "None yet" } else { "Show" })
                .when(n > 0, |d| {
                    d.child(svg().path(icon("chevron-right")).size(px(10.)).text_color(color(MUTED)))
                }),
        )
}

/// Under the table: how many shelved and done notes it leaves out, each a
/// link to its own list.
fn hidden_rows(hidden: &[(Status, usize)], cx: &mut Context<Workspace>) -> impl IntoElement {
    let mut line = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .py(px(10.))
        .border_t_1()
        .border_color(color(HAIRLINE))
        .text_size(px(12.))
        .text_color(color(MUTED))
        .child("Not shown:");
    for (i, (status, n)) in hidden.iter().copied().enumerate() {
        if i > 0 {
            line = line.child("·");
        }
        let name = status_label(status).to_lowercase();
        line = line.child(
            div()
                .id(SharedString::from(format!("show-{name}")))
                .test_support()
                .role(Role::Link)
                .aria_label(format!("Show {name}"))
                .cursor_pointer()
                .text_color(color(ACCENT))
                .hover(|s| s.underline())
                .on_click(cx.listener(move |this, _, _, cx| this.send(Action::ShowScope(Scope::Status(status)), cx)))
                .child(format!("{n} {name}")),
        );
    }
    line
}

fn meta(note: &NoteRow, now: &jiff::Zoned) -> String {
    let mut parts = Vec::new();
    if let Some(at) = note.updated {
        parts.push(format!("Edited {}", format::when(at, now)));
    }
    if note.open_comments > 0 {
        parts.push(format::plural(note.open_comments, "open comment", "open comments"));
    }
    parts.join(" · ")
}

fn tags(note: &NoteRow) -> impl IntoElement {
    div()
        .flex()
        .flex_wrap()
        .gap(px(5.))
        .children(note.summary.tags.iter().map(|tag| {
            div()
                .px(px(7.))
                .py(px(1.))
                .rounded(px(4.))
                .bg(color(TAG))
                .text_size(px(11.))
                .text_color(color(SOFT))
                .child(format!("#{tag}"))
        }))
}

fn card(note: &NoteRow, now: &jiff::Zoned, cx: &mut Context<Workspace>) -> impl IntoElement {
    let id = note.summary.id.clone();
    let dragged = Dragged {
        id: id.clone(),
        title: note.summary.title.clone(),
        from: note.summary.status,
    };
    let handoff = note.handoff.as_ref().filter(|_| note.summary.status == Status::Shelved);
    let meta = meta(note, now);
    div()
        .id(SharedString::from(format!("card-{id}")))
        .test_support()
        .role(Role::ListItem)
        .aria_label(note.summary.title.clone())
        .flex()
        .flex_col()
        .gap(px(7.))
        .px(px(11.))
        .py(px(10.))
        .rounded(px(9.))
        .bg(color(WHITE))
        .border_1()
        .cursor_grab()
        .map(|d| match handoff {
            Some(_) => d.border_color(color(0xF3C58E)).shadow(vec![BoxShadow {
                color: color(0xFDF0E1).into(),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: false,
            }]),
            None => d
                .border_color(color(HAIRLINE))
                .hover(|s| s.border_color(color(CONTROL))),
        })
        .on_click(cx.listener(move |this, _, _, cx| this.send(Action::Select(id.clone()), cx)))
        .on_drag(dragged, |dragged, _, _, cx| {
            cx.new(|_| Ghost {
                title: dragged.title.clone(),
            })
        })
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(relative(1.3))
                .child(note.summary.title.clone()),
        )
        .when_some(handoff, |d, handoff| {
            let when = handoff.on.map(|date| {
                if date == now.date() {
                    "today".to_string()
                } else {
                    date.strftime("%b %-d").to_string()
                }
            });
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .p(px(8.))
                    .rounded(px(7.))
                    .bg(color(0xFBF7F1))
                    .text_size(px(12.))
                    .line_height(relative(1.4))
                    .text_color(color(SOFT))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(6.))
                            .text_size(px(11.))
                            .text_color(color(MUTED))
                            .child(
                                div()
                                    .size(px(16.))
                                    .flex_none()
                                    .rounded(px(4.))
                                    .bg(color(SOFT))
                                    .text_color(color(WHITE))
                                    .text_size(px(10.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child("›"),
                            )
                            .child(div().flex_1().min_w_0().child(match when {
                                Some(when) => format!("Shelved by {} · {when}", handoff.by),
                                None => format!("Shelved by {}", handoff.by),
                            })),
                    )
                    .child(format!("Resume: {}", handoff.resume)),
            )
        })
        .when(!note.summary.tags.is_empty(), |d| d.child(tags(note)))
        .when(!meta.is_empty(), |d| {
            d.child(div().text_size(px(11.)).text_color(color(MUTED)).child(meta))
        })
}

fn column(status: Status, notes: &[&NoteRow], now: &jiff::Zoned, cx: &mut Context<Workspace>) -> impl IntoElement {
    let name = status_label(status);
    let dot = if status == Status::Inbox {
        0xAEAEB2
    } else {
        crate::theme::status(status).dot
    };
    let fill = crate::theme::status(status).fill;
    let cards: Vec<AnyElement> = notes
        .iter()
        .map(|note| card(note, now, cx).into_any_element())
        .collect();
    div()
        .id(SharedString::from(format!("column-{}", name.to_lowercase())))
        .test_support()
        .role(Role::List)
        .aria_label(name)
        .w(px(COLUMN))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(8.))
        .rounded(px(10.))
        .drag_over::<Dragged>(move |style, dragged, _, _| {
            if dragged.from == status {
                style
            } else {
                style.bg(color(fill))
            }
        })
        .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
            if dragged.from != status {
                this.send(Action::SetStatus(dragged.id.clone(), status), cx);
            }
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .px(px(4.))
                .py(px(2.))
                .child(div().size(px(8.)).rounded(px(4.)).bg(color(dot)))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                .child(div().text_color(color(MUTED)).child(count(notes.len())))
                .child(
                    div()
                        .id(SharedString::from(format!("add-{}", name.to_lowercase())))
                        .test_support()
                        .role(Role::Button)
                        .aria_label(format!("Add to {name}"))
                        .ml_auto()
                        .size(px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(color(PRESSED)))
                        .on_click(cx.listener(move |this, _, window, cx| this.new_note(status, window, cx)))
                        .child(svg().path(icon("plus")).size(px(12.)).text_color(color(MUTED))),
                ),
        )
        .children(cards)
}

fn table(
    notes: &[&NoteRow],
    hidden: &[(Status, usize)],
    now: &jiff::Zoned,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let header = |text: &'static str| {
        div()
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color(MUTED))
            .child(text)
    };
    div()
        .id("board-table")
        .test_support()
        .role(Role::Table)
        .aria_label("Notes")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(20.))
        .pb(px(20.))
        .child(
            div()
                .flex()
                .gap(px(12.))
                .px(px(10.))
                .py(px(6.))
                .child(header("Title").flex_1())
                .child(header("Status").w(px(90.)))
                .child(header("Tags").w(px(200.)))
                .child(header("Created").w(px(90.)))
                .child(header("Edited").w(px(90.))),
        )
        .children(notes.iter().map(|note| {
            let id = note.summary.id.clone();
            let colors = crate::theme::status(note.summary.status);
            div()
                .id(SharedString::from(format!("row-{id}")))
                .test_support()
                .role(Role::Row)
                .aria_label(note.summary.title.clone())
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(10.))
                .h(px(34.))
                .border_t_1()
                .border_color(color(HAIRLINE))
                .cursor_pointer()
                .hover(|s| s.bg(color(WHITE)))
                .on_click(cx.listener(move |this, _, _, cx| this.send(Action::Select(id.clone()), cx)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .font_weight(FontWeight::MEDIUM)
                        .child(note.summary.title.clone()),
                )
                .child(
                    div()
                        .w(px(90.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().size(px(7.)).rounded(px(4.)).bg(color(colors.dot)))
                        .child(status_label(note.summary.status)),
                )
                .child(
                    div()
                        .w(px(200.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(color(SOFT))
                        .child(
                            note.summary
                                .tags
                                .iter()
                                .map(|t| format!("#{t}"))
                                .collect::<Vec<_>>()
                                .join(" "),
                        ),
                )
                .child(
                    div()
                        .w(px(90.))
                        .text_color(color(MUTED))
                        .child(note.summary.created.as_deref().map(created).unwrap_or_default()),
                )
                .child(
                    div()
                        .w(px(90.))
                        .text_color(color(MUTED))
                        .child(note.updated.map(|at| format::when(at, now)).unwrap_or_default()),
                )
        }))
        .when(!hidden.is_empty(), |d| d.child(hidden_rows(hidden, cx)))
}

/// A note's creation day as the table shows it, "Dec 14".
fn created(day: &str) -> String {
    day.parse::<jiff::civil::Date>()
        .map(|date| date.strftime("%b %-d, %Y").to_string())
        .unwrap_or_else(|_| day.to_string())
}

pub fn view(state: &State, cx: &mut Context<Workspace>) -> impl IntoElement {
    let now = format::now();
    let mut notes: Vec<&NoteRow> = state
        .library
        .as_ref()
        .map(|l| l.notes.iter().filter(|n| state.scope.includes(n)).collect())
        .unwrap_or_default();
    state.sort.apply(&mut notes);
    let scope = &state.scope;
    // The open statuses first, then the folded ones as slim columns.
    let statuses: Vec<Status> = match scope {
        Scope::Status(status) => vec![*status],
        _ => Status::ALL
            .into_iter()
            .filter(|s| !scope.folds(*s))
            .chain(Status::ALL.into_iter().filter(|s| scope.folds(*s)))
            .collect(),
    };
    let hidden: Vec<(Status, usize)> = statuses
        .iter()
        .filter(|s| scope.folds(**s))
        .map(|s| (*s, notes.iter().filter(|n| n.summary.status == *s).count()))
        .collect();
    let mut columns: Vec<AnyElement> = Vec::new();
    if !state.table {
        for status in statuses {
            let column_notes: Vec<&NoteRow> = notes.iter().copied().filter(|n| n.summary.status == status).collect();
            columns.push(if scope.folds(status) {
                folded_column(status, column_notes.len(), cx).into_any_element()
            } else {
                column(status, &column_notes, &now, cx).into_any_element()
            });
        }
    }
    let body: AnyElement = if state.table {
        let shown: Vec<&NoteRow> = notes
            .iter()
            .copied()
            .filter(|n| !scope.folds(n.summary.status))
            .collect();
        let hidden: Vec<(Status, usize)> = hidden.into_iter().filter(|(_, n)| *n > 0).collect();
        table(&shown, &hidden, &now, cx).into_any_element()
    } else {
        div()
            .id("board-columns")
            .flex_1()
            .min_h_0()
            .flex()
            .gap(px(12.))
            .px(px(20.))
            .pt(px(4.))
            .pb(px(20.))
            .overflow_scroll()
            .children(columns)
            .into_any_element()
    };
    div()
        .id("board")
        .test_support()
        .role(Role::Main)
        .aria_label("Board")
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .bg(color(BOARD))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(20.))
                .pt(px(14.))
                .pb(px(10.))
                .child(
                    div()
                        .text_size(px(20.))
                        .font_weight(FontWeight::BOLD)
                        .child(state.scope.title()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(color(MUTED))
                        .child(subtitle(&state.scope)),
                )
                .child(div().flex_1())
                .child(segmented(
                    [
                        (
                            "sort-updated",
                            "Last updated",
                            state.sort == Sort::Updated,
                            Action::SetSort(Sort::Updated),
                        ),
                        (
                            "sort-created",
                            "Created",
                            state.sort == Sort::Created,
                            Action::SetSort(Sort::Created),
                        ),
                    ],
                    cx,
                ))
                .child(segmented(
                    [
                        ("layout-board", "Board", !state.table, Action::SetTable(false)),
                        ("layout-table", "Table", state.table, Action::SetTable(true)),
                    ],
                    cx,
                )),
        )
        .child(body)
}

impl Workspace {
    pub(super) fn new_note(&mut self, status: Status, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Action::NewNote(status), cx);
        self.commands = false;
        self.query.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
    }
}
