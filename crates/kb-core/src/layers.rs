//! Memory's parts, each with a switch of its own in each vault, and how
//! they're set up on this computer: what the app's Memory sheet and `kb
//! memory` show. The switches are kept in the global store (see `global`),
//! so one person's choice doesn't travel with a shared vault.

use std::fmt;
use std::path::Path;
use std::str::FromStr;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// A part of memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layer {
    /// Facts worth keeping (see `memory`).
    Lessons,
    /// A record of each agent session (see `sessions`).
    History,
    /// Telling an agent, unasked, of an earlier session. Needs history.
    Speak,
}

impl Layer {
    pub const ALL: [Layer; 3] = [Layer::Lessons, Layer::History, Layer::Speak];

    /// The word `kb memory on` takes.
    pub fn id(self) -> &'static str {
        match self {
            Layer::Lessons => "lessons",
            Layer::History => "history",
            Layer::Speak => "speak",
        }
    }

    /// Its name on screens.
    pub fn name(self) -> &'static str {
        match self {
            Layer::Lessons => "Lessons",
            Layer::History => "History",
            Layer::Speak => "Speak up",
        }
    }
}

impl fmt::Display for Layer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Layer {
    type Err = String;

    fn from_str(text: &str) -> Result<Layer, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "lessons" | "lesson" => Ok(Layer::Lessons),
            "history" => Ok(Layer::History),
            "speak" | "speak-up" | "speakup" => Ok(Layer::Speak),
            _ => Err(format!(
                "`{text}` isn't a part of memory. Use lessons, history or speak."
            )),
        }
    }
}

/// Which parts are on for one vault, on this computer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switches {
    pub lessons: bool,
    pub history: bool,
    pub speak: bool,
    /// When history was last turned on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_since: Option<Timestamp>,
}

impl Switches {
    pub fn is_on(&self, layer: Layer) -> bool {
        match layer {
            Layer::Lessons => self.lessons,
            Layer::History => self.history,
            // Nothing to speak of without history.
            Layer::Speak => self.speak && self.history,
        }
    }
}

/// Where a vault's files go besides this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reach {
    /// Nowhere: a folder here with no remote.
    Here,
    /// Where it's pushed, such as `github.com/you/notes`.
    Remote(String),
    /// It's another computer's, through its `kb serve` at this address.
    Server(String),
}

/// A vault's memory, as the settings show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultMemory {
    pub name: String,
    /// Its folder, or its server's address.
    pub place: String,
    /// The same, short: `~/notes`.
    pub shown: String,
    pub reach: Reach,
    pub switches: Switches,
    /// How many facts it holds, how many of those wait for a person, and
    /// how many sessions. Not known for a server's.
    pub facts: Option<usize>,
    pub waiting: usize,
    pub sessions: Option<usize>,
}

/// Which vault agents that work in a folder save to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavesTo {
    /// The folder, or `None` for any other.
    pub folder: Option<String>,
    /// The folder, short: `~/work`.
    pub shown: String,
    /// The vault's place, or `None` to save nothing.
    pub vault: Option<String>,
    /// Nothing was chosen, and there's no default vault either.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unset: bool,
}

/// An agent, and whether it knows of kb.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentMemory {
    /// As `kb install-skills --for` takes it.
    pub id: String,
    pub name: String,
    pub connected: bool,
    /// What kb put there is from an older kb, which may not know of all this.
    #[serde(default)]
    pub outdated: bool,
    /// It can record its sessions, not only read them.
    pub records: bool,
}

/// Everything the Memory sheet shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setup {
    /// The place of the vault that's open, if one is.
    pub open: Option<String>,
    /// Every vault this computer knows and can reach.
    pub vaults: Vec<VaultMemory>,
    /// The folders with a vault of their own, then any other.
    pub folders: Vec<SavesTo>,
    pub agents: Vec<AgentMemory>,
}

impl Setup {
    pub fn vault(&self, place: &str) -> Option<&VaultMemory> {
        self.vaults.iter().find(|v| v.place == place)
    }
}

/// A path with `~` for the home folder.
pub fn short_path(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.to_string_lossy().replace('\\', "/")),
        _ => path.display().to_string(),
    }
}

/// A change made on the Memory sheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SetupChange {
    Turn {
        /// The vault's place, or nothing for the one that's open.
        vault: String,
        layer: Layer,
        on: bool,
    },
    /// Agents in `folder` (or any other) save to `vault`, or nothing.
    SaveTo {
        folder: Option<String>,
        vault: Option<String>,
    },
    /// `folder` no longer has a vault of its own.
    Forget { folder: String },
    /// Sets kb up in an agent, by its id.
    Connect { agent: String },
}
