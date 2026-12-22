use super::*;
use crate::actor::Actor;
use crate::sessions::{Asked, Failure};
use crate::settings::Settings;

fn person() -> Actor {
    Actor::Cli {
        machine: "laptop".into(),
    }
}

fn agent() -> Actor {
    Actor::Agent {
        name: "claude-code".into(),
        machine: "laptop".into(),
    }
}

fn open(root: &std::path::Path, actor: Actor) -> Vault {
    let mut vault = Vault::open(root, actor).unwrap();
    vault.set_settings(Settings {
        history: true,
        ..Settings::default()
    });
    vault
}

fn session(n: usize) -> Session {
    let at: jiff::Timestamp = "2026-12-21T19:10:00Z".parse().unwrap();
    let at = at - jiff::SignedDuration::from_hours(3 * n as i64);
    Session {
        session: format!("0f9c2d4e-1111-4222-8333-{n:012}"),
        agent: "claude-code".into(),
        machine: "laptop".into(),
        started: at,
        ended: at,
        repo: None,
        branch: None,
        topics: vec!["infra".into(), "ci".into()],
        tickets: Vec::new(),
        pulls: Vec::new(),
        commits: Vec::new(),
        failures: vec![Failure {
            at,
            error: format!("error: thing {n} broke"),
            more: Vec::new(),
            command: "gh run view".into(),
            times: 1,
            same_as: format!("thing {n}"),
        }],
        files: Vec::new(),
        asked: vec![Asked {
            at,
            text: format!("fix thing {n} in CI"),
        }],
        more_asked: 0,
        said: None,
        other: Default::default(),
    }
}

fn ask(text: &str) -> Ask {
    Ask {
        text: text.into(),
        limit: 5,
        ..Ask::default()
    }
}

#[test]
fn keeps_a_session_once_and_stays_out_of_the_way() {
    let dir = tempfile::tempdir().unwrap();
    let person_vault = Vault::init(dir.path(), person()).unwrap();
    assert!(
        person_vault
            .ask_history(&ask("ci"))
            .unwrap_err()
            .to_string()
            .contains("kb memory on history")
    );
    let vault = open(dir.path(), agent());
    let before = vault.log(None, 10).unwrap();
    assert_eq!(vault.record_sessions(&[session(0), session(1)]).unwrap(), 2);
    assert_eq!(
        vault.record_sessions(&[session(0), session(1)]).unwrap(),
        0,
        "nothing new"
    );
    let mut more = session(0);
    more.said = Some("Done.".into());
    assert_eq!(vault.record_sessions(&[more]).unwrap(), 1);
    // Committed, but not in the log, nor something undo takes back.
    assert_eq!(vault.log(None, 10).unwrap(), before);
    assert_eq!(vault.history.uncommitted().unwrap(), 0);
    assert!(vault.undo().is_err(), "the agent has changed nothing by hand");
    let got = vault.ask_history(&ask("ci bugs")).unwrap();
    assert_eq!((got.recorded, got.problems.len()), (2, 2));
    assert_eq!(vault.session("00000000").unwrap().1.said.as_deref(), Some("Done."));
}

#[test]
fn a_person_can_take_a_record_out() {
    let dir = tempfile::tempdir().unwrap();
    Vault::init(dir.path(), person()).unwrap();
    let vault = open(dir.path(), agent());
    vault.record_sessions(&[session(0), session(1)]).unwrap();
    let id = session(1).id();
    assert!(vault.forget_session(&id).is_err());
    assert_eq!(open(dir.path(), person()).forget_session(&id).unwrap(), id);
    assert_eq!(vault.ask_history(&ask("")).unwrap().recorded, 1);
    assert_eq!(vault.history.uncommitted().unwrap(), 0);
}

#[test]
#[ignore = "a timing, for a release build"]
fn answers_fast_from_thousands() {
    let dir = tempfile::tempdir().unwrap();
    Vault::init(dir.path(), person()).unwrap();
    let vault = open(dir.path(), agent());
    let timed = |what: &str, run: &dyn Fn()| {
        let start = std::time::Instant::now();
        run();
        eprintln!("{what}: {:?}", start.elapsed());
    };
    let all: Vec<Session> = (0..5000).map(session).collect();
    timed("record 5000", &|| drop(vault.record_sessions(&all)));
    timed("first question", &|| drop(vault.ask_history(&ask("all the ci bugs"))));
    timed("next question", &|| drop(vault.ask_history(&ask("all the ci bugs"))));
    timed("one more record", &|| drop(vault.record_sessions(&[session(9000)])));
}
