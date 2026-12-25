//! The editor's reducer over a fake `rb web`, step by step, with
//! tca-rust's TestStore: what each action changes and what comes back.

use rb_app::api::{Api, Side, Verdict};
use rb_app::fixture::Fake;
use rb_app::model::{Action, Command, Editor, Find, Overlay, Pick, State, Tab, View, score};
use tca::TestStore;

fn open() -> (Fake, TestStore<Editor>) {
    let fake = Fake::new();
    let mut store = TestStore::new(State::new(true), Editor::new(Api::new(fake.clone())))
        // A busy CI runner can take longer than the default second.
        .with_timeout(std::time::Duration::from_secs(15))
        .non_exhaustive();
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
        s.review = Some("sync-40".into());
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
    assert_eq!(store.state().review.as_deref(), Some("sync-40"));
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
    let mut store = TestStore::new(State::new(true), Editor::new(Api::new(fake)))
        // A busy CI runner can take longer than the default second.
        .with_timeout(std::time::Duration::from_secs(15))
        .non_exhaustive();
    // Before the reviews are read, the number is kept.
    store.send(Action::Navigate(Route::parse("/pull/6", "")), |_| {});
    assert!(store.state().wanted.is_some());
    store.send(Action::Load, |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    let state = store.state();
    assert_eq!(state.review.as_deref(), Some("sync-41"));
    assert_eq!(state.view, View::Conversation);
    assert!(state.wanted.is_none());
    assert_eq!(state.route().address(), "/acme/sync/pull/6");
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
    assert_eq!(store.state().route().address(), "/acme/sync/pull/7");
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
    assert_eq!(state.route().address(), "/acme/sync/pull/7/files#src/sync.rs:9");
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
        assert_eq!(s.prompt.as_deref(), Some("http://localhost:7420/acme/sync/pull/7"));
    });
    store.send(Action::Copied, |s| {
        assert!(s.prompt.is_none());
        assert_eq!(
            s.notice.as_deref(),
            Some("Copied http://localhost:7420/acme/sync/pull/7.")
        );
    });
}

#[test]
fn pull_request_mode_has_its_own_address() {
    use rb_app::model::{Route, View};
    let code = Route::parse("/pull/7/code", "#src/sync.rs");
    assert_eq!(code.view, View::Editor);
    assert_eq!(code.number, Some(7));
    assert_eq!(code.file.as_deref(), Some("src/sync.rs"));
    assert_eq!(code.address(), "/pull/7/code#src/sync.rs");
    assert_eq!(Route::parse("/pull/7/code", "").address(), "/pull/7/code");
}

#[test]
fn dot_opens_the_editor_in_pull_request_mode_on_the_file_at_hand() {
    use rb_app::model::{Panel, View};
    let (_, mut store) = open();
    store.send(Action::Run(Command::OpenAsPullRequest), |_| {});
    store.send(Action::JumpTo("src/retry.rs".into(), Some(3)), |_| {});
    texts(&mut store, 4);
    // `>`: the same, in a new tab, and this one stays where it is.
    store.send(Action::OpenPullMode(true), |s| {
        assert_eq!(s.view, View::Files);
        assert_eq!(s.new_tab.as_deref(), Some("/acme/sync/pull/7/code#src/retry.rs"));
    });
    store.send(Action::TabOpened, |s| assert!(s.new_tab.is_none()));
    // `.`: here.
    store.send(Action::OpenPullMode(false), |s| {
        assert_eq!(s.view, View::Editor);
        assert_eq!(s.panel, Panel::Pull);
        assert!(s.sidebar);
        assert_eq!(s.shown_path(), Some("src/retry.rs"));
    });
    assert_eq!(store.state().route().address(), "/acme/sync/pull/7/code#src/retry.rs");
    // The activity bar's Pull Request button hides the side bar, then the
    // explorer's button shows the folders.
    store.send(Action::ShowPanel(Panel::Pull), |s| assert!(!s.sidebar));
    store.send(Action::ShowPanel(Panel::Explorer), |s| {
        assert!(s.sidebar);
        assert_eq!(s.panel, Panel::Explorer);
    });
    assert_eq!(store.state().route().address(), "/");
}

#[test]
fn an_address_opens_pull_request_mode() {
    use rb_app::model::{Panel, Route, View};
    let (_, mut store) = open();
    store.send(Action::Navigate(Route::parse("/pull/7/code", "#src/retry.rs")), |s| {
        assert_eq!(s.view, View::Editor);
        assert_eq!(s.panel, Panel::Pull);
        assert_eq!(s.shown_path(), Some("src/retry.rs"));
    });
}

#[test]
fn the_pull_requests_tree_folds_lone_folders_and_closes_on_request() {
    use rb_app::model::pull_rows;
    use std::collections::BTreeSet;
    let paths: Vec<String> = [
        "src/lib.rs",
        "src/copy/retry.rs",
        "src/copy/sync.rs",
        "docs/guide/retry.md",
        "Cargo.toml",
    ]
    .iter()
    .map(|p| p.to_string())
    .collect();
    let shown = |rows: Vec<rb_app::model::TreeRow>| -> Vec<String> {
        rows.iter()
            .map(|r| format!("{}{}{}", "  ".repeat(r.depth), r.name, if r.folder { "/" } else { "" }))
            .collect()
    };
    assert_eq!(
        shown(pull_rows(&paths, &BTreeSet::new(), false)),
        [
            "docs/guide/",
            "  retry.md",
            "src/",
            "  copy/",
            "    retry.rs",
            "    sync.rs",
            "  lib.rs",
            "Cargo.toml",
        ]
    );
    let closed: BTreeSet<String> = ["src/copy".to_string(), "docs/guide".to_string()].into();
    assert_eq!(
        shown(pull_rows(&paths, &closed, false)),
        ["docs/guide/", "src/", "  copy/", "  lib.rs", "Cargo.toml"]
    );
    assert_eq!(
        shown(pull_rows(&paths, &BTreeSet::new(), true)),
        [
            "Cargo.toml",
            "docs/guide/retry.md",
            "src/copy/retry.rs",
            "src/copy/sync.rs",
            "src/lib.rs",
        ]
    );
}

