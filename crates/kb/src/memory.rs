//! `kb memory`, `kb remember` and `kb recall`, and the same for agents
//! through `kb mcp`.
//!
//! What a fact is about is on the computer someone works on: which
//! repository they're in, its commit and its code. So that's worked out
//! here, before a command goes to a vault that may be behind a server, and
//! cited code is checked here once the facts are back.

use std::path::{Path, PathBuf};

use kb_core::global::{Global, Location, Saves};
use kb_core::memory::{self, Cite, CodeState, Fact, Kind, NewFact, Place, Query, Recalled, Remembered, State};
use kb_core::{Actor, Error, Settings, Vault};
use serde_json::{Value, json};

use crate::cli::{Cli, Command, MemoryCommand, RecallArgs, RememberArgs};
use crate::output;
use crate::run::{CliError, Target};

/// The most facts to recall unless asked for more. Few enough to read.
pub(crate) const LIMIT: usize = 5;

/// Where the memory of someone working in a folder is kept.
pub(crate) struct Kept {
    pub(crate) location: Location,
    pub(crate) settings: Settings,
}

/// The vault that agents working in `folder` save to, or `None` when they're
/// to save nothing. A vault given with --vault comes first, then the one
/// chosen for the folder, then the one kb would use there.
pub(crate) fn locate(cli: &Cli, global: &Global, folder: &Path) -> Result<Option<Location>, CliError> {
    let in_env = std::env::var("KB_VAULT").ok().filter(|v| !v.trim().is_empty());
    let found = || crate::run::locate_from(cli, Some(global), folder).map(Some);
    // KB_VAULT fills in for --vault, and is only what kb would use.
    if cli.vault.is_some() && cli.vault != in_env {
        return found();
    }
    let chosen = match global.saves_in(folder)? {
        Some(chosen) => Some(chosen),
        None if in_env.is_some() || kb_core::find_root(folder).is_some() => None,
        None => global.saves_elsewhere()?,
    };
    match chosen {
        Some(Saves::Nothing) => Ok(None),
        Some(Saves::To(vault)) => Ok(Some(global.at(&vault))),
        None => found(),
    }
}

/// The same with the settings that hold for that vault. `None` too when
/// there's no vault to be found.
pub(crate) fn kept(cli: &Cli, folder: &Path) -> Option<Kept> {
    let global = Global::open().ok()?;
    let location = locate(cli, &global, folder).ok()??;
    let settings = global.settings_for(&location).ok()?;
    Some(Kept { location, settings })
}

/// Opens the vault that memory here is kept in, for a command.
pub(crate) fn open(cli: &Cli) -> Result<Target, CliError> {
    let folder = std::env::current_dir().map_err(CliError::CurrentDir)?;
    let global = Global::open()?;
    let location = locate(cli, &global, &folder)?.ok_or_else(nothing_kept)?;
    if let Location::Http { url, .. } = &location {
        // A folder's vault refuses by itself.
        let settings = global.settings_for(&location)?;
        let (on, what, how) = match cli.command {
            Command::History(_) => (settings.history, "history", "kb memory on history"),
            _ => (settings.memory, "memory", "kb memory on"),
        };
        if !on {
            let why = format!("{what} is off for the vault at {url}. `{how}` turns it on.");
            return Err(Error::Refused(why).into());
        }
    }
    crate::run::open_at(location, Some(&global), cli.dry_run, actor(cli))
}

fn nothing_kept() -> CliError {
    let why = "agents in this folder save nothing, so there's no memory here. `kb memory save-to <vault>` picks a vault, and --vault looks in one.";
    Error::Refused(why.into()).into()
}

