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
use crate::model::{Action, Composer, DiffOptions, Peek, State, Tab, Text, Word};
use crate::names::{At, Said};
use crate::theme::*;

/// The file as a patch with every line in it, or the file alone when the
/// review doesn't change it. `None` while it's still being read.
pub fn diff_file(
    path: &str,
    change: Option<&Change>,
    text: &Text,
    hide_whitespace: bool,
) -> Option<Result<DiffFile, String>> {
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
    let patch = patch_with(path, change, base, head, hide_whitespace);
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
    patch_with(path, change, base, head, false)
}

/// The same, and with `hide_whitespace`, lines that differ only in their
/// spaces and tabs count as the same and show as the new side has them.
pub fn patch_with(path: &str, change: &Change, base: &str, head: &str, hide_whitespace: bool) -> String {
    let hunks = if hide_whitespace {
        hunk_ignoring_whitespace(base, head)
    } else {
        let diff = similar::TextDiff::from_lines(base, head);
        let mut hunks = String::new();
        for hunk in diff.unified_diff().context_radius(1 << 20).iter_hunks() {
            hunks.push_str(&hunk.to_string());
        }
        hunks
    };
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

/// One hunk over the whole file, matching lines with their spaces and
/// tabs taken out. Empty when nothing but whitespace changed.
fn hunk_ignoring_whitespace(base: &str, head: &str) -> String {
    let old: Vec<&str> = base.split_inclusive('\n').collect();
    let new: Vec<&str> = head.split_inclusive('\n').collect();
    let squash = |lines: &[&str]| -> Vec<String> {
        lines
            .iter()
            .map(|l| l.chars().filter(|c| !c.is_whitespace()).collect())
            .collect()
    };
    let (a, b) = (squash(&old), squash(&new));
    let ops = similar::capture_diff_slices(similar::Algorithm::Myers, &a, &b);
    let mut body = String::new();
    let mut changed = false;
    let line = |sign: char, text: &str, body: &mut String| {
        body.push(sign);
        body.push_str(text);
        if !text.ends_with('\n') {
            body.push_str("\n\\ No newline at end of file\n");
        }
    };
    for op in &ops {
        match *op {
            similar::DiffOp::Equal { new_index, len, .. } => {
                for text in &new[new_index..new_index + len] {
                    line(' ', text, &mut body);
                }
            }
            similar::DiffOp::Delete { old_index, old_len, .. } => {
                changed = true;
                for text in &old[old_index..old_index + old_len] {
                    line('-', text, &mut body);
                }
            }
            similar::DiffOp::Insert { new_index, new_len, .. } => {
                changed = true;
                for text in &new[new_index..new_index + new_len] {
                    line('+', text, &mut body);
                }
            }
            similar::DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                changed = true;
                for text in &old[old_index..old_index + old_len] {
                    line('-', text, &mut body);
                }
                for text in &new[new_index..new_index + new_len] {
                    line('+', text, &mut body);
                }
            }
        }
    }
    if !changed {
        return String::new();
    }
    let old_count: usize = ops.iter().map(|op| op.old_range().len()).sum();
    let new_count: usize = ops.iter().map(|op| op.new_range().len()).sum();
    let start = |count: usize| if count == 0 { 0 } else { 1 };
    format!(
        "@@ -{},{} +{},{} @@\n{body}",
        start(old_count),
        old_count,
        start(new_count),
        new_count
    )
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

/// A name under the pointer in an editor.
#[derive(Debug, Clone)]
pub struct Hover {
    pub pane: usize,
    pub path: String,
    pub position: DiffLinePosition,
    pub span: std::ops::Range<usize>,
    pub word: String,
    /// ⌘ (Ctrl) is down: the name is a link to its definition.
    pub link: bool,
    /// The pointer has rested on it: its card shows.
    pub card: bool,
    pub at: Point<Pixels>,
}

impl Hover {
    pub(crate) fn as_word(&self) -> Word {
        Word {
            path: self.path.clone(),
            line: self.position.line() as u32,
            word: self.word.clone(),
            side: match self.position.side() {
                DiffSide::Original => Side::Base,
                DiffSide::Modified => Side::Head,
            },
            col: Some(self.span.start as u32),
        }
    }

    pub fn same_word(&self, other: &Hover) -> bool {
        self.pane == other.pane && self.path == other.path && self.position == other.position && self.span == other.span
    }
}

/// The name at a byte of a line, and its bytes: letters, digits and `_`,
/// not starting with a digit.
pub fn word_at(text: &str, offset: usize) -> Option<(std::ops::Range<usize>, &str)> {
    let name = |c: char| c.is_alphanumeric() || c == '_';
    let mut at = offset.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| name(*c))
        .last()
        .map_or(at, |(i, _)| i);
    let end = at
        + text[at..]
            .char_indices()
            .take_while(|(_, c)| name(*c))
            .last()
            .map_or(0, |(i, c)| i + c.len_utf8());
    let word = &text[start..end];
    word.chars().next().filter(|c| !c.is_ascii_digit())?;
    Some((start..end, word))
}

