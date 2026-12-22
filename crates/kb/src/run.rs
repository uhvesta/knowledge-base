//! Runs one command against a vault.

use std::io::Read;

use kb_core::compact;
use kb_core::global::{self, Global, KnownVault, Location};
use kb_core::{
    Actor, Change, Commit, Error, Filter, Graph, Handoff, NewNote, Place, Placement, Thread, ThreadState, TreeNode,
    Vault,
};
use serde_json::{Value, json};

use crate::cli::{
    Cli, Command, CommentsCommand, HandoffArgs, HookCommand, InstallSkillsArgs, MemoryCommand, MetaCommand, NewArgs,
    NoteCommand, PluginState, SkillCommand, StatusCommand, TagCommand, TodoCommand, VaultsCommand,
};
use crate::output;
use crate::skills::{self, SkillError, Step};

/// Why a command failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CliError {
    #[error(transparent)]
    Vault(#[from] Error),

    #[error("couldn't read the body from stdin: {0}")]
    Stdin(#[source] std::io::Error),

    #[error("`{0}` isn't a field. Write fields as key=value, such as repo=kb.")]
    BadField(String),

    #[error(transparent)]
    Skill(#[from] SkillError),

    #[error(
        "there's no skill called `{0}`. The skills are kb, kb-push, kb-pull, kb-design-review, kb-comments, kb-capture, kb-goal, kb-child, kb-handoff and kb-compact."
    )]
    NoSkill(String),

    #[error(transparent)]
    Serve(#[from] crate::serve::ServeError),

    #[error("couldn't find the current folder: {0}")]
    CurrentDir(#[source] std::io::Error),

    #[error("{0}")]
    Attach(String),

    /// A vault's server, or getting to it, failed.
    #[error("{0}")]
    Remote(String),

    #[error(transparent)]
    Ssh(#[from] crate::ssh::SshError),

    /// Memory has much the same fact, so nothing was saved.
    #[error("{}", crate::memory::close_message(.0))]
    Close(Box<kb_core::memory::Fact>),

    /// Another computer ran the command and printed why it failed; exit
    /// with its code and print nothing more.
    #[error("exit {0}")]
    Exit(u8),
}

impl CliError {
    pub(crate) fn exit_code(&self) -> u8 {
        match self {
            CliError::Exit(code) => *code,
            CliError::Vault(Error::UnknownVault { .. }) => 2,
            CliError::Vault(Error::NotFound { .. } | Error::NotAVault { .. })
            | CliError::Skill(SkillError::NoAgents { .. })
            | CliError::NoSkill(_) => 2,
            CliError::Vault(Error::Ambiguous { .. }) | CliError::Close(_) => 3,
            CliError::Vault(
                Error::Invalid(_) | Error::AlreadyAVault { .. } | Error::Parse { .. } | Error::BadStatus { .. },
            )
            | CliError::BadField(_)
            | CliError::Serve(crate::serve::ServeError::BadHost(_)) => 4,
            CliError::Vault(Error::Refused(_)) | CliError::Serve(crate::serve::ServeError::Running { .. }) => 5,
            _ => 1,
        }
    }

    pub(crate) fn code(&self) -> &'static str {
        match self {
            CliError::Vault(Error::NotAVault { .. }) => "not_a_vault",
            CliError::Vault(Error::UnknownVault { .. }) => "unknown_vault",
            CliError::Vault(Error::NotFound { .. }) => "not_found",
            CliError::Vault(Error::Ambiguous { .. }) => "ambiguous",
            CliError::Vault(Error::Refused(_)) | CliError::Serve(crate::serve::ServeError::Running { .. }) => "refused",
            CliError::Close(_) => "close",
            _ if self.exit_code() == 4 => "invalid",
            _ => "failed",
        }
    }

    pub(crate) fn candidates(&self) -> Vec<String> {
        match self {
            CliError::Vault(Error::Ambiguous { candidates, .. }) => candidates.clone(),
            CliError::Close(fact) => vec![fact.id.clone()],
            _ => Vec::new(),
        }
    }
}

/// The name of this machine, as recorded in `cli:<machine>`.
pub(crate) fn machine() -> String {
    let name = ["HOSTNAME", "COMPUTERNAME"]
        .iter()
        .find_map(|key| std::env::var(key).ok())
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .unwrap_or_default();
    let name: String = name
        .trim()
        .split('.')
        .next()
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_whitespace() { '-' } else { c })
        .collect();
    if name.is_empty() { "local".into() } else { name }
}

pub(crate) fn actor(agent: Option<&str>) -> Actor {
    let machine = machine();
    match agent.map(str::trim).filter(|a| !a.is_empty()) {
        Some(name) => Actor::Agent {
            name: name.into(),
            machine,
        },
        None => Actor::Cli { machine },
    }
}

/// The vault a command works on: a folder here, or a server.
pub(crate) enum Target {
    Folder(Vault),
    Http(crate::remote::Client),
}

/// Where `--vault` (or `KB_VAULT`) points, or with neither, the vault
/// around the current folder, else the default vault.
pub(crate) fn locate(cli: &Cli, global: Option<&Global>) -> Result<Location, CliError> {
    let named = cli.vault.as_deref().map(str::trim).filter(|v| !v.is_empty());
    let known = |name: &str| -> Result<Option<KnownVault>, CliError> {
        Ok(match global {
            Some(global) => global.find(name)?,
            None => None,
        })
    };
    Ok(match named {
        Some(url) if global::is_url(url) => {
            let token = std::env::var("KB_TOKEN").ok().filter(|t| !t.is_empty());
            match known(url)? {
                Some(KnownVault {
                    location: Location::Http { url, token: kept },
                    ..
                }) => Location::Http {
                    url,
                    token: token.or(kept),
                },
                _ => Location::Http {
                    url: url.trim_end_matches('/').to_string(),
                    token,
                },
            }
        }
        // A folder that's there wins over a vault's name.
        Some(path) if std::path::Path::new(path).is_dir() => Location::Folder { root: path.into() },
        Some(name) => match global {
            Some(global) => global.get(name)?.location,
            None => Location::Folder { root: name.into() },
        },
        None => {
            let here = std::env::current_dir().map_err(CliError::CurrentDir)?;
            match kb_core::find_root(&here) {
                Some(root) => Location::Folder { root },
                None => match global.map(Global::chosen_default).transpose()?.flatten() {
                    Some(vault) => vault.location,
                    None => {
                        return Err(Error::NotAVault { path: here }.into());
                    }
                },
            }
        }
    })
}

pub(crate) fn open(cli: &Cli, actor: Actor) -> Result<Target, CliError> {
    let global = Global::open().ok();
    open_at(locate(cli, global.as_ref())?, global.as_ref(), cli.dry_run, actor)
}

/// Opens a vault that's been found.
pub(crate) fn open_at(
    location: Location,
    global: Option<&Global>,
    dry_run: bool,
    actor: Actor,
) -> Result<Target, CliError> {
    match location {
        Location::Folder { root } => {
            let mut vault = Vault::open(&root, actor)?;
            vault.set_dry_run(dry_run);
            if let Some(global) = global {
                // Best effort: a store that can't be written only means the
                // vault isn't listed.
                let _ = global.add(vault.root(), None);
                vault.set_settings(global.settings().unwrap_or_default());
            }
            Ok(Target::Folder(vault))
        }
        Location::Http { url, token } => {
            if let Some(global) = global {
                let _ = global.add_http(&url, None, None);
            }
            Ok(Target::Http(crate::remote::Client::new(&url, token, actor)))
        }
    }
}

/// The vault as a folder here, for commands a server can't run.
pub(crate) fn open_folder(cli: &Cli, actor: Actor, what: &str) -> Result<Vault, CliError> {
    match open(cli, actor)? {
        Target::Folder(vault) => Ok(vault),
        Target::Http(client) => Err(CliError::Remote(format!(
            "{what} works on a vault in a folder on this computer, and this one is at {}. Run it on that computer.",
            client.url
        ))),
    }
}

/// `-` reads from stdin; anything else is the text itself.
pub(crate) fn text(arg: &str) -> Result<String, CliError> {
    if arg != "-" {
        return Ok(arg.to_string());
    }
    let mut buf = String::new();
    std::io::stdin().read_to_string(&mut buf).map_err(CliError::Stdin)?;
    Ok(buf)
}

fn fields(pairs: &[String]) -> Result<Vec<(String, String)>, CliError> {
    pairs
        .iter()
        .map(|pair| match pair.split_once('=') {
            Some((k, v)) if !k.trim().is_empty() => Ok((k.trim().to_string(), v.to_string())),
            _ => Err(CliError::BadField(pair.clone())),
        })
        .collect()
}

pub(crate) fn run(cli: Cli) -> Result<(), CliError> {
    let actor = actor(cli.agent.as_deref());
    let json = cli.json;
    match &cli.command {
        Command::Init { path } => {
            if path.is_none() && cli.vault.as_deref().is_some_and(global::is_url) {
                return Err(CliError::Remote(
                    "a server's vault is made on its own computer: run `kb init` there.".into(),
                ));
            }
            let root = match path.clone().or_else(|| cli.vault.clone().map(Into::into)) {
                Some(path) => path,
                None => std::env::current_dir().map_err(CliError::CurrentDir)?,
            };
            std::fs::create_dir_all(&root).map_err(|source| Error::Io {
                path: root.clone(),
                source,
            })?;
            let vault = Vault::init(&root, actor)?;
            if let Ok(global) = Global::open() {
                let _ = global.add(vault.root(), None);
            }
            if json {
                output::json(&json!({ "vault": vault.root() }));
            } else {
                output::line(format_args!("Made {} a vault.", vault.root().display()));
            }
        }
        Command::Whoami => {
            let global = Global::open().ok();
            let location = locate(&cli, global.as_ref()).ok();
            let name = location
                .as_ref()
                .and_then(|l| global.as_ref()?.find(&l.to_string()).ok().flatten())
                .map(|v| v.name);
            if json {
                output::json(&json!({
                    "actor": actor.to_string(),
                    "agent": cli.agent,
                    "machine": machine(),
                    "vault": location.as_ref().map(|l| l.to_string()),
                    "vault_name": name,
                    "provider": location.as_ref().map(|l| match l {
                        Location::Folder { .. } => "folder",
                        Location::Http { .. } => "http",
                    }),
                }));
            } else {
                output::line(&actor);
                match (location, name) {
                    (Some(location), Some(name)) => output::line(format_args!("vault: {name} ({location})")),
                    (Some(location), None) => output::line(format_args!("vault: {location}")),
                    (None, _) => output::line("vault: none here, and no default (`kb vaults` lists them)"),
                }
            }
        }
        Command::Hook(hook) => {
            let mut input = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut input).map_err(CliError::Stdin)?;
            // `kb plugin off` stops the hook at once, even in sessions that
            // loaded the plugin before.
            if !global::settings().plugin {
                return Ok(());
            }
            if matches!(hook, HookCommand::Prompt) {
                if let Some(said) = crate::history::speak(&cli, &input) {
                    output::line(said);
                }
                return Ok(());
            }
            let ended = matches!(hook, HookCommand::End);
            let decision = if ended { None } else { crate::hook::stop(&input) };
            let lesson = crate::history::hook(&cli, &input, ended);
            // One thing at a time: the lesson can wait for the next stop.
            if let Some(decision) = decision.or_else(|| crate::lesson::ask(lesson?)) {
                output::line(decision);
            }
        }
        Command::Skill(command) => skill(command, cli.dry_run, json)?,
        Command::InstallSkills(args) => install_skills(args, cli.dry_run, json)?,
        Command::Serve(serve) => {
            let vault = open_folder(&cli, actor, "kb serve")?;
            crate::serve::command(vault.root(), serve, json)?;
        }
        Command::Mcp => crate::mcp::command(&cli)?,
        Command::Vaults { command } => vaults(command.as_ref().unwrap_or(&VaultsCommand::Ls), json)?,
        Command::Config { key, value } => config(key.as_deref(), value.as_deref(), json)?,
        Command::Plugin { state } => plugin(*state, cli.dry_run, json)?,
        Command::Ssh(args) => crate::ssh::command(&cli, args)?,
        Command::Memory { command: None } => {
            // How many facts there are, when there's a vault here to look in.
            let facts = match open(&cli, actor) {
                Ok(Target::Folder(vault)) => vault.facts().ok().map(|f| f.len()),
                _ => None,
            };
            crate::memory::switch(None, facts, cli.dry_run, json)?;
        }
        Command::Memory {
            command: Some(MemoryCommand::On { layer }),
        } => crate::memory::switch(Some((*layer, true)), None, cli.dry_run, json)?,
        Command::Memory {
            command: Some(MemoryCommand::Off { layer }),
        } => crate::memory::switch(Some((*layer, false)), None, cli.dry_run, json)?,
        Command::History(_) => crate::history::command(&cli)?,
        Command::Recall(_) | Command::Remember(_) | Command::Memory { .. } => {
            let mut cli = cli;
            crate::memory::fill(&mut cli.command)?;
            let target = open(&cli, crate::memory::actor(&cli))?;
            match (&cli.command, &target) {
                (Command::Recall(args), Target::Folder(vault)) => {
                    crate::memory::show(&vault.recall(&crate::memory::query(args))?, json)?;
                }
                (Command::Recall(_), Target::Http(client)) => {
                    crate::memory::show(&client.ask::<Vec<_>>(cli.command.clone())?, json)?;
                }
                (command, Target::Folder(vault)) => with_vault(vault, command, json)?,
                (_, Target::Http(client)) => client.run(&cli)?,
            }
        }
        command => match open(&cli, actor)? {
            Target::Folder(vault) => with_vault(&vault, command, json)?,
            Target::Http(client) => client.run(&cli)?,
        },
    }
    Ok(())
}

