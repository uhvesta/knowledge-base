//! VS Code's icons: Seti's for files, as its default file icon theme, and
//! codicons for everything else.

use gpui_kit::*;

use super::seti;
use crate::theme::color;

/// The path of a codicon.
pub fn codicon(name: &str) -> SharedString {
    SharedString::from(format!("kb/codicon/{name}.svg"))
}

/// A codicon, 16 pixels, in `ink`.
pub fn glyph(name: &str, ink: u32) -> Svg {
    svg()
        .flex_none()
        .path(codicon(name))
        .size(px(16.))
        .text_color(color(ink))
}

/// Seti's glyph and colour for a file, by its name, then by the longest
/// extension it has.
pub fn seti_for(path: &str) -> (&'static str, u32) {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    if let Some((_, glyph, ink)) = seti::NAMES.iter().find(|(n, _, _)| *n == name) {
        return (glyph, *ink);
    }
    let mut rest = name.as_str();
    while let Some((_, ext)) = rest.split_once('.') {
        if let Some((_, glyph, ink)) = seti::EXTENSIONS.iter().find(|(e, _, _)| *e == ext) {
            return (glyph, *ink);
        }
        rest = ext;
    }
    seti::DEFAULT
}

/// A file's icon as VS Code draws it: Seti's glyph at one and a half times
/// the text, in a 16 pixel box.
pub fn file(path: &str) -> Div {
    let (glyph, ink) = seti_for(path);
    div()
        .flex_none()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .child(
            svg()
                .flex_none()
                .path(SharedString::from(format!("kb/seti/{glyph}.svg")))
                .size(px(19.5))
                .text_color(color(ink)),
        )
}

#[cfg(test)]
mod tests {
    use super::{seti, seti_for};

    #[test]
    fn files_get_setis_icons() {
        assert_eq!(seti_for("src/retry.rs").0, seti_for("lib.rs").0);
        assert_eq!(seti_for("README.md").1, 0x519ABA);
        assert_ne!(seti_for("README.md").0, seti_for("guide.md").0);
        assert_eq!(seti_for("Makefile.nothing-like-it"), seti::DEFAULT);
    }

    #[test]
    fn every_glyph_is_there() {
        use gpui_kit::AssetSource as _;
        for glyph in seti::GLYPHS {
            let path = format!("kb/seti/{glyph}.svg");
            assert!(kb_app::assets::Assets.load(&path).unwrap().is_some(), "{path}");
        }
    }
}