/// Where a name shows in the file as a whole word, in the order the editor
/// shows its lines.
pub fn occurrences(file: &DiffFile, word: &str) -> Vec<Match> {
    let name = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = Vec::new();
    if word.is_empty() {
        return found;
    }
    for (position, text) in file.source_lines() {
        let mut from = 0;
        while let Some(at) = text[from..].find(word) {
            let start = from + at;
            let end = start + word.len();
            let before = text[..start].chars().next_back().is_some_and(name);
            let after = text[end..].chars().next().is_some_and(name);
            if !before && !after {
                found.push((position.clone(), start..end));
            }
            from = end;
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

/// Lines around each change when the editor shows changes only, as
/// GitHub's.
const CONTEXT: usize = 3;

/// Makes each pane's diff when its file has been read, and again when it
/// changes; drops those no pane shows.
/// A pane's file, its text's key, and its diff once both sides are read.
type Wanted = ((usize, String), String, Option<Result<DiffFile, String>>);

pub fn sync(workbench: &mut Workbench, cx: &mut Context<Workbench>) {
    let options = workbench.read(|state| state.diff);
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
                        "{}|{}|{}|{}|{}",
                        crate::skin::changes(),
                        options.hide_whitespace,
                        text.hash,
                        text.head.as_ref().map_or(0, |t| t.as_ref().map_or(1, |s| s.len() + 2)),
                        text.base.as_ref().map_or(0, |t| t.as_ref().map_or(1, |s| s.len() + 2)),
                    );
                    let fresh = workbench.diffs.get(&(i, path.clone())).is_none_or(|s| s.key != key);
                    Some((
                        (i, path.clone()),
                        key,
                        fresh
                            .then(|| diff_file(path, change, text, options.hide_whitespace))
                            .flatten(),
                    ))
                }
                Tab::Context => None,
            })
            .collect()
    });
    let keep: Vec<(usize, String)> = wanted.iter().map(|(at, _, _)| at.clone()).collect();
    workbench.diffs.retain(|at, _| keep.contains(at));
    let skin = crate::skin::worn();
    // Split or unified, and the whole file or its changes, as the toolbar
    // says, kept where each was scrolled.
    let mode = if options.split {
        DiffMode::Split
    } else {
        DiffMode::Unified
    };
    let context = if options.changes_only { Some(CONTEXT) } else { None };
    for shown in workbench.diffs.values() {
        let state = shown.state.clone();
        state.update(cx, |s, cx| {
            if s.mode() != mode {
                s.set_mode(mode, cx);
            }
            if s.context_lines() != context {
                s.set_context_lines(context, cx);
            }
        });
    }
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
                // It colours code beside the window's thread.
                let skin = skin.clone();
                DiffState::new([file], cx)
                    .with_mode(mode)
                    .with_context_lines(context)
                    .with_syntax_highlighter(move |language, text| {
                        crate::skin::within(&skin, || highlights(language, text))
                    })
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
    let shown = workbench.diffs.get(&(pane, path.to_string()));
    let header = breadcrumbs(
        path,
        change,
        state.diff,
        shown.map(|s| s.state.clone()),
        state.panes.len() > 1 || workbench.is_narrow(state),
        cx,
    );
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
        (None, Some(shown)) => code(
            workbench,
            state,
            pane,
            path,
            shown,
            find.map(|f| (&matches[..], f.at)),
            cx,
        )
        .into_any_element(),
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
        .when_some(
            workbench
                .hover
                .as_ref()
                .filter(|h| h.card && h.pane == pane && h.path == path),
            |d, hover| d.child(hover_card(state, hover)),
        )
}