/// What an agent is told as its session starts, while a part of memory is
/// on for the folder it's in.
pub(crate) fn greeting(cli: &Cli, input: &str) -> Option<String> {
    let input: Value = serde_json::from_str(input).ok()?;
    let folder = input.get("cwd").and_then(Value::as_str).map(PathBuf::from);
    let folder = folder.or_else(|| std::env::current_dir().ok())?;
    let settings = kept(cli, &folder)?.settings;
    let mut out = String::new();
    if settings.memory {
        out.push_str(
            "The person has Knowledge Base lessons on here. Before you start on a task, and when you hit an error, look with \
             `kb recall \"<file names, error text and key words>\"`; most often nothing comes back, and that's fine. When you learn \
             something that would have saved time had you known it, save it as one plain statement: `kb remember \"<statement>\" \
             --kind fix|decision|dead-end|gotcha`. For a problem that has come up before, show them the lesson and ask first.",
        );
    }
    if settings.history {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(
            "The person keeps a history of what agents did. When they ask what was done, asked, hit or fixed before, on a day or \
             about something, or which tickets there were, run `kb history <their words>` (`--day`, `--topic`, `--failures`, \
             `--tickets` and `--show <id>` help) rather than answer from memory. Answer only from what it prints, with the days, and \
             when there's nothing say that nothing is recorded.",
        );
    }
    (!out.is_empty()).then_some(out)
}

pub(crate) fn counted(facts: usize) -> String {
    match facts {
        0 => "no facts yet".into(),
        1 => "1 fact".into(),
        n => format!("{n} facts"),
    }
}

/// The agent whose shell this runs in, when neither `--agent` nor
/// `KB_AGENT` says. What an agent remembers is held to more than what a
/// person does, so it matters here that one isn't taken for the other.
fn agent_here() -> Option<&'static str> {
    std::env::var_os("CLAUDECODE").map(|_| "claude-code")
}

/// Adds to a command what only this computer knows.
pub(crate) fn fill(command: &mut Command) -> Result<(), CliError> {
    match command {
        Command::Recall(args) => {
            for word in args.words.iter_mut().filter(|w| *w == "-") {
                *word = crate::run::text("-")?;
            }
            if args.repo.is_none() && !args.all {
                args.repo = here()?.map(|p| p.repo);
            }
        }
        Command::Remember(args) => {
            args.fact = crate::run::text(&args.fact)?;
            let folder = std::env::current_dir().map_err(CliError::CurrentDir)?;
            fill_remember(args, &folder)?;
        }
        _ => {}
    }
    Ok(())
}

fn fill_remember(args: &mut RememberArgs, folder: &Path) -> Result<(), CliError> {
    let place = Place::of(folder);
    if !args.code.is_empty() {
        let place = place.as_ref().ok_or_else(|| {
            Error::Invalid("code can only be cited from inside its repository, and this folder isn't in one.".into())
        })?;
        for spec in args.code.drain(..) {
            args.cites.push(Cite::new(&place.root, folder, &spec)?);
        }
    }
    let Some(place) = place else { return Ok(()) };
    if args.repo.is_none() && !args.everywhere {
        args.repo = Some(place.repo.clone());
    }
    if args.commit.is_none() && args.repo.as_ref() == Some(&place.repo) {
        args.commit = place.commit;
    }
    Ok(())
}

fn here() -> Result<Option<Place>, CliError> {
    Ok(Place::of(&std::env::current_dir().map_err(CliError::CurrentDir)?))
}

pub(crate) fn query(args: &RecallArgs) -> Query {
    Query {
        text: args.words.join(" "),
        repo: args.repo.clone().filter(|_| !args.all).map(repo_id),
        kind: args.kind,
        limit: args.limit,
    }
}

/// A repository as someone gives it: its name, or its address.
pub(crate) fn repo_id(repo: String) -> String {
    memory::repo_name(&repo).unwrap_or_else(|| repo.to_lowercase())
}

/// Prints what was recalled, with its code checked against this folder's.
pub(crate) fn show(found: &[Recalled], json: bool) -> Result<(), CliError> {
    let place = here()?;
    if json {
        let all: Vec<Value> = found.iter().map(|r| value(r, place.as_ref())).collect();
        output::json(&all);
        return Ok(());
    }
    if found.is_empty() {
        output::line("Nothing in memory about that.");
    }
    for (i, recalled) in found.iter().enumerate() {
        if i > 0 {
            output::line("");
        }
        line(&recalled.fact);
        let mut more = format!("matched {}", recalled.matched.join(", "));
        if let Some(note) = code_note(&recalled.fact, place.as_ref()) {
            more.push_str("; ");
            more.push_str(&note);
        }
        output::line(format_args!("    {more}"));
    }
    Ok(())
}

