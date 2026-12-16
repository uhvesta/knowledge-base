//! The open note: its title, status and tags, its body drawn from markdown
//! (Mermaid flowcharts included), and the footer under it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use gpui_kit::component::input::{Textarea, TextareaState};

use super::{FOOTER, Workspace};
use crate::assets::icon;
use crate::backend::Detail;
use crate::format::{self, plural};
use crate::markdown::{Block, Direction, Flowchart, Link, Shape, Span, plain};
use crate::model::{Action, NoteMode, State, status_label};
use crate::theme::*;
use kb_core::{Thread, ThreadState};

/// What the note's view keeps between frames: its scroll, and which pills
/// are open.
#[derive(Default)]
pub struct Sections {
    pub scroll: ScrollHandle,
    /// Pills opened to read, by note id and pill id. They stay compacted
    /// in the note.
    pub pills: HashSet<(String, String)>,
    /// Headings folded shut, by note id and the heading's text. Folding is
    /// only how the note is shown; nothing in it changes.
    pub folded: HashSet<(String, String)>,
}

impl Sections {
    fn is_open(&self, note: &str, pill: &str) -> bool {
        self.pills.contains(&(note.to_string(), pill.to_string()))
    }

    fn is_folded(&self, note: &str, heading: &str) -> bool {
        self.folded.contains(&(note.to_string(), heading.to_string()))
    }

    /// Folds the section under a heading, or opens it again. Only the view
    /// changes: the note stays as it is.
    pub fn toggle_fold(&mut self, note: &str, heading: &str) {
        let key = (note.to_string(), heading.to_string());
        if !self.folded.remove(&key) {
            self.folded.insert(key);
        }
    }
}

/// How deep pills open inside pills before the rest stay closed.
const DEEPEST: usize = 8;

#[allow(clippy::too_many_arguments)]
pub fn view(
    state: &State,
    blocks: Option<Rc<Vec<Block>>>,
    marks: &HashMap<usize, Vec<Mark>>,
    source: Option<&Entity<TextareaState>>,
    editing: Option<&super::edit::BlockEditor>,
    pictures: &HashMap<String, std::sync::Arc<Image>>,
    sections: &Sections,
    todo_input: Option<&Entity<gpui_kit::component::input::InputState>>,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    if let (Some(detail), Some(input), true) = (state.open_detail(), source, state.source()) {
        return div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(bar(state, detail, cx))
            .child(
                div()
                    .id("source")
                    .test_support()
                    .aria_label(detail.view.note.title.clone())
                    .flex_1()
                    .min_h_0()
                    .px(px(56.))
                    .pt(px(24.))
                    .child(
                        div().max_w(px(720.)).w_full().h_full().mx_auto().child(
                            Textarea::new(input)
                                .accessibility_id("source-input")
                                .aria_label("Markdown source")
                                .appearance(false)
                                .h_full()
                                .font_family(mono())
                                .text_size(px(13.))
                                .line_height(relative(1.65))
                                .text_color(color(TEXT)),
                        ),
                    ),
            )
            .child(footer(state))
            .into_any_element();
    }
    let detail = state.open_detail();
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
            let mut body: Vec<AnyElement> = Vec::with_capacity(blocks.len() + 1);
            let mode = state.note_mode();
            let edit = mode == NoteMode::Preview;
            // An archived note can't be selected to comment on, either.
            let open = (!state.read_only()).then_some(id.as_str());
            let editing = editing.filter(|e| e.note == note.id && edit);
            // The to-do list shows at the top, so its section in the body
            // doesn't show again where it is. With to-do lists switched
            // off it's ordinary text, drawn where it sits.
            let todos_on = state.library.as_ref().is_none_or(|l| l.settings.todos);
            // The pill the finished to-dos went into heads the list, and
            // opens in it.
            let mut todo_pills: Vec<AnyElement> = Vec::new();
            if todos_on && !detail.todo_pills.is_empty() {
                let pills: Vec<(String, String)> = detail
                    .todo_pills
                    .iter()
                    .map(|p| (p.id.clone(), p.label.clone()))
                    .collect();
                todo_pills.push(pill_row(&id, &pills, sections, cx));
                for (pill, _) in &pills {
                    if sections.is_open(&id, pill) {
                        todo_pills.push(pill_box(state, detail, pill, 0, pictures, sections, cx));
                    }
                }
            }
            let todo_card = super::inspector::todos(state, detail, state.read_only(), todo_input, todo_pills, cx);
            let hidden = if todos_on { todo_section(&blocks) } else { 0..0 };
            let start_todo = (todos_on
                && !state.read_only()
                && detail.todos.is_empty()
                && detail.todo_pills.is_empty()
                && todo_input.is_none())
            .then(|| {
                div()
                    .id("add-todo")
                    .test_support()
                    .role(Role::Button)
                    .aria_label("Add to-do")
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_color(color(LINK))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.start_todo(window, cx)))
                    .child(svg().path(icon("plus")).size(px(10.)).text_color(color(LINK)))
                    .child("To-do")
            });
            // The level of the heading folded shut that the blocks are
            // under, while they are.
            let mut folded_under: Option<u8> = None;
            for (index, block) in blocks.iter().enumerate() {
                let heading = match block {
                    Block::Heading { level, spans } => Some((*level, plain(spans).trim().to_string())),
                    _ => None,
                };
                if let Some(under) = folded_under {
                    match &heading {
                        Some((level, _)) if *level <= under => folded_under = None,
                        _ => continue,
                    }
                }
                if hidden.contains(&index) {
                    continue;
                }
                let drawn = draw_block(
                    state, detail, index, block, marks, editing, edit, open, pictures, sections, cx,
                );
                let drawn = match (&heading, drawn) {
                    (Some((level, text)), Some(drawn)) if !text.is_empty() => {
                        let folded = sections.is_folded(&id, text);
                        if folded {
                            folded_under = Some(*level);
                        }
                        Some(fold_row(&id, index, text, folded, drawn, cx))
                    }
                    (_, drawn) => drawn,
                };
                body.extend(drawn);
                // A pill opened to read shows under the block it's in.
                for pill in crate::markdown::pills_in(block) {
                    if sections.is_open(&id, &pill) {
                        body.push(pill_box(state, detail, &pill, 0, pictures, sections, cx));
                    }
                }
            }
            if edit {
                match editing.filter(|e| e.index >= blocks.len()) {
                    Some(editor) => body.push(super::edit::field(editor)),
                    None => body.push(super::edit::end(blocks.len(), blocks.is_empty(), cx)),
                }
            } else if state.read_only() {
                body.insert(0, archived_banner(&id, cx));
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
                        .child(div().child(meta))
                        .children(start_todo),
                )
                .children(todo_card)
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
        .when_some(detail, |d, detail| d.child(bar(state, detail, cx)))
        .child(
            div().flex_1().min_h_0().relative().flex().flex_col().child(
                div()
                    .id("note-scroll")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&sections.scroll)
                    .px(px(56.))
                    .pt(px(36.))
                    .pb(px(56.))
                    .child(content),
            ),
        )
        .child(footer(state))
        .into_any_element()
}

