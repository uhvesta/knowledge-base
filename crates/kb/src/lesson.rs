//! Lessons from errors that come back. When a session hits one that came up
//! on an earlier day, and no fact covers it, the Stop hook has the agent
//! show the person a lesson and ask. Nothing is saved without a yes.

use std::collections::{BTreeMap, BTreeSet};

use kb_core::memory::{Fact, Query, Recalled};
use kb_core::sessions::{Problem, Session};
use serde_json::json;

use crate::cli::{Command, HistoryArgs, MemoryCommand, RecallArgs};
use crate::history::{day, drafts, open_vault};
use crate::run::{CliError, Target};

/// Commands that look around. That a file wasn't there is no lesson.
const LOOKING: &str = "ls cat head tail grep rg find fd sed awk cd echo test which stat file wc sort jq diff cp mv rm \
    mkdir touch pwd tree sleep kill ps man curl kb";
/// Git's that change nothing outside the folder.
const GIT_LOOKING: &str = "status show log diff checkout switch branch blame grep ls-files rev-parse add stash";

/// A session with errors, and the vault its record goes to.
pub(crate) struct Lead {
    pub(crate) vault: String,
    pub(crate) record: Session,
}

/// Whether anyone is there to ask. An agent run by a script has nobody.
pub(crate) fn someone_is_there() -> bool {
    !std::env::var("CLAUDE_CODE_ENTRYPOINT").is_ok_and(|e| e.starts_with("sdk"))
}

/// The Stop hook's answer that has the agent ask, if there's a lesson to ask
/// about.
pub(crate) fn ask(lead: Lead) -> Option<String> {
    match find(&lead) {
        Ok(found) => {
            let problem = found?;
            note_asked(&problem);
            Some(json!({ "decision": "block", "reason": reason(&problem) }).to_string())
        }
        Err(err) => {
            crate::output::warn(format_args!("kb: couldn't look for errors that came back: {err}"));
            None
        }
    }
}

fn find(lead: &Lead) -> Result<Option<Problem>, CliError> {
    let mut own: BTreeMap<&str, _> = BTreeMap::new();
    for failure in lead.record.failures.iter().filter(|f| teaches(&f.command, &f.same_as)) {
        own.insert(&failure.same_as, failure);
    }
    if own.is_empty() {
        return Ok(None);
    }
    let same: Vec<String> = own.keys().map(ToString::to_string).collect();
    let target = open_vault(&lead.vault)?;
    let before: Vec<Problem> = match &target {
        Target::Folder(vault) => vault.same_errors(&same)?,
        Target::Http(client) => client.ask(Command::History(HistoryArgs {
            same,
            ..HistoryArgs::default()
        }))?,
    };
    let asked = already_asked();
    let this = lead.record.id();
    let mut back: Vec<Problem> = Vec::new();
    for mut problem in before {
        // This session may not be in the vault yet.
        if !problem.sessions.iter().any(|s| s[11..] == this[11..])
            && let Some(failure) = own.get(problem.same_as.as_str())
        {
            let today = failure.at.to_zoned(kb_core::clock::time_zone()).date();
            if !problem.days.contains(&today) {
                problem.days.push(today);
            }
            problem.sessions.insert(0, this.clone());
        }
        let times = problem.days.len();
        // On the second day, then the fourth, the eighth and so on.
        if times >= 2 && asked.get(&problem.same_as).is_none_or(|last| times >= last * 2) {
            back.push(problem);
        }
    }
    back.sort_by_key(|p| std::cmp::Reverse(p.days.len()));
    for problem in back {
        if !covered(&target, &problem, lead.record.repo.as_deref())? {
            return Ok(Some(problem));
        }
    }
    Ok(None)
}

