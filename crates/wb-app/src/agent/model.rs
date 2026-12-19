//! The agent panel's state and reducer: the conversation as the person sees
//! it, and the harness behind it. Nothing here knows which harness runs the
//! agent or which parts gave it tools.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tca::{Effect, Reducer};
use tokio::sync::{mpsc, oneshot};
use wb_core::{Approval, Approver, BoxFuture, Conversation, Event, Harness, Setup, Toolbox};

/// One thing in the conversation.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    You(String),
    /// The agent's words; `done` once the reply is whole.
    Agent {
        text: String,
        done: bool,
    },
    /// A tool the agent ran, and what came back once it did.
    Tool {
        id: String,
        name: String,
        arguments: String,
        result: Option<(bool, String)>,
    },
    /// Something that went wrong, for the person.
    Problem(String),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Status {
    /// Not started; it starts with the first message.
    #[default]
    Off,
    Starting,
    Ready,
    /// A turn is under way.
    Working,
    /// It couldn't start; the message says why. The next message tries
    /// again.
    Failed(String),
}

/// A step waiting for the person's yes.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub id: u64,
    pub approval: Approval,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    /// The agent's name, from the harness.
    pub agent: String,
    pub status: Status,
    pub entries: Vec<Entry>,
    pub asks: Vec<Ask>,
    /// A message written before the agent was ready, sent once it is.
    pub waiting: Option<String>,
}

impl State {
    pub fn new(agent: impl Into<String>) -> State {
        State {
            agent: agent.into(),
            ..State::default()
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self.status, Status::Starting | Status::Working)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// The person's message, and what's on their screen to send along.
    Send {
        text: String,
        context: String,
    },
    Started(Result<(), String>),
    Sent(Result<(), String>),
    Agent(Event),
    /// The harness asks the person.
    Asked(Ask),
    Answer {
        id: u64,
        yes: bool,
    },
    /// Stops the turn under way.
    Stop,
    /// Ends the conversation; the next message starts a new one.
    Restart,
}

/// What a harness gets each time a conversation starts.
#[derive(Clone)]
pub struct Brief {
    pub cwd: PathBuf,
    pub instructions: String,
    pub tools: Toolbox,
    pub model: Option<String>,
}

/// The reducer: the harness, the brief it starts from, and the conversation
/// once there is one.
pub struct Chat {
    harness: Arc<dyn Harness>,
    brief: Brief,
    conversation: Arc<Mutex<Option<Arc<dyn Conversation>>>>,
    answers: Arc<Mutex<HashMap<u64, oneshot::Sender<bool>>>>,
}

impl Chat {
    pub fn new(harness: Arc<dyn Harness>, brief: Brief) -> Chat {
        Chat {
            harness,
            brief,
            conversation: Arc::default(),
            answers: Arc::default(),
        }
    }

    fn start(&self) -> Effect<Action> {
        let harness = self.harness.clone();
        let brief = self.brief.clone();
        let slot = self.conversation.clone();
        let answers = self.answers.clone();
        Effect::run(move |send| async move {
            let (events, mut heard) = mpsc::unbounded_channel();
            let (asks, mut asked) = mpsc::unbounded_channel();
            let setup = Setup {
                cwd: brief.cwd,
                instructions: brief.instructions,
                tools: brief.tools,
                model: brief.model,
                events,
                approver: Arc::new(Asker {
                    asks,
                    next: Mutex::new(0),
                }),
            };
            match harness.start(setup).await {
                Ok(conversation) => {
                    *slot.lock().unwrap() = Some(conversation);
                    send.send(Action::Started(Ok(())));
                }
                Err(message) => {
                    send.send(Action::Started(Err(message)));
                    return;
                }
            }
            // A harness that never asks may drop its approver; the events
            // go on until the conversation ends.
            let mut asking = true;
            loop {
                tokio::select! {
                    event = heard.recv() => match event {
                        Some(event) => send.send(Action::Agent(event)),
                        None => break,
                    },
                    ask = asked.recv(), if asking => match ask {
                        Some((ask, answer)) => {
                            answers.lock().unwrap().insert(ask.id, answer);
                            send.send(Action::Asked(ask));
                        }
                        None => asking = false,
                    },
                }
            }
        })
        .cancellable("conversation", true)
    }

    fn send(&self, text: String) -> Effect<Action> {
        let conversation = self.conversation.lock().unwrap().clone();
        Effect::future(async move {
            match conversation {
                Some(conversation) => Action::Sent(conversation.send(text).await),
                None => Action::Sent(Err("The agent isn't running.".into())),
            }
        })
    }
}

/// What goes to the agent: what's on screen, then the message.
pub fn message(text: &str, context: &str) -> String {
    if context.trim().is_empty() {
        text.to_string()
    } else {
        format!("<workbase-context>\n{}\n</workbase-context>\n\n{text}", context.trim())
    }
}

impl Reducer for Chat {
    type State = State;
    type Action = Action;

