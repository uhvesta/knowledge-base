//! The agent panel: the conversation, the questions the agent asks before
//! it acts, and the field to write in.

use std::collections::BTreeSet;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_app::markdown::{self, Block, Span};
use kb_app::theme::*;
use tca::{LocalStore, Reducer};
use tokio::sync::Notify;

use super::model::{Action, Ask, Chat, Entry, State, Status};

/// What's on the person's screen, read as a message goes, to send along.
pub type OnScreen = std::rc::Rc<dyn Fn(&App) -> String>;

/// The reducer, with a nudge to draw again after each change.
pub struct Watched {
    chat: Chat,
    wake: Arc<Notify>,
}

impl Reducer for Watched {
    type State = State;
    type Action = Action;

    fn reduce(&self, state: &mut State, action: Action) -> tca::Effect<Action> {
        let effect = self.chat.reduce(state, action);
        self.wake.notify_one();
        effect
    }
}

pub struct AgentPanel {
    store: LocalStore<Watched>,
    field: Entity<TextareaState>,
    context: OnScreen,
    scroll: ScrollHandle,
    /// Tool calls opened to show what went in and out.
    opened: BTreeSet<String>,
    /// What the conversation's length was at the last draw, to follow it.
    shown: usize,
    _tasks: Vec<Task<()>>,
    _subscription: Subscription,
}

impl AgentPanel {
    pub fn new(
        chat: Chat,
        start: State,
        context: OnScreen,
        spawn: kb_app::Spawner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let wake = Arc::new(Notify::new());
        let store = LocalStore::with_spawner(
            move |future| spawn(future),
            start,
            Watched {
                chat,
                wake: wake.clone(),
            },
        );
        let reduce = store.run();
        let tasks = vec![
            cx.spawn(async move |_, _| reduce.await),
            cx.spawn(async move |this, cx| {
                loop {
                    wake.notified().await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }),
        ];
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .soft_wrap(true)
                .submit_on_enter(true)
                .placeholder("Ask about your notes and reviews")
        });
        let subscription = cx.subscribe_in(&field, window, |this, field, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = event {
                let text = field.read(cx).value().to_string();
                if !text.trim().is_empty() {
                    field.update(cx, |f, cx| f.set_value("", window, cx));
                    this.submit(text, cx);
                }
            }
        });
        AgentPanel {
            store,
            field,
            context,
            scroll: ScrollHandle::new(),
            opened: BTreeSet::new(),
            shown: 0,
            _tasks: tasks,
            _subscription: subscription,
        }
    }

    /// Sends a message, with what's on screen.
    pub fn submit(&mut self, text: String, cx: &mut Context<Self>) {
        let context = (self.context)(cx);
        self.send(Action::Send { text, context });
    }

    pub fn send(&self, action: Action) {
        self.store.send(action);
    }

    pub fn read<T>(&self, read: impl FnOnce(&State) -> T) -> T {
        self.store.with_state(read)
    }

    pub fn focus_field(&self, window: &mut Window, cx: &mut App) {
        self.field.update(cx, |f, cx| f.focus(window, cx));
    }
}

const PANEL: u32 = 0xFBFBFD;
const YOURS: u32 = 0xE6F0FB;
const PROBLEM: u32 = 0xFDECEA;
const ASK: u32 = 0xFFF6E0;
const ASK_BORDER: u32 = 0xF0D9A0;

impl Render for AgentPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.clone();
        // New entries, a question and more of a reply all scroll to the end.
        let (count, body) = store.with_state(|state| {
            let growing = match state.entries.last() {
                Some(Entry::Agent { text, .. }) => text.len(),
                _ => 0,
            };
            (
                state.entries.len() * 1_000_003 + state.asks.len() * 7919 + growing,
                self.draw(state, cx),
            )
        });
        if count != self.shown {
            self.shown = count;
            self.scroll.scroll_to_bottom();
        }
        body
    }
}

