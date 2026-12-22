//! Answering questions from the records: which sessions, which problems,
//! which tickets. Every answer is made of what's in the records, and says
//! how many there are and since when, so an empty one can be believed.

use std::collections::BTreeMap;

use jiff::Timestamp;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use super::dates;
use super::index::Found;
use super::read::tickets;
use super::record::{CommitMade, Session};
use super::topics::{is_infra, named, topics};
use crate::memory::{Class, terms};

/// How much of what was asked a record has to have in it.
const ENOUGH: f64 = 0.6;
/// And how much of the words that aren't topics, which tell one bug in CI
/// from the next.
const ENOUGH_WORDS: f64 = 0.5;
/// What the closest have in common with a question that nothing fits.
const CLOSE: f64 = 0.3;
const CLOSEST: usize = 3;

/// Words that ask for what went wrong.
const PROBLEMS: &str = "bug bugs error errors failure failures failed failing fails issue issues problem problems \
    flake flakes flaky crash crashes crashed broke broken outage outages incident incidents";
/// Words for something going wrong. An error has words of its own, so these
/// say what to list and aren't looked for.
const WENT_WRONG: &str = "dying died dies breaking breaks clashing clash rejecting throttling wrong red blew lost \
    stuck hanging hung hangs choking conflicting down up";
/// Words that ask for tickets.
const TICKETS: &str = "ticket tickets jira linear";
/// Words that say who asks or that they ask, not about what.
const ASKING: &str = "ai agent agents claude assistant bot doing did hit find found happened happening list all history \
    session sessions record records worked working work days day continue fix fixing fixed run ran runs recorded named \
    mentioned whats thats wheres hows story deal recap summary summarize show tell time times kept keeps saying ship \
    shipped finish finished cause caused ppl people guys remind remember recall again week happen happens app apps thing things stuff project touch touched someone dealt \
    dealing hitting broken wouldnt couldnt didnt doesnt cant dont wont isnt wasnt werent hasnt shouldnt havent im ive";

/// A question about what agents did.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    /// In the person's words: `infra bugs last week`, `SYNC-412`, `dec 19`.
    /// Days, topics, tickets and whether it's about problems are read from
    /// it, unless the fields below say.
    pub text: String,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub from: Option<Date>,
    #[serde(default)]
    pub to: Option<Date>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub show: Option<Show>,
    /// The most to list. The answer says how many there are in all.
    pub limit: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Show {
    Sessions,
    /// Errors, the same one on different days as one.
    Problems,
    Tickets,
}

/// How a question was read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Understood {
    pub show: Show,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Date>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<Date>,
    pub topics: Vec<String>,
    /// Tickets, or what they start with, such as `PLAT`.
    pub tickets: Vec<String>,
    /// The other words that were looked for.
    pub words: Vec<String>,
    /// Those of them, and of the topics, that no record has.
    pub in_no_record: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub understood: Understood,
    /// How many there are of what was asked for. The lists may hold fewer.
    pub total: usize,
    pub problems: Vec<Problem>,
    pub tickets: Vec<Ticket>,
    /// The sessions. When problems were asked for, those that fit but have
    /// no recorded error that does.
    pub sessions: Vec<Shown>,
    /// Sessions that nearly fit, which may well be about something else.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closest: Vec<Shown>,
    /// How many records the vault has, and the day of the first.
    pub recorded: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<Date>,
}

/// A session's record in an answer. When the question named days, only
/// what happened on them is in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    /// The record's name, as `kb history show` takes it.
    pub id: String,
    /// The days it was at work, by the clock here. Its times are in UTC.
    pub days: Vec<Date>,
    #[serde(flatten)]
    pub session: Session,
}

