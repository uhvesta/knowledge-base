//! The open note: its title, status and tags, its body drawn from markdown
//! (Mermaid flowcharts included), and the footer under it.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{FOOTER, Workspace};
use crate::assets::icon;
use crate::format::{self, plural};
use crate::markdown::{Block, Direction, Flowchart, Link, Shape, Span, plain};
use crate::model::{Action, State, status_label};
use crate::theme::*;

pub fn view(state: &State, blocks: Option<Rc<Vec<Block>>>, cx: &mut Context<Workspace>) -> impl IntoElement {
    let content: AnyElement = match (state.open_detail(), blocks) {
        (Some(detail), Some(blocks)) => {
            let note = &detail.view.note;
            let id = note.id.clone();
            let now = format::now();
            let edited = state
                .selected_row()
                .and_then(|row| row.updated)
                .map(|at| format!("Edited {}", format::ago(at, &now)));
            let versions = plural(detail.history.len(), "version", "versions");
            let meta = match edited {
                Some(edited) => format!("{edited} · {versions}"),
                None => versions,
            };
            let colors = status(note.status);
            let mut body: Vec<AnyElement> = Vec::with_capacity(blocks.len());
            for (index, block) in blocks.iter().enumerate() {
                // The title shows above; a first heading that repeats it doesn't.
                if index == 0
                    && let Block::Heading { level: 1, spans } = block
                    && plain(spans).trim().eq_ignore_ascii_case(note.title.trim())
                {
                    continue;
                }
                body.push(self::block(Some(&id), index, block, cx));
            }
            div()
                .max_w(px(640.))
                .w_full()
                .mx_auto()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(
                    div()
                        .id("note-title")
                        .test_support()
                        .role(Role::Heading)
                        .aria_label(note.title.clone())
                        .text_size(px(28.))
                        .line_height(relative(1.2))
                        .font_weight(FontWeight::BOLD)
                        .child(note.title.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(12.))
                        .text_color(color(MUTED))
                        .child(
                            div()
                                .id("status-pill")
                                .test_support()
                                .aria_label(status_label(note.status))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .px(px(10.))
                                .py(px(3.))
                                .rounded_full()
                                .bg(color(colors.fill))
                                .text_color(color(colors.text))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(div().size(px(7.)).rounded(px(4.)).bg(color(colors.dot)))
                                .child(status_label(note.status)),
                        )
                        .children(note.tags.iter().map(|tag| {
                            div()
                                .px(px(8.))
                                .py(px(3.))
                                .rounded_full()
                                .bg(color(TAG))
                                .text_color(color(SOFT))
                                .child(format!("#{tag}"))
                        }))
                        .child(div().child(meta)),
                )
                .children(body)
                .into_any_element()
        }
        _ => placeholder(state).into_any_element(),
    };
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .id("note-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(56.))
                .pt(px(36.))
                .pb(px(56.))
                .child(content),
        )
        .child(footer(state))
}

fn placeholder(state: &State) -> impl IntoElement {
    let text = match &state.library {
        None => "Opening the vault…",
        Some(library) if library.notes.is_empty() => {
            "This vault has no notes yet. Make one with kb new, or press the search field and type a title."
        }
        Some(_) => "Pick a note in the sidebar.",
    };
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_color(color(MUTED))
        .child(text)
}

fn footer(state: &State) -> impl IntoElement {
    let path = state
        .selected_row()
        .map(|row| row.summary.path.clone())
        .unwrap_or_default();
    let words = state.open_detail().map(|d| d.view.body.split_whitespace().count());
    let library = state.library.as_ref();
    let branch = library.and_then(|l| l.branch.clone());
    let changed = library.map_or(0, |l| l.uncommitted);
    div()
        .h(px(FOOTER))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(12.))
        .border_t_1()
        .border_color(color(HAIRLINE))
        .bg(color(CHROME))
        .font_family(mono())
        .text_size(px(11.))
        .text_color(color(SOFT))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(path),
        )
        .child(
            div()
                .ml_auto()
                .when_some(words, |d, n| d.child(plural(n, "word", "words"))),
        )
        .when_some(branch, |d, branch| d.child(branch))
        .child(
            div()
                .id("sync")
                .test_support()
                .aria_label(if changed == 0 {
                    "synced".to_string()
                } else {
                    format!("{changed} changed")
                })
                .text_color(color(if changed == 0 { SYNCED } else { PENDING }))
                .child(if changed == 0 {
                    "● synced".to_string()
                } else {
                    format!("● {changed} changed")
                }),
        )
}