/// Whether `command` works on a vault, rather than on this computer.
pub(crate) fn on_the_vault(command: &Command) -> bool {
    !matches!(
        command,
        Command::Init { .. }
            | Command::Whoami
            | Command::Skill(_)
            | Command::InstallSkills(_)
            | Command::Serve(_)
            | Command::Mcp
            | Command::Hook(_)
            | Command::Vaults { .. }
            | Command::Config { .. }
            | Command::Plugin { .. }
            | Command::Memory {
                command: None | Some(MemoryCommand::On { .. } | MemoryCommand::Off { .. })
            }
            | Command::Ssh(_)
    )
}

/// Runs a command on `vault`, then says on stderr which files it left out
/// because they can't be read as notes. Stdout holds only the answer.
pub(crate) fn with_vault(vault: &Vault, command: &Command, json: bool) -> Result<(), CliError> {
    on_vault(vault, command, json)?;
    for note in vault.unreadable() {
        output::warn(format_args!("kb: left out {}: {}", note.path, note.problem));
    }
    Ok(())
}

fn on_vault(vault: &Vault, command: &Command, json: bool) -> Result<(), CliError> {
    match command {
        command if !on_the_vault(command) => {
            return Err(CliError::Remote(
                "that command is about this computer, not a vault.".into(),
            ));
        }
        Command::New(args) => change(vault.create(new_note(args)?)?, json, "Created"),
        Command::Show { note, at } => show(vault, note, at.as_deref(), json)?,
        Command::Ls { status, kind, tag, due } => {
            let mut notes = vault.list(&Filter {
                status: *status,
                kind: kind.clone(),
                tag: tag.clone(),
            })?;
            if *due {
                notes.retain(|n| n.due.is_some());
                notes.sort_by_key(|n| n.due);
            }
            if json {
                output::json(&notes);
            } else {
                let today = kb_core::clock::zoned_now().date();
                for note in &notes {
                    match note.due {
                        Some(when) => output::line(format_args!(
                            "{:<8} {}  ({})  {}",
                            note.status,
                            note.title,
                            note.path,
                            kb_core::due::describe(when, today).to_lowercase()
                        )),
                        None => output::line(format_args!("{:<8} {}  ({})", note.status, note.title, note.path)),
                    }
                }
            }
        }
        Command::Due { note, date, clear } => {
            let today = kb_core::clock::zoned_now().date();
            if *clear {
                change(vault.set_due(note, None)?, json, "Cleared the due date of")
            } else if let Some(date) = date {
                let when = kb_core::due::parse(date, today).map_err(Error::Invalid)?;
                change(vault.set_due(note, Some(when))?, json, "Updated")
            } else {
                let stored = vault.resolve(note)?;
                let due = stored.note.due();
                if json {
                    output::json(&json!({ "note": stored.summary.title, "due": due }));
                } else {
                    match due {
                        Some(when) => output::line(format_args!(
                            "{}: {} ({when})",
                            stored.summary.title,
                            kb_core::due::describe(when, today)
                        )),
                        None => output::line(format_args!("{} has no due date.", stored.summary.title)),
                    }
                }
            }
        }
        Command::Find { words } => {
            let hits = vault.search(&words.join(" "))?;
            if json {
                output::json(&hits);
            } else {
                for hit in &hits {
                    output::line(format_args!("{}  ({})", hit.note.title, hit.note.path));
                    if let Some(snippet) = &hit.snippet {
                        output::line(format_args!("    {snippet}"));
                    }
                }
            }
        }
        Command::Note(NoteCommand::Append { note, section, body }) => {
            change(vault.append(note, section, &text(body)?)?, json, "Updated")
        }
        Command::Note(NoteCommand::Write { note, body }) => change(vault.write(note, &text(body)?)?, json, "Updated"),
        Command::Status(StatusCommand::Set { note, status, reason }) => {
            change(vault.set_status(note, *status, reason.as_deref())?, json, "Updated")
        }
        Command::MoveLinks => {
            let (moved, commit) = vault.move_links_to_body()?;
            if json {
                output::json(&json!({ "moved": moved, "commit": commit }));
            } else if moved == 0 {
                output::line("No links to move: every note keeps its links in its text.");
            } else {
                output::line(format_args!("Moved {moved} links into the notes' text."));
            }
        }
        Command::Archive { note } => change(vault.archive(note)?, json, "Archived"),
        Command::Unarchive { note } => change(vault.unarchive(note)?, json, "Unarchived"),
        Command::Compact {
            note,
            summary,
            text: words,
            occurrence,
            lines,
        } => {
            let summary = summary.as_deref().map(text).transpose()?;
            let selection = match (words, lines) {
                (Some(words), _) => Some(compact::Selection::Text {
                    text: words.clone(),
                    occurrence: *occurrence,
                }),
                (None, Some((first, last))) => Some(compact::Selection::Lines {
                    first: *first,
                    last: *last,
                }),
                (None, None) => None,
            };
            let done = match selection {
                Some(selection) => vault.compact_selection(note, &selection, summary.as_deref(), None)?,
                None => vault.compact(note, summary.as_deref())?,
            };
            change(done, json, "Compacted")
        }
        Command::Expand { note, pill } => {
            let (pill, text) = vault.expand(note, pill)?;
            if json {
                output::json(&json!({ "pill": pill, "text": text }));
            } else {
                output::text(text);
            }
        }
        Command::Uncompact { note, pill } => change(vault.uncompact(note, pill)?, json, "Uncompacted"),
        Command::Todo(TodoCommand::Ls { note }) => {
            let stored = vault.resolve(note)?;
            let todos = stored.note.todos();
            if json {
                output::json(&todos);
            } else if todos.is_empty() {
                output::line(format_args!("{} has no to-dos.", stored.summary.title));
            } else {
                for (n, todo) in todos.iter().enumerate() {
                    let tick = if todo.done { "x" } else { " " };
                    output::line(format_args!("{:>2}. [{tick}] {}", n + 1, todo.text));
                }
            }
        }
        Command::Todo(TodoCommand::Add { note, text }) => {
            change(vault.add_todo(note, &text.join(" "))?, json, "Added a to-do to")
        }
        Command::Todo(TodoCommand::Done { note, number }) => change(
            vault.set_todo(note, todo_index(*number)?, true)?,
            json,
            "Ticked a to-do on",
        ),
        Command::Todo(TodoCommand::Undo { note, number }) => change(
            vault.set_todo(note, todo_index(*number)?, false)?,
            json,
            "Unticked a to-do on",
        ),
        Command::Todo(TodoCommand::Rm { note, number }) => change(
            vault.remove_todo(note, todo_index(*number)?)?,
            json,
            "Removed a to-do from",
        ),
        Command::Todo(TodoCommand::Compact { note }) => {
            change(vault.compact_todos(note)?, json, "Compacted the finished to-dos of")
        }
        Command::Tag(TagCommand::Add { note, tags }) => change(vault.add_tags(note, tags)?, json, "Updated"),
        Command::Tag(TagCommand::Rm { note, tags }) => change(vault.remove_tags(note, tags)?, json, "Updated"),
        Command::Link { from, to, label } => change(vault.link(from, to, label.as_deref())?, json, "Linked"),
        Command::Attach {
            note,
            files,
            name,
            link,
            no_mention,
        } => {
            let place = if *no_mention {
                Place::None
            } else if *link {
                Place::Link
            } else {
                Place::Embed
            };
            if name.is_some() && files.len() > 1 {
                return Err(CliError::Attach("--name works with one file at a time.".into()));
            }
            // With --json, one file gives one object and several give an
            // array of them, so the output is always one JSON value.
            let mut out = Vec::new();
            for file in files {
                if let Some(url) = file.to_str().filter(|f| kb_core::attachments::is_url(f)) {
                    let place = if *link { Place::Link } else { Place::None };
                    let (done, name) = vault.attach_link(note, url, name.as_deref(), place)?;
                    if json {
                        out.push(json!({
                            "note": done.note.summary,
                            "commit": done.commit,
                            "name": name,
                            "url": url.trim(),
                            "dry_run": done.diff.is_some(),
                            "diff": done.diff,
                        }));
                    } else {
                        let label = kb_core::LinkInfo::of(url).label;
                        change(done, json, &format!("Attached {label} ({name}) to"));
                    }
                    continue;
                }
                let (bytes, own) = if file.as_os_str() == "-" {
                    let mut bytes = Vec::new();
                    std::io::stdin().read_to_end(&mut bytes).map_err(CliError::Stdin)?;
                    (bytes, None)
                } else {
                    let bytes = std::fs::read(file)
                        .map_err(|e| CliError::Attach(format!("couldn't read {}: {e}", file.display())))?;
                    (bytes, file.file_name().map(|n| n.to_string_lossy().into_owned()))
                };
                let name = name.clone().or(own).ok_or_else(|| {
                    CliError::Attach("a file from stdin needs a name. Add --name, such as --name fix.diff.".into())
                })?;
                let done = vault.attach(note, &name, &bytes, place)?;
                if json {
                    out.push(json!({
                        "note": done.note.summary,
                        "commit": done.commit,
                        "name": name,
                        "dry_run": done.diff.is_some(),
                        "diff": done.diff,
                    }));
                } else {
                    change(done, json, &format!("Attached {name} to"));
                }
            }
            if json {
                match <[_; 1]>::try_from(out) {
                    Ok([one]) => output::json(&one),
                    Err(many) => output::json(&many),
                }
            }
        }
        Command::Detach {
            note,
            names,
            all,
            links,
        } => {
            let names: Vec<String> = if *all || *links {
                vault
                    .attachments(note)?
                    .into_iter()
                    .filter(|f| *all || f.kind == kb_core::AttachmentKind::Link)
                    .map(|f| f.name)
                    .collect()
            } else {
                names.clone()
            };
            if names.is_empty() {
                if json {
                    output::json(&json!({ "removed": [] }));
                } else if *links {
                    output::line("No links attached.");
                } else {
                    output::line("No files attached.");
                }
            } else {
                let (done, names) = vault.detach_all(note, &names)?;
                if json {
                    output::json(&json!({
                        "note": done.note.summary,
                        "commit": done.commit,
                        "removed": names,
                        "dry_run": done.diff.is_some(),
                        "diff": done.diff,
                    }));
                } else {
                    let undo = done.commit.is_some();
                    change(done, json, &format!("Removed {} from", names.join(", ")));
                    if undo {
                        output::line("`kb undo` brings them back.");
                    }
                }
            }
        }
        Command::Attachments { note, name: None, .. } => {
            let files = vault.attachments(note)?;
            if json {
                output::json(&files);
            } else if files.is_empty() {
                output::line("No files attached.");
            } else {
                for file in &files {
                    if let Some(url) = &file.url {
                        output::line(format_args!(
                            "{:<5} {}  {}  ({})",
                            file.badge(),
                            file.label(),
                            url,
                            file.name
                        ));
                        continue;
                    }
                    let shown = match file.placement {
                        Placement::Embedded => "in the note",
                        Placement::Linked => "linked",
                        Placement::Listed => "listed",
                    };
                    output::line(format_args!(
                        "{:<5} {}  {}  {}  ({})",
                        file.badge(),
                        file.name,
                        kb_core::attachments::human_size(file.size),
                        shown,
                        file.path
                    ));
                }
            }
        }
        Command::Attachments {
            note,
            name: Some(name),
            out,
        } => {
            let bytes = vault.read_attachment(note, name)?;
            match out {
                Some(path) => {
                    std::fs::write(path, &bytes)
                        .map_err(|e| CliError::Attach(format!("couldn't write {}: {e}", path.display())))?;
                    if json {
                        output::json(&json!({ "name": name, "size": bytes.len(), "out": path }));
                    } else {
                        output::line(format_args!("Wrote {name} to {}.", path.display()));
                    }
                }
                None => {
                    output::bytes(&bytes);
                }
            }
        }
        Command::Unlink { from, to, label } => change(vault.unlink(from, to, label.as_deref())?, json, "Unlinked"),
        Command::Move { note, parent } => {
            let parent = (!parent.eq_ignore_ascii_case("none")).then_some(parent.as_str());
            change(vault.move_to(note, parent)?, json, "Moved")
        }
        Command::Meta(MetaCommand::Set { note, fields: pairs }) => {
            change(vault.set_meta(note, &fields(pairs)?)?, json, "Updated")
        }
        Command::Meta(MetaCommand::Unset { note, keys }) => {
            let pairs: Vec<_> = keys.iter().map(|k| (k.clone(), String::new())).collect();
            change(vault.set_meta(note, &pairs)?, json, "Updated")
        }
        Command::Rename { note, path } => change(vault.rename(note, path)?, json, "Renamed"),
        Command::Delete { note } => change(vault.delete(note)?, json, "Deleted"),
        Command::Log { note, limit } => {
            let stored = note.as_deref().map(|q| vault.resolve(q)).transpose()?;
            commits(&vault.log(stored.as_ref(), *limit)?, json);
        }
        Command::Diff {
            note,
            at,
            attachment: Some(name),
            refresh,
        } => {
            let fetch = kb_core::attachments::code::Web;
            let diff = vault.attachment_diff(note, name, at.as_deref(), Some(&fetch), *refresh)?;
            if json {
                output::json(&diff);
            } else {
                output::text(diff.text);
            }
        }
        Command::Diff { note, at, .. } => {
            let stored = vault.resolve(note)?;
            let diff = vault.diff(&stored, at.as_deref())?;
            if json {
                output::json(&json!({ "note": stored.summary, "diff": diff }));
            } else {
                output::text(diff);
            }
        }
        Command::Restore { note, at } => change(vault.restore(note, at)?, json, "Restored"),
        Command::Undo { commit } => {
            let commit = match commit {
                Some(rev) => vault.revert(rev)?,
                None => vault.undo()?,
            };
            if json {
                output::json(&json!({ "commit": commit, "dry_run": vault.is_dry_run() }));
            } else if vault.is_dry_run() {
                output::line(format_args!("Would undo {} {}", commit.short_id, commit.summary));
            } else {
                output::line(format_args!("{} {}", commit.short_id, commit.summary));
            }
        }
        Command::Graph { note, depth } => {
            let graph = vault.graph()?;
            let graph = match note {
                Some(q) => graph.local(&vault.resolve(q)?.summary.id, *depth),
                None => graph,
            };
            if json {
                output::json(&graph);
            } else {
                print_graph(&graph);
            }
        }
        Command::Tree => {
            let tree = vault.graph()?.tree();
            if json {
                output::json(&tree);
            } else {
                print_tree(&tree, 0);
            }
        }
        Command::Events { note } => {
            let id = note
                .as_deref()
                .map(|q| vault.resolve(q))
                .transpose()?
                .map(|s| s.summary.id);
            let events = vault.events(id.as_deref())?;
            if json {
                output::json(&events);
            } else {
                for event in &events {
                    let value = serde_json::to_value(event).unwrap_or(Value::Null);
                    let kind = value.get("event").and_then(Value::as_str).unwrap_or("?");
                    output::line(format_args!(
                        "{}  {:<16} {}  {}",
                        event.at, kind, event.actor, event.note
                    ));
                }
            }
        }
        Command::Handoff(args) => change(vault.handoff(handoff(args)?)?, json, "Handed off"),
        Command::Resume { note } => {
            let pack = vault.resume(note)?;
            if json {
                output::json(&pack);
            } else {
                output::line(format_args!(
                    "Resumed {} ({}), now active.",
                    pack.note.title, pack.note.path
                ));
                if let Some(handoff) = &pack.handoff {
                    output::line(format_args!("\n{}", handoff.trim()));
                }
                let open = pack
                    .comments
                    .iter()
                    .filter(|t| t.state != ThreadState::Resolved)
                    .count();
                if open > 0 {
                    output::line(format_args!("\n{open} open comment threads."));
                }
            }
        }
        Command::Comments(command) => comments(vault, command, json)?,
        Command::Sync => {
            let commit = vault.commit_outside_changes("sync: edits made outside kb")?;
            if json {
                output::json(&json!({ "commit": commit }));
            } else {
                match commit {
                    Some(id) => output::line(format_args!("Committed outside edits as {}.", &id[..id.len().min(7)])),
                    None => output::line("Nothing to commit."),
                }
            }
        }
        Command::Memory { command: Some(command) } => crate::memory::on_vault(vault, command, json)?,
        Command::Remember(args) => crate::memory::remember(vault, args, json)?,
        Command::History(args) => crate::history::on_vault(vault, args, json)?,
        // For a kb on another computer, which has the code the facts cite
        // and prints them.
        Command::Recall(args) => output::json(&vault.recall(&crate::memory::query(args))?),
        // Refused above.
        Command::Init { .. }
        | Command::Whoami
        | Command::Skill(_)
        | Command::InstallSkills(_)
        | Command::Serve(_)
        | Command::Mcp
        | Command::Hook(_)
        | Command::Vaults { .. }
        | Command::Config { .. }
        | Command::Plugin { .. }
        | Command::Memory { command: None }
        | Command::Ssh(_) => unreachable!("not a vault command"),
    }
    Ok(())
}

