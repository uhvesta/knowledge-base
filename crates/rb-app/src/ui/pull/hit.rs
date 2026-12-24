//! Which character of a diff line the pointer is on, for go to definition
//! and peek in Files changed. The line's text stays selectable: this wraps
//! it, and lays the text out again as it's drawn to find the character.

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

/// How a line's text is laid out, to find the character under the pointer.
#[derive(Clone)]
pub(crate) struct Laid {
    text: SharedString,
    run: TextRun,
    size: Pixels,
    line_height: Pixels,
    /// Where a long line wraps, when it does.
    wrap: Option<Pixels>,
}

impl Laid {
    /// The byte offset of the character at `at`, from the text's top left
    /// corner, or `None` past the end of its line. The text system says, as
    /// it does when it draws the line: a tab is wider than a letter, and a
    /// long line goes on under itself in Split.
    fn offset(&self, at: Point<Pixels>, window: &Window) -> Option<usize> {
        if at.x < px(0.) || at.y < px(0.) {
            return None;
        }
        let lines = window
            .text_system()
            .shape_text(
                self.text.clone(),
                self.size,
                std::slice::from_ref(&self.run),
                self.wrap,
                None,
            )
            .ok()?;
        lines.first()?.index_for_position(at, self.line_height).ok()
    }
}

impl Element for Hit {
    type RequestLayoutState = ();
    type PrepaintState = Laid;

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
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Laid {
        self.child.prepaint(window, cx);
        let style = window.text_style();
        Laid {
            text: self.text.clone(),
            run: style.to_run(self.text.len()),
            size: style.font_size.to_pixels(window.rem_size()),
            line_height: window.line_height(),
            wrap: (style.white_space == WhiteSpace::Normal).then_some(bounds.size.width),
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        laid: &mut Laid,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        let laid = laid.clone();
        let offset_at = Rc::new(move |at: Point<Pixels>, window: &Window| laid.offset(at - bounds.origin, window));
        {
            let (offset_at, on) = (offset_at.clone(), self.on.clone());
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !bounds.contains(&e.position) {
                    return;
                }
                let offset = offset_at(e.position, window);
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
            let (offset_at, on) = (offset_at.clone(), self.on.clone());
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                let keys = e.modifiers;
                if phase != DispatchPhase::Capture
                    || e.button != MouseButton::Left
                    || !(keys.platform || keys.control || keys.alt)
                    || !bounds.contains(&e.position)
                {
                    return;
                }
                if let Some(offset) = offset_at(e.position, window) {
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
        let (offset_at, on) = (offset_at.clone(), self.on.clone());
        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || e.button != MouseButton::Left
                || e.click_count != 1
                || !bounds.contains(&e.position)
            {
                return;
            }
            if let Some(offset) = offset_at(e.position, window) {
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