/// One error, however many days it came up on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    pub error: String,
    /// Other lines of the output that say what went wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<String>,
    pub command: String,
    /// How often it came up, in all sessions.
    pub times: usize,
    pub first: Timestamp,
    pub last: Timestamp,
    /// The days it came up on, by the clock here, oldest first.
    pub days: Vec<Date>,
    pub repos: Vec<String>,
    /// The sessions it came up in, newest first.
    pub sessions: Vec<String>,
    /// What the latest of them committed after it. Often the fix, but the
    /// records can't say.
    pub committed_after: Vec<CommitMade>,
    /// How the latest of them ended, in its agent's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_with: Option<String>,
    /// What makes it the same error: see `Failure`.
    pub same_as: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ticket {
    pub ticket: String,
    pub first: Timestamp,
    pub last: Timestamp,
    pub sessions: Vec<String>,
    /// What was asked when it first came up.
    pub asked: Option<String>,
}

impl Shown {
    pub fn new(id: String, session: Session) -> Shown {
        let zone = crate::clock::time_zone();
        let asked = session.asked.iter().map(|a| a.at);
        let done = session
            .commits
            .iter()
            .map(|c| c.at)
            .chain(session.failures.iter().map(|f| f.at));
        let mut days: Vec<Date> = asked.chain(done).map(|at| at.to_zoned(zone.clone()).date()).collect();
        days.sort_unstable();
        days.dedup();
        Shown { id, days, session }
    }
}

impl Answer {
    pub fn is_empty(&self) -> bool {
        self.problems.is_empty() && self.tickets.is_empty() && self.sessions.is_empty()
    }
}

/// What's looked for, with how much each counts.
struct Terms {
    topics: Vec<String>,
    /// As matched, as written, and the weight.
    words: Vec<(String, String, f64)>,
}

impl Terms {
    fn is_empty(&self) -> bool {
        self.topics.is_empty() && self.words.is_empty()
    }

    /// `flake` is half a topic: few errors say that they are one.
    fn weight(topic: &str) -> f64 {
        if topic == "flake" { 0.5 } else { 1.0 }
    }

    fn all(&self) -> f64 {
        let topics: f64 = self.topics.iter().map(|t| Terms::weight(t)).sum();
        topics + self.words.iter().map(|(.., w)| w).sum::<f64>()
    }

    /// How much of it something has, from 0 to 1.
    fn share(&self, topic: impl Fn(&str) -> bool, word: impl Fn(&str) -> bool) -> f64 {
        if self.is_empty() {
            return 1.0;
        }
        let topics: f64 = self.topics.iter().filter(|t| topic(t)).map(|t| Terms::weight(t)).sum();
        let words: f64 = self.words.iter().filter(|(k, ..)| word(k)).map(|(.., w)| w).sum();
        (topics + words) / self.all()
    }

    /// How much of the words, topics aside.
    fn share_of_words(&self, word: impl Fn(&str) -> bool) -> f64 {
        let all: f64 = self.words.iter().map(|(.., w)| w).sum();
        let had: f64 = self.words.iter().filter(|(k, ..)| word(k)).map(|(.., w)| w).sum();
        if all == 0.0 { 1.0 } else { had / all }
    }
}

fn lists(words: &str, word: &str) -> bool {
    words.split_whitespace().any(|w| w == word)
}

