//! Tools: what a part lets the agent do, each with a name, a description and
//! a JSON schema for its arguments, as every agent harness takes them.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::Value;

use crate::BoxFuture;

/// How a tool is described to the agent.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    /// `snake_case`, starting with the part's own word (`notes_search`), so
    /// two parts never collide.
    pub name: String,
    /// What it does and when to use it, for the model.
    pub description: String,
    /// A JSON schema for the arguments: an object.
    pub parameters: Value,
}

/// Something the agent can call. The answer is text for the model: JSON for
/// data, a sentence for a write. An error is a message the model reads too.
pub trait Tool: Send + Sync + 'static {
    fn spec(&self) -> ToolSpec;
    fn call(&self, arguments: Value) -> BoxFuture<Result<String, String>>;
}

/// A tool from a closure.
pub struct FnTool<F> {
    spec: ToolSpec,
    call: F,
}

impl<F> FnTool<F>
where
    F: Fn(Value) -> BoxFuture<Result<String, String>> + Send + Sync + 'static,
{
    pub fn shared(name: &str, description: &str, parameters: Value, call: F) -> Arc<dyn Tool> {
        Arc::new(FnTool {
            spec: ToolSpec {
                name: name.into(),
                description: description.into(),
                parameters,
            },
            call,
        })
    }
}

impl<F> Tool for FnTool<F>
where
    F: Fn(Value) -> BoxFuture<Result<String, String>> + Send + Sync + 'static,
{
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    fn call(&self, arguments: Value) -> BoxFuture<Result<String, String>> {
        (self.call)(arguments)
    }
}

/// Every part's tools together.
#[derive(Clone, Default)]
pub struct Toolbox {
    tools: Vec<Arc<dyn Tool>>,
}

impl Toolbox {
    pub fn new() -> Toolbox {
        Toolbox::default()
    }

    /// Adds tools. A name already taken keeps its first tool, since the
    /// agent can only call one of them.
    pub fn add(&mut self, tools: impl IntoIterator<Item = Arc<dyn Tool>>) {
        let mut names: BTreeSet<String> = self.tools.iter().map(|t| t.spec().name).collect();
        for tool in tools {
            if names.insert(tool.spec().name) {
                self.tools.push(tool);
            }
        }
    }

    pub fn tools(&self) -> &[Arc<dyn Tool>] {
        &self.tools
    }

    pub fn get(&self, name: &str) -> Option<&Arc<dyn Tool>> {
        self.tools.iter().find(|t| t.spec().name == name)
    }

    pub fn names(&self) -> Vec<String> {
        self.tools.iter().map(|t| t.spec().name).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    /// Calls a tool by name.
    pub fn call(&self, name: &str, arguments: Value) -> BoxFuture<Result<String, String>> {
        match self.get(name) {
            Some(tool) => tool.call(arguments),
            None => {
                let message = format!("There's no tool called {name}.");
                Box::pin(async move { Err(message) })
            }
        }
    }
}

/// A string argument, or a message the model can act on.
pub fn text(arguments: &Value, name: &str) -> Result<String, String> {
    arguments[name]
        .as_str()
        .map(str::to_string)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("`{name}` is needed, as a string."))
}

/// A string argument that may be left out.
pub fn optional(arguments: &Value, name: &str) -> Option<String> {
    arguments[name]
        .as_str()
        .map(str::to_string)
        .filter(|s| !s.trim().is_empty())
}