/// A heading with the chevron that folds the section under it: shown while
/// the pointer is over the heading, and always once it's folded.
fn fold_row(
    note: &str,
    index: usize,
    heading: &str,
    folded: bool,
    drawn: AnyElement,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let (note, key) = (note.to_string(), heading.to_string());
    let group = SharedString::from(format!("heading-{index}"));
    div()
        .relative()
        .group(group.clone())
        .child(drawn)
        .child(
            div()
                .id(SharedString::from(format!("fold-heading-{index}")))
                .test_support()
                .role(Role::Button)
                .aria_label(if folded {
                    format!("Unfold {heading}")
                } else {
                    format!("Fold {heading}")
                })
                .aria_expanded(!folded)
                .absolute()
                .left(px(-22.))
                .top_0()
                .bottom_0()
                .w(px(18.))
                .flex()
                .items_end()
                .justify_center()
                .pb(px(5.))
                .cursor_pointer()
                .when(!folded, |d| d.opacity(0.).group_hover(group, |s| s.opacity(1.)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.sections.toggle_fold(&note, &key);
                    cx.notify();
                }))
                .child(
                    svg()
                        .path(icon(if folded { "chevron-right" } else { "chevron-down" }))
                        .size(px(10.))
                        .text_color(color(MUTED)),
                ),
        )
        .into_any_element()
}

/// Which blocks are the note's `## Todo` section: its heading and what's
/// under it, up to the next heading as big or bigger.
fn todo_section(blocks: &[Block]) -> Range<usize> {
    let Some(start) = blocks.iter().position(|b| {
        matches!(b, Block::Heading { level: 2, spans }
            if plain(spans).trim().eq_ignore_ascii_case(kb_core::TODO_HEADING))
    }) else {
        return 0..0;
    };
    let end = blocks[start + 1..]
        .iter()
        .position(|b| matches!(b, Block::Heading { level, .. } if *level <= 2))
        .map_or(blocks.len(), |p| start + 1 + p);
    start..end
}

