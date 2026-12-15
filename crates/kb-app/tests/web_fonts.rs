//! The browser's fonts, on the text system the browser draws with: GPUI's
//! cosmic-text system with no system fonts, as gpui-fast-web makes it. It
//! panics on a family it can't find, so every family the app, gpui-kit or
//! GPUI itself asks for has to resolve once the app's fonts are added.

use std::sync::Arc;

use gpui_kit::{Font, FontStyle, FontWeight, TextSystem, font, px};
use kb_app::theme::{OWN_MONO, OWN_SANS};

/// What the browser build asks for, whichever system runs this test.
fn sans() -> &'static str {
    OWN_SANS
}

fn mono() -> &'static str {
    OWN_MONO
}

/// The browser's text system, as gpui-fast-web 0.1.22 makes it.
fn browser_text_system() -> TextSystem {
    TextSystem::new(Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts(
        kb_app::fonts::SYSTEM_FAMILY,
    )))
}

fn weight(family: &str, weight: FontWeight) -> Font {
    Font {
        weight,
        ..font(family.to_string())
    }
}

/// How wide an `m` is at 100 px: different for each face.
fn m_width(text: &TextSystem, font: &Font) -> f32 {
    let id = text.resolve_font(font);
    f32::from(text.advance(id, px(100.), 'm').unwrap().width)
}

#[test]
fn with_no_fonts_added_the_browser_cant_draw_text() {
    let text = browser_text_system();
    let resolved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| text.resolve_font(&font("Inter"))));
    assert!(resolved.is_err(), "the browser's text system has fonts of its own now");
}

#[test]
fn every_family_the_app_asks_for_resolves_in_the_browser() {
    let text = browser_text_system();
    text.add_fonts(kb_app::fonts::embedded()).unwrap();
    // The interface font in each weight the app uses, and its italic.
    let regular = m_width(&text, &font(sans()));
    let mut widths = vec![regular];
    for w in [FontWeight::MEDIUM, FontWeight::SEMIBOLD, FontWeight::BOLD] {
        widths.push(m_width(&text, &weight(sans(), w)));
    }
    assert!(
        widths.windows(2).all(|w| w[0] < w[1]),
        "each weight is its own face: {widths:?}"
    );
    let italic = Font {
        style: FontStyle::Italic,
        ..font(sans())
    };
    assert!(text.resolve_font(&italic) != text.resolve_font(&font(sans())));
    // The monospace font, which is narrower than Inter's m.
    let code = m_width(&text, &font(mono()));
    assert!(code < regular, "{code} vs {regular}");
    // GPUI's default family and gpui-kit's theme fonts draw in Inter, bold
    // included.
    for family in [".SystemUIFont", ".ZedSans", kb_app::fonts::SYSTEM_FAMILY] {
        assert_eq!(m_width(&text, &font(family)), regular, "{family}");
        assert_eq!(
            m_width(&text, &weight(family, FontWeight::SEMIBOLD)),
            widths[2],
            "{family} semibold"
        );
    }
    // A family the browser doesn't have falls back to Inter rather than
    // panicking.
    for family in ["Helvetica", ".ZedMono", "Menlo", "no such font"] {
        assert_eq!(m_width(&text, &font(family)), regular, "{family}");
    }
    // The Inter faces still go by Inter first.
    let names = text.all_font_names();
    assert!(names.contains(&"Inter".to_string()), "{names:?}");
    assert!(names.contains(&"DejaVu Sans Mono".to_string()), "{names:?}");
}