fn line(fact: &Fact) {
    let mut about = vec![fact.kind.label().to_string()];
    if fact.state != State::Current {
        about.push(fact.state.label().into());
    }
    about.push(fact.repo.clone().unwrap_or_else(|| "everywhere".into()));
    about.push(fact.who().into());
    let day = kb_core::clock::as_shown(fact.at)
        .to_zoned(kb_core::clock::time_zone())
        .date();
    about.push(day.to_string());
    output::line(format_args!("{}  {}", fact.id, fact.fact));
    output::line(format_args!("    {}", about.join(", ")));
    if let Some(reason) = &fact.reason {
        output::line(format_args!("    {reason}"));
    }
}

/// Whether the code a fact cites is what it was. `None` when it cites none
/// or its repository isn't the one here.
fn code_state(fact: &Fact, place: Option<&Place>) -> Option<CodeState> {
    let place = place.filter(|p| fact.repo.as_ref() == Some(&p.repo))?;
    let states: Vec<CodeState> = fact.code.iter().filter_map(|c| c.check(&place.root)).collect();
    [CodeState::Gone, CodeState::Changed, CodeState::Same]
        .into_iter()
        .find(|s| states.contains(s))
}

fn code_note(fact: &Fact, place: Option<&Place>) -> Option<String> {
    let cited: Vec<String> = fact.code.iter().map(ToString::to_string).collect();
    let cited = cited.join(", ");
    match code_state(fact, place)? {
        CodeState::Same => Some(format!("{cited} is the same as then")),
        CodeState::Changed => Some(format!("{cited} has changed since, so check it")),
        CodeState::Gone => Some(format!("{cited} is gone, so check it")),
    }
}

/// A recalled fact for scripts and agents.
fn value(recalled: &Recalled, place: Option<&Place>) -> Value {
    let mut value = serde_json::to_value(recalled).unwrap_or_default();
    if let Some(state) = code_state(&recalled.fact, place) {
        value["code_is"] = json!(state);
    }
    value
}

fn new_fact(args: &RememberArgs) -> NewFact {
    NewFact {
        fact: args.fact.clone(),
        kind: args.kind,
        repo: args.repo.clone().filter(|_| !args.everywhere).map(repo_id),
        about: args.about.clone(),
        note: args.note.clone(),
        commit: args.commit.clone(),
        code: args.cites.clone(),
        replaces: args.replaces.clone(),
        keep_both: args.new,
    }
}

pub(crate) fn remember(vault: &Vault, args: &RememberArgs, json: bool) -> Result<(), CliError> {
    let (fact, commit) = match vault.remember(new_fact(args))? {
        Remembered::Close(close) => return Err(CliError::Close(close)),
        Remembered::Saved { fact, commit } => (fact, commit),
    };
    if json {
        output::json(&json!({ "fact": fact, "commit": commit }));
        return Ok(());
    }
    line(&fact);
    let what = match (vault.is_dry_run(), fact.state) {
        (true, _) => "Nothing was saved: this was a dry run.".to_string(),
        (_, State::Suggested) => format!(
            "Suggested. A rule from an agent isn't used until a person runs `kb memory confirm {}`.",
            fact.id
        ),
        _ => "Remembered. `kb undo` takes it back.".into(),
    };
    output::line(what);
    Ok(())
}