/// Reads a question's words. Returns what to look for and how it was read.
/// `has` says how many of the records have a word.
fn read(ask: &Ask, today: Date, total: usize, has: impl Fn(&str) -> usize, keys: &[&str]) -> (Terms, Understood) {
    let given = ask.from.is_some() || ask.to.is_some();
    let (days, rest) = if given {
        (None, ask.text.clone())
    } else {
        dates::take(&ask.text, today)
    };
    let mut understood = Understood {
        show: Show::Sessions,
        from: ask.from.or(days.map(|d| d.0)),
        to: ask.to.or(days.map(|d| d.1)),
        topics: Vec::new(),
        tickets: tickets(&rest.to_uppercase()),
        words: Vec::new(),
        in_no_record: Vec::new(),
    };
    for topic in &ask.topics {
        let topic = named(topic).map_or_else(|| topic.to_lowercase(), str::to_string);
        if !understood.topics.contains(&topic) {
            understood.topics.push(topic);
        }
    }
    let rest = rest.replace("GitHub Actions", "ci").replace("github actions", "ci");
    let (mut problems, mut about_tickets) = (false, false);
    let mut words = Vec::new();
    for word in rest.split_whitespace() {
        let bare = word.trim_matches(|c: char| !c.is_alphanumeric());
        let lower = bare.to_lowercase();
        let lower = lower.strip_suffix("'s").unwrap_or(&lower);
        if !tickets(&bare.to_uppercase()).is_empty() || lists(ASKING, lower) {
            continue;
        }
        if keys.contains(&bare) {
            understood.tickets.push(bare.to_string());
            continue;
        }
        let topic = named(lower);
        let wrong = lists(WENT_WRONG, lower);
        problems |= lists(PROBLEMS, lower) || wrong && lower != "up";
        about_tickets |= lists(TICKETS, lower);
        match topic {
            Some(topic) if !understood.topics.iter().any(|t| t == topic) => understood.topics.push(topic.into()),
            Some(_) => {}
            None if wrong || lists(PROBLEMS, lower) || lists(TICKETS, lower) => {}
            None => words.push(word),
        }
    }
    understood.show = ask.show.unwrap_or(match (about_tickets, problems) {
        (true, _) => Show::Tickets,
        (_, true) => Show::Problems,
        _ => Show::Sessions,
    });
    // The rarer a word is in the records, the more it says. One that's in
    // none says that this isn't there, unless it's an everyday one.
    let weight = |key: &str, class: Class| match has(key) {
        0 if class == Class::Common => 0.15,
        0 => 1.0,
        n => {
            let all = total as f64;
            ((1.0 + all / n as f64).ln() / (1.0 + all).ln()).max(0.3)
        }
    };
    let words: Vec<(String, String, f64)> = terms(&words.join(" "))
        .into_iter()
        .map(|(key, (class, written))| {
            let weight = weight(&key, class);
            (key, written, weight)
        })
        .collect();
    understood.words = words.iter().map(|(_, written, _)| written.clone()).collect();
    // In `infra ci bug`, only `ci` says something.
    let narrower = understood.topics.iter().any(|t| is_infra(t));
    let mut topics = understood.topics.clone();
    let flaky = topics.iter().any(|t| t == "flake");
    topics.retain(|t| (t != "infra" || !narrower) && (t != "tests" || !flaky));
    let terms = Terms { topics, words };
    (terms, understood)
}

/// Reads a question against the records.
fn read_for(records: &[Found], ask: &Ask) -> (Terms, Understood) {
    let mut keys: Vec<&str> = records
        .iter()
        .flat_map(|r| r.session.tickets.iter().filter_map(|t| t.split('-').next()))
        .collect();
    keys.sort_unstable();
    keys.dedup();
    let having = |word: &str| records.iter().filter(|r| r.has(word)).count();
    read(ask, crate::clock::zoned_now().date(), records.len(), having, &keys)
}

/// What a text would be looked for by, everyday words aside, where the
/// records have it.
pub(super) fn looks_for(records: &[Found], ask: &Ask) -> Vec<String> {
    let (terms, _) = read_for(records, ask);
    let known = |t: &String| records.iter().any(|r| r.session.topics.contains(t));
    let words = terms.words.into_iter();
    let words = words.filter(|(key, _, weight)| *weight >= 0.4 && records.iter().any(|r| r.has(key)));
    let mut out: Vec<String> = if terms.topics.len() == 1 && terms.topics[0] == "infra" {
        terms.topics
    } else {
        terms.topics.into_iter().filter(known).collect()
    };
    out.extend(words.map(|(_, written, _)| written));
    out
}

pub(super) fn is_problem_word(word: &str) -> bool {
    lists(PROBLEMS, word) || lists(WENT_WRONG, word) && word != "up"
}

