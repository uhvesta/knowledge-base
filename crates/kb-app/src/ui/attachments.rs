//! Files attached to a note: the inspector's list with its "Add file…",
//! "Add URL…" and drop zone, and the figures that show them in the note (a
//! diff, a picture, or a chip for anything else, a link included).

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_core::attachments::{Kind, human_size};
use kb_core::{Attachment, Placement};

use super::Workspace;
use crate::assets::icon;
use crate::backend::Detail;
use crate::model::{Action, Panel, State, image_key};
use crate::theme::*;

/// The colour of a file's type badge.
pub fn badge_fill(kind: Kind) -> u32 {
    match kind {
        Kind::Diff => ACCENT,
        Kind::Image => 0x8E5BD0,
        Kind::Link => LINK_BADGE,
        Kind::Text | Kind::File => MUTED,
    }
}

/// A link's badge: green, like a pull request.
const LINK_BADGE: u32 = 0x1F8A3E;

/// The small coloured type label: DIFF, PNG, LOG, PR.
pub fn badge(name: &str, width: Option<f32>) -> Div {
    label_badge(kb_core::attachments::badge(name), Kind::of(name), width)
}

/// The badge for an attached file, which for a link comes from its address.
pub fn file_badge(file: &Attachment, width: Option<f32>) -> Div {
    label_badge(file.badge(), file.kind, width)
}

fn label_badge(text: String, kind: Kind, width: Option<f32>) -> Div {
    div()
        .flex_none()
        .flex()
        .justify_center()
        .when_some(width, |d, w| d.w(px(w)))
        .px(px(4.))
        .py(px(1.))
        .rounded(px(3.))
        .bg(color(badge_fill(kind)))
        .text_color(color(WHITE))
        .text_size(px(9.))
        .line_height(px(12.))
        .font_weight(FontWeight::BOLD)
        .child(text)
}

/// What the inspector says under a file's name.
pub fn meta(file: &Attachment) -> String {
    if let Some(url) = &file.url {
        return kb_core::LinkInfo::of(url).detail;
    }
    let mut parts = Vec::new();
    if let (Some(added), Some(removed)) = (file.added, file.removed) {
        parts.push(format!("+{added} −{removed}"));
    }
    parts.push(human_size(file.size));
    parts.push(
        match file.placement {
            Placement::Embedded => "in the note",
            Placement::Linked => "linked",
            Placement::Listed => "not in the note",
        }
        .into(),
    );
    parts.join(" · ")
}