/// The `kb memory` commands that work on a vault.
pub(crate) fn on_vault(vault: &Vault, command: &MemoryCommand, json: bool) -> Result<(), CliError> {
    let (done, (fact, commit)) = match command {
        MemoryCommand::On { .. } | MemoryCommand::Off { .. } | MemoryCommand::SaveTo { .. } => {
            return Err(CliError::Remote(
                "that switch is this computer's, not a vault's.".into(),
            ));
        }
        MemoryCommand::Ls { state, repo } => return list(vault, *state, repo.as_deref(), json),
        MemoryCommand::Clear => {
            let (count, commit) = vault.clear_memory()?;
            if json {
                output::json(&json!({ "cleared": count, "commit": commit }));
            } else if vault.is_dry_run() {
                output::line(format_args!("Would delete {}.", counted(count)));
            } else if commit.is_none() {
                output::line("There's nothing in memory to clear.");
            } else {
                output::line(format_args!("Deleted {}. `kb undo` brings them back.", counted(count)));
            }
            return Ok(());
        }
        MemoryCommand::Confirm { id } => ("Confirmed", vault.confirm_fact(id)?),
        MemoryCommand::Wrong { id, reason } => ("Marked wrong", vault.mark_wrong(id, reason.as_deref())?),
    };
    if json {
        output::json(&json!({ "fact": fact, "commit": commit }));
    } else {
        output::line(format_args!("{done}: {}", fact.fact));
    }
    Ok(())
}

fn list(vault: &Vault, state: Option<State>, repo: Option<&str>, json: bool) -> Result<(), CliError> {
    let mut facts = vault.facts()?;
    let repo = repo.map(|r| repo_id(r.to_string()));
    facts.retain(|f| {
        state.map_or(f.state != State::Replaced, |s| f.state == s)
            && (repo.is_none() || f.repo.is_none() || f.repo == repo)
    });
    for id in vault.unreadable_facts()? {
        output::warn(format_args!(
            "kb: {}/{id}.md isn't a fact kb can read, so it's left out.",
            memory::MEMORY_DIR
        ));
    }
    if json {
        output::json(&facts);
    } else if facts.is_empty() {
        output::line("There's nothing in memory yet.");
    } else {
        facts.iter().for_each(line);
    }
    Ok(())
}

/// What to do about a fact that's much the same.
pub(crate) fn close_message(close: &Fact) -> String {
    let id = &close.id;
    let state = match (close.state, &close.reason) {
        (State::Wrong, Some(reason)) => format!(", which was marked wrong ({reason})"),
        (State::Wrong, None) => ", which was marked wrong".into(),
        (State::Suggested, _) => ", which is waiting for a person to confirm it".into(),
        _ => String::new(),
    };
    format!(
        "not saved, because memory has {id}{state}: \"{}\". If yours is right and that one isn't any more, save it again with --replaces {id}. If both are, use --new.",
        close.fact
    )
}

/// The `recall` tool.
pub(crate) fn recall_tool(vault: &Vault, args: &Value) -> Result<Value, CliError> {
    let place = tool_place(args)?;
    let all = args.get("all_repositories").and_then(Value::as_bool) == Some(true);
    let query = Query {
        text: crate::mcp::string(args, "about")?,
        repo: place.as_ref().map(|p| p.repo.clone()).filter(|_| !all),
        kind: tool_kind(args)?,
        limit: LIMIT,
    };
    let found = vault.recall(&query)?;
    Ok(json!({ "facts": found.iter().map(|r| value(r, place.as_ref())).collect::<Vec<_>>() }))
}

/// The `remember` tool.
pub(crate) fn remember_tool(vault: &Vault, args: &Value) -> Result<Value, CliError> {
    let flag = |key: &str| args.get(key).and_then(Value::as_bool) == Some(true);
    let kind = tool_kind(args)?.ok_or_else(|| Error::Invalid("`kind` is needed.".into()))?;
    let mut new = RememberArgs {
        fact: crate::mcp::string(args, "fact")?,
        kind,
        repo: None,
        everywhere: flag("everywhere"),
        about: crate::mcp::strings(args, "about"),
        note: crate::mcp::optional(args, "note"),
        commit: None,
        code: crate::mcp::strings(args, "code"),
        replaces: crate::mcp::optional(args, "replaces"),
        new: flag("new"),
        cites: Vec::new(),
    };
    fill_remember(&mut new, &tool_folder(args)?)?;
    Ok(match vault.remember(new_fact(&new))? {
        Remembered::Saved { fact, commit } => {
            let mut value = json!({ "saved": true, "fact": fact, "commit": commit });
            if fact.state == State::Suggested {
                value["next"] =
                    json!("This is a suggestion. Tell the person, since it isn't used until they confirm it.");
            }
            value
        }
        Remembered::Close(close) => json!({
            "saved": false,
            "close_to": close,
            "next": "Memory already has this one. If yours is right and it isn't any more, call again with `replaces` set to its id. If both are right, call again with `new` set to true. Otherwise there's nothing to do.",
        }),
    })
}