pub(crate) fn answer(records: &[Found], ask: &Ask) -> Answer {
    let zone = crate::clock::time_zone();
    let day = |at: Timestamp| at.to_zoned(zone.clone()).date();
    let (looked_for, mut understood) = read_for(records, ask);
    let topic_known = |t: &str| records.iter().any(|r| r.session.topics.iter().any(|s| s == t));
    let word_known = |w: &str| records.iter().any(|r| r.has(w));
    understood.in_no_record = looked_for
        .topics
        .iter()
        .filter(|t| !topic_known(t))
        .cloned()
        .chain(
            looked_for
                .words
                .iter()
                .filter(|(key, ..)| !word_known(key))
                .map(|(_, written, _)| written.clone()),
        )
        .collect();
    let on_days = |at: Timestamp| {
        understood.from.is_none_or(|from| day(at) >= from) && understood.to.is_none_or(|to| day(at) <= to)
    };
    let whole = understood.from.is_none() && understood.to.is_none();
    let fits = |r: &&Found| {
        let s = &r.session;
        ask.agent
            .as_ref()
            .is_none_or(|a| s.agent.to_lowercase().contains(&a.to_lowercase()))
            && ask
                .repo
                .as_ref()
                .is_none_or(|a| s.repo.as_ref().is_some_and(|r| is_repo(r, a)))
            && understood
                .tickets
                .iter()
                .all(|t| s.tickets.iter().any(|has| is_ticket(has, t)))
    };
    let mut hits: Vec<(f64, Shown)> = records
        .iter()
        .filter(fits)
        .filter_map(|r| {
            let topic = |t: &str| r.session.topics.iter().any(|s| s == t) || r.has(t);
            let share = looked_for.share(topic, |w| r.has(w));
            if share < CLOSE {
                return None;
            }
            let fits = share >= ENOUGH && looked_for.share_of_words(|w| r.has(w)) >= ENOUGH_WORDS;
            let share = if fits { share } else { -1.0 / share };
            let mut session = r.session.clone();
            if !whole {
                session.asked.retain(|a| on_days(a.at));
                session.commits.retain(|c| on_days(c.at));
                session.failures.retain(|f| on_days(f.at));
                let ends = [session.started, session.ended].into_iter().any(&on_days);
                if session.asked.is_empty() && session.commits.is_empty() && session.failures.is_empty() && !ends {
                    return None;
                }
                // The agent's last words belong to the last day.
                session.said = session.said.filter(|_| on_days(session.ended));
            }
            Some((share, Shown::new(r.id.clone(), session)))
        })
        .collect();
    // Those that fit best first; they came newest first, and stay so.
    hits.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out = Answer {
        understood,
        total: 0,
        problems: Vec::new(),
        tickets: Vec::new(),
        sessions: Vec::new(),
        closest: Vec::new(),
        recorded: records.len(),
        since: records.iter().map(|r| day(r.session.started)).min(),
    };
    let fit = hits.iter().take_while(|(share, _)| *share > 0.0).count();
    let mut sessions: Vec<Shown> = hits.into_iter().map(|(_, s)| s).collect();
    let mut close = sessions.split_off(fit);
    match out.understood.show {
        Show::Sessions => {
            out.total = sessions.len();
            out.sessions = sessions;
        }
        Show::Problems => {
            (out.problems, out.sessions) = problems(sessions, &looked_for);
            out.total = out.problems.len();
        }
        Show::Tickets => {
            out.tickets = tickets_in(&sessions, &out.understood.tickets);
            out.total = out.tickets.len();
        }
    }
    close.truncate(CLOSEST.min(ask.limit));
    out.closest = close;
    out.problems.truncate(ask.limit);
    out.tickets.truncate(ask.limit);
    out.sessions.truncate(ask.limit);
    out
}

