//! Where a remote computer finds its host: `RB_REMOTE` and
//! `RB_REMOTE_TOKEN` (or the tool's own names), or else the file the tool
//! writes with `rb remote set`. The environment wins, so one shell or one
//! agent can point somewhere else.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Error, Tool, write_private};

/// A host: its address, as this computer reaches it, and its token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remote {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

impl Remote {
    /// A host at `url`, which may leave out `http://`, or be only a port.
    pub fn new(url: &str, token: Option<String>) -> Result<Remote, Error> {
        Ok(Remote {
            url: normalize(url)?,
            token: token.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()),
        })
    }

    /// The host this computer uses, if any: the environment's, else the
    /// file's.
    pub fn find(tool: &Tool, file: &Path) -> Result<Option<Remote>, Error> {
        if let Some(remote) = Remote::from_env(tool)? {
            return Ok(Some(remote));
        }
        Remote::load(file)
    }

    /// The host the environment names. An empty or `off` value means none,
    /// even when the file names one.
    pub fn from_env(tool: &Tool) -> Result<Option<Remote>, Error> {
        let Ok(url) = std::env::var(tool.url_var) else {
            return Ok(None);
        };
        let token = std::env::var(tool.token_var).ok();
        Remote::new(&url, token).map(Some)
    }

    /// Whether the environment turns remote mode off for this command.
    pub fn off_by_env(tool: &Tool) -> bool {
        std::env::var(tool.url_var).is_ok_and(|v| v.trim().is_empty() || v.trim() == "off")
    }

    pub fn load(file: &Path) -> Result<Option<Remote>, Error> {
        match std::fs::read(file) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| Error::new(format!("{} isn't readable ({e}). Set it again.", file.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::new(format!("Couldn't read {}: {e}", file.display()))),
        }
    }

    /// Keeps this host in `file`, readable only by its owner, since it
    /// holds the token.
    pub fn save(&self, file: &Path) -> Result<(), Error> {
        let text = serde_json::to_string_pretty(self).map_err(|e| Error::new(e.to_string()))?;
        write_private(file, format!("{text}\n").as_bytes())
    }

    pub fn forget(file: &Path) -> Result<bool, Error> {
        match std::fs::remove_file(file) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(Error::new(format!("Couldn't remove {}: {e}", file.display()))),
        }
    }
}

/// `7420`, `localhost:7420` and `http://localhost:7420/` all become
/// `http://localhost:7420`.
fn normalize(url: &str) -> Result<String, Error> {
    let url = url.trim().trim_end_matches('/');
    if url.is_empty() {
        return Err(Error::new("Give the host's address, such as http://127.0.0.1:7420."));
    }
    if url.chars().all(|c| c.is_ascii_digit()) {
        return Ok(format!("http://127.0.0.1:{url}"));
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        return Ok(url.to_string());
    }
    if url.contains("://") {
        return Err(Error::new(format!("{url} isn't an http address.")));
    }
    Ok(format!("http://{url}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_address_as_people_write_it() {
        assert_eq!(normalize("7420").unwrap(), "http://127.0.0.1:7420");
        assert_eq!(normalize("localhost:7420/").unwrap(), "http://localhost:7420");
        assert_eq!(normalize("https://host.example").unwrap(), "https://host.example");
        assert!(normalize("ftp://x").is_err());
        assert!(normalize(" ").is_err());
    }

    #[test]
    fn keeps_the_host_in_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("remote.json");
        assert_eq!(Remote::load(&file).unwrap(), None);
        let remote = Remote::new("7420", Some(" secret \n".into())).unwrap();
        remote.save(&file).unwrap();
        assert_eq!(Remote::load(&file).unwrap(), Some(remote));
        assert!(Remote::forget(&file).unwrap());
        assert!(!Remote::forget(&file).unwrap());
    }
}
