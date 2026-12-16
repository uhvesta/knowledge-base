//! The inspector beside the open note: its status, type and tags, links,
//! backlinks and latest history.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_core::{EdgeSource, Status};

use super::{INSPECTOR_WIDTH, Workspace};
use crate::assets::icon;
use crate::backend::Detail;
use crate::format::{self, count};
use crate::model::{Action, Panel, Pick, State, status_label};
use crate::theme::*;

/// How many commits the inspector lists before "Open full history".
const RECENT: usize = 3;
/// How many backlinks it lists; the rest show on the graph.
const BACKLINKS: usize = 3;

/// A section's title, which folds it away and back: a chevron and the
/// name, with any actions at the right end while it's open.
pub(super) fn heading(
    state: &State,
    panel: Panel,
    title: String,
    actions: Vec<AnyElement>,
    cx: &mut Context<Workspace>,
) -> Div {
    let folded = state.panel_folded.contains(&panel);
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(
            div()
                .id(SharedString::from(format!("fold-{}", panel.key())))
                .test_support()
                .role(Role::Button)
                .aria_label(title.clone())
                .aria_expanded(!folded)
                .flex()
                .items_center()
                .gap(px(5.))
                .min_w_0()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.send(Action::FoldPanel(panel), cx)))
                .child(
                    svg()
                        .path(icon(if folded { "chevron-right" } else { "chevron-down" }))
                        .size(px(9.))
                        .flex_none()
                        .text_color(color(NODE_BORDER)),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(MUTED))
                        .whitespace_nowrap()
                        .child(title),
                ),
        )
        .when(!folded, |d| d.child(div().flex().gap(px(12.)).children(actions)))
}

/// A section that folds: its heading, and its body while it's open.
fn panel(
    state: &State,
    which: Panel,
    title: String,
    gap: f32,
    actions: Vec<AnyElement>,
    body: Vec<AnyElement>,
    cx: &mut Context<Workspace>,
) -> Div {
    let folded = state.panel_folded.contains(&which);
    div()
        .flex()
        .flex_col()
        .gap(px(gap))
        .child(heading(state, which, title, actions, cx))
        .when(!folded, |d| d.children(body))
}

/// A link-blue action at the end of a section's heading.
pub(super) fn action(
    id: &'static str,
    label: &'static str,
    run: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .text_size(px(12.))
        .text_color(color(LINK))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| run(this, window, cx)))
        .child(label)
        .into_any_element()
}

/// The muted line a section shows when it has nothing in it.
fn empty(text: &'static str) -> AnyElement {
    div()
        .text_size(px(12.))
        .text_color(color(MUTED))
        .child(text)
        .into_any_element()
}

fn chip(text: String, fill: u32, ink: u32) -> Div {
    div()
        .px(px(8.))
        .py(px(3.))
        .rounded(px(5.))
        .bg(color(fill))
        .text_color(color(ink))
        .text_size(px(12.))
        .child(text)
}