/// The errors in the sessions that bear on what was looked for, and the
/// sessions with none.
fn problems(sessions: Vec<Shown>, looked_for: &Terms) -> (Vec<Problem>, Vec<Shown>) {
    let mut found: BTreeMap<String, (f64, Problem)> = BTreeMap::new();
    let mut without = Vec::new();
    let zone = crate::clock::time_zone();
    for shown in sessions {
        let mut any = false;
        for failure in &shown.session.failures {
            let text = format!("{} {} {}", failure.error, failure.more.join(" "), failure.command);
            let about = topics([text.as_str()].into_iter(), [failure.command.as_str()].into_iter());
            let is = |topic: &str| about.iter().any(|a| a == topic);
            let words = terms(&text);
            let mut share = looked_for.share(is, |w| words.contains_key(w));
            // `bazel` failing in a session about CI is one of CI's.
            if share == 0.0 && is("infra") && looked_for.topics.iter().any(|t| is_infra(t)) {
                share = f64::EPSILON;
            }
            if share == 0.0 {
                continue;
            }
            any = true;
            let after = || {
                let made = shown.session.commits.iter().filter(|c| c.at > failure.at);
                made.take(3).cloned().collect::<Vec<_>>()
            };
            let (best, problem) = found.entry(failure.same_as.clone()).or_insert_with(|| {
                (
                    0.0,
                    Problem {
                        error: failure.error.clone(),
                        more: failure.more.clone(),
                        command: failure.command.clone(),
                        times: 0,
                        first: failure.at,
                        last: failure.at,
                        days: Vec::new(),
                        repos: Vec::new(),
                        sessions: Vec::new(),
                        committed_after: after(),
                        ended_with: shown.session.said.clone(),
                        same_as: failure.same_as.clone(),
                    },
                )
            });
            *best = best.max(share);
            problem.times += failure.times;
            problem.days.push(failure.at.to_zoned(zone.clone()).date());
            problem.first = problem.first.min(failure.at);
            if failure.at > problem.last {
                problem.last = failure.at;
                problem.error.clone_from(&failure.error);
                problem.more.clone_from(&failure.more);
                problem.command.clone_from(&failure.command);
                problem.committed_after = after();
                problem.ended_with.clone_from(&shown.session.said);
            }
            if let Some(repo) = shown.session.repo.as_ref().filter(|r| !problem.repos.contains(r)) {
                problem.repos.push(repo.clone());
            }
            problem.sessions.push(shown.id.clone());
        }
        if !any {
            without.push(shown);
        }
    }
    let mut found: Vec<(f64, Problem)> = found.into_values().collect();
    for (_, problem) in &mut found {
        problem.days.sort_unstable();
        problem.days.dedup();
    }
    found.sort_by(|(a, x), (b, y)| b.total_cmp(a).then(y.last.cmp(&x.last)));
    (found.into_iter().map(|(_, p)| p).collect(), without)
}

/// `owner/app` is `app` too.
fn is_repo(repo: &str, asked: &str) -> bool {
    repo == asked || repo.rsplit('/').next() == Some(asked)
}

/// Whether a ticket is the one asked for, or starts with it: `PLAT-231`
/// with `PLAT`.
fn is_ticket(ticket: &str, asked: &str) -> bool {
    ticket
        .strip_prefix(asked)
        .is_some_and(|rest| rest.is_empty() || !asked.contains('-') && rest.starts_with('-'))
}

/// The errors whose `same_as` is one of `signatures`, wherever they came up.
pub(crate) fn same_errors(records: Vec<Found>, signatures: &[String]) -> Vec<Problem> {
    let shown = records.into_iter().map(|r| Shown::new(r.id, r.session)).collect();
    let anything = Terms {
        topics: Vec::new(),
        words: Vec::new(),
    };
    let (mut found, _) = problems(shown, &anything);
    found.retain(|p| signatures.contains(&p.same_as));
    found
}

fn tickets_in(sessions: &[Shown], only: &[String]) -> Vec<Ticket> {
    let mut found: BTreeMap<&str, Ticket> = BTreeMap::new();
    for Shown { id, session, .. } in sessions {
        for name in session
            .tickets
            .iter()
            .filter(|t| only.is_empty() || only.iter().any(|o| is_ticket(t, o)))
        {
            let asked = session.asked.iter().find(|a| tickets(&a.text).contains(name));
            let first = asked.map_or(session.started, |a| a.at);
            let asked = asked.or(session.asked.first()).map(|a| a.text.clone());
            let ticket = found.entry(name).or_insert_with(|| Ticket {
                ticket: name.clone(),
                first,
                last: session.ended,
                sessions: Vec::new(),
                asked: asked.clone(),
            });
            if first < ticket.first {
                ticket.first = first;
                ticket.asked = asked;
            }
            ticket.last = ticket.last.max(session.ended);
            ticket.sessions.push(id.clone());
        }
    }
    let mut found: Vec<Ticket> = found.into_values().collect();
    found.sort_by_key(|t| std::cmp::Reverse(t.last));
    found
}

#[cfg(test)]
mod tests;
