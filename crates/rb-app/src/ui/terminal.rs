//! The terminal on the right, as VS Code draws its panel: a shell in the
//! review's folder, one per review, kept while the window is open.

use std::sync::Arc;

use gpui_kit::*;

use crate::terminal::{self, FromShell, Mods, Screen, Shell, ToShell};
use crate::theme::*;

pub const CONTEXT: &str = "Terminal";
const FONT_SIZE: f32 = 12.;
const LINE: f32 = 18.;

pub struct TerminalView {
    review: String,
    shell: Arc<dyn Shell>,
    screen: Screen,
    to: Option<tokio::sync::mpsc::UnboundedSender<ToShell>>,
    /// The shell ended; a key starts another.
    ended: bool,
    pub focus: FocusHandle,
    /// Where the next wheel line starts, in pixels, so small trackpad
    /// moves add up.
    wheel: f32,
    _task: Option<Task<()>>,
}

impl TerminalView {
    pub fn new(review: String, shell: Arc<dyn Shell>, cx: &mut Context<Self>) -> Self {
        let mut view = TerminalView {
            review,
            shell,
            screen: Screen::new(80, 24),
            to: None,
            ended: false,
            focus: cx.focus_handle(),
            wheel: 0.,
            _task: None,
        };
        view.start(cx);
        view
    }

    pub fn text(&self) -> String {
        self.screen.text()
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let (cols, rows) = self.screen.size();
        let mut connection = self.shell.open(&self.review, cols, rows);
        self.to = Some(connection.to);
        self.ended = false;
        self._task = Some(cx.spawn(async move |this, cx| {
            while let Some(message) = connection.from.recv().await {
                let ended = matches!(message, FromShell::Ended(_));
                let alive = this
                    .update(cx, |this, cx| {
                        match message {
                            FromShell::Bytes(bytes) => this.screen.write(&bytes),
                            FromShell::Ended(why) => {
                                let why = why.map(|w| format!(": {w}")).unwrap_or_default();
                                this.screen.write(
                                    format!("\r\n\x1b[2m[The shell ended{why}. Press a key for a new one.]\x1b[0m")
                                        .as_bytes(),
                                );
                                this.ended = true;
                                this.to = None;
                            }
                        }
                        cx.notify();
                    })
                    .is_ok();
                if ended || !alive {
                    break;
                }
            }
        }));
    }