/// The inspector's "Attachments" section.
pub fn section(state: &State, detail: &Detail, cx: &mut Context<Workspace>) -> impl IntoElement {
    let folded = state.panel_folded.contains(&Panel::Attachments);
    let read_only = state.read_only();
    let files = &detail.attachments;
    let note = detail.view.note.id.clone();
    let title = if files.is_empty() {
        "Attachments".to_string()
    } else {
        format!("Attachments · {}", files.len())
    };
    let rows = files
        .iter()
        .enumerate()
        .map(|(n, file)| {
            let picked = state.attachment.as_ref() == Some(&file.name);
            let name = file.name.clone();
            let open = file.url.clone().map(|url| {
                move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    cx.stop_propagation();
                    cx.open_url(&url)
                }
            });
            let remove = {
                let note = note.clone();
                let name = file.name.clone();
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.send(
                        Action::Detach {
                            note: note.clone(),
                            name: name.clone(),
                        },
                        cx,
                    )
                })
            };
            div()
                .id(SharedString::from(format!("attachment-{n}")))
                .test_support()
                .role(Role::Button)
                .aria_label(file.label())
                .aria_selected(picked)
                .group("attachment")
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(picked, |d| d.bg(color(NODE_FIRST)))
                .when(!picked, |d| d.hover(|s| s.bg(color(HOVER))))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.send(Action::PickAttachment(Some(name.clone())), cx)
                }))
                .child(file_badge(file, Some(30.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .line_height(relative(1.3))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(file.label()),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(color(MUTED))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(meta(file)),
                        ),
                )
                .when(picked && kb_core::attachments::code::has_diff(file), |d| {
                    let name = file.name.clone();
                    d.child(
                        div()
                            .id(SharedString::from(format!("review-attachment-{n}")))
                            .test_support()
                            .role(Role::Button)
                            .aria_label(format!("Review {} as a diff", file.label()))
                            .flex_none()
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(|s| s.bg(color(PRESSED)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.send(Action::ShowDiff(name.clone()), cx)
                            }))
                            .child(svg().path(icon("comment")).size(px(11.)).text_color(color(MUTED))),
                    )
                })
                .when_some(open.filter(|_| picked), |d, open| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("open-attachment-{n}")))
                            .test_support()
                            .role(Role::Button)
                            .aria_label(format!("Open {}", file.label()))
                            .flex_none()
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(|s| s.bg(color(PRESSED)))
                            .on_click(open)
                            .child(svg().path(icon("external")).size(px(11.)).text_color(color(MUTED))),
                    )
                })
                .when(picked && !read_only, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("remove-attachment-{n}")))
                            .test_support()
                            .role(Role::Button)
                            .aria_label(format!("Remove {}", file.label()))
                            .flex_none()
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(|s| s.bg(color(PRESSED)))
                            .on_click(remove)
                            .child(svg().path(icon("close")).size(px(10.)).text_color(color(MUTED))),
                    )
                })
        })
        .collect::<Vec<_>>();
    let pending = state
        .attaching
        .iter()
        .filter(|name| !files.iter().any(|f| &f.name == *name))
        .map(|name| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(6.))
                .child(badge(name, Some(30.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .line_height(relative(1.3))
                        .child(div().text_size(px(12.5)).child(name.clone()))
                        .child(div().text_size(px(11.)).text_color(color(MUTED)).child("Attaching…")),
                )
        });
    let drop_note = note.clone();
    div()
        .id("attachments")
        .test_support()
        .role(Role::Group)
        .aria_label(title.clone())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(super::inspector::heading(
            state,
            Panel::Attachments,
            title,
            if read_only {
                Vec::new()
            } else {
                vec![
                    super::inspector::action(
                        "add-url",
                        "Add URL…",
                        |this, window, cx| this.pick_note(crate::model::Pick::Url, window, cx),
                        cx,
                    ),
                    super::inspector::action(
                        "add-file",
                        "Add file…",
                        |this, window, cx| this.add_files(window, cx),
                        cx,
                    ),
                ]
            },
            cx,
        ))
        .when(!folded, |d| d.children(rows).children(pending))
        .when(
            !folded && !read_only && (!files.is_empty() || !state.attaching.is_empty()),
            |d| {
                d.child(
                    div()
                        .id("drop-zone")
                        .test_support()
                        .aria_label("Drop any file to attach")
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .h(px(44.))
                        .mt(px(4.))
                        .border(px(1.5))
                        .border_dashed()
                        .border_color(color(DASHED))
                        .rounded(px(8.))
                        .text_size(px(12.))
                        .text_color(color(MUTED))
                        .drag_over::<ExternalPaths>(|style, _, _, _| {
                            style.bg(color(NODE_FIRST)).border_color(color(ACCENT))
                        })
                        .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                            this.attach_paths(drop_note.clone(), paths.paths().to_vec(), cx)
                        }))
                        .child(svg().path(icon("upload")).size(px(14.)).text_color(color(NODE_BORDER)))
                        .child("Drop any file to attach"),
                )
            },
        )
}

