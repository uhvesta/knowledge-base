//! A fact and its file.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;

use super::code::Cite;
use crate::actor::Actor;

/// The longest a fact can be, in characters. More than this is a note.
pub const MAX_FACT: usize = 280;

/// What sort of fact it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// How the person wants things done. An agent can only suggest one.
    Rule,
    /// Something decided, and why.
    Decision,
    /// What solved a problem.
    Fix,
    /// Something tried that doesn't work.
    DeadEnd,
    /// Something that surprises people.
    Gotcha,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Rule, Kind::Decision, Kind::Fix, Kind::DeadEnd, Kind::Gotcha];

    /// As people read it.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Rule => "rule",
            Kind::Decision => "decision",
            Kind::Fix => "fix",
            Kind::DeadEnd => "dead end",
            Kind::Gotcha => "gotcha",
        }
    }
}

impl std::str::FromStr for Kind {
    type Err = String;

    fn from_str(text: &str) -> Result<Kind, String> {
        let wanted = text.trim().to_lowercase().replace(['-', '_'], " ");
        Kind::ALL
            .into_iter()
            .find(|k| k.label() == wanted)
            .ok_or_else(|| format!("`{text}` isn't a kind of fact. Use rule, decision, fix, dead-end or gotcha."))
    }
}

/// Where a fact stands. Only current facts are recalled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Current,
    /// A rule an agent suggested, waiting for the person.
    Suggested,
    /// A newer fact took its place.
    Replaced,
    /// It turned out not to be true.
    Wrong,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Current => "current",
            State::Suggested => "suggested",
            State::Replaced => "replaced",
            State::Wrong => "wrong",
        }
    }
}

impl std::str::FromStr for State {
    type Err = String;

    fn from_str(text: &str) -> Result<State, String> {
        [State::Current, State::Suggested, State::Replaced, State::Wrong]
            .into_iter()
            .find(|s| s.label() == text.trim().to_lowercase())
            .ok_or_else(|| format!("`{text}` isn't a fact's state. Use current, suggested, replaced or wrong."))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    /// `m_` and six letters or digits; also the file's name.
    pub id: String,
    pub fact: String,
    #[serde(flatten)]
    pub about: Front,
}

impl std::ops::Deref for Fact {
    type Target = Front;

    fn deref(&self) -> &Front {
        &self.about
    }
}

/// Everything about a fact but its words: the file's frontmatter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Front {
    pub kind: Kind,
    /// The repository it applies in; everywhere without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub by: Actor,
    pub at: Timestamp,
    #[serde(default)]
    pub state: State,
    /// More words or names to find it by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// The id of the note it comes from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The commit it was learned at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code: Vec<Cite>,
    /// The fact a suggestion would take the place of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
    /// Why it's wrong.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Fields a newer kb wrote, kept as they are.
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Fact {
    /// Reads a fact's file. The file's name is its id, whatever it says.
    pub(crate) fn parse(id: &str, text: &str) -> Result<Fact, String> {
        let text = text.replace("\r\n", "\n");
        let rest = text.strip_prefix("---\n").ok_or("it has no frontmatter")?;
        let (front, fact) = rest
            .split_once("\n---\n")
            .or_else(|| rest.strip_suffix("\n---").map(|front| (front, "")))
            .ok_or("its frontmatter doesn't end")?;
        let about: Front = serde_yaml_ng::from_str(front).map_err(|e| e.to_string())?;
        let fact = one_line(fact);
        if fact.is_empty() {
            return Err("it says nothing".into());
        }
        Ok(Fact {
            id: id.to_string(),
            fact,
            about,
        })
    }

    pub(crate) fn to_markdown(&self) -> String {
        let front = serde_yaml_ng::to_string(&self.about).unwrap_or_default();
        format!("---\n{front}---\n\n{}\n", self.fact)
    }

    /// Whether a person said it, rather than an agent.
    pub fn from_person(&self) -> bool {
        !matches!(self.by, Actor::Agent { .. })
    }

    /// Who said it, as people read it: an agent's name, or `You`.
    pub fn who(&self) -> &str {
        match &self.by {
            Actor::Agent { name, .. } => name,
            _ => "You",
        }
    }
}

/// Text on one line, with single spaces.
pub(crate) fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "---\nkind: dead-end\nrepo: uhvesta/knowledge-base\nby: agent:claude-code via cli:laptop\nat: 2026-12-19T19:10:00Z\nstate: current\ncode:\n- path: scripts/tap.sh\n  lines: [3, 9]\n  hash: 00ff\nlater: [1, 2]\n---\n\nDeleting a remote branch through the proxy is refused.\n";

    #[test]
    fn a_file_reads_and_writes_back_the_same() {
        let fact = Fact::parse("m_abc123", FILE).unwrap();
        assert_eq!(fact.kind, Kind::DeadEnd);
        assert_eq!(fact.who(), "claude-code");
        assert!(!fact.from_person());
        assert_eq!(fact.code[0].lines, Some((3, 9)));
        assert!(fact.other.contains_key("later"), "a newer kb's fields stay");
        assert_eq!(Fact::parse("m_abc123", &fact.to_markdown()).unwrap(), fact);
        assert_eq!(Fact::parse("m_abc123", &FILE.replace('\n', "\r\n")).unwrap(), fact);
    }

    #[test]
    fn json_reads_back_too() {
        let fact = Fact::parse("m_abc123", FILE).unwrap();
        let json = serde_json::to_string(&fact).unwrap();
        assert_eq!(serde_json::from_str::<Fact>(&json).unwrap(), fact);
    }

    #[test]
    fn a_file_that_isnt_a_fact_says_why() {
        assert!(Fact::parse("m_a", "hello").is_err());
        assert!(Fact::parse("m_a", &FILE.replace("dead-end", "hunch")).is_err());
        let (front, _) = FILE.split_once("\n\n").unwrap();
        assert!(Fact::parse("m_a", front).is_err());
    }

    #[test]
    fn kinds_read_with_a_space_or_a_dash() {
        assert_eq!("dead end".parse::<Kind>().unwrap(), Kind::DeadEnd);
        assert_eq!("Dead-End".parse::<Kind>().unwrap(), Kind::DeadEnd);
        assert!("hunch".parse::<Kind>().is_err());
    }
}
