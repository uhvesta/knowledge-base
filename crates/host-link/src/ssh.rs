//! Setting a remote computer up from the host, over SSH:
//!
//! 1. Asks the other computer what it is (`uname -sm`).
//! 2. Puts the tool there in `~/.local/bin`, unless the same version is
//!    there: this binary itself when the two computers match, else the
//!    release for that system, downloaded here, checked against the
//!    release's SHA256SUMS and copied over the SSH connection (so the other
//!    computer needs no internet).
//! 3. The tool there is told where the host is, with the token on stdin so
//!    it isn't in the other computer's `ps`.
//! 4. A connection forwards a port there back to the host's server
//!    (`ssh -R`): with a shell, for one command, or in the background with
//!    a control socket until it's stopped.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::release::{self, own_target, target_for};
use crate::{Error, Tool};

/// Quotes `text` for a POSIX shell.
pub fn quote(text: &str) -> String {
    if !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c))
    {
        return text.to_string();
    }
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Where the tool goes on the other computer, from its home folder.
pub fn remote_path(tool: &Tool) -> String {
    format!(".local/bin/{}", tool.name)
}

/// Runs ssh to one host, with the person's options.
pub struct Ssh {
    pub program: String,
    pub options: Vec<String>,
    pub host: String,
}

impl Ssh {
    /// ssh, or `KB_SSH` / `RB_SSH` for the tool, with `options` split on
    /// spaces, such as `-p 2222`.
    pub fn new(tool: &Tool, host: &str, options: &[String]) -> Result<Ssh, Error> {
        if host.starts_with('-') || host.trim().is_empty() {
            return Err(Error::new(format!("{host} isn't a host name.")));
        }
        Ok(Ssh {
            program: std::env::var(format!("{}_SSH", tool.name.to_ascii_uppercase()))
                .ok()
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "ssh".into()),
            options: options
                .iter()
                .flat_map(|o| o.split_whitespace().map(str::to_string))
                .collect(),
            host: host.to_string(),
        })
    }

    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.options);
        command
    }

    /// Runs `script` there and returns what it printed.
    pub fn run(&self, script: &str, input: Option<&[u8]>) -> Result<String, Error> {
        let mut command = self.command();
        command
            .args(["-o", "BatchMode=yes", "-T", &self.host, script])
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(no_ssh)?;
        if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
            stdin
                .write_all(input)
                .map_err(|e| self.failed(format!("couldn't send data: {e}")))?;
        }
        let out = child.wait_with_output().map_err(no_ssh)?;
        if !out.status.success() {
            return Err(self.failed(String::from_utf8_lossy(&out.stderr).trim().to_string()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn failed(&self, detail: String) -> Error {
        Error::new(if detail.is_empty() {
            format!("ssh to {} failed.", self.host)
        } else {
            format!("ssh to {} failed: {detail}", self.host)
        })
    }

    /// Whether a background connection (`--detach`) to this host is up.
    pub fn alive(&self, control: &Path) -> bool {
        control.exists()
            && self
                .command()
                .arg("-S")
                .arg(control)
                .args(["-O", "check", &self.host])
                .stderr(Stdio::null())
                .stdout(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
    }

    /// Closes a background connection.
    pub fn stop(&self, control: &Path) {
        let _ = self
            .command()
            .arg("-S")
            .arg(control)
            .args(["-O", "exit", &self.host])
            .stderr(Stdio::null())
            .status();
        let _ = std::fs::remove_file(control);
    }

    /// Opens a background connection that forwards `remote_port` there to
    /// `local_port` here, until [`Ssh::stop`].
    pub fn detach(&self, control: &Path, remote_port: u16, local_port: u16) -> Result<(), Error> {
        let status = self
            .command()
            .arg("-R")
            .arg(forward(remote_port, local_port))
            .args(["-M", "-S"])
            .arg(control)
            .args(["-f", "-N", "-o", "ExitOnForwardFailure=yes", &self.host])
            .status()
            .map_err(no_ssh)?;
        if status.success() {
            return Ok(());
        }
        Err(self.failed(format!(
            "the background connection didn't open (port {remote_port} may be taken there; try --remote-port)"
        )))
    }
}

/// The `-R` argument that forwards `remote_port` on the other computer to
/// `local_port` here, on the loopback address at both ends.
pub fn forward(remote_port: u16, local_port: u16) -> String {
    format!("127.0.0.1:{remote_port}:127.0.0.1:{local_port}")
}

fn no_ssh(e: std::io::Error) -> Error {
    Error::new(format!("Couldn't run ssh: {e}. Is OpenSSH installed?"))
}

/// Where a background connection's control socket lives, in `dir`.
pub fn control_path(dir: &Path, host: &str) -> Result<PathBuf, Error> {
    std::fs::create_dir_all(dir).map_err(|e| Error::new(format!("Couldn't make {}: {e}", dir.display())))?;
    let safe: String = host
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.@".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    Ok(dir.join(format!("{safe}.sock")))
}

/// Puts this version of the tool on the other computer, if it isn't there,
/// and returns its path there. `binary` uses that file instead; `cache` is
/// the folder releases are kept in; `say` reports progress.
pub fn install(
    tool: &Tool,
    ssh: &Ssh,
    binary: Option<&Path>,
    cache: Option<&Path>,
    say: &dyn Fn(String),
) -> Result<String, Error> {
    let version = tool.version;
    let name = tool.name;
    let at = remote_path(tool);
    let probe = ssh.run(
        &format!("uname -sm; \"$HOME/{at}\" --version 2>/dev/null || true"),
        None,
    )?;
    let mut lines = probe.lines();
    let uname = lines.next().unwrap_or_default().trim().to_string();
    let there = lines.next().unwrap_or_default().trim().to_string();
    let path = format!("~/{at}");
    if binary.is_none() && there == format!("{name} {version}") {
        return Ok(path);
    }
    let target = target_for(&uname).ok_or_else(|| {
        Error::new(format!(
            "{} runs {uname}, which {name} has no release for. Build {name} there, or pass --binary.",
            ssh.host
        ))
    })?;
    let bytes = match binary {
        Some(file) => std::fs::read(file).map_err(|e| Error::new(format!("couldn't read {}: {e}", file.display())))?,
        None if Some(target) == own_target() => {
            let exe = std::env::current_exe().map_err(|e| Error::new(format!("couldn't find this {name}: {e}")))?;
            std::fs::read(&exe).map_err(|e| Error::new(format!("couldn't read {}: {e}", exe.display())))?
        }
        None => {
            say(format!("Getting {name} {version} for {target}..."));
            release::fetch(tool, target, cache.map(|c| c.join(version).join(target).join(name)))?
        }
    };
    say(format!("Putting {name} {version} on {} ({target})...", ssh.host));
    ssh.run(
        &format!(
            "set -e; mkdir -p \"$HOME/.local/bin\"; cat > \"$HOME/{at}.new\"; \
             chmod 755 \"$HOME/{at}.new\"; mv \"$HOME/{at}.new\" \"$HOME/{at}\""
        ),
        Some(&bytes),
    )?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_for_the_shell() {
        assert_eq!(quote("plugin"), "plugin");
        assert_eq!(quote("--json"), "--json");
        assert_eq!(quote("two words"), "'two words'");
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(quote(""), "''");
        assert_eq!(quote("$HOME"), "'$HOME'");
    }

    #[test]
    fn forwards_on_the_loopback_address() {
        assert_eq!(forward(7420, 7420), "127.0.0.1:7420:127.0.0.1:7420");
    }

    #[test]
    fn refuses_a_host_that_reads_as_an_option() {
        let tool = Tool {
            name: "rb",
            server: "rb web",
            version: "1.0.0",
            url_var: "RB_REMOTE",
            token_var: "RB_REMOTE_TOKEN",
            port: 7420,
        };
        assert!(Ssh::new(&tool, "-oProxyCommand=x", &[]).is_err());
        let ssh = Ssh::new(&tool, "devbox", &["-p 2222".into()]).unwrap();
        assert_eq!(ssh.options, ["-p", "2222"]);
    }
}