/// An `![[name]]` in the note: the file as a figure.
pub fn figure(
    state: &State,
    detail: &Detail,
    name: &str,
    caption: Option<&str>,
    pictures: &HashMap<String, Arc<Image>>,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let Some(file) = detail.attachments.iter().find(|f| f.name == name) else {
        return div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(10.))
            .border_1()
            .border_dashed()
            .border_color(color(DASHED))
            .text_size(px(12.5))
            .text_color(color(MUTED))
            .child(badge(name, None))
            .child(format!("{name} isn't attached to this note."))
            .into_any_element();
    };
    let picked = state.attachment.as_deref() == Some(name);
    let pick = {
        let name = name.to_string();
        cx.listener(move |this, _: &ClickEvent, _, cx| this.send(Action::PickAttachment(Some(name.clone())), cx))
    };
    let frame = div()
        .id(SharedString::from(format!("figure-{name}")))
        .test_support()
        .role(Role::Figure)
        .aria_label(name.to_string())
        .aria_selected(picked)
        .rounded(px(10.))
        .border_1()
        .border_color(color(if picked { SELECTION } else { FIGURE_BORDER }))
        .when(picked, |d| d.border_2())
        .bg(color(WHITE))
        .overflow_hidden()
        .on_click(pick);
    match file.kind {
        Kind::Diff if file.text.is_some() => {
            let split = state.split.contains(name);
            let text = file.text.as_deref().unwrap_or_default();
            let language = diff_path(text).map_or("text", |p| crate::syntax::language(&p));
            frame
                .child(diff_header(file, split, cx))
                .child(diff_body(text, split, language))
                .into_any_element()
        }
        Kind::Image => {
            let key = image_key(&detail.view.note.id, file);
            let picture = pictures.get(&key).cloned();
            let mut info = vec![kb_core::attachments::badge(&file.name)];
            if let (Some(w), Some(h)) = (file.width, file.height) {
                info.push(format!("{w} × {h}"));
            }
            info.push(human_size(file.size));
            frame
                .flex()
                .items_center()
                .gap(px(14.))
                .p(px(10.))
                .child(
                    div()
                        .w(px(200.))
                        .h(px(96.))
                        .flex_none()
                        .rounded(px(6.))
                        .overflow_hidden()
                        .bg(color(0xEEF1F5))
                        .when_some(picture, |d, picture| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("picture-{}", file.name)))
                                    .test_support()
                                    .size_full()
                                    .child(img(picture).size_full().object_fit(ObjectFit::Cover)),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .text_size(px(12.))
                        .text_color(color(MUTED))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(color(TEXT))
                                .child(file.name.clone()),
                        )
                        .when_some(caption, |d, caption| d.child(caption.to_string()))
                        .child(info.join(" · ")),
                )
                .into_any_element()
        }
        _ => frame
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(9.))
            .bg(color(FIGURE))
            .child(file_badge(file, None))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(file.label()),
            )
            .when_some(caption, |d, caption| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(color(MUTED))
                        .child(caption.to_string()),
                )
            })
            .child(
                div()
                    .ml_auto()
                    .text_size(px(12.))
                    .text_color(color(MUTED))
                    .child(match &file.url {
                        Some(url) => kb_core::LinkInfo::of(url).detail,
                        None => human_size(file.size),
                    }),
            )
            .when(kb_core::attachments::code::has_diff(file), |d| {
                let label = if file.kind == Kind::Link { "View diff" } else { "Review" };
                d.child(review_button(&file.name, label, cx))
            })
            .into_any_element(),
    }
}

/// The first file a patch changes, by its path.
fn diff_path(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix("+++ "))
        .map(|p| p.trim().trim_start_matches("b/").to_string())
        .filter(|p| p != "/dev/null")
}

/// Opens an attachment as a diff on its own screen, to comment on.
fn review_button(name: &str, label: &'static str, cx: &mut Context<Workspace>) -> impl IntoElement {
    let open = name.to_string();
    div()
        .id(SharedString::from(format!("review-{name}")))
        .test_support()
        .role(Role::Button)
        .aria_label(format!("{label}: {name}"))
        .flex_none()
        .px(px(8.))
        .py(px(2.))
        .rounded(px(5.))
        .border_1()
        .border_color(color(CONTROL))
        .bg(color(WHITE))
        .text_size(px(11.5))
        .cursor_pointer()
        .hover(|s| s.bg(color(CHROME)))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            cx.stop_propagation();
            this.send(Action::ShowDiff(open.clone()), cx)
        }))
        .child(label)
}

