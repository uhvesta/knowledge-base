//! A file as the review left it: the whole file, with added lines green,
//! removed ones red and still there to read, syntax coloured. Drag down
//! the line numbers and press + to comment on lines; each thread shows
//! under its last line, as a chat.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::diff::{
    Diff, DiffAnnotation, DiffChangeIndicator, DiffDecoration, DiffFile, DiffHoverHighlight, DiffHunkSeparator,
    DiffLinePosition, DiffLineRange, DiffMode, DiffSide, DiffSpanHighlight, DiffState,
};
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{FIND, Shown, Workbench, ago, icons, markdown};
use crate::api::{Change, Comment, Meta, Side, Status, Verdict};
use crate::model::{Action, Composer, State, Tab, Text};
use crate::theme::*;

/// The file as a patch with every line in it, or the file alone when the
/// review doesn't change it. `None` while it's still being read.
pub fn diff_file(path: &str, change: Option<&Change>, text: &Text) -> Option<Result<DiffFile, String>> {
    let language = kb_app::syntax::language(path);
    let head = match text.head.as_ref()? {
        Ok(head) => head,
        Err(e) => return Some(Err(e.clone())),
    };
    let Some(change) = change else {
        return Some(Ok(DiffFile::unchanged(path.to_string(), head).with_language(language)));
    };
    let base = match text.base.as_ref()? {
        Ok(base) => base,
        Err(e) => return Some(Err(e.clone())),
    };
    let patch = patch(path, change, base, head);
    if patch.is_empty() {
        return Some(Ok(DiffFile::unchanged(path.to_string(), head).with_language(language)));
    }
    Some(
        DiffFile::parse(&patch)
            .map_err(|e| format!("rb couldn't show this file's changes ({e})."))
            .and_then(|files| {
                files
                    .into_iter()
                    .next()
                    .ok_or_else(|| "Nothing changed here.".to_string())
            })
            .map(|file| file.with_language(language)),
    )
}

/// A unified diff of `base` to `head` with all of both in it.
pub fn patch(path: &str, change: &Change, base: &str, head: &str) -> String {
    let diff = similar::TextDiff::from_lines(base, head);
    let mut hunks = String::new();
    for hunk in diff.unified_diff().context_radius(1 << 20).iter_hunks() {
        hunks.push_str(&hunk.to_string());
    }
    if hunks.is_empty() {
        return hunks;
    }
    let old = change.from.as_deref().unwrap_or(path);
    let (from, to) = match change.status {
        Status::Added => ("/dev/null".to_string(), format!("b/{path}")),
        Status::Deleted => (format!("a/{path}"), "/dev/null".to_string()),
        _ => (format!("a/{old}"), format!("b/{path}")),
    };
    format!("diff --git a/{old} b/{path}\n--- {from}\n+++ {to}\n{hunks}")
}

/// A line, and the bytes of a match in it.
pub type Match = (DiffLinePosition, std::ops::Range<usize>);

/// Where `query` shows in the file, in the order the editor shows its
/// lines: each line and the bytes of the match in it. Plain text, and
/// with an ASCII query, any case, as VS Code's find starts.
pub fn find(file: &DiffFile, query: &str) -> Vec<Match> {
    if query.is_empty() {
        return Vec::new();
    }
    let fold = query.is_ascii();
    let needle = if fold {
        query.to_ascii_lowercase()
    } else {
        query.to_string()
    };
    let mut found = Vec::new();
    for (position, text) in file.source_lines() {
        let hay = if fold {
            text.to_ascii_lowercase()
        } else {
            text.to_string()
        };
        let mut from = 0;
        while let Some(at) = hay[from..].find(&needle) {
            let start = from + at;
            found.push((position.clone(), start..start + needle.len()));
            from = start + needle.len().max(1);
        }
    }
    found
}

/// The match the find bar is on, of `count`.
pub fn current(at: i64, count: usize) -> usize {
    if count == 0 {
        0
    } else {
        at.rem_euclid(count as i64) as usize
    }
}

fn diff_side(side: Side) -> DiffSide {
    match side {
        Side::Head => DiffSide::Modified,
        Side::Base => DiffSide::Original,
    }
}

