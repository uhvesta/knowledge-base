//! A session's record and its file.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;

const ASKED: &str = "## Asked";
const ENDED: &str = "## Ended with";

/// What's kept of one agent session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// The session's own id, as its agent gave it.
    pub session: String,
    /// The agent, such as `claude-code`.
    pub agent: String,
    /// The computer it ran on.
    pub machine: String,
    pub started: Timestamp,
    pub ended: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// What it was about, told from the files, commands and words in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub topics: Vec<String>,
    /// Tickets it names, such as `SYNC-412`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tickets: Vec<String>,
    /// Pull requests it names, by address.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pulls: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commits: Vec<CommitMade>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<Failure>,
    /// Files it changed, relative to the repository where they're in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// What the person asked, in short, in order. In the file's text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asked: Vec<Asked>,
    /// How many more things they asked than are kept.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more_asked: usize,
    /// The agent's last words, in short. In the file's text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    /// Fields a newer kb wrote, kept as they are.
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "how serde calls it")]
fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Something the person asked, and when. A session can last for days, so
/// each part says when it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    pub at: Timestamp,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitMade {
    pub at: Timestamp,
    pub id: String,
    pub summary: String,
}

/// An error a command gave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// The first time in the session.
    pub at: Timestamp,
    pub error: String,
    /// Other lines of the output that say what went wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<String>,
    pub command: String,
    /// How often it came up in the session.
    pub times: usize,
    /// The error without its numbers, paths and names: the same for the
    /// same problem on another day.
    pub same_as: String,
}

impl Session {
    /// The record's file name, without `.md`: the day it started, so the
    /// folder reads in order, and the end of the session's id.
    pub fn id(&self) -> String {
        let day = self.started.to_zoned(crate::clock::time_zone()).date();
        format!("{day}-{}", self.key())
    }

    /// The end of the session's id, which tells it from the others.
    pub(crate) fn key(&self) -> String {
        let key: String = self.session.chars().filter(char::is_ascii_alphanumeric).collect();
        let from = key.len().saturating_sub(8);
        key[from..].to_lowercase()
    }

    /// Whether there's anything in it worth keeping.
    pub fn is_empty(&self) -> bool {
        self.asked.is_empty()
    }

    pub fn to_markdown(&self) -> String {
        let front = Session {
            asked: Vec::new(),
            said: None,
            ..self.clone()
        };
        let mut out = format!(
            "---\n{}---\n\n{ASKED}\n\n",
            serde_yaml_ng::to_string(&front).unwrap_or_default()
        );
        for asked in &self.asked {
            out.push_str(&format!("- {} {}\n", asked.at, asked.text));
        }
        if let Some(said) = &self.said {
            out.push_str(&format!("\n{ENDED}\n\n{said}\n"));
        }
        out
    }

    pub fn parse(text: &str) -> Result<Session, String> {
        let text = text.replace("\r\n", "\n");
        let rest = text.strip_prefix("---\n").ok_or("it has no frontmatter")?;
        let (front, body) = rest.split_once("\n---\n").ok_or("its frontmatter doesn't end")?;
        let mut session: Session = serde_yaml_ng::from_str(front).map_err(|e| e.to_string())?;
        let (asked, said) = match body.split_once(&format!("\n{ENDED}\n")) {
            Some((asked, said)) => (asked, Some(said.trim().to_string()).filter(|s| !s.is_empty())),
            None => (body, None),
        };
        session.asked = asked
            .lines()
            .filter_map(|l| {
                let (at, text) = l.strip_prefix("- ")?.split_once(' ')?;
                Some(Asked {
                    at: at.parse().ok()?,
                    text: text.into(),
                })
            })
            .collect();
        session.said = said;
        Ok(session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_back_the_same() {
        let at: Timestamp = "2026-12-21T19:10:00Z".parse().unwrap();
        let session = Session {
            session: "0f9c2d4e-1111-4222-8333-0123456789ab".into(),
            agent: "claude-code".into(),
            machine: "laptop".into(),
            started: at,
            ended: at,
            repo: Some("o/app".into()),
            branch: Some("main".into()),
            topics: vec!["bazel".into(), "ci".into()],
            tickets: vec!["SYNC-412".into()],
            pulls: Vec::new(),
            commits: vec![CommitMade {
                at,
                id: "8af956a".into(),
                summary: "CI: keep Bazel's downloads in a cache of their own".into(),
            }],
            failures: vec![Failure {
                at,
                error: "Error downloading musl: connect timed out".into(),
                more: vec!["FAILED: 1 target".into()],
                command: "bazel test //...".into(),
                times: 2,
                same_as: "error downloading musl connect timed out".into(),
            }],
            files: vec![".github/workflows/ci.yml".into()],
            asked: ["fix the Bazel job: it fails in CI", "- ok push it"]
                .map(|text| Asked { at, text: text.into() })
                .into(),
            more_asked: 2,
            said: Some("Downloads now have their own cache.\n\n## Next\n\nNothing.".into()),
            other: BTreeMap::new(),
        };
        assert_eq!(session.id(), "2026-12-21-456789ab");
        let text = session.to_markdown();
        assert_eq!(Session::parse(&text).unwrap(), session, "{text}");
        assert_eq!(Session::parse(&text.replace('\n', "\r\n")).unwrap(), session);
        assert!(Session::parse("# A note").is_err());
    }
}