/// One block of the note as drawn; `None` for a first heading that repeats
/// the title.
#[allow(clippy::too_many_arguments)]
fn draw_block(
    state: &State,
    detail: &Detail,
    index: usize,
    block: &Block,
    marks: &HashMap<usize, Vec<Mark>>,
    editing: Option<&super::edit::BlockEditor>,
    edit: bool,
    open: Option<&str>,
    pictures: &HashMap<String, std::sync::Arc<Image>>,
    sections: &Sections,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let note = &detail.view.note;
    let id = note.id.clone();
    if let Some(editor) = editing.filter(|e| e.index == index) {
        return Some(super::edit::field(editor));
    }
    // The title shows above; a first heading that repeats it doesn't.
    if index == 0
        && let Block::Heading { level: 1, spans } = block
        && plain(spans).trim().eq_ignore_ascii_case(note.title.trim())
    {
        return None;
    }
    let drawn = if let Block::Attachment { name, caption } = block {
        super::attachments::figure(state, detail, name, caption.as_deref(), pictures, cx)
    } else if let Some(pills) = crate::markdown::only_pills(block) {
        pill_row(&id, &pills, sections, cx)
    } else {
        let marks = marks.get(&index).map_or(&[][..], Vec::as_slice);
        self::block(open, edit, index, block, marks, cx)
    };
    // Code, a table or a picture inside a selection is selected whole.
    let whole = block_spans(block).is_none()
        && marks
            .get(&index)
            .is_some_and(|m| m.iter().any(|m| m.kind == MarkKind::Selection));
    let drawn = if whole {
        div()
            .relative()
            .child(drawn)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(4.))
                    .bg(color(SELECTED_TEXT))
                    .opacity(0.55),
            )
            .into_any_element()
    } else {
        drawn
    };
    let drawn = if edit {
        super::edit::editable(index, drawn, cx)
    } else {
        drawn
    };
    Some(drawn)
}

/// The strip over the note: its type, and the switch between its source
/// and how it renders.
fn bar(state: &State, detail: &Detail, cx: &mut Context<Workspace>) -> impl IntoElement {
    let note = &detail.view.note;
    div()
        .h(px(40.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(28.))
        .border_b_1()
        .border_color(color(PALETTE_LINE))
        .text_size(px(12.))
        .text_color(color(MUTED))
        .when_some(note.kind.clone(), |d, kind| {
            d.child(
                div()
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(px(5.))
                    .bg(color(TYPE_FILL))
                    .text_color(color(TYPE_TEXT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(kind),
            )
        })
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(if state.read_only() {
                    "Archived · read only"
                } else {
                    match state.note_mode() {
                        NoteMode::Source => "Markdown source · saved as you type",
                        NoteMode::Preview => "Source preview · click any part to edit it",
                        NoteMode::Rendered => "Rendered view · select text to comment",
                    }
                }),
        )
        .child(div().flex_1())
        .when(!state.read_only() && state.note_mode() != NoteMode::Source, |d| {
            let note = note.id.clone();
            d.child(
                div()
                    .id("compact-note")
                    .test_support()
                    .role(Role::Button)
                    .aria_label("Compact everything so far")
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|style| style.bg(color(HOVER)).text_color(color(TEXT)))
                    .child("Compact")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.send(Action::Apply(kb_core::ops::Op::compact_all(note.clone(), None)), cx)
                    })),
            )
        })
        .when(!state.read_only(), |d| {
            d.child(div().flex().p(px(2.)).rounded(px(7.)).bg(color(SEGMENTED)).children(
                NoteMode::ALL.into_iter().map(|mode| {
                    let id = match mode {
                        NoteMode::Source => "view-source",
                        NoteMode::Preview => "view-preview",
                        NoteMode::Rendered => "view-rendered",
                    };
                    super::comments::segment(
                        id,
                        mode.label().into(),
                        state.note_mode() == mode,
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.set_mode(mode, cx)),
                    )
                }),
            ))
        })
}

fn small_button(
    id: String,
    label: &'static str,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .px(px(8.))
        .py(px(2.))
        .rounded(px(5.))
        .bg(color(CODE_FILL))
        .text_size(px(12.))
        .text_color(color(MUTED))
        .hover(|style| style.bg(color(HOVER)).text_color(color(TEXT)))
        .cursor_pointer()
        .child(label)
        .on_click(click)
        .into_any_element()
}

