//! VS Code's Dark Modern colours, which the editor matches.

use gpui_kit::{FontStyle, FontWeight, HighlightStyle, Hsla, Rgba};
use kb_app::syntax::Token;

pub const EDITOR: u32 = 0x1F1F1F;
pub const SIDEBAR: u32 = 0x181818;
pub const TITLEBAR: u32 = 0x181818;
pub const STATUSBAR: u32 = 0x181818;
/// The strip the tabs sit in, and the panel's title.
pub const TABS: u32 = 0x2B2B2C;
pub const TAB_ACTIVE: u32 = 0x1F1F1F;
pub const BORDER: u32 = 0x2B2B2B;
/// Behind the cards: the title bar, the status bar and the gaps.
pub const SHELL: u32 = 0x181818;
/// Round each card, as VS Code's Modern layout.
pub const CARD_BORDER: u32 = 0x252526;
pub const CARD_RADIUS: f32 = 8.;
pub const PANEL: u32 = 0x181818;
pub const ICON: u32 = 0xCCCCCC;
pub const ICON_DIM: u32 = 0x868686;
pub const TEXT: u32 = 0xCCCCCC;
pub const BRIGHT: u32 = 0xFFFFFF;
/// On something filled with [`ACCENT`] or a badge's colour. A shade off white,
/// so that a skin can tell it from [`BRIGHT`].
pub const ON_ACCENT: u32 = 0xFFFFFC;
pub const MUTED: u32 = 0x9D9D9D;
pub const FAINT: u32 = 0x6E7681;
pub const ACCENT: u32 = 0x0078D4;
pub const FOCUS: u32 = 0x0078D4;
pub const HOVER: u32 = 0x2A2D2E;
pub const SELECTED: u32 = 0x04395E;
pub const SELECTED_DIM: u32 = 0x37373D;
pub const INPUT: u32 = 0x313131;
pub const WIDGET: u32 = 0x202020;
/// Two buttons as one, and the one of them that's on.
pub const SEGMENTS: u32 = 0x2B2B2E;
pub const SEGMENT_ON: u32 = 0x454546;
pub const ADDED: u32 = 0x73C991;
pub const MODIFIED: u32 = 0xE2C08D;
pub const DELETED: u32 = 0xF14C4C;
/// What waits on the reviewer: a self-review to accept or dismiss.
pub const WAITING: u32 = 0xCCA700;
pub const LINK: u32 = 0x4daafc;
/// Code within a sentence, and what is behind it, thinned out.
pub const CODE: u32 = 0xD7BA7D;
pub const CODE_BACK: u32 = 0xFFFFFE;
/// Behind a block of code in a comment.
pub const CODE_BLOCK: u32 = 0x181817;
pub const BUBBLE: u32 = 0x2B2B2D;
pub const BUBBLE_MINE: u32 = 0x0E3A5C;

pub fn color(hex: u32) -> Rgba {
    gpui_kit::rgb(crate::skin::color(hex))
}

pub fn alpha(hex: u32, a: f32) -> Hsla {
    let mut c: Hsla = color(hex).into();
    c.a = a;
    c
}

/// How a token of code is coloured.
pub fn paint(token: Token) -> HighlightStyle {
    let ink = |hex: u32| HighlightStyle {
        color: Some(color(hex).into()),
        ..HighlightStyle::default()
    };
    match token {
        Token::Keyword | Token::Marker => ink(0x569CD6),
        Token::String | Token::Code => ink(0xCE9178),
        Token::Comment => HighlightStyle {
            font_style: Some(FontStyle::Italic),
            ..ink(0x6A9955)
        },
        Token::Number => ink(0xB5CEA8),
        Token::Type => ink(0x4EC9B0),
        Token::Function => ink(0xDCDCAA),
        Token::Key => ink(0x9CDCFE),
        Token::Heading => HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..ink(0x569CD6)
        },
        Token::Link => ink(LINK),
        Token::Emphasis => HighlightStyle {
            font_weight: Some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        },
    }
}

/// The runs of `text` in `language`, coloured.
pub fn highlights(language: &str, text: &str) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    kb_app::syntax::highlight(language, text)
        .into_iter()
        .map(|(range, token)| (range, paint(token)))
        .collect()
}
