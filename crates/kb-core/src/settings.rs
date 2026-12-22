//! Settings that hold for every vault on this computer, kept in the global
//! store (see `global`) and read by the CLI, the app and the server alike.

use serde::{Deserialize, Serialize};

use crate::Error;

/// Every setting, with its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Whether notes have to-do lists. Off, the lists are hidden and can't
    /// be changed; the `- [ ]` lines already in notes stay in their text.
    #[serde(default = "on")]
    pub todos: bool,
    /// Whether the kb plugin is on for coding agents on this computer.
    /// `kb plugin off` turns it off: its skills come out of the agents and
    /// its hook stops asking them to update notes.
    #[serde(default = "on")]
    pub plugin: bool,
    /// Whether vaults have a memory: short facts that you and your agents
    /// save and recall (see `memory`). Off until someone turns it on.
    #[serde(default)]
    pub memory: bool,
    /// Whether agents' sessions are recorded in the vault (see
    /// `sessions`). Off until someone turns it on.
    #[serde(default)]
    pub history: bool,
    /// Whether kb tells an agent about an earlier session that a prompt
    /// picks up, unasked. Needs `history`.
    #[serde(default)]
    pub speak: bool,
}

fn on() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            todos: true,
            plugin: true,
            memory: false,
            history: false,
            speak: false,
        }
    }
}

/// The settings' names, as `kb config` takes them.
pub const KEYS: [&str; 5] = ["todos", "plugin", "memory", "history", "speak"];

/// The setting `key` names, allowing for other spellings.
pub fn canonical(key: &str) -> Option<&'static str> {
    match key.trim().to_ascii_lowercase().as_str() {
        "todos" | "todo" | "to-dos" => Some("todos"),
        "plugin" | "plugins" => Some("plugin"),
        "memory" => Some("memory"),
        "history" => Some("history"),
        "speak" | "speak-up" => Some("speak"),
        _ => None,
    }
}

impl Settings {
    /// Sets `key` from text such as `on`, `off`, `true` or `false`.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), Error> {
        let flag = match value.trim().to_ascii_lowercase().as_str() {
            "on" | "true" | "yes" | "1" => true,
            "off" | "false" | "no" | "0" => false,
            _ => {
                return Err(Error::Invalid(format!(
                    "`{value}` isn't a value for {key}. Use on or off."
                )));
            }
        };
        match canonical(key) {
            Some("todos") => self.todos = flag,
            Some("plugin") => self.plugin = flag,
            Some("memory") => self.memory = flag,
            Some("history") => self.history = flag,
            Some("speak") => self.speak = flag,
            _ => {
                return Err(Error::Invalid(format!(
                    "there's no setting called `{key}`. The settings are: {}.",
                    KEYS.join(", ")
                )));
            }
        }
        Ok(())
    }

    /// Each setting as `(name, value)`, in order.
    pub fn entries(&self) -> Vec<(&'static str, String)> {
        let word = |on: bool| if on { "on" } else { "off" }.to_string();
        vec![
            ("todos", word(self.todos)),
            ("plugin", word(self.plugin)),
            ("memory", word(self.memory)),
            ("history", word(self.history)),
            ("speak", word(self.speak)),
        ]
    }

    /// Refuses a change to a to-do list while they're off.
    pub(crate) fn check_todos(&self) -> Result<(), Error> {
        if self.todos {
            Ok(())
        } else {
            Err(Error::Refused(
                "to-do lists are switched off on this computer. `kb config todos on` turns them back on.".into(),
            ))
        }
    }

    /// Refuses to remember or recall while memory is off.
    #[cfg(all(feature = "git", feature = "global"))]
    pub(crate) fn check_memory(&self) -> Result<(), Error> {
        if self.memory {
            Ok(())
        } else {
            Err(Error::Refused(
                "memory is off on this computer. `kb memory on` turns it on.".into(),
            ))
        }
    }

    /// Refuses to record or look at sessions while history is off.
    #[cfg(all(feature = "git", feature = "global"))]
    pub(crate) fn check_history(&self) -> Result<(), Error> {
        if self.history {
            Ok(())
        } else {
            Err(Error::Refused(
                "history is off on this computer. `kb memory on history` turns it on.".into(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_on_and_off() {
        let mut settings = Settings::default();
        settings.set("todos", "off").unwrap();
        assert!(!settings.todos);
        settings.set("TODOS", "on").unwrap();
        assert!(settings.todos);
        assert!(settings.set("todos", "maybe").is_err());
        assert!(settings.set("colour", "on").is_err());
    }
}