pub fn view(
    state: &State,
    detail: &Detail,
    status_menu: bool,
    tag_input: Option<&Entity<InputState>>,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let read_only = state.read_only();
    let view = &detail.view;
    let note = &view.note;
    let id = note.id.clone();
    let colors = status(note.status);

    let status_button = div()
        .id("status-button")
        .test_support()
        .role(Role::ComboBox)
        .aria_label(format!("Status: {}", status_label(note.status)))
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(28.))
        .px(px(10.))
        .border_1()
        .border_color(color(CONTROL))
        .rounded(px(6.))
        .bg(color(WHITE))
        .cursor_pointer()
        .on_click(cx.listener(|this, _, _, cx| {
            this.status_menu = !this.status_menu;
            cx.notify();
        }))
        .child(div().size(px(8.)).rounded(px(4.)).bg(color(colors.dot)))
        .child(status_label(note.status))
        .child(
            svg()
                .ml_auto()
                .path(icon("caret"))
                .size(px(10.))
                .text_color(color(MUTED)),
        );

    let menu = status_menu.then(|| {
        div()
            .id("status-menu")
            .test_support()
            .role(Role::Menu)
            .aria_label("Status")
            .absolute()
            .top(px(52.))
            .left(px(16.))
            .right(px(16.))
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .bg(color(WHITE))
            .border_1()
            .border_color(color(CONTROL))
            .shadow(vec![BoxShadow {
                color: shadow(0.14),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .children(Status::ALL.into_iter().map(|choice| {
                let id = id.clone();
                let current = choice == note.status;
                div()
                    .id(SharedString::from(format!(
                        "set-{}",
                        status_label(choice).to_lowercase()
                    )))
                    .test_support()
                    .role(Role::MenuItem)
                    .aria_label(status_label(choice))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(color(SELECTION)).text_color(color(WHITE)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.status_menu = false;
                        this.send(Action::SetStatus(id.clone(), choice), cx)
                    }))
                    .child(
                        div()
                            .size(px(8.))
                            .rounded(px(4.))
                            .bg(color(crate::theme::status(choice).dot)),
                    )
                    .child(status_label(choice))
                    .when(current, |d| {
                        d.child(
                            svg()
                                .ml_auto()
                                .path(icon("check"))
                                .size(px(10.))
                                .text_color(color(MUTED)),
                        )
                    })
            }))
    });

    let add_tag: AnyElement = match tag_input {
        Some(input) => div()
            .w(px(110.))
            .h(px(22.))
            .text_size(px(12.))
            .child(Input::new(input).id("tag-input").aria_label("New tag").small())
            .into_any_element(),
        None => div()
            .id("add-tag")
            .test_support()
            .role(Role::Button)
            .aria_label("Add tag")
            .px(px(8.))
            .py(px(3.))
            .rounded(px(5.))
            .border_1()
            .border_dashed()
            .border_color(color(DASHED))
            .text_size(px(12.))
            .text_color(color(MUTED))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| this.start_tag(window, cx)))
            .child("Add")
            .into_any_element(),
    };

    let link_row = |key: String, text: String, target: String, cx: &mut Context<Workspace>| {
        div()
            .id(SharedString::from(key))
            .test_support()
            .role(Role::Link)
            .aria_label(text.clone())
            .text_color(color(LINK))
            .cursor_pointer()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .on_click(cx.listener(move |this, _, _, cx| this.send(Action::Select(target.clone()), cx)))
            .child(text)
    };
    let parent_row: AnyElement = match &view.parent {
        Some(parent) => link_row("link-parent".into(), parent.title.clone(), parent.id.clone(), cx).into_any_element(),
        None => div()
            .id("no-parent")
            .test_support()
            .aria_label("Top level")
            .text_color(color(MUTED))
            .child("Top level")
            .into_any_element(),
    };
    // Every link the note makes, once each; the ones listed under its
    // Links heading (or in the old frontmatter list) can be removed here,
    // the ones in its sentences by editing them.
    let listed = kb_core::Note::parse(&detail.source)
        .map(|n| n.listed_links())
        .unwrap_or_default();
    let mut outgoing: Vec<&kb_core::LinkView> = Vec::new();
    for link in &view.links {
        if !outgoing
            .iter()
            .any(|l| l.note.id == link.note.id && l.label == link.label)
        {
            outgoing.push(link);
        }
    }
    let mut links: Vec<AnyElement> = Vec::new();
    for (n, link) in outgoing.into_iter().enumerate() {
        let text = match &link.label {
            Some(label) => format!("{label} · {}", link.note.title),
            None => link.note.title.clone(),
        };
        let removable = !read_only
            && (link.source == EdgeSource::Frontmatter
                || listed.iter().any(|(target, label)| {
                    (target.eq_ignore_ascii_case(&link.note.title) || target.eq_ignore_ascii_case(&link.note.id))
                        && *label == link.label
                }));
        let row = link_row(format!("link-{n}"), text.clone(), link.note.id.clone(), cx);
        if !removable {
            links.push(row.into_any_element());
            continue;
        }
        let unlink = {
            let from = id.clone();
            let to = link.note.id.clone();
            let label = link.label.clone();
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.send(
                    Action::Apply(kb_core::ops::Op::Unlink {
                        from: from.clone(),
                        to: to.clone(),
                        label: label.clone(),
                    }),
                    cx,
                )
            })
        };
        links.push(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .group("link")
                .child(div().flex_1().min_w_0().child(row))
                .child(
                    div()
                        .id(SharedString::from(format!("unlink-{n}")))
                        .test_support()
                        .role(Role::Button)
                        .aria_label(format!("Remove link: {text}"))
                        .flex_none()
                        .size(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .opacity(0.)
                        .group_hover("link", |s| s.opacity(1.))
                        .hover(|s| s.bg(color(PRESSED)))
                        .on_click(unlink)
                        .child(svg().path(icon("close")).size(px(9.)).text_color(color(MUTED))),
                )
                .into_any_element(),
        );
    }
    for (n, child) in view.children.iter().enumerate() {
        links.push(
            link_row(
                format!("child-{n}"),
                format!("child · {}", child.title),
                child.id.clone(),
                cx,
            )
            .into_any_element(),
        );
    }

    // Files show first once there are some; until then, "Add file…" waits
    // at the end.
    // An archived note with none has no files section at all.
    let has_files = !detail.attachments.is_empty() || !state.attaching.is_empty();
    let drop_note = id.clone();
    let files = (has_files || !read_only).then(|| super::attachments::section(state, detail, cx).into_any_element());
    let (files_top, files_end) = if has_files { (files, None) } else { (None, files) };

    let parent_section = panel(
        state,
        Panel::Parent,
        "Parent".into(),
        6.,
        if read_only {
            Vec::new()
        } else {
            vec![action(
                "change-parent",
                "Change…",
                |this, window, cx| this.pick_note(Pick::Parent, window, cx),
                cx,
            )]
        },
        vec![parent_row],
        cx,
    );
    if links.is_empty() {
        links.push(empty("No links yet"));
    }
    let links_section = panel(
        state,
        Panel::Links,
        "Links".into(),
        6.,
        if read_only {
            Vec::new()
        } else {
            vec![action(
                "add-link",
                "Add link…",
                |this, window, cx| this.pick_note(Pick::Link, window, cx),
                cx,
            )]
        },
        links,
        cx,
    );
    let due_row = due(state, note, read_only, cx);

    // A note that links here twice, in its text and as a labelled link,
    // shows once, with the label.
    let mut unique: Vec<&kb_core::LinkView> = Vec::new();
    for link in &view.backlinks {
        match unique.iter_mut().find(|l| l.note.id == link.note.id) {
            Some(seen) if seen.label.is_none() && link.label.is_some() => *seen = link,
            Some(_) => {}
            None => unique.push(link),
        }
    }
    let backlink_count = unique.len();
    let backlinks = unique
        .into_iter()
        .take(BACKLINKS)
        .enumerate()
        .map(|(n, link)| {
            let target = link.note.id.clone();
            div()
                .id(SharedString::from(format!("backlink-{n}")))
                .test_support()
                .role(Role::Link)
                .aria_label(link.note.title.clone())
                .flex()
                .flex_col()
                .gap(px(2.))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.send(Action::Select(target.clone()), cx)))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(div().font_weight(FontWeight::MEDIUM).child(link.note.title.clone()))
                        .when_some(link.label.clone(), |d, label| {
                            d.child(div().text_size(px(12.)).text_color(color(MUTED)).child(label))
                        }),
                )
                .when_some(detail.snippets.get(&link.note.id), |d, snippet| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .text_color(color(MUTED))
                            .line_height(relative(1.35))
                            .child(snippet.clone()),
                    )
                })
                .into_any_element()
        })
        .collect::<Vec<_>>();

    let now = format::now();
    let history = detail
        .history
        .iter()
        .take(RECENT)
        .map(|commit| {
            let at = commit.id.clone();
            div()
                .id(SharedString::from(format!("recent-{}", commit.short_id)))
                .test_support()
                .role(Role::Link)
                .aria_label(format::change(&commit.summary, &view.note.title))
                .cursor_pointer()
                .hover(|s| s.text_color(color(LINK)))
                .on_click(cx.listener(move |this, _, _, cx| this.send(Action::ShowHistory(Some(at.clone())), cx)))
                .flex()
                .justify_between()
                .gap(px(8.))
                .text_size(px(12.))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(format::change(&commit.summary, &view.note.title)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(color(MUTED))
                        .child(format::when(commit.at, &now)),
                )
                .into_any_element()
        })
        .collect::<Vec<_>>();

    div()
        .id("inspector")
        .test_support()
        .role(Role::Complementary)
        .aria_label("Inspector")
        .relative()
        .w(px(INSPECTOR_WIDTH))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(16.))
        .px(px(16.))
        .py(px(18.))
        .border_l_1()
        .border_color(color(HAIRLINE))
        .bg(color(INSPECTOR))
        .overflow_y_scroll()
        .when(!read_only, |d| {
            d.on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                this.attach_paths(drop_note.clone(), paths.paths().to_vec(), cx)
            }))
        })
        .children(files_top)
        .child(panel(
            state,
            Panel::Status,
            "Status".into(),
            6.,
            Vec::new(),
            vec![status_button.into_any_element(), due_row],
            cx,
        ))
        .child(panel(
            state,
            Panel::Tags,
            "Type and tags".into(),
            6.,
            Vec::new(),
            vec![
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .when_some(note.kind.clone(), |d, kind| d.child(chip(kind, TYPE_FILL, TYPE_TEXT)))
                    .children(note.tags.iter().enumerate().map(|(n, tag)| {
                        let id = id.clone();
                        let tag = tag.clone();
                        chip(format!("#{tag}"), TAG, TEXT)
                            .id(SharedString::from(format!("tag-{n}")))
                            .test_support()
                            .aria_label(format!("#{tag}"))
                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                // Opening a tag is a click; removing it is a click with ⌥.
                                if event.modifiers().alt && !read_only {
                                    this.send(
                                        Action::Apply(kb_core::ops::Op::RemoveTags {
                                            note: id.clone(),
                                            tags: vec![tag.clone()],
                                        }),
                                        cx,
                                    )
                                } else {
                                    this.send(Action::ShowScope(crate::model::Scope::Tag(tag.clone())), cx)
                                }
                            }))
                    }))
                    .when(!read_only, |d| d.child(add_tag))
                    .into_any_element(),
            ],
            cx,
        ))
        .child(parent_section)
        .child(links_section)
        .when(backlink_count > 0, |d| {
            let more = backlink_count.saturating_sub(BACKLINKS);
            let around = id.clone();
            let mut body = backlinks;
            if more > 0 {
                body.push(
                    div()
                        .id("backlinks-graph")
                        .test_support()
                        .role(Role::Link)
                        .aria_label(format!("{} more on the graph", count(more)))
                        .text_size(px(12.))
                        .text_color(color(LINK))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.send(Action::LocalGraph(around.clone()), cx);
                            this.send(Action::SetGraphDepth(1), cx)
                        }))
                        .child(format!("{} more on the graph", count(more)))
                        .into_any_element(),
                );
            }
            d.child(panel(
                state,
                Panel::Backlinks,
                format!("Backlinks · {}", count(backlink_count)),
                8.,
                Vec::new(),
                body,
                cx,
            ))
        })
        .child(panel(
            state,
            Panel::History,
            "History".into(),
            6.,
            vec![action(
                "open-history",
                "Open full history",
                |this, _, cx| this.send(Action::ShowHistory(None), cx),
                cx,
            )],
            if history.is_empty() {
                vec![empty("No changes yet")]
            } else {
                history
            },
            cx,
        ))
        .children(files_end)
        .children(menu)
}