/// Makes each pane's diff when its file has been read, and again when it
/// changes; drops those no pane shows.
/// A pane's file, its text's key, and its diff once both sides are read.
type Wanted = ((usize, String), String, Option<Result<DiffFile, String>>);

pub fn sync(workbench: &mut Workbench, cx: &mut Context<Workbench>) {
    let wanted: Vec<Wanted> = workbench.read(|state| {
        state
            .panes
            .iter()
            .enumerate()
            .filter_map(|(i, pane)| match pane.shown()? {
                Tab::File(path) => {
                    let text = state.texts.get(path)?;
                    let change = state.detail().and_then(|d| d.change(path));
                    let key = format!(
                        "{}|{}|{}",
                        text.hash,
                        text.head.as_ref().map_or(0, |t| t.as_ref().map_or(1, |s| s.len() + 2)),
                        text.base.as_ref().map_or(0, |t| t.as_ref().map_or(1, |s| s.len() + 2)),
                    );
                    let fresh = workbench.diffs.get(&(i, path.clone())).is_none_or(|s| s.key != key);
                    Some((
                        (i, path.clone()),
                        key,
                        fresh.then(|| diff_file(path, change, text)).flatten(),
                    ))
                }
                Tab::Context => None,
            })
            .collect()
    });
    let keep: Vec<(usize, String)> = wanted.iter().map(|(at, _, _)| at.clone()).collect();
    workbench.diffs.retain(|at, _| keep.contains(at));
    for (at, key, file) in wanted {
        let Some(Ok(file)) = file else { continue };
        let state = match workbench.diffs.get(&at) {
            // The same file again: kept where it was scrolled.
            Some(shown) => {
                let state = shown.state.clone();
                state.update(cx, |s, cx| s.set_files([file], cx));
                state
            }
            None => cx.new(|cx| {
                DiffState::new([file], cx)
                    .with_mode(DiffMode::Unified)
                    .with_context_lines(None)
                    .with_syntax_highlighter(highlights)
            }),
        };
        workbench.diffs.insert(at, Shown { key, state });
    }
}

pub fn view(
    workbench: &Workbench,
    state: &State,
    pane: usize,
    path: &str,
    _window: &mut Window,
    cx: &mut Context<Workbench>,
) -> impl IntoElement {
    let text = state.texts.get(path);
    let change = state.detail().and_then(|d| d.change(path));
    let failed = text.and_then(|t| match (&t.head, &t.base) {
        (Some(Err(e)), _) | (_, Some(Err(e))) => Some(e.clone()),
        _ => None,
    });
    let header = breadcrumbs(path, change, cx);
    let shown = workbench.diffs.get(&(pane, path.to_string()));
    // The find bar sits over the focused editor, as VS Code's.
    let find = state.find.as_ref().filter(|_| pane == state.focused);
    let matches = match (find, shown) {
        (Some(find), Some(shown)) => shown
            .state
            .read(cx)
            .files()
            .first()
            .map(|file| self::find(file, &find.query))
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let body: AnyElement = match (failed, shown) {
        (Some(why), _) => message(why),
        (None, Some(shown)) => {
            code(workbench, state, path, shown, find.map(|f| (&matches[..], f.at)), cx).into_any_element()
        }
        (None, None) => message(format!("Reading {path}…")),
    };
    div()
        .id(SharedString::from(format!("code-{pane}")))
        .test_support()
        .relative()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(header)
        .child(body)
        .when_some(find, |d, find| d.child(find_bar(workbench, find, matches.len(), cx)))
}

/// The find bar: the field, where it is in the matches, and the arrows.
fn find_bar(
    workbench: &Workbench,
    find: &crate::model::Find,
    count: usize,
    cx: &mut Context<Workbench>,
) -> impl IntoElement {
    let summary = if find.query.is_empty() {
        String::new()
    } else if count == 0 {
        "No results".to_string()
    } else {
        format!("{} of {count}", current(find.at, count) + 1)
    };
    let arrow = |id: &'static str, label: &'static str, glyph: &'static str, by: i32| {
        div()
            .id(id)
            .test_support()
            .role(Role::Button)
            .aria_label(label)
            .w(px(22.))
            .h(px(22.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_pointer()
            .hover(|s| s.bg(color(HOVER)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.send(Action::FindMove(by), cx)))
            .child(icons::glyph(glyph, ICON))
    };
    div()
        .id("find")
        .test_support()
        .role(Role::Search)
        .aria_label("Find in file")
        .key_context(FIND)
        .absolute()
        .top(px(22.))
        .right(px(18.))
        .w(px(380.))
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(4.))
        .rounded(px(8.))
        .bg(color(WIDGET))
        .border_1()
        .border_color(color(0x454545))
        .shadow_lg()
        .font_family(kb_app::theme::sans())
        .text_size(px(12.5))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Input::new(&workbench.find).id("find-field").aria_label("Find")),
        )
        .child(
            div()
                .id("find-count")
                .test_support()
                .flex_none()
                .min_w(px(64.))
                .text_color(color(if count == 0 && !find.query.is_empty() {
                    DELETED
                } else {
                    MUTED
                }))
                .child(summary),
        )
        .child(arrow("find-previous", "Previous match", "arrow-up", -1))
        .child(arrow("find-next", "Next match", "arrow-down", 1))
        .child(
            div()
                .id("find-close")
                .test_support()
                .role(Role::Button)
                .aria_label("Close find")
                .w(px(22.))
                .h(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(color(HOVER)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(Action::Dismiss, cx)))
                .child(icons::glyph("close", ICON)),
        )
}

