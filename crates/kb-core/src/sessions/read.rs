//! Reading a session's own file into its record, a part at a time: a
//! session file grows to many megabytes, and this runs after every turn.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::record::{Asked, CommitMade, Failure, Session};
use super::topics::topics;
use crate::memory::{Place, one_line, redact};

/// A long session keeps some of each day.
const MAX_ASKED_A_DAY: usize = 15;
const MAX_ASKED: usize = 90;
const MAX_FAILURES: usize = 40;
const MAX_FILES: usize = 40;
/// The first thing asked says most about a session, so it's kept longest.
const FIRST_ASKED: usize = 400;
const LATER_ASKED: usize = 200;
const SAID: usize = 800;
const ERROR: usize = 200;
const COMMAND: usize = 120;
/// How many other lines of a failed command's output are kept.
const MORE: usize = 2;

/// Words that look like tickets and aren't.
const NOT_TICKETS: &[&str] = &[
    "UTF",
    "SHA",
    "ISO",
    "RFC",
    "CVE",
    "GPT",
    "HTTP",
    "TLS",
    "MD",
    "AES",
    "RSA",
    "IPV",
    "ES",
    "WCAG",
    "COVID",
    "PEP",
    "MIGRATION",
    "STEP",
    "PHASE",
    "PART",
    "PORT",
    "ERROR",
    "LINE",
    "VERSION",
    "TOP",
    "JAN",
    "FEB",
    "MAR",
    "APR",
    "MAY",
    "JUN",
    "JUL",
    "AUG",
    "SEP",
    "OCT",
    "NOV",
    "DEC",
];

/// A record in the making, and how far the session's file was read.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reader {
    pub record: Session,
    read_to: u64,
    /// Commands whose output hasn't come yet, by the call's id.
    #[serde(default)]
    waiting: BTreeMap<String, String>,
    #[serde(default)]
    commands: Vec<String>,
    /// When the line being read was written.
    #[serde(skip)]
    now: Timestamp,
    /// Where it runs, for telling the repository and shortening paths.
    #[serde(default)]
    folder: Option<PathBuf>,
}

impl Reader {
    pub fn new(session: &str, agent: &str, machine: &str) -> Reader {
        Reader {
            record: Session {
                session: session.into(),
                agent: agent.into(),
                machine: machine.into(),
                started: Timestamp::MAX,
                ended: Timestamp::MIN,
                repo: None,
                branch: None,
                topics: Vec::new(),
                tickets: Vec::new(),
                pulls: Vec::new(),
                commits: Vec::new(),
                failures: Vec::new(),
                files: Vec::new(),
                asked: Vec::new(),
                more_asked: 0,
                said: None,
                other: BTreeMap::new(),
            },
            read_to: 0,
            waiting: BTreeMap::new(),
            commands: Vec::new(),
            now: Timestamp::default(),
            folder: None,
        }
    }

