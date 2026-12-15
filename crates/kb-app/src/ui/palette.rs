//! The palette: jump to a note by name, run a command after `>`, open a tag
//! after `#`.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use tca::LocalStore;

use super::{
    ClosePalette, PALETTE, RunSelected, SelectDown, SelectFirst, SelectLast, SelectPageDown, SelectPageUp, SelectUp,
    Watched, Workspace, listener, palette_only,
};
use crate::assets::icon;
use crate::model::{Action, Command, ItemKind, PALETTE_ROWS, Pick, Scope, State, palette_items};

/// A row's height, and the gap between rows.
const ROW: f32 = 36.;
const ROW_GAP: f32 = 2.;
const ROWS_PADDING: f32 = 6.;
/// How far the pointer moves, in either direction, before it picks a row.
const STILL: f32 = 3.;
/// The list's height at most: eight rows and half of the next, to say
/// there's more.
const ROWS_HEIGHT: f32 = ROWS_PADDING + PALETTE_ROWS as f32 * (ROW + ROW_GAP) + ROW / 2.;
use crate::theme::*;

/// The palette as a view of its own, so that a key typed in it, or a
/// match found, draws the palette again and leaves the rest of the window as
/// it was drawn. It holds the store, and sends what only the palette shows
/// without touching the workspace: updating the workspace would mark it
/// changed and draw the whole window again.
pub struct PaletteView {
    workspace: WeakEntity<Workspace>,
    store: LocalStore<Watched>,
    query: Entity<InputState>,
    /// The list's scroll, which follows the selection.
    scroll: ScrollHandle,
    /// Where the pointer was when it last picked a row, or when the list
    /// last changed under it: it picks a row only once it moves away from
    /// there, so a row that scrolls or is listed under a still pointer
    /// doesn't take the selection from the keyboard.
    mouse: Option<Point<Pixels>>,
    /// The query and selected row last drawn.
    shown: Option<(String, usize)>,
    /// The pointer picked the selected row, which is in view already.
    hovered: bool,
    _subscription: Subscription,
}

impl PaletteView {
    pub(super) fn new(
        workspace: WeakEntity<Workspace>,
        store: LocalStore<Watched>,
        query: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PaletteView {
        let _subscription = cx.subscribe_in(&query, window, Self::on_query);
        PaletteView {
            workspace,
            store,
            query,
            scroll: ScrollHandle::new(),
            mouse: None,
            shown: None,
            hovered: false,
            _subscription,
        }
    }

    /// The palette opened: its list starts at the top, and the pointer
    /// picks a row once it moves.
    pub(super) fn opened(&mut self, window: &Window) {
        self.scroll = ScrollHandle::new();
        self.mouse = Some(window.mouse_position());
        self.shown = None;
        self.hovered = false;
    }

    /// Sends a change only the palette shows.
    fn send(&self, action: Action, cx: &mut Context<Self>) {
        debug_assert!(palette_only(&action));
        self.store.send(action);
        cx.notify();
    }

    fn selected(&self) -> usize {
        self.store
            .with_state(|state| state.palette.as_ref().map_or(0, |p| p.selected))
    }

    /// Scrolls the list just far enough to show all of a row, with the
    /// list's padding around it, as the keyboard moves the selection.
    fn follow(&self, index: usize) {
        let offset = self.scroll.offset();
        let top = ROWS_PADDING + index as f32 * (ROW + ROW_GAP);
        let (first, last) = (top - ROWS_PADDING, top + ROW + ROWS_PADDING);
        let shown = -f32::from(offset.y);
        let to = if first < shown {
            first
        } else if last > shown + ROWS_HEIGHT {
            last - ROWS_HEIGHT
        } else {
            return;
        };
        self.scroll.set_offset(point(offset.x, px(-to)));
    }

    /// The pointer moved over a row: that row is the selected one. A
    /// trackpad reports the pointer a fraction of a pixel away with a
    /// finger only resting on it, so a move counts once it goes past
    /// [`STILL`].
    fn hover(&mut self, index: usize, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some(mouse) = self.mouse {
            let moved = event.position - mouse;
            if f32::from(moved.x).abs() < STILL && f32::from(moved.y).abs() < STILL {
                return;
            }
        }
        self.mouse = Some(event.position);
        if self.selected() != index {
            self.hovered = true;
            self.send(Action::PaletteSelect(index), cx);
        }
    }

    /// The palette took a `>` and lists commands.
    fn commands(&self, cx: &App) -> bool {
        self.workspace.upgrade().is_some_and(|w| w.read(cx).commands)
    }

    fn set_commands(&self, commands: bool, cx: &mut Context<Self>) {
        if let Some(workspace) = self.workspace.upgrade() {
            workspace.update(cx, |workspace, _| workspace.commands = commands);
        }
    }

    fn on_query(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let value = input.read(cx).value().to_string();
                let commands = self.commands(cx);
                if !commands && value.starts_with('>') {
                    self.set_commands(true, cx);
                    let rest = value[1..].trim_start().to_string();
                    input.update(cx, |input, cx| input.set_value(rest.clone(), window, cx));
                    // Setting the value tells no one, so the commands list
                    // here, and not only once the next key comes.
                    self.send(Action::PaletteQuery(format!(">{rest}")), cx);
                    return;
                }
                let query = if commands { format!(">{value}") } else { value };
                self.send(Action::PaletteQuery(query), cx);
            }
            InputEvent::PressEnter { .. } => {
                if let Some(workspace) = self.workspace.upgrade() {
                    workspace.update(cx, |workspace, cx| workspace.run_selected(&RunSelected, window, cx));
                }
            }
            _ => {}
        }
    }

    /// Backspace in an empty field leaves command mode.
    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "backspace" && self.query.read(cx).value().is_empty() && self.commands(cx) {
            self.set_commands(false, cx);
            self.send(Action::PaletteQuery(String::new()), cx);
            cx.stop_propagation();
        }
    }
}

