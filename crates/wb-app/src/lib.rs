//! Workbase: Knowledge Base's notes and rb's reviews in one window, with a
//! coding agent beside them that can use both.
//!
//! The window knows three kinds of thing, each through one small interface,
//! so any of them can be swapped or deleted on its own:
//!
//! - **Parts** ([`part::Part`]): what fills the middle. Notes and Reviews
//!   reuse the Knowledge Base and rb web windows as they are, each over the
//!   backend it already has.
//! - **Harnesses** ([`wb_core::Harness`]): what runs the agent. Copilot,
//!   through the Copilot SDK, or the offline one with no model.
//! - **Tools** ([`wb_core::Tool`]): what each part lets the agent do.
//!
//! See docs/workbase.md for how to swap or take out each one.

pub mod agent;
pub mod harness;
pub mod part;
pub mod parts;
pub mod window;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;
use wb_core::{Harness, Toolbox};

use crate::agent::model::{Brief, Chat, State};
use crate::agent::view::AgentPanel;
use crate::part::Part;
use crate::window::Workbase;

/// Keys for every part's window and Workbase's own.
pub fn init(cx: &mut App) {
    kb_app::ui::init(cx);
    #[cfg(feature = "reviews")]
    rb_app::ui::init(kb_app::mac_keys(), cx);
    window::bind_keys(cx);
}

/// What the agent is told first: what Workbase is, then each part's
/// paragraph.
pub fn instructions(parts: &[Box<dyn Part>]) -> String {
    let mut text = String::from(
        "You are the agent inside Workbase, a desktop app where the person keeps their notes and reviews code. \
         Each message may start with a <workbase-context> block saying what the person has open; \"this note\" or \
         \"this review\" means that one. Workbase's tools act in the person's notes and reviews and are recorded \
         under your name.",
    );
    for part in parts {
        text.push_str("\n\n");
        text.push_str(&part.instructions());
    }
    text
}

/// What's open in each part, for the agent.
pub fn context(parts: &[Box<dyn Part>], cx: &App) -> String {
    parts
        .iter()
        .filter_map(|part| part.context(cx))
        .collect::<Vec<_>>()
        .join("\n")
}

/// How the agent runs.
pub struct Agent {
    pub harness: Arc<dyn Harness>,
    pub model: Option<String>,
    /// The folder it works in.
    pub cwd: PathBuf,
}

/// The window's top view over `parts`, with the agent beside them.
pub fn workbase(
    parts: Vec<Box<dyn Part>>,
    agent: Agent,
    spawn: kb_app::Spawner,
    window: &mut Window,
    cx: &mut Context<Workbase>,
) -> Workbase {
    let mut tools = Toolbox::new();
    for part in &parts {
        tools.add(part.tools());
    }
    let brief = Brief {
        cwd: agent.cwd,
        instructions: instructions(&parts),
        tools,
        model: agent.model,
    };
    let parts = Rc::new(parts);
    let seen = parts.clone();
    let name = agent.harness.name();
    let chat = Chat::new(agent.harness, brief);
    let panel = cx.new(|cx| {
        AgentPanel::new(
            chat,
            State::new(name),
            Rc::new(move |cx: &App| context(&seen, cx)),
            spawn,
            window,
            cx,
        )
    });
    Workbase::new(parts, panel)
}
