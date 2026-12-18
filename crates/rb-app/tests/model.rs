//! The editor's reducer over a fake `rb web`, step by step, with
//! tca-rust's TestStore: what each action changes and what comes back.

use rb_app::api::{Api, Side, Verdict};
use rb_app::fixture::Fake;
use rb_app::model::{Action, Command, Editor, Find, Overlay, Pick, State, Tab, score};
use tca::TestStore;

fn open() -> (Fake, TestStore<Editor>) {
    let fake = Fake::new();
    let mut store = TestStore::new(State::new(true), Editor::new(Api::new(fake.clone()))).non_exhaustive();
    store.send(Action::Load, |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    texts(&mut store, 2);
    (fake, store)
}

fn texts(store: &mut TestStore<Editor>, count: usize) {
    for _ in 0..count {
        store.receive_matching(
            "TextLoaded",
            |a| matches!(a, Action::TextLoaded { text: Ok(_), .. }),
            |_| {},
        );
    }
}

fn tabs(store: &TestStore<Editor>, pane: usize) -> Vec<Tab> {
    store.state().panes[pane].tabs.clone()
}

#[test]
fn a_review_opens_on_its_context_then_its_first_change() {
    let (_, store) = open();
    let state = store.state();
    assert_eq!(state.review.as_deref(), Some("sync-42"));
    assert_eq!(tabs(&store, 0), vec![Tab::Context, Tab::File("src/lib.rs".into())]);
    assert_eq!(state.panes[0].active, 1);
    assert!(state.open_folders.contains("src"));
    let text = &state.texts["src/lib.rs"];
    assert_eq!(
        text.head.as_ref().unwrap().as_ref().unwrap(),
        "pub mod retry;\npub mod sync;\n"
    );
    assert_eq!(
        text.base.as_ref().unwrap().as_ref().unwrap(),
        "pub mod sync;\npub mod old;\n"
    );
}

#[test]
fn added_and_deleted_files_read_only_the_side_they_have() {
    let (fake, mut store) = open();
    store.send(Action::OpenFile("src/old.rs".into()), |_| {});
    texts(&mut store, 1);
    store.send(Action::OpenFile("src/retry.rs".into()), |_| {});
    texts(&mut store, 1);
    let state = store.state();
    assert_eq!(state.texts["src/old.rs"].head.as_ref().unwrap().as_ref().unwrap(), "");
    assert_eq!(state.texts["src/retry.rs"].base.as_ref().unwrap().as_ref().unwrap(), "");
    let calls = fake.calls();
    assert!(
        calls
            .iter()
            .any(|c| c.contains("p=src/old.rs") && c.contains("side=base"))
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.contains("p=src/old.rs") && !c.contains("side=base"))
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.contains("p=src/retry.rs") && c.contains("side=base"))
    );
}

#[test]
fn a_file_the_review_leaves_alone_has_no_base() {
    let (_, mut store) = open();
    store.send(Action::OpenFile("README.md".into()), |_| {});
    texts(&mut store, 1);
    let text = &store.state().texts["README.md"];
    assert!(text.head.is_some());
    assert!(text.base.is_none());
}

#[test]
fn opening_an_open_file_shows_its_tab() {
    let (_, mut store) = open();
    store.send(Action::OpenFile("src/sync.rs".into()), |_| {});
    texts(&mut store, 2);
    store.send(Action::OpenFile("src/lib.rs".into()), |s| s.panes[0].active = 1);
    assert_eq!(tabs(&store, 0).len(), 3);
}

#[test]
fn split_right_copies_the_tab_and_closing_its_last_tab_closes_the_group() {
    let (_, mut store) = open();
    store.send(Action::SplitRight, |s| s.focused = 1);
    assert_eq!(store.state().panes.len(), 2);
    assert_eq!(tabs(&store, 1), vec![Tab::File("src/lib.rs".into())]);
    store.send(Action::CloseEditor, |s| s.focused = 0);
    assert_eq!(store.state().panes.len(), 1);
}

