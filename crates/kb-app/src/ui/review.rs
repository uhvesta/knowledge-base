//! An attached diff on a screen of its own: a patch, a code file's last
//! change or a pull request, highlighted, unified or side by side. Select
//! lines (drag down their numbers) and press + to comment on them; each
//! open thread shows under its lines, and in the comments panel beside.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::diff::{
    Diff, DiffAnnotation, DiffDecoration, DiffFile, DiffLinePosition, DiffLineRange, DiffMode, DiffParseOptions,
    DiffSide, DiffState,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_core::attachments::code::Source;
use kb_core::{CodeAnchor, Side, Thread, ThreadState};

use super::Workspace;
use super::note::thread_hues;
use crate::backend::actor_name;
use crate::model::{Action, Review, State};
use crate::syntax::{self, Token};
use crate::theme::*;

/// How a token of code is coloured, in every diff the app shows.
pub fn paint(token: Token) -> HighlightStyle {
    let ink = |hex: u32| HighlightStyle {
        color: Some(color(hex).into()),
        ..HighlightStyle::default()
    };
    match token {
        Token::Keyword => ink(0xAD3DA4),
        Token::String | Token::Code => ink(0xC41A16),
        Token::Comment => HighlightStyle {
            font_style: Some(FontStyle::Italic),
            ..ink(0x707F8C)
        },
        Token::Number => ink(0x1C00CF),
        Token::Type => ink(0x0B4F79),
        Token::Function => ink(0x326D74),
        Token::Key => ink(0x3F6E74),
        Token::Heading => HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..ink(0x0B4F79)
        },
        Token::Marker => ink(0xAD3DA4),
        Token::Link => ink(LINK),
        Token::Emphasis => HighlightStyle {
            font_weight: Some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        },
    }
}

/// The diff's runs of `text` in `language`, coloured.
pub fn highlights(language: &str, text: &str) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    syntax::highlight(language, text)
        .into_iter()
        .map(|(range, token)| (range, paint(token)))
        .collect()
}

/// `text` with its runs coloured, for a line of a diff the app draws itself.
pub fn styled(text: &str, runs: &[(std::ops::Range<usize>, Token)]) -> StyledText {
    let runs: Vec<_> = runs
        .iter()
        .filter(|(range, _)| {
            range.end <= text.len() && text.is_char_boundary(range.start) && text.is_char_boundary(range.end)
        })
        .map(|(range, token)| (range.clone(), paint(*token)))
        .collect();
    StyledText::new(text.to_string()).with_highlights(runs)
}

/// The open diff, as the window holds it: its state, made again only when
/// its text changes.
pub struct Shown {
    note: String,
    name: String,
    text: String,
    split: bool,
    focus: Option<CodeAnchor>,
    pub state: Entity<DiffState>,
    /// The diff couldn't be read as a patch.
    pub unreadable: Option<String>,
}

fn side(side: Side) -> DiffSide {
    match side {
        Side::Old => DiffSide::Original,
        Side::New => DiffSide::Modified,
    }
}

fn anchor_side(side: DiffSide) -> Side {
    match side {
        DiffSide::Original => Side::Old,
        DiffSide::Modified => Side::New,
    }
}

/// The lines a selection covers, as a comment's anchor.
pub fn anchor(range: &DiffLineRange) -> CodeAnchor {
    let (start, end) = if range.end_side() == range.side() {
        (range.start().min(range.end()), range.start().max(range.end()))
    } else {
        (range.start(), range.start())
    };
    CodeAnchor {
        attachment: None,
        path: range.path().to_string(),
        side: anchor_side(range.side()),
        start,
        end,
    }
}