fn new_note(args: &NewArgs) -> Result<NewNote, CliError> {
    Ok(NewNote {
        title: args.title.clone(),
        kind: args.kind.clone(),
        status: args.status,
        tags: args.tags.clone(),
        folder: args.folder.clone(),
        parent: args.parent.clone(),
        body: args.body.as_deref().map(text).transpose()?,
        links: args.links.clone(),
        due: args
            .due
            .as_deref()
            .map(|d| kb_core::due::parse(d, kb_core::clock::zoned_now().date()).map_err(Error::Invalid))
            .transpose()?,
    })
}

fn handoff(args: &HandoffArgs) -> Result<Handoff, CliError> {
    Ok(Handoff {
        title: args.title.clone(),
        summary: args.summary.clone(),
        next: args.next.clone(),
        body: args.body.as_deref().map(text).transpose()?,
        tags: args.tags.clone(),
        parent: args.parent.clone(),
        links: args.links.clone(),
        meta: fields(&args.meta)?,
        kind: args.kind.clone(),
        status: args.status,
    })
}

/// Prints the result of a write: the note, the commit, and on a dry run the diff.
/// A to-do's number as people count, from 1, as the vault counts, from 0.
fn todo_index(number: usize) -> Result<usize, Error> {
    number
        .checked_sub(1)
        .ok_or_else(|| Error::Invalid("to-dos are numbered from 1.".into()))
}

