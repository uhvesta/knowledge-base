use std::fmt;

use serde::{Deserialize, Serialize};

/// Who made a change. The CLI never acts as the person: it has its own
/// identity, and agents that use it are recorded under it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum Actor {
    /// The person, through the app.
    Human(String),
    /// The `kb` CLI on a machine.
    Cli { machine: String },
    /// An agent using the CLI on a machine.
    Agent { name: String, machine: String },
}

impl fmt::Display for Actor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Actor::Human(name) => write!(f, "human:{name}"),
            Actor::Cli { machine } => write!(f, "cli:{machine}"),
            Actor::Agent { name, machine } => write!(f, "agent:{name} via cli:{machine}"),
        }
    }
}

impl Actor {
    /// The short name used as a git author: `jeff`, `cli:laptop`,
    /// `agent:claude-code`.
    pub fn author_name(&self) -> String {
        match self {
            Actor::Human(name) => name.clone(),
            Actor::Cli { machine } => format!("cli:{machine}"),
            Actor::Agent { name, .. } => format!("agent:{name}"),
        }
    }
}

impl From<Actor> for String {
    fn from(actor: Actor) -> String {
        actor.to_string()
    }
}

/// Text that doesn't read as an actor.
#[derive(Debug, thiserror::Error)]
#[error("`{0}` isn't an actor. Write human:<name>, cli:<machine> or agent:<name> via cli:<machine>.")]
pub struct BadActor(String);

impl TryFrom<String> for Actor {
    type Error = BadActor;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl std::str::FromStr for Actor {
    type Err = BadActor;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || BadActor(text.to_string());
        if let Some(rest) = text.strip_prefix("agent:") {
            let (name, machine) = rest.split_once(" via cli:").ok_or_else(bad)?;
            return Ok(Actor::Agent {
                name: name.to_string(),
                machine: machine.to_string(),
            });
        }
        if let Some(machine) = text.strip_prefix("cli:") {
            return Ok(Actor::Cli {
                machine: machine.to_string(),
            });
        }
        if let Some(name) = text.strip_prefix("human:") {
            return Ok(Actor::Human(name.to_string()));
        }
        Err(bad())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_text() {
        for actor in [
            Actor::Human("jeff".into()),
            Actor::Cli {
                machine: "laptop".into(),
            },
            Actor::Agent {
                name: "claude-code".into(),
                machine: "laptop".into(),
            },
        ] {
            assert_eq!(actor.to_string().parse::<Actor>().unwrap(), actor);
        }
    }

    #[test]
    fn rejects_text_without_a_kind() {
        assert!("jeff".parse::<Actor>().is_err());
    }
}