/// A run of text with its links clickable.
/// A line of styled text. Runs set their own font, so the block's weight is
/// passed in rather than inherited.
fn text(
    id: impl Into<ElementId>,
    spans: &[Span],
    weight: FontWeight,
    muted: bool,
    struck: bool,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let mut string = String::new();
    let mut runs = Vec::with_capacity(spans.len());
    let mut links: Vec<(Range<usize>, Link)> = Vec::new();
    for span in spans {
        let start = string.len();
        string.push_str(&span.text);
        let mut font = font(if span.style.code { mono() } else { sans() });
        font.weight = if span.style.bold {
            FontWeight(FontWeight::SEMIBOLD.0.max(weight.0))
        } else {
            weight
        };
        if span.style.italic {
            font.style = FontStyle::Italic;
        }
        let link = span.link.clone();
        let base = if muted { MUTED } else { TEXT };
        runs.push(TextRun {
            len: span.text.len(),
            font,
            color: color(if link.is_some() { LINK } else { base }).into(),
            background_color: span.style.code.then(|| color(CODE_FILL).into()),
            underline: link.is_some().then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(rgba(0x0066CC66).into()),
                wavy: false,
            }),
            strikethrough: (struck || span.style.strike).then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(color(MUTED).into()),
            }),
        });
        if let Some(link) = link {
            links.push((start..string.len(), link));
        }
    }
    let styled = StyledText::new(string).with_runs(runs);
    if links.is_empty() {
        return div().child(styled).into_any_element();
    }
    let ranges = links.iter().map(|(range, _)| range.clone()).collect();
    let workspace = cx.entity().downgrade();
    InteractiveText::new(id, styled)
        .on_click(ranges, move |index, _, cx| {
            let Some((_, link)) = links.get(index) else { return };
            match link {
                Link::Url(url) => cx.open_url(url),
                Link::Note(title) => {
                    if let Some(workspace) = workspace.upgrade() {
                        workspace.update(cx, |this, cx| this.send(Action::Follow(title.clone()), cx));
                    }
                }
            }
        })
        .into_any_element()
}

/// One block of a note's body. With no `note`, it's read-only: an earlier
/// version, say, where ticking a task would mean nothing.
pub(super) fn block(note: Option<&str>, index: usize, block: &Block, cx: &mut Context<Workspace>) -> AnyElement {
    let id = |kind: &str| SharedString::from(format!("{kind}-{index}"));
    match block {
        Block::Heading { level, spans } => {
            let size = match level {
                1 => 22.,
                2 => 17.,
                3 => 15.,
                _ => 14.,
            };
            div()
                .mt(px(if *level <= 2 { 10. } else { 6. }))
                .text_size(px(size))
                .line_height(relative(1.3))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text(id("h"), spans, FontWeight::SEMIBOLD, false, false, cx))
                .into_any_element()
        }
        Block::Paragraph(spans) => div()
            .mt(px(4.))
            .text_size(px(14.))
            .line_height(relative(1.6))
            .child(text(id("p"), spans, FontWeight::NORMAL, false, false, cx))
            .into_any_element(),
        Block::Quote(spans) => div()
            .pl(px(12.))
            .border_l_2()
            .border_color(color(CONTROL))
            .text_size(px(14.))
            .line_height(relative(1.6))
            .child(text(id("q"), spans, FontWeight::NORMAL, true, false, cx))
            .into_any_element(),
        Block::Item { number, depth, spans } => div()
            .flex()
            .gap(px(8.))
            .pl(px(4. + 20. * *depth as f32))
            .text_size(px(14.))
            .line_height(relative(1.5))
            .child(
                div()
                    .w(px(16.))
                    .flex_none()
                    .text_color(color(MUTED))
                    .child(number.map_or("•".to_string(), |n| format!("{n}."))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(text(id("li"), spans, FontWeight::NORMAL, false, false, cx)),
            )
            .into_any_element(),
        Block::Task {
            line,
            done,
            depth,
            spans,
        } => {
            let toggle = note.map(|note| {
                let note = note.to_string();
                let line = *line;
                cx.listener(move |this, _: &ClickEvent, _, cx| this.send(Action::ToggleTask(note.clone(), line), cx))
            });
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .pl(px(20. * *depth as f32))
                .text_size(px(14.))
                .line_height(relative(1.5))
                .child(
                    div()
                        .id(SharedString::from(format!("task-{line}")))
                        .test_support()
                        .role(Role::CheckBox)
                        .aria_label(plain(spans))
                        .aria_toggled(if *done { Toggled::True } else { Toggled::False })
                        .mt(px(3.5))
                        .size(px(14.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.5))
                        .when(toggle.is_some(), |d| d.cursor_pointer())
                        .when(*done, |d| d.bg(color(ACCENT)))
                        .when(!*done, |d| d.bg(color(WHITE)).border_1().border_color(color(0xB0B0B5)))
                        .when_some(toggle, |d, toggle| d.on_click(toggle))
                        .when(*done, |d| {
                            d.child(svg().path(icon("check")).size(px(10.)).text_color(color(WHITE)))
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(text(id("task"), spans, FontWeight::NORMAL, *done, *done, cx)),
                )
                .into_any_element()
        }
        Block::Code { lang, text } => div()
            .id(id("code"))
            .overflow_x_scroll()
            .p(px(12.))
            .rounded(px(8.))
            .bg(color(CODE_FILL))
            .font_family(mono())
            .text_size(px(12.5))
            .line_height(relative(1.5))
            .when(!lang.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(color(MUTED))
                        .mb(px(4.))
                        .child(lang.clone()),
                )
            })
            .child(
                div()
                    .whitespace_nowrap()
                    .children(text.lines().map(|line| div().child(line.to_string()))),
            )
            .into_any_element(),
        Block::Flowchart { chart, .. } => figure(index, chart).into_any_element(),
        Block::Rule => div().h(px(1.)).my(px(6.)).bg(color(HAIRLINE)).into_any_element(),
    }
}

