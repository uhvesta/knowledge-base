//! The graph: every note as a dot coloured by status and sized by its
//! links, the links between them, filters along the top, and the picked
//! note's card.

use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_core::Status;

use super::Workspace;
use crate::assets::icon;
use crate::backend::Library;
use crate::format::plural;
use crate::graph::{EdgeKind, Shown, diameter};
use crate::model::{Action, GraphScope, GraphView, MAX_DEPTH, State, status_label};
use crate::theme::*;

/// The blue of the picked note's lines.
const PICKED_LINE: u32 = 0x7FB2E5;
const LINE: u32 = 0xD1D1D6;
const TREE_LINE: u32 = 0xE5E5EA;
const LABEL_BORDER: u32 = 0xBFD8F2;
/// How faint notes away from the picked one are.
const FADED: f32 = 0.55;
/// Below this zoom only the picked note and its neighbours keep labels.
const LABELS_FROM: f32 = 0.6;

/// The shown notes and their places, worked out once per change.
pub struct Laid {
    pub shown: Rc<Shown>,
    pub at: Rc<Vec<(f32, f32)>>,
}

/// Which of the filter menus is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    Status,
    Type,
    Tag,
    Depth,
}

pub fn view(state: &State, laid: &Laid, menu: Option<Menu>, cx: &mut Context<Workspace>) -> impl IntoElement {
    let graph = &state.graph;
    let library = state.library.as_ref();
    let shown = laid.shown.clone();
    let at = laid.at.clone();
    let picked = graph.selected.as_deref().and_then(|id| shown.index(id));
    let near: HashSet<usize> = picked.map(|p| shown.neighbours(p)).unwrap_or_default();
    let lit = |i: usize| picked.is_none_or(|p| p == i || near.contains(&i));
    let zoom = graph.zoom;
    let pan = graph.pan;

    let edges = {
        let shown = shown.clone();
        let at = at.clone();
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let centre = bounds.center();
                let place = |i: usize| {
                    point(
                        centre.x + px(at[i].0 * zoom + pan.0),
                        centre.y + px(at[i].1 * zoom + pan.1),
                    )
                };
                // Faint lines first, so the picked note's draw over them.
                let mut lines: Vec<_> = shown.lines.iter().collect();
                lines.sort_by_key(|l| picked.is_some_and(|p| l.from == p || l.to == p));
                for line in lines {
                    let on_picked = picked.is_some_and(|p| line.from == p || line.to == p);
                    let (width, colour) = match (on_picked, line.kind) {
                        (true, _) => (2., PICKED_LINE),
                        (false, EdgeKind::Link) => (1.2, LINE),
                        (false, EdgeKind::Tree) => (1., TREE_LINE),
                    };
                    let mut path = PathBuilder::stroke(px(width));
                    if line.kind == EdgeKind::Tree {
                        path = path.dash_array(&[px(4.), px(3.)]);
                    }
                    path.move_to(place(line.from));
                    path.line_to(place(line.to));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color(colour));
                    }
                }
            },
        )
        .absolute()
        .inset_0()
    };

    let nodes = shown.ids.iter().enumerate().filter_map(|(i, id)| {
        let row = library?.note(id)?;
        let size = diameter(shown.degree[i]);
        let (x, y) = (at[i].0 * zoom + pan.0, at[i].1 * zoom + pan.1);
        let is_picked = picked == Some(i);
        let faded = !lit(i);
        // A white ring around every note, and a blue one around the picked.
        let white = if is_picked { 3. } else { 2. };
        let ring = if is_picked { 6. } else { white };
        let id = id.clone();
        let open = id.clone();
        let dot = div()
            .id(SharedString::from(format!("node-{id}")))
            .test_support()
            .role(Role::Button)
            .aria_label(row.summary.title.clone())
            .aria_selected(is_picked)
            .absolute()
            .left(px(x - size / 2. - ring))
            .top(px(y - size / 2. - ring))
            .size(px(size + 2. * ring))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .when(is_picked, |d| d.bg(rgba((ACCENT << 8) | 0x55)))
            .when(faded, |d| d.opacity(FADED))
            .child(
                div()
                    .size(px(size + 2. * white))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(color(WHITE))
                    .child(
                        div()
                            .size(px(size))
                            .rounded_full()
                            .bg(color(status(row.summary.status).dot)),
                    ),
            )
            .cursor_pointer()
            .occlude()
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() >= 2 {
                    this.send(Action::Select(open.clone()), cx)
                } else {
                    this.send(Action::SelectNode(Some(id.clone())), cx)
                }
            }));
        let label = (zoom >= LABELS_FROM || !faded).then(|| {
            div()
                .absolute()
                .left(px(x - 80.))
                .top(px(y + size / 2. + 5.))
                .w(px(160.))
                .flex()
                .justify_center()
                .text_size(px(11.5))
                .font_weight(if is_picked {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(color(TEXT))
                .when(faded, |d| d.opacity(FADED))
                .child(row.summary.title.clone())
        });
        Some([Some(dot.into_any_element()), label.map(IntoElement::into_any_element)])
    });
    let nodes: Vec<AnyElement> = nodes.flatten().flatten().collect();

    // Names on the picked note's labelled lines, halfway along.
    let edge_labels = picked.into_iter().flat_map(|p| {
        shown
            .lines
            .iter()
            .filter(move |l| l.from == p || l.to == p)
            .filter_map(|l| {
                let label = l.label.clone()?;
                let (a, b) = (at[l.from], at[l.to]);
                let x = (a.0 + b.0) / 2. * zoom + pan.0;
                let y = (a.1 + b.1) / 2. * zoom + pan.1;
                Some(
                    div()
                        .absolute()
                        .left(px(x - 40.))
                        .top(px(y - 9.))
                        .w(px(80.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(7.))
                                .py(px(1.))
                                .rounded(px(8.))
                                .bg(color(WHITE))
                                .border_1()
                                .border_color(color(LABEL_BORDER))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(color(ACCENT))
                                .whitespace_nowrap()
                                .child(label),
                        ),
                )
            })
            .collect::<Vec<_>>()
    });

    div()
        .id("graph")
        .test_support()
        .role(Role::Group)
        .aria_label(format!(
            "{} and {}",
            plural(shown.ids.len(), "note", "notes"),
            plural(shown.lines.len(), "line", "lines")
        ))
        .flex_1()
        .min_w_0()
        .relative()
        .overflow_hidden()
        .bg(color(FIGURE))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.graph_drag = Some((event.position, false));
                if this.graph_menu.take().is_some() {
                    cx.notify();
                }
            }),
        )
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
            let Some((from, moved)) = this.graph_drag else { return };
            if event.pressed_button != Some(MouseButton::Left) {
                this.graph_drag = None;
                return;
            }
            let delta = event.position - from;
            if moved || f32::from(delta.x.abs() + delta.y.abs()) > 3. {
                this.graph_drag = Some((event.position, true));
                this.send(Action::PanGraph(f32::from(delta.x), f32::from(delta.y)), cx);
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, _, cx| {
                if let Some((_, false)) = this.graph_drag.take() {
                    this.send(Action::SelectNode(None), cx);
                }
            }),
        )
        .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
            let delta = event.delta.pixel_delta(window.line_height());
            let by = (-f32::from(delta.y) / 400.).exp();
            if (by - 1.).abs() > f32::EPSILON {
                this.send(Action::ZoomGraph(by), cx);
            }
        }))
        .child(edges)
        .child(
            div()
                .absolute()
                .left(relative(0.5))
                .top(relative(0.5))
                .size_0()
                .children(nodes)
                .children(edge_labels),
        )
        .child(toolbar(state, &shown, menu, cx))
        .child(legend())
        .child(zoom_buttons(cx))
        .when_some(
            graph
                .selected
                .as_ref()
                .zip(library)
                .and_then(|(id, l)| card(id, l, graph, cx)),
            |d, card| d.child(card),
        )
}

