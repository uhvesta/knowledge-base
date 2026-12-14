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
use crate::model::{Action, Pick, State, status_label};
use crate::theme::*;

/// How many commits the inspector lists before "Open full history".
const RECENT: usize = 3;
/// How many backlinks it lists; the rest show on the graph.
const BACKLINKS: usize = 3;

fn section(title: String, gap: f32) -> Div {
    div().flex().flex_col().gap(px(gap)).child(
        div()
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color(MUTED))
            .child(title),
    )
}

/// A section whose title has an action at its right end.
fn titled(
    title: &'static str,
    gap: f32,
    id: &'static str,
    action: &'static str,
    run: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &mut Context<Workspace>,
) -> Div {
    div().flex().flex_col().gap(px(gap)).child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color(MUTED))
                    .child(title),
            )
            .child(
                div()
                    .id(id)
                    .test_support()
                    .role(Role::Button)
                    .aria_label(action)
                    .text_size(px(12.))
                    .text_color(color(LINK))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| run(this, window, cx)))
                    .child(action),
            ),
    )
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
    let mut links: Vec<AnyElement> = Vec::new();
    for (n, link) in view.links.iter().filter(|l| l.source != EdgeSource::Body).enumerate() {
        let text = match &link.label {
            Some(label) => format!("{label} · {}", link.note.title),
            None => link.note.title.clone(),
        };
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
        let row = link_row(format!("link-{n}"), text.clone(), link.note.id.clone(), cx);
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
    let has_files = !detail.attachments.is_empty() || !state.attaching.is_empty();
    let drop_note = id.clone();
    let files = super::attachments::section(state, detail, cx).into_any_element();
    let (files_top, files_end) = if has_files {
        (Some(files), None)
    } else {
        (None, Some(files))
    };

    let parent_section = titled(
        "Parent",
        6.,
        "change-parent",
        "Change…",
        |this, window, cx| this.pick_note(Pick::Parent, window, cx),
        cx,
    )
    .child(parent_row);
    let no_links = links.is_empty();
    let links_section = titled(
        "Links",
        6.,
        "add-link",
        "Add link…",
        |this, window, cx| this.pick_note(Pick::Link, window, cx),
        cx,
    )
    .when(no_links, |d| {
        d.child(div().text_size(px(12.)).text_color(color(MUTED)).child("No links yet"))
    })
    .children(links);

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
    let backlinks = unique.into_iter().take(BACKLINKS).enumerate().map(|(n, link)| {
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
    });

    let now = format::now();
    let history = detail.history.iter().take(RECENT).map(|commit| {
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
    });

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
        .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
            this.attach_paths(drop_note.clone(), paths.paths().to_vec(), cx)
        }))
        .children(files_top)
        .child(section("Status".into(), 6.).child(status_button))
        .child(
            section("Type and tags".into(), 6.).child(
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
                                if event.modifiers().alt {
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
                    .child(add_tag),
            ),
        )
        .child(parent_section)
        .child(links_section)
        .when(backlink_count > 0, |d| {
            let more = backlink_count.saturating_sub(BACKLINKS);
            let around = id.clone();
            d.child(
                section(format!("Backlinks · {}", count(backlink_count)), 8.)
                    .children(backlinks)
                    .when(more > 0, |d| {
                        d.child(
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
                                .child(format!("{} more on the graph", count(more))),
                        )
                    }),
            )
        })
        .when(!detail.history.is_empty(), |d| {
            d.child(section("History".into(), 6.).children(history))
        })
        .children(files_end)
        .child(
            div()
                .id("open-history")
                .test_support()
                .role(Role::Button)
                .aria_label("Open full history")
                .mt_auto()
                .h(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .border_1()
                .border_color(color(CONTROL))
                .bg(color(WHITE))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .hover(|s| s.bg(color(HOVER)))
                .on_click(cx.listener(|this, _, _, cx| this.send(Action::ShowHistory(None), cx)))
                .child("Open full history"),
        )
        .children(menu)
}
