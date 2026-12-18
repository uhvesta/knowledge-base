//! A command sent to the host, and what it printed there.
//!
//! The remote CLI parses its command line as usual, then sends the parsed
//! command (as the tool serialises it) instead of running it. The host runs
//! it and answers with its exit code and output. Tools add what they need
//! in `extra`, such as rb's review and folder.

use serde::{Deserialize, Serialize};

/// A command for the host to run: `POST /api/cli` for kb,
/// `POST /api/remote/cli` for rb.
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// What else the tool sends.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// A file sent with a command.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Upload {
    pub name: String,
    #[serde(with = "base64_bytes")]
    pub data: Vec<u8>,
}

/// What the command printed, and how it ended.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CliReply {
    /// The exit code: 0 for success.
    pub code: u8,
    #[serde(with = "base64_bytes")]
    pub stdout: Vec<u8>,
    pub stderr: String,
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_request_without_extra_still_reads() {
        let request: CliRequest =
            serde_json::from_str(r#"{"command":{"Ls":{}},"actor":"jeff","files":[{"name":"a","data":"aGk="}]}"#)
                .unwrap();
        assert_eq!(request.files[0].data, b"hi");
        assert!(request.extra.is_empty());
        let text = serde_json::to_string(&request).unwrap();
        assert!(!text.contains("extra"), "{text}");
    }
}