fn tool_kind(args: &Value) -> Result<Option<Kind>, CliError> {
    let kind = crate::mcp::optional(args, "kind");
    Ok(kind.map(|k| k.parse()).transpose().map_err(Error::Invalid)?)
}

pub(crate) fn tool_folder(args: &Value) -> Result<PathBuf, CliError> {
    match crate::mcp::optional(args, "folder") {
        Some(folder) => Ok(folder.into()),
        None => std::env::current_dir().map_err(CliError::CurrentDir),
    }
}

fn tool_place(args: &Value) -> Result<Option<Place>, CliError> {
    Ok(Place::of(&tool_folder(args)?))
}

/// What `kb mcp` tells an agent about memory while it's on.
pub(crate) const INSTRUCTIONS: &str = " This person has memory on. Before you start on a task, and when you hit an error, `recall` with the file names, error text and key words; most often nothing comes back, and that's fine. When you learn something that would have saved time had you known it (a decision, a fix, a dead end, a gotcha), `remember` it as one plain statement. A rule is how the person wants things done: save one only when they said it.";

/// The tools that are there while memory is on.
pub(crate) fn tools() -> Vec<Value> {
    let kinds = json!(["rule", "decision", "fix", "dead-end", "gotcha"]);
    let folder = json!({ "type": "string", "description": "The folder you're working in, to tell which repository. Defaults to where kb mcp was started." });
    let text = json!({ "type": "string" });
    let texts = json!({ "type": "array", "items": { "type": "string" } });
    vec![
        json!({
            "name": "recall",
            "title": "Recall",
            "description": "Short facts saved about this repository, or about everywhere, that bear on what you're doing: rules, decisions, fixes, dead ends and gotchas. Put file names, error text and the key words in `about`. Comes back empty when nothing fits. `matched` says why each was recalled, and `code_is` whether the code it cites is the same, changed or gone since; check a changed one before you rely on it.",
            "inputSchema": { "type": "object", "properties": {
                "about": text, "kind": { "enum": kinds }, "folder": folder,
                "all_repositories": { "type": "boolean" }
            }, "required": ["about"] },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        }),
        json!({
            "name": "remember",
            "title": "Remember",
            "description": format!("Saves one fact for later sessions: a plain statement of up to {} characters that makes sense by itself, with the names (files, errors, commands) someone would look for. Longer explanations go in a note, given as `note`. It applies to this repository unless `everywhere`. `code` cites the lines it's about, as path:first-last. Never save passwords, tokens or anything private. A rule is saved as a suggestion that the person confirms.", memory::MAX_FACT),
            "inputSchema": { "type": "object", "properties": {
                "fact": text, "kind": { "enum": kinds }, "folder": folder,
                "about": { "type": "array", "items": { "type": "string" }, "description": "Other words it should be found by." },
                "note": text, "code": texts, "everywhere": { "type": "boolean" },
                "replaces": { "type": "string", "description": "The id of the fact this one takes the place of." },
                "new": { "type": "boolean", "description": "Save it though a similar fact is there." }
            }, "required": ["fact", "kind"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "openWorldHint": false },
        }),
    ]
}

/// The person or agent a memory command is from.
pub(crate) fn actor(cli: &Cli) -> Actor {
    match cli.agent.as_deref() {
        Some(agent) => crate::run::actor(Some(agent)),
        None => crate::run::actor(agent_here()),
    }
}
