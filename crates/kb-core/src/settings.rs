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
}

fn on() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            todos: true,
            plugin: true,
        }
    }
}

/// The settings' names, as `kb config` takes them.
pub const KEYS: [&str; 2] = ["todos", "plugin"];

/// The setting `key` names, allowing for other spellings.
pub fn canonical(key: &str) -> Option<&'static str> {
    match key.trim().to_ascii_lowercase().as_str() {
        "todos" | "todo" | "to-dos" => Some("todos"),
        "plugin" | "plugins" => Some("plugin"),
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
        vec![("todos", word(self.todos)), ("plugin", word(self.plugin))]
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
