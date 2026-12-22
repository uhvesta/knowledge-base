//! The HTTP vault provider: a vault on another computer, through its
//! `kb serve`.
//!
//! kb has two providers. A folder is read and written right here. A server
//! (`--vault http://devbox:7787`, or a name `kb vaults add` gave one) gets
//! each command sent to it whole: it runs the very command this kb would
//! have run, on its own vault, and sends back what it printed. So every
//! command works the same either way, and any number of computers and
//! agents can share one vault through one server. Bodies worth packing go
//! as LZ4 or zstd (see `kb_server::codec`).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kb_core::{Actor, Vault};
use kb_server::api::{CliHandler, CliReply, CliRequest, Upload};
use kb_server::codec::{self, Accepts};

use crate::cli::{Cli, Command, CommentsCommand, NoteCommand};
use crate::output;
use crate::run::CliError;

/// Where an uploaded file stands in a command sent to a server.
const UPLOAD: &str = "kb-upload:";

/// A vault behind a server.
pub(crate) struct Client {
    pub(crate) url: String,
    token: Option<String>,
    actor: Actor,
    agent: ureq::Agent,
}

impl Client {
    pub(crate) fn new(url: &str, token: Option<String>, actor: Actor) -> Client {
        let agent = ureq::Agent::config_builder()
            .tls_config(kb_core::net::tls())
            .timeout_connect(Some(Duration::from_secs(10)))
            // Errors come back as JSON with a message; read them as answers.
            .http_status_as_error(false)
            .build()
            .new_agent();
        Client {
            url: url.trim_end_matches('/').to_string(),
            token,
            actor,
            agent,
        }
    }

    /// A command's answer as data. Recalled facts come this way, to be
    /// checked against the code on this computer and printed here, and so
    /// do history's answers, to show days in this computer's time zone.
    pub(crate) fn ask<T: serde::de::DeserializeOwned>(&self, command: Command) -> Result<T, CliError> {
        let reply = self.send(command, true, false, Vec::new())?;
        if !reply.stderr.is_empty() {
            output::warn(reply.stderr.trim_end());
        }
        match reply.code {
            0 => serde_json::from_slice(&reply.stdout).map_err(|e| self.failed(e)),
            code => Err(CliError::Exit(code)),
        }
    }

    pub(crate) fn send(
        &self,
        command: Command,
        json: bool,
        dry_run: bool,
        files: Vec<Upload>,
    ) -> Result<CliReply, CliError> {
        let request = CliRequest {
            command: serde_json::to_value(&command).map_err(|e| self.failed(e))?,
            actor: self.actor.to_string(),
            json,
            dry_run,
            files,
            extra: Default::default(),
        };
        self.post("/api/cli", &request)
    }

    /// Runs `cli`'s command on the server's vault, printing what it printed.
    pub(crate) fn run(&self, cli: &Cli) -> Result<(), CliError> {
        let mut command = cli.command.clone();
        let mut files = Vec::new();
        let out = prepare(&mut command, &mut files)?;
        let reply = self.send(command, cli.json, cli.dry_run, files)?;
        match out {
            Some(path) if reply.code == 0 => {
                std::fs::write(&path, &reply.stdout)
                    .map_err(|e| CliError::Attach(format!("couldn't write {}: {e}", path.display())))?;
                if cli.json {
                    output::json(&serde_json::json!({ "size": reply.stdout.len(), "out": path }));
                } else {
                    output::line(format_args!(
                        "Wrote {} bytes to {}.",
                        reply.stdout.len(),
                        path.display()
                    ));
                }
            }
            _ => output::bytes(&reply.stdout),
        }
        if !reply.stderr.is_empty() {
            output::warn(reply.stderr.trim_end());
        }
        match reply.code {
            0 => Ok(()),
            code => Err(CliError::Exit(code)),
        }
    }

    fn post<T: serde::de::DeserializeOwned>(&self, path: &str, body: &impl serde::Serialize) -> Result<T, CliError> {
        let body = serde_json::to_vec(body).map_err(|e| self.failed(e))?;
        let (encoding, body) = codec::pack(body, Accepts { zstd: true, lz4: true });
        let mut request = self
            .agent
            .post(format!("{}{path}", self.url))
            .header("Content-Type", "application/json")
            .header("Accept-Encoding", Accepts::HEADER);
        if let Some(encoding) = encoding {
            request = request.header("Content-Encoding", encoding);
        }
        if let Some(token) = &self.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        self.read(request.send(&body[..]).map_err(|e| self.unreachable(e))?)
    }

    fn read<T: serde::de::DeserializeOwned>(&self, response: ureq::http::Response<ureq::Body>) -> Result<T, CliError> {
        let status = response.status().as_u16();
        let encoding = response
            .headers()
            .get("content-encoding")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let mut packed = Vec::new();
        response
            .into_body()
            .into_reader()
            .read_to_end(&mut packed)
            .map_err(|e| self.failed(e))?;
        let body = codec::decode(encoding.as_deref(), &packed).map_err(|e| self.failed(e))?;
        if (200..300).contains(&status) {
            return serde_json::from_slice(&body).map_err(|e| {
                self.failed(format!(
                    "its answer didn't read as expected ({e}). Is it running the same kb version as this one?"
                ))
            });
        }
        let message = serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(str::to_string));
        Err(CliError::Remote(match (status, message) {
            (401, _) => format!(
                "{} wants its access token. Add it with `kb vaults add {} --token -`.",
                self.url, self.url
            ),
            (_, Some(message)) => message,
            (status, None) => format!("{} answered {status}.", self.url),
        }))
    }

    fn unreachable(&self, e: ureq::Error) -> CliError {
        CliError::Remote(format!(
            "couldn't reach the vault's server at {}: {e}. Is `kb serve` running there, and the SSH connection open?",
            self.url
        ))
    }

    fn failed(&self, e: impl std::fmt::Display) -> CliError {
        CliError::Remote(format!("talking to {} failed: {e}", self.url))
    }
}