/// The card over a name the pointer rests on: where it's defined, its
/// first line, and how to get there, as VS Code's hover.
fn hover_card(state: &State, hover: &Hover) -> impl IntoElement {
    let mut rows: Vec<AnyElement> = Vec::new();
    // What rb read this very use as, or uh did, or every definition of the
    // name: each with its kind, file, line and full name.
    let places: Vec<(String, String, u32, String)> = match state.said_of(&hover.as_word()) {
        Said::Name(_, places) => places
            .into_iter()
            .map(|At(path, line, _, kind, name)| (kind, path, line, name))
            .collect(),
        _ => {
            let symbols = state.symbols.as_ref().map(|k| k.0.clone()).unwrap_or_default();
            symbols
                .definition(&hover.path, hover.position.line() as u32, &hover.word)
                .into_iter()
                .map(|i| &symbols.symbols[i])
                .map(|s| (s.kind.clone(), s.file.clone(), s.line, s.qualified.clone()))
                .collect()
        }
    };
    if !places.is_empty() {
        for (kind, file, at, name) in places.iter().take(3) {
            let line = state
                .texts
                .get(file)
                .and_then(|t| t.head.as_ref()?.as_ref().ok())
                .and_then(|t| t.lines().nth(at.saturating_sub(1) as usize))
                .map(|l| l.trim().trim_end_matches('{').trim_end().to_string())
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| name.clone());
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .font_family(crate::skin::mono())
                            .text_size(px(12.))
                            .text_color(color(BRIGHT))
                            .child(line),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(color(MUTED))
                            .child(format!("{kind} · {file}:{at}")),
                    )
                    .into_any_element(),
            );
        }
        if places.len() > 3 {
            rows.push(
                div()
                    .text_size(px(11.))
                    .text_color(color(MUTED))
                    .child(format!("and {} more", places.len() - 3))
                    .into_any_element(),
            );
        }
    }
    let keys = if state.mac { "⌘-click" } else { "Ctrl-click" };
    let footer = format!("F12 or {keys}: go to definition");
    deferred(
        anchored()
            .position(hover.at + point(px(0.), px(14.)))
            .snap_to_window()
            .child(
                div()
                    .id("hover-card")
                    .test_support()
                    .occlude()
                    .max_w(px(520.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(8.))
                    .rounded(px(4.))
                    .bg(color(WIDGET))
                    .border_1()
                    .border_color(color(0x454545))
                    .shadow_md()
                    .children(rows)
                    .child(
                        div()
                            .pt(px(6.))
                            .border_t_1()
                            .border_color(color(0x454545))
                            .text_size(px(11.))
                            .text_color(color(MUTED))
                            .child(footer),
                    ),
            ),
    )
    .with_priority(3)
}

/// A peek under a line: a name's definitions, each with its line, as VS
/// Code's peek.
fn peek_card(peek: &Peek, texts: &[String], me: WeakEntity<Workbench>) -> impl IntoElement {
    let close = me.clone();
    let rows = peek.places.iter().zip(texts).enumerate().map(|(i, (place, text))| {
        let text = text.clone();
        let (path, line) = (place.path.clone(), place.line);
        let go = me.clone();
        div()
            .id(SharedString::from(format!("peek-{i}")))
            .test_support()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(3.))
            .cursor_pointer()
            .hover(|d| d.bg(color(HOVER)))
            .child(div().flex_none().text_color(color(BRIGHT)).child(place.name.clone()))
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(color(MUTED))
                    .child(format!("{}:{}", place.path, place.line)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_family(crate::skin::mono())
                    .text_size(px(12.))
                    .text_color(color(TEXT))
                    .child(text),
            )
            .on_click(move |_, _, cx| {
                go.update(cx, |this, cx| this.send(Action::GoToLine(path.clone(), line), cx))
                    .ok();
            })
    });
    div()
        .id("peek")
        .test_support()
        .my(px(4.))
        .flex()
        .flex_col()
        .border_t_2()
        .border_b_2()
        .border_color(color(ACCENT))
        .bg(color(0x1B2733))
        .font_family(crate::skin::sans())
        .text_size(px(12.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(10.))
                .py(px(4.))
                .bg(color(0x223040))
                .child(div().text_color(color(BRIGHT)).child(peek.title.clone()))
                .child(
                    div()
                        .id("peek-close")
                        .test_support()
                        .cursor_pointer()
                        .px(px(4.))
                        .text_color(color(MUTED))
                        .hover(|d| d.text_color(color(BRIGHT)))
                        .child("✕")
                        .on_click(move |_, _, cx| {
                            close.update(cx, |this, cx| this.send(Action::ClosePeek, cx)).ok();
                        }),
                ),
        )
        .child(div().py(px(4.)).flex().flex_col().children(rows))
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
        .font_family(crate::skin::sans())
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

