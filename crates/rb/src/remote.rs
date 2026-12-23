//! Remote mode: rb on another computer uses the reviews on your main one.
//!
//! The host runs `rb web`, which keeps the reviews. A remote computer
//! reaches it at a port its SSH connection forwards back to the host
//! (`ssh -R`), with the host's token. There, rb's review commands send
//! themselves to the host, which runs the very command its own rb would
//! have and sends back what it printed; `rb mcp` sends each tool call.
//! `rb submit` pushes the branch first and sends the repository, branch and
//! commit, and the host fetches that commit into a checkout of its own.
//!
//! The parts shared with kb (the token, the settings, the client, SSH and
//! releases) are in the host-link crate.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::{Args, Subcommand};
use host_link::protocol::{CliReply, CliRequest};
use host_link::ssh::{self as link, Ssh, quote};
use host_link::{Client, Remote, token};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::review::{self, Branch};
use crate::store::{Meta, Store};
use crate::{Cli, Command, ContextAction, Error, Io};

/// rb, as the shared remote code knows it.
pub const TOOL: host_link::Tool = host_link::Tool {
    name: "rb",
    server: "rb web",
    version: env!("CARGO_PKG_VERSION"),
    url_var: "RB_REMOTE",
    token_var: "RB_REMOTE_TOKEN",
    port: crate::web::DEFAULT_PORT,
};

impl From<host_link::Error> for Error {
    fn from(e: host_link::Error) -> Error {
        Error::new(e.0)
    }
}

#[derive(Subcommand, Debug)]
pub enum Action {
    /// Point this computer at a host: its address as this computer reaches
    /// it, such as 7420 or http://127.0.0.1:7420. Give the token from
    /// `rb remote token` on the host with --token -, which reads it from
    /// stdin.
    Set {
        url: String,
        #[arg(long, value_name = "TOKEN")]
        token: Option<String>,
    },
    /// Whether this computer uses a host, and whether it answers.
    Status,
    /// Stop using the host: rb here keeps its own reviews again.
    Off,
    /// On the host: print the token remote computers bring. --new makes
    /// another, and the old one stops working.
    Token {
        #[arg(long)]
        new: bool,
    },
}

/// `rb ssh HOST`.
#[derive(Args, Debug)]
pub struct SshArgs {
    /// The other computer, as you'd give it to ssh: a host, user@host or an
    /// alias from ~/.ssh/config.
    pub host: String,
    /// An rb command to run there, after `--` if it has options.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, value_name = "RB_ARGS")]
    pub command: Vec<String>,
    /// The port on the other computer that leads back to rb web here.
    #[arg(long, default_value_t = crate::web::DEFAULT_PORT)]
    pub remote_port: u16,
    /// rb web's port here. rb starts it in the background if it isn't
    /// running.
    #[arg(long, default_value_t = crate::web::DEFAULT_PORT)]
    pub port: u16,
    /// Use this rb binary there instead of the release that fits it.
    #[arg(long, value_name = "FILE")]
    pub binary: Option<PathBuf>,
    /// Options for ssh, such as `--ssh-option "-p 2222"`. Split on spaces.
    #[arg(long = "ssh-option", value_name = "OPTIONS", allow_hyphen_values = true)]
    pub ssh_options: Vec<String>,
    /// Set the other computer up and keep the connection open in the
    /// background with no shell, until `rb ssh HOST --stop`.
    #[arg(long, conflicts_with = "stop")]
    pub detach: bool,
    /// Close a connection that --detach opened.
    #[arg(long)]
    pub stop: bool,
}

fn home() -> Result<PathBuf, Error> {
    Ok(Store::open()?.home)
}

fn settings() -> Result<PathBuf, Error> {
    Ok(home()?.join("remote.json"))
}

pub(crate) fn token_file(home: &Path) -> PathBuf {
    home.join("remote-token")
}

/// The host this computer uses, if any.
pub fn client() -> Result<Option<Client>, Error> {
    if Remote::off_by_env(&TOOL) {
        return Ok(None);
    }
    Ok(Remote::find(&TOOL, &settings()?)?.map(|r| Client::new(TOOL, r)))
}

