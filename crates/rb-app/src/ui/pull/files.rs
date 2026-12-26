//! Files changed, drawn as one list: the page scrolls as a whole, as
//! GitHub's does, and only the rows on screen are drawn. Each file's diff
//! and its colours are worked out once for each version of the file, not
//! on every frame.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use super::*;
use crate::model::{Menu, kind};
use gpui_kit::component::input::Input;

/// How tall the bar that stays at the top is once the page has scrolled.
const STICKY: f32 = 56.;
/// The page's margin, and the file tree's width and gap.
const MARGIN: f32 = 32.;
const TREE: f32 = 300.;
const GAP: f32 = 16.;

/// The same in a piece of another app's window, which has less room.
fn margin(state: &State) -> f32 {
    if state.piece { 24. } else { MARGIN }
}

fn tree_width(state: &State) -> f32 {
    if state.piece { 232. } else { TREE }
}

/// How far in the files start.
fn indent(state: &State) -> f32 {
    margin(state) + if state.file_tree { tree_width(state) + GAP } else { 0. }
}

/// Which jump a page last made: the count, the file and the line.
pub(crate) type Jump = (u64, String, Option<u32>);

type Paint = Rc<[(Range<usize>, HighlightStyle)]>;

/// A file's diff, and its colours, worked out as its lines are drawn.
pub(crate) struct FileDiff {
    pub lines: Vec<DiffLine>,
    language: String,
    /// The file as it was and as it is, until their colours are worked out.
    texts: RefCell<Option<[String; 2]>>,
    /// Their colours by line. A comment or a string can run over many lines,
    /// so a line's own text doesn't say how to read it.
    colours: std::cell::OnceCell<[kb_app::syntax::Lines; 2]>,
    paint: RefCell<Vec<Option<Paint>>>,
    split: std::cell::OnceCell<Vec<Pair>>,
}

/// One row of a diff side by side: the line on the left, from the old
/// file, and the one on the right, from the new, by their place in the
/// diff's lines. An unchanged line and a hunk's header are on both sides.
pub(crate) type Pair = (Option<u32>, Option<u32>);

/// A diff's lines side by side, as GitHub's Split view lines them up:
/// removed lines on the left beside the added lines that follow them,
/// and unchanged lines on both sides.
pub(crate) fn pair(lines: &[DiffLine]) -> Vec<Pair> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if matches!(lines[i].kind, LineKind::Same | LineKind::Hunk) {
            out.push((Some(i as u32), Some(i as u32)));
            i += 1;
            continue;
        }
        let removed = i;
        while i < lines.len() && lines[i].kind == LineKind::Removed {
            i += 1;
        }
        let added = i;
        while i < lines.len() && lines[i].kind == LineKind::Added {
            i += 1;
        }
        let (r, a) = (added - removed, i - added);
        for k in 0..r.max(a) {
            out.push((
                (k < r).then(|| (removed + k) as u32),
                (k < a).then(|| (added + k) as u32),
            ));
        }
    }
    out
}

impl FileDiff {
    /// The diff side by side, worked out the first time it's asked for.
    pub(crate) fn split(&self) -> &[Pair] {
        self.split.get_or_init(|| pair(&self.lines))
    }

    fn paint(&self, i: usize) -> Rc<[(Range<usize>, HighlightStyle)]> {
        if let Some(Some(p)) = self.paint.borrow().get(i) {
            return p.clone();
        }
        let line = &self.lines[i];
        let p: Rc<[_]> = if line.kind == LineKind::Hunk || line.text.is_empty() {
            Rc::from(Vec::new())
        } else {
            let [base, head] = self.colours.get_or_init(|| {
                let texts = self.texts.take().unwrap_or_default();
                texts.map(|t| kb_app::syntax::by_line(&t, &kb_app::syntax::highlight(&self.language, &t)))
            });
            let runs = match (line.new, line.old) {
                (Some(n), _) => head.get(n as usize - 1),
                (None, Some(n)) => base.get(n as usize - 1),
                (None, None) => None,
            };
            runs.into_iter()
                .flatten()
                .filter(|(range, _)| line.text.get(range.clone()).is_some())
                .cloned()
                .map(|(range, token)| (range, github_paint(token)))
                .collect::<Vec<_>>()
                .into()
        };
        if let Some(slot) = self.paint.borrow_mut().get_mut(i) {
            *slot = Some(p.clone());
        }
        p
    }
}

thread_local! {
    /// Each file's diff, by path, with what it was worked out from.
    static DIFFS: RefCell<HashMap<String, (String, Rc<FileDiff>)>> = RefCell::new(HashMap::new());
}

/// A changed file's diff, once both its sides are read: `None` until
/// then, and for a file outside the change.
pub(super) fn diff(state: &State, change: Option<&Change>) -> Option<Rc<FileDiff>> {
    let change = change?;
    let text: &Text = state.texts.get(&change.path)?;
    fn side(t: &Option<Result<String, String>>) -> Option<&str> {
        t.as_ref().and_then(|t| t.as_ref().ok()).map(String::as_str)
    }
    let head = match change.status {
        Status::Deleted => "",
        _ => side(&text.head)?,
    };
    let base = match change.status {
        Status::Added => "",
        _ => side(&text.base)?,
    };
    let also = state.revealed.get(&change.path).map(Vec::as_slice).unwrap_or_default();
    let key = format!(
        "{}:{}:{:?}:{}:{}:{also:?}",
        crate::skin::changes(),
        text.hash,
        change.status,
        head.len(),
        base.len()
    );
    DIFFS.with(|diffs| {
        let mut diffs = diffs.borrow_mut();
        if let Some((was, diff)) = diffs.get(&change.path)
            && *was == key
        {
            return Some(diff.clone());
        }
        let lines = unified_with(base, head, also);
        let diff = Rc::new(FileDiff {
            paint: RefCell::new(vec![None; lines.len()]),
            split: std::cell::OnceCell::new(),
            lines,
            texts: RefCell::new(Some([base.to_string(), head.to_string()])),
            colours: std::cell::OnceCell::new(),
            language: language(&change.path),
        });
        if diffs.len() > 4000 {
            diffs.clear();
        }
        diffs.insert(change.path.clone(), (key, diff.clone()));
        Some(diff)
    })
}

/// One row of the page. Rows are compared from one frame to the next, so
/// the list measures again only the rows that changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Row {
    /// The header, the title and tabs, and the toolbar.
    Head,
    /// A file's header, by its place in the review's files.
    File {
        file: u32,
        folded: bool,
    },
    /// A file's diff isn't read yet, or has nothing to show.
    Note {
        file: u32,
    },
    /// A line of the diff, or with `split` a row of it side by side,
    /// by its place in the diff's lines or its pairs.
    Line {
        file: u32,
        line: u32,
        last: bool,
        split: bool,
    },
    Thread {
        file: u32,
        id: u64,
        sig: u64,
        last: bool,
    },
    /// A new comment being written under its line.
    Composer {
        file: u32,
        sig: u64,
        last: bool,
    },
    /// A definition shown under the line its name is on.
    Peek {
        file: u32,
        sig: u64,
        last: bool,
    },
    /// The space after a file.
    Gap,
    /// No file passes the filters.
    Empty,
    End,
}

/// What a thread shows that changes its height.
fn signature(comment: &Comment, composer: Option<&Composer>) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{comment:?}").hash(&mut h);
    composer
        .filter(|c| c.reply_to == Some(comment.id))
        .map(|c| (c.sending, c.text.lines().count()))
        .hash(&mut h);
    h.finish()
}

/// Whether a file shows folded: you folded it, or it's viewed and you
/// didn't open it again.
fn folded(state: &State, change: &Change, selected: bool) -> bool {
    state.folded.contains(&change.path)
        || (change.seen && !selected && !state.folded.contains(&format!("!{}", change.path)))
}