impl Render for PaletteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let commands = self.commands(cx);
        // A new list, as the palette opens or its query changes, starts at
        // its top with its first row picked, whatever the pointer is over.
        // After that the selected row stays in view as the keyboard moves
        // it, or as new results move it. The pointer picks only a row it can
        // see.
        let now = self
            .store
            .with_state(|state| state.palette.as_ref().map(|p| (p.query.clone(), p.selected)));
        if let Some((query, selected)) = &now
            && now != self.shown
        {
            let listed = self.shown.as_ref().is_none_or(|(shown, _)| shown != query);
            if listed {
                self.scroll.set_offset(point(px(0.), px(0.)));
                self.mouse = Some(window.mouse_position());
                self.follow(*selected);
            } else if !self.hovered {
                self.follow(*selected);
            }
            self.shown = now;
        }
        self.hovered = false;
        let cx = &*cx;
        self.store.with_state(|state| {
            view(state, &self.query, commands, &self.workspace, &self.scroll, cx).into_any_element()
        })
    }
}

pub fn view(
    state: &State,
    query: &Entity<InputState>,
    commands: bool,
    workspace: &WeakEntity<Workspace>,
    scroll: &ScrollHandle,
    cx: &Context<PaletteView>,
) -> impl IntoElement {
    let selected = state.palette.as_ref().map_or(0, |p| p.selected);
    let pick = state.palette.as_ref().and_then(|p| p.pick);
    let items = palette_items(state);
    let count = items.len();
    let rows = items.into_iter().enumerate().map(|(index, item)| {
        let chosen = index == selected;
        let glyph: AnyElement = match &item.kind {
            // On the selected row's blue a dot can be blue too, as
            // Active's is: a white ring keeps every one of them in sight.
            ItemKind::Command(Command::SetStatus(status) | Command::Open(Scope::Status(status))) => div()
                .size(px(if chosen { 11. } else { 9. }))
                .rounded_full()
                .bg(color(crate::theme::status(*status).dot))
                .when(chosen, |d| d.border_2().border_color(color(WHITE)))
                .into_any_element(),
            ItemKind::Command(Command::Open(Scope::Tag(_))) => div().child("#").into_any_element(),
            ItemKind::Command(Command::MoveUnder(Some(_)) | Command::LinkTo { .. }) => svg()
                .path(icon("note"))
                .size(px(14.))
                .text_color(color(if chosen { WHITE } else { MUTED }))
                .into_any_element(),
            ItemKind::Command(_) => div().child("›").into_any_element(),
            ItemKind::Note(_) => svg()
                .path(icon("note"))
                .size(px(14.))
                .text_color(color(if chosen { WHITE } else { MUTED }))
                .into_any_element(),
        };
        div()
            .id(("palette-row", index))
            .test_support()
            .role(Role::ListBoxOption)
            .aria_label(item.label.clone())
            .aria_selected(chosen)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(ROW))
            .px(px(12.))
            .rounded(px(7.))
            .cursor_pointer()
            .when(chosen, |d| d.bg(color(SELECTION)).text_color(color(WHITE)))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| this.hover(index, event, cx)))
            .on_click({
                let workspace = workspace.clone();
                move |_, window, cx| {
                    workspace.update(cx, |this, cx| this.pick(index, window, cx)).ok();
                }
            })
            .child(div().w(px(20.)).flex_none().flex().justify_center().child(glyph))
            .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(item.label))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.))
                    .text_color(color(if chosen { ON_SELECTION } else { MUTED }))
                    .child(item.detail),
            )
            .child(
                div()
                    .ml_auto()
                    .flex_none()
                    .font_family(mono())
                    .text_size(px(11.))
                    .text_color(color(if chosen { ON_SELECTION } else { MUTED }))
                    .child(item.shortcut),
            )
    });
    let rows: Vec<_> = rows.collect();
    let empty = rows.is_empty();
    div()
        .id("palette-veil")
        .test_support()
        .absolute()
        .inset_0()
        .bg(veil())
        // Nothing behind the veil takes the pointer: a wheel or a trackpad
        // over the palette scrolls its list at most, never the note behind
        // it, and the sidebar's rows don't light up under it.
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            listener(workspace, |this, _: &MouseDownEvent, window, cx| this.close(window, cx)),
        )
        .child(
            div()
                .id("palette")
                .test_support()
                .role(Role::Dialog)
                .aria_label("Command palette")
                .key_context(PALETTE)
                .on_action(cx.listener(|this, _: &SelectUp, _, cx| this.send(Action::PaletteMove(-1), cx)))
                .on_action(cx.listener(|this, _: &SelectDown, _, cx| this.send(Action::PaletteMove(1), cx)))
                .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.send(Action::PaletteSelect(0), cx)))
                .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.send(Action::PaletteSelect(usize::MAX), cx)))
                .on_action(cx.listener(|this, _: &SelectPageUp, _, cx| this.send(Action::PalettePage(-1), cx)))
                .on_action(cx.listener(|this, _: &SelectPageDown, _, cx| this.send(Action::PalettePage(1), cx)))
                .on_action(listener(workspace, Workspace::run_selected))
                .on_action(listener(workspace, Workspace::close_palette))
                .capture_key_down(cx.listener(PaletteView::on_key))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .absolute()
                .top(px(70.))
                .left(relative(0.5))
                .ml(px(-300.))
                .w(px(600.))
                .rounded(px(12.))
                .bg(color(WHITE))
                .border_1()
                .border_color(color(CONTROL))
                .overflow_hidden()
                .shadow(vec![BoxShadow {
                    color: shadow(0.22),
                    offset: point(px(0.), px(24.)),
                    blur_radius: px(60.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .h(px(50.))
                        .px(px(16.))
                        .border_b_1()
                        .border_color(color(PALETTE_LINE))
                        .child(svg().path(icon("search")).size(px(16.)).text_color(color(MUTED)))
                        .when_some(pick, |d, pick| {
                            d.child(
                                div()
                                    .id("palette-pick")
                                    .test_support()
                                    .flex_none()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded(px(5.))
                                    .bg(color(NODE_FIRST))
                                    .text_color(color(ACCENT))
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(match pick {
                                        Pick::Parent => "Move under",
                                        Pick::Link => "Link to",
                                        Pick::Url => "Attach URL",
                                        Pick::Due => "Due",
                                    }),
                            )
                        })
                        .when(commands, |d| {
                            d.child(
                                div()
                                    .font_family(mono())
                                    .text_size(px(14.))
                                    .text_color(color(MUTED))
                                    .child(">"),
                            )
                        })
                        .child(
                            div().flex_1().text_size(px(16.)).child(
                                Input::new(query)
                                    .id("palette-query")
                                    .aria_label("Search or run a command")
                                    .appearance(false),
                            ),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(color(MUTED))
                                .px(px(6.))
                                .py(px(2.))
                                .border_1()
                                .border_color(color(CONTROL))
                                .rounded(px(4.))
                                .child("esc"),
                        ),
                )
                .child(
                    div()
                        .id("palette-rows")
                        .test_support()
                        .role(Role::ListBox)
                        .aria_label("Results")
                        .flex()
                        .flex_col()
                        .gap(px(ROW_GAP))
                        .p(px(ROWS_PADDING))
                        .max_h(px(ROWS_HEIGHT))
                        .overflow_y_scroll()
                        .track_scroll(scroll)
                        .when(empty, |d| {
                            d.child(
                                div()
                                    .h(px(ROW))
                                    .px(px(12.))
                                    .flex()
                                    .items_center()
                                    .text_color(color(MUTED))
                                    .child(if commands {
                                        "No command matches."
                                    } else {
                                        "No note matches."
                                    }),
                            )
                        })
                        .children(rows),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(16.))
                        .px(px(16.))
                        .py(px(8.))
                        .border_t_1()
                        .border_color(color(PALETTE_LINE))
                        .bg(color(INSPECTOR))
                        .text_size(px(11.5))
                        .text_color(color(MUTED))
                        .child("↑ ↓ to move")
                        .child("⏎ to run")
                        .child(match pick {
                            Some(Pick::Parent) => "Pick the note to put this one under",
                            Some(Pick::Link) => "Type label: note for a labelled link, like blocked by: Sync",
                            Some(Pick::Url) => "Paste a link, like a pull request",
                            Some(Pick::Due) => "Type a day: 2027-01-15, fri, tomorrow or +3d",
                            None => "Type a note name to jump, > for commands, # for tags",
                        })
                        .when(count > PALETTE_ROWS, |d| {
                            d.child(
                                div()
                                    .id("palette-count")
                                    .test_support()
                                    .aria_label(format!("{} of {count}", selected + 1))
                                    .ml_auto()
                                    .flex_none()
                                    .child(format!("{} of {count}", selected + 1)),
                            )
                        }),
                ),
        )
}

/// A listener that runs on the workspace, as `cx.listener` would from the
/// workspace's own render.
impl Workspace {
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_palette(&ClosePalette, window, cx);
    }
}