/// Whether a fact already bears on the error.
fn covered(target: &Target, problem: &Problem, repo: Option<&str>) -> Result<bool, CliError> {
    // A lesson saved from this question is filed under the error.
    let facts: Vec<Fact> = match target {
        Target::Folder(vault) => vault.facts()?,
        Target::Http(client) => client.ask(Command::Memory {
            command: Some(MemoryCommand::Ls {
                state: None,
                repo: None,
            }),
        })?,
    };
    if facts.iter().any(|f| f.words.contains(&problem.same_as)) {
        return Ok(true);
    }
    // Versions, times and paths aren't what a lesson is about.
    let letters = |c: char| if c.is_alphabetic() { c } else { ' ' };
    let text: String = problem.error.chars().map(letters).collect();
    let found: Vec<Recalled> = match target {
        Target::Folder(vault) => vault.recall(&Query {
            text,
            repo: repo.map(str::to_string),
            kind: None,
            limit: 1,
        })?,
        Target::Http(client) => client.ask(Command::Recall(RecallArgs {
            words: vec![text],
            repo: repo.map(str::to_string),
            all: repo.is_none(),
            kind: None,
            limit: 1,
        }))?,
    };
    Ok(!found.is_empty())
}

/// Whether an error that comes back could be worth a lesson: it's from
/// something built, tested, run or shipped, and says enough to tell it.
fn teaches(command: &str, same_as: &str) -> bool {
    let has = |list: &str, word: &str| list.split_whitespace().any(|w| w == word);
    // The last command of a line is most often the one it's for.
    let last = command.split(['&', ';', '|']).map(str::trim).find(|c| {
        let first = c.split_whitespace().next().unwrap_or_default();
        !first.is_empty() && !has(LOOKING, first) && !first.contains('=')
    });
    let Some(last) = last else { return false };
    let mut words = last.split_whitespace();
    let looks = words.next() == Some("git") && words.next().is_some_and(|w| has(GIT_LOOKING, w));
    // A test's failed comparison is about that day's code.
    let compares = same_as.contains("assertion") || same_as.starts_with("assert ");
    !looks && !compares && same_as.split_whitespace().count() >= 3
}

fn reason(problem: &Problem) -> String {
    let days: BTreeSet<_> = problem.days.iter().copied().collect();
    let days: Vec<String> = days.into_iter().map(day).collect();
    let days = match days.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    };
    format!(
        "Knowledge Base: an error from this session has come up on {} days ({days}), and no lesson covers it: \"{}\", from `{}`. \
         The sessions are {}. Before you finish, ask the person whether to save a lesson. Show them the lesson word for word, as one plain \
         statement of what causes it and what to do, and the days it came up. Use only what this session or `kb history --show <session>` \
         shows; if the cause isn't known, say that. Then ask: \"Save this lesson?\" Save it with `remember` or `kb remember` only once \
         they've said yes, in the words they agreed to, with \"{}\" as `about`. If they say no or don't answer, save nothing.",
        problem.days.len(),
        problem.error,
        problem.command,
        problem.sessions.join(", "),
        problem.same_as,
    )
}

/// The errors a person was asked about, and on how many days each had come
/// up by then. In a file beside the drafts.
fn already_asked() -> BTreeMap<String, usize> {
    let read = drafts().and_then(|d| std::fs::read(d.join("asked")).ok());
    read.and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
}

fn note_asked(problem: &Problem) {
    let mut asked = already_asked();
    asked.insert(problem.same_as.clone(), problem.days.len());
    if let Some(folder) = drafts() {
        let _ = std::fs::write(folder.join("asked"), serde_json::to_vec(&asked).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_errors_from_real_work_teach() {
        let same = "error downloading connect timed out";
        for command in [
            "bazel test //...",
            "cd web && npm test",
            "gh run view 1 --log-failed | tail -50",
            "git push",
            "git commit -m x",
        ] {
            assert!(teaches(command, same), "{command}");
        }
        for command in [
            "cat nothing",
            "cd a && ls b",
            "git show abc",
            "grep -r x . | head",
            "X=1",
        ] {
            assert!(!teaches(command, same), "{command}");
        }
        assert!(!teaches("npm test", "error failed"));
    }
}
