//! `kb ssh <host>`: this computer's vault, used from another computer.
//!
//! 1. Asks the other computer what it is (`uname -sm`).
//! 2. Puts a kb that fits it in `~/.local/bin`, unless the same version is
//!    there: this kb itself when the two computers match, else the release
//!    for that system, downloaded here, checked against the release's
//!    SHA256SUMS and copied over the SSH connection (so the other computer
//!    needs no internet).
//! 3. Starts this vault's server in the background if it isn't running.
//! 4. Adds the vault there as the default, at a port that the SSH
//!    connection forwards back here (`ssh -R`), with the server's token.
//! 5. Opens a shell there, runs one kb command there, or with --detach
//!    keeps the connection open in the background.
//!
//! Everything kb runs there then reads and writes this vault through its
//! server, as many sessions and agents as like.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::cli::{Cli, SshArgs};
use crate::output;
use crate::run::CliError;

const RELEASES: &str = "https://github.com/uhvesta/knowledge-base/releases/download";

/// Where kb goes on the other computer, from its home folder.
const REMOTE_KB: &str = ".local/bin/kb";

#[derive(Debug, thiserror::Error)]
pub(crate) enum SshError {
    #[error("couldn't run ssh: {0}. Is OpenSSH installed?")]
    NoSsh(#[source] std::io::Error),

    #[error("ssh to {host} failed{}", if .detail.is_empty() { ".".to_string() } else { format!(": {}", .detail) })]
    Failed { host: String, detail: String },

    #[error("{host} runs {system}, which kb has no release for. Build kb there, or pass --binary.")]
    Unsupported { host: String, system: String },

    #[error("couldn't get kb {version} for {target}: {detail}")]
    Download {
        version: String,
        target: String,
        detail: String,
    },

    #[error("{0}")]
    Other(String),
}

/// The release target for a system as `uname -sm` prints it.
pub(crate) fn target_for(uname: &str) -> Option<&'static str> {
    let mut words = uname.split_whitespace();
    let os = words.next()?.to_ascii_lowercase();
    let arch = words.next()?.to_ascii_lowercase();
    match (os.as_str(), arch.as_str()) {
        ("linux", "x86_64" | "amd64") => Some("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64" | "arm64") => Some("aarch64-unknown-linux-gnu"),
        ("darwin", "arm64" | "aarch64") => Some("aarch64-apple-darwin"),
        ("darwin", "x86_64") => Some("x86_64-apple-darwin"),
        _ => None,
    }
}

/// This kb's own target, in the same words.
fn own_target() -> Option<&'static str> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    target_for(&format!("{os} {}", std::env::consts::ARCH))
}

/// Quotes `text` for a POSIX shell.
pub(crate) fn quote(text: &str) -> String {
    if !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c))
    {
        return text.to_string();
    }
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Runs ssh with these arguments.
struct Ssh {
    program: String,
    options: Vec<String>,
    host: String,
}