#[test]
fn ctrl_tab_starts_on_the_editor_before_this_one() {
    let (_, mut store) = open();
    store.send(Action::OpenFile("src/sync.rs".into()), |_| {});
    texts(&mut store, 2);
    store.send(Action::ShowEditors, |s| {
        s.overlay = Some(Overlay::Editors { selected: 1 })
    });
    let rows = store.state().rows();
    assert!(matches!(&rows[0].pick, Pick::Editor(0, Tab::File(p)) if p == "src/sync.rs"));
    assert!(matches!(&rows[1].pick, Pick::Editor(0, Tab::File(p)) if p == "src/lib.rs"));
    // Tabs not shown yet come after the ones that were.
    assert!(matches!(&rows[2].pick, Pick::Editor(0, Tab::Context)));
    // ⌃Tab again moves on; letting go of ⌃ picks.
    store.send(Action::ShowEditors, |s| {
        s.overlay = Some(Overlay::Editors { selected: 2 })
    });
    store.send(Action::Choose, |s| {
        s.overlay = None;
    });
    assert_eq!(store.state().shown(), Some(&Tab::Context));
}

#[test]
fn quick_open_finds_files_by_their_letters() {
    let (_, mut store) = open();
    store.send(Action::ShowFiles, |_| {});
    store.send(Action::Query("rtry".into()), |_| {});
    let rows = store.state().rows();
    assert!(matches!(&rows[0].pick, Pick::File(p) if p == "src/retry.rs"));
    store.send(Action::Choose, |s| s.overlay = None);
    texts(&mut store, 1);
    assert_eq!(store.state().shown(), Some(&Tab::File("src/retry.rs".into())));
}

#[test]
fn the_command_palette_runs_what_it_lists() {
    let (_, mut store) = open();
    store.send(Action::ShowCommands, |_| {});
    store.send(Action::Query("toggle folders".into()), |_| {});
    assert!(matches!(
        store.state().rows()[0].pick,
        Pick::Command(Command::ToggleSidebar)
    ));
    store.send(Action::Choose, |s| {
        s.overlay = None;
        s.sidebar = false;
    });
}

#[test]
fn the_review_switcher_opens_another_review() {
    let (_, mut store) = open();
    store.send(Action::ShowReviews, |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    store.send(Action::Move(1), |_| {});
    store.send(Action::Choose, |s| {
        s.overlay = None;
        s.review = Some("sync-41".into());
    });
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Err(_))), |_| {});
}

#[test]
fn a_comment_on_several_lines_goes_to_rb_with_its_range() {
    let (fake, mut store) = open();
    store.send(
        Action::StartComment {
            path: "src/sync.rs".into(),
            side: Side::Head,
            from: 9,
            line: 7,
        },
        |_| {},
    );
    let composer = store.state().composer.clone().unwrap();
    assert_eq!((composer.from, composer.line), (7, 9));
    store.send(Action::Compose("  ".into()), |_| {});
    store.send(Action::Send, |_| {});
    assert!(
        !store.state().composer.as_ref().unwrap().sending,
        "an empty comment isn't sent"
    );
    store.send(Action::Compose("Why **three**?".into()), |_| {});
    store.send(Action::Send, |s| s.composer.as_mut().unwrap().sending = true);
    store.receive_matching(
        "Written",
        |a| matches!(a, Action::Written(Ok(()))),
        |s| s.composer = None,
    );
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    let detail = store.state().detail().unwrap();
    let new = detail.comments.iter().find(|c| c.body == "Why **three**?").unwrap();
    assert_eq!((new.first(), new.line), (7, 9));
    assert!(fake.calls().contains(&"POST /api/comment".to_string()));
}

