//! The agent panel's reducer with tca-rust's TestStore, over the offline
//! harness: what each action changes and what comes back.

use std::sync::Arc;

use serde_json::{Value, json};
use tca::TestStore;
use wb_app::agent::model::{Action, Brief, Chat, Entry, State, Status};
use wb_core::{BoxFuture, Event, FnTool, Toolbox};

fn store() -> TestStore<Chat> {
    let mut tools = Toolbox::new();
    tools.add([FnTool::shared(
        "notes_search",
        "Finds notes",
        json!({"type": "object"}),
        |args: Value| -> BoxFuture<Result<String, String>> {
            Box::pin(async move { Ok(format!("[\"{}\"]", args["query"].as_str().unwrap_or_default())) })
        },
    )]);
    let brief = Brief {
        cwd: std::env::temp_dir(),
        instructions: "test".into(),
        tools,
        model: None,
    };
    TestStore::new(
        State::new("Offline"),
        Chat::new(Arc::new(wb_core::scripted::Scripted), brief),
    )
    .with_timeout(std::time::Duration::from_secs(15))
    .non_exhaustive()
}

fn until_idle(store: &mut TestStore<Chat>) {
    store.receive_matching("Idle", |a| matches!(a, Action::Agent(Event::Idle)), |_| {});
}

#[test]
fn the_first_message_starts_the_agent_then_goes_to_it() {
    let mut store = store();
    store.send(
        Action::Send {
            text: "/tool notes_search {\"query\":\"sync\"}".into(),
            context: "Open note: \"Sync\".".into(),
        },
        |s| {
            s.status = Status::Starting;
        },
    );
    assert!(
        store
            .state()
            .waiting
            .as_deref()
            .unwrap()
            .starts_with("<workbase-context>\nOpen note: \"Sync\".")
    );
    store.receive_matching("Started", |a| matches!(a, Action::Started(Ok(()))), |_| {});
    until_idle(&mut store);
    let state = store.state();
    assert_eq!(state.status, Status::Ready);
    assert_eq!(state.waiting, None);
    assert!(state.entries.iter().any(|e| matches!(
        e,
        Entry::Tool { name, result: Some((true, out)), .. } if name == "notes_search" && out == "[\"sync\"]"
    )));
}

#[test]
fn a_message_written_during_a_turn_goes_after_it() {
    let mut store = store();
    store.send(
        Action::Send {
            text: "hi".into(),
            context: String::new(),
        },
        |_| {},
    );
    store.receive_matching("Started", |a| matches!(a, Action::Started(Ok(()))), |_| {});
    store.send(
        Action::Send {
            text: "and then".into(),
            context: String::new(),
        },
        |_| {},
    );
    assert_eq!(store.state().waiting.as_deref(), Some("and then"));
    until_idle(&mut store);
    until_idle(&mut store);
    let yours: Vec<_> = store
        .state()
        .entries
        .iter()
        .filter(|e| matches!(e, Entry::You(_)))
        .collect();
    assert_eq!(yours.len(), 2);
    assert_eq!(store.state().waiting, None);
}

#[test]
fn a_harness_that_cant_start_says_why_and_the_next_message_tries_again() {
    struct Broken;
    impl wb_core::Harness for Broken {
        fn name(&self) -> String {
            "Broken".into()
        }
        fn start(&self, _: wb_core::Setup) -> BoxFuture<Result<Arc<dyn wb_core::Conversation>, String>> {
            Box::pin(async { Err("Install the CLI.".to_string()) })
        }
    }
    let brief = Brief {
        cwd: std::env::temp_dir(),
        instructions: String::new(),
        tools: Toolbox::new(),
        model: None,
    };
    let mut store = TestStore::new(State::new("Broken"), Chat::new(Arc::new(Broken), brief))
        .with_timeout(std::time::Duration::from_secs(15))
        .non_exhaustive();
    store.send(
        Action::Send {
            text: "hi".into(),
            context: String::new(),
        },
        |_| {},
    );
    store.receive_matching(
        "Started",
        |a| matches!(a, Action::Started(Err(_))),
        |s| {
            s.status = Status::Failed("Install the CLI.".into());
        },
    );
    assert_eq!(
        store.state().entries.last(),
        Some(&Entry::Problem("Install the CLI.".into()))
    );
    store.send(
        Action::Send {
            text: "again".into(),
            context: String::new(),
        },
        |s| s.status = Status::Starting,
    );
    store.receive_matching("Started", |a| matches!(a, Action::Started(Err(_))), |_| {});
}

#[test]
fn deltas_build_one_reply_that_the_whole_message_replaces() {
    let mut store = store();
    store.send(Action::Agent(Event::Delta("Hel".into())), |s| {
        s.status = Status::Working
    });
    store.send(Action::Agent(Event::Delta("lo".into())), |_| {});
    assert_eq!(
        store.state().entries,
        vec![Entry::Agent {
            text: "Hello".into(),
            done: false
        }]
    );
    store.send(Action::Agent(Event::Message("Hello.".into())), |_| {});
    store.send(Action::Agent(Event::Idle), |s| s.status = Status::Ready);
    assert_eq!(
        store.state().entries,
        vec![Entry::Agent {
            text: "Hello.".into(),
            done: true
        }]
    );
}
