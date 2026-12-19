//! A part: one thing the person works in, shown in the window's middle,
//! with tools for the agent and a line about what's open in it.
//!
//! Workbase knows its parts only through this trait. Adding one is a new
//! module under `parts/` and a line in `parts::all`; removing one is the
//! reverse, plus its feature in Cargo.toml. Nothing else names a part.

use std::sync::Arc;

use gpui_kit::{AnyView, App, SharedString};
use wb_core::Tool;

pub trait Part {
    /// A short word for the rail's tooltip and the tool names: `notes`.
    fn id(&self) -> &'static str;
    /// Its name in the rail: "Notes".
    fn name(&self) -> SharedString;
    /// The rail's icon, as an asset path.
    fn icon(&self) -> SharedString;
    /// What fills the middle of the window while it's picked.
    fn view(&self) -> AnyView;
    /// What the agent may do in it.
    fn tools(&self) -> Vec<Arc<dyn Tool>>;
    /// A paragraph for the agent's instructions: what this part holds and
    /// when to use its tools.
    fn instructions(&self) -> String;
    /// What's open in it right now, in a line or two, sent along with each
    /// message so "this note" means something to the agent.
    fn context(&self, cx: &App) -> Option<String>;
}
