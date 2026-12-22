use super::*;
use crate::settings::Settings;

struct Folder {
    dir: tempfile::TempDir,
}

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

impl Folder {
    fn new() -> Folder {
        let dir = tempfile::tempdir().unwrap();
        Vault::init(dir.path(), person()).unwrap();
        Folder { dir }
    }

    fn open(&self, actor: Actor) -> Vault {
        let mut vault = Vault::open(self.dir.path(), actor).unwrap();
        vault.set_settings(Settings {
            memory: true,
            ..Settings::default()
        });
        vault
    }
}

fn new(kind: Kind, fact: &str) -> NewFact {
    NewFact {
        fact: fact.into(),
        kind,
        repo: None,
        about: Vec::new(),
        note: None,
        commit: None,
        code: Vec::new(),
        replaces: None,
        keep_both: false,
    }
}

fn saved(remembered: Result<Remembered, Error>) -> Fact {
    match remembered.unwrap() {
        Remembered::Saved { fact, .. } => *fact,
        Remembered::Close(fact) => panic!("close to {fact:?}"),
    }
}

fn recall(vault: &Vault, text: &str) -> Vec<String> {
    let query = Query {
        text: text.into(),
        limit: 3,
        ..Query::default()
    };
    vault.recall(&query).unwrap().into_iter().map(|r| r.fact.id).collect()
}

#[test]
fn does_nothing_while_its_off() {
    let folder = Folder::new();
    let mut vault = folder.open(person());
    vault.set_settings(Settings::default());
    let said = vault.remember(new(Kind::Fix, "one two three")).unwrap_err().to_string();
    assert!(said.contains("kb memory on"), "{said}");
    assert!(vault.recall(&Query::default()).is_err());
    assert!(vault.facts().is_err());
    assert!(!folder.dir.path().join(MEMORY_DIR).exists());
    assert!(!folder.dir.path().join(".kb/cache/memory.sqlite").exists());
}

#[test]
fn a_fact_is_a_commit_that_undo_takes_back() {
    let folder = Folder::new();
    let vault = folder.open(person());
    let fact = saved(vault.remember(new(Kind::Gotcha, "The  runner has\nno keychain.")));
    assert_eq!(fact.fact, "The runner has no keychain.");
    assert_eq!(recall(&vault, "keychain on the runner"), std::slice::from_ref(&fact.id));
    assert_eq!(
        vault.log(None, 1).unwrap()[0].summary,
        "memory: remember \"The runner has no keychain.\""
    );
    assert!(vault.notes().unwrap().is_empty(), "a fact isn't a note");
    vault.undo().unwrap();
    assert!(recall(&vault, "keychain on the runner").is_empty());
    assert!(vault.facts().unwrap().is_empty());
}

#[test]
fn a_dry_run_saves_nothing() {
    let folder = Folder::new();
    let mut vault = folder.open(person());
    vault.set_dry_run(true);
    saved(vault.remember(new(Kind::Gotcha, "The runner has no keychain.")));
    assert!(vault.facts().unwrap().is_empty());
}

#[test]
fn an_agents_rule_waits_for_the_person() {
    let folder = Folder::new();
    let (you, claude) = (folder.open(person()), folder.open(agent()));
    let old = saved(you.remember(new(Kind::Rule, "Squash every merge.")));
    assert!(claude.mark_wrong(&old.id, None).is_err());
    assert!(
        claude
            .remember(NewFact {
                replaces: Some(old.id.clone()),
                ..new(Kind::Decision, "Rebase merges now.")
            })
            .is_err()
    );
    let rule = saved(claude.remember(new(Kind::Rule, "Never force-push to a shared branch.")));
    assert_eq!(rule.state, State::Suggested);
    assert!(recall(&claude, "can I force-push the shared branch").is_empty());
    assert!(claude.confirm_fact(&rule.id).is_err());
    assert!(claude.clear_memory().is_err());
    you.confirm_fact(&rule.id).unwrap();
    assert_eq!(
        recall(&claude, "can I force-push the shared branch"),
        std::slice::from_ref(&rule.id)
    );
    assert!(claude.mark_wrong(&rule.id, None).is_err(), "it's the person's now");
}

#[test]
fn one_like_it_is_shown_instead_of_saved_twice() {
    let folder = Folder::new();
    let vault = folder.open(agent());
    let first = saved(vault.remember(new(
        Kind::DeadEnd,
        "Deleting a remote branch through the cloud proxy is refused.",
    )));
    let again = "The cloud proxy refuses to delete remote branches.";
    let Remembered::Close(close) = vault.remember(new(Kind::DeadEnd, again)).unwrap() else {
        panic!("saved twice");
    };
    assert_eq!(close.id, first.id);
    let second = saved(vault.remember(NewFact {
        replaces: Some(first.id.clone()),
        ..new(Kind::DeadEnd, again)
    }));
    assert_eq!(
        recall(&vault, "delete a remote branch through the proxy"),
        std::slice::from_ref(&second.id)
    );
    let old = vault.fact(&first.id).unwrap();
    assert_eq!(
        (old.state, old.replaced_by.as_ref()),
        (State::Replaced, Some(&second.id))
    );

    // A wrong fact isn't recalled, but it does stop the same mistake.
    vault.mark_wrong(&second.id, Some("The proxy allows it now.")).unwrap();
    assert!(recall(&vault, "delete a remote branch through the proxy").is_empty());
    assert!(matches!(
        vault.remember(new(Kind::DeadEnd, again)).unwrap(),
        Remembered::Close(f) if f.state == State::Wrong
    ));
    saved(vault.remember(NewFact {
        keep_both: true,
        ..new(Kind::DeadEnd, again)
    }));
}