fn toolbar(state: &State, shown: &Shown, menu: Option<Menu>, cx: &mut Context<Workspace>) -> impl IntoElement {
    let graph = &state.graph;
    let library = state.library.as_ref();
    let segment = |id: &'static str, label: &'static str, scope: GraphScope, cx: &mut Context<Workspace>| {
        let pressed = graph.scope == scope;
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
            .on_click(cx.listener(move |this, _, _, cx| {
                this.graph_menu = None;
                this.send(Action::SetGraphScope(scope), cx)
            }))
            .child(label)
    };
    let kinds = if graph.kinds.is_empty() {
        "Type: all".to_string()
    } else {
        format!("Type: {}", graph.kinds.iter().cloned().collect::<Vec<_>>().join(", "))
    };
    let status = format!("Status: {}", graph.status.map_or("all", status_label).to_lowercase());
    let tag = graph.tag.as_ref().map_or("Tag: any".to_string(), |t| format!("#{t}"));
    let depth_shown = graph.scope == GraphScope::Local || graph.tag.is_some();

    // The menus' choices: a label, whether it's ticked, and what it sends.
    let choices = |menu: Menu| -> Vec<(String, bool, Action)> {
        match menu {
            Menu::Status => std::iter::once((
                "All".to_string(),
                graph.status.is_none(),
                Action::FilterGraphStatus(None),
            ))
            .chain(Status::ALL.into_iter().map(|s| {
                (
                    status_label(s).to_string(),
                    graph.status == Some(s),
                    Action::FilterGraphStatus(Some(s)),
                )
            }))
            .collect(),
            Menu::Type => {
                let mut kinds: Vec<String> = library
                    .into_iter()
                    .flat_map(|l| l.notes.iter().filter_map(|n| n.summary.kind.as_ref()))
                    .map(|k| k.to_lowercase())
                    .collect();
                kinds.sort();
                kinds.dedup();
                std::iter::once(("All".to_string(), graph.kinds.is_empty(), Action::ClearGraphKinds))
                    .chain(
                        kinds
                            .into_iter()
                            .map(|k| (k.clone(), graph.kinds.contains(&k), Action::ToggleGraphKind(k))),
                    )
                    .collect()
            }
            Menu::Tag => {
                let mut tags: Vec<String> = library
                    .into_iter()
                    .flat_map(|l| l.notes.iter().flat_map(|n| n.summary.tags.iter()))
                    .map(|t| t.to_lowercase())
                    .collect();
                tags.sort();
                tags.dedup();
                std::iter::once(("Any".to_string(), graph.tag.is_none(), Action::FilterGraphTag(None)))
                    .chain(tags.into_iter().map(|t| {
                        (
                            format!("#{t}"),
                            graph.tag.as_ref() == Some(&t),
                            Action::FilterGraphTag(Some(t)),
                        )
                    }))
                    .collect()
            }
            Menu::Depth => (1..=MAX_DEPTH)
                .map(|d| (plural(d, "link", "links"), graph.depth == d, Action::SetGraphDepth(d)))
                .collect(),
        }
    };

    let mut row = div()
        .id("graph-toolbar")
        .absolute()
        .left(px(16.))
        .top(px(14.))
        .right(px(16.))
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .flex_none()
                .p(px(2.))
                .rounded(px(7.))
                .bg(color(SEGMENTED))
                .text_size(px(12.))
                .occlude()
                .child(segment("graph-local", "Local", GraphScope::Local, cx))
                .child(segment("graph-global", "Global", GraphScope::Global, cx)),
        )
        .child(chip(
            "filter-status",
            status,
            false,
            Some(Menu::Status),
            menu,
            &choices,
            cx,
        ))
        .child(chip("filter-type", kinds, false, Some(Menu::Type), menu, &choices, cx))
        .child(chip(
            "filter-tag",
            tag,
            graph.tag.is_some(),
            Some(Menu::Tag),
            menu,
            &choices,
            cx,
        ));
    if depth_shown {
        row = row.child(chip(
            "filter-depth",
            format!("Depth {}", graph.depth),
            false,
            Some(Menu::Depth),
            menu,
            &choices,
            cx,
        ));
    }
    row.child(chip(
        "tree-lines",
        format!("Tree lines: {}", if graph.tree_lines { "on" } else { "off" }),
        graph.tree_lines,
        None,
        menu,
        &choices,
        cx,
    ))
    .child(div().flex_1())
    .child(
        div()
            .id("graph-count")
            .test_support()
            .aria_label(format!(
                "{} of {}",
                shown.ids.len(),
                plural(shown.total, "note", "notes")
            ))
            .flex_none()
            .text_size(px(12.))
            .text_color(color(MUTED))
            .child(format!(
                "{} of {}",
                crate::format::count(shown.ids.len()),
                plural(shown.total, "note", "notes")
            )),
    )
}