#[test]
fn hiding_whitespace_leaves_out_lines_that_only_moved_spaces() {
    use rb_app::api::{Change, Status};
    use rb_app::ui::code::patch_with;
    let change = Change {
        path: "a.rs".into(),
        status: Status::Modified,
        ..Change::default()
    };
    let base = "fn a() {\n  one();\n  two();\n}\n";
    let head = "fn a() {\n    one();\n    two();\n    three();\n}\n";
    let all = patch_with("a.rs", &change, base, head, false);
    assert!(all.contains("-  one();"));
    let some = patch_with("a.rs", &change, base, head, true);
    assert!(!some.contains("-  one();"), "{some}");
    assert!(some.contains("     one();"), "{some}");
    assert!(some.contains("+    three();"), "{some}");
    assert!(some.contains("@@ -1,4 +1,5 @@"), "{some}");
    assert!(patch_with("a.rs", &change, "x\n", "  x\n", true).is_empty());
}

fn symbols_read(store: &mut TestStore<Editor>) {
    // It may have come while the files were read.
    if store.state().symbols.is_some() {
        return;
    }
    store.receive_matching(
        "SymbolsLoaded",
        |a| matches!(a, Action::SymbolsLoaded(_, _, Ok(_))),
        |s| assert!(s.symbols.is_some()),
    );
}

fn word(path: &str, line: u32, word: &str) -> rb_app::model::Word {
    rb_app::model::Word {
        path: path.into(),
        line,
        word: word.into(),
        ..Default::default()
    }
}

#[test]
fn the_editor_asks_where_things_are_defined_once() {
    let (fake, mut store) = open();
    symbols_read(&mut store);
    store.send(Action::OpenFile("src/sync.rs".into()), |_| {});
    let asked = fake
        .calls()
        .iter()
        .filter(|c| c.starts_with("GET /api/symbols"))
        .count();
    assert_eq!(asked, 1);
}

#[test]
fn go_to_definition_opens_the_file_at_the_line() {
    let (_, mut store) = open();
    symbols_read(&mut store);
    store.send(Action::OpenFile("src/sync.rs".into()), |_| {});
    store.send(Action::GoToDefinition(word("src/sync.rs", 9, "retry")), |s| {
        assert_eq!(s.shown_path(), Some("src/retry.rs"));
        assert_eq!(s.goto.as_ref().map(|g| (g.0.as_str(), g.1)), Some(("src/retry.rs", 4)));
        assert_eq!(s.highlight.as_ref().map(|w| w.word.as_str()), Some("retry"));
    });
    // In the same file too.
    store.send(Action::GoToDefinition(word("src/sync.rs", 7, "scan")), |s| {
        assert_eq!(s.shown_path(), Some("src/sync.rs"));
        assert_eq!(s.goto.as_ref().map(|g| g.1), Some(14));
    });
    store.send(Action::GoToDefinition(word("src/sync.rs", 7, "Duration")), |s| {
        let peek = s.def_peek.as_ref().expect("a card under the line says why");
        assert!(peek.places.is_empty());
        let said = rb_app::model::not_found(&peek.word, &s.symbols.as_ref().unwrap().0);
        assert!(
            said.starts_with("No definition found for Duration. uh is off"),
            "{said}"
        );
    });
}

#[test]
fn files_changed_peeks_goes_to_definitions_and_back() {
    let (fake, mut store) = open();
    store.send(Action::JumpTo("src/sync.rs".into(), Some(9)), |s| {
        assert_eq!(s.view, View::Files)
    });
    // ⌥-click on `retry`: it's read where things are defined, then shown.
    let had = store.state().symbols.is_some();
    store.send(Action::PeekDefinition(word("src/sync.rs", 9, "retry")), |s| {
        assert_eq!(
            s.pending_def.is_some(),
            !had,
            "it waits only for definitions not read yet"
        );
    });
    if !had {
        store.receive_matching(
            "SymbolsLoaded",
            |a| matches!(a, Action::SymbolsLoaded(_, _, Ok(_))),
            |_| {},
        );
    }
    store.receive_matching(
        "DefPeekText",
        |a| matches!(a, Action::DefPeekText(..)),
        |s| {
            let peek = s.def_peek.as_ref().expect("a peek under the line");
            assert_eq!(peek.places.len(), 1);
            assert_eq!((peek.places[0].path.as_str(), peek.places[0].line), ("src/retry.rs", 4));
            assert!(
                peek.text
                    .as_ref()
                    .is_some_and(|t| t.as_ref().unwrap().contains("pub fn retry"))
            );
        },
    );
    // Go to definition from it: Files changed scrolls to it, with Back.
    store.send(Action::DefPeekGo, |s| {
        assert_eq!(s.view, View::Files);
        assert_eq!(s.at_file, Some(("src/retry.rs".into(), Some(4))));
        assert!(s.def_peek.is_none());
        assert_eq!(s.back.len(), 1);
    });
    store.send(Action::GoBack, |s| {
        assert_eq!(s.at_file, Some(("src/sync.rs".into(), Some(9))));
        assert!(s.back.is_empty());
    });
    // A removed line's `copy` means the base's: its definitions are asked
    // for as they were, and the place is in the base's file.
    let mut copy = word("src/sync.rs", 7, "copy");
    copy.side = Side::Base;
    store.send(Action::PeekDefinition(copy), |_| {});
    store.receive_matching(
        "BaseSymbolsLoaded",
        |a| matches!(a, Action::BaseSymbolsLoaded(_, _, Ok(_))),
        |_| {},
    );
    store.receive_matching(
        "DefPeekText",
        |a| matches!(a, Action::DefPeekText(..)),
        |s| {
            let peek = s.def_peek.as_ref().unwrap();
            assert_eq!(peek.places[0].side, Side::Base);
            assert_eq!(peek.places[0].line, 16);
            let text = peek.text.as_ref().unwrap().as_ref().unwrap();
            assert!(text.contains("/// Copies what changed.\n"), "the base's file: {text}");
        },
    );
    assert!(
        fake.calls()
            .iter()
            .any(|c| c.contains("/api/symbols") && c.contains("side=base"))
    );
    // A name from a library: nothing in the checkout, and the peek says why.
    store.send(Action::GoToDefinition(word("src/sync.rs", 1, "Duration")), |s| {
        let peek = s.def_peek.as_ref().unwrap();
        assert!(peek.places.is_empty());
    });
    store.send(Action::Dismiss, |s| assert!(s.def_peek.is_none()));
}