impl AgentPanel {
    fn draw(&self, state: &State, cx: &mut Context<Self>) -> Stateful<Div> {
        let (status, tone) = match &state.status {
            Status::Off => ("Starts with your first message".to_string(), MUTED),
            Status::Starting => ("Starting…".to_string(), PENDING),
            Status::Ready => ("Ready".to_string(), SYNCED),
            Status::Working => ("Working…".to_string(), PENDING),
            Status::Failed(_) => ("Couldn't start".to_string(), DANGER),
        };
        let working = state.busy();
        div()
            .id("agent")
            .size_full()
            .flex()
            .flex_col()
            .bg(color(PANEL))
            .font_family(sans())
            .text_size(px(13.))
            .text_color(color(TEXT))
            .child(
                div()
                    .h(px(44.))
                    .flex_none()
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(color(HAIRLINE))
                    .child(svg().path("kb/octicon/cpu.svg").size(px(15.)).text_color(color(SOFT)))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(state.agent.clone()))
                    .child(div().size(px(7.)).rounded_full().bg(color(tone)))
                    .child(
                        div()
                            .id("agent-status")
                            .test_support()
                            .text_size(px(12.))
                            .text_color(color(MUTED))
                            .child(status),
                    )
                    .child(div().flex_1())
                    .when(working, |d| {
                        d.child(small(
                            "agent-stop",
                            "Stop",
                            cx.listener(|this, _, _, _| this.send(Action::Stop)),
                        ))
                    })
                    .when(!state.entries.is_empty(), |d| {
                        d.child(small(
                            "agent-new",
                            "New chat",
                            cx.listener(|this, _, _, _| this.send(Action::Restart)),
                        ))
                    }),
            )
            .child(
                div()
                    .id("agent-entries")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .when(state.entries.is_empty(), |d| d.child(empty(&state.agent)))
                    .children(state.entries.iter().enumerate().map(|(i, e)| self.entry(i, e, cx)))
                    .children(state.asks.iter().map(|ask| ask_card(ask, &state.agent, cx))),
            )
            .child(
                div()
                    .flex_none()
                    .p(px(12.))
                    .border_t_1()
                    .border_color(color(HAIRLINE))
                    .child(
                        div()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(color(CONTROL))
                            .bg(color(WHITE))
                            .px(px(10.))
                            .py(px(8.))
                            .child(
                                Textarea::new(&self.field)
                                    .min_h(px(40.))
                                    .max_h(px(180.))
                                    .appearance(false),
                            ),
                    )
                    .child(
                        div()
                            .pt(px(6.))
                            .text_size(px(11.))
                            .text_color(color(MUTED))
                            .child("Enter sends, Shift-Enter starts a new line. What's open goes along."),
                    ),
            )
    }

    fn entry(&self, index: usize, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        match entry {
            Entry::You(text) => div()
                .flex()
                .justify_end()
                .child(
                    div()
                        .max_w(relative(0.85))
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(10.))
                        .bg(color(YOURS))
                        .child(text.clone()),
                )
                .into_any_element(),
            Entry::Agent { text, done } => div()
                .id(SharedString::from(format!("agent-reply-{}", index)))
                .test_support()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(markdown::parse(text).into_iter().map(block))
                .when(!done && text.is_empty(), |d| {
                    d.child(div().text_color(color(MUTED)).child("…"))
                })
                .into_any_element(),
            Entry::Tool {
                id,
                name,
                arguments,
                result,
            } => {
                let open = self.opened.contains(id);
                let (mark, tone) = match result {
                    None => ("running", PENDING),
                    Some((true, _)) => ("done", SYNCED),
                    Some((false, _)) => ("failed", DANGER),
                };
                let key = id.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .id(SharedString::from(format!("agent-tool-{}", index)))
                            .test_support()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .bg(color(CODE_FILL))
                            .cursor_pointer()
                            .hover(|s| s.bg(color(HOVER)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.opened.remove(&key) {
                                    this.opened.insert(key.clone());
                                }
                                cx.notify();
                            }))
                            .child(
                                svg()
                                    .path(if open {
                                        "kb/chevron-down.svg"
                                    } else {
                                        "kb/chevron-right.svg"
                                    })
                                    .size(px(10.))
                                    .text_color(color(MUTED)),
                            )
                            .child(div().font_family(mono()).text_size(px(12.)).child(name.clone()))
                            .child(div().flex_1())
                            .child(div().text_size(px(11.)).text_color(color(tone)).child(mark)),
                    )
                    .when(open, |d| {
                        d.child(code("In", arguments))
                            .when_some(result.as_ref(), |d, (_, output)| d.child(code("Out", output)))
                    })
                    .into_any_element()
            }
            Entry::Problem(text) => div()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(color(PROBLEM))
                .text_color(color(DANGER))
                .child(text.clone())
                .into_any_element(),
        }
    }
}