/// Opens a pill of the open note to read, or closes it. Neither changes
/// the note.
fn toggle_pill(this: &mut Workspace, pill: &str) {
    let Some(note) = this
        .store
        .with_state(|s| s.open_detail().map(|d| d.view.note.id.clone()))
    else {
        return;
    };
    let key = (note, pill.to_string());
    if !this.sections.pills.remove(&key) {
        this.sections.pills.insert(key);
    }
}

/// A paragraph made only of pills: each one drawn as a pill to click.
fn pill_row(note: &str, pills: &[(String, String)], sections: &Sections, cx: &mut Context<Workspace>) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .gap(px(8.))
        .mt(px(4.))
        .children(pills.iter().map(|(id, label)| {
            let open = sections.is_open(note, id);
            let pill = id.clone();
            div()
                .id(SharedString::from(format!("pill-{id}")))
                .test_support()
                .role(Role::Button)
                .aria_label(SharedString::from(label.clone()))
                .aria_expanded(open)
                .max_w_full()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(4.))
                .rounded_full()
                .border_1()
                .border_color(color(if open { NODE_BORDER } else { CONTROL }))
                .bg(color(CODE_FILL))
                .text_size(px(13.))
                .text_color(color(SOFT))
                .cursor_pointer()
                .hover(|style| style.bg(color(HOVER)).text_color(color(TEXT)))
                .child(
                    svg()
                        .path(icon(if open { "chevron-down" } else { "chevron-right" }))
                        .flex_none()
                        .size(px(10.))
                        .text_color(color(MUTED)),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(label.clone()),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    toggle_pill(this, &pill);
                    cx.notify();
                }))
        }))
        .into_any_element()
}

/// An open pill: the text it points to, drawn under the block it's in, with
/// the ways to close it or put the text back in the note. Pills inside it
/// open the same way, one level at a time.
fn pill_box(
    state: &State,
    detail: &Detail,
    pill: &str,
    depth: usize,
    pictures: &HashMap<String, std::sync::Arc<Image>>,
    sections: &Sections,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let note = detail.view.note.id.clone();
    let read_only = state.read_only();
    let close = {
        let pill = pill.to_string();
        small_button(
            format!("close-pill-{pill}"),
            "Close",
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                toggle_pill(this, &pill);
                cx.notify();
            }),
        )
    };
    let uncompact = (!read_only).then(|| {
        let (note, pill) = (note.clone(), pill.to_string());
        small_button(
            format!("uncompact-{pill}"),
            "Uncompact",
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.sections.pills.remove(&(note.clone(), pill.clone()));
                this.send(
                    Action::Apply(kb_core::ops::Op::Uncompact {
                        note: note.clone(),
                        which: pill.clone(),
                    }),
                    cx,
                )
            }),
        )
    });
    let mut items: Vec<AnyElement> = Vec::new();
    match detail.compacted.get(pill) {
        None => items.push(
            div()
                .text_size(px(13.))
                .text_color(color(MUTED))
                .child("The text this pill points to isn't in the vault.")
                .into_any_element(),
        ),
        Some(text) => {
            for (index, block) in crate::markdown::parse(text).iter().enumerate() {
                items.push(if let Block::Attachment { name, caption } = block {
                    super::attachments::figure(state, detail, name, caption.as_deref(), pictures, cx)
                } else if let Some(pills) = crate::markdown::only_pills(block) {
                    pill_row(&note, &pills, sections, cx)
                } else {
                    self::block(None, false, index, block, &[], cx)
                });
                if depth < DEEPEST {
                    for inner in crate::markdown::pills_in(block) {
                        if sections.is_open(&note, &inner) {
                            items.push(pill_box(state, detail, &inner, depth + 1, pictures, sections, cx));
                        }
                    }
                }
            }
        }
    }
    let lines = detail.compacted.get(pill).map_or(0, |t| t.lines().count());
    div()
        .id(SharedString::from(format!("pill-open-{pill}")))
        .test_support()
        .flex()
        .flex_col()
        .gap(px(14.))
        .pl(px(14.))
        .border_l_2()
        .border_color(color(HAIRLINE))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .text_color(color(MUTED))
                .child(format!("Compacted · {}", plural(lines, "line", "lines")))
                .child(div().flex_1())
                .child(close)
                .children(uncompact),
        )
        .children(items)
        .into_any_element()
}