fn change(change: Change, json: bool, verb: &str) {
    let summary = &change.note.summary;
    if json {
        output::json(&json!({
            "note": summary,
            "commit": change.commit,
            "dry_run": change.diff.is_some(),
            "diff": change.diff,
        }));
        return;
    }
    match (&change.diff, &change.commit) {
        (Some(diff), _) if diff.is_empty() => output::line("Dry run: nothing would change."),
        (Some(diff), _) => output::text(diff),
        (None, Some(commit)) => output::line(format_args!(
            "{verb} {} ({}) in {}",
            summary.title,
            summary.path,
            &commit[..commit.len().min(7)]
        )),
        (None, None) => output::line(format_args!("No change to {} ({}).", summary.title, summary.path)),
    }
}

fn commits(commits: &[Commit], json: bool) {
    if json {
        output::json(commits);
        return;
    }
    for c in commits {
        let who = c.actor.as_deref().unwrap_or(&c.author);
        output::line(format_args!("{} {}  {}  {}", c.short_id, c.at, who, c.summary));
    }
}

fn show(vault: &Vault, query: &str, at: Option<&str>, json: bool) -> Result<(), CliError> {
    if let Some(rev) = at {
        let stored = vault.resolve(query)?;
        let text = vault.note_at(&stored, rev)?.ok_or_else(|| Error::NotFound {
            query: format!("{} at {rev}", stored.summary.path),
        })?;
        if json {
            output::json(&json!({ "note": stored.summary, "at": rev, "text": text }));
        } else {
            output::text(text);
        }
        return Ok(());
    }
    let stored = vault.resolve(query)?;
    let pills = compact::pills(stored.note.body());
    if json {
        let view = vault.view(query)?;
        let files = vault.attachments(&view.note.id)?;
        let mut value = serde_json::to_value(&view).unwrap_or_default();
        if let Some(map) = value.as_object_mut() {
            map.insert("attachments".into(), serde_json::to_value(&files).unwrap_or_default());
            map.insert("pills".into(), json!(pills));
        }
        output::json(&value);
    } else {
        output::text(stored.note.to_markdown());
        // Pills stay closed. Say once how to open one, where it won't mix
        // into the note's text.
        if let Some(pill) = pills.first() {
            output::warn(format_args!(
                "[{} compacted: read what's behind a pill with `kb expand \"{}\" {}`.]",
                match pills.len() {
                    1 => "1 pill is".to_string(),
                    n => format!("{n} pills are"),
                },
                stored.summary.title,
                pill.id
            ));
        }
    }
    Ok(())
}