impl Ssh {
    fn new(args: &SshArgs) -> Ssh {
        Ssh {
            program: std::env::var("KB_SSH")
                .ok()
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "ssh".into()),
            options: args
                .ssh_options
                .iter()
                .flat_map(|o| o.split_whitespace().map(str::to_string))
                .collect(),
            host: args.host.clone(),
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.options);
        command
    }

    /// Runs `script` there and returns what it printed.
    fn run(&self, script: &str, input: Option<&[u8]>) -> Result<String, SshError> {
        let mut command = self.command();
        command
            .args(["-o", "BatchMode=yes", "-T", &self.host, script])
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(SshError::NoSsh)?;
        if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
            stdin
                .write_all(input)
                .map_err(|e| self.failed(format!("couldn't send data: {e}")))?;
        }
        let out = child.wait_with_output().map_err(SshError::NoSsh)?;
        if !out.status.success() {
            return Err(self.failed(String::from_utf8_lossy(&out.stderr).trim().to_string()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn failed(&self, detail: String) -> SshError {
        SshError::Failed {
            host: self.host.clone(),
            detail,
        }
    }
}

pub(crate) fn command(cli: &Cli, args: &SshArgs) -> Result<(), CliError> {
    let ssh = Ssh::new(args);
    let control = control_path(&args.host)?;
    if args.stop {
        let _ = ssh
            .command()
            .args(["-S"])
            .arg(&control)
            .args(["-O", "exit", &args.host])
            .stderr(Stdio::null())
            .status();
        let _ = std::fs::remove_file(&control);
        say(cli, format_args!("Closed the connection to {}.", args.host));
        return Ok(());
    }

    // 1 and 2: a kb that fits, there.
    let kb = install(cli, &ssh, args)?;

    // 3 and 4: this vault's server, forwarded and known there. A command
    // that needs no vault (such as `plugin off`) works without one here.
    let shared = match crate::run::open_folder(cli, crate::run::actor(cli.agent.as_deref()), "kb ssh") {
        Ok(vault) => Some(share(cli, &ssh, args, &kb, vault.root())?),
        Err(err) if !args.command.is_empty() => {
            let _ = err;
            None
        }
        Err(err) => return Err(err),
    };

    // 5: the connection.
    let master_alive = control.exists()
        && ssh
            .command()
            .arg("-S")
            .arg(&control)
            .args(["-O", "check", &args.host])
            .stderr(Stdio::null())
            .stdout(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    let mut command = ssh.command();
    if master_alive {
        // A --detach connection already forwards the port.
        command.arg("-S").arg(&control);
    } else if let Some((local, _)) = &shared {
        command
            .arg("-R")
            .arg(format!("127.0.0.1:{}:127.0.0.1:{local}", args.remote_port));
    }
    if args.detach {
        if master_alive {
            say(
                cli,
                format_args!("Already connected to {} in the background.", args.host),
            );
            return Ok(());
        }
        let status = command
            .args(["-M", "-S"])
            .arg(&control)
            .args(["-f", "-N", "-o", "ExitOnForwardFailure=yes", &args.host])
            .status()
            .map_err(SshError::NoSsh)?;
        if !status.success() {
            return Err(SshError::Failed {
                host: args.host.clone(),
                detail: format!(
                    "the background connection didn't open (port {} may be taken there; try --remote-port)",
                    args.remote_port
                ),
            }
            .into());
        }
        say(
            cli,
            format_args!(
                "Connected to {} in the background. kb there uses this vault until `kb ssh {} --stop`.",
                args.host, args.host
            ),
        );
        return Ok(());
    }
    let script = if args.command.is_empty() {
        // A login shell, with kb on its PATH.
        command.arg("-t");
        "PATH=\"$HOME/.local/bin:$PATH\"; export PATH; exec \"${SHELL:-sh}\" -l".to_string()
    } else {
        // kb's own options go along, so the command runs there as here.
        let mut words: Vec<String> = Vec::new();
        if let Some(agent) = &cli.agent {
            words.extend(["--agent".to_string(), quote(agent)]);
        }
        if cli.json {
            words.push("--json".into());
        }
        if cli.dry_run {
            words.push("--dry-run".into());
        }
        words.extend(args.command.iter().map(|w| quote(w)));
        format!("\"$HOME/{REMOTE_KB}\" {}", words.join(" "))
    };
    if args.command.is_empty() {
        say(
            cli,
            format_args!(
                "kb on {} now uses this vault. It works while this shell is open.",
                args.host
            ),
        );
    }
    let status = command.arg(&args.host).arg(script).status().map_err(SshError::NoSsh)?;
    match status.code() {
        Some(0) => Ok(()),
        Some(code) => Err(CliError::Exit(code.clamp(1, 255) as u8)),
        None => Err(CliError::Exit(1)),
    }
}

/// Prints a line of progress, unless the output is JSON.
fn say(cli: &Cli, text: std::fmt::Arguments) {
    if !cli.json {
        output::warn(text);
    }
}

/// Where a --detach connection's control socket lives.
fn control_path(host: &str) -> Result<PathBuf, CliError> {
    let dir = kb_core::global::dir()
        .ok_or_else(|| SshError::Other("couldn't find a folder for kb's files. Set KB_HOME.".into()))?
        .join("ssh");
    std::fs::create_dir_all(&dir).map_err(|e| SshError::Other(format!("couldn't make {}: {e}", dir.display())))?;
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

/// Puts a kb of this version on the other computer, if it isn't there,
/// and returns its path there.
fn install(cli: &Cli, ssh: &Ssh, args: &SshArgs) -> Result<String, CliError> {
    let version = env!("CARGO_PKG_VERSION");
    let probe = ssh.run(
        &format!("uname -sm; \"$HOME/{REMOTE_KB}\" --version 2>/dev/null || true"),
        None,
    )?;
    let mut lines = probe.lines();
    let uname = lines.next().unwrap_or_default().trim().to_string();
    let there = lines.next().unwrap_or_default().trim().to_string();
    let path = format!("~/{REMOTE_KB}");
    if args.binary.is_none() && there == format!("kb {version}") {
        return Ok(path);
    }
    let target = target_for(&uname).ok_or_else(|| SshError::Unsupported {
        host: args.host.clone(),
        system: uname.clone(),
    })?;
    let bytes = match &args.binary {
        Some(file) => {
            std::fs::read(file).map_err(|e| SshError::Other(format!("couldn't read {}: {e}", file.display())))?
        }
        None if Some(target) == own_target() => {
            let exe = std::env::current_exe().map_err(|e| SshError::Other(format!("couldn't find this kb: {e}")))?;
            std::fs::read(&exe).map_err(|e| SshError::Other(format!("couldn't read {}: {e}", exe.display())))?
        }
        None => {
            say(cli, format_args!("Getting kb {version} for {target}..."));
            release(version, target)?
        }
    };
    say(cli, format_args!("Putting kb {version} on {} ({target})...", args.host));
    ssh.run(
        &format!(
            "set -e; mkdir -p \"$HOME/.local/bin\"; cat > \"$HOME/{REMOTE_KB}.new\"; \
             chmod 755 \"$HOME/{REMOTE_KB}.new\"; mv \"$HOME/{REMOTE_KB}.new\" \"$HOME/{REMOTE_KB}\""
        ),
        Some(&bytes),
    )?;
    Ok(path)
}

/// Starts this vault's server and adds it on the other computer as the
/// default vault. Returns the local port and the vault's name there.
fn share(cli: &Cli, ssh: &Ssh, args: &SshArgs, _kb: &str, root: &Path) -> Result<(u16, String), CliError> {
    let (address, token) = crate::serve::ensure_running(root)?;
    let name = match &args.name {
        Some(name) => name.clone(),
        None => kb_core::global::Global::open()
            .ok()
            .and_then(|g| g.find(&root.to_string_lossy()).ok().flatten())
            .map(|v| v.name)
            .unwrap_or_else(|| {
                root.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or("vault".into())
            }),
    };
    let url = format!("http://127.0.0.1:{}", args.remote_port);
    // The token goes on stdin, so it isn't in the other computer's `ps`.
    ssh.run(
        &format!(
            "\"$HOME/{REMOTE_KB}\" vaults add {} --name {} --token - --default >/dev/null",
            quote(&url),
            quote(&name)
        ),
        Some(token.as_bytes()),
    )?;
    say(
        cli,
        format_args!("{} is the default vault on {}, through {url}.", name, args.host),
    );
    Ok((address.port(), name))
}

/// Downloads the release of kb for `target` and returns the `kb` binary in
/// it, after checking the archive against the release's SHA256SUMS. Kept in
/// kb's folder, so the next host of the same kind needs no download.
fn release(version: &str, target: &str) -> Result<Vec<u8>, SshError> {
    let base = std::env::var("KB_RELEASES").unwrap_or_else(|_| format!("{RELEASES}/v{version}"));
    let cache = kb_core::global::dir().map(|d| d.join("releases").join(version).join(target).join("kb"));
    release_from(&base, version, target, cache)
}

fn release_from(base: &str, version: &str, target: &str, cache: Option<PathBuf>) -> Result<Vec<u8>, SshError> {
    let fail = |detail: String| SshError::Download {
        version: version.into(),
        target: target.into(),
        detail,
    };
    if let Some(bytes) = cache.as_ref().and_then(|c| std::fs::read(c).ok()) {
        return Ok(bytes);
    }
    let archive = format!("kb-{version}-{target}.tar.gz");
    let agent = kb_core::net::agent();
    let get = |name: &str| -> Result<Vec<u8>, SshError> {
        let url = format!("{}/{name}", base.trim_end_matches('/'));
        let response = agent.get(&url).call().map_err(|e| fail(format!("{url}: {e}")))?;
        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(200 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|e| fail(format!("{url}: {e}")))?;
        Ok(bytes)
    };
    let sums = String::from_utf8(get("SHA256SUMS")?).map_err(|e| fail(e.to_string()))?;
    let want = sums
        .lines()
        .find_map(|line| {
            let (sum, name) = line.split_once(char::is_whitespace)?;
            (name.trim().trim_start_matches('*') == archive).then(|| sum.trim().to_ascii_lowercase())
        })
        .ok_or_else(|| fail(format!("the release's SHA256SUMS doesn't list {archive}")))?;
    let tarball = get(&archive)?;
    let got = {
        use sha2::Digest;
        sha2::Sha256::digest(&tarball)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    if got != want {
        return Err(fail(format!(
            "{archive} doesn't match its checksum, so kb won't use it"
        )));
    }
    let mut entries = tar::Archive::new(flate2::read::GzDecoder::new(&tarball[..]));
    for entry in entries.entries().map_err(|e| fail(e.to_string()))? {
        let mut entry = entry.map_err(|e| fail(e.to_string()))?;
        let is_kb = entry
            .path()
            .ok()
            .and_then(|p| p.file_name().map(|n| n == "kb"))
            .unwrap_or(false);
        if is_kb {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).map_err(|e| fail(e.to_string()))?;
            if let Some(cache) = cache {
                if let Some(dir) = cache.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(&cache, &bytes);
            }
            return Ok(bytes);
        }
    }
    Err(fail(format!("{archive} has no kb in it")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_release_for_each_system() {
        assert_eq!(target_for("Linux x86_64"), Some("x86_64-unknown-linux-gnu"));
        assert_eq!(target_for("Linux aarch64\n"), Some("aarch64-unknown-linux-gnu"));
        assert_eq!(target_for("Darwin arm64"), Some("aarch64-apple-darwin"));
        assert_eq!(target_for("Darwin x86_64"), Some("x86_64-apple-darwin"));
        assert_eq!(target_for("FreeBSD amd64"), None);
        assert!(own_target().is_some());
    }

    /// Serves `files` over HTTP on a port of its own, for a few requests.
    fn serve(files: Vec<(String, Vec<u8>)>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(8) {
                let mut stream = stream.unwrap();
                let mut request = [0u8; 2048];
                let n = stream.read(&mut request).unwrap_or(0);
                let line = String::from_utf8_lossy(&request[..n])
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_string();
                let path = line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_string();
                let found = files.iter().find(|(name, _)| *name == path);
                let (status, body) = match found {
                    Some((_, body)) => ("200 OK", body.clone()),
                    None => ("404 Not Found", Vec::new()),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        format!("http://{addr}")
    }

    fn tarball(kb: &[u8]) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        {
            let mut tar = tar::Builder::new(&mut gz);
            let mut header = tar::Header::new_gnu();
            header.set_size(kb.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            tar.append_data(&mut header, "kb-9.9.9-aarch64-apple-darwin/kb", kb)
                .unwrap();
            tar.finish().unwrap();
        }
        gz.finish().unwrap()
    }

    fn sha256(bytes: &[u8]) -> String {
        use sha2::Digest;
        sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn gets_another_systems_kb_from_the_release_and_checks_it() {
        let archive = tarball(b"#!kb for a mac");
        let name = "kb-9.9.9-aarch64-apple-darwin.tar.gz".to_string();
        let sums = format!(
            "{}  {name}\n{}  kb-9.9.9-x86_64-pc-windows-msvc.zip\n",
            sha256(&archive),
            "0".repeat(64)
        );
        let base = serve(vec![
            (name.clone(), archive.clone()),
            ("SHA256SUMS".into(), sums.into_bytes()),
        ]);
        let cache = tempfile::tempdir().unwrap();
        let kept = cache.path().join("kb");
        let kb = release_from(&base, "9.9.9", "aarch64-apple-darwin", Some(kept.clone())).unwrap();
        assert_eq!(kb, b"#!kb for a mac");
        // Kept, so the next computer of that kind needs no download.
        assert_eq!(std::fs::read(&kept).unwrap(), kb);

        // An archive that doesn't match its checksum is refused.
        let sums = format!("{}  {name}\n", "1".repeat(64));
        let base = serve(vec![(name, archive), ("SHA256SUMS".into(), sums.into_bytes())]);
        let err = release_from(&base, "9.9.9", "aarch64-apple-darwin", None).unwrap_err();
        assert!(err.to_string().contains("checksum"), "{err}");

        // A release without that system says so.
        let err = release_from(&base, "9.9.9", "x86_64-apple-darwin", None).unwrap_err();
        assert!(err.to_string().contains("doesn't list"), "{err}");
    }

    /// The real release, over the internet: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn gets_a_published_release() {
        // KB_TEST_RELEASES can point at a copy, where GitHub is out of reach.
        let base = std::env::var("KB_TEST_RELEASES").unwrap_or_else(|_| format!("{RELEASES}/v0.2.11"));
        let kb = release_from(&base, "0.2.11", "aarch64-apple-darwin", None).unwrap();
        // A Mach-O binary for arm64.
        assert_eq!(&kb[..4], &[0xcf, 0xfa, 0xed, 0xfe]);
    }

    #[test]
    fn quotes_for_the_shell() {
        assert_eq!(quote("plugin"), "plugin");
        assert_eq!(quote("--json"), "--json");
        assert_eq!(quote("two words"), "'two words'");
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(quote(""), "''");
        assert_eq!(quote("$HOME"), "'$HOME'");
    }
}