fn diff_header(file: &Attachment, split: bool, cx: &mut Context<Workspace>) -> impl IntoElement {
    let path = file.text.as_deref().and_then(diff_path);
    let mode = |label: &'static str, on: bool, cx: &mut Context<Workspace>| {
        let name = file.name.clone();
        div()
            .id(SharedString::from(format!(
                "diff-{}-{}",
                label.to_lowercase(),
                file.name
            )))
            .test_support()
            .role(Role::Button)
            .aria_label(label)
            .aria_toggled(if on == split { Toggled::True } else { Toggled::False })
            .px(px(8.))
            .py(px(1.))
            .rounded(px(4.))
            .cursor_pointer()
            .when(on == split, |d| {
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
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.send(Action::SplitDiff(name.clone(), on), cx)
            }))
            .child(label)
    };
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(7.))
        .bg(color(FIGURE))
        .border_b_1()
        .border_color(color(FIGURE_BORDER))
        .child(badge(&file.name, None))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
                .flex_none()
                .child(file.name.clone()),
        )
        .when_some(path, |d, path| {
            d.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(11.5))
                    .text_color(color(MUTED))
                    .child(path),
            )
        })
        .child(
            div()
                .flex()
                .flex_none()
                .gap(px(4.))
                .font_family(mono())
                .text_size(px(11.5))
                .child(
                    div()
                        .text_color(color(0x1F8A3E))
                        .child(format!("+{}", file.added.unwrap_or(0))),
                )
                .child(
                    div()
                        .text_color(color(DANGER))
                        .child(format!("−{}", file.removed.unwrap_or(0))),
                ),
        )
        .child(div().flex_1())
        .child(review_button(&file.name, "Review", cx))
        .child(
            div()
                .flex()
                .flex_none()
                .p(px(2.))
                .rounded(px(6.))
                .bg(color(SEGMENTED))
                .text_size(px(11.))
                .child(mode("Unified", false, cx))
                .child(mode("Split", true, cx)),
        )
}

/// One line of an attached diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Hunk(String),
    Same(usize, String),
    Removed(usize, String),
    Added(usize, String),
}

/// The lines of a unified diff, without its file headers.
pub fn diff_lines(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let (mut old, mut new) = (0usize, 0usize);
    let mut in_hunk = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("@@") {
            // @@ -41,9 +41,12 @@ context
            let mut numbers = rest.split_whitespace();
            let start = |part: Option<&str>| {
                part.and_then(|p| p[1..].split(',').next()?.parse::<usize>().ok())
                    .unwrap_or(1)
            };
            old = start(numbers.next());
            new = start(numbers.next());
            in_hunk = true;
            lines.push(Line::Hunk(line.to_string()));
            continue;
        }
        if !in_hunk {
            continue;
        }
        if line.starts_with("diff ") {
            in_hunk = false;
            continue;
        }
        if let Some(text) = line.strip_prefix('-') {
            lines.push(Line::Removed(old, text.to_string()));
            old += 1;
        } else if let Some(text) = line.strip_prefix('+') {
            lines.push(Line::Added(new, text.to_string()));
            new += 1;
        } else if !line.starts_with('\\') {
            let text = line.strip_prefix(' ').unwrap_or(line);
            lines.push(Line::Same(new, text.to_string()));
            old += 1;
            new += 1;
        }
    }
    lines
}

/// The most lines a figure shows before it says how many more there are.
const SHOWN: usize = 60;

fn diff_body(text: &str, split: bool, language: &str) -> AnyElement {
    let lines = diff_lines(text);
    let more = lines.len().saturating_sub(SHOWN);
    let shown = &lines[..lines.len().min(SHOWN)];
    let body = div()
        .flex()
        .flex_col()
        .py(px(3.))
        .font_family(mono())
        .text_size(px(11.5))
        .line_height(px(19.));
    let body = if split {
        body.children(pairs(shown).into_iter().map(|(left, right)| {
            match (left, right) {
                (Some(Line::Hunk(h)), _) => row(None, ' ', h.clone(), 0xF2F2F6, MUTED, "text").into_any_element(),
                (left, right) => div()
                    .flex()
                    .child(half(left, language))
                    .child(div().w(px(1.)).flex_none().bg(color(HAIRLINE)))
                    .child(half(right, language))
                    .into_any_element(),
            }
        }))
    } else {
        body.children(shown.iter().map(|line| unified(line, language).into_any_element()))
    };
    body.when(more > 0, |d| {
        d.child(
            div()
                .px(px(12.))
                .pt(px(2.))
                .font_family(sans())
                .text_size(px(11.5))
                .text_color(color(MUTED))
                .child(crate::format::plural(more, "more line", "more lines")),
        )
    })
    .into_any_element()
}