fn print_graph(graph: &Graph) {
    let title = |id: &str| {
        graph
            .nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.title.clone())
            .unwrap_or_else(|| id.into())
    };
    for edge in &graph.edges {
        match &edge.label {
            Some(label) => output::line(format_args!("{} --{label}--> {}", title(&edge.from), title(&edge.to))),
            None => output::line(format_args!("{} --> {}", title(&edge.from), title(&edge.to))),
        }
    }
    for broken in &graph.broken {
        output::line(format_args!("{} --> {} (missing)", title(&broken.from), broken.target));
    }
}

fn print_tree(nodes: &[TreeNode], depth: usize) {
    for node in nodes {
        output::line(format_args!(
            "{}{}  [{}]",
            "  ".repeat(depth),
            node.note.title,
            node.note.status
        ));
        print_tree(&node.children, depth + 1);
    }
}

fn comments(vault: &Vault, command: &CommentsCommand, json: bool) -> Result<(), CliError> {
    match command {
        CommentsCommand::List { note, open } => {
            let threads: Vec<Thread> = vault
                .comments(note)?
                .into_iter()
                .filter(|t| !*open || t.state != ThreadState::Resolved)
                .collect();
            if json {
                output::json(&threads);
            } else {
                for t in &threads {
                    let first = t.comments.first().map(|c| c.body.as_str()).unwrap_or_default();
                    match &t.code {
                        Some(code) => output::line(format_args!(
                            "{}  {:?}  {}  \"{}\"  {}",
                            &t.id[..t.id.len().min(10)],
                            t.state,
                            code.label(),
                            t.quote.lines().next().unwrap_or_default().trim(),
                            first
                        )),
                        None => output::line(format_args!(
                            "{}  {:?}  \"{}\"  {}",
                            &t.id[..t.id.len().min(10)],
                            t.state,
                            t.quote,
                            first
                        )),
                    }
                }
            }
        }
        CommentsCommand::Show { thread } => {
            let (thread, _) = vault.thread(thread)?;
            print_thread(&thread, json);
        }
        CommentsCommand::Add {
            note,
            quote,
            file,
            line,
            side,
            attachment,
            body,
        } => match (file, line) {
            (Some(file), Some(line)) => {
                let side: kb_core::Side = side.parse().map_err(kb_core::Error::Invalid)?;
                let (start, end) = lines(line)?;
                if let Some(name) = attachment {
                    // A pull request not fetched yet is fetched first.
                    vault.attachment_diff(note, name, None, Some(&kb_core::attachments::code::Web), false)?;
                }
                let anchor = kb_core::CodeAnchor {
                    attachment: attachment.clone(),
                    path: file.clone(),
                    side,
                    start,
                    end,
                };
                print_thread(&vault.add_code_comment(note, anchor, &text(body)?)?, json)
            }
            _ => print_thread(
                &vault.add_comment(note, quote.as_deref().unwrap_or_default(), &text(body)?)?,
                json,
            ),
        },
        CommentsCommand::Reply { thread, body, resolve } => {
            print_thread(&vault.reply(thread, &text(body)?, *resolve)?, json)
        }
        CommentsCommand::Resolve { thread, note } => {
            print_thread(&vault.resolve_thread(thread, true, note.as_deref())?, json)
        }
        CommentsCommand::Reopen { thread } => print_thread(&vault.resolve_thread(thread, false, None)?, json),
        CommentsCommand::Log { thread } => {
            let (_, events) = vault.thread(thread)?;
            if json {
                output::json(&events);
            } else {
                for e in &events {
                    output::line(format_args!("{}  {}  {:?}", e.at, e.actor, e.kind));
                }
            }
        }
    }
    Ok(())
}