impl Workspace {
    /// Keeps the open diff's state in step with the review: made when its
    /// text comes, switched between unified and split, and scrolled to a
    /// thread's lines once it's picked.
    pub(super) fn sync_review(&mut self, cx: &mut Context<Self>) {
        let want = self.store.with_state(|s| {
            let review = s.review.as_ref().filter(|_| s.route == crate::model::Route::Diff)?;
            let diff = review.diff.as_ref()?;
            let same = self
                .review
                .as_ref()
                .is_some_and(|r| r.note == review.note && r.name == review.name && r.text == diff.text);
            Some((
                (!same).then(|| (review.note.clone(), review.name.clone(), diff.text.clone())),
                review.split,
                review.focus.clone(),
            ))
        });
        let Some((fresh, split, focus)) = want else {
            return;
        };
        let mode = if split { DiffMode::Split } else { DiffMode::Unified };
        if let Some((note, name, text)) = fresh {
            let (files, unreadable) = match DiffFile::parse_with(&text, DiffParseOptions::new().truncated_hunks(true)) {
                Ok(files) if !files.is_empty() => (files, None),
                Ok(_) => (Vec::new(), Some("This diff has no changes to show.".to_string())),
                Err(error) => (Vec::new(), Some(format!("This doesn't read as a diff: {error}."))),
            };
            let state = cx.new(|cx| {
                DiffState::new(files, cx)
                    .with_mode(mode)
                    .with_context_lines(Some(4))
                    .with_syntax_highlighter(highlights)
            });
            self.review = Some(Shown {
                note,
                name,
                text,
                split,
                focus: None,
                state,
                unreadable,
            });
        }
        let Some(shown) = self.review.as_mut() else { return };
        if shown.split != split {
            shown.split = split;
            shown.state.update(cx, |state, cx| state.set_mode(mode, cx));
        }
        if shown.focus != focus {
            shown.focus = focus.clone();
            if let Some(focus) = focus {
                let at = DiffLinePosition::new(focus.path.clone(), side(focus.side), focus.start);
                shown.state.update(cx, |state, cx| state.scroll_to_line(at, cx));
            }
        }
    }

    /// Starts a comment on lines of the open diff: the panel opens with a
    /// field for it, quoting them.
    pub(super) fn comment_on_lines(&mut self, range: &DiffLineRange, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Action::StartCodeComment(anchor(range)), cx);
        if self.read(|s| s.comments.code.is_some()) {
            self.open_composer(window, cx);
        }
    }
}

/// The threads on this diff, open ones first, in the panel's order.
pub fn threads<'a>(threads: &'a [Thread], review: &Review) -> Vec<&'a Thread> {
    threads
        .iter()
        .filter(|t| {
            t.code
                .as_ref()
                .is_some_and(|c| c.attachment.as_deref() == Some(review.name.as_str()))
        })
        .collect()
}