/// The commands that run on the host in remote mode: the ones about the
/// reviews rb keeps. Checking a pull request out, reviewing a repository
/// in place, rb web and setting rb up stay on this computer.
pub fn routed(command: &Command) -> bool {
    matches!(
        command,
        Command::Submit { .. }
            | Command::Link { .. }
            | Command::Status { .. }
            | Command::Clear { .. }
            | Command::Base { .. }
            | Command::Comment { .. }
            | Command::Findings { .. }
            | Command::Hunks { .. }
            | Command::Annotate { .. }
            | Command::Annotations { .. }
            | Command::Review { .. }
            | Command::Accept { .. }
            | Command::Dismiss { .. }
            | Command::Reply { .. }
            | Command::Context { .. }
            | Command::Comments { .. }
            | Command::Pull { .. }
            | Command::Ack { .. }
            | Command::Resolve { .. }
            | Command::Sessions { .. }
            | Command::Untag { .. }
            | Command::Ls { .. }
            | Command::Rm { .. }
            | Command::Tag { .. }
            | Command::Tags { .. }
            | Command::Kind { .. }
            | Command::Archive { .. }
            | Command::Close { .. }
            | Command::Post { .. }
            | Command::Stack { .. }
    )
}

/// Where a remote command runs: the repository and branch it's in, so the
/// host can find the review, and the folder inside it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Here {
    pub url: String,
    pub branch: String,
    /// The folder, from the repository's top.
    #[serde(default)]
    pub rel: String,
    /// The repository's top on the remote computer, which the host puts in
    /// place of its own checkout's folder in what it prints.
    #[serde(default)]
    pub root: String,
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The repository and branch `dir` is in.
pub fn here(dir: &Path) -> Option<Here> {
    let root = PathBuf::from(git(dir, &["rev-parse", "--show-toplevel"])?);
    let url = git(&root, &["remote", "get-url", "origin"])?;
    let branch = git(&root, &["branch", "--show-current"]).filter(|b| !b.is_empty())?;
    let full = crate::store::canonical(dir);
    let rel = full
        .strip_prefix(crate::store::canonical(&root))
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    Some(Here {
        url,
        branch,
        rel,
        root: root.to_string_lossy().into_owned(),
    })
}

/// Pushes the branch `dir` is on to origin and says what the host fetches:
/// what `rb submit` from a remote computer sends.
pub fn push(dir: &Path, base: Option<&str>, err: &mut dyn Write) -> Result<Branch, Error> {
    let root = git(dir, &["rev-parse", "--show-toplevel"])
        .ok_or_else(|| Error::new(format!("{} isn't in a git repository.", dir.display())))?;
    let root = PathBuf::from(root);
    let branch = git(&root, &["branch", "--show-current"])
        .filter(|b| !b.is_empty())
        .ok_or_else(|| Error::new("Check a branch out first: the host reviews a branch, and HEAD is on none."))?;
    let url = git(&root, &["remote", "get-url", "origin"]).ok_or_else(|| {
        Error::new(
            "rb submit on a remote computer pushes to origin for the host to fetch, and this repository has no origin.",
        )
    })?;
    let sha = git(&root, &["rev-parse", "HEAD"]).ok_or_else(|| Error::new("This branch has no commits yet."))?;
    if git(&root, &["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty()) {
        let _ = writeln!(
            err,
            "rb: changes you haven't committed stay here; the host shows what's committed."
        );
    }
    let _ = writeln!(err, "rb: pushing {branch} to origin");
    let pushed = std::process::Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["push", "--quiet", "origin"])
        .arg(format!("HEAD:refs/heads/{branch}"))
        .status()
        .map_err(|e| Error::new(format!("Couldn't run git: {e}")))?;
    if !pushed.success() {
        return Err(Error::new(format!(
            "git couldn't push {branch} to origin, so the host can't fetch it. Push it yourself, then submit again."
        )));
    }
    let base = base
        .map(|b| b.trim().trim_start_matches("origin/").to_string())
        .filter(|b| !b.is_empty());
    Ok(Branch { url, branch, sha, base })
}