    /// Where the session last ran.
    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// Reads what a Claude Code session file has gained since last time. A
    /// line still being written is left for the next.
    pub fn read(&mut self, path: &Path) -> std::io::Result<()> {
        let mut file = std::fs::File::open(path)?;
        if file.metadata()?.len() < self.read_to {
            // Not the file it was.
            let (session, agent, machine) = (&self.record.session, &self.record.agent, &self.record.machine);
            *self = Reader::new(session, agent, machine);
        }
        file.seek(SeekFrom::Start(self.read_to))?;
        let mut file = BufReader::new(file);
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = file.read_until(b'\n', &mut line)?;
            if read == 0 || line.last() != Some(&b'\n') {
                break;
            }
            self.read_to += read as u64;
            if let Ok(entry) = serde_json::from_slice::<Value>(&line) {
                self.entry(&entry);
            }
        }
        self.finish();
        Ok(())
    }

    fn entry(&mut self, entry: &Value) {
        let kind = entry.get("type").and_then(Value::as_str).unwrap_or_default();
        // A helper agent's own talk isn't the person's.
        let flag = |key: &str| entry.get(key).and_then(Value::as_bool) == Some(true);
        if !matches!(kind, "user" | "assistant") || flag("isSidechain") || flag("isMeta") {
            return;
        }
        if let Some(at) = entry
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(|t| t.parse().ok())
        {
            self.now = at;
            self.record.started = self.record.started.min(at);
            self.record.ended = self.record.ended.max(at);
        }
        let text = |key: &str| entry.get(key).and_then(Value::as_str).filter(|t| !t.is_empty());
        if let Some(folder) = text("cwd") {
            self.folder = Some(folder.into());
        }
        if let Some(branch) = text("gitBranch").filter(|b| *b != "HEAD") {
            self.record.branch = Some(branch.into());
        }
        match entry.pointer("/message/content") {
            Some(Value::String(text)) if kind == "user" => self.asked(text),
            Some(Value::Array(items)) => {
                for item in items {
                    self.item(kind, item);
                }
            }
            _ => {}
        }
    }

    fn item(&mut self, kind: &str, item: &Value) {
        let text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default();
        match (kind, text("type")) {
            ("user", "text") => self.asked(text("text")),
            ("assistant", "text") => {
                let said = text("text").trim();
                if !said.is_empty() {
                    self.record.said = Some(said.to_string());
                }
            }
            ("assistant", "tool_use") => {
                let input = |key: &str| item.pointer(&format!("/input/{key}")).and_then(Value::as_str);
                if let Some(command) = input("command") {
                    self.waiting.insert(text("id").into(), redact(command));
                }
                let changes = matches!(text("name"), "Edit" | "Write" | "MultiEdit" | "NotebookEdit");
                if let Some(file) = input("file_path").or(input("notebook_path")).filter(|_| changes) {
                    self.changed(file);
                }
            }
            ("user", "tool_result") => {
                let Some(command) = self.waiting.remove(text("tool_use_id")) else {
                    return;
                };
                let output = match item.get("content") {
                    Some(Value::String(text)) => text.clone(),
                    Some(Value::Array(parts)) => {
                        let parts = parts.iter().filter_map(|p| p.get("text").and_then(Value::as_str));
                        parts.collect::<Vec<_>>().join("\n")
                    }
                    _ => String::new(),
                };
                let failed = item.get("is_error").and_then(Value::as_bool) == Some(true);
                self.ran(&command, &output, failed);
            }
            _ => {}
        }
    }

    fn asked(&mut self, text: &str) {
        let text = text.trim();
        // What the app adds around the person's words.
        if text.is_empty() || text.starts_with(['<', '[']) || text.starts_with("Caveat:") {
            return;
        }
        self.names(text);
        let day = |at: Timestamp| at.to_zoned(crate::clock::time_zone()).date();
        let today = self.record.asked.iter().filter(|a| day(a.at) == day(self.now)).count();
        if self.record.asked.len() >= MAX_ASKED || today >= MAX_ASKED_A_DAY {
            self.record.more_asked += 1;
            return;
        }
        let most = if self.record.asked.is_empty() {
            FIRST_ASKED
        } else {
            LATER_ASKED
        };
        self.record.asked.push(Asked {
            at: self.now,
            text: short(text, most),
        });
    }

    /// Tickets and pull requests a text names.
    fn names(&mut self, text: &str) {
        for ticket in tickets(text) {
            push_new(&mut self.record.tickets, ticket);
        }
        for pull in pulls(text) {
            push_new(&mut self.record.pulls, pull);
        }
    }

    fn changed(&mut self, file: &str) {
        let short = self
            .folder
            .as_deref()
            .and_then(|f| Path::new(file).strip_prefix(f).ok())
            .map_or(file.to_string(), |f| f.to_string_lossy().replace('\\', "/"));
        if self.record.files.len() < MAX_FILES {
            push_new(&mut self.record.files, short);
        }
    }

    fn ran(&mut self, command: &str, output: &str, failed: bool) {
        self.commands.push(short(command, COMMAND));
        for line in output.lines() {
            if let Some(commit) = commit_made(line, self.now).filter(|_| command.contains("commit")) {
                self.names(&commit.summary);
                if !self.record.commits.iter().any(|c| c.id == commit.id) {
                    self.record.commits.push(commit);
                }
            }
        }
        if command.contains("gh pr create") {
            self.names(output);
        }
        // A failed CI job is read through a command that itself works.
        let log = command.contains("--log") || command.contains("/logs");
        if !failed && !log {
            return;
        }
        let mut lines = error_lines(output).into_iter();
        let Some(error) = lines.next() else { return };
        let same_as = signature(&error);
        if let Some(known) = self.record.failures.iter_mut().find(|f| f.same_as == same_as) {
            known.times += 1;
        } else if self.record.failures.len() < MAX_FAILURES {
            self.record.failures.push(Failure {
                at: self.now,
                error: short(&error, ERROR),
                more: lines.map(|l| short(&l, ERROR)).collect(),
                command: short(command, COMMAND),
                times: 1,
                same_as,
            });
        }
    }

    fn finish(&mut self) {
        if let Some(place) = self.folder.as_deref().and_then(Place::of) {
            self.record.repo = Some(place.repo);
        }
        if let Some(branch) = self.record.branch.clone() {
            self.names(&branch.to_uppercase());
        }
        if let Some(said) = &self.record.said {
            self.record.said = Some(cut(&redact(said), SAID));
        }
        let record = &self.record;
        let words = record.asked.iter().map(|a| &a.text).chain(
            record
                .failures
                .iter()
                .flat_map(|f| f.more.iter().chain([&f.error, &f.command])),
        );
        let words = words
            .chain(record.commits.iter().map(|c| &c.summary))
            .map(String::as_str);
        let touched = record.files.iter().chain(&self.commands).map(String::as_str);
        self.record.topics = topics(words, touched);
    }
}

fn push_new(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// Text on one line without secrets, cut to `most` characters.
fn short(text: &str, most: usize) -> String {
    cut(&one_line(&redact(text)), most)
}

fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    let start: String = text.chars().take(most - 1).collect();
    format!("{}…", start.trim_end())
}