pub fn view(state: &State, review: &Review, shown: Option<&Shown>, cx: &mut Context<Workspace>) -> impl IntoElement {
    let file = state
        .open_detail()
        .and_then(|d| d.attachments.iter().find(|a| a.name == review.name));
    let diff = review.diff.as_ref();
    let title = diff.map_or_else(|| review.name.clone(), |d| d.title.clone());
    let (added, removed) = diff.map_or((0, 0), |d| count(&d.text));
    let detail = diff.map(|d| d.detail.clone()).unwrap_or_default();
    let pull = diff.is_some_and(|d| d.source == Source::Pull);
    let url = diff.and_then(|d| d.url.clone());
    let header = div()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(16.))
        .py(px(10.))
        .border_b_1()
        .border_color(color(PALETTE_LINE))
        .child(
            div()
                .id("review-back")
                .test_support()
                .role(Role::Button)
                .aria_label("Back to the note")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .h(px(26.))
                .px(px(8.))
                .rounded(px(6.))
                .text_size(px(12.))
                .text_color(color(MUTED))
                .cursor_pointer()
                .hover(|s| s.bg(color(HOVER)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::ShowNote, cx)))
                .child("‹ Note"),
        )
        .when_some(file, |d, file| d.child(super::attachments::file_badge(file, None)))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(1.))
                .child(
                    div()
                        .id("review-title")
                        .test_support()
                        .aria_label(title.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.5))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(color(MUTED))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(detail),
                ),
        )
        .when(diff.is_some(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(4.))
                    .font_family(mono())
                    .text_size(px(11.5))
                    .child(div().text_color(color(0x1F8A3E)).child(format!("+{added}")))
                    .child(div().text_color(color(DANGER)).child(format!("−{removed}"))),
            )
        })
        .child(div().flex_1())
        .when_some(url, |d, url| {
            d.child(small_button("review-open", "Open on GitHub", move |_, _, cx| {
                cx.open_url(&url)
            }))
        })
        .when(pull, |d| {
            d.child(small_button(
                "review-refresh",
                if review.loading { "Fetching…" } else { "Fetch again" },
                cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::RefreshDiff, cx)),
            ))
        })
        .child(
            div()
                .flex()
                .flex_none()
                .p(px(2.))
                .rounded(px(7.))
                .bg(color(SEGMENTED))
                .text_size(px(12.))
                .child(super::comments::segment(
                    "review-unified",
                    "Unified".into(),
                    !review.split,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::SplitReview(false), cx)),
                ))
                .child(super::comments::segment(
                    "review-split",
                    "Side by side".into(),
                    review.split,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::SplitReview(true), cx)),
                )),
        );
    let body: AnyElement = match shown {
        Some(shown) if shown.note == review.note && shown.name == review.name && diff.is_some() => {
            match &shown.unreadable {
                Some(why) => message(why.clone()),
                None => code(state, review, shown, cx).into_any_element(),
            }
        }
        _ if review.loading => message(if pull {
            "Fetching the pull request's diff…".into()
        } else {
            "Reading the diff…".into()
        }),
        _ => message("This attachment has no diff to show.".into()),
    };
    div()
        .id("review")
        .test_support()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(header)
        .child(body)
        .child(
            div()
                .px(px(16.))
                .py(px(8.))
                .border_t_1()
                .border_color(color(PALETTE_LINE))
                .bg(color(INSPECTOR))
                .text_size(px(12.))
                .text_color(color(MUTED))
                .child("Drag down the line numbers to pick lines, then press + to comment on them."),
        )
}

fn code(state: &State, review: &Review, shown: &Shown, cx: &mut Context<Workspace>) -> impl IntoElement {
    let threads: Vec<Thread> = state
        .open_detail()
        .map(|d| threads(&d.threads, review).into_iter().cloned().collect())
        .unwrap_or_default();
    let hues = state.open_detail().map(|d| thread_hues(&d.threads)).unwrap_or_default();
    let open: Vec<&Thread> = threads.iter().filter(|t| t.state != ThreadState::Resolved).collect();
    let annotations: Vec<DiffAnnotation> = open
        .iter()
        .filter_map(|t| {
            let at = t.code.as_ref()?;
            Some(DiffAnnotation::line(
                SharedString::from(t.id.clone()),
                DiffLinePosition::new(at.path.clone(), side(at.side), at.end),
            ))
        })
        .collect();
    let picked = state.comments.picked.clone();
    let decorations: Vec<DiffDecoration> = open
        .iter()
        .filter_map(|t| {
            let at = t.code.as_ref()?;
            let hue = hues.get(&t.id)?;
            let alpha = if picked.as_deref() == Some(t.id.as_str()) {
                0.75
            } else {
                0.4
            };
            let mut fill: Hsla = color(hue.fill).into();
            fill.a = alpha;
            Some(
                DiffDecoration::new(DiffLineRange::new(at.path.clone(), side(at.side), at.start, at.end))
                    .with_background(fill),
            )
        })
        .collect();
    let cards: Rc<HashMap<String, Card>> = Rc::new(
        open.iter()
            .map(|t| {
                (
                    t.id.clone(),
                    Card {
                        thread: (*t).clone(),
                        line: hues.get(&t.id).map_or(MUTED, |h| h.line),
                        picked: picked.as_deref() == Some(t.id.as_str()),
                    },
                )
            })
            .collect(),
    );
    let me = cx.entity().downgrade();
    let add = cx.entity().downgrade();
    let read_only = state.read_only();
    div().id("review-code").test_support().flex_1().min_h_0().child(
        Diff::new(&shown.state)
            .size_full()
            .annotations(annotations)
            .decorations(decorations)
            .render_annotation(move |annotation, _, _| {
                let id = annotation.id().to_string();
                match cards.get(&id) {
                    Some(card) => inline_card(card, me.clone()).into_any_element(),
                    None => div().into_any_element(),
                }
            })
            .when(!read_only, |d| {
                d.on_add_annotation(move |range, window, cx| {
                    if let Some(workspace) = add.upgrade() {
                        workspace.update(cx, |this, cx| this.comment_on_lines(range, window, cx));
                    }
                })
            }),
    )
}

