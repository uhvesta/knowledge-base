//! The palette: jump to a note by name, run a command after `>`, open a tag
//! after `#`.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use tca::LocalStore;

use super::{ClosePalette, PALETTE, RunSelected, SelectDown, SelectUp, Watched, Workspace, listener, palette_only};
use crate::assets::icon;
use crate::model::{Action, Command, ItemKind, PALETTE_ROWS, Pick, Scope, State, palette_items};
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
            _subscription,
        }
    }

    /// Sends a change only the palette shows.
    fn send(&self, action: Action, cx: &mut Context<Self>) {
        debug_assert!(palette_only(&action));
        self.store.send(action);
        cx.notify();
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
                    input.update(cx, |input, cx| input.set_value(rest, window, cx));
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let commands = self.commands(cx);
        let cx = &*cx;
        self.store
            .with_state(|state| view(state, &self.query, commands, &self.workspace, cx).into_any_element())
    }
}

pub fn view(
    state: &State,
    query: &Entity<InputState>,
    commands: bool,
    workspace: &WeakEntity<Workspace>,
    cx: &Context<PaletteView>,
) -> impl IntoElement {
    let selected = state.palette.as_ref().map_or(0, |p| p.selected);
    let pick = state.palette.as_ref().and_then(|p| p.pick);
    let items = palette_items(state);
    let rows = items.into_iter().take(PALETTE_ROWS).enumerate().map(|(index, item)| {
        let chosen = index == selected;
        let glyph: AnyElement = match &item.kind {
            ItemKind::Command(Command::SetStatus(status) | Command::Open(Scope::Status(status))) => div()
                .size(px(9.))
                .rounded(px(5.))
                .bg(color(crate::theme::status(*status).dot))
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
            .h(px(36.))
            .px(px(12.))
            .rounded(px(7.))
            .cursor_pointer()
            .when(chosen, |d| d.bg(color(SELECTION)).text_color(color(WHITE)))
            .when(!chosen, |d| d.hover(|s| s.bg(color(HOVER))))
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
        .absolute()
        .inset_0()
        .bg(veil())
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
                        .gap(px(2.))
                        .p(px(6.))
                        .when(empty, |d| {
                            d.child(
                                div()
                                    .h(px(36.))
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
                            None => "Type a note name to jump, > for commands, # for tags",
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