/// A filter along the top. With a menu, a click opens it; without, a click
/// turns tree lines on or off.
fn chip(
    id: &'static str,
    label: String,
    pressed: bool,
    opens: Option<Menu>,
    open: Option<Menu>,
    choices: &dyn Fn(Menu) -> Vec<(String, bool, Action)>,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let button = div()
        .id(id)
        .test_support()
        .role(if opens.is_some() { Role::ComboBox } else { Role::Button })
        .aria_label(label.clone())
        .aria_selected(pressed)
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(26.))
        .px(px(10.))
        .rounded(px(13.))
        .text_size(px(12.))
        .whitespace_nowrap()
        .cursor_pointer()
        .map(|d| {
            if pressed {
                d.bg(color(ACCENT))
                    .text_color(color(WHITE))
                    .font_weight(FontWeight::SEMIBOLD)
            } else {
                d.bg(color(WHITE)).border_1().border_color(color(CONTROL))
            }
        })
        .on_click(cx.listener(move |this, _, _, cx| match opens {
            Some(menu) => {
                this.graph_menu = (this.graph_menu != Some(menu)).then_some(menu);
                cx.notify();
            }
            None => {
                this.graph_menu = None;
                this.send(Action::ToggleTreeLines, cx)
            }
        }))
        .child(label);
    let list = opens.filter(|m| open == Some(*m)).map(|menu| {
        let many = menu == Menu::Type;
        div()
            .id(SharedString::from(format!("{id}-menu")))
            .test_support()
            .role(Role::Menu)
            .occlude()
            .absolute()
            .top(px(30.))
            .left_0()
            .min_w(px(160.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .bg(color(WHITE))
            .border_1()
            .border_color(color(CONTROL))
            .text_size(px(13.))
            .shadow(vec![BoxShadow {
                color: shadow(0.14),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .children(
                choices(menu)
                    .into_iter()
                    .enumerate()
                    .map(|(i, (label, ticked, action))| {
                        div()
                            .id((SharedString::from(format!("{id}-choice")), i))
                            .test_support()
                            .role(Role::MenuItem)
                            .aria_label(label.clone())
                            .aria_selected(ticked)
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(26.))
                            .px(px(8.))
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(color(SELECTION)).text_color(color(WHITE)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !many {
                                    this.graph_menu = None;
                                }
                                this.send(action.clone(), cx)
                            }))
                            .child(label)
                            .when(ticked, |d| {
                                d.child(
                                    svg()
                                        .ml_auto()
                                        .path(icon("check"))
                                        .size(px(10.))
                                        .text_color(color(MUTED)),
                                )
                            })
                    }),
            )
    });
    div().relative().flex_none().occlude().child(button).children(list)
}

fn legend() -> impl IntoElement {
    div()
        .absolute()
        .left(px(16.))
        .bottom(px(16.))
        .flex()
        .gap(px(14.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(8.))
        .bg(rgba(0xFFFFFFEB))
        .border_1()
        .border_color(color(HAIRLINE))
        .text_size(px(12.))
        .text_color(color(SOFT))
        .occlude()
        .children(crate::model::SHOWN.into_iter().map(|s| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().size(px(9.)).rounded(px(5.)).bg(color(status(s).dot)))
                .child(status_label(s))
        }))
        .child(div().text_color(color(MUTED)).child("Size = links"))
}