fn node(chart: &Flowchart, index: usize, first: bool) -> impl IntoElement {
    let node = &chart.nodes[index];
    div()
        .px(px(12.))
        .py(px(10.))
        .border(px(1.5))
        .text_size(px(12.))
        .line_height(relative(1.25))
        .when(first, |d| {
            d.border_color(color(ACCENT))
                .bg(color(NODE_FIRST))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(!first, |d| d.border_color(color(NODE_BORDER)).bg(color(WHITE)))
        .map(|d| match node.shape {
            Shape::Round => d.rounded_full(),
            Shape::Box | Shape::Decision => d.rounded(px(8.)),
        })
        .child(node.label.clone())
}

fn arrow(direction: Direction, labels: Vec<&str>) -> impl IntoElement {
    let label = (!labels.is_empty()).then(|| labels.join(" / "));
    div()
        .flex()
        .flex_none()
        .flex_col()
        .items_center()
        .gap(px(2.))
        .when_some(label, |d, label| {
            d.child(div().text_size(px(10.)).text_color(color(MUTED)).child(label))
        })
        .child(match direction {
            Direction::Across => svg()
                .path(icon("arrow-right"))
                .w(px(26.))
                .h(px(10.))
                .text_color(color(NODE_BORDER)),
            Direction::Down => svg()
                .path(icon("arrow-down"))
                .w(px(10.))
                .h(px(20.))
                .text_color(color(NODE_BORDER)),
        })
}

fn figure(index: usize, chart: &Flowchart) -> impl IntoElement {
    let layers = chart.layers();
    let first = layers.first().and_then(|l| l.first()).copied();
    let mut parts: Vec<AnyElement> = Vec::new();
    for (at, layer) in layers.iter().enumerate() {
        if at > 0 {
            parts.push(arrow(chart.direction, chart.labels_between(&layers[at - 1], layer)).into_any_element());
        }
        let nodes = layer
            .iter()
            .map(|&n| node(chart, n, Some(n) == first).into_any_element());
        parts.push(match chart.direction {
            Direction::Across => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .children(nodes)
                .into_any_element(),
            Direction::Down => div()
                .flex()
                .justify_center()
                .gap(px(10.))
                .children(nodes)
                .into_any_element(),
        });
    }
    div()
        .id(SharedString::from(format!("flowchart-{index}")))
        .test_support()
        .role(Role::Figure)
        .aria_label("Flowchart")
        .flex()
        .flex_col()
        .gap(px(14.))
        .pt(px(22.))
        .px(px(20.))
        .pb(px(16.))
        .border_1()
        .border_color(color(FIGURE_BORDER))
        .rounded(px(10.))
        .bg(color(FIGURE))
        .child(match chart.direction {
            Direction::Across => div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .children(parts),
            Direction::Down => div().flex().flex_col().items_center().gap(px(6.)).children(parts),
        })
        .child(
            div()
                .flex()
                .justify_between()
                .text_size(px(11.))
                .text_color(color(MUTED))
                .child("Rendered natively from a mermaid block"),
        )
}