fn row(number: Option<usize>, sign: char, text: String, fill: u32, ink: u32, language: &str) -> Div {
    let runs = crate::syntax::highlight(language, &text);
    div()
        .flex()
        .min_w_0()
        .bg(color(fill))
        .text_color(color(ink))
        .child(
            div()
                .w(px(34.))
                .flex_none()
                .flex()
                .justify_end()
                .pr(px(8.))
                .text_color(color(0xAEAEB2))
                .children(number.map(|n| n.to_string())),
        )
        .child(div().w(px(12.)).flex_none().child(sign.to_string()))
        .child(
            div()
                // Changed lines read by their fill; the code keeps its colours.
                .when(sign != ' ', |d| d.text_color(color(SOFT)))
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(super::review::styled(&text, &runs)),
        )
}

fn unified(line: &Line, language: &str) -> Div {
    match line {
        Line::Hunk(text) => row(None, ' ', text.clone(), 0xF2F2F6, MUTED, "text"),
        Line::Same(n, text) => row(Some(*n), ' ', text.clone(), WHITE, SOFT, language),
        Line::Removed(n, text) => row(Some(*n), '-', text.clone(), 0xFCE9E8, 0xB3261E, language),
        Line::Added(n, text) => row(Some(*n), '+', text.clone(), 0xE6F4EA, 0x1F6B33, language),
    }
}

fn half(line: Option<&Line>, language: &str) -> Div {
    div().flex_1().min_w_0().overflow_hidden().child(match line {
        Some(line) => unified(line, language),
        None => div().h_full().bg(color(FIGURE)),
    })
}

/// The lines side by side: removed lines beside the added lines that
/// replace them, unchanged lines on both sides.
fn pairs(lines: &[Line]) -> Vec<(Option<&Line>, Option<&Line>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        match &lines[i] {
            Line::Removed(..) | Line::Added(..) => {
                let removed: Vec<&Line> = lines[i..]
                    .iter()
                    .take_while(|l| matches!(l, Line::Removed(..)))
                    .collect();
                let after = i + removed.len();
                let added: Vec<&Line> = lines[after..]
                    .iter()
                    .take_while(|l| matches!(l, Line::Added(..)))
                    .collect();
                for n in 0..removed.len().max(added.len()) {
                    out.push((removed.get(n).copied(), added.get(n).copied()));
                }
                i = after + added.len();
            }
            line @ Line::Hunk(_) => {
                out.push((Some(line), None));
                i += 1;
            }
            line => {
                out.push((Some(line), Some(line)));
                i += 1;
            }
        }
    }
    out
}

/// The image format a picture's name says it is.
pub fn image_format(name: &str) -> Option<ImageFormat> {
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit_once('.')?.1;
    Some(match ext {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        "webp" => ImageFormat::Webp,
        "bmp" => ImageFormat::Bmp,
        _ => return None,
    })
}

/// Pictures for the images the state holds, made once each.
pub fn pictures(state: &State, cache: &mut HashMap<String, Arc<Image>>) {
    let Some(detail) = state.open_detail() else { return };
    for file in &detail.attachments {
        let key = image_key(&detail.view.note.id, file);
        if cache.contains_key(&key) {
            continue;
        }
        if let (Some(bytes), Some(format)) = (state.images.get(&key), image_format(&file.name)) {
            cache.insert(key, Arc::new(Image::from_bytes(format, bytes.to_vec())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Line, diff_lines, pairs};

    #[test]
    fn a_diff_numbers_its_lines() {
        let lines = diff_lines(crate::fixture::MERGE_DIFF);
        assert!(matches!(&lines[0], Line::Hunk(h) if h.starts_with("@@ -41,9 +41,12 @@")));
        assert!(matches!(&lines[1], Line::Same(41, t) if t.contains("for key in keys")));
        assert!(matches!(&lines[2], Line::Removed(42, _)));
        assert!(matches!(&lines[3], Line::Added(42, _)));
        assert!(matches!(&lines[6], Line::Added(45, t) if t.trim() == "};"));
        let paired = pairs(&lines);
        assert_eq!(paired.len(), 6);
        assert!(matches!(
            paired[2],
            (Some(Line::Removed(42, _)), Some(Line::Added(42, _)))
        ));
        assert!(matches!(paired[3], (None, Some(Line::Added(43, _)))));
    }
}
