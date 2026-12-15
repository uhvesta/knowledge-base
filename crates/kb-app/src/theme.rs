//! The colours, fonts and sizes of the mockups, in one place.

use gpui_kit::{Hsla, Rgba, rgb, rgba};

/// Text.
pub const TEXT: u32 = 0x1D1D1F;
/// Secondary text: counts, captions, meta.
pub const MUTED: u32 = 0x6E6E73;
/// Body text that's a little lighter than `TEXT`: tags, the footer.
pub const SOFT: u32 = 0x3A3A3C;
pub const WHITE: u32 = 0xFFFFFF;

/// The title bar and footer.
pub const CHROME: u32 = 0xF6F6F8;
pub const SIDEBAR: u32 = 0xF2F2F6;
pub const INSPECTOR: u32 = 0xFAFAFC;
/// Lines between the window's parts.
pub const HAIRLINE: u32 = 0xE3E3E8;
/// Borders of controls.
pub const CONTROL: u32 = 0xD2D2D7;
pub const SEARCH_FIELD: u32 = 0xE9E9EE;
/// A pressed toolbar button.
pub const PRESSED: u32 = 0xE3E3E8;
/// A row under the pointer.
pub const HOVER: u32 = 0xE8E8ED;

pub const ACCENT: u32 = 0x0066CC;
/// The selected row's fill.
pub const SELECTION: u32 = 0x0A63CE;
/// Secondary text on the selection.
pub const ON_SELECTION: u32 = 0xD6E7FA;
/// Text selected in a note, to comment on.
pub const SELECTED_TEXT: u32 = 0xCFE3FA;
pub const LINK: u32 = 0x0066CC;
pub const SYNCED: u32 = 0x1F7A3A;
pub const PENDING: u32 = 0xB25E00;
pub const DANGER: u32 = 0xD93025;
/// The mark on a note an agent changed recently.
pub const AGENT_CHANGE: u32 = 0xF03E32;

pub const TAG: u32 = 0xF2F2F6;
pub const TYPE_FILL: u32 = 0xEEE8F8;
pub const TYPE_TEXT: u32 = 0x5B2DA0;
pub const DASHED: u32 = 0xC7C7CC;

pub const FIGURE: u32 = 0xFBFBFD;
pub const FIGURE_BORDER: u32 = 0xE5E5EA;
pub const NODE_BORDER: u32 = 0x8E8E93;
pub const NODE_FIRST: u32 = 0xE6F0FB;
pub const CODE_FILL: u32 = 0xF5F5F7;

pub const BOARD: u32 = 0xF7F7F9;
pub const SEGMENTED: u32 = 0xEDEDF0;
pub const PALETTE_LINE: u32 = 0xEFEFF3;

pub fn color(hex: u32) -> Rgba {
    rgb(hex)
}

/// The palette's veil over the window.
pub fn veil() -> Hsla {
    rgba(0xF2F2F68C).into()
}

/// Shadows are black at this alpha.
pub fn shadow(alpha: f32) -> Hsla {
    gpui_kit::hsla(0., 0., 0., alpha)
}

/// The interface font on Linux and in the browser, which has it built in.
pub const OWN_SANS: &str = "Inter";
/// The code font on Linux and in the browser, which has it built in.
pub const OWN_MONO: &str = "DejaVu Sans Mono";

/// The interface font.
pub fn sans() -> &'static str {
    if cfg!(target_os = "macos") {
        ".SystemUIFont"
    } else {
        OWN_SANS
    }
}

/// Paths, shortcuts and code.
pub fn mono() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        OWN_MONO
    }
}

/// The dot and the pill colours of a status.
pub struct StatusColors {
    pub dot: u32,
    pub fill: u32,
    pub text: u32,
}

pub fn status(status: kb_core::Status) -> StatusColors {
    use kb_core::Status;
    match status {
        Status::Todo => StatusColors {
            dot: 0x8E8E93,
            fill: 0xF0F0F3,
            text: 0x5A5A5F,
        },
        Status::Active => StatusColors {
            dot: 0x0066CC,
            fill: 0xE6F0FB,
            text: 0x0059B3,
        },
        Status::Shelved => StatusColors {
            dot: 0xE07800,
            fill: 0xFDF0E1,
            text: 0xA35600,
        },
        Status::Blocked => StatusColors {
            dot: 0xD93025,
            fill: 0xFCE8E6,
            text: 0xB3261E,
        },
        Status::Done => StatusColors {
            dot: 0x1F8A3E,
            fill: 0xE6F4EA,
            text: 0x1B6E33,
        },
        Status::Archived => StatusColors {
            dot: 0x6E6A86,
            fill: 0xEEEDF3,
            text: 0x4F4B66,
        },
    }
}