/// The day the note is due and how far off it is, in red once it's late,
/// on one line under the status, with a way to set, change or clear it.
fn due(state: &State, note: &kb_core::NoteSummary, read_only: bool, cx: &mut Context<Workspace>) -> AnyElement {
    // The library's row has a change made a moment ago before the note
    // reloads.
    let due = state.selected_row().map_or(note.due, |row| row.summary.due);
    let today = format::now().date();
    let link = |id: &'static str, label: &'static str| {
        div()
            .id(id)
            .test_support()
            .role(Role::Button)
            .aria_label(label)
            .text_color(color(LINK))
            .cursor_pointer()
            .child(label)
    };
    let mut row = div()
        .id("due-date")
        .test_support()
        .flex()
        .flex_wrap()
        .items_baseline()
        .gap_x(px(8.))
        .text_size(px(12.));
    match due {
        Some(when) => {
            let late = when < today && !matches!(note.status, Status::Done | Status::Archived);
            let text = kb_core::due::describe(when, today);
            row = row
                .aria_label(text.clone())
                .child(
                    div()
                        .text_color(color(if late { DANGER } else { TEXT }))
                        .font_weight(if late { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                        .child(text),
                )
                .child(
                    div()
                        .text_color(color(MUTED))
                        .child(when.strftime("%b %-d, %Y").to_string()),
                );
            if !read_only {
                let id = note.id.clone();
                row = row
                    .child(link("set-due", "Change").on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.pick_note(Pick::Due, window, cx)),
                    ))
                    .child(link("clear-due", "Clear").on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.send(Action::SetDue(id.clone(), None), cx)),
                    ));
            }
        }
        None if read_only => {
            row = row
                .aria_label("No due date")
                .text_color(color(MUTED))
                .child("No due date")
        }
        None => {
            row = row.aria_label("No due date").child(
                link("set-due", "Add due date")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.pick_note(Pick::Due, window, cx))),
            )
        }
    }
    row.into_any_element()
}