/// What rb web says of the fixture's names, worked out as it does.
fn read_names(fake: &Fake) {
    let side = |base: bool| {
        let index = rb_names::Index::new(fake.files(base));
        let mut places: Vec<rb_names::Place> = Vec::new();
        let mut files = serde_json::Map::new();
        let paths: Vec<String> = index.paths().map(String::from).collect();
        for path in paths {
            let rows: Vec<serde_json::Value> = index
                .names(&path)
                .into_iter()
                .map(|n| {
                    let to: Vec<usize> = n
                        .answer
                        .to
                        .iter()
                        .map(|&d| {
                            places.push(index.place(d));
                            places.len() - 1
                        })
                        .collect();
                    let how = if n.answer.outside { 2 } else { u8::from(n.answer.guess) };
                    serde_json::json!([n.line, n.col, n.len, how, to])
                })
                .collect();
            files.insert(path, rows.into());
        }
        let places: Vec<_> = places
            .iter()
            .map(|p| serde_json::json!([p.path, p.line, p.col, p.kind.as_str(), p.name]))
            .collect();
        serde_json::json!({ "places": places, "files": files })
    };
    let uses = serde_json::json!({ "count": 2, "uses": [
        { "path": "src/sync.rs", "line": 9, "col": 8, "len": 5, "text": "        retry(3, x)" },
        { "path": "src/sync.rs", "line": 3, "col": 18, "len": 5, "text": "use crate::retry::retry;" },
    ] });
    fake.read_names(side(false), side(true), uses);
}