/// The bar over a file: where it is, then how its changes show, as
/// GitHub's: split or unified, the changes or the whole file, whitespace,
/// the previous and next change, and Viewed.
fn breadcrumbs(
    path: &str,
    change: Option<&Change>,
    options: DiffOptions,
    diff: Option<Entity<DiffState>>,
    compact: bool,
    cx: &mut Context<Workbench>,
) -> AnyElement {
    let parts: Vec<&str> = path.split('/').collect();
    let last = parts.len() - 1;
    let path_for_seen = path.to_string();
    let seen = change.is_some_and(|c| c.seen);
    let me = cx.entity().downgrade();
    let set = |options: DiffOptions, _: &mut Context<Workbench>| {
        let me = me.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            me.update(cx, |this, cx| this.send(Action::SetDiff(options), cx)).ok();
        }
    };
    div()
        .id("breadcrumbs")
        .flex_none()
        .h(px(30.))
        .flex()
        .items_center()
        .gap(px(10.))
        .pl(px(16.))
        .pr(px(10.))
        .text_size(px(13.))
        .text_color(alpha(0xCCCCCC, 0.8))
        .border_b_1()
        .border_color(color(BORDER))
        .child(
            div()
                .flex_1()
                .min_w(px(if compact { 60. } else { 120. }))
                .overflow_hidden()
                .whitespace_nowrap()
                .flex()
                .items_center()
                .children(parts.iter().enumerate().flat_map(|(i, part)| {
                    let mut bits = Vec::new();
                    if i == last {
                        bits.push(div().flex_none().mr(px(4.)).child(icons::file(path)).into_any_element());
                    }
                    bits.push(
                        div()
                            .flex_none()
                            .px(px(2.))
                            .rounded(px(3.))
                            .hover(|s| s.text_color(color(TEXT)))
                            .child(part.to_string())
                            .into_any_element(),
                    );
                    if i < last {
                        bits.push(
                            div()
                                .flex_none()
                                .mx(px(2.))
                                .child(icons::glyph("chevron-right", MUTED))
                                .into_any_element(),
                        );
                    }
                    bits
                }))
                .when_some(change, |d, change| {
                    d.child(
                        div()
                            .flex_none()
                            .ml(px(8.))
                            .flex()
                            .gap(px(4.))
                            .text_size(px(12.))
                            .child(
                                div()
                                    .text_color(color(ADDED))
                                    .child(format!("+{}", change.added.unwrap_or(0))),
                            )
                            .child(
                                div()
                                    .text_color(color(DELETED))
                                    .child(format!("−{}", change.removed.unwrap_or(0))),
                            ),
                    )
                }),
        )
        .when_some(change, |d, _| {
            d.child(segmented(
                compact,
                [
                    ("diff-split", "Split", "split-horizontal", options.split),
                    ("diff-unified", "Unified", "diff-single", !options.split),
                ],
                [
                    set(DiffOptions { split: true, ..options }, cx),
                    set(
                        DiffOptions {
                            split: false,
                            ..options
                        },
                        cx,
                    ),
                ],
            ))
            .child(segmented(
                compact,
                [
                    ("diff-changes-only", "Changes only", "fold", options.changes_only),
                    ("diff-full-file", "Full file", "unfold", !options.changes_only),
                ],
                [
                    set(
                        DiffOptions {
                            changes_only: true,
                            ..options
                        },
                        cx,
                    ),
                    set(
                        DiffOptions {
                            changes_only: false,
                            ..options
                        },
                        cx,
                    ),
                ],
            ))
            .child(
                div()
                    .id("diff-whitespace")
                    .test_support()
                    .role(Role::CheckBox)
                    .aria_label("Hide whitespace")
                    .aria_selected(options.hide_whitespace)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(color(TEXT))
                    .cursor_pointer()
                    .on_click(set(
                        DiffOptions {
                            hide_whitespace: !options.hide_whitespace,
                            ..options
                        },
                        cx,
                    ))
                    .child(tick(options.hide_whitespace))
                    .map(|d| {
                        if compact {
                            d.child(icons::glyph("whitespace", TEXT))
                        } else {
                            d.child("Hide whitespace")
                        }
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .pl(px(10.))
                    .border_l_1()
                    .border_color(color(0x3C3C3C))
                    .child(step(
                        "previous-change",
                        "Previous Change",
                        "arrow-up",
                        diff.clone(),
                        false,
                    ))
                    .child(step("next-change", "Next Change", "arrow-down", diff.clone(), true)),
            )
        })
        .when_some(change, |d, change| {
            d.child(
                div()
                    .id("mark-seen")
                    .test_support()
                    .role(Role::CheckBox)
                    .aria_label(if seen { "Viewed" } else { "Mark as viewed" })
                    .aria_selected(seen)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .h(px(24.))
                    .rounded(px(3.))
                    .text_size(px(12.))
                    .border_1()
                    .border_color(color(if seen { ACCENT } else { 0x3C3C3C }))
                    .bg(color(if seen { ACCENT } else { 0x313131 }))
                    .text_color(color(if seen { ON_ACCENT } else { TEXT }))
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.9))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.send(Action::MarkSeen(vec![path_for_seen.clone()], seen), cx)
                    }))
                    .child(tick(seen))
                    .child(if compact {
                        "Viewed".to_string()
                    } else {
                        format!("{} · Viewed", change.status.letter())
                    }),
            )
        })
        .into_any_element()
}