/// Who a command on this computer is from, as `rb` would say here: the
/// host would otherwise use its own git name.
fn author_here(dir: &Path) -> Option<String> {
    std::env::var("GIT_AUTHOR_NAME")
        .ok()
        .or_else(|| git(dir, &["config", "user.name"]))
        .or_else(|| std::env::var("USER").ok())
        .or_else(|| std::env::var("USERNAME").ok())
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
}

/// Runs a review command on the host and prints what it printed.
pub fn run(client: &Client, cli: &Cli, meta: Option<Meta>) -> Result<(), Error> {
    let cwd = std::env::current_dir().map_err(|e| Error::new(e.to_string()))?;
    let mut argv: Vec<String> = std::env::args().skip(1).collect();
    let dir = match &cli.command {
        Command::Submit { path: Some(p), .. } | Command::Status { path: Some(p), .. } => cwd.join(p),
        _ => cwd.clone(),
    };
    // Their name here, not the host's.
    let unnamed = match &cli.command {
        Command::Submit { author, .. }
        | Command::Comment { author, .. }
        | Command::Reply { author, .. }
        | Command::Resolve { author, .. } => author.is_none(),
        Command::Context {
            action: Some(ContextAction::Add { author, .. }),
            ..
        } => author.is_none(),
        _ => false,
    };
    if unnamed && let Some(name) = author_here(&dir) {
        argv.extend(["--as".to_string(), name]);
    }
    // What `-` reads.
    let dash = |words: &[String]| words.len() == 1 && words[0] == "-";
    let reads = match &cli.command {
        Command::Comment { text, .. } | Command::Reply { text, .. } => dash(text),
        Command::Findings { file, .. } => file.as_deref().is_none_or(|f| f == std::path::Path::new("-")),
        Command::Submit { body: Some(b), .. } => b == "-",
        Command::Resolve { reason: Some(r), .. } => r == "-",
        Command::Context {
            action: Some(ContextAction::Add { text: Some(t), .. }),
            ..
        } => t == "-",
        _ => false,
    };
    let mut extra = serde_json::Map::new();
    if reads {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|e| Error::new(format!("Couldn't read stdin: {e}")))?;
        extra.insert("stdin".into(), json!(text));
    }
    // A findings file is on this computer, so its text goes along.
    if let Command::Findings { file: Some(path), .. } = &cli.command
        && path != std::path::Path::new("-")
    {
        let text =
            std::fs::read_to_string(path).map_err(|e| Error::new(format!("Couldn't read {}: {e}", path.display())))?;
        extra.insert("stdin".into(), json!(text));
    }
    if let Command::Submit { base, .. } = &cli.command {
        let branch = push(&dir, base.as_deref(), &mut std::io::stderr())?;
        extra.insert("branch".into(), json!(branch));
    }
    if let Some(here) = here(&dir) {
        extra.insert("here".into(), json!(here));
    }
    if let Some(meta) = &meta {
        extra.insert("meta".into(), json!(meta));
    }
    let request = CliRequest {
        command: json!(argv),
        actor: String::new(),
        json: cli.json,
        dry_run: false,
        files: Vec::new(),
        extra,
    };
    let reply: CliReply = client.post("/api/remote/cli", &request)?;
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(&reply.stdout);
    let _ = stdout.flush();
    if reply.code == 0 {
        eprint!("{}", reply.stderr);
        return Ok(());
    }
    let message = reply.stderr.trim();
    Err(Error::new(message.strip_prefix("rb: ").unwrap_or(message)))
}

/// Stands for the folder when the remote computer's branch isn't on the
/// host, so the command's own message can be put in plain words.
const NOWHERE: &str = "/rb-remote/branch-not-on-host";

