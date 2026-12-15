//! The agents `--for` takes. Installing lives in `kb_core::skills`, which
//! the desktop app shares.

pub(crate) use kb_core::skills::{Kind, Outcome, SKILLS, SkillError, Step};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum, serde::Serialize, serde::Deserialize)]
pub(crate) enum Agent {
    Claude,
    Codex,
    Antigravity,
    Copilot,
}

impl From<Agent> for kb_core::skills::Agent {
    fn from(agent: Agent) -> Self {
        match agent {
            Agent::Claude => Self::Claude,
            Agent::Codex => Self::Codex,
            Agent::Antigravity => Self::Antigravity,
            Agent::Copilot => Self::Copilot,
        }
    }
}

pub(crate) fn agents(list: &[Agent]) -> Vec<kb_core::skills::Agent> {
    list.iter().map(|&a| a.into()).collect()
}