fn rows(state: &State, detail: &Detail) -> Vec<Row> {
    let shown = state.shown_files(detail);
    let at = state.at_file.as_ref().map(|(f, _)| f.as_str());
    let mut threads: HashMap<(&str, bool, u32), Vec<&Comment>> = HashMap::new();
    // Hunk notes hide with the toolbar's Notes.
    for c in detail
        .comments
        .iter()
        // A resolved thread stays under its lines, marked, with Unresolve.
        .filter(|c| !(c.note && state.diff.hide_annotations))
    {
        threads
            .entry((c.path.as_str(), c.side == Side::Head, c.line))
            .or_default()
            .push(c);
    }
    let composer = state
        .composer
        .as_ref()
        .filter(|c| c.reply_to.is_none() && !c.path.is_empty());
    let mut rows = vec![Row::Head];
    for change in shown {
        let Some(file) = detail.files.iter().position(|c| c.path == change.path) else {
            continue;
        };
        let file = file as u32;
        let folded = folded(state, change, at == Some(change.path.as_str()));
        rows.push(Row::File { file, folded });
        if !folded {
            match diff(state, Some(change)) {
                Some(d) if !d.lines.is_empty() => {
                    // The comments under a line: its open threads, then the
                    // comment being written on it.
                    let under = |rows: &mut Vec<Row>, head: bool, n: u32| {
                        for t in threads.get(&(change.path.as_str(), head, n)).into_iter().flatten() {
                            rows.push(Row::Thread {
                                file,
                                id: t.id,
                                sig: signature(t, state.composer.as_ref()),
                                last: false,
                            });
                        }
                        if let Some(c) = composer
                            && c.path == change.path
                            && (c.side == Side::Head) == head
                            && c.line == n
                        {
                            let mut h = std::collections::hash_map::DefaultHasher::new();
                            (c.from, c.line, c.sending, c.text.lines().count()).hash(&mut h);
                            rows.push(Row::Composer {
                                file,
                                sig: h.finish(),
                                last: false,
                            });
                        }
                        if let Some(p) = &state.def_peek
                            && p.word.path == change.path
                            && (p.word.side == Side::Head) == head
                            && p.word.line == n
                        {
                            let mut h = std::collections::hash_map::DefaultHasher::new();
                            format!("{p:?}").hash(&mut h);
                            rows.push(Row::Peek {
                                file,
                                sig: h.finish(),
                                last: false,
                            });
                        }
                    };
                    // Where a line's comments go: a removed line's on the
                    // old file, the rest on the new.
                    let place = |l: &DiffLine| match l.kind {
                        LineKind::Hunk => None,
                        LineKind::Removed => l.old.map(|n| (false, n)),
                        _ => l.new.map(|n| (true, n)),
                    };
                    if state.diff.split {
                        for (i, &(left, right)) in d.split().iter().enumerate() {
                            rows.push(Row::Line {
                                file,
                                line: i as u32,
                                last: false,
                                split: true,
                            });
                            // An unchanged line's comments go under it once.
                            let left = left.filter(|l| Some(*l) != right);
                            for at in [left, right].into_iter().flatten() {
                                if let Some((head, n)) = place(&d.lines[at as usize]) {
                                    under(&mut rows, head, n);
                                }
                            }
                        }
                    } else {
                        for (i, l) in d.lines.iter().enumerate() {
                            rows.push(Row::Line {
                                file,
                                line: i as u32,
                                last: false,
                                split: false,
                            });
                            if let Some((head, n)) = place(l) {
                                under(&mut rows, head, n);
                            }
                        }
                    }
                    if let Some(
                        Row::Line { last, .. }
                        | Row::Thread { last, .. }
                        | Row::Composer { last, .. }
                        | Row::Peek { last, .. },
                    ) = rows.last_mut()
                    {
                        *last = true
                    }
                }
                _ => rows.push(Row::Note { file }),
            }
        }
        rows.push(Row::Gap);
    }
    if rows.len() == 1 {
        rows.push(Row::Empty);
    }
    rows.push(Row::End);
    rows
}

/// Files changed: the page as one list, the bar that stays at the top once
/// it scrolls, and the file tree beside the files.
pub(super) fn page(
    workbench: &Workbench,
    state: &State,
    detail: &Detail,
    row: &ReviewRow,
    count: usize,
    send: &Send,
    cx: &mut Context<Workbench>,
) -> AnyElement {
    // The header in the list reads the count itself.
    let _ = count;
    let list_state = workbench.files_list.clone();
    // The rows change only with the state, so a frame that only scrolls
    // reuses them.
    let revision = workbench.revision.load(std::sync::atomic::Ordering::Relaxed);
    let fresh = workbench.files_rows_at.get() != Some(revision);
    let rows = if fresh {
        workbench.files_rows_at.set(Some(revision));
        Rc::new(rows(state, detail))
    } else {
        workbench.files_rows.borrow().clone()
    };
    if fresh {
        let mut old = workbench.files_rows.borrow_mut();
        if **old != *rows {
            for (range, count) in splices(&old, &rows) {
                list_state.splice(range, count);
            }
            *old = rows.clone();
        }
    }
    jump(workbench, state, detail, &rows, cx);
    refilter(workbench, state, cx);

    let viewport = list_state.viewport_bounds();
    let top = list_state.logical_scroll_top();
    let head_bottom = list_state
        .bounds_for_item(0)
        .map(|b| f32::from(b.bottom() - viewport.top()));
    let head_bottom = match head_bottom {
        Some(b) => Some(b),
        // Not laid out yet: draw again once it is.
        None if top.item_ix == 0 => {
            cx.notify();
            Some(10_000.)
        }
        None => None,
    };
    let sticky = head_bottom.is_none_or(|b| b < STICKY);
    whereabouts(workbench, state, detail, &rows, cx);
    let tree_top = head_bottom.unwrap_or(0.).max(if sticky { STICKY } else { 0. }) + GAP;

    let me = cx.entity().downgrade();
    let draw = {
        let rows = rows.clone();
        let send = send.clone();
        let me = me.clone();
        move |ix: usize, _: &mut Window, cx: &mut App| -> AnyElement {
            let Some(this) = me.upgrade() else {
                return div().into_any_element();
            };
            let Some(&r) = rows.get(ix) else {
                return div().into_any_element();
            };
            let workbench = this.read(cx);
            // A row's text reads after the rows above it, whenever it's built.
            crate::ui::select::begin(crate::ui::select::ROWS + ix as u64 * crate::ui::select::ROW);
            workbench.read(|state| draw_row(workbench, state, r, &send, &me))
        }
    };
    let (viewed, total) = (detail.files.iter().filter(|c| c.seen).count(), detail.files.len());
    let title = row.title.clone().unwrap_or_else(|| row.name.clone());
    let number = number_of(row);
    div()
        .id("files-page")
        .test_support()
        .size_full()
        .relative()
        .child(list(list_state, draw).size_full())
        .when(state.file_tree, |d| {
            d.child(side(workbench, state, detail, tree_top, send, &me))
        })
        .children(back_pill(state, tree_top, indent(state), send))
        .children(uh_card(workbench, state, send))
        .when(sticky, |d| {
            d.child(
                div()
                    .id("files-sticky")
                    .test_support()
                    .occlude()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(STICKY))
                    .px(px(margin(state)))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .bg(ink(BG))
                    .border_b_1()
                    .border_color(ink(BORDER))
                    .child(tree_toggle(state, send))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(crate::ui::select::styled(
                                "title",
                                0,
                                format!("{title}{number}"),
                                [(
                                    title.len()..title.len() + number.len(),
                                    HighlightStyle {
                                        color: Some(ink(FG_MUTED).into()),
                                        font_weight: Some(FontWeight::NORMAL),
                                        ..HighlightStyle::default()
                                    },
                                )],
                            )),
                    )
                    .child(menu_button(state, detail, Menu::JumpTo, "sticky-", send, &me))
                    .children(annotations_toggle(state, detail, "sticky-", send))
                    .when(state.uh_extras, |d| d.child(uh_toggle(state, "sticky-", send)))
                    .child(diff_view(state, "sticky-", send))
                    .child(viewed_count(viewed, total))
                    .map(|d| {
                        if manage::can_post(row) {
                            d.child(manage::finish_button("sticky-finish-review", row, send))
                        } else {
                            d.children(give_button("sticky-copy-for-agent", state, row, send))
                        }
                    }),
            )
        })
        .into_any_element()
}

/// A new filter keeps the page where its first file starts, as a page that
/// changed under the reader would otherwise land somewhere arbitrary.
fn refilter(workbench: &Workbench, state: &State, cx: &mut Context<Workbench>) {
    let key = format!("{}\n{}\n{:?}", state.file_filter, state.hide_viewed, state.hidden_kinds);
    let mut was = workbench.files_filter.borrow_mut();
    match &*was {
        Some((k, false)) if *k == key => {
            workbench.files_list.scroll_by(px(-(STICKY + GAP)));
            *was = Some((key, true));
        }
        Some((k, _)) if *k == key => {}
        None => *was = Some((key, true)),
        Some(_) => {
            let moved = workbench.files_list.logical_scroll_top().item_ix > 0;
            if moved {
                workbench.files_list.scroll_to(ListOffset {
                    item_ix: 1,
                    offset_in_item: px(0.),
                });
                cx.notify();
            }
            *was = Some((key, !moved));
        }
    }
}

/// Takes the page to the file or line Files changed was sent to, just
/// below the bar at the top, and keeps it there while the files around it
/// load and grow, until you scroll yourself or go somewhere else.
fn jump(workbench: &Workbench, state: &State, detail: &Detail, rows: &[Row], cx: &mut Context<Workbench>) {
    let Some((path, line)) = state.at_file.clone() else {
        return;
    };
    let want = (state.jumps, path.clone(), line);
    let mut held = workbench.files_jump.borrow_mut();
    match &*held {
        Some((was, false)) if *was == want => return,
        Some((was, true)) if *was == want => {
            if workbench.files_scrolled.take() {
                // You scrolled: the page is yours again.
                *held = Some((want, false));
                return;
            }
        }
        _ => {
            workbench.files_scrolled.set(false);
            workbench.files_pin_top.set(None);
            *held = Some((want.clone(), true));
        }
    }
    let Some(file) = detail.files.iter().position(|c| c.path == path) else {
        *held = Some((want, false));
        return;
    };
    let file = file as u32;
    let Some(header) = rows
        .iter()
        .position(|r| matches!(r, Row::File { file: f, .. } if *f == file))
    else {
        // Filtered out: nothing to go to.
        *held = Some((want, false));
        return;
    };
    let mut target = header;
    if let Some(n) = line
        && let Some(d) = diff(state, detail.files.get(file as usize))
    {
        let at = rows.iter().position(|r| match r {
            Row::Line {
                file: f, line, split, ..
            } if *f == file => {
                let i = if *split {
                    d.split()
                        .get(*line as usize)
                        .and_then(|p| if state.at_base { p.0 } else { p.1 })
                } else {
                    Some(*line)
                };
                i.map(|i| &d.lines[i as usize]).is_some_and(|l| {
                    if state.at_base {
                        l.old == Some(n) && l.kind != LineKind::Added
                    } else {
                        l.new == Some(n) && l.kind != LineKind::Removed
                    }
                })
            }
            _ => false,
        });
        if let Some(at) = at {
            // A few lines above it, as GitHub shows a linked line.
            target = at.saturating_sub(3).max(header);
        }
    }
    let list = &workbench.files_list;
    let viewport = list.viewport_bounds();
    match list.bounds_for_item(target) {
        Some(b) => {
            // Laid out: move by however far it is from just below the bar,
            // unless the last move left it where it was, as at the end of
            // the page, where it can't go higher.
            let top = f32::from(b.top() - viewport.top());
            let off = top - (STICKY + GAP);
            if off.abs() > 0.5 && workbench.files_pin_top.get() != Some(top) {
                list.scroll_by(px(off));
                cx.notify();
            }
            workbench.files_pin_top.set(Some(top));
        }
        None => {
            // Not laid out yet: put it at the top, so the rows just above
            // it are measured, and move it below the bar next frame.
            list.scroll_to(ListOffset {
                item_ix: target,
                offset_in_item: px(0.),
            });
            workbench.files_pin_top.set(None);
            cx.notify();
        }
    }
}