struct Card {
    thread: Thread,
    line: u32,
    picked: bool,
}

/// A thread under the lines it's on.
fn inline_card(card: &Card, workspace: WeakEntity<Workspace>) -> impl IntoElement {
    let thread = &card.thread;
    let id = thread.id.clone();
    let pick = {
        let workspace = workspace.clone();
        let id = id.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            if let Some(workspace) = workspace.upgrade() {
                workspace.update(cx, |this, cx| this.send(Action::PickThread(Some(id.clone())), cx));
            }
        }
    };
    let resolve = {
        let id = id.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            if let Some(workspace) = workspace.upgrade() {
                workspace.update(cx, |this, cx| {
                    this.send(
                        Action::ResolveThread {
                            thread: id.clone(),
                            resolved: true,
                        },
                        cx,
                    )
                });
            }
        }
    };
    let label = thread.code.as_ref().map(CodeAnchor::label).unwrap_or_default();
    div()
        .id(SharedString::from(format!("inline-thread-{id}")))
        .test_support()
        .role(Role::Group)
        .aria_label(format!(
            "{label}: {}",
            thread.comments.first().map_or("", |c| c.body.as_str())
        ))
        .aria_selected(card.picked)
        .my(px(6.))
        .ml(px(12.))
        .mr(px(16.))
        .max_w(px(640.))
        .relative()
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(8.))
        .p(px(10.))
        .pl(px(14.))
        .rounded(px(8.))
        .bg(color(WHITE))
        .border_1()
        .border_color(color(if card.picked { SELECTION } else { HAIRLINE }))
        .font_family(sans())
        .text_size(px(12.5))
        .line_height(relative(1.4))
        .text_color(color(TEXT))
        .cursor_pointer()
        .on_click(pick)
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(3.))
                .bg(color(card.line)),
        )
        .children(thread.comments.iter().enumerate().map(|(n, comment)| {
            let actor = comment.actor.to_string();
            let name = actor_name(&actor);
            let when = crate::format::when(comment.at, &crate::format::now());
            div()
                .id(SharedString::from(format!("inline-comment-{id}-{n}")))
                .test_support()
                .aria_label(comment.body.clone())
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .items_baseline()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(div().text_size(px(11.)).text_color(color(MUTED)).child(when)),
                )
                .child(div().child(comment.body.clone()))
        }))
        .when(thread.state != ThreadState::Resolved, |d| {
            d.child(div().flex().gap(px(8.)).child(small_button(
                SharedString::from(format!("inline-resolve-{id}")),
                "Resolve",
                resolve,
            )))
        })
}

fn small_button(
    id: impl Into<ElementId>,
    label: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .flex_none()
        .items_center()
        .h(px(26.))
        .px(px(10.))
        .rounded(px(6.))
        .bg(color(WHITE))
        .border_1()
        .border_color(color(CONTROL))
        .text_size(px(12.))
        .cursor_pointer()
        .hover(|s| s.bg(color(CHROME)))
        .on_click(on_click)
        .child(label)
}

fn message(text: String) -> AnyElement {
    div()
        .flex_1()
        .p(px(20.))
        .text_color(color(MUTED))
        .child(text)
        .into_any_element()
}

/// Lines added and removed in a patch.
fn count(text: &str) -> (usize, usize) {
    let mut counts = (0, 0);
    let mut in_hunk = false;
    for line in text.lines() {
        if line.starts_with("@@") {
            in_hunk = true;
        } else if line.starts_with("diff ") {
            in_hunk = false;
        } else if in_hunk && line.starts_with('+') {
            counts.0 += 1;
        } else if in_hunk && line.starts_with('-') {
            counts.1 += 1;
        }
    }
    counts
}
