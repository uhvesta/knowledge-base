//! Workbase's window: a rail of parts on the left, the picked part in the
//! middle, and the agent on the right.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_app::theme::*;

use crate::agent::view::AgentPanel;
use crate::part::Part;

actions!(workbase, [ToggleAgent, FirstPart, SecondPart, ThirdPart]);

pub const CONTEXT: &str = "Workbase";

/// Binds Workbase's own keys: ⌘J (Ctrl-J off a Mac) shows and hides the
/// agent and puts the cursor in its field; ⌘1, ⌘2… pick a part.
pub fn bind_keys(cx: &mut App) {
    let mac = kb_app::mac_keys();
    let key = |on_mac: &'static str, off: &'static str| if mac { on_mac } else { off };
    cx.bind_keys([
        KeyBinding::new(key("cmd-j", "ctrl-j"), ToggleAgent, Some(CONTEXT)),
        KeyBinding::new(key("cmd-1", "ctrl-1"), FirstPart, Some(CONTEXT)),
        KeyBinding::new(key("cmd-2", "ctrl-2"), SecondPart, Some(CONTEXT)),
        KeyBinding::new(key("cmd-3", "ctrl-3"), ThirdPart, Some(CONTEXT)),
    ]);
}

pub struct Workbase {
    parts: Rc<Vec<Box<dyn Part>>>,
    current: usize,
    agent: Entity<AgentPanel>,
    agent_open: bool,
}

impl Workbase {
    pub fn new(parts: Rc<Vec<Box<dyn Part>>>, agent: Entity<AgentPanel>) -> Workbase {
        Workbase {
            parts,
            current: 0,
            agent,
            agent_open: true,
        }
    }

    pub fn agent(&self) -> &Entity<AgentPanel> {
        &self.agent
    }

    pub fn parts(&self) -> &[Box<dyn Part>] {
        &self.parts
    }

    pub fn current(&self) -> usize {
        self.current
    }

    pub fn agent_open(&self) -> bool {
        self.agent_open
    }

    pub fn show(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.parts.len() {
            self.current = index;
            cx.notify();
        }
    }

    pub fn toggle_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_open = !self.agent_open;
        if self.agent_open {
            self.agent.update(cx, |a, cx| a.focus_field(window, cx));
        }
        cx.notify();
    }
}

impl Render for Workbase {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let middle = self
            .parts
            .get(self.current)
            .map(|p| {
                p.view()
                    .cached(StyleRefinement::default().size_full())
                    .into_any_element()
            })
            .unwrap_or_else(|| {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(color(MUTED))
                    .child("This Workbase was built with no parts: only the agent.")
                    .into_any_element()
            });
        div()
            .id("workbase")
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &ToggleAgent, window, cx| this.toggle_agent(window, cx)))
            .on_action(cx.listener(|this, _: &FirstPart, _, cx| this.show(0, cx)))
            .on_action(cx.listener(|this, _: &SecondPart, _, cx| this.show(1, cx)))
            .on_action(cx.listener(|this, _: &ThirdPart, _, cx| this.show(2, cx)))
            .size_full()
            .flex()
            .font_family(sans())
            .text_size(px(13.))
            .line_height(relative(1.25))
            .text_color(color(TEXT))
            .bg(color(WHITE))
            .child(self.rail(cx))
            .child(div().flex_1().min_w_0().h_full().child(middle))
            .when(self.agent_open, |d| {
                d.child(
                    div()
                        .w(px(380.))
                        .flex_none()
                        .h_full()
                        .border_l_1()
                        .border_color(color(HAIRLINE))
                        .child(self.agent.clone()),
                )
            })
    }
}

impl Workbase {
    fn rail(&self, cx: &mut Context<Self>) -> Div {
        let open = self.agent_open;
        div()
            .w(px(64.))
            .flex_none()
            .h_full()
            .bg(color(SIDEBAR))
            .border_r_1()
            .border_color(color(HAIRLINE))
            .flex()
            .flex_col()
            .items_center()
            .pt(px(if cfg!(target_os = "macos") { 12. } else { 10. }))
            .pb(px(10.))
            .gap(px(4.))
            .children(self.parts.iter().enumerate().map(|(i, part)| {
                rail_button(
                    SharedString::from(format!("part-{}", i)),
                    part.icon(),
                    part.name(),
                    i == self.current,
                    cx.listener(move |this, _, _, cx| this.show(i, cx)),
                )
            }))
            .child(div().flex_1())
            .child(rail_button(
                "agent-toggle",
                "kb/octicon/cpu.svg".into(),
                "Agent".into(),
                open,
                cx.listener(|this, _, window, cx| this.toggle_agent(window, cx)),
            ))
    }
}

fn rail_button(
    id: impl Into<ElementId>,
    icon: SharedString,
    name: SharedString,
    picked: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .aria_label(name.clone())
        .w(px(52.))
        .py(px(7.))
        .rounded(px(8.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(3.))
        .cursor_pointer()
        .when(picked, |d| d.bg(color(PRESSED)))
        .when(!picked, |d| d.hover(|s| s.bg(color(HOVER))))
        .on_click(on_click)
        .child(
            svg()
                .path(icon)
                .size(px(18.))
                .text_color(color(if picked { ACCENT } else { SOFT })),
        )
        .child(
            div()
                .text_size(px(10.5))
                .text_color(color(if picked { TEXT } else { MUTED }))
                .child(name),
        )
}