/// `[main 8af956a] CI: keep …`, as git says when it commits.
fn commit_made(line: &str, at: Timestamp) -> Option<CommitMade> {
    let (place, summary) = line.trim().strip_prefix('[')?.split_once("] ")?;
    let id = place.rsplit(' ').next()?;
    let hex = (7..=40).contains(&id.len()) && id.chars().all(|c| c.is_ascii_hexdigit());
    (hex && place.contains(' ')).then(|| CommitMade {
        at,
        id: id.into(),
        summary: short(summary, ERROR),
    })
}

/// Tickets such as `SYNC-412`.
pub(super) fn tickets(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        let mut parts = word.split('-').peekable();
        while let Some(key) = parts.next() {
            let Some(number) = parts.peek() else { break };
            let is_key = (2..=10).contains(&key.len())
                && key.starts_with(|c: char| c.is_ascii_uppercase())
                && key.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
            let is_number = (1..=6).contains(&number.len()) && number.chars().all(|c| c.is_ascii_digit());
            if is_key && is_number && !NOT_TICKETS.contains(&key) {
                push_new(&mut out, format!("{key}-{number}"));
            }
        }
    }
    out
}

/// The addresses of GitHub pull requests in a text.
fn pulls(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || "()<>\"'`,".contains(c)) {
        let Some(rest) = word.strip_prefix("https://github.com/") else {
            continue;
        };
        let parts: Vec<&str> = rest.split('/').collect();
        if let [owner, repo, "pull", number, ..] = parts[..] {
            let number: String = number.chars().take_while(char::is_ascii_digit).collect();
            if !number.is_empty() {
                push_new(&mut out, format!("https://github.com/{owner}/{repo}/pull/{number}"));
            }
        }
    }
    out
}

/// The lines of a command's output that say what went wrong, the most
/// telling first.
pub(super) fn error_lines(output: &str) -> Vec<String> {
    const SIGNS: &[&[&str]] = &[
        &["panicked at", "error[", "fatal:", "timed out", "timeout"],
        &[
            "error:",
            "error ",
            "errors",
            "exception",
            "denied",
            "refused",
            "rejected",
            "not found",
            "not authorized",
            "no such",
            "cannot",
            "can't",
            "could not",
            "couldn't",
            "unable to",
            "out of memory",
            "killed",
            "mismatch",
            "conflict",
            "invalid",
            "multiple",
            "missing",
        ],
        &["failed", "failure"],
    ];
    /// What a tool says when something it ran failed: true, and no help.
    const WRAPPERS: &[&str] = &[
        "0 failed",
        "0 errors",
        "make: ***",
        "npm err! code",
        "npm error code",
        "exited with",
        "exit status",
        "elifecycle",
        "for more information",
    ];
    let says_nothing = |line: &str| {
        let lower = line.to_lowercase();
        let words = lower
            .split(|c: char| !c.is_alphabetic())
            .filter(|w| !w.is_empty())
            .count();
        // `1 failed, 2 passed in 1.30s`.
        let tally = lower.contains(" passed") && lower.contains(" failed") && words <= 6;
        tally
            || words < 2
            || ["0 failed", "0 errors", "process completed with exit code"]
                .iter()
                .any(|n| lower.contains(n))
    };
    let lines = output.lines().map(plain).filter(|l| l.chars().count() > 3);
    let lines: Vec<String> = lines.filter(|l| !says_nothing(l)).collect();
    let mut found: Vec<(usize, &String)> = Vec::new();
    for line in &lines {
        let lower = line.to_lowercase();
        let tier = SIGNS.iter().position(|signs| signs.iter().any(|s| lower.contains(s)));
        let Some(tier) = tier else { continue };
        let wrapper = WRAPPERS.iter().any(|w| lower.contains(w));
        if !found.iter().any(|(_, known)| *known == line) {
            found.push((if wrapper { SIGNS.len() } else { tier }, line));
        }
    }
    found.sort_by_key(|(tier, _)| *tier);
    // A wrapper's line only when there's nothing else.
    let telling = found.iter().filter(|(tier, _)| *tier < SIGNS.len()).count();
    found.truncate(telling.clamp(1, 1 + MORE));
    found.into_iter().map(|(_, line)| line.clone()).collect()
}

/// A line without colours, or the time and job a CI log starts it with.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            chars.by_ref().find(|c| c.is_ascii_alphabetic());
        } else if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    let line = out.rsplit('\t').next().unwrap_or_default().trim();
    let line = match line.split_once(' ') {
        Some((stamp, rest)) if stamp.parse::<Timestamp>().is_ok() => rest.trim(),
        _ => line,
    };
    // How GitHub Actions marks one.
    line.replacen("##[error]", "error: ", 1)
}

/// An error without what changes from one time to the next: numbers, ids,
/// quoted names and the folders in a path.
pub(super) fn signature(error: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    for word in error.split_whitespace() {
        let word = word.rsplit(['/', '\\']).next().unwrap_or(word);
        let word: String = word
            .chars()
            .filter(|c| c.is_alphabetic())
            .collect::<String>()
            .to_lowercase();
        if word.chars().count() > 1 {
            words.push(word);
        }
    }
    words.truncate(16);
    words.join(" ")
}

#[cfg(test)]
mod tests;