/// On the host: runs a remote computer's command.
pub fn answer_cli(request: CliRequest) -> CliReply {
    let fail = |message: String| CliReply {
        code: 1,
        stdout: Vec::new(),
        stderr: format!("rb: {message}\n"),
    };
    let argv: Vec<String> = match serde_json::from_value(request.command) {
        Ok(argv) => argv,
        Err(e) => return fail(format!("The command didn't read as a list of words: {e}")),
    };
    let cli = match <Cli as clap::Parser>::try_parse_from(std::iter::once("rb".to_string()).chain(argv)) {
        Ok(cli) => cli,
        Err(e) => {
            return CliReply {
                code: 2,
                stdout: Vec::new(),
                stderr: e.render().to_string(),
            };
        }
    };
    if !routed(&cli.command) {
        return fail("rb on the host runs only review commands for a remote computer.".into());
    }
    let extra = request.extra;
    let meta: Option<Meta> = extra.get("meta").and_then(|m| serde_json::from_value(m.clone()).ok());
    let stdin = extra.get("stdin").and_then(Value::as_str).map(str::to_string);
    let hint: Option<Here> = extra.get("here").and_then(|h| serde_json::from_value(h.clone()).ok());
    let branch: Option<Branch> = extra.get("branch").and_then(|b| serde_json::from_value(b.clone()).ok());
    if matches!(cli.command, Command::Submit { .. }) && branch.is_none() {
        return fail(format!(
            "Submitting from a remote computer needs rb {} there too.",
            TOOL.version
        ));
    }
    let (here, swap) = place(hint.as_ref());
    let mut out = Vec::new();
    let mut err = Vec::new();
    let result = crate::exec(
        cli.command,
        cli.json,
        meta,
        Io {
            out: &mut out,
            err: &mut err,
            here,
            stdin,
            branch,
        },
    );
    let mut stderr = String::from_utf8_lossy(&err).into_owned();
    let code = match result {
        Ok(()) => 0,
        Err(e) => {
            let message = e.to_string();
            let message = match &hint {
                Some(h) if message.contains(NOWHERE) => format!(
                    "{} isn't on the host yet. `rb submit` sends it; or name a review with --in, from `rb ls`.",
                    h.branch
                ),
                None if message.contains(NOWHERE) => {
                    "This folder isn't on a branch of a repository with an origin, so the host can't tell which review it is. Name one with --in, from `rb ls`.".into()
                }
                _ => message,
            };
            stderr.push_str(&format!("rb: {message}\n"));
            1
        }
    };
    let stdout = match swap {
        Some((host, there)) => String::from_utf8_lossy(&out).replace(&host, &there).into_bytes(),
        None => out,
    };
    CliReply { code, stdout, stderr }
}

/// The folder on the host a remote command runs in, and the host's
/// checkout folder with the remote computer's to put in its place.
fn place(hint: Option<&Here>) -> (PathBuf, Option<(String, String)>) {
    let Some(hint) = hint else {
        return (PathBuf::from(NOWHERE), None);
    };
    let found = Store::open().ok().and_then(|store| {
        let state = store.load().ok()?;
        let name = review::branch_name(&hint.url, &hint.branch);
        state.reviews.into_iter().find(|r| r.name == name)
    });
    let Some(review) = found else {
        return (PathBuf::from(NOWHERE), None);
    };
    let rel = Path::new(&hint.rel);
    let safe = rel.components().all(|c| matches!(c, std::path::Component::Normal(_)));
    let here = if safe {
        review.path.join(rel)
    } else {
        review.path.clone()
    };
    let swap = (!hint.root.is_empty()).then(|| (review.path.to_string_lossy().into_owned(), hint.root.clone()));
    (here, swap)
}

/// A remote computer's MCP tool call.
#[derive(Debug, Serialize, Deserialize)]
pub struct ToolCall {
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub here: Option<Here>,
}

/// On the host: runs a remote computer's MCP tool and answers as MCP
/// would.
pub fn answer_tool(call: ToolCall) -> Value {
    if call.name == "review_local" {
        return crate::mcp::answer(Err(Error::new(
            "review_local reviews a folder on the host. From a remote computer, use submit_pull_request: it pushes the branch and the host reviews it.",
        )));
    }
    let (_, swap) = place(call.here.as_ref());
    let answer = crate::mcp::answer(crate::mcp::run_tool_as(&call.name, &call.arguments, call.author));
    match swap {
        Some((host, there)) => {
            let text = serde_json::to_string(&answer).unwrap_or_default();
            let host = json!(host).to_string();
            let there = json!(there).to_string();
            // Inside JSON strings, without their quotes.
            let host = &host[1..host.len() - 1];
            let there = &there[1..there.len() - 1];
            serde_json::from_str(&text.replace(host, there)).unwrap_or(answer)
        }
        None => answer,
    }
}