fn breadcrumbs(path: &str, change: Option<&Change>, cx: &mut Context<Workbench>) -> AnyElement {
    let parts: Vec<&str> = path.split('/').collect();
    let last = parts.len() - 1;
    let path_for_seen = path.to_string();
    let seen = change.is_some_and(|c| c.seen);
    div()
        .id("breadcrumbs")
        .flex_none()
        .h(px(22.))
        .flex()
        .items_center()
        .pl(px(16.))
        .pr(px(12.))
        .text_size(px(13.))
        .text_color(alpha(0xCCCCCC, 0.8))
        .children(parts.iter().enumerate().flat_map(|(i, part)| {
            let mut bits = Vec::new();
            if i == last {
                bits.push(div().mr(px(4.)).child(icons::file(path)).into_any_element());
            }
            bits.push(
                div()
                    .px(px(2.))
                    .rounded(px(3.))
                    .hover(|s| s.text_color(color(TEXT)))
                    .child(part.to_string())
                    .into_any_element(),
            );
            if i < last {
                bits.push(
                    div()
                        .mx(px(2.))
                        .child(icons::glyph("chevron-right", MUTED))
                        .into_any_element(),
                );
            }
            bits
        }))
        .child(div().flex_1())
        .when_some(change, |d, change| {
            d.child(
                div()
                    .id("mark-seen")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(if seen { "Seen" } else { "Mark as seen" })
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(6.))
                    .h(px(20.))
                    .rounded(px(4.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .hover(|s| s.bg(alpha(0xFFFFFF, 0.1)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.send(Action::MarkSeen(vec![path_for_seen.clone()], seen), cx)
                    }))
                    .child(icons::glyph(
                        if seen { "pass" } else { "check" },
                        if seen { ADDED } else { ICON_DIM },
                    ))
                    .child(if seen {
                        format!("{} · Seen", change.status.letter())
                    } else {
                        format!("{} · Mark as Seen", change.status.letter())
                    }),
            )
        })
        .into_any_element()
}

fn message(text: String) -> AnyElement {
    div()
        .flex_1()
        .p(px(20.))
        .text_color(color(MUTED))
        .child(text)
        .into_any_element()
}