/// A line or lines, as `12` or `12-14`.
fn lines(text: &str) -> Result<(usize, usize), CliError> {
    let bad = || kb_core::Error::Invalid(format!("`{text}` isn't a line or lines: give 12, or 12-14."));
    let (start, end) = match text.split_once(['-', ':', ',']) {
        Some((start, end)) => (start, end),
        None => (text, text),
    };
    let start: usize = start.trim().parse().map_err(|_| bad())?;
    let end: usize = end.trim().parse().map_err(|_| bad())?;
    if start == 0 || end == 0 {
        return Err(bad().into());
    }
    Ok((start.min(end), start.max(end)))
}

fn print_thread(thread: &Thread, json: bool) {
    if json {
        output::json(thread);
        return;
    }
    match &thread.code {
        Some(code) => output::line(format_args!(
            "Thread {} ({:?}) on {}{}\n    {}",
            thread.id,
            thread.state,
            code.label(),
            code.attachment
                .as_deref()
                .map(|a| format!(" in {a}"))
                .unwrap_or_default(),
            thread.quote.replace('\n', "\n    ")
        )),
        None => output::line(format_args!(
            "Thread {} ({:?}) on \"{}\"",
            thread.id, thread.state, thread.quote
        )),
    }
    for c in &thread.comments {
        output::line(format_args!(
            "  {} · {}\n    {}",
            c.actor,
            c.at,
            c.body.trim().replace('\n', "\n    ")
        ));
    }
}

