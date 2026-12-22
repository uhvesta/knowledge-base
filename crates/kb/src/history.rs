//! `kb history`: records of what agents did, kept from their session files
//! by the plugin's hooks and answered from the terminal and `kb mcp`.
//!
//! While a session runs, what's been read of its file waits in a draft on
//! this computer. The record in the vault is written after the session's
//! first turn, at most once an hour after that, and when it ends. A session
//! that ended without saying so is picked up by the next one's hook.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kb_core::clock::{SignedDuration, Timestamp};
use kb_core::due::Date;
use kb_core::global::{self, Global};
use kb_core::sessions::{self, Answer, Ask, CommitMade, Problem, Reader, Related, Session, Show, Shown, Ticket};
use kb_core::{Error, Vault};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::{Cli, Command, HistoryArgs};
use crate::lesson::Lead;
use crate::memory::Kept;
use crate::output;
use crate::run::{CliError, Target};

/// The most to list unless asked for more.
pub(crate) const LIMIT: usize = 20;

/// How often a running session's record is brought up to date.
const EVERY: SignedDuration = SignedDuration::from_hours(1);
/// When a draft that can't be saved is given up on.
const GIVE_UP: SignedDuration = SignedDuration::from_hours(24 * 14);
/// Records sent to a server at a time.
const BATCH: usize = 200;
const CLAUDE: &str = "claude-code";

/// A session that isn't over yet, as far as this computer knows.
#[derive(Serialize, Deserialize)]
struct Draft {
    transcript: PathBuf,
    /// The vault it goes to: its folder, or its server's address.
    vault: String,
    /// When it was last looked at.
    seen: Timestamp,
    /// When it was last saved to the vault, if it was.
    saved: Option<Timestamp>,
    /// It has something the vault doesn't.
    ahead: bool,
    reader: Reader,
}

pub(crate) fn drafts() -> Option<PathBuf> {
    global::dir().map(|d| d.join("sessions"))
}

/// Forgets a vault's drafts, once its history is off.
pub(crate) fn drop_drafts(vault: &str) {
    let Some(folder) = drafts() else { return };
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if read_draft(&entry.path()).is_some_and(|d| d.vault == vault) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Brings a session's record up to date from what Claude Code gave a hook.
/// Problems are only warned about: they're no reason to hold up an agent.
/// Returns the record when it may have a lesson to ask about.
pub(crate) fn hook(cli: &Cli, input: &str, ended: bool) -> Option<Lead> {
    let input: Value = serde_json::from_str(input).ok()?;
    let Kept { location, settings } = crate::memory::kept(cli, &folder_of(&input)?)?;
    if !settings.history {
        return None;
    }
    let lead = match follow(&global::place(&location), &input, ended) {
        Ok(lead) => lead?,
        Err(err) => {
            output::warn(format_args!("kb: couldn't record this session: {err}"));
            return None;
        }
    };
    // Already going on because of a Stop hook: asking again would never let
    // it finish.
    let again = input.get("stop_hook_active").and_then(Value::as_bool) == Some(true);
    (settings.memory && !ended && !again && crate::lesson::someone_is_there()).then_some(lead)
}

/// The folder a session is in.
fn folder_of(input: &Value) -> Option<PathBuf> {
    let given = input.get("cwd").and_then(Value::as_str).map(PathBuf::from);
    given.or_else(|| std::env::current_dir().ok())
}

fn follow(vault: &str, input: &Value, ended: bool) -> Result<Option<Lead>, CliError> {
    let Some(folder) = drafts() else {
        return Ok(None);
    };
    let text = |key: &str| input.get(key).and_then(Value::as_str);
    let (Some(session), Some(transcript)) = (text("session_id"), text("transcript_path")) else {
        return Ok(None);
    };
    // It names a file.
    if session.is_empty() || !session.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Ok(None);
    }
    let io = |path: &Path, source| {
        CliError::from(Error::Io {
            path: path.into(),
            source,
        })
    };
    std::fs::create_dir_all(&folder).map_err(|e| io(&folder, e))?;
    let own = folder.join(format!("{session}.json"));
    let now = kb_core::clock::now();
    let mut draft = match read_draft(&own) {
        Some(draft) => draft,
        None => Draft {
            transcript: transcript.into(),
            vault: vault.to_string(),
            seen: now,
            saved: None,
            ahead: false,
            reader: Reader::new(session, CLAUDE, &crate::run::machine()),
        },
    };
    if draft.vault != vault {
        // The folder saves elsewhere now.
        draft.vault = vault.to_string();
        draft.ahead = !draft.reader.record.is_empty();
    }
    draft.transcript = transcript.into();
    look(&mut draft).map_err(|e| io(&draft.transcript, e))?;
    draft.seen = now;
    if draft.ahead && (ended || draft.saved.is_none_or(|at| now.duration_since(at) >= EVERY)) {
        save(&draft.vault, std::slice::from_ref(&draft.reader.record))?;
        draft.saved = Some(now);
        draft.ahead = false;
    }
    if ended {
        let _ = std::fs::remove_file(&own);
    } else {
        write_draft(&own, &draft).map_err(|e| io(&own, e))?;
    }
    sweep(&folder, &own, now);
    Ok(Some(Lead {
        vault: draft.vault,
        record: draft.reader.record,
    }))
}