fn code(
    workbench: &Workbench,
    state: &State,
    path: &str,
    shown: &Shown,
    found: Option<(&[Match], i64)>,
    cx: &mut Context<Workbench>,
) -> impl IntoElement {
    let highlights: Vec<DiffSpanHighlight> = match found {
        Some((matches, at)) => {
            let here = current(at, matches.len());
            matches
                .iter()
                .enumerate()
                .map(|(i, (position, span))| {
                    DiffSpanHighlight::new(position.clone(), span.clone()).with_background(if i == here {
                        alpha(0x9E6A03, 0.85)
                    } else {
                        alpha(0xEA5C00, 0.33)
                    })
                })
                .collect()
        }
        None => Vec::new(),
    };
    let comments: Vec<Comment> = state
        .detail()
        .map(|d| {
            d.comments
                .iter()
                .filter(|c| c.path == path && !c.resolved)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let composer = state.composer.clone().filter(|c| c.path == path);
    let mut annotations: Vec<DiffAnnotation> = comments
        .iter()
        .map(|c| {
            DiffAnnotation::line(
                SharedString::from(format!("thread-{}", c.id)),
                DiffLinePosition::new(path.to_string(), diff_side(c.side), c.line as usize),
            )
        })
        .collect();
    let mut decorations: Vec<DiffDecoration> = comments
        .iter()
        .map(|c| {
            DiffDecoration::new(DiffLineRange::new(
                path.to_string(),
                diff_side(c.side),
                c.first() as usize,
                c.line as usize,
            ))
            .with_background(alpha(0xE2C08D, 0.10))
        })
        .collect();
    if let Some(c) = composer.as_ref().filter(|c| c.reply_to.is_none()) {
        annotations.push(DiffAnnotation::line(
            "composer",
            DiffLinePosition::new(path.to_string(), diff_side(c.side), c.line as usize),
        ));
        decorations.push(
            DiffDecoration::new(DiffLineRange::new(
                path.to_string(),
                diff_side(c.side),
                c.from as usize,
                c.line as usize,
            ))
            .with_background(alpha(ACCENT, 0.18)),
        );
    }
    let threads: Rc<HashMap<String, Comment>> =
        Rc::new(comments.into_iter().map(|c| (format!("thread-{}", c.id), c)).collect());
    let field = workbench.composer.as_ref().map(|f| f.input.clone());
    let composer = Rc::new(composer);
    let me = cx.entity().downgrade();
    let add = cx.entity().downgrade();
    div()
        .id("code")
        .test_support()
        .flex_1()
        .min_h_0()
        .font_family(kb_app::theme::mono())
        .text_size(px(12.))
        .child(
            Diff::new(&shown.state)
                .size_full()
                .header_visible(false)
                .hunk_separator(DiffHunkSeparator::LineInfo)
                .change_indicator(DiffChangeIndicator::Bars)
                .hover_highlight(DiffHoverHighlight::LineNumber)
                .annotations(annotations)
                .decorations(decorations)
                .span_highlights(highlights)
                .render_annotation(move |annotation, _, _| {
                    let id = annotation.id().to_string();
                    if id == "composer" {
                        return match (&*composer, &field) {
                            (Some(c), Some(field)) => composer_card(c, field, None, me.clone()).into_any_element(),
                            _ => div().into_any_element(),
                        };
                    }
                    match threads.get(&id) {
                        Some(comment) => {
                            let replying = composer.as_ref().as_ref().filter(|c| c.reply_to == Some(comment.id));
                            thread(comment, replying.map(|c| (c, field.clone())), me.clone()).into_any_element()
                        }
                        None => div().into_any_element(),
                    }
                })
                .on_add_annotation(move |range, _, cx| {
                    let side = match range.side() {
                        DiffSide::Original => Side::Base,
                        DiffSide::Modified => Side::Head,
                    };
                    let (from, line) = if range.end_side() == range.side() {
                        (range.start().min(range.end()), range.start().max(range.end()))
                    } else {
                        (range.start(), range.start())
                    };
                    let path = range.path().to_string();
                    add.update(cx, |this, cx| {
                        this.send(
                            Action::StartComment {
                                path,
                                side,
                                from: from as u32,
                                line: line as u32,
                            },
                            cx,
                        )
                    })
                    .ok();
                }),
        )
}

/// One message of a thread, as a chat bubble.
fn message_bubble(
    id: String,
    author: &str,
    body: &str,
    at: u64,
    meta: Option<&Meta>,
    resolves: bool,
    workbench: &WeakEntity<Workbench>,
) -> impl IntoElement {
    let agent = meta.is_some_and(|m| m.id().is_some())
        || !author.contains('@') && (author.to_lowercase().contains("claude") || author.ends_with("agent"));
    let chip = meta
        .and_then(|m| m.id())
        .map(|session| session_chip(format!("chip-{id}"), session, workbench));
    div()
        .id(SharedString::from(id))
        .test_support()
        .aria_label(format!("{author}: {body}"))
        .flex()
        .gap(px(8.))
        .child(markdown::avatar(author, 22.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .items_baseline()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(color(BRIGHT))
                                .child(author.to_string()),
                        )
                        .when(agent, |d| {
                            d.child(
                                div()
                                    .px(px(4.))
                                    .rounded(px(3.))
                                    .bg(color(0x3A3D41))
                                    .text_size(px(10.))
                                    .child("agent"),
                            )
                        })
                        .children(chip)
                        .when(resolves, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(3.))
                                    .text_size(px(11.))
                                    .text_color(color(ADDED))
                                    .child("✓ Resolved this"),
                            )
                        })
                        .child(div().text_size(px(11.)).text_color(color(MUTED)).child(ago(at))),
                )
                .child(
                    div()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .bg(color(if agent { BUBBLE } else { BUBBLE_MINE }))
                        .child(markdown::view(body)),
                ),
        )
}