    fn send(&mut self, message: ToShell) {
        if let Some(to) = &self.to {
            let _ = to.send(message);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let mods = Mods {
            control: k.modifiers.control,
            alt: k.modifiers.alt,
            shift: k.modifiers.shift,
            platform: k.modifiers.platform,
        };
        // ⌘V, or Ctrl+Shift+V elsewhere, pastes.
        if (mods.platform || (mods.control && mods.shift)) && k.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                let bytes = terminal::paste(&text, self.screen.bracketed_paste());
                self.input(bytes, cx);
            }
            cx.stop_propagation();
            return;
        }
        let Some(bytes) = terminal::keys(&k.key, k.key_char.as_deref(), mods, self.screen.app_cursor()) else {
            return;
        };
        cx.stop_propagation();
        self.input(bytes, cx);
    }

    fn input(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if self.ended {
            self.screen = Screen::new(self.screen.size().0, self.screen.size().1);
            self.start(cx);
            cx.notify();
            return;
        }
        if self.screen.scrolled() > 0 {
            self.screen.scroll(-(self.screen.scrolled() as isize));
        }
        self.send(ToShell::Bytes(bytes));
        cx.notify();
    }

    /// Fits the terminal to `bounds`, telling the shell when it changes.
    fn fit(&mut self, bounds: Bounds<Pixels>, cell: Pixels, cx: &mut Context<Self>) {
        let cols = ((bounds.size.width - px(28.)) / cell).floor().max(10.) as u16;
        let rows = ((bounds.size.height - px(12.)) / px(LINE)).floor().max(2.) as u16;
        if (cols, rows) != self.screen.size() {
            self.screen.resize(cols, rows);
            self.send(ToShell::Resize { cols, rows });
            cx.notify();
        }
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mono = font(kb_app::theme::mono());
        let id = window.text_system().resolve_font(&mono);
        let cell = window
            .text_system()
            .advance(id, px(FONT_SIZE), 'm')
            .map(|s| s.width)
            .unwrap_or(px(7.8));
        let focused = self.focus.is_focused(window);
        let lines = self.screen.lines(focused);
        let me = cx.entity().downgrade();
        let rows = lines.into_iter().enumerate().map(|(i, line)| {
            let runs = line
                .runs
                .iter()
                .map(|run| TextRun {
                    len: run.len,
                    font: Font {
                        weight: if run.style.bold {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        },
                        style: if run.style.italic {
                            FontStyle::Italic
                        } else {
                            FontStyle::Normal
                        },
                        ..mono.clone()
                    },
                    color: color(run.style.fg).into(),
                    background_color: run.style.bg.map(|bg| color(bg).into()),
                    underline: run.style.underline.then(|| UnderlineStyle {
                        thickness: px(1.),
                        color: None,
                        wavy: false,
                    }),
                    strikethrough: None,
                })
                .collect();
            div()
                .id(SharedString::from(format!("terminal-row-{i}")))
                .h(px(LINE))
                .whitespace_nowrap()
                .overflow_hidden()
                .child(StyledText::new(line.text).with_runs(runs))
        });
        div()
            .id("terminal")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("Terminal in {}", self.review))
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .pl(px(20.))
            .pr(px(8.))
            .pt(px(8.))
            .bg(color(terminal::BACKGROUND))
            .font_family(kb_app::theme::mono())
            .text_size(px(FONT_SIZE))
            .line_height(px(LINE))
            .text_color(color(terminal::FOREGROUND))
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.key(event, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| this.focus.focus(window, cx)),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let dy = match event.delta {
                    ScrollDelta::Pixels(p) => f32::from(p.y),
                    ScrollDelta::Lines(l) => l.y * LINE,
                };
                this.wheel += dy;
                let lines = (this.wheel / LINE).trunc();
                if lines != 0. {
                    this.wheel -= lines * LINE;
                    this.screen.scroll(lines as isize);
                    cx.notify();
                }
            }))
            .children(rows)
            .child(
                canvas(
                    move |bounds, _, cx| {
                        if let Some(me) = me.upgrade() {
                            me.update(cx, |this, cx| this.fit(bounds, cell, cx));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
    }
}

/// The panel around the terminal: its title and a close button.
pub fn panel(
    view: &Entity<TerminalView>,
    review: &str,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let tool = |id: &'static str, label: &'static str, icon: &'static str| {
        div()
            .id(id)
            .test_support()
            .role(Role::Button)
            .aria_label(label)
            .flex_none()
            .size(px(22.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_pointer()
            .hover(|s| s.bg(alpha(0xFFFFFF, 0.1)))
            .child(icons::glyph(icon, ICON))
    };
    // A card of its own, as VS Code's panel on the right.
    div()
        .id("terminal-panel")
        .flex_none()
        .w(relative(0.36))
        .min_w(px(320.))
        .h_full()
        .flex()
        .flex_col()
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(color(CARD_BORDER))
        .overflow_hidden()
        .bg(color(terminal::BACKGROUND))
        .child(
            div()
                .flex_none()
                .h(px(TABS_HEIGHT))
                .flex()
                .items_center()
                .gap(px(4.))
                .pl(px(8.))
                .pr(px(6.))
                .bg(color(TABS))
                .text_size(px(13.))
                .text_color(color(TEXT))
                .child(div().flex_1())
                .child(
                    div()
                        .id("terminal-name")
                        .test_support()
                        .aria_label(format!("Terminal in {review}"))
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(4.))
                        .child(icons::glyph("terminal", ICON))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(review.to_string()),
                        ),
                )
                .child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(alpha(0xFFFFFF, 0.15)))
                .child(
                    tool("terminal-close", "Close the terminal", "close")
                        .on_click(move |_, window, cx| on_close(window, cx)),
                ),
        )
        .child(div().flex_1().min_h_0().child(view.clone()))
}

use super::{TABS_HEIGHT, icons};