/// What to tell the agent about the prompt it was just given: an earlier
/// session that it picks up, once in a session. Most often nothing.
pub(crate) fn speak(cli: &Cli, input: &str) -> Option<String> {
    let input: Value = serde_json::from_str(input).ok()?;
    let folder = folder_of(&input)?;
    let Kept { location, settings } = crate::memory::kept(cli, &folder)?;
    if !settings.speak {
        return None;
    }
    let text = |key: &str| input.get(key).and_then(Value::as_str);
    let (prompt, session) = (text("prompt")?, text("session_id")?);
    if prompt.starts_with('/') {
        return None;
    }
    let repo = kb_core::memory::Place::of(&folder).map(|p| p.repo);
    let found = match open_vault(&global::place(&location)).ok()? {
        Target::Folder(vault) => vault.related_session(prompt, repo.as_deref(), session).ok()?,
        Target::Http(client) => client
            .ask(Command::History(HistoryArgs {
                prompt: Some((prompt.into(), repo, session.into())),
                ..HistoryArgs::default()
            }))
            .ok()?,
    }?;
    let told = drafts()?.join("told");
    let line = format!("{session} {}", found.shown.id);
    let before = std::fs::read_to_string(&told).unwrap_or_default();
    if before.lines().any(|l| l == line) {
        return None;
    }
    let _ = std::fs::create_dir_all(told.parent()?);
    let kept: Vec<&str> = before.lines().rev().take(200).collect();
    let kept: Vec<&str> = kept.into_iter().rev().chain([line.as_str()]).collect();
    let _ = std::fs::write(&told, kept.join("\n"));
    Some(remark(&found))
}

/// Two lines about an earlier session.
fn remark(found: &Related) -> String {
    const LONG: usize = 280;
    let short = |text: &str| {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let cut: String = text.chars().take(LONG).collect();
        if cut.len() < text.len() {
            format!("{cut}…")
        } else {
            cut
        }
    };
    let Shown { id, session, .. } = &found.shown;
    let mut out = format!(
        "Knowledge Base history: a session on {}{} may bear on this ({}).",
        days(session.started, session.ended),
        session.repo.as_ref().map(|r| format!(" in {r}")).unwrap_or_default(),
        short(&found.because),
    );
    if let Some(said) = &session.said {
        out.push_str(&format!(" It ended: \"{}\"", short(said)));
    }
    let more = match found.more {
        0 => String::new(),
        n => format!(" {} like it.", count(n, "more session")),
    };
    out.push_str(&format!(
        "\n`kb history --show {id}` has the rest.{more} Check it before you rely on it."
    ));
    out
}