/// Over an archived note: why it can't be changed, and the way back.
fn archived_banner(note: &str, cx: &mut Context<Workspace>) -> AnyElement {
    let note = note.to_string();
    let colors = status(kb_core::Status::Archived);
    div()
        .id("archived-banner")
        .test_support()
        .role(Role::Status)
        .aria_label("This note is archived")
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(8.))
        .bg(color(colors.fill))
        .text_size(px(13.))
        .text_color(color(colors.text))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child("This note is archived. You can read it, but it can't be changed until you unarchive it."),
        )
        .child(
            div()
                .id("unarchive")
                .test_support()
                .role(Role::Button)
                .aria_label("Unarchive")
                .flex_none()
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .bg(color(WHITE))
                .border_1()
                .border_color(color(CONTROL))
                .text_color(color(TEXT))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .hover(|s| s.bg(color(HOVER)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.send(Action::Apply(kb_core::ops::Op::Unarchive { note: note.clone() }), cx)
                }))
                .child("Unarchive"),
        )
        .into_any_element()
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

/// A paragraph's text with its links and nothing else, for text that
/// isn't the note's own, such as a comment.
pub(super) fn inline(id: impl Into<ElementId>, spans: &[Span], cx: &mut Context<Workspace>) -> AnyElement {
    let decor = Decor {
        marks: &[],
        select: None,
    };
    text(id, spans, FontWeight::NORMAL, false, false, decor, cx)
}

/// The colour of each thread that isn't resolved, by its id, in the
/// order the panel lists them.
pub(super) fn thread_hues(threads: &[Thread]) -> HashMap<String, Hue> {
    threads
        .iter()
        .filter(|t| t.state != ThreadState::Resolved)
        .enumerate()
        .map(|(n, t)| (t.id.clone(), hue(n)))
        .collect()
}

/// The marks on each block of the open note: where its open threads'
/// passages are, and the text being selected.
pub(super) fn marks(
    blocks: &[Block],
    threads: &[Thread],
    picked: Option<&str>,
    selection: Option<&Selection>,
) -> HashMap<usize, Vec<Mark>> {
    let texts: Vec<Option<String>> = blocks.iter().map(|b| block_spans(b).map(plain)).collect();
    let hues = thread_hues(threads);
    let mut marks: HashMap<usize, Vec<Mark>> = HashMap::new();
    for thread in threads
        .iter()
        .filter(|t| t.state == ThreadState::Open && t.code.is_none())
    {
        let Some(hue) = hues.get(&thread.id).copied() else {
            continue;
        };
        // A passage that ran across blocks is marked by its first part.
        let quote = thread.quote.split("\n\n").next().unwrap_or_default();
        let found = texts.iter().enumerate().find_map(|(index, text)| {
            let start = text.as_deref()?.find(quote)?;
            Some((index, start..start + quote.len()))
        });
        if let Some((index, range)) = found {
            marks.entry(index).or_default().push(Mark {
                range,
                kind: MarkKind::Thread {
                    id: thread.id.clone(),
                    hue,
                    picked: picked == Some(thread.id.as_str()),
                },
            });
        }
    }
    if let Some(selection) = selection {
        let (first, last) = selection.blocks();
        for (index, text) in texts.iter().enumerate().take(last + 1).skip(first) {
            // A block with no text of its own, such as code or a table,
            // is selected whole when the selection runs across it.
            let len = text.as_ref().map_or(usize::MAX, String::len);
            if let Some(range) = selection.range_in(index, len) {
                marks.entry(index).or_default().push(Mark {
                    range,
                    kind: MarkKind::Selection,
                });
            }
        }
    }
    marks
}

/// The text of a block that's drawn as one run of text.
pub(super) fn block_spans(block: &Block) -> Option<&[Span]> {
    match block {
        Block::Heading { spans, .. }
        | Block::Paragraph(spans)
        | Block::Quote(spans)
        | Block::Item { spans, .. }
        | Block::Task { spans, .. } => Some(spans),
        _ => None,
    }
}

/// A passage drawn over a block's text: a comment's quote, or the text
/// being selected.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Mark {
    /// Bytes of the block's plain text.
    pub range: Range<usize>,
    pub kind: MarkKind,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum MarkKind {
    Thread { id: String, hue: Hue, picked: bool },
    Selection,
}

/// What a block's text carries besides its own styles.
#[derive(Clone, Copy)]
struct Decor<'a> {
    marks: &'a [Mark],
    /// The block's index, when its text can be selected to comment on.
    select: Option<usize>,
}

