use jiff::ToSpan;

use super::*;
use crate::sessions::{Asked, Failure};

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

/// A record made by hand, with its topics told as a real one's are.
fn session(day: &str, asked: &[&str]) -> Session {
    let started = at(&format!("{day}T20:00:00Z"));
    Session {
        session: format!("{day}-{}", asked[0]),
        agent: "claude-code".into(),
        machine: "laptop".into(),
        started,
        ended: started + 1.hour(),
        repo: Some("o/app".into()),
        branch: None,
        topics: topics(asked.iter().copied(), std::iter::empty()),
        tickets: asked.iter().flat_map(|a| tickets(a)).collect(),
        pulls: Vec::new(),
        commits: Vec::new(),
        failures: Vec::new(),
        files: Vec::new(),
        asked: asked
            .iter()
            .map(|text| Asked {
                at: started,
                text: (*text).into(),
            })
            .collect(),
        more_asked: 0,
        said: None,
        other: BTreeMap::new(),
    }
}

impl Session {
    fn failed(mut self, command: &str, error: &str) -> Session {
        self.failures.push(Failure {
            at: self.started + 10.minutes(),
            error: error.into(),
            more: Vec::new(),
            command: command.into(),
            times: 1,
            same_as: super::super::read::signature(error),
        });
        for topic in topics([error].into_iter(), [command].into_iter()) {
            if !self.topics.contains(&topic) {
                self.topics.push(topic);
            }
        }
        self
    }

    fn committed(mut self, summary: &str) -> Session {
        self.commits.push(CommitMade {
            at: self.started + 30.minutes(),
            id: "8af956a".into(),
            summary: summary.into(),
        });
        self
    }
}

fn records() -> Vec<Found> {
    let musl = "Error downloading [https://musl.libc.org/musl-1.2.3.tar.gz]: connect timed out";
    let mut all: Vec<Found> = [
        session("2026-12-01", &["the settings sheet should scroll on a phone"]),
        session("2026-12-04", &["why is the Bazel job in CI red again?"]).failed("bazel test //...", musl),
        session("2026-12-12", &["rename the vault picker, SYNC-388"])
            .failed("cargo test", "error[E0425]: cannot find value `picker`"),
        session(
            "2026-12-19",
            &["fix the bazel CI job for SYNC-412", "now cut a release"],
        )
        .failed("bazel test //...", &musl.replace("1.2.3", "1.2.4"))
        .committed("CI: keep Bazel's downloads in a cache of their own"),
        session("2026-12-20", &["CI says the job was never picked up"]).failed(
            "gh run view 1 --log-failed",
            "error: The job was not acquired by Runner of type hosted",
        ),
        session("2026-12-21", &["make the tree's arrows turn faster"]),
    ]
    .into_iter()
    .map(|s| Found::new(s.id(), s))
    .collect();
    all.reverse();
    all
}

fn ask(text: &str) -> Answer {
    // A Tuesday.
    crate::clock::freeze(at("2026-12-22T20:00:00Z"));
    let ask = Ask {
        text: text.into(),
        limit: 20,
        ..Ask::default()
    };
    answer(&records(), &ask)
}

fn days(answer: &Answer) -> Vec<String> {
    answer.sessions.iter().map(|s| s.id[..10].to_string()).collect()
}

#[test]
fn finds_that_infra_ci_bazel_bug() {
    let got = ask("what was that infra ci bazel bug we hit?");
    assert_eq!(got.understood.show, Show::Problems);
    assert_eq!(got.understood.topics, ["infra", "ci", "bazel"]);
    let bug = &got.problems[0];
    assert!(bug.error.contains("musl"), "{bug:?}");
    assert_eq!((bug.times, bug.sessions.len()), (2, 2));
    assert_eq!(bug.first, at("2026-12-04T20:10:00Z"));
    assert_eq!(
        bug.committed_after[0].summary,
        "CI: keep Bazel's downloads in a cache of their own"
    );
    assert_eq!(got.total, 1);
}

#[test]
fn lists_all_the_infra_bugs_and_only_those() {
    let got = ask("What were all of the infra bugs we found?");
    let errors: Vec<&str> = got.problems.iter().map(|p| p.error.as_str()).collect();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].contains("not acquired") && errors[1].contains("musl"));
    assert_eq!((got.recorded, got.since), (6, Some("2026-12-01".parse().unwrap())));
}

#[test]
fn says_what_was_done_on_a_day() {
    assert_eq!(days(&ask("What was ai doing dec 19?")), ["2026-12-19"]);
    let quiet = ask("what was ai doing dec 15");
    assert!(quiet.is_empty());
    assert_eq!(quiet.understood.from, Some("2026-12-15".parse().unwrap()));
    assert_eq!(
        days(&ask("what did the agents work on last week")),
        ["2026-12-20", "2026-12-19"]
    );
}

#[test]
fn lists_the_tickets() {
    let got = ask("What are the jira tickets?");
    let names: Vec<&str> = got.tickets.iter().map(|t| t.ticket.as_str()).collect();
    assert_eq!(names, ["SYNC-412", "SYNC-388"]);
    assert_eq!(
        got.tickets[0].asked.as_deref(),
        Some("fix the bazel CI job for SYNC-412")
    );
    assert_eq!(ask("the bazel tickets").tickets.len(), 1);
    assert_eq!(days(&ask("what happened with sync-388")), ["2026-12-12"]);
}

#[test]
fn says_so_when_theres_nothing() {
    for text in [
        "what was that kafka bug",
        "terraform bugs",
        "kubernetes rollout issues",
        "SYNC-999",
        "the stripe webhook work",
    ] {
        let got = ask(text);
        assert!(got.is_empty(), "{text}: {got:?}");
        assert_eq!((got.total, got.recorded), (0, 6));
    }
    assert_eq!(ask("that kafka bug").understood.in_no_record, ["kafka"]);
    // What comes close is kept apart.
    let mostly = ask("the infra ci bazel kafka bug");
    assert!(mostly.is_empty() && !mostly.closest.is_empty());
    assert_eq!(mostly.understood.in_no_record, ["kafka"]);
}

#[test]
fn a_session_with_no_error_about_it_is_kept_apart() {
    let got = ask("arrow bugs");
    assert!(got.problems.is_empty());
    assert_eq!(days(&got), ["2026-12-21"]);
}

#[test]
fn shows_only_the_days_asked_about() {
    let mut long = session("2026-12-10", &["start the sync work"]);
    long.ended = at("2026-12-14T21:00:00Z");
    long.asked.push(Asked {
        at: at("2026-12-13T20:00:00Z"),
        text: "carry on with sync".into(),
    });
    crate::clock::freeze(at("2026-12-22T20:00:00Z"));
    let of = |text: &str| {
        let ask = Ask {
            text: text.into(),
            limit: 5,
            ..Ask::default()
        };
        answer(&[Found::new("x".into(), long.clone())], &ask)
    };
    let shown = of("dec 13").sessions.remove(0).session;
    assert_eq!(
        shown.asked.iter().map(|a| a.text.as_str()).collect::<Vec<_>>(),
        ["carry on with sync"]
    );
    assert!(of("dec 11").is_empty(), "nothing was asked or done that day");
}
