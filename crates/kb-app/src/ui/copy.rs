//! The note's Copy menu in the title bar: the note's markdown, a link to it,
//! or one line for an agent to read it with the kb CLI.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;
use crate::assets::icon;
use crate::theme::*;

/// What the menu copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copy {
    Markdown,
    Link,
    Agent,
}

impl Copy {
    /// The text for the open note, from its whole file, its id and title.
    pub fn text(self, source: &str, id: &str, title: &str) -> String {
        match self {
            Copy::Markdown => source.to_string(),
            Copy::Link => kb_core::share::note_link(id),
            Copy::Agent => kb_core::share::agent_prompt(title, id),
        }
    }

    fn id(self) -> &'static str {
        match self {
            Copy::Markdown => "copy-markdown",
            Copy::Link => "copy-link",
            Copy::Agent => "copy-agent",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Copy::Markdown => "Copy markdown",
            Copy::Link => "Copy link",
            Copy::Agent => "Copy for an agent",
        }
    }

    /// The shortcut as the menu prints it.
    fn keys(self) -> &'static str {
        let mac = crate::mac_keys();
        match (self, mac) {
            (Copy::Markdown, true) => "⇧⌘C",
            (Copy::Link, true) => "⌥⌘L",
            (Copy::Agent, true) => "⌥⌘C",
            (Copy::Markdown, false) => "Ctrl Shift C",
            (Copy::Link, false) => "Ctrl Alt L",
            (Copy::Agent, false) => "Ctrl Alt C",
        }
    }
}

/// The Copy button, with its menu under it while it's open.
pub fn button(
    open: bool,
    copied: bool,
    id: &str,
    title: &str,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let pressed = open || copied;
    let button = div()
        .id("copy-button")
        .test_support()
        .role(Role::Button)
        .aria_label(if copied { "Copied" } else { "Copy" })
        .aria_expanded(open)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .h(px(24.))
        .px(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(color(CONTROL))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(if pressed { TEXT } else { SOFT }))
        .when(pressed, |d| d.bg(color(PRESSED)))
        .hover(|s| s.bg(color(HOVER)))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
            // A press on the button while the menu is open closes it from
            // the menu's side first; that press shouldn't open it again.
            let down = match event {
                ClickEvent::Mouse(click) => Some(click.down.position),
                _ => None,
            };
            if down.is_some() && this.copy_closed_at.take() == down {
                return;
            }
            this.copy_menu = !this.copy_menu;
            cx.notify();
        }))
        .child(
            svg()
                .path(icon(if copied { "check" } else { "copy" }))
                .size(px(14.))
                .text_color(color(if pressed { TEXT } else { SOFT })),
        )
        .child(if copied { "Copied" } else { "Copy" })
        .child(svg().path(icon("caret")).size(px(8.)).text_color(color(MUTED)));

    let id = id.to_string();
    let title = title.to_string();
    div().relative().flex_none().child(button).when(open, |d| {
        d.child(
            div()
                .absolute()
                .top(px(30.))
                .left(px(-4.))
                .child(deferred(anchored().child(menu(&id, &title, cx))).with_priority(1)),
        )
    })
}

fn menu(id: &str, title: &str, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let item = |what: Copy, sub: String, cx: &mut Context<Workspace>| {
        div()
            .id(what.id())
            .test_support()
            .role(Role::MenuItem)
            .aria_label(what.label())
            .group(what.id())
            .flex()
            .items_start()
            .gap(px(10.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(5.))
            .cursor_pointer()
            .hover(|s| s.bg(color(SELECTION)).text_color(color(WHITE)))
            .on_click(cx.listener(move |this, _, _, cx| this.copy(what, cx)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).child(what.label()))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_family(mono())
                            .text_color(color(MUTED))
                            .group_hover(what.id(), |s| s.text_color(color(ON_SELECTION)))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(sub),
                    ),
            )
            .child(
                div()
                    .pt(px(1.))
                    .text_size(px(12.))
                    .text_color(color(NODE_BORDER))
                    .group_hover(what.id(), |s| s.text_color(color(ON_SELECTION)))
                    .child(what.keys()),
            )
    };
    let link = kb_core::share::note_link(id);
    let short: String = id.chars().take(8).collect();
    let agent = format!("Read my kb note \"{title}\": kb show {short}… --json");
    div()
        .id("copy-menu")
        .test_support()
        .role(Role::Menu)
        .aria_label("Copy")
        .occlude()
        .w(px(340.))
        .p(px(5.))
        .flex()
        .flex_col()
        .gap(px(1.))
        .rounded(px(9.))
        .bg(color(0xFAFAFC))
        .border_1()
        .border_color(color(CONTROL))
        .shadow(vec![
            BoxShadow {
                color: shadow(0.16),
                offset: point(px(0.), px(12.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: shadow(0.08),
                offset: point(px(0.), px(1.)),
                blur_radius: px(3.),
                spread_radius: px(0.),
                inset: false,
            },
        ])
        .text_color(color(TEXT))
        .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
            this.copy_menu = false;
            this.copy_closed_at = Some(event.position);
            cx.notify();
        }))
        .child(item(Copy::Markdown, "Whole note, frontmatter included".into(), cx))
        .child(item(Copy::Link, link, cx))
        .child(div().h(px(1.)).mx(px(8.)).my(px(4.)).bg(color(HAIRLINE)))
        .child(item(Copy::Agent, agent, cx))
        .child(
            div()
                .px(px(10.))
                .pt(px(6.))
                .pb(px(4.))
                .text_size(px(11.))
                .line_height(relative(1.45))
                .text_color(color(MUTED))
                .child(
                    "Pastes one line into any agent's chat. The agent runs it with the kb CLI and reads the note, \
                     its links and open comments.",
                ),
        )
}
