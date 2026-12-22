//! Whether a prompt picks up something the records know, for telling an
//! agent unasked. It has to name a ticket, paste an error that's recorded,
//! or say that it goes back to something and what. Sharing words isn't
//! enough: most prompts share some with one session or another.

use super::ask::{Ask, Show, Shown, answer, is_problem_word, looks_for};
use super::dates;
use super::index::Found;
use super::read::{error_lines, signature, tickets};
use serde::{Deserialize, Serialize};

/// Ways of saying that something isn't new.
const BACK: &[&str] = &[
    "continue",
    "continuing",
    "back to",
    "is back",
    "are back",
    "came back",
    "pick up",
    "picking up",
    "left off",
    "leave off",
    "where were we",
    "where did we",
    "where are we",
    "resume",
    "again",
    "still",
    "last time",
    "last week",
    "yesterday",
    "the other day",
    "earlier",
    "keeps",
    "keep getting",
    "remember",
    "follow up",
    "follow-up",
    "finish the",
    "finish off",
    "rest of",
    "we did",
    "we had",
    "we hit",
    "that same",
    "the same",
    "another",
    "once more",
    "returned",
    "recurring",
];

/// A session that a prompt picks up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Related {
    /// What they have in common: a ticket, an error or words.
    pub because: String,
    pub shown: Shown,
    /// How many more sessions are like it.
    pub more: usize,
}

/// The newest session a prompt picks up, if one is. `own` is the session
/// it was typed in, which knows what it did.
pub(crate) fn related(records: &[Found], prompt: &str, repo: Option<&str>, own: &str) -> Option<Related> {
    let others = || records.iter().filter(|r| r.session.session != own);
    let first = |mut found: Vec<&Found>, because: String| {
        // This repository's before another's; they came newest first.
        found.sort_by_key(|f| f.session.repo.as_deref() != repo);
        let more = found.len().checked_sub(1)?;
        let best = found[0];
        Some(Related {
            because,
            shown: Shown::new(best.id.clone(), best.session.clone()),
            more,
        })
    };
    for ticket in tickets(&prompt.to_uppercase()) {
        let found: Vec<&Found> = others().filter(|r| r.session.tickets.contains(&ticket)).collect();
        if let Some(found) = first(found, ticket) {
            return Some(found);
        }
    }
    for line in error_lines(prompt) {
        let same = signature(&line);
        if same.split_whitespace().count() < 4 {
            continue;
        }
        let has = |r: &&Found| {
            let mut failures = r.session.failures.iter();
            failures.any(|f| f.same_as == same || f.more.iter().any(|m| signature(m) == same))
        };
        if let Some(found) = first(others().filter(has).collect(), line) {
            return Some(found);
        }
    }
    let (_, text) = dates::take(prompt, crate::clock::zoned_now().date());
    let lower = format!(
        " {} ",
        prompt.to_lowercase().replace(['\n', ',', '.', '?', '!', ':'], " ")
    );
    let back = BACK.iter().any(|b| lower.contains(&format!(" {b} ")));
    let problem = lower.split_whitespace().any(is_problem_word);
    if !back && !problem {
        return None;
    }
    let ask = Ask {
        text,
        limit: usize::MAX,
        show: Some(Show::Sessions),
        ..Ask::default()
    };
    // Going back to something takes two things that say what; a problem
    // that nobody says is an old one takes three.
    let telling = looks_for(records, &ask);
    if telling.len() < if back { 2 } else { 3 } {
        return None;
    }
    let ids: Vec<String> = answer(records, &ask).sessions.into_iter().map(|s| s.id).collect();
    // Every topic it names, since a prompt names few.
    let topics: Vec<&String> = telling
        .iter()
        .filter(|t| super::topics::all().any(|a| a == *t))
        .collect();
    let mut found: Vec<&Found> = Vec::new();
    for id in &ids {
        found.extend(others().find(|r| r.id == *id && (back || !r.session.failures.is_empty())));
        found.retain(|r| topics.iter().all(|t| r.session.topics.contains(t)));
    }
    first(found, telling.join(", "))
}
