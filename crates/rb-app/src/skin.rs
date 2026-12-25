//! The colours and fonts the window draws in. They're its own dark ones,
//! unless an app that draws a piece of it inside its own window gives
//! others.

use std::cell::RefCell;
use std::collections::HashMap;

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
    static SKIN: RefCell<Skin> = RefCell::new(Skin::default());
}

/// Draws in these from the next frame on.
pub fn wear(skin: Skin) {
    SKIN.with(|s| *s.borrow_mut() = skin);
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