    fn reduce(&self, state: &mut State, action: Action) -> Effect<Action> {
        match action {
            Action::Send { text, context } => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    return Effect::none();
                }
                state.entries.push(Entry::You(text.clone()));
                let outgoing = message(&text, &context);
                match state.status {
                    Status::Ready => {
                        state.status = Status::Working;
                        self.send(outgoing)
                    }
                    Status::Off | Status::Failed(_) => {
                        state.status = Status::Starting;
                        state.waiting = Some(outgoing);
                        self.start()
                    }
                    // Another turn or the start is under way: this one goes
                    // after it, as one message.
                    Status::Starting | Status::Working => {
                        state.waiting = Some(match state.waiting.take() {
                            Some(earlier) => format!("{earlier}\n\n{outgoing}"),
                            None => outgoing,
                        });
                        Effect::none()
                    }
                }
            }
            Action::Started(Ok(())) => {
                state.status = Status::Ready;
                match state.waiting.take() {
                    Some(text) => {
                        state.status = Status::Working;
                        self.send(text)
                    }
                    None => Effect::none(),
                }
            }
            Action::Started(Err(message)) => {
                state.waiting = None;
                state.entries.push(Entry::Problem(message.clone()));
                state.status = Status::Failed(message);
                Effect::none()
            }
            Action::Sent(Ok(())) => Effect::none(),
            Action::Sent(Err(message)) => {
                state.entries.push(Entry::Problem(message));
                state.status = Status::Ready;
                Effect::none()
            }
            Action::Agent(event) => self.heard(state, event),
            Action::Asked(ask) => {
                state.asks.push(ask);
                Effect::none()
            }
            Action::Answer { id, yes } => {
                state.asks.retain(|a| a.id != id);
                if let Some(answer) = self.answers.lock().unwrap().remove(&id) {
                    let _ = answer.send(yes);
                }
                Effect::none()
            }
            Action::Stop => {
                let conversation = self.conversation.lock().unwrap().clone();
                state.waiting = None;
                Effect::run(move |_| async move {
                    if let Some(conversation) = conversation {
                        conversation.stop().await;
                    }
                })
            }
            Action::Restart => {
                let conversation = self.conversation.lock().unwrap().take();
                // Every question still open is a no.
                for (_, answer) in self.answers.lock().unwrap().drain() {
                    let _ = answer.send(false);
                }
                *state = State::new(state.agent.clone());
                Effect::merge([
                    Effect::cancel("conversation"),
                    Effect::run(move |_| async move {
                        if let Some(conversation) = conversation {
                            conversation.close().await;
                        }
                    }),
                ])
            }
        }
    }
}

impl Chat {
    fn heard(&self, state: &mut State, event: Event) -> Effect<Action> {
        let writing = matches!(state.entries.last(), Some(Entry::Agent { done: false, .. }));
        match event {
            Event::Delta(text) => {
                state.status = Status::Working;
                match state.entries.last_mut() {
                    Some(Entry::Agent {
                        text: so_far,
                        done: false,
                    }) => so_far.push_str(&text),
                    _ => state.entries.push(Entry::Agent { text, done: false }),
                }
            }
            Event::Message(text) => {
                if writing && let Some(Entry::Agent { text: so_far, done }) = state.entries.last_mut() {
                    *so_far = text;
                    *done = true;
                } else {
                    state.entries.push(Entry::Agent { text, done: true });
                }
            }
            Event::ToolStarted { id, name, arguments } => {
                close(state);
                state.entries.push(Entry::Tool {
                    id,
                    name,
                    arguments,
                    result: None,
                });
            }
            Event::ToolFinished { id, ok, output } => {
                let found = state
                    .entries
                    .iter_mut()
                    .rev()
                    .find(|e| matches!(e, Entry::Tool { id: i, result: None, .. } if *i == id));
                if let Some(Entry::Tool { result, .. }) = found {
                    *result = Some((ok, output));
                }
            }
            Event::Idle => {
                close(state);
                state.status = Status::Ready;
                if let Some(text) = state.waiting.take() {
                    state.status = Status::Working;
                    return self.send(text);
                }
            }
            Event::Error(message) => {
                close(state);
                state.entries.push(Entry::Problem(message));
                state.status = Status::Ready;
            }
        }
        Effect::none()
    }
}

/// Marks the reply being written as whole.
fn close(state: &mut State) {
    if let Some(Entry::Agent { done, .. }) = state.entries.last_mut() {
        *done = true;
    }
}

/// The harness's questions, to the panel.
struct Asker {
    asks: mpsc::UnboundedSender<(Ask, oneshot::Sender<bool>)>,
    next: Mutex<u64>,
}

impl Approver for Asker {
    fn ask(&self, approval: Approval) -> BoxFuture<bool> {
        let id = {
            let mut next = self.next.lock().unwrap();
            *next += 1;
            *next
        };
        let (answer, answered) = oneshot::channel();
        let _ = self.asks.send((Ask { id, approval }, answer));
        // No answer, as when the panel closes, is a no.
        Box::pin(async move { answered.await.unwrap_or(false) })
    }
}