/// Which part of the page a row belongs to: the header, a file (its rows
/// and the gap after them), the empty note or the end.
fn part(r: &Row) -> Option<u64> {
    match r {
        Row::Head => Some(u64::MAX),
        Row::Empty => Some(u64::MAX - 1),
        Row::End => Some(u64::MAX - 2),
        Row::File { file, .. }
        | Row::Note { file }
        | Row::Line { file, .. }
        | Row::Thread { file, .. }
        | Row::Composer { file, .. }
        | Row::Peek { file, .. } => Some(*file as u64),
        Row::Gap => None,
    }
}

fn parts(rows: &[Row]) -> Vec<(u64, Range<usize>)> {
    let mut out: Vec<(u64, Range<usize>)> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        match (part(r), out.last_mut()) {
            (Some(k), Some((last, range))) if *last == k => range.end = i + 1,
            (None, Some((_, range))) => range.end = i + 1,
            (Some(k), _) => out.push((k, i..i + 1)),
            (None, None) => out.push((u64::MAX - 3, i..i + 1)),
        }
    }
    out
}

/// The rows that changed in `new` as against `old`, without the rows the
/// same at either end.
fn trim(old: &[Row], new: &[Row]) -> Option<(Range<usize>, usize)> {
    if old == new {
        return None;
    }
    let (o, n) = (old.len(), new.len());
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(o.min(n) - prefix)
        .take_while(|(a, b)| a == b)
        .count();
    Some((prefix..o - suffix, n - prefix - suffix))
}

/// The list's splices from `old` rows to `new`, last first so each leaves
/// the next one's place as it was. A file's rows change on their own, so
/// files loading above and below where the page is don't move it, as one
/// splice over all of them would.
pub(crate) fn splices(old: &[Row], new: &[Row]) -> Vec<(Range<usize>, usize)> {
    let (a, b) = (parts(old), parts(new));
    if a.len() != b.len() || a.iter().zip(&b).any(|(x, y)| x.0 != y.0) {
        return trim(old, new).into_iter().collect();
    }
    a.iter()
        .zip(&b)
        .rev()
        .filter_map(|((_, ra), (_, rb))| {
            let (r, count) = trim(&old[ra.clone()], &new[rb.clone()])?;
            Some((ra.start + r.start..ra.start + r.end, count))
        })
        .collect()
}

/// What the page says, also where it's out of view, as it's copied: the
/// lines of each file under its path.
pub(crate) fn text(workbench: &Workbench, state: &State, detail: &Detail, cx: &mut Context<Workbench>) -> String {
    use crate::ui::select;
    let send = super::sender(cx);
    let me = cx.entity().downgrade();
    let rows = rows(state, detail);
    select::said(|| {
        for (ix, r) in rows.iter().enumerate() {
            select::begin(select::ROWS + ix as u64 * select::ROW);
            if let Row::File { file, .. } = r
                && let Some(change) = detail.files.get(*file as usize)
            {
                select::say(change.path.clone());
            }
            drop(draw_row(workbench, state, *r, &send, &me));
        }
    })
}