fn skill(command: &SkillCommand, dry_run: bool, json: bool) -> Result<(), CliError> {
    let steps = match command {
        SkillCommand::Install(args) => return install_skills(args, dry_run, json),
        SkillCommand::Uninstall { agents, project } => {
            kb_core::skills::uninstall(&skills::agents(agents), project.as_deref(), dry_run)?
        }
        SkillCommand::Status { project } => kb_core::skills::status(project.as_deref())?,
        SkillCommand::Show { name } => {
            let (_, text) = skills::SKILLS
                .iter()
                .find(|(n, _)| n == name)
                .ok_or_else(|| CliError::NoSkill(name.clone()))?;
            if json {
                output::json(&json!({ "name": name, "text": text }));
            } else {
                output::text(text);
            }
            return Ok(());
        }
    };
    print_steps(&steps, json);
    Ok(())
}

/// Sets kb up in the agents the way the mode says: the plugin and its
/// skills, kb's MCP server, or both, taking the other way out.
fn install_skills(args: &InstallSkillsArgs, dry_run: bool, json: bool) -> Result<(), CliError> {
    use agent_setup::{Mode, Outcome};
    // With no mode picked, ever, an MCP server someone added by hand stays.
    let picked = args.mode.or_else(|| agent_setup::remembered("kb"));
    let mode = picked.unwrap_or(Mode::Skills);
    let agents = skills::agents(&args.agents);
    let steps = if mode.skills() {
        kb_core::skills::install(&agents, args.project.as_deref(), args.force, dry_run)?
    } else {
        kb_core::skills::uninstall(&agents, args.project.as_deref(), dry_run)?
            .into_iter()
            .filter(|s| s.outcome == skills::Outcome::Removed)
            .collect()
    };
    let mut mcp = Vec::new();
    if !dry_run {
        if mode.mcp() {
            mcp = agent_setup::add_mcp(&agent_setup::Server::of("kb", &["mcp"]));
        } else if picked.is_some() {
            // Only what was there to take out is news.
            mcp = agent_setup::remove_mcp("kb");
            mcp.retain(|s| s.outcome != Outcome::Skipped);
        }
        if let Some(mode) = args.mode {
            agent_setup::remember("kb", mode);
        }
    }
    if json {
        if mode == Mode::Skills && mcp.is_empty() {
            output::json(&steps);
        } else {
            output::json(&json!({ "mode": mode, "steps": steps, "mcp": mcp }));
        }
    } else {
        print_steps(&steps, false);
        for step in &mcp {
            let mark = match step.outcome {
                Outcome::Done => "✓",
                Outcome::Skipped => "-",
                Outcome::Failed => "✗",
            };
            output::line(format_args!("{mark} {}", step.what));
        }
        if mode.mcp() && mcp.is_empty() && !dry_run {
            output::line(format_args!(
                "No agents here took kb's MCP server. For any other agent, add this to its MCP settings: {}",
                agent_setup::Server::of("kb", &["mcp"]).json()
            ));
        }
    }
    Ok(())
}

fn print_steps(steps: &[Step], json: bool) {
    if json {
        output::json(steps);
        return;
    }
    for step in steps {
        let agents: Vec<String> = step.agents.iter().map(|a| a.to_string()).collect();
        let what = match step.outcome {
            skills::Outcome::Installed => "installed",
            skills::Outcome::Updated => "updated",
            skills::Outcome::UpToDate => "up to date",
            skills::Outcome::Outdated => "from an older kb (`kb install-skills` updates it)",
            skills::Outcome::KeptEdited => "edited by you, left alone (--force replaces it)",
            skills::Outcome::Removed => "removed",
            skills::Outcome::NotInstalled => "not installed",
        };
        let kind = match step.kind {
            skills::Kind::Plugin => "plugin",
            skills::Kind::Skill => "skill",
        };
        output::line(format_args!(
            "{:<10} {kind:<6} {}: {what}  ({})",
            step.skill,
            agents.join(", "),
            step.path.display()
        ));
        for note in &step.notes {
            output::line(format_args!("    {note}"));
        }
    }
}