/// A chip naming the agent session that wrote a message. A click opens
/// the session's card, the same one the pull request view shows.
fn session_chip(key: String, session: &str, workbench: &WeakEntity<Workbench>) -> impl IntoElement {
    let hue = super::pull::sessions::hue(session);
    let workbench = workbench.clone();
    let session = session.to_string();
    div()
        .id(SharedString::from(key))
        .test_support()
        .role(Role::Button)
        .aria_label(format!("Agent session {session}"))
        .flex_none()
        .px(px(6.))
        .rounded_full()
        .border_1()
        .border_color(alpha(hue, 0.5))
        .bg(alpha(hue, 0.14))
        .text_size(px(10.5))
        .font_family(kb_app::theme::mono())
        .text_color(color(BRIGHT))
        .cursor_pointer()
        .hover(|s| s.bg(alpha(hue, 0.26)))
        .child(crate::api::short_id(&session))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            let action = Action::ShowSession(Some(session.clone()));
            workbench.update(cx, |this, cx| this.send(action, cx)).ok();
        })
}

fn card() -> Div {
    div()
        .my(px(6.))
        .ml(px(8.))
        .mr(px(14.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(12.))
        .rounded(px(8.))
        .bg(color(WIDGET))
        .border_1()
        .border_color(color(0x3C3C3C))
        .font_family(kb_app::theme::sans())
        .text_size(px(13.))
        .line_height(relative(1.45))
        .text_color(color(TEXT))
}

fn thread(
    comment: &Comment,
    replying: Option<(&Composer, Option<Entity<gpui_kit::component::input::TextareaState>>)>,
    workbench: WeakEntity<Workbench>,
) -> impl IntoElement {
    let id = comment.id;
    let send = |action: Action| {
        let workbench = workbench.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            let action = action.clone();
            workbench.update(cx, |this, cx| this.send(action, cx)).ok();
        }
    };
    card()
        .id(SharedString::from(format!("thread-{id}")))
        .test_support()
        .role(Role::Group)
        .aria_label(format!("Comment on {}", comment.place()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(11.5))
                .text_color(color(MUTED))
                .child(format!("{} · {}", comment.path, comment.place()))
                .when(comment.outdated, |d| d.child("· outdated"))
                .when(comment.new, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("new-{id}")))
                            .test_support()
                            .aria_label("New to you")
                            .px(px(6.))
                            .rounded(px(3.))
                            .bg(alpha(LINK, 0.18))
                            .text_color(color(LINK))
                            .child("New"),
                    )
                })
                .when(comment.suggested, |d| {
                    let (label, tone) = match comment.verdict {
                        Some(Verdict::Accepted) => ("Self-review · accepted", ADDED),
                        Some(Verdict::Dismissed) => ("Self-review · dismissed", FAINT),
                        None => ("Self-review · waiting for you", MODIFIED),
                    };
                    d.child(
                        div()
                            .id(SharedString::from(format!("verdict-{id}")))
                            .test_support()
                            .aria_label(label)
                            .ml_auto()
                            .px(px(6.))
                            .rounded(px(3.))
                            .bg(alpha(tone, 0.16))
                            .text_color(color(tone))
                            .child(label),
                    )
                }),
        )
        .child(message_bubble(
            format!("comment-{id}"),
            &comment.author,
            &comment.body,
            comment.at,
            comment.meta.as_ref(),
            false,
            &workbench,
        ))
        .children(comment.replies.iter().enumerate().map(|(n, r)| {
            message_bubble(
                format!("reply-{id}-{n}"),
                &r.author,
                &r.body,
                r.at,
                r.meta.as_ref(),
                r.resolves,
                &workbench,
            )
        }))
        .map(|d| match replying {
            Some((composer, Some(field))) => d.child(composer_card(composer, &field, Some(id), workbench.clone())),
            _ if comment.suggested && comment.verdict.is_none() => d.child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(primary_button(
                        format!("accept-{id}"),
                        "Accept",
                        send(Action::Judge(id, Some(Verdict::Accepted))),
                    ))
                    .child(button(
                        format!("dismiss-{id}"),
                        "Dismiss",
                        send(Action::Judge(id, Some(Verdict::Dismissed))),
                    ))
                    .child(button(
                        format!("reply-button-{id}"),
                        "Reply",
                        send(Action::StartReply(id)),
                    ))
                    .when(comment.new, |d| {
                        d.child(button(format!("ack-{id}"), "Ack", send(Action::Ack(id, false))))
                    }),
            ),
            _ => d.child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(button(
                        format!("reply-button-{id}"),
                        "Reply",
                        send(Action::StartReply(id)),
                    ))
                    .when(comment.new, |d| {
                        d.child(button(format!("ack-{id}"), "Ack", send(Action::Ack(id, false))))
                    })
                    .child(button(
                        format!("resolve-{id}"),
                        "Resolve",
                        send(Action::Resolve(id, true)),
                    ))
                    .when(comment.suggested, |d| {
                        d.child(button(
                            format!("undo-verdict-{id}"),
                            "Undo Accept",
                            send(Action::Judge(id, None)),
                        ))
                    }),
            ),
        })
}