fn draw_row(workbench: &Workbench, state: &State, r: Row, send: &Send, me: &WeakEntity<Workbench>) -> AnyElement {
    let Some(detail) = state.detail() else {
        return div().into_any_element();
    };
    let left = indent(state);
    let at = state.at_file.as_ref().map(|(f, _)| f.as_str());
    let edge = |file: u32| {
        let path = detail.files.get(file as usize).map(|c| c.path.as_str());
        ink(if path.is_some() && path == at { ACCENT } else { BORDER })
    };
    // A row inside a file's box: its sides, and its bottom when it's the
    // file's last.
    let boxed = |file: u32, last: bool, child: AnyElement| -> AnyElement {
        div()
            .pl(px(left))
            .pr(px(margin(state)))
            .child(
                div()
                    .border_l_1()
                    .border_r_1()
                    .border_color(edge(file))
                    .when(last, |d| d.border_b_1().rounded_b(px(6.)))
                    .overflow_hidden()
                    .child(child),
            )
            .into_any_element()
    };
    match r {
        Row::Head => head(state, detail, send, me).into_any_element(),
        Row::File { file, folded } => match detail.files.get(file as usize) {
            Some(change) => div()
                .pl(px(left))
                .pr(px(margin(state)))
                .child(file_header(state, change, folded, edge(file), send))
                .into_any_element(),
            None => div().into_any_element(),
        },
        Row::Note { file } => {
            let Some(change) = detail.files.get(file as usize) else {
                return div().into_any_element();
            };
            let read = diff(state, Some(change)).is_some();
            boxed(
                file,
                true,
                div()
                    .p(px(16.))
                    .text_color(ink(FG_MUTED))
                    .child(match (read, change.status) {
                        (false, _) => "Loading the diff…",
                        (true, Status::Renamed) => "File renamed without changes.",
                        (true, _) => "No changes to show.",
                    })
                    .into_any_element(),
            )
        }
        Row::Line {
            file,
            line,
            last,
            split,
        } => {
            let Some(change) = detail.files.get(file as usize) else {
                return div().into_any_element();
            };
            let Some(d) = diff(state, Some(change)) else {
                return div().h(px(20.)).into_any_element();
            };
            let hovered = workbench
                .hover_line
                .borrow()
                .as_ref()
                .filter(|(p, _)| *p == change.path)
                .map(|(_, i)| *i);
            let link = workbench.pull_hover.as_ref().filter(|h| h.path == change.path);
            if split {
                let Some(&pair) = d.split().get(line as usize) else {
                    return div().h(px(20.)).into_any_element();
                };
                split_row(state, change, &d, pair, (left, edge(file), last), hovered, link, me)
            } else {
                let hovered = hovered == Some(line as usize);
                diff_row(
                    state,
                    change,
                    &d,
                    line as usize,
                    (left, edge(file), last),
                    hovered,
                    link,
                    me,
                )
            }
        }
        Row::Thread { file, id, last, .. } => {
            let Some(comment) = detail.comments.iter().find(|c| c.id == id) else {
                return div().into_any_element();
            };
            let field = workbench.composer.as_ref().map(|f| f.input.clone());
            boxed(
                file,
                last,
                div()
                    .px(px(16.))
                    .py(px(8.))
                    .bg(ink(BG_MUTED))
                    .border_t_1()
                    .border_b_1()
                    .border_color(ink(BORDER))
                    .child(thread_box(
                        state,
                        detail,
                        comment,
                        state.composer.as_ref(),
                        field,
                        send,
                        false,
                    ))
                    .into_any_element(),
            )
        }
        Row::Peek { file, last, .. } => boxed(
            file,
            last,
            div()
                .px(px(16.))
                .py(px(8.))
                .bg(ink(BG_MUTED))
                .border_t_1()
                .border_b_1()
                .border_color(ink(BORDER))
                .children(super::defs::peek_box(state, send))
                .into_any_element(),
        ),
        Row::Composer { file, last, .. } => {
            let field = workbench.composer.as_ref().map(|f| f.input.clone());
            let inner = match (state.composer.as_ref(), field) {
                (Some(c), Some(field)) => composer_field(
                    state,
                    c,
                    &field,
                    send,
                    if state.piece { "Add comment" } else { "Comment" },
                )
                .into_any_element(),
                _ => div().h(px(110.)).into_any_element(),
            };
            boxed(
                file,
                last,
                div()
                    .px(px(16.))
                    .py(px(8.))
                    .bg(ink(BG_MUTED))
                    .border_t_1()
                    .border_b_1()
                    .border_color(ink(BORDER))
                    .child(inner)
                    .into_any_element(),
            )
        }
        Row::Gap => div().h(px(GAP)).into_any_element(),
        Row::Empty => div()
            .pl(px(left))
            .pr(px(margin(state)))
            .child(
                div()
                    .p(px(32.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(ink(BORDER))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .text_color(ink(FG_MUTED))
                    .child(octicon("filter", FG_MUTED).size(px(24.)))
                    .child("No changed files match the filters."),
            )
            .into_any_element(),
        Row::End => div().h(px(48.)).into_any_element(),
    }
}

/// The page's top: the header, the title and tabs, and the toolbar.
fn head(state: &State, detail: &Detail, send: &Send, me: &WeakEntity<Workbench>) -> impl IntoElement {
    let row = state.review.as_deref().and_then(|n| state.review_row(n));
    let (viewed, total) = (detail.files.iter().filter(|c| c.seen).count(), detail.files.len());
    div()
        .w_full()
        .flex()
        .flex_col()
        .when(!state.piece, |d| d.child(header(state, row, send, me)))
        .when_some(row, |d, row| {
            d.child(
                div()
                    .px(px(margin(state)))
                    .pt(px(if state.piece { 18. } else { 24. }))
                    .flex()
                    .flex_col()
                    .child(pull_head(state, detail, row, send))
                    .child(
                        div()
                            .id("files-toolbar")
                            .mt(px(16.))
                            .mb(px(GAP))
                            .h(px(48.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .border_b_1()
                            .border_color(ink(BORDER))
                            .child(tree_toggle(state, send))
                            .child(menu_button(state, detail, Menu::FileFilter, "", send, me))
                            .child(menu_button(state, detail, Menu::Conversations, "", send, me))
                            .child(menu_button(state, detail, Menu::JumpTo, "", send, me))
                            .child(div().flex_1())
                            .children(annotations_toggle(state, detail, "", send))
                            .when(state.uh_extras, |d| d.child(uh_toggle(state, "", send)))
                            .child(diff_view(state, "", send))
                            .child(viewed_count(viewed, total))
                            .map(|d| {
                                if manage::can_post(row) {
                                    d.map(|d| {
                                        if state.piece {
                                            d.children(give_button("copy-for-agent", state, row, send))
                                        } else {
                                            d.child(button(
                                                "copy-for-agent",
                                                "Copy for agent",
                                                None,
                                                send(Action::Run(Command::CopyPrompt)),
                                            ))
                                        }
                                    })
                                    .child(manage::finish_button(
                                        "finish-review",
                                        row,
                                        send,
                                    ))
                                } else {
                                    d.children(give_button("copy-for-agent", state, row, send))
                                }
                            }),
                    ),
            )
        })
}

fn tree_toggle(state: &State, send: &Send) -> impl IntoElement {
    icon_button(
        "toggle-file-tree",
        "Toggle the file tree",
        if state.file_tree {
            "sidebar-collapse"
        } else {
            "sidebar-expand"
        },
        send(Action::ToggleFileTree),
    )
}

/// Shows or hides the notes on each hunk, with how many there are.
fn annotations_toggle(state: &State, detail: &Detail, prefix: &'static str, send: &Send) -> Option<AnyElement> {
    let count = detail.comments.iter().filter(|c| c.note && !c.resolved).count();
    if count == 0 {
        return None;
    }
    let hidden = state.diff.hide_annotations;
    Some(
        div()
            .id(SharedString::from(format!("{prefix}annotations-toggle")))
            .test_support()
            .role(Role::Switch)
            .aria_label(if hidden {
                format!("Show {count} hunk notes")
            } else {
                format!("Hide {count} hunk notes")
            })
            .flex_none()
            .h(px(28.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(ink(BORDER))
            .text_size(px(12.))
            .text_color(ink(if hidden { FG_MUTED } else { FG }))
            .when(!hidden, |d| d.bg(ink(CONTROL)))
            .cursor_pointer()
            .hover(|s| s.bg(ink(CONTROL_HOVER)))
            .on_click(send(Action::SetDiff(crate::model::DiffOptions {
                hide_annotations: !hidden,
                ..state.diff
            })))
            .child(octicon(if hidden { "eye-closed" } else { "light-bulb" }, FG_MUTED).size(px(14.)))
            .child(format!("Notes {count}"))
            .into_any_element(),
    )
}

/// uh, on or off: on, go to definition and peek follow each name the way
/// its language resolves it; off, they find definitions by name.
fn uh_toggle(state: &State, prefix: &'static str, send: &Send) -> impl IntoElement {
    let on = state.uh_on();
    div()
        .id(SharedString::from(format!("{prefix}uh-toggle")))
        .test_support()
        .role(Role::Switch)
        .aria_label(if on {
            "uh is on: turn it off".to_string()
        } else {
            "uh is off: turn it on".to_string()
        })
        .flex_none()
        .h(px(28.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(6.))
        .border_1()
        .border_color(ink(if on { ACCENT } else { BORDER }))
        .text_size(px(12.))
        .text_color(ink(if on { FG } else { FG_MUTED }))
        .when(on, |d| d.bg(tint(ACCENT, 0.15)))
        .cursor_pointer()
        .hover(|s| s.bg(ink(CONTROL_HOVER)))
        .on_click(send(Action::SetUh(!on)))
        .child(octicon("code", if on { ACCENT } else { FG_MUTED }).size(px(14.)))
        .child(if on { "uh: on" } else { "uh: off" })
}

/// Back to the line the last go to definition left from, as ⌃-.
fn back_pill(state: &State, top: f32, left: f32, send: &Send) -> Option<AnyElement> {
    let back = state.back.last().filter(|_| state.view == crate::model::View::Files)?;
    Some(
        div()
            .absolute()
            .top(px(top - GAP + 4.))
            .left(px(left))
            .right(px(margin(state)))
            .flex()
            .justify_center()
            .child(
                div()
                    .id("def-back")
                    .test_support()
                    .occlude()
                    .px(px(12.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(14.))
                    .bg(ink(ACCENT))
                    .text_color(ink(ON_COLOR))
                    .text_size(px(13.))
                    .cursor_pointer()
                    .on_click(send(Action::GoBack))
                    .child(octicon("arrow-left", ON_COLOR).size(px(14.)))
                    .child(format!("Back to {}:{}", back.path, back.line))
                    .child(div().text_size(px(11.)).opacity(0.8).child("⌃-")),
            )
            .into_any_element(),
    )
}

/// Over a name with ⌘ (Ctrl) or ⌥ down while uh is off, in a file rb doesn't
/// read itself: definitions are only guessed by name, and a press turns uh on.
fn uh_card(workbench: &Workbench, state: &State, send: &Send) -> Option<AnyElement> {
    let hover = workbench
        .pull_hover
        .as_ref()
        .filter(|h| state.uh_extras && !state.uh_on() && state.said_of(&h.as_word()) == crate::names::Said::Unread)?;
    Some(
        deferred(
            anchored().position(hover.at + point(px(0.), px(14.))).child(
                div()
                    .id("uh-off-card")
                    .test_support()
                    .occlude()
                    .w(px(300.))
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(ink(BORDER))
                    .bg(ink(BG_MUTED))
                    .text_size(px(12.))
                    .text_color(ink(FG))
                    .child(format!(
                        "uh is off, so {} is found by name only. With uh on, go to definition and peek follow it exactly.",
                        hover.word
                    ))
                    .child(div().flex().child(primary("uh-turn-on", "Turn uh on", None, send(Action::SetUh(true))).h(px(26.)))),
            ),
        )
        .with_priority(3)
        .into_any_element(),
    )
}

/// Unified or Split, as GitHub's toolbar offers: the diff in one column,
/// or the old file beside the new. It's the editor's choice too, so a
/// change shows the same way in both.
fn diff_view(state: &State, prefix: &'static str, send: &Send) -> impl IntoElement {
    let choice = |id: &'static str, text: &'static str, split: bool| {
        let on = state.diff.split == split;
        div()
            .id(SharedString::from(format!("{prefix}{id}")))
            .test_support()
            .role(Role::RadioButton)
            .aria_label(if on {
                format!("{text}, chosen")
            } else {
                text.to_string()
            })
            .h_full()
            .px(px(10.))
            .flex()
            .items_center()
            .text_size(px(12.))
            .text_color(ink(if on { FG } else { FG_MUTED }))
            .when(split, |d| d.border_l_1().border_color(ink(BORDER)))
            .when(on, |d| d.bg(ink(CONTROL)).font_weight(FontWeight::SEMIBOLD))
            .cursor_pointer()
            .hover(|s| s.bg(ink(CONTROL_HOVER)))
            .on_click(send(Action::SetDiff(crate::model::DiffOptions { split, ..state.diff })))
            .child(text)
    };
    div()
        .id(SharedString::from(format!("{prefix}diff-view")))
        .test_support()
        .role(Role::RadioGroup)
        .aria_label("Diff view")
        .flex_none()
        .h(px(28.))
        .flex()
        .rounded(px(6.))
        .border_1()
        .border_color(ink(BORDER))
        .overflow_hidden()
        .child(choice("diff-unified", "Unified", false))
        .child(choice("diff-split", "Split", true))
}

fn viewed_count(viewed: usize, total: usize) -> impl IntoElement {
    div()
        .id("viewed-count")
        .test_support()
        .aria_label(format!("{viewed} of {total} files viewed"))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(12.))
        .text_color(ink(FG_MUTED))
        .child(format!("{viewed} / {total} files viewed"))
        .child(
            div()
                .w(px(80.))
                .h(px(8.))
                .rounded_full()
                .bg(tint(NEUTRAL_MUTED, 0.4))
                .child(div().h_full().rounded_full().bg(ink(SUCCESS)).w(px(if total == 0 {
                    0.
                } else {
                    80. * viewed as f32 / total as f32
                }))),
        )
}

/// A toolbar button that opens its menu under it.
fn menu_button(
    state: &State,
    detail: &Detail,
    menu: Menu,
    prefix: &'static str,
    send: &Send,
    me: &WeakEntity<Workbench>,
) -> impl IntoElement {
    let (id, text) = match menu {
        Menu::FileFilter => ("menu-file-filter", "File filter"),
        Menu::Conversations => ("menu-conversations", "Conversations"),
        Menu::JumpTo => ("menu-jump-to", "Jump to"),
    };
    // The sticky bar's copy of a menu opens only while the bar shows.
    let open = state.menu == Some(menu);
    let filtered = menu == Menu::FileFilter && (state.hide_viewed || !state.hidden_kinds.is_empty());
    div()
        .relative()
        .flex_none()
        .child(
            div()
                .id(SharedString::from(format!("{prefix}{id}")))
                .test_support()
                .role(Role::Button)
                .aria_label(text)
                .h(px(32.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(6.))
                .text_color(ink(if open || filtered { FG } else { FG_MUTED }))
                .font_weight(FontWeight::MEDIUM)
                .when(open, |d| d.bg(ink(CONTROL)))
                .cursor_pointer()
                .hover(|s| s.bg(ink(CONTROL_HOVER)))
                .on_click({
                    let me = me.clone();
                    move |e: &ClickEvent, _: &mut Window, cx: &mut App| {
                        me.update(cx, |this, cx| {
                            // The press that reached this button already
                            // closed its menu; it shouldn't open it again.
                            let closed = this.menu_closed.take();
                            let down = match e {
                                ClickEvent::Mouse(m) => Some(m.down.position),
                                _ => None,
                            };
                            if closed.is_some_and(|(was, at)| was == menu && Some(at) == down) {
                                return;
                            }
                            this.send(Action::ShowMenu(Some(menu)), cx)
                        })
                        .ok();
                    }
                })
                .when(filtered, |d| d.child(div().size(px(6.)).rounded_full().bg(ink(ACCENT))))
                .child(text)
                .child(octicon("triangle-down", FG_MUTED)),
        )
        .when(open && prefix.is_empty(), |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(36.))
                    .left_0()
                    .child(deferred(anchored().child(menu_panel(state, detail, menu, send, me))).with_priority(2)),
            )
        })
        .when(open && !prefix.is_empty(), |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(36.))
                    .right_0()
                    .child(deferred(anchored().child(menu_panel(state, detail, menu, send, me))).with_priority(2)),
            )
        })
}

fn menu_panel(state: &State, detail: &Detail, menu: Menu, send: &Send, me: &WeakEntity<Workbench>) -> impl IntoElement {
    let close = {
        let me = me.clone();
        move |e: &MouseDownEvent, _: &mut Window, cx: &mut App| {
            me.update(cx, |this, cx| {
                if let Some(open) = this.read(|s| s.menu) {
                    this.menu_closed.set(Some((open, e.position)));
                    this.send(Action::ShowMenu(None), cx)
                }
            })
            .ok();
        }
    };
    let item = |id: String, label: AnyElement, icon: Option<(&'static str, u32)>, on_click: OnClick| {
        div()
            .id(SharedString::from(id))
            .test_support()
            .role(Role::MenuItem)
            .min_h(px(32.))
            .px(px(8.))
            .py(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(ink(CONTROL_HOVER)))
            .on_click(on_click)
            .when_some(icon, |d, (icon, color)| d.child(octicon(icon, color)))
            .child(div().flex_1().min_w_0().child(label))
    };
    let check = |on: bool| -> (&'static str, u32) { if on { ("check", FG) } else { ("dot", BG_MUTED) } };
    let mut items: Vec<AnyElement> = Vec::new();
    let heading = match menu {
        Menu::FileFilter => {
            let mut kinds: Vec<(String, usize)> = Vec::new();
            for c in &detail.files {
                let k = kind(&c.path);
                match kinds.iter_mut().find(|(was, _)| *was == k) {
                    Some((_, n)) => *n += 1,
                    None => kinds.push((k, 1)),
                }
            }
            kinds.sort();
            let viewed = detail.files.iter().filter(|c| c.seen).count();
            items.push(
                item(
                    "filter-viewed".into(),
                    div().child(format!("Viewed files ({viewed})")).into_any_element(),
                    Some(check(!state.hide_viewed)),
                    send(Action::ToggleHideViewed),
                )
                .into_any_element(),
            );
            items.push(div().my(px(4.)).h(px(1.)).bg(ink(BORDER)).into_any_element());
            for (k, n) in kinds {
                items.push(
                    item(
                        format!("filter-kind-{k}"),
                        div().child(format!("{k} ({n})")).into_any_element(),
                        Some(check(!state.hidden_kinds.contains(&k))),
                        send(Action::ToggleKind(k.clone())),
                    )
                    .into_any_element(),
                );
            }
            "Show files"
        }
        Menu::Conversations => {
            let open: Vec<&Comment> = detail.comments.iter().filter(|c| !c.resolved).collect();
            if open.is_empty() {
                items.push(
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .text_color(ink(FG_MUTED))
                        .child("No open conversations.")
                        .into_any_element(),
                );
            }
            for c in open {
                let first: String = c.body.lines().next().unwrap_or("").chars().take(60).collect();
                items.push(
                    item(
                        format!("conversation-{}", c.id),
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_family(crate::skin::mono())
                                    .text_size(px(12.))
                                    .text_color(ink(FG_MUTED))
                                    .child(format!("{}:{}", c.path, c.line)),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(format!("{}: {first}", c.author)),
                            )
                            .into_any_element(),
                        Some(("comment-discussion", if c.new { ACCENT } else { FG_MUTED })),
                        send(Action::JumpTo(c.path.clone(), (c.side == Side::Head).then_some(c.line))),
                    )
                    .into_any_element(),
                );
            }
            "Open conversations"
        }
        Menu::JumpTo => {
            for c in state.shown_files(detail) {
                let (icon, color) = status_icon(c.status);
                items.push(
                    item(
                        format!("jump-{}", c.path),
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_family(crate::skin::mono())
                            .text_size(px(12.))
                            .child(c.path.clone())
                            .into_any_element(),
                        Some((icon, color)),
                        send(Action::JumpTo(c.path.clone(), None)),
                    )
                    .into_any_element(),
                );
            }
            "Jump to a file"
        }
    };
    div()
        .id("files-menu")
        .test_support()
        .occlude()
        .role(Role::Menu)
        .aria_label(heading)
        .w(px(340.))
        .max_h(px(420.))
        .overflow_y_scroll()
        .p(px(8.))
        .flex()
        .flex_col()
        .rounded(px(12.))
        .border_1()
        .border_color(ink(BORDER))
        .bg(ink(BG_MUTED))
        .shadow_lg()
        .text_size(px(14.))
        .on_mouse_down_out(close)
        .child(
            div()
                .px(px(8.))
                .pb(px(6.))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink(FG_MUTED))
                .child(heading),
        )
        .children(items)
}

fn status_icon(status: Status) -> (&'static str, u32) {
    match status {
        Status::Added => ("diff-added", SUCCESS),
        Status::Deleted => ("diff-removed", DANGER),
        Status::Renamed => ("diff-renamed", FG_MUTED),
        Status::Modified => ("diff-modified", ATTENTION),
    }
}

/// Works out the file and line at the top of the page, below the bar that
/// stays there: where a jump went until you scroll away from it, and
/// otherwise what the rows on screen say. The Calls panel's This file
/// follows it.
fn whereabouts(workbench: &Workbench, state: &State, detail: &Detail, rows: &[Row], cx: &mut Context<Workbench>) {
    let held = match &*workbench.files_jump.borrow() {
        Some(((_, path, line), true)) => Some((path.clone(), line.unwrap_or(1))),
        _ => None,
    };
    let at = held.or_else(|| {
        let list = &workbench.files_list;
        let top = list.viewport_bounds().top() + px(STICKY + GAP + 1.);
        let first = (list.logical_scroll_top().item_ix..rows.len())
            .find(|ix| list.bounds_for_item(*ix).is_none_or(|b| b.bottom() > top))?;
        // The first row at or after it that belongs to a file.
        rows[first..].iter().find_map(|r| {
            let (file, line) = match *r {
                Row::File { file, .. } | Row::Note { file } => (file, None),
                Row::Line { file, line, split, .. } => (file, Some((line as usize, split))),
                _ => return None,
            };
            let change = detail.files.get(file as usize)?;
            let line = line.and_then(|(i, split)| {
                let d = diff(state, Some(change))?;
                let i = if split { d.split().get(i)?.1? as usize } else { i };
                d.lines.get(i)?.new
            });
            Some((change.path.clone(), line.unwrap_or(1)))
        })
    });
    let Some(at) = at else { return };
    if state.calls.shown && state.calls.file.as_ref() != Some(&at.0) {
        // The next frame tells the store, which is being read here.
        cx.notify();
    }
    *workbench.files_at.borrow_mut() = Some(at);
}

/// The column beside the files: the file tree, and with the Calls panel on
/// offer, tabs to go between the two.
fn side(
    workbench: &Workbench,
    state: &State,
    detail: &Detail,
    top: f32,
    send: &Send,
    me: &WeakEntity<Workbench>,
) -> impl IntoElement {
    let calls = state.has_calls();
    div()
        .id("files-side")
        .occlude()
        .absolute()
        .left(px(margin(state)))
        .top(px(top))
        .bottom(px(GAP))
        .w(px(tree_width(state)))
        .flex()
        .flex_col()
        .gap(px(8.))
        .bg(ink(BG))
        .when(calls, |d| d.child(crate::ui::calls::tabs(state, me)))
        .map(|d| {
            if calls && state.calls.shown {
                d.child(crate::ui::calls::github(workbench, state, me))
            } else {
                d.children(tree(workbench, state, detail, send))
            }
        })
}

/// The file tree, beside the files, staying in view as the page scrolls:
/// its filter, and the files.
fn tree(workbench: &Workbench, state: &State, detail: &Detail, send: &Send) -> [AnyElement; 2] {
    let at = state.at_file.as_ref().map(|(f, _)| f.as_str());
    let shown = state.shown_files(detail);
    let paths: Vec<String> = shown.iter().map(|c| c.path.clone()).collect();
    // A tree as GitHub's: every folder open until you close it, and a
    // folder holding only one folder on one row with it.
    let rows = crate::model::pull_rows(&paths, &state.pull_closed, false);
    let mut talk: HashMap<&str, (usize, bool)> = HashMap::new();
    for c in detail.comments.iter().filter(|c| !c.resolved) {
        let t = talk.entry(c.path.as_str()).or_default();
        t.0 += 1;
        t.1 |= c.new;
    }
    let filter = div()
        .flex_none()
        .h(px(32.))
        .pl(px(8.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(ink(BORDER))
        .bg(ink(BG))
        .child(octicon("filter", FG_MUTED))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Input::new(&workbench.file_filter).id("file-filter").appearance(false)),
        )
        .into_any_element();
    let files = div()
        .id("file-tree")
        .test_support()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .children(rows.into_iter().map(|r| {
            let change = detail.change(&r.path);
            let selected = at == Some(r.path.as_str());
            let (icon, color) = change.map_or(("file-directory-open-fill", FOLDER), |c| status_icon(c.status));
            let (count, new) = talk.get(r.path.as_str()).copied().unwrap_or((0, false));
            let seen = change.is_some_and(|c| c.seen);
            div()
                .id(SharedString::from(format!("file-tree-{}", r.path)))
                .test_support()
                .role(Role::TreeItem)
                .aria_label(r.path.clone())
                .flex_none()
                .relative()
                .h(px(32.))
                .pl(px(8. + 16. * r.depth as f32))
                .pr(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(6.))
                .when(selected, |d| d.bg(ink(CONTROL)))
                .when(r.folder, |d| d.text_color(ink(FG_MUTED)))
                .cursor_pointer()
                .hover(|s| s.bg(ink(CONTROL_HOVER)))
                .on_click(send(if r.folder {
                    Action::TogglePullFolder(r.path.clone())
                } else {
                    Action::JumpTo(r.path.clone(), None)
                }))
                .when(r.folder, |d| d.aria_expanded(r.open))
                .when(selected, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(6.))
                            .w(px(4.))
                            .h(px(20.))
                            .rounded(px(2.))
                            .bg(ink(ACCENT)),
                    )
                })
                .when(r.folder, |d| {
                    d.child(octicon(if r.open { "chevron-down" } else { "chevron-right" }, FG_MUTED))
                })
                .child(octicon(
                    match (r.folder, r.open) {
                        (true, true) => "file-directory-open-fill",
                        (true, false) => "file-directory-fill",
                        _ => "file",
                    },
                    if r.folder { FOLDER } else { FG_MUTED },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .when(seen, |d| d.text_color(ink(FG_MUTED)))
                        .when(change.is_some_and(|c| c.status == Status::Deleted), |d| {
                            d.line_through()
                        })
                        .child(r.name.clone()),
                )
                .when(count > 0, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .text_size(px(12.))
                            .text_color(ink(if new { ACCENT } else { FG_MUTED }))
                            .child(octicon("comment", if new { ACCENT } else { FG_MUTED }))
                            .child(count.to_string()),
                    )
                })
                .when(!r.folder, |d| d.child(octicon(icon, color)))
        }))
        .into_any_element();
    [filter, files]
}