/// The note's optional to-do list, shown at the top of the note: a box to
/// tick for each item, and a field to add one. Kept in the note as a
/// `## Todo` list, so it's in the markdown too. `None` while the list is
/// empty and no item is being typed: the note's top line offers to start
/// one.
pub(super) fn todos(
    state: &State,
    detail: &Detail,
    read_only: bool,
    input: Option<&Entity<InputState>>,
    pills: Vec<AnyElement>,
    cx: &mut Context<Workspace>,
) -> Option<Div> {
    // To-do lists switched off for every vault: the panel goes, and the
    // lists stay in the notes, out of sight.
    if state.library.as_ref().is_some_and(|l| !l.settings.todos) {
        return None;
    }
    let items = &detail.todos;
    if items.is_empty() && pills.is_empty() && (read_only || input.is_none()) {
        return None;
    }
    let note = detail.view.note.id.clone();
    let done = items.iter().filter(|t| t.done).count();
    let title = if items.is_empty() {
        "To-do".to_string()
    } else {
        format!("To-do · {done} of {}", items.len())
    };
    let mut body: Vec<AnyElement> = pills;
    body.extend(items.iter().enumerate().map(|(n, item)| {
        let tick = (!read_only).then(|| {
            let note = note.clone();
            let done = !item.done;
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.send(
                    Action::Apply(kb_core::ops::Op::SetTodo {
                        note: note.clone(),
                        index: n,
                        done,
                    }),
                    cx,
                )
            })
        });
        let remove = (!read_only).then(|| {
            let note = note.clone();
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.send(
                    Action::Apply(kb_core::ops::Op::RemoveTodo {
                        note: note.clone(),
                        index: n,
                    }),
                    cx,
                )
            })
        });
        div()
            .flex()
            .items_start()
            .gap(px(8.))
            .group("todo")
            .child(
                div()
                    .id(SharedString::from(format!("todo-{n}")))
                    .test_support()
                    .role(Role::CheckBox)
                    .aria_label(item.text.clone())
                    .aria_toggled(if item.done { Toggled::True } else { Toggled::False })
                    .mt(px(2.))
                    .size(px(14.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.5))
                    .when(item.done, |d| d.bg(color(ACCENT)))
                    .when(!item.done, |d| {
                        d.bg(color(WHITE)).border_1().border_color(color(0xB0B0B5))
                    })
                    .when_some(tick, |d, tick| d.cursor_pointer().on_click(tick))
                    .when(item.done, |d| {
                        d.child(svg().path(icon("check")).size(px(10.)).text_color(color(WHITE)))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.5))
                    .line_height(relative(1.4))
                    .when(item.done, |d| d.text_color(color(MUTED)).line_through())
                    .child(item.text.clone()),
            )
            .when_some(remove, |d, remove| {
                d.child(
                    div()
                        .id(SharedString::from(format!("remove-todo-{n}")))
                        .test_support()
                        .role(Role::Button)
                        .aria_label(format!("Remove to-do: {}", item.text))
                        .flex_none()
                        .size(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .opacity(0.)
                        .group_hover("todo", |s| s.opacity(1.))
                        .hover(|s| s.bg(color(PRESSED)))
                        .on_click(remove)
                        .child(svg().path(icon("close")).size(px(9.)).text_color(color(MUTED))),
                )
            })
            .into_any_element()
    }));
    if let Some(input) = input {
        body.push(
            div()
                .h(px(24.))
                .text_size(px(12.))
                .child(Input::new(input).id("todo-input").aria_label("New to-do").small())
                .into_any_element(),
        );
    }
    let mut actions = Vec::new();
    // Finished items squash into the pill at the top of the list, also
    // while a new one is being typed.
    if !read_only && done > 0 {
        let note = note.clone();
        actions.push(action(
            "compact-todos",
            "Compact done",
            move |this, _, cx| this.send(Action::Apply(kb_core::ops::Op::CompactTodos { note: note.clone() }), cx),
            cx,
        ));
    }
    if !read_only && input.is_none() {
        actions.push(action(
            "add-todo",
            "Add…",
            |this, window, cx| this.start_todo(window, cx),
            cx,
        ));
    }
    Some(
        panel(state, Panel::Todo, title, 6., actions, body, cx)
            .px(px(14.))
            .py(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(color(PALETTE_LINE))
            .bg(color(WHITE)),
    )
}