fn empty(agent: &str) -> Div {
    div()
        .pt(px(24.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .text_color(color(MUTED))
        .child(div().text_color(color(SOFT)).font_weight(FontWeight::SEMIBOLD).child(format!("Ask {agent}")))
        .child("It can search and write your notes, read your reviews and leave comments on them. It sees the note or review you have open.")
        .child("It asks you before it runs a command or changes a file.")
}

fn ask_card(ask: &Ask, agent: &str, cx: &mut Context<AgentPanel>) -> AnyElement {
    let id = ask.id;
    div()
        .id(SharedString::from(format!("agent-ask-{}", id)))
        .test_support()
        .p(px(10.))
        .rounded(px(8.))
        .bg(color(ASK))
        .border_1()
        .border_color(color(ASK_BORDER))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("{agent} asks to: {}", ask.approval.summary)),
        )
        .when(!ask.approval.detail.is_empty(), |d| {
            d.child(
                div()
                    .font_family(mono())
                    .text_size(px(12.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .bg(color(WHITE))
                    .child(ask.approval.detail.clone()),
            )
        })
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(small_primary(
                    SharedString::from(format!("agent-allow-{}", id)),
                    "Allow",
                    cx.listener(move |this, _, _, _| this.send(Action::Answer { id, yes: true })),
                ))
                .child(small(
                    SharedString::from(format!("agent-deny-{}", id)),
                    "Don't allow",
                    cx.listener(move |this, _, _, _| this.send(Action::Answer { id, yes: false })),
                )),
        )
        .into_any_element()
}

fn code(label: &'static str, text: &str) -> Div {
    let shown: String = text.lines().take(24).collect::<Vec<_>>().join("\n");
    let more = text.lines().count() > 24;
    div()
        .ml(px(16.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(6.))
        .border_1()
        .border_color(color(FIGURE_BORDER))
        .bg(color(WHITE))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(div().text_size(px(10.)).text_color(color(MUTED)).child(label))
        .child(
            div()
                .font_family(mono())
                .text_size(px(11.))
                .whitespace_normal()
                .child(if more { format!("{shown}\n…") } else { shown }),
        )
}

fn small(
    id: impl Into<ElementId>,
    label: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    button(id, label, false, on_click)
}

fn small_primary(
    id: impl Into<ElementId>,
    label: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    button(id, label, true, on_click)
}

fn button(
    id: impl Into<ElementId>,
    label: &'static str,
    primary: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .aria_label(label)
        .h(px(24.))
        .px(px(9.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .text_size(px(12.))
        .border_1()
        .cursor_pointer()
        .map(|d| {
            if primary {
                d.bg(color(ACCENT))
                    .border_color(color(ACCENT))
                    .text_color(color(WHITE))
                    .hover(|s| s.bg(color(SELECTION)))
            } else {
                d.bg(color(WHITE))
                    .border_color(color(CONTROL))
                    .hover(|s| s.bg(color(CHROME)))
            }
        })
        .on_click(on_click)
        .child(label)
}

/// A block of the agent's markdown, in the panel's colours.
fn block(block: Block) -> AnyElement {
    match block {
        Block::Heading { level, spans } => div()
            .pt(px(2.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(if level <= 1 { 15. } else { 13.5 }))
            .child(spans_text(&spans))
            .into_any_element(),
        Block::Paragraph(spans) | Block::Quote(spans) => div().child(spans_text(&spans)).into_any_element(),
        Block::Item { number, depth, spans } => div()
            .pl(px(8. + depth as f32 * 14.))
            .flex()
            .gap(px(6.))
            .child(div().text_color(color(MUTED)).child(match number {
                Some(n) => format!("{n}."),
                None => "•".to_string(),
            }))
            .child(div().flex_1().child(spans_text(&spans)))
            .into_any_element(),
        Block::Task { done, depth, spans, .. } => div()
            .pl(px(8. + depth as f32 * 14.))
            .flex()
            .gap(px(6.))
            .child(div().text_color(color(MUTED)).child(if done { "☑" } else { "☐" }))
            .child(div().flex_1().child(spans_text(&spans)))
            .into_any_element(),
        Block::Code { text, .. } | Block::Flowchart { source: text, .. } => div()
            .px(px(8.))
            .py(px(6.))
            .rounded(px(6.))
            .bg(color(CODE_FILL))
            .font_family(mono())
            .text_size(px(12.))
            .child(text.trim_end().to_string())
            .into_any_element(),
        Block::Rule => div().h(px(1.)).bg(color(HAIRLINE)).into_any_element(),
        Block::Attachment { name, .. } => div().text_color(color(MUTED)).child(name).into_any_element(),
    }
}

/// Spans as styled text: bold, italic and code kept, links as their words.
fn spans_text(spans: &[Span]) -> StyledText {
    let mut text = String::new();
    let mut runs = vec![];
    for span in spans {
        let start = text.len();
        text.push_str(&span.text);
        let mut highlight = HighlightStyle::default();
        if span.style.bold {
            highlight.font_weight = Some(FontWeight::SEMIBOLD);
        }
        if span.style.italic {
            highlight.font_style = Some(FontStyle::Italic);
        }
        if span.style.code {
            highlight.background_color = Some(color(CODE_FILL).into());
        }
        if span.link.is_some() {
            highlight.color = Some(color(LINK).into());
        }
        if highlight != HighlightStyle::default() {
            runs.push((start..text.len(), highlight));
        }
    }
    StyledText::new(text).with_highlights(runs)
}
