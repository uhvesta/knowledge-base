//! Text that can be selected with the pointer and copied, as on GitHub's
//! pages: one drag can run across paragraphs, comments and lines, in the
//! order they're read.
//!
//! The window's selection orders what it covers by a number each piece of
//! text carries. Text drawn in a frame gets the next number in the order
//! it's built, from where [`begin`] last started it, so a page is read top
//! to bottom. A virtual list starts each row at a number of its own, from
//! its place, so rows built in any order still read in the list's order.

use std::cell::Cell;
use std::hash::{Hash, Hasher};

use gpui_kit::base::SelectableText;
use gpui_kit::{ElementId, HighlightStyle, SharedString};

thread_local! {
    static NEXT: Cell<u64> = const { Cell::new(0) };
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

/// The next number in reading order.
pub fn next() -> u64 {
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
    let text = text.into();
    SelectableText::new(id(kind, 0, &text), text).document_order(next())
}

/// The same, with ranges styled, such as a line's syntax colours.
pub fn styled(
    kind: &str,
    n: usize,
    text: impl Into<SharedString>,
    highlights: impl IntoIterator<Item = (std::ops::Range<usize>, HighlightStyle)>,
) -> SelectableText {
    let text = text.into();
    SelectableText::new(id(kind, n, &text), text)
        .highlights(highlights)
        .document_order(next())
}

/// What an empty line of code holds: a character that takes no room, so
/// the line keeps its height and, unlike a space, its place in a copy. The
/// window's selection drops a piece whose text is blank.
pub const BLANK: &str = "\u{200B}";

/// The selection as it's copied: empty lines empty again.
pub fn copied(text: &str) -> String {
    text.replace(BLANK, "").trim().to_string()
}