fn zoom_buttons(cx: &mut Context<Workspace>) -> impl IntoElement {
    let button = |id: &'static str, label: &'static str, text: &'static str, by: f32, cx: &mut Context<Workspace>| {
        div()
            .id(id)
            .test_support()
            .role(Role::Button)
            .aria_label(label)
            .w(px(32.))
            .h(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(16.))
            .cursor_pointer()
            .hover(|s| s.bg(color(HOVER)))
            .on_click(cx.listener(move |this, _, _, cx| this.send(Action::ZoomGraph(by), cx)))
            .child(text)
    };
    div()
        .absolute()
        .right(px(16.))
        .bottom(px(16.))
        .flex()
        .flex_col()
        .rounded(px(8.))
        .bg(color(WHITE))
        .border_1()
        .border_color(color(HAIRLINE))
        .overflow_hidden()
        .occlude()
        .child(button("zoom-in", "Zoom in", "+", 1.25, cx))
        .child(div().h(px(1.)).bg(color(HAIRLINE)))
        .child(button("zoom-out", "Zoom out", "−", 0.8, cx))
}

/// The picked note: its status, type, links, and buttons to open it or see
/// the notes around it.
fn card(id: &str, library: &Library, graph: &GraphView, cx: &mut Context<Workspace>) -> Option<impl IntoElement> {
    let row = library.note(id)?;
    let note = &row.summary;
    let colors = status(note.status);
    let out: Vec<_> = library.links.iter().filter(|e| e.from == id).collect();
    // A note linked twice, in the body and the frontmatter, counts once.
    let links = out.iter().map(|e| &e.to).collect::<HashSet<_>>().len();
    let back = library
        .links
        .iter()
        .filter(|e| e.to == id)
        .map(|e| &e.from)
        .collect::<HashSet<_>>()
        .len();
    let title = |id: &str| library.note(id).map(|n| n.summary.title.clone());
    let mut relations = Vec::new();
    if let Some(parent) = library.parents.get(id).and_then(|p| title(p)) {
        relations.push(format!("Child of {parent}"));
    }
    for edge in &out {
        if let (Some(label), Some(other)) = (&edge.label, title(&edge.to)) {
            relations.push(format!("{label} {other}"));
        }
    }
    let local = graph.scope == GraphScope::Local && graph.focus.as_deref() == Some(id);
    let open = id.to_string();
    let around = id.to_string();
    Some(
        div()
            .id("graph-card")
            .test_support()
            .role(Role::Region)
            .aria_label(note.title.clone())
            .absolute()
            .right(px(16.))
            .top(px(56.))
            .w(px(250.))
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(px(10.))
            .bg(color(WHITE))
            .border_1()
            .border_color(color(HAIRLINE))
            .shadow(vec![BoxShadow {
                color: shadow(0.08),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .child(note.title.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(9.))
                            .py(px(2.))
                            .rounded(px(10.))
                            .bg(color(colors.fill))
                            .text_color(color(colors.text))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(div().size(px(7.)).rounded(px(4.)).bg(color(colors.dot)))
                            .child(status_label(note.status)),
                    )
                    .when_some(note.kind.clone(), |d, kind| {
                        d.child(div().text_size(px(12.)).text_color(color(MUTED)).child(kind))
                    }),
            )
            .child(
                div()
                    .id("graph-card-links")
                    .test_support()
                    .aria_label(format!(
                        "{} · {}",
                        plural(links, "link", "links"),
                        plural(back, "backlink", "backlinks")
                    ))
                    .flex()
                    .flex_col()
                    .text_size(px(12.))
                    .line_height(relative(1.5))
                    .text_color(color(SOFT))
                    .child(format!(
                        "{} · {}",
                        plural(links, "link", "links"),
                        plural(back, "backlink", "backlinks")
                    ))
                    .when(!relations.is_empty(), |d| d.child(relations.join(" · "))),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("graph-open")
                            .test_support()
                            .role(Role::Button)
                            .aria_label("Open")
                            .flex_1()
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .bg(color(ACCENT))
                            .text_color(color(WHITE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(12.))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.send(Action::Select(open.clone()), cx)))
                            .child("Open"),
                    )
                    .child(
                        div()
                            .id("graph-around")
                            .test_support()
                            .role(Role::Button)
                            .aria_label(if local { "Global graph" } else { "Local graph" })
                            .flex_1()
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(color(CONTROL))
                            .text_size(px(12.))
                            .cursor_pointer()
                            .hover(|s| s.bg(color(HOVER)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if local {
                                    this.send(Action::SetGraphScope(GraphScope::Global), cx)
                                } else {
                                    this.send(Action::LocalGraph(around.clone()), cx)
                                }
                            }))
                            .child(if local { "Global graph" } else { "Local graph" }),
                    ),
            ),
    )
}
