//! Runs one command against a vault.

use std::io::Read;

use kb_core::compact;
use kb_core::{
    Actor, Change, Commit, Error, Filter, Graph, Handoff, NewNote, Place, Placement, Thread, ThreadState, TreeNode,
    Vault,
};
use serde_json::{Value, json};

use crate::cli::{
    Cli, Command, CommentsCommand, HookCommand, InstallSkillsArgs, MetaCommand, NewArgs, NoteCommand, ShelveArgs,
    SkillCommand, StatusCommand, TagCommand, TodoCommand,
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
        "there's no skill called `{0}`. The skills are kb, kb-push, kb-pull, kb-design-review, kb-comments, kb-capture, kb-child, kb-handoff and kb-compact."
    )]
    NoSkill(String),

    #[error(transparent)]
    Serve(#[from] crate::serve::ServeError),

    #[error("couldn't find the current folder: {0}")]
    CurrentDir(#[source] std::io::Error),

    #[error("{0}")]
    Attach(String),
}

impl CliError {
    pub(crate) fn exit_code(&self) -> u8 {
        match self {
            CliError::Vault(Error::NotFound { .. } | Error::NotAVault { .. })
            | CliError::Skill(SkillError::NoAgents { .. })
            | CliError::NoSkill(_) => 2,
            CliError::Vault(Error::Ambiguous { .. }) => 3,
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
            CliError::Vault(Error::NotFound { .. }) => "not_found",
            CliError::Vault(Error::Ambiguous { .. }) => "ambiguous",
            CliError::Vault(Error::Refused(_)) | CliError::Serve(crate::serve::ServeError::Running { .. }) => "refused",
            _ if self.exit_code() == 4 => "invalid",
            _ => "failed",
        }
    }

    pub(crate) fn candidates(&self) -> Vec<String> {
        match self {
            CliError::Vault(Error::Ambiguous { candidates, .. }) => candidates.clone(),
            _ => Vec::new(),
        }
    }
}

/// The name of this machine, as recorded in `cli:<machine>`.
fn machine() -> String {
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

fn actor(agent: Option<&str>) -> Actor {
    let machine = machine();
    match agent.map(str::trim).filter(|a| !a.is_empty()) {
        Some(name) => Actor::Agent {
            name: name.into(),
            machine,
        },
        None => Actor::Cli { machine },
    }
}

fn open(cli: &Cli, actor: Actor) -> Result<Vault, CliError> {
    let mut vault = match &cli.vault {
        Some(path) => Vault::open(path, actor)?,
        None => Vault::discover(&std::env::current_dir().map_err(CliError::CurrentDir)?, actor)?,
    };
    vault.set_dry_run(cli.dry_run);
    Ok(vault)
}

/// `-` reads from stdin; anything else is the text itself.
fn text(arg: &str) -> Result<String, CliError> {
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
            let root = match path.clone().or_else(|| cli.vault.clone()) {
                Some(path) => path,
                None => std::env::current_dir().map_err(CliError::CurrentDir)?,
            };
            std::fs::create_dir_all(&root).map_err(|source| Error::Io {
                path: root.clone(),
                source,
            })?;
            let vault = Vault::init(&root, actor)?;
            if json {
                output::json(&json!({ "vault": vault.root() }));
            } else {
                output::line(format_args!("Made {} a vault.", vault.root().display()));
            }
        }
        Command::Whoami => {
            let vault = open(&cli, actor.clone()).ok().map(|v| v.root().to_path_buf());
            if json {
                output::json(&json!({
                    "actor": actor.to_string(),
                    "agent": cli.agent,
                    "machine": machine(),
                    "vault": vault,
                }));
            } else {
                output::line(&actor);
                match vault {
                    Some(path) => output::line(format_args!("vault: {}", path.display())),
                    None => output::line("vault: none here"),
                }
            }
        }
        Command::Hook(HookCommand::Stop) => {
            let mut input = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut input).map_err(CliError::Stdin)?;
            if let Some(decision) = crate::hook::stop(&input) {
                println!("{decision}");
            }
        }
        Command::Skill(command) => skill(command, cli.dry_run, json)?,
        Command::InstallSkills(args) => print_steps(&install_skills(args, cli.dry_run)?, json),
        Command::Serve(serve) => {
            let vault = open(&cli, actor)?;
            crate::serve::command(vault.root(), serve, json)?;
        }
        command => {
            let vault = open(&cli, actor)?;
            with_vault(&vault, command, json)?;
        }
    }
    Ok(())
}

fn with_vault(vault: &Vault, command: &Command, json: bool) -> Result<(), CliError> {
    match command {
        Command::Init { .. }
        | Command::Whoami
        | Command::Skill(_)
        | Command::InstallSkills(_)
        | Command::Serve(_)
        | Command::Hook(_) => {
            unreachable!("handled before opening a vault")
        }
        Command::New(args) => change(vault.create(new_note(args)?)?, json, "Created"),
        Command::Show { note, at } => show(vault, note, at.as_deref(), json)?,
        Command::Ls { status, kind, tag } => {
            let notes = vault.list(&Filter {
                status: *status,
                kind: kind.clone(),
                tag: tag.clone(),
            })?;
            if json {
                output::json(&notes);
            } else {
                for note in &notes {
                    output::line(format_args!("{:<8} {}  ({})", note.status, note.title, note.path));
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
            heading,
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
                None => vault.compact(note, heading.as_deref(), summary.as_deref())?,
            };
            change(done, json, "Compacted")
        }
        Command::Expand { note, pill } => {
            let (pill, text) = vault.expand(note, pill)?;
            if json {
                output::json(&json!({ "pill": pill, "text": text }));
            } else {
                print!("{text}");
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
                    use std::io::Write;
                    std::io::stdout()
                        .write_all(&bytes)
                        .map_err(|e| CliError::Attach(format!("couldn't write to stdout: {e}")))?;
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
                print!("{}", diff.text);
            }
        }
        Command::Diff { note, at, .. } => {
            let stored = vault.resolve(note)?;
            let diff = vault.diff(&stored, at.as_deref())?;
            if json {
                output::json(&json!({ "note": stored.summary, "diff": diff }));
            } else {
                print!("{diff}");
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
        Command::Shelve(args) => change(vault.shelve(handoff(args)?)?, json, "Shelved"),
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
    })
}

fn handoff(args: &ShelveArgs) -> Result<Handoff, CliError> {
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
        (Some(diff), _) => print!("{diff}"),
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
            print!("{text}");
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
        print!("{}", stored.note.to_markdown());
        // Pills stay closed. Say once how to open one, where it won't mix
        // into the note's text.
        if let Some(pill) = pills.first() {
            eprintln!(
                "[{} compacted: read what's behind a pill with `kb expand \"{}\" {}`.]",
                match pills.len() {
                    1 => "1 pill is".to_string(),
                    n => format!("{n} pills are"),
                },
                stored.summary.title,
                pill.id
            );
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
        SkillCommand::Install(args) => install_skills(args, dry_run)?,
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
                print!("{text}");
            }
            return Ok(());
        }
    };
    print_steps(&steps, json);
    Ok(())
}

fn install_skills(args: &InstallSkillsArgs, dry_run: bool) -> Result<Vec<Step>, CliError> {
    let agents = skills::agents(&args.agents);
    Ok(kb_core::skills::install(
        &agents,
        args.project.as_deref(),
        args.force,
        dry_run,
    )?)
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