/// `rb mcp` on a remote computer: rb's tools, run on the host.
pub fn mcp(client: Client) -> Result<(), Error> {
    let cwd = std::env::current_dir().ok();
    let call = move |params: &Value| -> Value {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let mut arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
        if !arguments.is_object() {
            arguments = json!({});
        }
        let mut here_dir = cwd.clone();
        if name == "submit_pull_request" {
            let Some(path) = arguments.get("path").and_then(Value::as_str).map(PathBuf::from) else {
                return crate::mcp::answer(Err(Error::new("Give path: a folder in the repository.")));
            };
            let base = arguments.get("base").and_then(Value::as_str).map(str::to_string);
            let mut quiet = Vec::new();
            match push(&path, base.as_deref(), &mut quiet) {
                Ok(branch) => arguments["branch"] = json!(branch),
                Err(e) => return crate::mcp::answer(Err(e)),
            }
            here_dir = Some(path);
        }
        let call = ToolCall {
            name,
            arguments,
            author: Some(crate::mcp::author()),
            here: here_dir.as_deref().and_then(here),
        };
        client
            .post::<Value>("/api/remote/mcp", &call)
            .unwrap_or_else(|e| crate::mcp::answer(Err(e.into())))
    };
    crate::mcp::serve_with(&call)
}

/// `rb remote ...`.
pub fn command(action: Option<&Action>, json: bool) -> Result<(), Error> {
    let file = settings()?;
    match action.unwrap_or(&Action::Status) {
        Action::Set { url, token } => {
            let token = match token.as_deref() {
                Some("-") => {
                    let mut text = String::new();
                    std::io::stdin()
                        .read_to_string(&mut text)
                        .map_err(|e| Error::new(format!("Couldn't read the token from stdin: {e}")))?;
                    Some(text)
                }
                other => other.map(str::to_string),
            };
            let remote = Remote::new(url, token)?;
            remote.save(&file)?;
            let client = Client::new(TOOL, remote.clone());
            let answer: Result<Value, _> = client.get("/api/remote/ping");
            if json {
                println!(
                    "{}",
                    crate::pretty(&json!({ "url": remote.url, "reachable": answer.is_ok() }))
                );
                return Ok(());
            }
            match answer {
                Ok(_) => println!(
                    "rb here now uses the reviews on the host at {}. `rb remote off` stops that.",
                    remote.url
                ),
                Err(e) => println!(
                    "rb here now uses the host at {}, which didn't answer yet: {e}",
                    remote.url
                ),
            }
        }
        Action::Status => {
            if Remote::off_by_env(&TOOL) {
                println!("{} turns remote mode off in this shell.", TOOL.url_var);
                return Ok(());
            }
            let Some(client) = client()? else {
                if json {
                    println!("{}", crate::pretty(&json!({ "url": null })));
                } else {
                    println!(
                        "rb here keeps its own reviews. `rb remote set URL --token -` points it at a host; `rb ssh THIS-COMPUTER` on the host does it all."
                    );
                }
                return Ok(());
            };
            let answer: Result<Value, _> = client.get("/api/remote/ping");
            if json {
                println!(
                    "{}",
                    crate::pretty(&json!({
                        "url": client.remote.url,
                        "reachable": answer.is_ok(),
                        "host": answer.as_ref().ok(),
                        "error": answer.as_ref().err().map(|e| e.to_string()),
                    }))
                );
                return Ok(());
            }
            let host = answer?;
            println!(
                "rb here uses the reviews on the host at {}: rb {}, {} reviews.",
                client.remote.url,
                host["version"].as_str().unwrap_or("?"),
                host["reviews"]
            );
        }
        Action::Off => {
            let was = Remote::forget(&file)?;
            if json {
                println!("{}", crate::pretty(&json!({ "off": was })));
            } else if was {
                println!("rb here keeps its own reviews again.");
            } else {
                println!("rb here wasn't using a host.");
            }
        }
        Action::Token { new } => {
            let file = token_file(&home()?);
            if *new {
                host_link::write_private(&file, format!("{}\n", token::make()?).as_bytes())?;
            }
            let token = token::ensure(&file)?;
            if json {
                println!("{}", crate::pretty(&json!({ "token": token })));
            } else {
                println!("{token}");
            }
        }
    }
    Ok(())
}