/// A file's header: fold, counts, its name, Viewed and open in the editor.
fn file_header(state: &State, change: &Change, folded: bool, edge: Rgba, send: &Send) -> impl IntoElement {
    let path = change.path.clone();
    let (added, removed) = (change.added.unwrap_or(0), change.removed.unwrap_or(0));
    let open_threads = state
        .detail()
        .map(|d| d.comments.iter().filter(|c| c.path == path && !c.resolved).count())
        .unwrap_or(0);
    div()
        .id(SharedString::from(format!("file-{path}")))
        .test_support()
        .role(Role::Group)
        .aria_label(path.clone())
        .h(px(44.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .bg(ink(BG_MUTED))
        .border_1()
        .border_color(edge)
        .map(|d| if folded { d.rounded(px(6.)) } else { d.rounded_t(px(6.)) })
        .child(
            div()
                .id(SharedString::from(format!("fold-{path}")))
                .test_support()
                .role(Role::Button)
                .aria_label(if folded { "Show the diff" } else { "Hide the diff" })
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(ink(CONTROL_HOVER)))
                .on_click(send(Action::FoldFile(
                    if change.seen && !state.folded.contains(&path) {
                        format!("!{path}")
                    } else {
                        path.clone()
                    },
                )))
                .child(octicon(if folded { "chevron-right" } else { "chevron-down" }, FG_MUTED)),
        )
        .child(
            div()
                .font_family(crate::skin::mono())
                .text_size(px(12.))
                .child(format!("{}", added + removed)),
        )
        .child(blocks(added, removed))
        .child(
            div()
                .id(SharedString::from(format!("file-name-{path}")))
                .test_support()
                .role(Role::Link)
                .aria_label(format!("Open {path} in the editor"))
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_family(crate::skin::mono())
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|s| s.text_color(ink(ACCENT)))
                .when(change.status == Status::Deleted, |d| {
                    d.line_through().text_color(ink(FG_MUTED))
                })
                .on_click(send(Action::OpenInEditor(path.clone())))
                .child(match &change.from {
                    Some(from) => format!("{from} → {path}"),
                    None => path.clone(),
                }),
        )
        .child(
            div()
                .id(SharedString::from(format!("copy-path-{path}")))
                .test_support()
                .role(Role::Button)
                .aria_label("Copy the file's path")
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(ink(CONTROL_HOVER)))
                .on_click(send(Action::Copy {
                    text: path.clone(),
                    notice: format!("Copied {path}."),
                }))
                .child(octicon("copy", FG_MUTED)),
        )
        .child(div().flex_1())
        .when(open_threads > 0, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .text_color(ink(FG_MUTED))
                    .child(octicon("comment", FG_MUTED))
                    .child(open_threads.to_string()),
            )
        })
        .child(
            div()
                .id(SharedString::from(format!("viewed-{path}")))
                .test_support()
                .role(Role::CheckBox)
                .aria_label(if change.seen { "Viewed" } else { "Not viewed" })
                .h(px(28.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(6.))
                .border_1()
                .border_color(ink(if change.seen { VIEWED } else { BORDER }))
                .bg(if change.seen {
                    tint(HUNK, 0.15)
                } else {
                    ink(CONTROL).into()
                })
                .text_size(px(12.))
                .cursor_pointer()
                .on_click(send(Action::MarkSeen(vec![path.clone()], change.seen)))
                .child(
                    div()
                        .size(px(14.))
                        .rounded(px(3.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_1()
                        .border_color(ink(if change.seen { ACCENT } else { FG_MUTED }))
                        .when(change.seen, |d| {
                            d.bg(ink(ACCENT)).child(octicon("check", ON_COLOR).size(px(12.)))
                        }),
                )
                .child("Viewed"),
        )
        .child(
            div()
                .id(SharedString::from(format!("open-{path}")))
                .test_support()
                .role(Role::Button)
                .aria_label(format!("Open {path} in the editor"))
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(ink(CONTROL_HOVER)))
                .on_click(send(Action::OpenInEditor(path.clone())))
                .child(octicon("file-code", FG_MUTED)),
        )
}

/// One line of a diff, with a + to comment on it when the pointer is
/// over it. Shift-click a second line to comment on the lines between.
#[allow(clippy::too_many_arguments)]
fn diff_row(
    state: &State,
    change: &Change,
    d: &FileDiff,
    i: usize,
    frame: (f32, Rgba, bool),
    hovered: bool,
    link: Option<&PullHover>,
    me: &WeakEntity<Workbench>,
) -> AnyElement {
    let (left, edge, last) = frame;
    let line = &d.lines[i];
    let (row_bg, number_bg, marker) = line_colours(line.kind);
    let target = match line.kind {
        LineKind::Hunk => None,
        LineKind::Removed => line.old.map(|n| (Side::Base, n)),
        _ => line.new.map(|n| (Side::Head, n)),
    };
    // Lines picked for the comment being written.
    let picked = target.is_some_and(|(side, n)| {
        state.composer.as_ref().is_some_and(|c| {
            c.reply_to.is_none() && c.path == change.path && c.side == side && (c.from..=c.line).contains(&n)
        })
    });
    let (row_bg, number_bg) = if picked || landed(state, change, line) {
        (tint(PICKED, 0.15), tint(PICKED, 0.4))
    } else {
        (row_bg, number_bg)
    };
    // Each line is five elements: its margins, the row, its two numbers and its text,
    // with the marker in the text, so a screen of lines stays cheap to lay
    // out on every frame of a scroll.
    let num = |n: Option<u32>| {
        div()
            .flex_none()
            .w(px(52.))
            .pr(px(10.))
            .text_right()
            .bg(number_bg)
            .text_color(ink(FG_MUTED))
            .child(n.map(|n| SharedString::from(n.to_string())).unwrap_or_default())
    };
    let code: AnyElement = if line.kind == LineKind::Hunk {
        div()
            .pl(px(22.))
            .text_color(ink(FG_MUTED))
            .child(crate::ui::select::styled("hunk", i, line.text.clone(), []))
            .into_any_element()
    } else {
        // The + or - beside the text, so a copy is the code alone.
        let paint = d.paint(i);
        div()
            .flex_1()
            .min_w_0()
            .pl(px(8.))
            .overflow_hidden()
            .flex()
            .child(div().flex_none().child(marker))
            .child(code_line(change, line, i, paint.to_vec(), 0, link, state.mac, me))
            .into_any_element()
    };
    // The + shows on the line under the pointer, and on the lines picked.
    let add = target
        .filter(|_| hovered || picked)
        .map(|(side, n)| add_comment(change, side, n, 94., me));
    let id = match target {
        Some((side, n)) => format!("line-{}-{}-{n}", change.path, side_name(side)),
        None => format!("hunk-{}-{i}", change.path),
    };
    let hover_key = (change.path.clone(), i);
    let me = me.clone();
    let row = div()
        .id(SharedString::from(id))
        .test_support()
        .relative()
        .h(px(if last { 21. } else { 20. }))
        .flex()
        .border_l_1()
        .border_r_1()
        .border_color(edge)
        .when(last, |d| d.border_b_1().rounded_b(px(6.)).overflow_hidden())
        .bg(row_bg)
        .font_family(crate::skin::mono())
        .text_size(px(12.))
        .line_height(px(20.))
        .whitespace_nowrap()
        .when(target.is_some(), |d| d.on_hover(track_hover(&me, hover_key)))
        .map(|d| {
            if line.kind == LineKind::Hunk {
                d.child(
                    div()
                        .flex_none()
                        .w(px(104.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(number_bg)
                        .child(octicon("unfold", ACCENT)),
                )
            } else {
                d.child(num(line.old)).child(num(line.new))
            }
        })
        .child(code)
        .children(add);
    // The page's margins sit outside the box, so the row's colour and
    // borders run the box's full width.
    div().pl(px(left)).pr(px(margin(state))).child(row).into_any_element()
}

/// The + that starts a comment on a line, or with Shift held, on the
/// lines from the comment's first down to this one.
fn add_comment(change: &Change, side: Side, n: u32, left: f32, me: &WeakEntity<Workbench>) -> impl IntoElement {
    let me = me.clone();
    let path = change.path.clone();
    div()
        .id(SharedString::from(format!(
            "add-comment-{}-{}-{n}",
            change.path,
            side_name(side)
        )))
        .test_support()
        .role(Role::Button)
        .aria_label(format!("Comment on line {n}"))
        .absolute()
        .left(px(left))
        .top(px(1.))
        .size(px(18.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .bg(ink(ACCENT))
        .cursor_pointer()
        .on_click(move |e: &ClickEvent, _: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            let shift = e.modifiers().shift;
            me.update(cx, |this, cx| {
                let from = this.read(|s| {
                    s.composer
                        .as_ref()
                        .filter(|c| shift && c.reply_to.is_none() && c.path == path && c.side == side)
                        .map(|c| c.from)
                });
                this.send(
                    Action::StartComment {
                        path: path.clone(),
                        side,
                        from: from.unwrap_or(n),
                        line: n,
                    },
                    cx,
                );
            })
            .ok();
        })
        .child(octicon("plus", ON_COLOR).size(px(14.)))
}

/// Whether a jump landed on this line: its number counts in the file as it is
/// now, or for a removed line's names, at the base.
fn landed(state: &State, change: &Change, line: &DiffLine) -> bool {
    state.landed.as_ref().is_some_and(|(path, side, n)| {
        let own = if *side == Side::Base { line.old } else { line.new };
        *path == change.path && own == Some(*n) && line.kind != LineKind::Hunk
    })
}

/// A line's colours: its row, its number and the marker before its text.
fn line_colours(kind: LineKind) -> (Hsla, Hsla, &'static str) {
    match kind {
        LineKind::Added => (tint(SUCCESS_BORDER, 0.15), tint(SUCCESS, 0.3), "+ "),
        LineKind::Removed => (tint(DANGER, 0.1), tint(DANGER, 0.3), "- "),
        LineKind::Hunk => (tint(HUNK, 0.1), tint(HUNK, 0.15), ""),
        LineKind::Same => (tint(0x000000, 0.0), tint(0x000000, 0.0), "  "),
    }
}

/// Keeps which line the pointer is over, for its +.
fn track_hover(me: &WeakEntity<Workbench>, key: (String, usize)) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    let me = me.clone();
    move |on: &bool, _: &mut Window, cx: &mut App| {
        let on = *on;
        me.update(cx, |this, cx| {
            let mut at = this.hover_line.borrow_mut();
            let was = at.as_ref() == Some(&key);
            if on && !was {
                *at = Some(key.clone());
            } else if !on && was {
                *at = None;
            } else {
                return;
            }
            drop(at);
            cx.notify();
        })
        .ok();
    }
}

/// One row of a diff side by side, as GitHub's Split view draws it: the
/// old file's line on the left with its number, the new file's on the
/// right, and an empty side where a line was only removed or only added.
/// A hunk's header runs across both.
#[allow(clippy::too_many_arguments)]
fn split_row(
    state: &State,
    change: &Change,
    d: &FileDiff,
    pair: Pair,
    frame: (f32, Rgba, bool),
    hovered: Option<usize>,
    link: Option<&PullHover>,
    me: &WeakEntity<Workbench>,
) -> AnyElement {
    let (left, edge, last) = frame;
    let row = |id: String| {
        div()
            .id(SharedString::from(id))
            .test_support()
            .relative()
            // A long line wraps, and the row grows to its taller side, so
            // the two sides stay lined up.
            .min_h(px(if last { 21. } else { 20. }))
            .flex()
            .border_l_1()
            .border_r_1()
            .border_color(edge)
            .when(last, |d| d.border_b_1().rounded_b(px(6.)).overflow_hidden())
            .font_family(crate::skin::mono())
            .text_size(px(12.))
            .line_height(px(20.))
    };
    // A hunk's header, across both sides.
    if let (Some(l), Some(r)) = pair
        && l == r
        && d.lines[l as usize].kind == LineKind::Hunk
    {
        let (row_bg, number_bg, _) = line_colours(LineKind::Hunk);
        let element =
            row(format!("hunk-{}-{l}", change.path))
                .bg(row_bg)
                .child(
                    div()
                        .flex_none()
                        .w(px(52.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(number_bg)
                        .child(octicon("unfold", ACCENT)),
                )
                .child(div().pl(px(22.)).whitespace_nowrap().text_color(ink(FG_MUTED)).child(
                    crate::ui::select::styled("hunk", l as usize, d.lines[l as usize].text.clone(), []),
                ));
        return div()
            .pl(px(left))
            .pr(px(margin(state)))
            .child(element)
            .into_any_element();
    }
    let half = |at: Option<u32>, right: bool| -> AnyElement {
        let Some(i) = at.map(|i| i as usize) else {
            // Nothing on this side: the line was only added, or only removed.
            return div()
                .flex_1()
                .min_w_0()
                .bg(tint(NEUTRAL_MUTED, 0.1))
                .when(!right, |d| d.border_r_1().border_color(ink(BORDER)))
                .into_any_element();
        };
        let line = &d.lines[i];
        let (row_bg, number_bg, marker) = line_colours(line.kind);
        // The right side comments on the new file, the left on lines only
        // the old file has; an unchanged line takes comments on the right.
        let target = match (right, line.kind) {
            (false, LineKind::Removed) => line.old.map(|n| (Side::Base, n)),
            (true, LineKind::Added | LineKind::Same) => line.new.map(|n| (Side::Head, n)),
            _ => None,
        };
        let picked = target.is_some_and(|(side, n)| {
            state.composer.as_ref().is_some_and(|c| {
                c.reply_to.is_none() && c.path == change.path && c.side == side && (c.from..=c.line).contains(&n)
            })
        });
        let (row_bg, number_bg) = if picked || landed(state, change, line) {
            (tint(PICKED, 0.15), tint(PICKED, 0.4))
        } else {
            (row_bg, number_bg)
        };
        let number = if right { line.new } else { line.old };
        let paint = d.paint(i);
        let id = match target {
            Some((side, n)) => format!("line-{}-{}-{n}", change.path, side_name(side)),
            None => format!("line-{}-{}-{i}", change.path, if right { "right" } else { "left" }),
        };
        let add = target
            .filter(|_| hovered == Some(i) || picked)
            .map(|(side, n)| add_comment(change, side, n, 42., me));
        div()
            .id(SharedString::from(id))
            .test_support()
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .bg(row_bg)
            .when(!right, |d| d.border_r_1().border_color(ink(BORDER)))
            .when(target.is_some(), |d| {
                d.on_hover(track_hover(me, (change.path.clone(), i)))
            })
            .child(
                div()
                    .flex_none()
                    .w(px(52.))
                    .pr(px(10.))
                    .text_right()
                    .bg(number_bg)
                    .text_color(ink(FG_MUTED))
                    .child(number.map(|n| SharedString::from(n.to_string())).unwrap_or_default()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(8.))
                    .pr(px(8.))
                    .flex()
                    .child(div().flex_none().child(marker))
                    // The right side reads after the whole left, so a drag
                    // down one side stays on it.
                    .child(div().flex_1().min_w_0().child(code_line(
                        change,
                        line,
                        i,
                        paint.to_vec(),
                        if right { crate::ui::select::RIGHT } else { 0 },
                        link,
                        state.mac,
                        me,
                    ))),
            )
            .children(add)
            .into_any_element()
    };
    let (l, r) = pair;
    let element = row(format!(
        "split-{}-{}-{}",
        change.path,
        l.map_or(-1, i64::from),
        r.map_or(-1, i64::from)
    ))
    .child(half(l, false))
    .child(half(r, true));
    div()
        .pl(px(left))
        .pr(px(margin(state)))
        .child(element)
        .into_any_element()
}

/// Where a line's names are read: a removed line's in the base, the rest
/// as the file is now.
fn word_side(line: &DiffLine) -> Option<(Side, u32)> {
    match line.kind {
        LineKind::Hunk => None,
        LineKind::Removed => line.old.map(|n| (Side::Base, n)),
        _ => line.new.map(|n| (Side::Head, n)),
    }
}

/// A line's code, as [`code_text`], where ⌘-click (Ctrl-click) on a name
/// goes to its definition and ⌥-click peeks at it, the name underlined
/// while one of those keys is down. A plain click picks the name for F12.
#[allow(clippy::too_many_arguments)]
fn code_line(
    change: &Change,
    line: &DiffLine,
    i: usize,
    paint: Vec<(Range<usize>, HighlightStyle)>,
    after: u64,
    link: Option<&PullHover>,
    mac: bool,
    me: &WeakEntity<Workbench>,
) -> AnyElement {
    let Some((side, n)) = word_side(line) else {
        return code_text(i, &line.text, paint.into_iter(), after).into_any_element();
    };
    let mut paint = paint;
    if let Some(h) = link.filter(|h| h.side == side && h.line == n) {
        let link = HighlightStyle {
            color: Some(ink(ACCENT).into()),
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(ink(ACCENT).into()),
                wavy: false,
            }),
            ..Default::default()
        };
        paint = overlay(paint, h.span.clone(), link);
    }
    let text = line.text.clone();
    let path = change.path.clone();
    let me = me.clone();
    super::hit::hit(
        code_text(i, &line.text, paint.into_iter(), after),
        text.clone(),
        move |event, _, cx| {
            let word = |offset: usize| crate::ui::code::word_at(&text, offset).map(|(span, w)| (span, w.to_string()));
            let at_word = |offset: usize| {
                word(offset).map(|(span, w)| crate::model::Word {
                    path: path.clone(),
                    line: n,
                    word: w,
                    side,
                    col: Some(span.start as u32),
                })
            };
            match event {
                super::hit::HitEvent::Move { offset, modifiers, at } => {
                    let keyed = modifiers.alt || if mac { modifiers.platform } else { modifiers.control };
                    let hover = offset.filter(|_| keyed).and_then(word).map(|(span, word)| PullHover {
                        path: path.clone(),
                        side,
                        line: n,
                        span,
                        word,
                        at: *at,
                    });
                    me.update(cx, |this, cx| this.pull_hovered(hover, cx)).ok();
                }
                super::hit::HitEvent::Down { offset, modifiers } => {
                    let Some(word) = at_word(*offset) else { return };
                    let link = if mac { modifiers.platform } else { modifiers.control };
                    let action = if modifiers.alt {
                        Action::PeekDefinition(word)
                    } else if link {
                        Action::GoToDefinition(word)
                    } else {
                        return;
                    };
                    cx.stop_propagation();
                    me.update(cx, |this, cx| {
                        this.pull_hover = None;
                        this.send(action, cx)
                    })
                    .ok();
                }
                super::hit::HitEvent::Click { offset, modifiers } => {
                    if modifiers.alt || modifiers.platform || modifiers.control {
                        return;
                    }
                    let word = at_word(*offset);
                    me.update(cx, |this, cx| this.send(Action::HighlightWord(word), cx))
                        .ok();
                }
            }
        },
    )
    .into_any_element()
}

/// Styles laid over `span`, keeping the ranges in order and apart, as
/// the text's highlights must be.
pub(crate) fn overlay(
    paint: Vec<(Range<usize>, HighlightStyle)>,
    span: Range<usize>,
    style: HighlightStyle,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut out = Vec::new();
    let mut at = span.start;
    let mut placed = false;
    for (r, s) in paint {
        if r.end <= span.start || r.start >= span.end {
            if r.start >= span.end && !placed {
                if at < span.end {
                    out.push((at..span.end, style));
                }
                placed = true;
            }
            out.push((r, s));
            continue;
        }
        if r.start < span.start {
            out.push((r.start..span.start, s));
        }
        let (from, to) = (r.start.max(span.start), r.end.min(span.end));
        if at < from {
            out.push((at..from, style));
        }
        out.push((from..to, s.highlight(style)));
        at = to;
        if r.end > span.end {
            if !placed {
                placed = true;
            }
            out.push((span.end..r.end, s));
        }
    }
    if !placed && at < span.end {
        out.push((at..span.end, style));
    }
    out
}

/// A line's code, to select and copy without its number or marker. An
/// empty line holds a character that takes no room, so it keeps its height
/// and its place when copied.
fn code_text(
    i: usize,
    text: &str,
    paint: impl Iterator<Item = (Range<usize>, HighlightStyle)>,
    after: u64,
) -> gpui_kit::base::SelectableText {
    let shown = if text.is_empty() {
        crate::ui::select::BLANK.to_string()
    } else {
        text.to_string()
    };
    crate::ui::select::styled_after("code", i, shown, paint, after)
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Head => "head",
        Side::Base => "base",
    }
}

#[cfg(test)]
mod overlay_tests {
    use super::overlay;
    use gpui_kit::HighlightStyle;

    #[test]
    fn a_link_lays_over_the_colours_in_order() {
        let red = HighlightStyle {
            font_weight: Some(gpui_kit::FontWeight::BOLD),
            ..Default::default()
        };
        let link = HighlightStyle {
            fade_out: Some(0.5),
            ..Default::default()
        };
        let out = overlay(vec![(0..3, red), (8..13, red), (20..25, red)], 6..11, link);
        let ranges: Vec<_> = out.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, [0..3, 6..8, 8..11, 11..13, 20..25]);
        assert_eq!(out[2].1.font_weight, red.font_weight);
        assert_eq!(out[2].1.fade_out, Some(0.5));
        let alone = overlay(vec![(0..3, red)], 5..7, link);
        assert_eq!(alone.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(), [0..3, 5..7]);
    }
}

#[cfg(test)]
mod tests {
    use super::{Row, splices};

    fn file(file: u32, lines: u32) -> Vec<Row> {
        let mut rows = vec![Row::File { file, folded: false }];
        if lines == 0 {
            rows.push(Row::Note { file });
        }
        for line in 0..lines {
            rows.push(Row::Line {
                file,
                line,
                last: line + 1 == lines,
                split: false,
            });
        }
        rows.push(Row::Gap);
        rows
    }

    fn page(files: &[(u32, u32)]) -> Vec<Row> {
        let mut rows = vec![Row::Head];
        for &(f, n) in files {
            rows.extend(file(f, n));
        }
        rows.push(Row::End);
        rows
    }

    /// The old rows after the splices, each taking its rows from where they
    /// sit in the new: after the splices still to come, which are above it.
    fn apply(old: &[Row], new: &[Row]) -> Vec<Row> {
        let s = splices(old, new);
        let mut rows = old.to_vec();
        for (i, (range, count)) in s.iter().enumerate() {
            let shift: isize = s[i + 1..].iter().map(|(r, c)| *c as isize - r.len() as isize).sum();
            let at = (range.start as isize + shift) as usize;
            rows.splice(range.clone(), new[at..at + count].iter().copied());
        }
        rows
    }

    #[test]
    fn files_loading_above_and_below_splice_on_their_own() {
        // Three files load at once; the one in the middle was already there.
        let old = page(&[(0, 0), (1, 4), (2, 0)]);
        let new = page(&[(0, 5), (1, 4), (2, 3)]);
        let s = splices(&old, &new);
        assert_eq!(s.len(), 2, "{s:?}");
        // Last first, and neither touches file 1's rows (3..9 in the old).
        assert_eq!(s[0], (11..12, 3));
        assert_eq!(s[1], (2..3, 5));
        for (r, _) in &s {
            assert!(r.end <= 3 || r.start >= 9, "{r:?} reaches file 1");
        }
        assert_eq!(apply(&old, &new), new);
    }

    #[test]
    fn a_file_added_or_gone_splices_once() {
        let old = page(&[(0, 2), (1, 2)]);
        let new = page(&[(1, 2)]);
        assert_eq!(splices(&old, &new), vec![(1..5, 0)]);
        assert!(splices(&new, &new).is_empty());
    }
}
