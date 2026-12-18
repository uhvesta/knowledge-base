//! Remote mode, shared by kb and rb: the CLI and the MCP server on another
//! computer talk to one host, over an SSH port forward.
//!
//! The host runs the tool's server (`kb serve`, `rb web`). Each remote
//! computer reaches it at `http://127.0.0.1:PORT`, a port its SSH connection
//! forwards back to the host (`ssh -R`), and brings the host's token. The
//! remote CLI sends each command whole; the host runs the very command its
//! own CLI would have run and sends back what it printed. So every command
//! works the same on either computer, and any number of computers and
//! agents share the host's vault or reviews.
//!
//! - [`config`]: where a remote computer finds its host: a file the tool
//!   writes, or environment variables.
//! - [`token`]: the host's secret, kept in a file only its owner reads.
//! - [`client`]: the remote side's HTTP calls, with the token.
//! - [`protocol`]: a command sent to the host, and what it printed.
//! - [`ssh`]: setting a remote computer up from the host: putting the tool
//!   there, telling it where the host is, and forwarding the port.
//! - [`release`]: the tool's release for another system, checked against
//!   its SHA256SUMS.

pub mod client;
pub mod config;
pub mod protocol;
pub mod release;
pub mod ssh;
pub mod token;

pub use client::Client;
pub use config::Remote;

/// The tool using this crate, so messages and files name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tool {
    /// Its command, such as `kb` or `rb`.
    pub name: &'static str,
    /// The command that runs its server on the host, such as `kb serve`.
    pub server: &'static str,
    /// Its version, for checking that both computers run the same one.
    pub version: &'static str,
    /// The environment variable that points it at its host, such as
    /// `RB_REMOTE`.
    pub url_var: &'static str,
    /// The environment variable that carries the host's token.
    pub token_var: &'static str,
    /// The port the host's server listens on, and the one a remote
    /// computer forwards.
    pub port: u16,
}

/// What went wrong, in words for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl Error {
    pub fn new(message: impl Into<String>) -> Error {
        Error(message.into())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// Writes `bytes` to `path` so only its owner can read it, since it holds a
/// secret. The folder is made if it isn't there.
pub fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<(), Error> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Error::new(format!("Couldn't make {}: {e}", dir.display())))?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&tmp)
            .map_err(|e| Error::new(format!("Couldn't write {}: {e}", tmp.display())))?;
        std::io::Write::write_all(&mut file, bytes)
            .map_err(|e| Error::new(format!("Couldn't write {}: {e}", tmp.display())))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| Error::new(format!("Couldn't write {}: {e}", path.display())))
}