#[test]
fn replies_and_resolving_go_to_the_thread() {
    let (_, mut store) = open();
    store.send(Action::StartReply(1), |_| {});
    assert_eq!(store.state().composer.as_ref().unwrap().reply_to, Some(1));
    store.send(Action::Compose("Done, it doubles now.".into()), |_| {});
    store.send(Action::Send, |s| s.composer.as_mut().unwrap().sending = true);
    store.receive_matching(
        "Written",
        |a| matches!(a, Action::Written(Ok(()))),
        |s| s.composer = None,
    );
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    assert_eq!(store.state().detail().unwrap().comments[0].replies.len(), 2);
    store.send(Action::Resolve(1, true), |_| {});
    store.receive_matching("Written", |a| matches!(a, Action::Written(Ok(()))), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    // The self-review comment and the one on sync.rs are still open.
    assert_eq!(store.state().open_comments(), 2);
}

#[test]
fn context_can_be_attached_and_removed() {
    let (_, mut store) = open();
    store.send(
        Action::AttachNote {
            title: "Plan".into(),
            body: "Ship it after the nightly run passes.".into(),
        },
        |_| {},
    );
    store.receive_matching("Written", |a| matches!(a, Action::Written(Ok(()))), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    let added = store
        .state()
        .detail()
        .unwrap()
        .context
        .iter()
        .find(|c| c.title.as_deref() == Some("Plan"))
        .unwrap()
        .id;
    store.send(Action::Detach(added), |_| {});
    store.receive_matching("Written", |a| matches!(a, Action::Written(Ok(()))), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    assert_eq!(store.state().detail().unwrap().context.len(), 2);
}

#[test]
fn the_terminal_stays_off_unless_rb_allows_it() {
    let (_, mut store) = open();
    store.send(Action::ToggleTerminal, |_| {});
    assert!(!store.state().terminal);
    assert!(store.state().notice.as_deref().unwrap().contains("--terminal"));
    store.send(Action::AllowTerminal(true), |s| s.terminal_allowed = true);
    store.send(Action::ToggleTerminal, |s| s.terminal = true);
}

#[test]
fn next_change_walks_the_changed_files() {
    let (_, mut store) = open();
    store.send(Action::NextChange, |_| {});
    assert_eq!(store.state().shown_path(), Some("src/old.rs"));
}

#[test]
fn copying_the_prompt_says_how_many_comments_it_holds() {
    let (_, mut store) = open();
    store.send(Action::Run(Command::CopyPrompt), |_| {});
    store.receive_matching("PromptLoaded", |a| matches!(a, Action::PromptLoaded(Ok(_))), |_| {});
    assert!(store.state().prompt.is_some());
    store.send(Action::Copied, |s| s.prompt = None);
    assert_eq!(
        store.state().notice.as_deref(),
        Some("Copied 2 open comments as a prompt. Paste it into your agent.")
    );
}

#[test]
fn a_self_review_comment_is_accepted_or_dismissed() {
    let (fake, mut store) = open();
    let waiting = |s: &State| {
        let c = s.detail().unwrap().comments.iter().find(|c| c.id == 2).unwrap().clone();
        (c.suggested, c.verdict, c.pulled())
    };
    assert_eq!(waiting(store.state()), (true, None, false));
    store.send(Action::Judge(2, Some(Verdict::Accepted)), |_| {});
    store.receive_matching("Written", |a| matches!(a, Action::Written(Ok(()))), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    assert_eq!(waiting(store.state()), (true, Some(Verdict::Accepted), true));
    assert!(fake.calls().contains(&"POST /api/verdict".to_string()));
    store.send(Action::Judge(2, Some(Verdict::Dismissed)), |_| {});
    store.receive_matching("Written", |a| matches!(a, Action::Written(Ok(()))), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    assert_eq!(waiting(store.state()), (true, Some(Verdict::Dismissed), false));
    assert_eq!(store.state().open_comments(), 2, "dismissed folds away");
}

#[test]
fn the_self_review_prompt_can_be_copied() {
    let (_, mut store) = open();
    store.send(Action::Run(Command::CopySelfReview), |s| s.self_review = true);
    store.receive_matching("PromptLoaded", |a| matches!(a, Action::PromptLoaded(Ok(_))), |_| {});
    assert_eq!(store.state().prompt.as_deref(), Some("Review your own change."));
    store.send(Action::Copied, |s| s.prompt = None);
    assert_eq!(
        store.state().notice.as_deref(),
        Some("Copied the self-review prompt. Paste it into your agent.")
    );
}

#[test]
fn find_opens_moves_and_closes() {
    let (_, mut store) = open();
    store.send(Action::Run(Command::Find), |s| s.find = Some(Find::default()));
    store.send(Action::FindQuery("retry".into()), |s| {
        s.find = Some(Find {
            query: "retry".into(),
            at: 0,
        })
    });
    store.send(Action::FindMove(1), |s| s.find.as_mut().unwrap().at = 1);
    store.send(Action::FindMove(-2), |s| s.find.as_mut().unwrap().at = -1);
    // A new query starts at its first match.
    store.send(Action::FindQuery("retr".into()), |s| {
        s.find = Some(Find {
            query: "retr".into(),
            at: 0,
        })
    });
    // Opening it again keeps what it looks for.
    store.send(Action::ShowFind, |_| {});
    store.send(Action::Dismiss, |s| s.find = None);
}

#[test]
fn scores_prefer_runs_and_word_starts() {
    assert!(score("sync", "src/sync.rs") > score("sync", "src/old/ysnc.rs"));
    assert!(score("xyz", "src/sync.rs").is_none());
    assert_eq!(score("", "anything"), Some(0));
}

#[test]
fn a_thread_is_new_until_you_ack_or_answer_it() {
    let (fake, mut store) = open();
    // Claude answered jeff's first comment, and its self-review waits on
    // him; his own question on sync.rs and the resolved one aren't news.
    assert_eq!(store.state().new_comments(), 2);
    store.send(Action::Ack(1, false), |_| {});
    store.receive_matching("Written", |a| matches!(a, Action::Written(Ok(()))), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    assert!(fake.calls().contains(&"POST /api/ack".to_string()));
    assert_eq!(store.state().new_comments(), 1);
    // Accepting the self-review comment answers it too.
    store.send(Action::Judge(2, Some(Verdict::Accepted)), |_| {});
    store.receive_matching("Written", |a| matches!(a, Action::Written(Ok(()))), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    assert_eq!(store.state().new_comments(), 0);
    store.send(Action::Ack(1, true), |_| {});
    store.receive_matching("Written", |a| matches!(a, Action::Written(Ok(()))), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    assert_eq!(store.state().new_comments(), 1, "undo counts it again");
}

#[test]
fn removing_a_review_asks_first_then_opens_the_next() {
    let (fake, mut store) = open();
    store.send(Action::Run(Command::RemoveReview), |s| {
        s.overlay = Some(Overlay::Remove {
            review: "sync-42".into(),
            selected: 1,
        })
    });
    let rows = store.state().rows();
    assert_eq!(rows[0].label, "Remove #7 Retry failed copies");
    assert_eq!(rows[0].detail, "Deletes its folder, with any changes you made in it");
    // Enter alone keeps it.
    store.send(Action::Choose, |s| s.overlay = None);
    assert!(!fake.calls().contains(&"POST /api/remove".to_string()));

    store.send(Action::AskRemove("sync-42".into()), |_| {});
    store.send(Action::Move(-1), |_| {});
    store.send(Action::Choose, |s| s.overlay = None);
    store.receive_matching(
        "Removed",
        |a| matches!(a, Action::Removed(_, Ok(()))),
        |s| {
            s.notice = Some("Removed #7 Retry failed copies.".into());
        },
    );
    assert!(fake.calls().contains(&"POST /api/remove".to_string()));
    assert_eq!(store.state().review, None);
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    assert_eq!(store.state().review.as_deref(), Some("sync-41"));
}

#[test]
fn addresses_name_a_review_by_its_number() {
    use rb_app::model::{Route, View};
    let files = Route::parse("/pull/7/files", "#src/sync%20old.rs:9");
    assert_eq!(files.view, View::Files);
    assert_eq!(files.number, Some(7));
    assert_eq!(files.file.as_deref(), Some("src/sync old.rs"));
    assert_eq!(files.line, Some(9));
    assert_eq!(Route::parse("/pull/7", "").view, View::Conversation);
    assert_eq!(Route::parse("/pull/7/commits", "").view, View::Commits);
    assert_eq!(Route::parse("/pulls", "").view, View::Pulls);
    assert_eq!(Route::parse("/", ""), Route::default());
    for address in [
        "/",
        "/pulls",
        "/pull/7",
        "/pull/7/commits",
        "/pull/7/files#src/sync.rs:9",
    ] {
        let (path, hash) = address.split_at(address.find('#').unwrap_or(address.len()));
        assert_eq!(Route::parse(path, hash).address(), address);
    }
}

#[test]
fn an_address_waits_for_the_reviews_then_opens_its_pull_request() {
    use rb_app::model::{Route, View};
    let fake = Fake::new();
    let mut store = TestStore::new(State::new(true), Editor::new(Api::new(fake))).non_exhaustive();
    // Before the reviews are read, the number is kept.
    store.send(Action::Navigate(Route::parse("/pull/6", "")), |_| {});
    assert!(store.state().wanted.is_some());
    store.send(Action::Load, |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    let state = store.state();
    assert_eq!(state.review.as_deref(), Some("sync-41"));
    assert_eq!(state.view, View::Conversation);
    assert!(state.wanted.is_none());
    assert_eq!(state.route().address(), "/pull/6");
}

#[test]
fn a_number_nobody_has_shows_the_list_and_says_so() {
    use rb_app::model::{Route, View};
    let (_, mut store) = open();
    store.send(Action::Navigate(Route::parse("/pull/99", "")), |_| {});
    store.send(Action::Load, |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    let state = store.state();
    assert_eq!(state.view, View::Pulls);
    assert!(state.notice.as_deref().is_some_and(|n| n.contains("99")));
}

#[test]
fn files_changed_reads_every_file_and_code_goes_back_to_the_one_it_was_at() {
    use rb_app::model::View;
    let (_, mut store) = open();
    store.send(Action::Run(Command::OpenAsPullRequest), |s| {
        assert_eq!(s.view, View::Conversation);
    });
    assert_eq!(store.state().route().address(), "/pull/7");
    store.send(Action::JumpTo("src/sync.rs".into(), Some(9)), |s| {
        assert_eq!(s.view, View::Files);
    });
    // The conversation read the files its threads are on, sync.rs's two
    // sides and retry.rs's one; Files changed reads old.rs's too.
    texts(&mut store, 4);
    let state = store.state();
    assert!(state.detail().unwrap().files.iter().all(|c| {
        state
            .texts
            .get(&c.path)
            .is_some_and(|t| t.head.is_some() && t.base.is_some())
    }));
    assert_eq!(state.route().address(), "/pull/7/files#src/sync.rs:9");
    store.send(Action::ShowView(View::Editor), |s| {
        assert_eq!(s.view, View::Editor);
        assert_eq!(s.shown_path(), Some("src/sync.rs"));
    });
}

#[test]
fn the_switcher_finds_a_review_by_its_number() {
    let (_, mut store) = open();
    store.send(Action::ShowReviews, |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    store.send(Action::Query("6".into()), |_| {});
    let rows = store.state().rows();
    assert_eq!(rows.first().map(|r| r.label.as_str()), Some("#6 Faster scans"));
}

#[test]
fn copy_link_puts_the_pull_requests_link_on_the_clipboard() {
    let (_, mut store) = open();
    store.send(Action::Run(Command::CopyLink), |s| {
        assert_eq!(s.prompt.as_deref(), Some("http://localhost:7420/pull/7"));
    });
    store.send(Action::Copied, |s| {
        assert!(s.prompt.is_none());
        assert_eq!(s.notice.as_deref(), Some("Copied http://localhost:7420/pull/7."));
    });
}