/// A box to tick, VS Code's size.
fn tick(on: bool) -> impl IntoElement {
    div()
        .flex_none()
        .size(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .border_1()
        .border_color(color(if on { ON_ACCENT } else { 0x6B6B6B }))
        .when(on, |d| d.bg(color(ACCENT)))
        .when(on, |d| d.child(icons::glyph("check", ON_ACCENT).size(px(12.))))
}

/// Two buttons as one, the one that's on filled. Icons alone when
/// `compact`, for an editor beside another.
fn segmented<F>(
    compact: bool,
    parts: [(&'static str, &'static str, &'static str, bool); 2],
    clicks: [F; 2],
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    div()
        .flex_none()
        .flex()
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(5.))
        .bg(color(SEGMENTS))
        .border_1()
        .border_color(color(0x3C3C3C))
        .children(parts.into_iter().zip(clicks).map(|((id, label, icon, on), click)| {
            div()
                .id(id)
                .test_support()
                .role(Role::Button)
                .aria_label(label)
                .aria_selected(on)
                .h(px(20.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(3.))
                .text_size(px(12.))
                .text_color(color(if on { BRIGHT } else { MUTED }))
                .when(on, |d| d.bg(color(SEGMENT_ON)))
                .cursor_pointer()
                .hover(|s| s.text_color(color(TEXT)))
                .on_click(click)
                .child(icons::glyph(icon, if on { BRIGHT } else { MUTED }).size(px(13.)))
                .when(!compact, |d| d.child(label))
        }))
}

/// The arrows to the previous and next change in the file.
fn step(
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    diff: Option<Entity<DiffState>>,
    next: bool,
) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .size(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|s| s.bg(alpha(0xFFFFFF, 0.1)))
        .on_click(move |_, _, cx| {
            if let Some(diff) = &diff {
                diff.update(cx, |s, cx| if next { s.next_change(cx) } else { s.previous_change(cx) });
            }
        })
        .child(icons::glyph(icon, TEXT))
}

fn message(text: String) -> AnyElement {
    div()
        .flex_1()
        .p(px(20.))
        .text_color(color(MUTED))
        .child(text)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn code(
    workbench: &Workbench,
    state: &State,
    pane: usize,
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
    // The name last clicked, everywhere it shows, as VS Code's.
    let mut highlights = highlights;
    if let Some(word) = &state.highlight
        && let Some(file) = shown.state.read(cx).files().first()
    {
        highlights.extend(occurrences(file, &word.word).into_iter().map(|(position, span)| {
            let here = position.path().as_ref() == word.path.as_str()
                && position.side() == DiffSide::Modified
                && position.line() == word.line as usize;
            DiffSpanHighlight::new(position, span).with_background(if here {
                alpha(0x004972, 0.9)
            } else {
                alpha(0x575757, 0.72)
            })
        }));
    }
    // A name under the pointer with ⌘ down: a link.
    let link = workbench
        .hover
        .as_ref()
        .filter(|h| h.link && h.pane == pane && h.path == path);
    if let Some(hover) = link {
        highlights.push(
            DiffSpanHighlight::new(hover.position.clone(), hover.span.clone())
                .with_underline()
                .with_foreground(color(LINK)),
        );
    }
    let comments: Vec<Comment> = state
        .detail()
        .map(|d| {
            d.comments
                .iter()
                // A resolved thread stays where it is, marked, with
                // Unresolve.
                .filter(|c| c.path == path)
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
    if let Some((_, side, line)) = state.landed.as_ref().filter(|(p, ..)| p == path) {
        let line = *line as usize;
        decorations.push(
            DiffDecoration::new(DiffLineRange::new(path.to_string(), diff_side(*side), line, line))
                .with_background(alpha(0xE2C08D, 0.16)),
        );
    }
    // A definition peeked at, under the line its name is on, on its side.
    let def_peek = state.def_peek.as_ref().filter(|p| p.word.path == path);
    if let Some(p) = def_peek {
        annotations.insert(
            0,
            DiffAnnotation::line(
                "def-peek",
                DiffLinePosition::new(path.to_string(), diff_side(p.word.side), p.word.line as usize),
            ),
        );
    }
    // Drawn each time the diff asks, so its height is measured from it.
    let def_card = def_peek.map(|_| (Rc::new(state.clone()), super::pull::sender(cx)));
    let peek = state.peek.clone().filter(|p| p.path == path);
    if let Some(p) = &peek {
        // Right under its line, above the line's threads.
        annotations.insert(
            0,
            DiffAnnotation::line(
                "peek",
                DiffLinePosition::new(path.to_string(), DiffSide::Modified, p.line as usize),
            ),
        );
    }
    let threads: Rc<HashMap<String, Comment>> =
        Rc::new(comments.into_iter().map(|c| (format!("thread-{}", c.id), c)).collect());
    let field = workbench.composer.as_ref().map(|f| f.input.clone());
    let composer = Rc::new(composer);
    let me = cx.entity().downgrade();
    let add = cx.entity().downgrade();
    let hovering = cx.entity().downgrade();
    let clicking = cx.entity().downgrade();
    let mac = state.mac;
    let pointer = link.is_some();
    // Under a new comment, which waits for the app's own Send in a piece, and under a reply.
    let hints = match (mac, state.piece) {
        (_, false) => ["Markdown · ⌘Enter to send"; 2],
        (true, true) => ["Markdown · ⌘Enter adds it", "Markdown · ⌘Enter sends it"],
        (false, true) => ["Markdown · Ctrl+Enter adds it", "Markdown · Ctrl+Enter sends it"],
    };
    // Each place's line, as far as its file is read.
    let peek = peek.map(|p| {
        let texts: Vec<String> = p
            .places
            .iter()
            .map(|place| {
                state
                    .texts
                    .get(&place.path)
                    .and_then(|t| t.head.as_ref()?.as_ref().ok())
                    .and_then(|t| t.lines().nth(place.line.saturating_sub(1) as usize))
                    .map(|l| l.trim().to_string())
                    .unwrap_or_default()
            })
            .collect();
        (p, texts)
    });
    let peek_state = Rc::new(peek);
    let (hover_path, click_path) = (path.to_string(), path.to_string());
    div()
        .id("code")
        .test_support()
        .flex_1()
        .min_h_0()
        .font_family(crate::skin::mono())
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
                .when(pointer, |d| d.text_cursor(CursorStyle::PointingHand))
                .on_text_hover(move |hit, modifiers, window, cx| {
                    let hover = hit.and_then(|hit| {
                        let (span, word) = word_at(hit.text(), hit.offset())?;
                        Some(Hover {
                            pane,
                            path: hover_path.clone(),
                            position: hit.position().clone(),
                            span,
                            word: word.to_string(),
                            link: modifiers.alt || if mac { modifiers.platform } else { modifiers.control },
                            card: false,
                            at: window.mouse_position(),
                        })
                    });
                    hovering.update(cx, |this, cx| this.hovered(hover, cx)).ok();
                })
                .on_text_click(move |hit, event, _, cx| {
                    // A removed line's names are read as they were at the base.
                    let side = match hit.position().side() {
                        DiffSide::Original => Side::Base,
                        DiffSide::Modified => Side::Head,
                    };
                    let word = word_at(hit.text(), hit.offset()).map(|(span, w)| Word {
                        path: click_path.clone(),
                        line: hit.position().line() as u32,
                        word: w.to_string(),
                        side,
                        col: Some(span.start as u32),
                    });
                    let keys = event.modifiers();
                    let link = if mac { keys.platform } else { keys.control };
                    let action = match word {
                        Some(word) if keys.alt => Action::PeekDefinition(word),
                        Some(word) if link => Action::GoToDefinition(word),
                        word => Action::HighlightWord(word),
                    };
                    clicking.update(cx, |this, cx| this.send(action, cx)).ok();
                    link || keys.alt
                })
                .render_annotation(move |annotation, _, _| {
                    let id = annotation.id().to_string();
                    if id == "def-peek" {
                        return match def_card
                            .as_ref()
                            .and_then(|(state, send)| super::pull::defs::peek_box(state, send))
                        {
                            Some(card) => div().px(px(8.)).py(px(4.)).child(card).into_any_element(),
                            None => div().into_any_element(),
                        };
                    }
                    if id == "peek" {
                        return match &*peek_state {
                            Some((peek, texts)) => peek_card(peek, texts, me.clone()).into_any_element(),
                            None => div().into_any_element(),
                        };
                    }
                    if id == "composer" {
                        return match (&*composer, &field) {
                            (Some(c), Some(field)) => {
                                composer_card(c, field, None, hints[0], me.clone()).into_any_element()
                            }
                            _ => div().into_any_element(),
                        };
                    }
                    match threads.get(&id) {
                        Some(comment) => {
                            let replying = composer.as_ref().as_ref().filter(|c| c.reply_to == Some(comment.id));
                            thread(comment, replying.map(|c| (c, field.clone())), hints[1], me.clone())
                                .into_any_element()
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
    let agent = meta.is_some_and(|m| m.id().is_some()) || super::pull::is_agent(author);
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
pub(super) fn session_chip(key: String, session: &str, workbench: &WeakEntity<Workbench>) -> impl IntoElement {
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
        .font_family(crate::skin::mono())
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
        .font_family(crate::skin::sans())
        .text_size(px(13.))
        .line_height(relative(1.45))
        .text_color(color(TEXT))
}

fn thread(
    comment: &Comment,
    replying: Option<(&Composer, Option<Entity<gpui_kit::component::input::TextareaState>>)>,
    hint: &'static str,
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
                .when(comment.resolved, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("resolved-{id}")))
                            .test_support()
                            .aria_label("Resolved")
                            .px(px(6.))
                            .rounded(px(3.))
                            .bg(alpha(ADDED, 0.16))
                            .text_color(color(ADDED))
                            .child("✓ Resolved"),
                    )
                })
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
            Some((composer, Some(field))) => {
                d.child(composer_card(composer, &field, Some(id), hint, workbench.clone()))
            }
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
                    .child(if comment.resolved {
                        button(format!("unresolve-{id}"), "Unresolve", send(Action::Resolve(id, false)))
                    } else {
                        button(format!("resolve-{id}"), "Resolve", send(Action::Resolve(id, true)))
                    })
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
    hint: &'static str,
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
                .child(Textarea::new(field).appearance(false)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().text_size(px(11.5)).text_color(color(MUTED)).child(hint))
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
        .text_color(color(ON_ACCENT))
        .text_size(px(12.))
        .cursor_pointer()
        .hover(|s| s.bg(color(0x026EC1)))
        .on_click(on_click)
        .child(label)
}