/// Gets a command ready to send: reads stdin and local files here, since
/// the server can't, and returns where to write a file the command prints.
fn prepare(command: &mut Command, files: &mut Vec<Upload>) -> Result<Option<PathBuf>, CliError> {
    fn stdin_text(body: &mut String) -> Result<(), CliError> {
        if body == "-" {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text).map_err(CliError::Stdin)?;
            *body = text;
        }
        Ok(())
    }
    match command {
        Command::Note(NoteCommand::Append { body, .. } | NoteCommand::Write { body, .. })
        | Command::Comments(CommentsCommand::Add { body, .. } | CommentsCommand::Reply { body, .. }) => {
            stdin_text(body)?
        }
        Command::Attach { files: paths, name, .. } => {
            for path in paths.iter_mut() {
                let text = path.to_string_lossy();
                if kb_core::attachments::is_url(&text) {
                    continue;
                }
                let (data, own) = if text == "-" {
                    let mut data = Vec::new();
                    std::io::stdin().read_to_end(&mut data).map_err(CliError::Stdin)?;
                    (data, None)
                } else {
                    let data = std::fs::read(&*path)
                        .map_err(|e| CliError::Attach(format!("couldn't read {}: {e}", path.display())))?;
                    (data, path.file_name().map(|n| n.to_string_lossy().into_owned()))
                };
                let own = own.or_else(|| name.clone()).ok_or_else(|| {
                    CliError::Attach("a file from stdin needs a name. Add --name, such as --name fix.diff.".into())
                })?;
                *path = PathBuf::from(format!("{UPLOAD}{}", files.len()));
                files.push(Upload { name: own, data });
            }
        }
        Command::Attachments { name: Some(_), out, .. } => return Ok(out.take()),
        _ => {}
    }
    Ok(None)
}

/// The server's side: runs commands sent by kb on other computers.
pub(crate) fn handler() -> CliHandler {
    std::sync::Arc::new(|root: &Path, request: CliRequest| {
        let (result, caught) = output::catch(|| run_here(root, request.clone()));
        let code = match &result {
            Ok(()) => 0,
            Err(err) => err.exit_code(),
        };
        let mut stderr = String::from_utf8_lossy(&caught.stderr).into_owned();
        if let Err(err) = result {
            let (_, error) = output::catch(|| output::error(&err, request.json));
            stderr.push_str(&String::from_utf8_lossy(&error.stderr));
        }
        CliReply {
            code,
            stdout: caught.stdout,
            stderr,
        }
    })
}

fn run_here(root: &Path, request: CliRequest) -> Result<(), CliError> {
    let mut command: Command =
        serde_json::from_value(request.command).map_err(|e| CliError::Remote(format!("not a kb command: {e}")))?;
    let actor: Actor = request
        .actor
        .parse()
        .map_err(|_| CliError::Remote(format!("`{}` isn't someone kb can record changes as.", request.actor)))?;
    // Only commands on the vault itself: the rest are about the computer
    // they run on.
    if !crate::run::on_the_vault(&command) {
        return Err(CliError::Remote(
            "that command is about the computer it runs on, so run it there rather than through the vault's server."
                .into(),
        ));
    }
    // Files sent along go in a folder of their own, under their own names.
    let uploads = tempfile::tempdir().map_err(|e| CliError::Attach(format!("couldn't keep the files sent: {e}")))?;
    match &mut command {
        Command::Attach { files, .. } => {
            for path in files.iter_mut() {
                let text = path.to_string_lossy().into_owned();
                if kb_core::attachments::is_url(&text) {
                    continue;
                }
                // Never a file of the server's own: only ones sent along.
                let upload = text
                    .strip_prefix(UPLOAD)
                    .and_then(|i| i.parse::<usize>().ok())
                    .and_then(|i| request.files.get(i).map(|f| (i, f)))
                    .ok_or_else(|| CliError::Attach(format!("{text} wasn't sent with the command.")))?;
                let (i, file) = upload;
                let name = Path::new(&file.name)
                    .file_name()
                    .ok_or_else(|| CliError::Attach(format!("`{}` can't be a file's name.", file.name)))?;
                let dir = uploads.path().join(i.to_string());
                std::fs::create_dir_all(&dir).map_err(|e| CliError::Attach(e.to_string()))?;
                let dest = dir.join(name);
                std::fs::write(&dest, &file.data).map_err(|e| CliError::Attach(e.to_string()))?;
                *path = dest;
            }
        }
        Command::Attachments { out, .. } => *out = None,
        _ => {}
    }
    let settings = kb_core::global::settings_at(root);
    let memory = matches!(
        command,
        Command::Memory { .. } | Command::Remember(_) | Command::Recall(_)
    );
    if memory && !settings.memory {
        return Err(kb_core::Error::Refused(
            "memory is off for this vault on the computer that serves it. `kb memory on` there turns it on.".into(),
        )
        .into());
    }
    if matches!(command, Command::History(_)) && !settings.history {
        return Err(kb_core::Error::Refused(
            "history is off for this vault on the computer that serves it. `kb memory on history` there turns it on."
                .into(),
        )
        .into());
    }
    let mut vault = Vault::open(root, actor)?;
    vault.set_settings(settings);
    vault.set_dry_run(request.dry_run);
    crate::run::with_vault(&vault, &command, request.json)
}