fn composer_card(
    composer: &Composer,
    field: &Entity<gpui_kit::component::input::TextareaState>,
    reply_to: Option<u64>,
    workbench: WeakEntity<Workbench>,
) -> impl IntoElement {
    let send = {
        let workbench = workbench.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            workbench.update(cx, |this, cx| this.send(Action::Send, cx)).ok();
        }
    };
    let cancel = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
        workbench.update(cx, |this, cx| this.send(Action::Dismiss, cx)).ok();
    };
    let what = if composer.from == composer.line {
        format!("line {}", composer.line)
    } else {
        format!("lines {} to {}", composer.from, composer.line)
    };
    let inner = div()
        .id("composer")
        .test_support()
        .key_context(super::COMPOSER)
        .flex()
        .flex_col()
        .gap(px(8.))
        .when(reply_to.is_none(), |d| {
            d.child(
                div()
                    .text_size(px(11.5))
                    .text_color(color(MUTED))
                    .child(format!("Comment on {} · {what}", composer.path)),
            )
        })
        .child(
            div()
                .min_h(px(64.))
                .rounded(px(4.))
                .bg(color(INPUT))
                .border_1()
                .border_color(color(FOCUS))
                .child(Textarea::new(field).min_h(px(64.)).max_h(px(260.)).appearance(false)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(11.5))
                        .text_color(color(MUTED))
                        .child("Markdown · ⌘Enter to send"),
                )
                .child(button("composer-cancel".to_string(), "Cancel", cancel))
                .child(primary_button(
                    "composer-send".to_string(),
                    if composer.sending {
                        "Sending…"
                    } else if reply_to.is_some() {
                        "Reply"
                    } else {
                        "Comment"
                    },
                    send,
                )),
        );
    match reply_to {
        Some(_) => inner.into_any_element(),
        None => card().child(inner).into_any_element(),
    }
}

fn button(
    id: String,
    label: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(SharedString::from(id))
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .h(px(24.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(3.))
        .bg(color(0x313131))
        .border_1()
        .border_color(color(0x3C3C3C))
        .text_size(px(12.))
        .cursor_pointer()
        .hover(|s| s.bg(color(0x3C3C3C)))
        .on_click(on_click)
        .child(label)
}

fn primary_button(
    id: String,
    label: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(SharedString::from(id))
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .h(px(24.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(px(3.))
        .bg(color(ACCENT))
        .text_color(color(BRIGHT))
        .text_size(px(12.))
        .cursor_pointer()
        .hover(|s| s.bg(color(0x026EC1)))
        .on_click(on_click)
        .child(label)
}
