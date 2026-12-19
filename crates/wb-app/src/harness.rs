//! The harnesses this build of Workbase can run the agent with. Each one is
//! a line here; a harness behind a feature that's off isn't offered.

use std::sync::Arc;

use wb_core::Harness;

/// The names `--agent` takes, the default first.
pub fn names() -> Vec<&'static str> {
    let copilot = cfg!(feature = "copilot").then_some("copilot");
    copilot.into_iter().chain(["offline"]).collect()
}

pub fn default_name() -> &'static str {
    names()[0]
}

/// The harness called `name`.
pub fn pick(name: &str) -> Result<Arc<dyn Harness>, String> {
    match name {
        #[cfg(feature = "copilot")]
        "copilot" => Ok(Arc::new(wb_copilot::Copilot::default())),
        "offline" => Ok(Arc::new(wb_core::scripted::Scripted)),
        other => Err(format!(
            "There's no agent called {other}; this Workbase has {}.",
            names().join(", ")
        )),
    }
}
