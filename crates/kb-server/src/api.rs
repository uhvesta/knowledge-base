//! The JSON API: reads as GETs, every write as one `POST /api/op`.

pub use kb_core::ops::{Op, apply};
use kb_core::{Filter, Status};
use serde::Deserialize;

/// The query string of `GET /api/notes`.
#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    pub status: Option<Status>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub tag: Option<String>,
}

impl From<ListQuery> for Filter {
    fn from(q: ListQuery) -> Filter {
        Filter {
            status: q.status,
            kind: q.kind,
            tag: q.tag,
        }
    }
}

/// A kb command run on this server's vault for a kb on another computer:
/// `POST /api/cli`. This is how `kb --vault http://...` works: the server
/// runs the very command the CLI would have run, so every command works
/// the same against a folder or a server.
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct CliRequest {
    /// The parsed command, as the CLI serialises it.
    pub command: serde_json::Value,
    /// Who the change is recorded as, such as `agent:claude-code@laptop`.
    pub actor: String,
    #[serde(default)]
    pub json: bool,
    #[serde(default)]
    pub dry_run: bool,
    /// Files the command reads, sent along since they're on the other
    /// computer.
    #[serde(default)]
    pub files: Vec<Upload>,
}

/// A file sent with a command.
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct Upload {
    pub name: String,
    #[serde(with = "base64_bytes")]
    pub data: Vec<u8>,
}

/// What the command printed, and how it ended.
#[derive(Debug, Clone, Default, serde::Serialize, Deserialize)]
pub struct CliReply {
    /// The exit code: 0 for success.
    pub code: u8,
    #[serde(with = "base64_bytes")]
    pub stdout: Vec<u8>,
    pub stderr: String,
}

/// Runs a [`CliRequest`] on the vault at the given folder.
pub type CliHandler = std::sync::Arc<dyn Fn(&std::path::Path, CliRequest) -> CliReply + Send + Sync>;

mod base64_bytes {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        STANDARD.decode(text).map_err(serde::de::Error::custom)
    }
}