/// Reads what a session's file has gained.
fn look(draft: &mut Draft) -> std::io::Result<()> {
    let before = draft.reader.record.clone();
    draft.reader.read(&draft.transcript)?;
    draft.ahead |= draft.reader.record != before && !draft.reader.record.is_empty();
    Ok(())
}

fn read_draft(path: &Path) -> Option<Draft> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_draft(path: &Path, draft: &Draft) -> std::io::Result<()> {
    // Whole or not at all, since another hook may be reading it.
    let new = path.with_extension("new");
    std::fs::write(&new, serde_json::to_vec(draft).unwrap_or_default())?;
    std::fs::rename(new, path)
}

/// Saves what other sessions left behind: those that nobody has looked at
/// for a while, most often because their terminal was closed.
fn sweep(folder: &Path, own: &Path, now: Timestamp) {
    let Ok(global) = Global::open() else { return };
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path == own || path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Some(mut draft) = read_draft(&path) else {
            let _ = std::fs::remove_file(&path);
            continue;
        };
        if now.duration_since(draft.seen) < EVERY {
            continue;
        }
        if !global.settings_for(&global.at(&draft.vault)).is_ok_and(|s| s.history) {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        let _ = look(&mut draft);
        let done = !draft.ahead || save(&draft.vault, std::slice::from_ref(&draft.reader.record)).is_ok();
        if done || now.duration_since(draft.seen) > GIVE_UP {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Opens the vault a draft goes to.
pub(crate) fn open_vault(vault: &str) -> Result<Target, CliError> {
    let global = Global::open()?;
    let location = global.at(vault);
    let actor = crate::run::actor(Some(CLAUDE));
    crate::run::open_at(location, Some(&global), false, actor)
}

/// Saves records in a vault. Says how many were new or changed.
fn save(vault: &str, records: &[Session]) -> Result<usize, CliError> {
    match open_vault(vault)? {
        Target::Folder(vault) => Ok(vault.record_sessions(records)?),
        Target::Http(client) => {
            let mut saved = 0;
            for batch in records.chunks(BATCH) {
                let command = Command::History(HistoryArgs {
                    keep: batch.to_vec(),
                    ..HistoryArgs::default()
                });
                let reply = client.send(command, true, false, Vec::new())?;
                if reply.code != 0 {
                    return Err(CliError::Remote(reply.stderr.trim().into()));
                }
                let said: Value = serde_json::from_slice(&reply.stdout).unwrap_or_default();
                saved += said["recorded"].as_u64().unwrap_or_default() as usize;
            }
            Ok(saved)
        }
    }
}

/// `kb history`.
pub(crate) fn command(cli: &Cli) -> Result<(), CliError> {
    let mut cli = cli.clone();
    let Command::History(args) = &mut cli.command else {
        return Ok(());
    };
    if args.words == ["import"] {
        return import(&cli);
    }
    // Days are read here, by this computer's clock.
    if args.day.is_none() && args.since.is_none() {
        let (days, rest) = sessions::take_days(&args.words.join(" "), today());
        if let Some((from, to)) = days {
            args.day = Some(format!("{from}..{to}"));
            args.words = vec![rest];
        }
    }
    let answers = args.show.is_none() && args.delete.is_none();
    match crate::memory::open(&cli)? {
        Target::Folder(vault) => crate::run::with_vault(&vault, &cli.command, cli.json),
        Target::Http(client) if answers && !cli.json => {
            print(&client.ask::<Answer>(cli.command.clone())?);
            Ok(())
        }
        Target::Http(client) => client.run(&cli),
    }
}

fn today() -> Date {
    kb_core::clock::zoned_now().date()
}

fn ask(args: &HistoryArgs) -> Result<Ask, CliError> {
    let read = |text: &String| {
        sessions::days(text, today()).ok_or_else(|| {
            CliError::from(Error::Invalid(format!(
                "`{text}` isn't a day. Write it like dec 19, 2026-12-19, yesterday or last week."
            )))
        })
    };
    let day = args.day.as_ref().map(read).transpose()?;
    let since = args.since.as_ref().map(read).transpose()?;
    Ok(Ask {
        text: args.words.join(" "),
        topics: args.topic.clone(),
        from: day.or(since).map(|d| d.0),
        to: day.map(|d| d.1),
        agent: args.by.clone(),
        repo: args.repo.clone().map(crate::memory::repo_id),
        show: match (args.failures, args.tickets) {
            (true, _) => Some(Show::Problems),
            (_, true) => Some(Show::Tickets),
            _ => None,
        },
        limit: args.limit,
    })
}

/// The parts of `kb history` that work on a vault.
pub(crate) fn on_vault(vault: &Vault, args: &HistoryArgs, json: bool) -> Result<(), CliError> {
    if !args.keep.is_empty() {
        let recorded = vault.record_sessions(&args.keep)?;
        output::json(&json!({ "recorded": recorded }));
    } else if let Some((prompt, repo, own)) = &args.prompt {
        output::json(&vault.related_session(prompt, repo.as_deref(), own)?);
    } else if !args.same.is_empty() {
        output::json(&vault.same_errors(&args.same)?);
    } else if let Some(id) = &args.delete {
        let id = vault.forget_session(id)?;
        if json {
            output::json(&json!({ "deleted": id }));
        } else if vault.is_dry_run() {
            output::line(format_args!("Would delete {id}."));
        } else {
            output::line(format_args!(
                "Deleted {id}. It's still in the vault's past: git keeps what was committed."
            ));
        }
    } else if let Some(id) = &args.show {
        let (id, session) = vault.session(id)?;
        if json {
            output::json(&Shown::new(id, session));
        } else {
            output::line(session.to_markdown().trim_end());
        }
    } else {
        for id in vault.unreadable_sessions()? {
            output::warn(format_args!(
                "kb: {}/{id}.md isn't a record kb can read, so it's left out.",
                sessions::SESSIONS_DIR
            ));
        }
        let answer = vault.ask_history(&ask(args)?)?;
        if json {
            output::json(&answer);
        } else {
            print(&answer);
        }
    }
    Ok(())
}

fn date(at: Timestamp) -> Date {
    at.to_zoned(kb_core::clock::time_zone()).date()
}

/// `Dec 19`, with the year when it isn't this one.
pub(crate) fn day(date: Date) -> String {
    let form = if date.year() == today().year() {
        "%b %-d"
    } else {
        "%b %-d, %Y"
    };
    date.strftime(form).to_string()
}

pub(crate) fn count(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// What a question was about, in words: ` about ci and musl on Dec 19`.
fn about(answer: &Answer) -> String {
    let u = &answer.understood;
    let things: Vec<&str> = u
        .topics
        .iter()
        .chain(&u.tickets)
        .chain(&u.words)
        .map(String::as_str)
        .collect();
    let mut out = match things.split_last() {
        None => String::new(),
        Some((one, [])) => format!(" about {one}"),
        Some((last, rest)) => format!(" about {} and {last}", rest.join(", ")),
    };
    match (u.from, u.to) {
        (Some(from), Some(to)) if from == to => out.push_str(&format!(" on {}", day(from))),
        (Some(from), Some(to)) => out.push_str(&format!(" from {} to {}", day(from), day(to))),
        (Some(from), None) => out.push_str(&format!(" since {}", day(from))),
        _ => {}
    }
    out
}

/// What an answer amounts to, in a sentence or two.
fn upshot(answer: &Answer) -> String {
    let Some(since) = answer.since else {
        return "Nothing is recorded in this vault yet.".into();
    };
    let what = match answer.understood.show {
        Show::Sessions => "session",
        Show::Problems => "error",
        Show::Tickets => "ticket",
    };
    let mut out = if answer.is_empty() {
        format!("Nothing recorded{}.", about(answer))
    } else if answer.total == 0 {
        format!("No error recorded{}, but these sessions were.", about(answer))
    } else {
        format!("{}{}.", count(answer.total, what), about(answer))
    };
    if listed(answer) < answer.total {
        out.push_str(&format!(" Only {} are listed.", listed(answer)));
    }
    if answer.total > 0 && !answer.problems.is_empty() && !answer.sessions.is_empty() {
        let more = count(answer.sessions.len(), "more session");
        out.push_str(&format!(" {more} about it, with no error recorded."));
    }
    if !answer.understood.in_no_record.is_empty() {
        out.push_str(&format!(
            " No record has {}.",
            answer.understood.in_no_record.join(" or ")
        ));
    }
    out.push_str(&format!(
        " History has {}, the first on {}.",
        count(answer.recorded, "session"),
        day(since)
    ));
    out
}

/// How many of what was asked for are in the answer.
fn listed(answer: &Answer) -> usize {
    match answer.understood.show {
        Show::Sessions => answer.sessions.len(),
        Show::Problems => answer.problems.len(),
        Show::Tickets => answer.tickets.len(),
    }
}

fn print(answer: &Answer) {
    output::line(upshot(answer));
    for problem in &answer.problems {
        output::line("");
        print_problem(problem);
    }
    for ticket in &answer.tickets {
        output::line("");
        print_ticket(ticket);
    }
    if !answer.problems.is_empty() && !answer.sessions.is_empty() {
        output::line("\nAlso about it, with no error recorded:");
    }
    for shown in &answer.sessions {
        output::line("");
        print_session(shown);
    }
    let closest = if answer.is_empty() { &answer.closest[..] } else { &[] };
    if !closest.is_empty() {
        output::line("\nThe closest records, which may be about something else:");
    }
    for shown in closest {
        output::line("");
        print_session(shown);
    }
    if listed(answer) < answer.total {
        output::line(
            "
--limit shows more.",
        );
    }
}

fn days(first: Timestamp, last: Timestamp) -> String {
    let (first, last) = (date(first), date(last));
    if first == last {
        day(first)
    } else {
        format!("{} to {}", day(first), day(last))
    }
}

fn committed(commits: &[CommitMade], word: &str) {
    for commit in commits {
        output::line(format_args!("    {word}: {} {}", commit.id, commit.summary));
    }
}

fn print_problem(problem: &Problem) {
    output::line(&problem.error);
    for line in &problem.more {
        output::line(format_args!("    {line}"));
    }
    let mut about = vec![count(problem.times, "time"), days(problem.first, problem.last)];
    about.extend(problem.repos.iter().cloned());
    output::line(format_args!("    {}", about.join(", ")));
    output::line(format_args!("    from: {}", problem.command));
    committed(&problem.committed_after, "committed after");
    output::line(format_args!("    in: {}", problem.sessions.join(", ")));
}

fn print_ticket(ticket: &Ticket) {
    output::line(format_args!("{}  {}", ticket.ticket, days(ticket.first, ticket.last)));
    if let Some(asked) = &ticket.asked {
        output::line(format_args!("    asked: {asked}"));
    }
    output::line(format_args!("    in: {}", ticket.sessions.join(", ")));
}

fn print_session(shown: &Shown) {
    const ASKED: usize = 4;
    const ERRORS: usize = 3;
    let Shown { id, session, .. } = shown;
    let mut about = vec![days(session.started, session.ended)];
    about.extend(session.repo.clone());
    about.push(format!("{} on {}", session.agent, session.machine));
    output::line(format_args!("{id}  {}", about.join(", ")));
    for asked in session.asked.iter().take(ASKED) {
        output::line(format_args!("    asked: {}", asked.text));
    }
    let more = session.asked.len().saturating_sub(ASKED) + session.more_asked;
    if more > 0 {
        output::line(format_args!("    and {more} more; `kb history --show {id}` has them"));
    }
    committed(&session.commits, "committed");
    for failure in session.failures.iter().take(ERRORS) {
        output::line(format_args!("    error: {}", failure.error));
    }
    if session.failures.len() > ERRORS {
        output::line(format_args!(
            "    and {}",
            count(session.failures.len() - ERRORS, "more error")
        ));
    }
    if !session.tickets.is_empty() {
        output::line(format_args!("    tickets: {}", session.tickets.join(", ")));
    }
}

/// `kb history import`: the sessions Claude Code still has on this computer.
fn import(cli: &Cli) -> Result<(), CliError> {
    let Command::History(args) = &cli.command else {
        return Ok(());
    };
    // Says so when nothing is kept here.
    crate::memory::open(cli)?;
    let global = Global::open()?;
    let here = std::env::current_dir().map_err(CliError::CurrentDir)?;
    let location = crate::memory::locate(cli, &global, &here)?;
    let vault = location.as_ref().map(global::place).unwrap_or_default();
    if !location.is_some_and(|l| global.settings_for(&l).is_ok_and(|s| s.history)) {
        let why = "history is off for this vault. `kb memory on history` turns it on.";
        return Err(Error::Refused(why.into()).into());
    }
    let mut elsewhere = 0;
    let only = args.repo.clone().map(crate::memory::repo_id);
    let since = ask(args)?.from;
    let mut found: Vec<Session> = Vec::new();
    for path in claude_sessions() {
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let mut reader = Reader::new(id, CLAUDE, &crate::run::machine());
        if reader.read(&path).is_err() || reader.record.is_empty() {
            continue;
        }
        // A session belongs where its folder's agents save now.
        let folder = reader.folder().unwrap_or(&here);
        let to = crate::memory::locate(cli, &global, folder).ok().flatten();
        let ours = to.is_some_and(|l| global::place(&l) == vault);
        let session = reader.record;
        if only.is_none() || session.repo == only {
            if ours {
                found.push(session);
            } else {
                elsewhere += 1;
            }
        }
    }
    found.retain(|s| since.is_none_or(|day| date(s.ended) >= day));
    let mut repos: BTreeMap<&str, usize> = BTreeMap::new();
    for session in &found {
        *repos
            .entry(session.repo.as_deref().unwrap_or("no repository"))
            .or_default() += 1;
    }
    let mut repos: Vec<(&str, usize)> = repos.into_iter().collect();
    repos.sort_by_key(|(name, n)| (std::cmp::Reverse(*n), *name));
    let first = found.iter().map(|s| date(s.started)).min();
    let saved = if args.yes && !cli.dry_run {
        Some(save(&vault, &found)?)
    } else {
        None
    };
    if cli.json {
        let repos: BTreeMap<&str, usize> = repos.into_iter().collect();
        output::json(
            &json!({ "found": found.len(), "first": first, "repositories": repos, "vault": vault, "recorded": saved, "elsewhere": elsewhere }),
        );
        return Ok(());
    }
    if elsewhere > 0 {
        output::line(format_args!(
            "Left out {} from folders that save to another vault or to none.",
            count(elsewhere, "session")
        ));
    }
    let Some(first) = first else {
        output::line("There are no sessions on this computer to record in this vault.");
        return Ok(());
    };
    match saved {
        Some(saved) => output::line(format_args!(
            "Recorded {} in {vault}. {} were there already.",
            count(saved, "session"),
            found.len() - saved
        )),
        None => {
            output::line(format_args!(
                "Found {} since {}:",
                count(found.len(), "session"),
                day(first)
            ));
            for (name, n) in repos {
                output::line(format_args!("    {n:>5}  {name}"));
            }
            output::line(format_args!(
                "They'd be recorded in {vault}. Add --yes to do it, or --repo or --since for only some of them."
            ));
        }
    }
    Ok(())
}

/// Claude Code's session files, one per session, in a folder for each
/// folder it ran in.
fn claude_sessions() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let root = match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => match home {
            Some(home) => PathBuf::from(home).join(".claude"),
            None => return Vec::new(),
        },
    };
    let inside = |dir: PathBuf| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut out: Vec<PathBuf> = inside(root.join("projects"))
        .flat_map(inside)
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        // A helper's file, whose words aren't the person's.
        .filter(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("agent-")))
        .collect();
    out.sort();
    out
}

/// What `kb mcp` tells an agent about history while it's on.
pub(crate) const INSTRUCTIONS: &str = " This person keeps a history of what agents did. When they ask what was done, asked, hit or fixed before, on a day or about something, or which tickets there were, call `past_sessions` rather than answer from memory. Answer only from what it returns, with the days, and when it's empty say nothing is recorded.";

/// The `past_sessions` tool.
pub(crate) fn tool(vault: &Vault, args: &Value) -> Result<Value, CliError> {
    let show = match crate::mcp::optional(args, "show").as_deref() {
        None => None,
        Some("sessions") => Some(Show::Sessions),
        Some("problems") => Some(Show::Problems),
        Some("tickets") => Some(Show::Tickets),
        Some(other) => {
            return Err(Error::Invalid(format!("`{other}` can't be shown. Use sessions, problems or tickets.")).into());
        }
    };
    let mut ask = ask(&HistoryArgs {
        words: crate::mcp::optional(args, "about").into_iter().collect(),
        topic: crate::mcp::strings(args, "topics"),
        day: crate::mcp::optional(args, "day"),
        since: crate::mcp::optional(args, "since"),
        by: crate::mcp::optional(args, "agent"),
        repo: crate::mcp::optional(args, "repository"),
        limit: args.get("limit").and_then(Value::as_u64).map_or(LIMIT, |n| n as usize),
        ..HistoryArgs::default()
    })?;
    ask.show = show;
    let answer = vault.ask_history(&ask)?;
    let mut value = json!({ "upshot": upshot(&answer) });
    if let (Value::Object(value), Ok(Value::Object(rest))) = (&mut value, serde_json::to_value(&answer)) {
        value.extend(rest);
    }
    Ok(value)
}

/// The tool that's there while history is on.
pub(crate) fn tools() -> Vec<Value> {
    let topics: Vec<&str> = sessions::all_topics().collect();
    let text = json!({ "type": "string" });
    vec![json!({
        "name": "past_sessions",
        "title": "Past sessions",
        "description": "What agents did in earlier sessions, from records kb made of each one: what the person asked, commits, pull requests, tickets, and errors with the command that gave them. Use it for questions like what an agent was doing on a day, what a past bug was, all the infra bugs, or which tickets came up. `problems` groups the same error over all its days, and `committed_after` is what was committed next, which may or may not be the fix. `total` is how many there are, and `since` the day the records start. When nothing fits, try once more with the words an error or a commit would use, or by topic or day; then say nothing is recorded. `closest` holds near misses, which can be an earlier or later part of the same thing or something else entirely: read them, and only use one that plainly answers. Say days from `days`; other times are UTC. Not for notes (`search`) or for what was learned (`recall`).",
        "inputSchema": { "type": "object", "properties": {
            "about": { "type": "string", "description": "Words, names, an error or a ticket, as the person said them." },
            "topics": { "type": "array", "items": { "enum": topics } },
            "day": { "type": "string", "description": "A day or days: `dec 19`, `yesterday`, `last week` or 2026-12-01..2026-12-19." },
            "since": { "type": "string", "description": "From this day on." },
            "show": { "enum": ["sessions", "problems", "tickets"], "description": "What to list. Read from `about` when left out." },
            "agent": text, "repository": text,
            "limit": { "type": "integer", "minimum": 1 }
        } },
        "annotations": { "readOnlyHint": true, "openWorldHint": false },
    })]
}
