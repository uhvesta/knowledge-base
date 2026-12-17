//! The quick input at the top of the window, as VS Code's: commands after
//! ⇧⌘P, files after ⇧⌘O, reviews from the title bar, and the open editors
//! after ⌃Tab.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{CONFIRM, QUICK_INPUT, SWITCHER, Workbench, icons};
use crate::model::{Action, Overlay, Row, State};
use crate::theme::*;

const ROW: f32 = 22.;
const MOST: usize = 14;

pub fn view(workbench: &Workbench, state: &State, cx: &mut Context<Workbench>) -> impl IntoElement {
    let rows: Vec<Row> = state.rows();
    let selected = state.selected();
    let (placeholder, typed) = match &state.overlay {
        Some(Overlay::Commands { .. }) => ("Type a command", true),
        Some(Overlay::Files { .. }) => ("Search files by name", true),
        Some(Overlay::Reviews { .. }) => ("Switch to a review", true),
        _ => ("", false),
    };
    let confirm = matches!(state.overlay, Some(Overlay::Remove { .. }));
    let first = selected.saturating_sub(MOST - 1);
    let count = rows.len();
    let shown: Vec<(usize, Row)> = rows.into_iter().enumerate().skip(first).take(MOST).collect();
    let veil = div().id("overlay-veil").absolute().inset_0().on_mouse_down(
        MouseButton::Left,
        cx.listener(|this, _: &MouseDownEvent, _, cx| this.send(Action::Dismiss, cx)),
    );
    let panel = div()
        .id("quick-input")
        .test_support()
        .role(Role::Dialog)
        .aria_label(if typed {
            placeholder
        } else if confirm {
            "Remove this review?"
        } else {
            "Open editors"
        })
        .key_context(if typed {
            QUICK_INPUT
        } else if confirm {
            CONFIRM
        } else {
            SWITCHER
        })
        .when(confirm, |d| d.track_focus(&workbench.confirm))
        .absolute()
        .top(px(6.))
        .left(relative(0.5))
        .ml(px(-300.))
        .w(px(600.))
        .flex()
        .flex_col()
        .pt(px(6.))
        .px(px(6.))
        .pb(px(6.))
        .gap(px(6.))
        .rounded(px(8.))
        .bg(color(0x222222))
        .border_1()
        .border_color(color(0x313131))
        .shadow_lg()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        // ⌃Tab's list picks the editor when Ctrl comes up, as VS Code's.
        .when(!typed && !confirm, |d| {
            d.on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, _, cx| {
                if !event.modifiers.control && !event.modifiers.alt {
                    this.send(Action::Choose, cx);
                }
            }))
        })
        .when(typed, |d| {
            d.child(
                Input::new(&workbench.query)
                    .id("quick-input-field")
                    .aria_label(placeholder),
            )
        })
        .when(!typed, |d| {
            d.child(
                div()
                    .px(px(8.))
                    .py(px(2.))
                    .text_size(px(11.5))
                    .text_color(color(MUTED))
                    .child(if confirm {
                        "Remove this review?"
                    } else {
                        "Open editors, most recent first"
                    }),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .children(shown.into_iter().map(|(i, row)| {
                    let picked = i == selected;
                    let keys = matches!(row.pick, crate::model::Pick::Command(_));
                    // A review can be removed from the switcher, after asking.
                    let removable = match &row.pick {
                        crate::model::Pick::Review(name) => Some(name.clone()),
                        _ => None,
                    };
                    let icon = match &row.pick {
                        crate::model::Pick::File(path) => Some(icons::file(path).into_any_element()),
                        crate::model::Pick::Editor(_, crate::model::Tab::File(path)) => {
                            Some(icons::file(path).into_any_element())
                        }
                        crate::model::Pick::Remove(_) => Some(icons::glyph("trash", DELETED).into_any_element()),
                        _ => None,
                    };
                    div()
                        .id(SharedString::from(format!("quick-row-{i}")))
                        .test_support()
                        .role(Role::ListBoxOption)
                        .aria_label(row.label.clone())
                        .aria_selected(picked)
                        .h(px(ROW))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(6.))
                        .rounded(px(4.))
                        .when(picked, |d| d.bg(color(SELECTED)).text_color(color(BRIGHT)))
                        .when(!picked, |d| d.hover(|s| s.bg(color(HOVER))))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.send(Action::ChooseRow(i), cx)))
                        .when_some(icon, |d, icon| d.child(icon))
                        .child(
                            div()
                                .flex_none()
                                .max_w(relative(0.6))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(row.label),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(12.))
                                .text_color(color(if picked { TEXT } else { MUTED }))
                                // Keys sit on the right, as VS Code's palette has them.
                                .when(keys, |d| d.flex().justify_end())
                                .child(row.detail),
                        )
                        .when_some(removable, |d, name| {
                            let group = SharedString::from(format!("quick-row-{i}"));
                            d.group(group.clone()).child(
                                div()
                                    .id(SharedString::from(format!("remove-review-{i}")))
                                    .test_support()
                                    .role(Role::Button)
                                    .aria_label(format!("Remove {name}"))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(20.))
                                    .rounded(px(4.))
                                    .when(!picked, |d| d.opacity(0.).group_hover(group, |s| s.opacity(1.)))
                                    .hover(|s| s.bg(alpha(0xFFFFFF, 0.1)))
                                    .child(icons::glyph("trash", if picked { BRIGHT } else { ICON }))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.send(Action::AskRemove(name.clone()), cx)
                                    })),
                            )
                        })
                }))
                .when(count == 0, |d| {
                    d.child(
                        div()
                            .px(px(8.))
                            .h(px(ROW))
                            .text_color(color(MUTED))
                            .child("Nothing matches"),
                    )
                }),
        );
    div().absolute().inset_0().child(veil).child(panel)
}