fn print_vaults(vaults: &[KnownVault], json: bool) {
    if json {
        output::json(vaults);
        return;
    }
    if vaults.is_empty() {
        output::line("No vaults yet. `kb init` makes one, and `kb vaults add` adds a folder or a server.");
        return;
    }
    let width = vaults.iter().map(|v| v.name.chars().count()).max().unwrap_or(0);
    for vault in vaults {
        let mut marks = Vec::new();
        if vault.default {
            marks.push("default");
        }
        if vault.missing {
            marks.push("missing");
        }
        if matches!(vault.location, Location::Http { .. }) {
            marks.push("server");
        }
        let marks = if marks.is_empty() {
            String::new()
        } else {
            format!("  ({})", marks.join(", "))
        };
        output::line(format_args!("{:<width$}  {}{marks}", vault.name, vault.location));
    }
}

fn vaults(command: &VaultsCommand, json: bool) -> Result<(), CliError> {
    let global = Global::open()?;
    match command {
        VaultsCommand::Ls => print_vaults(&global.vaults()?, json),
        VaultsCommand::Add {
            location,
            name,
            token,
            default,
        } => {
            let added = if global::is_url(location) {
                let token = match token.as_deref() {
                    Some("-") => {
                        let mut text = String::new();
                        std::io::stdin().read_to_string(&mut text).map_err(CliError::Stdin)?;
                        Some(text.trim().to_string())
                    }
                    other => other.map(str::to_string),
                };
                global.add_http(location, token.as_deref(), name.as_deref())?
            } else {
                if token.is_some() {
                    return Err(Error::Invalid("--token is for a server's address, not a folder.".into()).into());
                }
                let root = std::path::PathBuf::from(location);
                if !root.join(kb_core::KB_DIR).is_dir() {
                    std::fs::create_dir_all(&root).map_err(|source| Error::Io {
                        path: root.clone(),
                        source,
                    })?;
                    Vault::init(&root, actor(None))?;
                }
                global.add(&root, name.as_deref())?
            };
            let added = if *default {
                global.set_default(Some(&added.name))?.unwrap_or(added)
            } else {
                added
            };
            if json {
                output::json(&added);
            } else {
                output::line(format_args!("Added {} ({}).", added.name, added.location));
            }
        }
        VaultsCommand::Rm { name } => {
            let gone = global.remove(name)?;
            if json {
                output::json(&gone);
            } else {
                output::line(format_args!(
                    "Forgot {} ({}). Its notes are where they were.",
                    gone.name, gone.location
                ));
            }
        }
        VaultsCommand::Rename { name, new_name } => {
            let renamed = global.rename(name, new_name)?;
            if json {
                output::json(&renamed);
            } else {
                output::line(format_args!("Renamed it {}.", renamed.name));
            }
        }
        VaultsCommand::Default { name, clear } => {
            let name = if *clear { None } else { name.as_deref() };
            match (name, global.set_default(name)?) {
                (_, Some(vault)) => {
                    if json {
                        output::json(&vault);
                    } else {
                        output::line(format_args!("{} is the default vault.", vault.name));
                    }
                }
                (None, None) if *clear => {
                    if json {
                        output::json(&Value::Null);
                    } else {
                        output::line("No default: outside a vault's folder, kb needs --vault.");
                    }
                }
                _ => {
                    let current = global.chosen_default()?;
                    if json {
                        output::json(&current);
                    } else {
                        match current {
                            Some(vault) => output::line(format_args!("{} ({})", vault.name, vault.location)),
                            None => output::line("No default vault. `kb vaults default <name>` sets one."),
                        }
                    }
                }
            }
        }
        VaultsCommand::Prune => {
            let gone = global.prune()?;
            if json {
                output::json(&gone);
            } else if gone.is_empty() {
                output::line("Every vault's folder is still there.");
            } else {
                for vault in gone {
                    output::line(format_args!("Forgot {} ({}).", vault.name, vault.location));
                }
            }
        }
    }
    Ok(())
}

fn config(key: Option<&str>, value: Option<&str>, json: bool) -> Result<(), CliError> {
    let global = Global::open()?;
    let settings = match (key, value) {
        (Some(key), Some(value)) => global.set(key, value)?,
        (Some(key), None) => {
            let settings = global.settings()?;
            let name = kb_core::settings::canonical(key).ok_or_else(|| {
                Error::Invalid(format!(
                    "there's no setting called `{key}`. The settings are: {}.",
                    kb_core::settings::KEYS.join(", ")
                ))
            })?;
            let (_, value) = settings
                .entries()
                .into_iter()
                .find(|(n, _)| *n == name)
                .unwrap_or_default();
            if json {
                output::json(&json!({ name: value }));
            } else {
                output::line(value);
            }
            return Ok(());
        }
        _ => global.settings()?,
    };
    if json {
        output::json(&settings);
    } else {
        for (name, value) in settings.entries() {
            output::line(format_args!("{name} {value}"));
        }
    }
    Ok(())
}

fn plugin(state: Option<PluginState>, dry_run: bool, json: bool) -> Result<(), CliError> {
    let global = Global::open()?;
    let steps = match state {
        Some(PluginState::Off) => {
            let steps = kb_core::skills::uninstall(&[], None, dry_run)?;
            if !dry_run {
                global.set("plugin", "off")?;
            }
            steps
        }
        Some(PluginState::On) => {
            let steps = kb_core::skills::install(&[], None, false, dry_run)?;
            if !dry_run {
                global.set("plugin", "on")?;
            }
            steps
        }
        None => kb_core::skills::status(None)?,
    };
    let on = global.settings()?.plugin;
    if json {
        output::json(&json!({ "plugin": if on { "on" } else { "off" }, "steps": steps }));
        return Ok(());
    }
    output::line(match (state, on) {
        (_, true) => "The kb plugin is on for this computer's coding agents.",
        (_, false) => {
            "The kb plugin is off: its skills are out of the agents and its hook does nothing. `kb plugin on` puts it back."
        }
    });
    print_steps(&steps, false);
    Ok(())
}
