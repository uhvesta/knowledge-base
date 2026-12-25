//! The colours and fonts the window draws in. They're its own dark ones,
//! unless an app that draws a piece of it inside its own window gives
//! others.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

/// Another app's colours, each for one of ours ([`crate::theme`] and
/// [`crate::ui::primer`] name them), and its fonts. What it leaves out
/// stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Skin {
    pub colors: HashMap<u32, u32>,
    pub sans: Option<&'static str>,
    pub mono: Option<&'static str>,
}

thread_local! {
    static SKIN: RefCell<Arc<Skin>> = RefCell::default();
    static CHANGES: Cell<u64> = const { Cell::new(0) };
}

/// Draws in these from the next frame on.
pub fn wear(skin: Skin) {
    if *worn() != skin {
        CHANGES.set(CHANGES.get() + 1);
        put_on(Arc::new(skin));
    }
}

fn put_on(skin: Arc<Skin>) {
    SKIN.with(|s| *s.borrow_mut() = skin);
}

/// The skin of this thread, for work of it that another one does.
pub(crate) fn worn() -> Arc<Skin> {
    SKIN.with(|s| s.borrow().clone())
}

/// How often the skin has changed, for what is kept in its colours.
pub(crate) fn changes() -> u64 {
    CHANGES.get()
}

/// Does `work` in `skin`, on whichever thread.
pub(crate) fn within<T>(skin: &Arc<Skin>, work: impl FnOnce() -> T) -> T {
    put_on(skin.clone());
    work()
}

/// What `color`, one of ours, is drawn in.
pub(crate) fn color(color: u32) -> u32 {
    SKIN.with(|s| s.borrow().colors.get(&color).copied().unwrap_or(color))
}

/// The interface font.
pub(crate) fn sans() -> &'static str {
    SKIN.with(|s| s.borrow().sans).unwrap_or_else(kb_app::theme::sans)
}

/// Paths, shortcuts and code.
pub(crate) fn mono() -> &'static str {
    SKIN.with(|s| s.borrow().mono).unwrap_or_else(kb_app::theme::mono)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skin_changes_only_what_it_names() {
        wear(Skin {
            colors: HashMap::from([(0x0D1117, 0xFFFFFF)]),
            mono: Some("Courier"),
            ..Skin::default()
        });
        assert_eq!([color(0x0D1117), color(0x010409)], [0xFFFFFF, 0x010409]);
        assert_eq!((mono(), sans()), ("Courier", kb_app::theme::sans()));
        wear(Skin::default());
        assert_eq!(color(0x0D1117), 0x0D1117);
    }
}