/// Something in a line of text that reacts to a click.
enum Target {
    Link(Link),
    Thread(String),
}

/// A line of styled text, with its links and comment passages clickable.
/// Runs set their own font, so the block's weight is passed in rather than
/// inherited.
fn text(
    id: impl Into<ElementId>,
    spans: &[Span],
    weight: FontWeight,
    muted: bool,
    struck: bool,
    decor: Decor<'_>,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let mut string = String::new();
    let mut runs = Vec::with_capacity(spans.len());
    let mut targets: Vec<(Range<usize>, Target)> = Vec::new();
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
        let file = matches!(link, Some(Link::File(_) | Link::Pill(_)));
        let base = if muted { MUTED } else { TEXT };
        if span.style.badge {
            font.weight = FontWeight::BOLD;
        }
        let ink = match &link {
            Some(Link::File(_)) if span.style.badge => WHITE,
            Some(Link::File(_) | Link::Pill(_)) => base,
            Some(_) => LINK,
            None => base,
        };
        let fill = if let Some(Link::Pill(_)) = &link {
            Some(color(CODE_FILL).into())
        } else if let Some(Link::File(name)) = &link {
            Some(
                color(if span.style.badge {
                    super::attachments::badge_fill(kb_core::AttachmentKind::of(name))
                } else {
                    0xF0F0F3
                })
                .into(),
            )
        } else {
            span.style.code.then(|| color(CODE_FILL).into())
        };
        runs.push(TextRun {
            len: span.text.len(),
            font,
            color: color(ink).into(),
            background_color: fill,
            underline: (link.is_some() && !file).then(|| UnderlineStyle {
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
            targets.push((start..string.len(), Target::Link(link)));
        }
    }
    let marks: Vec<&Mark> = decor
        .marks
        .iter()
        .filter(|m| m.range.start < m.range.end && m.range.end <= string.len())
        .collect();
    for mark in &marks {
        if let MarkKind::Thread { id, .. } = &mark.kind {
            targets.push((mark.range.clone(), Target::Thread(id.clone())));
        }
    }
    let runs = paint_marks(runs, &marks);
    let styled = StyledText::new(string).with_runs(runs);
    let layout = styled.layout().clone();
    let workspace = cx.entity().downgrade();
    let targets = Rc::new(targets);
    // Follows the link or picks the thread at both ends of a click.
    let follow = {
        let targets = targets.clone();
        move |down: usize, up: usize, cx: &mut App| {
            let Some((_, target)) = targets
                .iter()
                .find(|(range, _)| range.contains(&down) && range.contains(&up))
            else {
                return;
            };
            match target {
                Target::Link(Link::Url(url)) => cx.open_url(url),
                Target::Link(Link::File(name)) => {
                    if let Some(workspace) = workspace.upgrade() {
                        workspace.update(cx, |this, cx| this.send(Action::PickAttachment(Some(name.clone())), cx));
                    }
                }
                Target::Link(Link::Note(title)) => {
                    if let Some(workspace) = workspace.upgrade() {
                        workspace.update(cx, |this, cx| this.send(Action::Follow(title.clone()), cx));
                    }
                }
                Target::Link(Link::Pill(pill)) => {
                    if let Some(workspace) = workspace.upgrade() {
                        workspace.update(cx, |this, cx| {
                            toggle_pill(this, pill);
                            cx.notify();
                        });
                    }
                }
                Target::Thread(thread) => {
                    if let Some(workspace) = workspace.upgrade() {
                        workspace.update(cx, |this, cx| this.send(Action::PickThread(Some(thread.clone())), cx));
                    }
                }
            }
        }
    };
    let ranges: Vec<Range<usize>> = targets.iter().map(|(range, _)| range.clone()).collect();
    let inner = if ranges.is_empty() {
        div().child(styled).into_any_element()
    } else if decor.select.is_some() {
        // The block's own mouse handlers below tell a click from a drag, so
        // the text only shows the hand over what can be clicked.
        InteractiveText::new(id, styled)
            .on_click(ranges, |_, _, _| {})
            .into_any_element()
    } else {
        let follow = follow.clone();
        let clicks = ranges.clone();
        InteractiveText::new(id, styled)
            .on_click(ranges, move |index, _, cx| {
                let at = clicks[index].start;
                follow(at, at, cx)
            })
            .into_any_element()
    };
    let Some(block) = decor.select else {
        return inner;
    };
    let index_at = |layout: &TextLayout, at: Point<Pixels>| match layout.index_for_position(at) {
        Ok(i) | Err(i) => i,
    };
    let (down, moved, up) = (layout.clone(), layout.clone(), layout);
    div()
        .id(SharedString::from(format!("text-{block}")))
        .test_support()
        .cursor(CursorStyle::IBeam)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                let at = index_at(&down, event.position);
                let point = down.position_for_index(at).unwrap_or(event.position);
                this.selection = Some(Selection::new(block, at, point));
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            if event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            // A drag that started in any block carries on into this one.
            if let Some(selection) = this.selection.as_mut().filter(|s| s.at.is_none()) {
                let head = (block, index_at(&moved, event.position));
                if head != selection.head {
                    selection.head = head;
                    selection.head_at = moved.position_for_index(head.1).unwrap_or(event.position);
                    cx.notify();
                }
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseUpEvent, _, cx| {
                let at = index_at(&up, event.position);
                let pressed = this
                    .selection
                    .as_ref()
                    .filter(|s| s.anchor.0 == block && s.at.is_none())
                    .map(|s| s.anchor.1);
                if let Some(selection) = this.selection.as_mut().filter(|s| s.at.is_none()) {
                    selection.head = (block, at);
                    selection.head_at = up.position_for_index(at).unwrap_or(event.position);
                }
                this.end_selection(cx);
                // A press and release on the same character, give or take
                // the one beside it, is a click.
                if let Some(down) = pressed.filter(|down| down.abs_diff(at) <= 1) {
                    let follow = follow.clone();
                    cx.defer(move |cx| follow(down, at, cx));
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseUpEvent, _, cx| {
                // Let go between blocks or past the text: the selection
                // ends where the drag last was. Only the block it started
                // in answers, since every other block hears this too.
                if this
                    .selection
                    .as_ref()
                    .is_some_and(|s| s.anchor.0 == block && s.at.is_none())
                {
                    this.end_selection(cx);
                }
            }),
        )
        .child(inner)
        .into_any_element()
}

/// Text being selected in the open note, to copy, comment on or compact:
/// from where the drag started to where it is, each a block and a byte of
/// that block's plain text. It can run across any number of blocks.
#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    pub anchor: (usize, usize),
    pub head: (usize, usize),
    anchor_at: Point<Pixels>,
    head_at: Point<Pixels>,
    /// Where the selection starts in the window, once the mouse is up.
    pub at: Option<Point<Pixels>>,
}

impl Selection {
    fn new(block: usize, at: usize, point: Point<Pixels>) -> Selection {
        Selection {
            anchor: (block, at),
            head: (block, at),
            anchor_at: point,
            head_at: point,
            at: None,
        }
    }

    /// Where it starts and ends, in reading order.
    pub fn ends(&self) -> ((usize, usize), (usize, usize)) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    /// The first and last blocks it touches.
    pub fn blocks(&self) -> (usize, usize) {
        let (start, end) = self.ends();
        (start.0, end.0)
    }

    /// The part of block `index`, whose text is `len` bytes, that's
    /// selected; `None` if none of it is.
    pub fn range_in(&self, index: usize, len: usize) -> Option<Range<usize>> {
        let (start, end) = self.ends();
        if index < start.0 || index > end.0 {
            return None;
        }
        let from = if index == start.0 { start.1.min(len) } else { 0 };
        let to = if index == end.0 { end.1.min(len) } else { len };
        (from < to).then_some(from..to)
    }
}

impl Workspace {
    /// Finishes a drag across the note's text: keeps it, with a place for
    /// its toolbar, or drops it if nothing was selected.
    fn end_selection(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = self.selection.as_mut().filter(|s| s.at.is_none()) else {
            return;
        };
        if selection.anchor == selection.head {
            self.selection = None;
        } else {
            let start = if selection.anchor <= selection.head {
                selection.anchor_at
            } else {
                selection.head_at
            };
            selection.at = Some(start);
        }
        cx.notify();
    }
}

/// The colours of a comment's passage, picked by its place among the
/// note's open threads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Hue {
    pub fill: u32,
    pub line: u32,
}

const HUES: [Hue; 5] = [
    Hue {
        fill: 0xFFF1B8,
        line: 0xF2C200,
    },
    Hue {
        fill: 0xECE6FA,
        line: 0x8A63D2,
    },
    Hue {
        fill: 0xDDF3E4,
        line: 0x2E9E57,
    },
    Hue {
        fill: 0xFFE6D9,
        line: 0xE5732E,
    },
    Hue {
        fill: 0xDCEBFA,
        line: 0x3D8BD9,
    },
];

pub(super) fn hue(n: usize) -> Hue {
    HUES[n % HUES.len()]
}

/// Splits the runs where marks start and end, and colours the pieces under
/// each mark. The selection, listed last, wins over a comment's passage.
fn paint_marks(runs: Vec<TextRun>, marks: &[&Mark]) -> Vec<TextRun> {
    if marks.is_empty() {
        return runs;
    }
    let mut cuts: Vec<usize> = marks.iter().flat_map(|m| [m.range.start, m.range.end]).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = Vec::with_capacity(runs.len() + cuts.len());
    let mut start = 0;
    for run in runs {
        let end = start + run.len;
        let mut from = start;
        for cut in cuts.iter().copied().filter(|&c| c > start && c < end).chain([end]) {
            let mut piece = run.clone();
            piece.len = cut - from;
            let over = marks.iter().filter(|m| m.range.start <= from && from < m.range.end);
            if let Some(mark) = over.max_by_key(|m| matches!(m.kind, MarkKind::Selection)) {
                match &mark.kind {
                    MarkKind::Selection => piece.background_color = Some(color(SELECTED_TEXT).into()),
                    MarkKind::Thread { hue, picked, .. } => {
                        piece.background_color = Some(color(hue.fill).into());
                        piece.underline = Some(UnderlineStyle {
                            thickness: px(if *picked { 3. } else { 2. }),
                            color: Some(color(hue.line).into()),
                            wavy: false,
                        });
                    }
                }
            }
            out.push(piece);
            from = cut;
        }
        start = end;
    }
    out
}

/// One block of a note's body. With no `note`, it's read-only: an earlier
/// version, say, where ticking a task would mean nothing. With `edit` (in
/// source preview) its tasks tick; without, its text can be selected to
/// comment on.
pub(super) fn block(
    note: Option<&str>,
    edit: bool,
    index: usize,
    block: &Block,
    marks: &[Mark],
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let id = |kind: &str| SharedString::from(format!("{kind}-{index}"));
    let decor = Decor {
        marks,
        select: note.filter(|_| !edit).map(|_| index),
    };
    // Only source preview changes the note; rendered is for reading.
    let ticks = note.filter(|_| edit);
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
                .child(text(id("h"), spans, FontWeight::SEMIBOLD, false, false, decor, cx))
                .into_any_element()
        }
        Block::Paragraph(spans) => div()
            .mt(px(4.))
            .text_size(px(14.))
            .line_height(relative(1.6))
            .child(text(id("p"), spans, FontWeight::NORMAL, false, false, decor, cx))
            .into_any_element(),
        Block::Quote(spans) => div()
            .pl(px(12.))
            .border_l_2()
            .border_color(color(CONTROL))
            .text_size(px(14.))
            .line_height(relative(1.6))
            .child(text(id("q"), spans, FontWeight::NORMAL, true, false, decor, cx))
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
                    .child(text(id("li"), spans, FontWeight::NORMAL, false, false, decor, cx)),
            )
            .into_any_element(),
        Block::Task {
            line,
            done,
            depth,
            spans,
        } => {
            let toggle = ticks.map(|note| {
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
                .child(div().flex_1().min_w_0().child(text(
                    id("task"),
                    spans,
                    FontWeight::NORMAL,
                    *done,
                    *done,
                    decor,
                    cx,
                )))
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
        Block::Flowchart { chart, .. } => figure(index, chart, note.is_some(), cx).into_any_element(),
        Block::Rule => div().h(px(1.)).my(px(6.)).bg(color(HAIRLINE)).into_any_element(),
        Block::Attachment { name, caption } => div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(10.))
            .border_1()
            .border_color(color(FIGURE_BORDER))
            .bg(color(FIGURE))
            .text_size(px(12.5))
            .child(super::attachments::badge(name, None))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
            .when_some(caption.clone(), |d, caption| {
                d.child(div().text_size(px(12.)).text_color(color(MUTED)).child(caption))
            })
            .into_any_element(),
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

fn figure(index: usize, chart: &Flowchart, editable: bool, cx: &mut Context<Workspace>) -> impl IntoElement {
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
                .child("Rendered natively from a mermaid block")
                .when(editable, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("edit-source-{index}")))
                            .test_support()
                            .role(Role::Button)
                            .aria_label("Edit source")
                            .cursor_pointer()
                            .text_color(color(LINK))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_mode(NoteMode::Source, cx)))
                            .child("Edit source"),
                    )
                }),
        )
}