#[test]
fn keeps_repositories_apart() {
    let folder = Folder::new();
    let vault = folder.open(person());
    let mut ids = Vec::new();
    for (repo, fact) in [
        (Some("o/app"), "Postgres migrations run from the deploy hook."),
        (Some("o/site"), "Migrations of Postgres need a maintenance window."),
        (None, "Postgres migrations are never edited once merged."),
    ] {
        let fact = NewFact {
            repo: repo.map(str::to_string),
            ..new(Kind::Decision, fact)
        };
        ids.push(saved(vault.remember(fact)).id);
    }
    let mut query = Query {
        text: "postgres migrations".into(),
        repo: Some("o/app".into()),
        limit: 5,
        ..Query::default()
    };
    let found: Vec<String> = vault.recall(&query).unwrap().into_iter().map(|r| r.fact.id).collect();
    assert!(found.contains(&ids[0]) && found.contains(&ids[2]) && !found.contains(&ids[1]));
    query.repo = None;
    assert_eq!(vault.recall(&query).unwrap().len(), 3);
}

#[test]
fn refuses_secrets_and_essays() {
    let folder = Folder::new();
    let vault = folder.open(agent());
    let token = concat!("The deploy token is gh", "p_0123456789abcdefghijABCDEFGHIJ.");
    assert!(vault.remember(new(Kind::Fix, token)).is_err());
    assert!(vault.remember(new(Kind::Fix, &"word ".repeat(80))).is_err());
    assert!(vault.remember(new(Kind::Fix, "  ")).is_err());
}

#[test]
fn sees_files_changed_outside_kb() {
    let folder = Folder::new();
    let vault = folder.open(person());
    let fact = saved(vault.remember(new(Kind::Gotcha, "The runner has no keychain.")));
    let path = folder.dir.path().join(fact_path(&fact.id));
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace("keychain", "microphone at all")).unwrap();
    assert!(recall(&vault, "keychain on the runner").is_empty());
    assert_eq!(
        recall(&vault, "microphone on the runner"),
        std::slice::from_ref(&fact.id)
    );
    fs::write(&path, "not a fact").unwrap();
    assert!(vault.facts().unwrap().is_empty());
    assert_eq!(vault.unreadable_facts().unwrap(), [fact.id]);
    // A table that's damaged is only a cache.
    let table = folder.dir.path().join(".kb/cache/memory.sqlite");
    fs::write(&table, "junk".repeat(2000)).unwrap();
    let _ = fs::remove_file(table.with_extension("sqlite-wal"));
    fs::write(&path, text).unwrap();
    assert_eq!(recall(&vault, "keychain on the runner").len(), 1);
}

#[test]
fn clearing_takes_every_fact_and_undo_brings_them_back() {
    let folder = Folder::new();
    let vault = folder.open(person());
    saved(vault.remember(new(Kind::Gotcha, "The runner has no keychain.")));
    saved(vault.remember(new(Kind::Fix, "Restart the tunnel after a sleep.")));
    assert_eq!(vault.clear_memory().unwrap().0, 2);
    assert!(vault.facts().unwrap().is_empty());
    vault.undo().unwrap();
    assert_eq!(vault.facts().unwrap().len(), 2);
}

/// Short questions in everyday words, such as the README's.
#[test]
fn a_short_plain_question_finds_its_fact() {
    let folder = Folder::new();
    let vault = folder.open(person());
    let fact = saved(vault.remember(new(Kind::Gotcha, "The runner has no keychain, so sign on a Mac.")));
    for asked in [
        "why does signing fail on the runner",
        "signing fails on the runner",
        "keychain",
        "sign on mac",
    ] {
        assert_eq!(recall(&vault, asked), std::slice::from_ref(&fact.id), "{asked}");
    }
    for asked in ["thanks, looks good", "run the tests", "what's next on the list?"] {
        assert!(recall(&vault, asked).is_empty(), "{asked}");
    }
}

/// A few words in common with a long prompt about something else say
/// nothing, however everyday or rare each one is.
#[test]
fn a_long_prompt_about_something_else_recalls_nothing() {
    let folder = Folder::new();
    let vault = folder.open(person());
    saved(vault.remember(new(
        Kind::Decision,
        "release.yml runs one release at a time and never cancels one, so two pushes can't publish the same version.",
    )));
    let other = "Switch our GitHub Actions deploy off the long-lived AWS keys and onto OIDC. The role should only be \
                 assumable from the production environment. Write the trust policy, and keep the old secrets until a \
                 release has gone through.";
    assert!(recall(&vault, other).is_empty());
    assert_eq!(
        recall(&vault, "two releases at the same time, did one cancel the other?").len(),
        1
    );
}