/// The review in Files changed, with its names read.
fn with_names() -> TestStore<Editor> {
    let fake = Fake::new();
    read_names(&fake);
    let mut store = TestStore::new(State::new(true), Editor::new(Api::new(fake)))
        .with_timeout(std::time::Duration::from_secs(15))
        .non_exhaustive();
    store.send(Action::Load, |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    store.send(Action::JumpTo("src/sync.rs".into(), None), |_| {});
    names_read(&mut store, Side::Head);
    names_read(&mut store, Side::Base);
    store
}

fn names_read(store: &mut TestStore<Editor>, side: Side) {
    store.receive_matching(
        "NamesLoaded",
        move |a| matches!(a, Action::NamesLoaded((s, None), _, _, Ok(_)) if *s == side),
        |_| {},
    );
}

/// A word as a click finds it: with where it starts.
fn clicked(side: Side, line: u32, name: &str) -> rb_app::model::Word {
    let files = Fake::new().files(side == Side::Base);
    let text = &files.iter().find(|(path, _)| path == "src/sync.rs").unwrap().1;
    let col = text.lines().nth(line as usize - 1).unwrap().find(name).unwrap();
    let mut word = word("src/sync.rs", line, name);
    word.side = side;
    word.col = Some(col as u32);
    word
}

#[test]
fn a_variable_goes_to_where_its_bound() {
    let mut store = with_names();
    // `change` on line 9 is the loop's, on line 8; nothing else has that
    // name, and by name alone nothing was found.
    let change = clicked(Side::Head, 9, "change");
    store.send(Action::GoToDefinition(change), |s| {
        assert_eq!(s.at_file, Some(("src/sync.rs".into(), Some(8))));
        assert!(s.symbols.is_none(), "without asking for a list of definitions");
        assert_eq!(s.landed, Some(("src/sync.rs".into(), Side::Head, 8)), "and marks it");
    });
    store.send(Action::HighlightWord(None), |s| {
        assert!(s.landed.is_none(), "until you go on")
    });
    // A parameter, and a parameter of the same name in another function.
    let to = clicked(Side::Head, 9, "to");
    store.send(Action::GoToDefinition(to), |s| {
        assert_eq!(s.at_file.as_ref().unwrap().1, Some(6));
    });
    // A removed line's names, as they were.
    let copy = clicked(Side::Base, 7, "copy");
    store.send(Action::GoToDefinition(copy), |s| {
        assert_eq!(s.at_file, Some(("src/sync.rs".into(), Some(16))));
        assert!(s.at_base);
    });
}

#[test]
fn a_name_from_outside_says_so() {
    let mut store = with_names();
    let duration = clicked(Side::Head, 9, "Duration");
    assert_eq!(store.state().leads(&duration), Some(false), "no link under the pointer");
    store.send(Action::GoToDefinition(duration), |s| {
        let peek = s.def_peek.as_ref().unwrap();
        assert!(peek.places.is_empty());
        assert_eq!(peek.why, rb_app::names::Why::Outside);
        assert_eq!(s.at_file.as_ref().and_then(|f| f.1), None, "nothing moved");
    });
}

#[test]
fn a_definition_goes_to_its_uses() {
    let mut store = with_names();
    let copy = clicked(Side::Head, 18, "copy");
    store.send(Action::GoToDefinition(copy.clone()), |s| {
        assert_eq!(s.def_peek.as_ref().unwrap().uses, Some(None), "on their way");
    });
    store.receive_matching("uses", |a| matches!(a, Action::UsesLoaded(..)), |_| {});
    store.send(Action::GoToUse(1), |s| {
        assert_eq!(s.at_file, Some(("src/sync.rs".into(), Some(3))));
        assert!(s.def_peek.is_none());
        assert_eq!(s.back.last().map(|b| b.line), Some(18));
    });
}

#[test]
fn a_jump_waits_for_the_names() {
    let mut store = with_names();
    let copy = clicked(Side::Head, 9, "copy");
    let review = store.state().review.clone().unwrap();
    store.send(Action::Changed(review), |s| {
        assert!(s.names.is_empty() || s.names_version > 0)
    });
    store.send(Action::GoToDefinition(copy), |s| {
        assert!(s.pending_def.is_some());
        assert!(s.notice.as_deref().unwrap().starts_with("Still finding"));
    });
    store.receive_matching(
        "names",
        |a| matches!(a, Action::NamesLoaded((Side::Head, _), _, _, Ok(_))),
        |_| {},
    );
    assert_eq!(store.state().at_file, Some(("src/sync.rs".into(), Some(18))));
}

/// An answer with nothing in it, as rb web might give for `asked`.
fn answer(store: &TestStore<Editor>, version: u64, uh: bool) -> Action {
    let source = if uh { "uh" } else { "scan" };
    let review = store.state().review.clone().unwrap();
    Action::SymbolsLoaded(review, version, Ok(rb_app::api::Symbols::new(source, vec![], vec![])))
}

/// In Files changed, with the definitions read.
fn in_files() -> (Fake, TestStore<Editor>) {
    let (fake, mut store) = open();
    symbols_read(&mut store);
    store.send(Action::JumpTo("src/sync.rs".into(), Some(9)), |_| {});
    (fake, store)
}

fn base_read(store: &mut TestStore<Editor>) {
    store.receive_matching(
        "BaseSymbolsLoaded",
        |a| matches!(a, Action::BaseSymbolsLoaded(_, _, Ok(_))),
        |_| {},
    );
}

#[test]
fn an_answer_from_before_uh_was_turned_on_isnt_kept() {
    let (_, mut store) = in_files();
    let before = store.state().symbols_version;
    store.send(Action::SetUh(true), |s| assert!(s.symbols.is_none()));
    // What was asked with uh off arrives now.
    let late = answer(&store, before, false);
    store.send(late, |s| assert!(s.symbols.is_none(), "it isn't uh's answer"));
    let now = store.state().symbols_version;
    let uhs = answer(&store, now, true);
    store.send(uhs, |s| assert!(s.symbols.as_ref().is_some_and(|k| k.0.uh)));
    // A change to the files lets both sides go.
    let review = store.state().review.clone().unwrap();
    store.send(Action::Changed(review), |s| {
        assert!(s.symbols.is_none() && s.base_symbols.is_none() && s.symbols_version > now);
    });
}

#[test]
fn a_failed_read_is_said_and_asked_for_again() {
    let (_, mut store) = in_files();
    store.send(Action::SetUh(true), |_| {});
    let retry = || Action::GoToDefinition(word("src/sync.rs", 9, "retry"));
    store.send(retry(), |s| assert!(s.pending_def.is_some()));
    let (review, version) = (store.state().review.clone().unwrap(), store.state().symbols_version);
    store.send(
        Action::SymbolsLoaded(review, version, Err("rb web didn't answer.".into())),
        |s| {
            assert!(
                s.symbols.is_none() && !s.symbols_loading,
                "not an answer with nothing in it"
            );
            assert!(s.notice.as_ref().unwrap().contains("rb web didn't answer."));
        },
    );
    // The next try asks again, and goes there.
    store.send(retry(), |s| assert!(s.symbols_loading));
    symbols_read(&mut store);
    assert_eq!(store.state().at_file, Some(("src/retry.rs".into(), Some(4))));
}

#[test]
fn a_removed_lines_name_goes_to_the_line_it_had_and_back() {
    let (_, mut store) = in_files();
    let mut copy = word("src/sync.rs", 7, "copy");
    copy.side = Side::Base;
    store.send(Action::GoToDefinition(copy.clone()), |_| {});
    base_read(&mut store);
    let state = store.state();
    assert_eq!(state.at_file, Some(("src/sync.rs".into(), Some(16))));
    assert!(state.at_base, "line 16 as it was, not the file's header");
    store.send(Action::GoBack, |s| {
        assert_eq!(s.at_file, Some(("src/sync.rs".into(), Some(7))));
        assert!(s.at_base, "back on the removed line");
    });
    // Another review has its own, and nothing waits for the last one's.
    store.send(Action::OpenReview("retry-7".into()), |s| {
        assert!(s.base_symbols.is_none() && !s.base_symbols_loading && s.pending_def.is_none());
    });
}

#[test]
fn a_definition_a_filter_hides_is_shown() {
    let (_, mut store) = in_files();
    store.send(Action::FilterFiles("sync".into()), |_| {});
    store.send(Action::GoToDefinition(word("src/sync.rs", 9, "retry")), |s| {
        assert!(
            s.shown_files(s.detail().unwrap())
                .iter()
                .any(|f| f.path == "src/retry.rs")
        );
        assert_eq!(s.at_file, Some(("src/retry.rs".into(), Some(4))));
        assert!(s.notice.as_ref().unwrap().contains("src/retry.rs"));
    });
}

#[test]
fn a_jump_you_left_doesnt_pull_you_back() {
    let (_, mut store) = in_files();
    store.send(Action::SetUh(true), |_| {});
    store.send(Action::GoToDefinition(word("src/sync.rs", 9, "retry")), |_| {});
    store.send(Action::ShowView(View::Conversation), |_| {});
    symbols_read(&mut store);
    assert_eq!(store.state().view, View::Conversation);
    assert!(store.state().pending_def.is_none());
}

#[test]
fn uh_giving_up_is_said() {
    let (_, mut store) = in_files();
    store.send(Action::SetUh(true), |_| {});
    let review = store.state().review.clone().unwrap();
    let retry = rb_app::api::Symbol {
        name: "retry".into(),
        qualified: "src/retry.rs::retry".into(),
        kind: "function".into(),
        file: "src/retry.rs".into(),
        line: 4,
        end: 4,
    };
    let mut scan = rb_app::api::Symbols::new("scan", vec![retry], vec![]);
    scan.uh = true;
    scan.failed = "uh stopped on code it couldn't read".into();
    let version = store.state().symbols_version;
    store.send(Action::GoToDefinition(word("src/sync.rs", 9, "retry")), |_| {});
    store.send(Action::SymbolsLoaded(review, version, Ok(scan)), |s| {
        assert_eq!(s.at_file, Some(("src/retry.rs".into(), Some(4))));
        assert!(s.notice.as_ref().unwrap().contains("guesses by name"));
    });
    store.send(Action::GoToDefinition(word("src/sync.rs", 1, "Duration")), |s| {
        let symbols = &s.symbols.as_ref().unwrap().0;
        let why = rb_app::model::not_found(&s.def_peek.as_ref().unwrap().word, symbols);
        assert!(why.contains("uh stopped on code it couldn't read"), "{why}");
    });
}

#[test]
fn uh_is_off_until_turned_on() {
    let (fake, mut store) = open();
    symbols_read(&mut store);
    // Off as rb web starts: definitions by name, none resolved.
    assert!(!store.state().uh_on());
    let symbols = store.state().symbols.clone().expect("asked").0;
    assert!(!symbols.uh);
    assert!(symbols.refs.is_empty());
    // By name only, `retry` still has its one definition.
    store.send(Action::GoToDefinition(word("src/sync.rs", 9, "retry")), |s| {
        assert_eq!(s.goto.as_ref().map(|g| (g.0.as_str(), g.1)), Some(("src/retry.rs", 4)));
    });
    store.send(Action::Run(rb_app::model::Command::ToggleUh), |s| {
        assert_eq!(s.uh, Some(true));
        assert!(s.uh_on());
    });
    symbols_read(&mut store);
    let symbols = store.state().symbols.clone().expect("asked again").0;
    assert!(symbols.uh);
    assert!(!symbols.refs.is_empty());
    assert!(
        fake.calls()
            .iter()
            .any(|c| c.starts_with("GET /api/symbols") && c.contains("uh=1"))
    );
    store.send(Action::SetUh(false), |s| assert!(!s.uh_on()));
    symbols_read(&mut store);
    assert!(!store.state().symbols.clone().expect("asked again").0.uh);
}

/// The Calls panel's rows, one line each: two spaces in for each level,
/// `+`/`~`/`-` for what the review did to it.
fn calls(state: &State) -> Vec<String> {
    use rb_app::calls::Edit;
    let rows = state.calls_rows();
    rows.iter()
        .map(|r| {
            let mark = match r.edit {
                Some(Edit::Added) => " +",
                Some(Edit::Changed) => " ~",
                Some(Edit::Removed) => " -",
                None => "",
            };
            format!("{}{}{}{mark}", "  ".repeat(r.depth), r.word_spaced(), r.name)
        })
        .collect()
}

fn calls_read(store: &mut TestStore<Editor>) {
    store.receive_matching(
        "CallsLoaded",
        |a| matches!(a, Action::CallsLoaded(_, _, _, Ok(_))),
        |_| {},
    );
}

#[test]
fn the_calls_panel_shows_a_files_calls_and_goes_to_them() {
    use rb_app::calls::Scope;
    let (fake, mut store) = open();
    store.send(Action::JumpTo("src/sync.rs".into(), None), |s| {
        assert_eq!(s.view, View::Files)
    });
    let asked = |fake: &Fake| fake.calls().iter().filter(|c| c.contains("/api/calls")).count();
    // Without uh there's nothing to ask for, and turning uh on asks once.
    store.send(Action::ShowCalls(true), |s| assert!(s.calls_slot().is_none()));
    assert_eq!(asked(&fake), 0);
    store.send(Action::SetUh(true), |_| {});
    calls_read(&mut store);
    assert_eq!(asked(&fake), 1);
    assert_eq!(calls(store.state()), ["sync ~"]);

    let key = store.state().calls_rows()[0].key.clone();
    store.send(Action::CallsToggle(key), |s| {
        assert_eq!(calls(s), ["sync ~", "  scan", "  copy"], "what it calls in this file");
    });
    store.send(Action::CallsChangedOnly(true), |s| assert_eq!(calls(s), ["sync ~"]));
    store.send(Action::CallsChangedOnly(false), |_| {});

    // A name goes to its code, with Back to the line before.
    let copy = store.state().calls_rows()[2].key.clone();
    store.send(Action::CallsGo(copy, Some(("src/sync.rs".into(), 9))), |s| {
        assert_eq!(s.at_file, Some(("src/sync.rs".into(), Some(18))));
        assert_eq!(s.back.len(), 1);
        assert!(
            s.revealed.contains_key("src/sync.rs"),
            "its lines show, though it didn't change"
        );
    });
    store.send(Action::GoBack, |s| {
        assert_eq!(s.at_file, Some(("src/sync.rs".into(), Some(9))))
    });

    // From the editor, however many jumps on, back to the very line.
    let left = |line| rb_app::model::Back {
        view: View::Files,
        path: "src/sync.rs".into(),
        line,
        side: Side::Head,
    };
    let mut state = store.state().clone();
    state.view = View::Editor;
    state.back = vec![
        left(9),
        rb_app::model::Back {
            view: View::Editor,
            ..left(3)
        },
    ];
    let mut away = TestStore::new(state, Editor::new(Api::new(fake.clone())))
        .with_timeout(std::time::Duration::from_secs(5))
        .non_exhaustive();
    away.send(Action::BackToFiles, |s| {
        assert_eq!(s.view, View::Files);
        assert_eq!(s.at_file, Some(("src/sync.rs".into(), Some(9))));
        assert!(s.back.is_empty());
    });

    // All files: the changed ones, and a call into another file.
    store.send(Action::CallsScope(Scope::Review), |_| {});
    calls_read(&mut store);
    let files: Vec<String> = calls(store.state());
    assert!(files.iter().any(|r| r.trim().starts_with("retry.rs")), "{files:?}");
    assert!(files.iter().any(|r| r.trim().starts_with("old.rs")), "{files:?}");
    store.send(Action::CallsScope(Scope::File), |_| {});
    assert_eq!(asked(&fake), 2, "an answer it has isn't asked for again");
}

#[test]
fn a_removed_function_is_shown_in_the_files_old_version() {
    let (_, mut store) = open();
    store.send(Action::JumpTo("src/old.rs".into(), None), |_| {});
    store.send(Action::SetUh(true), |_| {});
    store.send(Action::ShowCalls(true), |_| {});
    calls_read(&mut store);
    assert_eq!(calls(store.state()), ["old -"]);
    let key = store.state().calls_rows()[0].key.clone();
    store.send(Action::CallsGo(key, None), |s| {
        assert!(s.at_base);
        assert_eq!(s.at_file, Some(("src/old.rs".into(), Some(2))));
    });
}

#[test]
fn settings_take_uhs_extras_or_just_the_calls_panel_away() {
    let settings = |uh, uh_extras, calls_panel| Action::Settings {
        terminal: false,
        uh,
        uh_extras,
        calls_panel,
    };
    let (fake, mut store) = open();
    store.send(Action::ShowCommands, |_| {});
    let on_offer = |s: &State| {
        s.rows()
            .iter()
            .any(|r| matches!(r.pick, Pick::Command(Command::ToggleUh)))
    };
    assert!(store.state().has_calls() && on_offer(store.state()));
    store.send(Action::SetUh(true), |s| assert!(s.uh_on()));
    symbols_read(&mut store);
    let asked = fake.calls().len();
    // Without the panel, the rest stays.
    store.send(settings(true, true, false), |s| {
        assert!(!s.has_calls());
        assert!(s.uh_on() && on_offer(s));
    });
    // Without any of it, uh can't be turned on, and a name goes nowhere.
    store.send(settings(true, false, true), |s| {
        assert!(!s.has_calls() && !s.uh_on() && !on_offer(s));
    });
    store.send(Action::SetUh(true), |s| assert!(!s.uh_on()));
    store.send(Action::GoToDefinition(word("src/sync.rs", 9, "retry")), |s| {
        assert!(s.goto.is_none() && s.peek.is_none() && s.def_peek.is_none());
    });
    store.send(Action::PeekDefinition(word("src/sync.rs", 9, "retry")), |s| {
        assert!(s.def_peek.is_none())
    });
    assert_eq!(fake.calls().len(), asked, "nothing more is asked of rb web");
}

#[test]
fn go_to_definition_goes_where_uh_resolved_the_name() {
    use rb_app::api::{Ref, Symbol, Symbols};
    let (_, mut store) = open();
    symbols_read(&mut store);
    let def = |name: &str, file: &str, line: u32| Symbol {
        name: name.into(),
        qualified: format!("{file}::{name}"),
        kind: "function".into(),
        file: file.into(),
        line,
        end: line + 2,
    };
    // Two `copy`s: uh says line 9 of sync.rs calls the one in retry.rs,
    // though the one in sync.rs is nearer.
    let symbols = Symbols::new(
        "uh",
        vec![def("copy", "src/sync.rs", 18), def("copy", "src/retry.rs", 12)],
        vec![Ref {
            file: "src/sync.rs".into(),
            line: 9,
            name: "copy".into(),
            to: vec![1],
        }],
    );
    let review = store.state().review.clone().expect("a review");
    let version = store.state().symbols_version;
    store.send(Action::SymbolsLoaded(review, version, Ok(symbols)), |_| {});
    store.send(Action::GoToDefinition(word("src/sync.rs", 9, "copy")), |s| {
        assert!(s.peek.is_none());
        assert_eq!(s.goto.as_ref().map(|g| (g.0.as_str(), g.1)), Some(("src/retry.rs", 12)));
    });
    // A use uh didn't resolve lists both, this file's first.
    store.send(Action::GoToDefinition(word("src/sync.rs", 30, "copy")), |s| {
        let peek = s.peek.as_ref().expect("a peek");
        assert_eq!(peek.title, "2 definitions of copy");
        let places: Vec<_> = peek.places.iter().map(|p| (p.path.as_str(), p.line)).collect();
        assert_eq!(places, [("src/sync.rs", 18), ("src/retry.rs", 12)]);
    });
    store.send(Action::GoToLine("src/retry.rs".into(), 12), |s| {
        assert!(s.peek.is_none());
        assert_eq!(s.shown_path(), Some("src/retry.rs"));
    });
}

fn shown(store: &TestStore<Editor>) -> Vec<String> {
    store.state().pulls_shown().iter().map(|r| r.name.clone()).collect()
}

#[test]
fn the_lists_keep_self_and_external_reviews_apart() {
    use rb_app::model::View;
    use rb_query::{Kind, Status};
    let (_, mut store) = open();
    // Open self reviews first, as there are some.
    assert_eq!(store.state().pulls_filter(), "is:open is:self");
    assert_eq!(shown(&store), ["sync-42", "sync-40"]);
    let counts = store.state().pulls_counts();
    assert_eq!((counts.own, counts.external), (2, 2));
    assert_eq!((counts.open, counts.closed, counts.archived), (2, 1, 0));
    store.send(Action::PullsKind(Kind::External), |s| assert_eq!(s.view, View::Pulls));
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    assert_eq!(store.state().pulls_filter(), "is:open is:external");
    assert_eq!(shown(&store), ["sync-41", "partner-export"]);
    assert_eq!(store.state().route().address(), "/pulls?q=is:open+is:external");
    store.send(Action::PullsStatus(Status::Archived), |_| {});
    assert_eq!(shown(&store), ["api-118"]);
    // One repository, from the picker.
    store.send(Action::PullsStatus(Status::Open), |_| {});
    store.send(Action::PullsRepo(Some("local/partner-export".into())), |_| {});
    assert_eq!(shown(&store), ["partner-export"]);
    assert!(
        store
            .state()
            .route()
            .address()
            .starts_with("/local/partner-export/pulls")
    );
    assert_eq!(
        store.state().repositories(),
        vec![
            ("acme/api".to_string(), 0),
            ("acme/sync".to_string(), 3),
            ("local/partner-export".to_string(), 1)
        ]
    );
}

#[test]
fn the_search_bar_offers_tags_and_titles_in_any_case() {
    use rb_query::Suggestion;
    let (_, mut store) = open();
    // A tag's key, then its values, whatever the case typed.
    store.send(Action::PullsQuery("is:open JIRA:sync".into()), |s| {
        assert!(s.pulls_suggest)
    });
    let offered = store.state().suggestions();
    assert!(
        offered
            .iter()
            .any(|s| matches!(s, Suggestion::Word { key, value, .. } if key == "jira" && value == "SYNC-412")),
        "{offered:?}"
    );
    let pick = offered
        .into_iter()
        .find(|s| matches!(s, Suggestion::Word { .. }))
        .unwrap();
    store.send(Action::PullsPick(pick), |s| assert!(!s.pulls_suggest));
    assert_eq!(store.state().pulls_filter(), "is:open jira:SYNC-412 ");
    assert_eq!(shown(&store), ["sync-42", "sync-40"]);
    // A bare word finds titles and tags across both lists.
    store.send(Action::PullsQuery("is:open sync-418".into()), |_| {});
    assert_eq!(shown(&store), ["sync-41"]);
    store.send(Action::PullsQuery("scans".into()), |_| {});
    assert_eq!(shown(&store), ["sync-41"]);
    // A tag's chip on a list filters by it.
    store.send(Action::ShowView(rb_app::model::View::Pulls), |_| {});
    store.send(Action::FilterTag("team".into(), "platform".into()), |_| {});
    assert_eq!(shown(&store), ["sync-41"]);
}

#[test]
fn tags_archiving_and_moving_lists_go_through_rb_web() {
    use rb_app::model::View;
    let (fake, mut store) = open();
    store.send(Action::TagEditor(Some(String::new())), |s| {
        assert_eq!(s.tag_editor.as_deref(), Some(""))
    });
    // Tags that only differ in case are the same tag.
    store.send(Action::AddTag("Jira:sync-412".into()), |_| {});
    store.receive_matching("Said", |a| matches!(a, Action::Said(Ok(_), _)), |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    let tags = |store: &TestStore<Editor>| store.state().review_row("sync-42").unwrap().tags.len();
    assert_eq!(tags(&store), 2);
    store.send(Action::AddTag("customer:Initech".into()), |_| {});
    store.receive_matching("Said", |a| matches!(a, Action::Said(Ok(_), _)), |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    assert_eq!(tags(&store), 3);
    // A key that names a filter isn't a tag.
    store.send(Action::AddTag("is:open".into()), |s| assert!(s.notice.is_some()));
    store.send(Action::RemoveTag("customer".into(), "initech".into()), |_| {});
    store.receive_matching("Said", |a| matches!(a, Action::Said(Ok(_), _)), |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    assert_eq!(tags(&store), 2);
    store.send(Action::Archive(false), |_| {});
    store.receive_matching(
        "Said",
        |a| matches!(a, Action::Said(Ok(_), _)),
        |s| {
            assert_eq!(s.notice.as_deref(), Some("Archived. Nothing changed on GitHub."));
        },
    );
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    assert_eq!(store.state().review_row("sync-42").unwrap().status, "archived");
    store.send(Action::SetKind("external".into()), |_| {});
    store.receive_matching("Said", |a| matches!(a, Action::Said(Ok(_), _)), |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    assert!(store.state().review_row("sync-42").unwrap().external());
    for call in ["POST /api/tag", "POST /api/archive", "POST /api/kind"] {
        assert!(fake.calls().contains(&call.to_string()), "{call}");
    }
    let _ = View::Pulls;
}

#[test]
fn closing_asks_first_and_finish_your_review_posts_the_pending_comments() {
    use rb_app::model::PullConfirm;
    let (fake, mut store) = open();
    store.send(Action::OpenPull("sync-41".into()), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    assert_eq!(store.state().review_row("sync-41").unwrap().pending, 2);
    // Close only asks; nothing reaches GitHub until the yes.
    store.send(Action::AskPull(Some(PullConfirm::Close)), |_| {});
    assert!(!fake.calls().contains(&"POST /api/close".to_string()));
    store.send(Action::AskPull(None), |s| assert_eq!(s.pull_confirm, None));
    store.send(Action::Finish(Some("COMMENT".into())), |_| {});
    store.send(Action::FinishBody("Close, one question.".into()), |_| {});
    store.send(Action::Finish(Some("REQUEST_CHANGES".into())), |s| {
        let finish = s.finish.as_ref().unwrap();
        assert_eq!(finish.body, "Close, one question.");
        assert_eq!(finish.event, "REQUEST_CHANGES");
    });
    store.send(Action::SubmitReview, |s| assert!(s.finish.as_ref().unwrap().sending));
    store.receive_matching(
        "Said",
        |a| matches!(a, Action::Said(Ok(_), _)),
        |s| {
            assert_eq!(s.finish, None);
            assert_eq!(
                s.notice.as_deref(),
                Some("Posted your review with 2 comments to acme/sync#41.")
            );
        },
    );
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    assert_eq!(store.state().review_row("sync-41").unwrap().pending, 0);
    store.send(Action::AskPull(Some(PullConfirm::Close)), |_| {});
    store.send(Action::ConfirmPull, |s| assert_eq!(s.pull_confirm, None));
    store.receive_matching(
        "Said",
        |a| matches!(a, Action::Said(Ok(_), _)),
        |s| {
            assert_eq!(s.notice.as_deref(), Some("Closed acme/sync#41 on GitHub."));
        },
    );
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    assert_eq!(store.state().review_row("sync-41").unwrap().status, "closed");
}

#[test]
fn shift_j_and_k_go_down_and_up_the_stack() {
    let (_, mut store) = open();
    assert_eq!(
        store
            .state()
            .review_row("sync-42")
            .unwrap()
            .stack
            .as_ref()
            .unwrap()
            .position,
        2
    );
    store.send(Action::StackMove(1), |s| {
        assert_eq!(s.review.as_deref(), Some("sync-42"))
    });
    store.send(Action::StackMove(-1), |s| {
        assert_eq!(s.review.as_deref(), Some("sync-40"))
    });
}

#[test]
fn addresses_name_a_repository_and_a_filter() {
    use rb_app::model::{Route, View};
    let list = Route::parse("/acme/api/pulls?q=is%3Aopen+jira%3ASYNC-412", "");
    assert_eq!(list.view, View::Pulls);
    assert_eq!(list.repo.as_deref(), Some("acme/api"));
    assert_eq!(list.query.as_deref(), Some("is:open jira:SYNC-412"));
    assert_eq!(list.address(), "/acme/api/pulls?q=is:open+jira:SYNC-412");
    let one = Route::parse("/acme/api/pull/7/files", "");
    assert_eq!(
        (one.view, one.number, one.repo.as_deref()),
        (View::Files, Some(7), Some("acme/api"))
    );
    assert_eq!(one.address(), "/acme/api/pull/7/files");
    assert_eq!(Route::parse("/pulls", "").address(), "/pulls");
}

#[test]
fn the_comments_view_groups_conversations_by_review_in_the_links_order() {
    use rb_app::model::{Route, View};
    let (fake, mut store) = open();
    store.send(
        Action::Navigate(Route::parse("/pulls/comments?q=jira:&order=6,99,7,six", "")),
        |s| assert_eq!(s.view, View::Comments),
    );
    store.receive_matching("CommentsLoaded", |a| matches!(a, Action::CommentsLoaded(Ok(_))), |_| {});
    let page = store.state().comments.clone().unwrap().unwrap();
    let order: Vec<u64> = page.reviews.iter().map(|r| r.number).collect();
    // #6 and #7 as the link asks, then the rest; 99 isn't there, and "six"
    // isn't a number, and neither hides anything.
    assert_eq!(order, vec![6, 7, 8]);
    assert_eq!(page.order.skipped, vec![99]);
    assert_eq!(page.order.unread, 1);
    assert_eq!(store.state().route().address(), "/pulls/comments?q=jira:&order=6,99,7");
    // Unresolved ones, each with its hunk.
    let sync = &page.reviews[1];
    // The resolved one is left out; the five hunk notes are conversations
    // like any other.
    assert_eq!(sync.conversations.len(), 8, "the resolved one is left out");
    let first = &sync.conversations[0];
    assert!(first.hunk.in_diff && first.hunk.lines.iter().any(|l| l.kind == "+"));
    assert!(page.reviews[0].conversations.iter().all(|c| c.pending));
    // More lines below a hunk, from rb web.
    let before = first.hunk.lines.len();
    assert!(first.hunk.below > 0);
    store.send(Action::MoreLines(7, first.comment.id, false), |_| {});
    store.receive_matching("HunkLoaded", |a| matches!(a, Action::HunkLoaded(_, _, Ok(_))), |_| {});
    let more = store.state().more_lines[&(7, first.comment.id)].2.clone().unwrap();
    assert!(more.lines.len() > before && more.below < first.hunk.below, "{more:?}");
    // Folding.
    store.send(Action::FoldAll(false), |s| assert_eq!(s.comments_folded.len(), 3));
    store.send(Action::FoldReview(7), |s| assert!(!s.comments_folded.contains(&7)));
    store.send(Action::FoldThread(7, 1), |s| {
        assert!(s.threads_folded.contains(&(7, 1)))
    });
    store.send(Action::FoldAll(true), |s| {
        assert!(s.comments_folded.is_empty() && s.threads_folded.is_empty())
    });
    // A reply and a resolve, in place.
    store.send(Action::ReplyIn(Some((7, 3))), |_| {});
    store.send(Action::ReplyInText("It doesn't.".into()), |_| {});
    store.send(Action::SendReplyIn, |s| assert_eq!(s.reply_in, None));
    store.receive_matching("ChangedIn", |a| matches!(a, Action::ChangedIn(Ok(_))), |_| {});
    store.receive_matching("CommentsLoaded", |a| matches!(a, Action::CommentsLoaded(Ok(_))), |_| {});
    store.send(Action::ResolveIn(7, 3, true), |_| {});
    store.receive_matching("ChangedIn", |a| matches!(a, Action::ChangedIn(Ok(_))), |_| {});
    store.receive_matching("CommentsLoaded", |a| matches!(a, Action::CommentsLoaded(Ok(_))), |_| {});
    let page = store.state().comments.clone().unwrap().unwrap();
    let sync = page.reviews.iter().find(|r| r.number == 7).unwrap();
    assert_eq!(sync.conversations.len(), 7, "the resolved one leaves the list");
    assert!(fake.calls().contains(&"POST /api/reply".to_string()));
    assert!(fake.calls().contains(&"POST /api/resolve".to_string()));
    // The usual order drops the link's.
    store.send(Action::UsualOrder, |s| assert_eq!(s.pulls_order, None));
    store.receive_matching("CommentsLoaded", |a| matches!(a, Action::CommentsLoaded(Ok(_))), |_| {});
    // Resolved ones, and back to the reviews.
    store.send(Action::PullsQuery("jira: is:resolved".into()), |_| {});
    store.receive_matching("CommentsLoaded", |a| matches!(a, Action::CommentsLoaded(Ok(_))), |_| {});
    let page = store.state().comments.clone().unwrap().unwrap();
    assert_eq!(page.reviews.iter().map(|r| r.conversations.len()).sum::<usize>(), 2);
    store.send(Action::ShowComments(false), |s| assert_eq!(s.view, View::Pulls));
}

#[test]
fn the_list_of_reviews_takes_an_order_too() {
    use rb_app::model::Route;
    let (_, mut store) = open();
    store.send(
        Action::Navigate(Route::parse("/pulls?q=is:open+is:external&order=8,5", "")),
        |_| {},
    );
    assert_eq!(shown(&store), ["partner-export", "sync-41"]);
    let (placed, skipped, unread) = store.state().pulls_order_note().unwrap();
    assert_eq!((placed, skipped, unread), (vec![8], vec![5], 0));
    store.send(Action::UsualOrder, |_| {});
    assert_eq!(shown(&store), ["sync-41", "partner-export"]);
}