/// `rb ssh HOST`: rb on another computer, using this one's reviews.
pub fn ssh(args: &SshArgs, json: bool) -> Result<(), Error> {
    let say = |text: String| {
        if !json {
            eprintln!("rb: {text}");
        }
    };
    let home = home()?;
    let ssh = Ssh::new(&TOOL, &args.host, &args.ssh_options)?;
    let control = link::control_path(&home.join("ssh"), &args.host)?;
    if args.stop {
        ssh.stop(&control);
        say(format!("Closed the connection to {}.", args.host));
        return Ok(());
    }
    // rb there.
    let cache = home.join("releases");
    link::install(&TOOL, &ssh, args.binary.as_deref(), Some(&cache), &|t| say(t))?;
    // rb web here, and its token there.
    start_web(args.port)?;
    let token = token::ensure(&token_file(&home))?;
    let url = format!("http://127.0.0.1:{}", args.remote_port);
    ssh.run(
        &format!(
            "\"$HOME/{}\" remote set {} --token - >/dev/null",
            link::remote_path(&TOOL),
            quote(&url)
        ),
        Some(token.as_bytes()),
    )?;
    say(format!("rb on {} now uses the reviews here, through {url}.", args.host));
    // The connection.
    let alive = ssh.alive(&control);
    if args.detach {
        if alive {
            say(format!("Already connected to {} in the background.", args.host));
        } else {
            ssh.detach(&control, args.remote_port, args.port)?;
            say(format!(
                "Connected to {} in the background, until `rb ssh {} --stop`.",
                args.host, args.host
            ));
        }
        if json {
            println!(
                "{}",
                crate::pretty(&json!({ "host": args.host, "url": url, "detached": true }))
            );
        }
        return Ok(());
    }
    let mut command = ssh.command();
    if alive {
        command.arg("-S").arg(&control);
    } else {
        command.arg("-R").arg(link::forward(args.remote_port, args.port));
    }
    let script = if args.command.is_empty() {
        command.arg("-t");
        say("It works while this shell is open.".into());
        "PATH=\"$HOME/.local/bin:$PATH\"; export PATH; exec \"${SHELL:-sh}\" -l".to_string()
    } else {
        let mut words = vec![format!("\"$HOME/{}\"", link::remote_path(&TOOL))];
        if json {
            words.push("--json".into());
        }
        words.extend(args.command.iter().map(|w| quote(w)));
        words.join(" ")
    };
    let status = command
        .arg(&args.host)
        .arg(script)
        .status()
        .map_err(|e| Error::new(format!("Couldn't run ssh: {e}. Is OpenSSH installed?")))?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::new(format!("rb on {} stopped with {status}.", args.host)))
    }
}

/// Starts rb web on `port` in the background, unless it's running.
fn start_web(port: u16) -> Result<(), Error> {
    if crate::web::serving(port) {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| Error::new(format!("Couldn't find this rb: {e}")))?;
    let mut command = std::process::Command::new(exe);
    command
        .args(["web", "--no-open", "--port", &port.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own session, so it outlives this command and its terminal.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    command
        .spawn()
        .map_err(|e| Error::new(format!("Couldn't start rb web: {e}")))?;
    for _ in 0..50 {
        if crate::web::serving(port) {
            eprintln!("rb: started rb web on port {port}, in the background.");
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(Error::new(format!(
        "rb web didn't start on port {port}. Start it yourself with `rb web --no-open`, then run this again."
    )))
}

/// On the host: whether a request carries the host's token.
pub fn allowed(home: &Path, authorization: Option<&str>) -> bool {
    let Some(given) = token::bearer(authorization) else {
        return false;
    };
    let Some(token) = token::read(&token_file(home)) else {
        return false;
    };
    token::same(given, &token)
}
