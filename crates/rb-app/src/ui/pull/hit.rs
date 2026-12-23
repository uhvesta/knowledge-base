//! Which character of a diff line the pointer is on, for go to definition
//! and peek in Files changed. The line's text stays selectable: this wraps
//! it, and works out the character from where the pointer is, since code
//! is in a monospace font where each character is as wide as the next.

use std::rc::Rc;

use gpui_kit::*;

/// What the pointer did over a line's text, at a byte offset in it.
#[derive(Debug, Clone)]
pub(crate) enum HitEvent {
    /// Moved over it; `None` past the end of the text.
    Move {
        offset: Option<usize>,
        modifiers: Modifiers,
        at: Point<Pixels>,
    },
    /// Pressed with ⌘, Ctrl or ⌥ down, before a selection starts.
    Down { offset: usize, modifiers: Modifiers },
    /// Clicked without dragging.
    Click { offset: usize, modifiers: Modifiers },
}

type OnHit = Rc<dyn Fn(&HitEvent, &mut Window, &mut App)>;

pub(crate) struct Hit {
    child: AnyElement,
    text: SharedString,
    on: OnHit,
}

/// Wraps a line's text, `text`, drawn by `child` from its left edge.
pub(crate) fn hit(
    child: impl IntoElement,
    text: impl Into<SharedString>,
    on: impl Fn(&HitEvent, &mut Window, &mut App) + 'static,
) -> Hit {
    Hit {
        child: child.into_any_element(),
        text: text.into(),
        on: Rc::new(on),
    }
}

/// The byte offset of the character at column `column`, if the text is
/// that long.
fn offset_of(text: &str, column: usize) -> Option<usize> {
    text.char_indices().nth(column).map(|(i, _)| i)
}

impl Element for Hit {
    type RequestLayoutState = ();
    /// How wide a character is.
    type PrepaintState = Pixels;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Pixels {
        self.child.prepaint(window, cx);
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let id = window.text_system().resolve_font(&style.font());
        window
            .text_system()
            .advance(id, size, 'm')
            .map(|s| s.width)
            .unwrap_or(px(7.2))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        width: &mut Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        let width = *width;
        let column = move |x: Pixels| {
            let into = x - bounds.origin.x;
            (into >= px(0.) && width > px(0.)).then(|| (into / width).floor() as usize)
        };
        {
            let (text, on) = (self.text.clone(), self.on.clone());
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !bounds.contains(&e.position) {
                    return;
                }
                let offset = column(e.position.x).and_then(|c| offset_of(&text, c));
                on(
                    &HitEvent::Move {
                        offset,
                        modifiers: e.modifiers,
                        at: e.position,
                    },
                    window,
                    cx,
                );
            });
        }
        {
            let (text, on) = (self.text.clone(), self.on.clone());
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                let keys = e.modifiers;
                if phase != DispatchPhase::Capture
                    || e.button != MouseButton::Left
                    || !(keys.platform || keys.control || keys.alt)
                    || !bounds.contains(&e.position)
                {
                    return;
                }
                if let Some(offset) = column(e.position.x).and_then(|c| offset_of(&text, c)) {
                    on(
                        &HitEvent::Down {
                            offset,
                            modifiers: keys,
                        },
                        window,
                        cx,
                    );
                }
            });
        }
        let (text, on) = (self.text.clone(), self.on.clone());
        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || e.button != MouseButton::Left
                || e.click_count != 1
                || !bounds.contains(&e.position)
            {
                return;
            }
            if let Some(offset) = column(e.position.x).and_then(|c| offset_of(&text, c)) {
                on(
                    &HitEvent::Click {
                        offset,
                        modifiers: e.modifiers,
                    },
                    window,
                    cx,
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::offset_of;

    #[test]
    fn columns_count_characters_not_bytes() {
        assert_eq!(offset_of("let é = x;", 6), Some(7));
        assert_eq!(offset_of("ab", 2), None);
    }
}
