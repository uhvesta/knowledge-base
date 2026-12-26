//! Text that can be selected with the pointer and copied, as on GitHub's
//! pages: one drag can run across paragraphs, comments and lines, in the
//! order they're read.
//!
//! The window's selection orders what it covers by a number each piece of
//! text carries. Text drawn in a frame gets the next number in the order
//! it's built, from where [`begin`] last started it, so a page is read top
//! to bottom. A virtual list starts each row at a number of its own, from
//! its place, so rows built in any order still read in the list's order.

//!
//! Select All goes past what's drawn, which the window's selection can't:
//! while a page is selected whole, its text is drawn with the selection's
//! colour behind it ([`cover`]), and a copy asks each piece of text what it
//! says ([`said`]), rows out of view too.

use std::cell::{Cell, RefCell};
use std::hash::{Hash, Hasher};
use std::ops::Range;

use gpui_kit::base::SelectableText;
use gpui_kit::{ElementId, HighlightStyle, Hsla, SharedString};

thread_local! {
    static NEXT: Cell<u64> = const { Cell::new(0) };
    static COVER: Cell<Option<Hsla>> = const { Cell::new(None) };
    static SAID: RefCell<Option<Vec<(u64, SharedString)>>> = const { RefCell::new(None) };
}

/// Where the rows of a virtual list start, above anything else on a page.
pub const ROWS: u64 = 1 << 40;
/// How far apart two rows' numbers are.
pub const ROW: u64 = 1 << 12;
/// What puts the right side of a split diff after every line of the left,
/// so a drag down one side stays on it.
pub const RIGHT: u64 = 1 << 39;

/// Numbers the text built from here on from `base`.
pub fn begin(base: u64) {
    NEXT.with(|n| n.set(base));
}

/// Draws the text from here on as selected, in this colour, or as it is.
pub fn cover(colour: Option<Hsla>) {
    COVER.with(|c| c.set(colour));
}

/// What the text built by `draw` says, in reading order, as it's copied.
pub fn said(draw: impl FnOnce()) -> String {
    SAID.with(|s| *s.borrow_mut() = Some(Vec::new()));
    draw();
    let mut all = SAID.with(|s| s.borrow_mut().take()).unwrap_or_default();
    all.sort_by_key(|(order, _)| *order);
    let lines: Vec<&str> = all.iter().map(|(_, text)| &**text).collect();
    copied(&lines.join("\n"))
}

/// Has `text` in the copy too, where it's shown but doesn't select.
pub fn say(text: impl Into<SharedString>) {
    let order = next();
    SAID.with(|s| {
        if let Some(said) = s.borrow_mut().as_mut() {
            said.push((order, text.into()));
        }
    });
}

/// The next number in reading order.
fn next() -> u64 {
    NEXT.with(|n| {
        let v = n.get() + 1;
        n.set(v);
        v
    })
}

/// An id for selectable text, from what it says and where it sits among
/// its siblings, so it keeps its selection from frame to frame.
pub fn id(kind: &str, n: usize, text: &str) -> ElementId {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    ElementId::Name(SharedString::from(format!("{kind}-{n}-{:x}", h.finish())))
}

/// Text that selects, numbered in reading order.
pub fn text(kind: &str, text: impl Into<SharedString>) -> SelectableText {
    styled(kind, 0, text, [])
}

/// The same, with ranges styled, such as a line's syntax colours.
pub fn styled(
    kind: &str,
    n: usize,
    text: impl Into<SharedString>,
    highlights: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
) -> SelectableText {
    styled_after(kind, n, text, highlights, 0)
}

/// The same, numbered `after` further on.
pub fn styled_after(
    kind: &str,
    n: usize,
    text: impl Into<SharedString>,
    highlights: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    after: u64,
) -> SelectableText {
    let text = text.into();
    let order = next() + after;
    SAID.with(|s| {
        if let Some(said) = s.borrow_mut().as_mut() {
            said.push((order, text.clone()));
        }
    });
    let mut highlights: Vec<_> = highlights.into_iter().collect();
    if let Some(colour) = COVER.with(Cell::get) {
        let behind = HighlightStyle {
            background_color: Some(colour),
            ..HighlightStyle::default()
        };
        highlights = super::pull::files::overlay(highlights, 0..text.len(), behind);
    }
    SelectableText::new(id(kind, n, &text), text)
        .highlights(highlights)
        .document_order(order)
}

/// What an empty line of code holds: a character that takes no room, so
/// the line keeps its height and, unlike a space, its place in a copy. The
/// window's selection drops a piece whose text is blank.
pub const BLANK: &str = "\u{200B}";

/// The selection as it's copied: empty lines empty again.
pub fn copied(text: &str) -> String {
    text.replace(BLANK, "").trim().to_string()
}
