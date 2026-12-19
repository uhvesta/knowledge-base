//! Workbase's seams. Workbase is one window over three swappable things:
//! parts the person works in (Knowledge Base's notes, rb's reviews), an
//! agent harness that runs a coding agent (GitHub Copilot, through its
//! SDK), and the tools each part hands the agent. This crate holds only
//! the shapes those meet at, so any one side can be swapped or deleted
//! without touching the others:
//!
//! - [`Tool`]: something the agent can call, described by a JSON schema.
//!   Parts make them; harnesses run them.
//! - [`Harness`] and [`Conversation`]: start an agent with tools and
//!   instructions, send it messages, and hear back as [`Event`]s.
//! - [`Approver`]: how a harness asks the person before the agent does
//!   something it needs a yes for, such as running a shell command.
//!
//! [`scripted::Scripted`] is a harness with no model behind it, for tests
//! and for trying the app without an agent.

pub mod program;
pub mod scripted;
pub mod tool;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

pub use tool::{FnTool, Tool, ToolSpec, Toolbox};

/// A future the harness or a tool hands back, to run on any executor.
pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// What the agent does, as it does it. A turn is the deltas and tool calls
/// that follow a [`Conversation::send`], ending in [`Event::Idle`].
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// More of the reply being written.
    Delta(String),
    /// A finished reply, whole. Follows its deltas, if there were any.
    Message(String),
    /// The agent started a tool: one of ours, or one of the harness's own.
    ToolStarted {
        id: String,
        name: String,
        arguments: String,
    },
    /// The tool finished, with what it said back.
    ToolFinished { id: String, ok: bool, output: String },
    /// The turn is over and the agent waits for the next message.
    Idle,
    /// Something went wrong; the turn is over.
    Error(String),
}

/// A step the agent wants to take that needs the person's yes.
#[derive(Debug, Clone, PartialEq)]
pub struct Approval {
    /// The kind of step, as the harness names it: `shell`, `write`, `url`…
    pub kind: String,
    /// One line for the person: what it would do.
    pub summary: String,
    /// The command, the file or the address, in full.
    pub detail: String,
}

/// Asks the person. The app shows a card; tests answer at once.
pub trait Approver: Send + Sync + 'static {
    fn ask(&self, approval: Approval) -> BoxFuture<bool>;
}

/// Says no to everything: an agent that can use the parts' tools but can't
/// run its own.
pub struct DenyAll;

impl Approver for DenyAll {
    fn ask(&self, _: Approval) -> BoxFuture<bool> {
        Box::pin(async { false })
    }
}

/// What a harness needs to start an agent.
pub struct Setup {
    /// The folder the agent works in.
    pub cwd: PathBuf,
    /// Said to the agent before anything else: what Workbase is and what
    /// its tools are for. Harnesses add it to their own instructions.
    pub instructions: String,
    /// The parts' tools.
    pub tools: Toolbox,
    /// A model to ask for, when the person picked one.
    pub model: Option<String>,
    /// Where the agent's events go.
    pub events: tokio::sync::mpsc::UnboundedSender<Event>,
    pub approver: Arc<dyn Approver>,
}

/// Runs an agent. One harness per kind of agent: [`scripted::Scripted`]
/// here, Copilot in `workbase-copilot`.
pub trait Harness: Send + Sync + 'static {
    /// The agent's name, as the app shows it: "Copilot".
    fn name(&self) -> String;
    /// Starts a conversation. Errors are written for the person: what went
    /// wrong and what to do.
    fn start(&self, setup: Setup) -> BoxFuture<Result<Arc<dyn Conversation>, String>>;
}

/// One conversation with an agent.
pub trait Conversation: Send + Sync + 'static {
    /// Sends a message. It returns once the agent has it; the reply comes
    /// as events, ending in [`Event::Idle`] or [`Event::Error`].
    fn send(&self, text: String) -> BoxFuture<Result<(), String>>;
    /// Stops the turn under way, if there is one.
    fn stop(&self) -> BoxFuture<()>;
    /// Ends the conversation and whatever runs it.
    fn close(&self) -> BoxFuture<()>;
}
