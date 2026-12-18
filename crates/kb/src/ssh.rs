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

use std::path::PathBuf;

use host_link::ssh::{self as link, Ssh, quote};

use crate::cli::{Cli, SshArgs};
use crate::output;
use crate::run::CliError;

/// kb, as the shared remote code knows it.
pub(crate) const TOOL: host_link::Tool = host_link::Tool {
    name: "kb",
    server: "kb serve",
    version: env!("CARGO_PKG_VERSION"),
    url_var: "KB_REMOTE",
    token_var: "KB_REMOTE_TOKEN",
    port: 7787,
};

#[derive(Debug, thiserror::Error)]
pub(crate) enum SshError {
    #[error(transparent)]
    Link(#[from] host_link::Error),

    #[error("{0}")]
    Other(String),
}

/// Where kb goes on the other computer, from its home folder.
fn remote_kb() -> String {
    link::remote_path(&TOOL)
}

pub(crate) fn command(cli: &Cli, args: &SshArgs) -> Result<(), CliError> {
    let ssh = Ssh::new(&TOOL, &args.host, &args.ssh_options).map_err(SshError::from)?;
    let control = control_path(&args.host)?;
    if args.stop {
        ssh.stop(&control);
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
    let master_alive = ssh.alive(&control);
    if args.detach {
        if master_alive {
            say(
                cli,
                format_args!("Already connected to {} in the background.", args.host),
            );
            return Ok(());
        }
        let local = shared.as_ref().map_or(TOOL.port, |(local, _)| *local);
        ssh.detach(&control, args.remote_port, local).map_err(SshError::from)?;
        say(
            cli,
            format_args!(
                "Connected to {} in the background. kb there uses this vault until `kb ssh {} --stop`.",
                args.host, args.host
            ),
        );
        return Ok(());
    }
    let mut command = ssh.command();
    if master_alive {
        // A --detach connection already forwards the port.
        command.arg("-S").arg(&control);
    } else if let Some((local, _)) = &shared {
        command.arg("-R").arg(link::forward(args.remote_port, *local));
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
        format!("\"$HOME/{}\" {}", remote_kb(), words.join(" "))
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
    let status = command
        .arg(&args.host)
        .arg(script)
        .status()
        .map_err(|e| SshError::Other(format!("couldn't run ssh: {e}. Is OpenSSH installed?")))?;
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

fn kb_dir() -> Result<PathBuf, SshError> {
    kb_core::global::dir().ok_or_else(|| SshError::Other("couldn't find a folder for kb's files. Set KB_HOME.".into()))
}

/// Where a --detach connection's control socket lives.
fn control_path(host: &str) -> Result<PathBuf, CliError> {
    Ok(link::control_path(&kb_dir()?.join("ssh"), host).map_err(SshError::from)?)
}

/// Puts a kb of this version on the other computer, if it isn't there,
/// and returns its path there. Releases are kept in kb's folder, so the
/// next host of the same kind needs no download.
fn install(cli: &Cli, ssh: &Ssh, args: &SshArgs) -> Result<String, CliError> {
    let cache = kb_core::global::dir().map(|d| d.join("releases"));
    let say = |text: String| say(cli, format_args!("{text}"));
    Ok(link::install(&TOOL, ssh, args.binary.as_deref(), cache.as_deref(), &say).map_err(SshError::from)?)
}

/// Starts this vault's server and adds it on the other computer as the
/// default vault. Returns the local port and the vault's name there.
fn share(cli: &Cli, ssh: &Ssh, args: &SshArgs, _kb: &str, root: &std::path::Path) -> Result<(u16, String), CliError> {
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
            "\"$HOME/{}\" vaults add {} --name {} --token - --default >/dev/null",
            remote_kb(),
            quote(&url),
            quote(&name)
        ),
        Some(token.as_bytes()),
    )
    .map_err(SshError::from)?;
    say(
        cli,
        format_args!("{} is the default vault on {}, through {url}.", name, args.host),
    );
    Ok((address.port(), name))
}
