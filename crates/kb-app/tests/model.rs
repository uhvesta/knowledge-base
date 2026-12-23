//! The app's reducer on a real vault, step by step, with tca-rust's
//! TestStore: what each action changes, and what its effects send back.

use std::sync::Arc;

use kb_app::backend::Backend as _;
use kb_app::local::LocalBackend;
use kb_app::model::{
    Action, App, CommentsView, GraphScope, GraphView, HistoryFilter, ItemKind, Layout, PALETTE_LIMIT, PALETTE_ROWS,
    Route, SIDEBAR_MAX, SIDEBAR_MIN, SIDEBAR_WIDTH, Scope, Section, State, palette_items,
};
use kb_core::layers::{Layer, SetupChange};
use kb_core::{Actor, Status, ThreadState, Vault};
use tca::TestStore;

fn store() -> (tempfile::TempDir, TestStore<App>) {
    store_with(|_| {})
}

/// A store over the fixture, with whatever `more` writes beside it.
fn store_with(more: impl FnOnce(&std::path::Path)) -> (tempfile::TempDir, TestStore<App>) {
    let dir = tempfile::tempdir().unwrap();
    kb_app::fixture::fill(dir.path());
    more(dir.path());
    // This computer's settings, kept beside the vault for the test.
    let backend = Arc::new(
        LocalBackend::new(dir.path().to_path_buf(), Actor::Human("jeff".into()))
            .with_store(dir.path().join(".kb").join("test-store")),
    );
    let mut store = TestStore::new(State::default(), App::new(backend))
        // A busy CI runner can take longer than the default second.
        .with_timeout(std::time::Duration::from_secs(15))
        .non_exhaustive();
    store.send(Action::Load, |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    (dir, store)
}

fn id(store: &TestStore<App>, title: &str) -> String {
    store
        .state()
        .library
        .as_ref()
        .unwrap()
        .by_title(title)
        .unwrap()
        .summary
        .id
        .clone()
}

fn vault(dir: &tempfile::TempDir) -> Vault {
    Vault::open(dir.path(), Actor::Cli { machine: "test".into() }).unwrap()
}

#[test]
fn loading_opens_the_latest_active_note() {
    let (_dir, store) = store();
    let state = store.state();
    let open = state.selected_row().unwrap();
    assert_eq!(open.summary.title, "Sync engine design");
    assert_eq!(state.open_detail().unwrap().view.note.title, "Sync engine design");
    // Its place in the tree is shown.
    let parent = id(&store, "Knowledge base app");
    assert!(state.expanded.contains(&parent), "{:?}", state.expanded);
}

#[test]
fn a_note_waiting_to_be_picked_up_carries_its_handoff() {
    let (_dir, store) = store();
    let library = store.state().library.as_ref().unwrap();
    let resolver = library.by_title("Conflict resolver").unwrap();
    assert_eq!(resolver.summary.status, Status::Todo);
    let handoff = resolver.handoff.clone().unwrap();
    assert_eq!(handoff.by, "Claude Code via cli");
    assert_eq!(handoff.resume, "wire the merge driver into the commit loop.");
    assert!(library.by_title("Sync engine design").unwrap().handoff.is_none());
}

#[test]
fn setting_a_status_shows_at_once_and_is_saved() {
    let (dir, mut store) = store();
    let note = id(&store, "Read the Logseq DB post");
    store.send(Action::SetStatus(note.clone(), Status::Active), |state| {
        let library = state.library.as_mut().unwrap();
        let row = library.notes.iter_mut().find(|n| n.summary.id == note).unwrap();
        row.summary.status = Status::Active;
    });
    store.receive_matching("Applied", |a| matches!(a, Action::Applied(Ok(()))), |_| {});
    assert_eq!(vault(&dir).resolve(&note).unwrap().summary.status, Status::Active);
}

#[test]
fn a_failed_write_shows_why_and_puts_the_status_back() {
    let (dir, mut store) = store();
    let note = id(&store, "GPUI notes");
    vault(&dir).delete(&note).unwrap();
    store.send(Action::SetStatus(note.clone(), Status::Active), |_| {});
    store.receive_matching(
        "Applied",
        |a| matches!(a, Action::Applied(Err(_))),
        |state| {
            assert!(state.error.as_deref().is_some_and(|e| !e.is_empty()));
        },
    );
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    let state = store.state();
    assert!(state.error.is_some(), "the reload keeps the write's error");
    let row = state
        .library
        .as_ref()
        .unwrap()
        .notes
        .iter()
        .find(|n| n.summary.id == note);
    assert!(row.is_none_or(|row| row.summary.status == Status::Done), "{row:?}");
}

#[test]
fn the_palette_lists_matches_then_a_new_note() {
    let (_dir, mut store) = store();
    store.send(Action::OpenPalette, |_| {});
    store.send(Action::PaletteQuery("sync".into()), |state| {
        state.palette.as_mut().unwrap().query = "sync".into()
    });
    let items = palette_items(store.state());
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
    assert!(labels.contains(&"Sync engine design"), "{labels:?}");
    assert_eq!(labels.last().copied(), Some("New note: sync"), "{labels:?}");
}

#[test]
fn matches_in_text_keep_the_picked_row_and_stay_until_the_next_ones_come() {
    let (_dir, mut store) = store();
    store.send(Action::OpenPalette, |_| {});
    store.send(Action::PaletteQuery("spike".into()), |_| {});
    // The titles come at once; the person picks the last row before the
    // matches in the notes' text arrive.
    let before = palette_items(store.state());
    let last = before.len() - 1;
    assert_eq!(before[last].label, "New note: spike");
    store.send(Action::PaletteMove(last as isize), |_| {});
    store.receive_matching("PaletteHits", |a| matches!(a, Action::PaletteHits(..)), |_| {});
    let after = palette_items(store.state());
    assert!(
        after.len() > before.len(),
        "a note mentions the spike in its text: {after:?}"
    );
    let selected = store.state().palette.as_ref().unwrap().selected;
    assert_eq!(after[selected].label, "New note: spike", "{after:?}");

    // Another key keeps those matches showing until its own come.
    store.send(Action::PaletteQuery("spike p".into()), |_| {});
    assert!(!store.state().palette.as_ref().unwrap().hits.is_empty());
    store.receive_matching("PaletteHits", |a| matches!(a, Action::PaletteHits(..)), |_| {});
    // Clearing the field clears them.
    store.send(Action::PaletteQuery(String::new()), |_| {});
    assert!(store.state().palette.as_ref().unwrap().hits.is_empty());
}

fn selected(store: &TestStore<App>) -> usize {
    store.state().palette.as_ref().unwrap().selected
}

#[test]
fn the_palette_moves_by_rows_by_pages_and_to_either_end() {
    let (_dir, mut store) = store();
    store.send(Action::OpenPalette, |_| {});
    store.send(Action::PaletteQuery(">".into()), |_| {});
    let count = palette_items(store.state()).len();
    assert!(count > 2 * PALETTE_ROWS, "more commands than two pages: {count}");

    // A page down moves a whole page, and stops at the last row.
    store.send(Action::PalettePage(1), |_| {});
    assert_eq!(selected(&store), PALETTE_ROWS);
    store.send(Action::PalettePage(10), |_| {});
    assert_eq!(selected(&store), count - 1);
    // A row down from the last wraps round to the first; a page up from
    // the first stays there.
    store.send(Action::PaletteMove(1), |_| {});
    assert_eq!(selected(&store), 0);
    store.send(Action::PalettePage(-1), |_| {});
    assert_eq!(selected(&store), 0);
    store.send(Action::PaletteMove(-1), |_| {});
    assert_eq!(selected(&store), count - 1);
    // Home and End, and the pointer, pick a row by its place.
    store.send(Action::PaletteSelect(0), |_| {});
    assert_eq!(selected(&store), 0);
    store.send(Action::PaletteSelect(usize::MAX), |_| {});
    assert_eq!(selected(&store), count - 1);
    store.send(Action::PaletteSelect(3), |_| {});
    assert_eq!(selected(&store), 3);
    store.send(Action::PaletteRun, |_| {});
    assert!(
        store.state().palette.is_none(),
        "the fourth command ran and closed the palette"
    );
}

#[test]
fn the_palette_lists_many_matches_and_keeps_the_new_note_row() {
    let (_dir, mut store) = store_with(|root| {
        for n in 0..80 {
            let file = format!("---\nid: SPIKE{n:03}\ntitle: Spike {n}\nstatus: todo\n---\n\n# Spike {n}\n");
            std::fs::write(root.join(format!("spike-{n}.md")), file).unwrap();
        }
    });
    store.send(Action::OpenPalette, |_| {});
    store.send(Action::PaletteQuery("spike".into()), |_| {});
    let items = palette_items(store.state());
    assert_eq!(items.len(), PALETTE_LIMIT);
    assert_eq!(items.last().unwrap().label, "New note: spike");
    // The last of them is a keypress away, past the first page.
    store.send(Action::PaletteMove(-1), |_| {});
    assert_eq!(selected(&store), PALETTE_LIMIT - 1);
}

#[test]
fn a_new_note_from_a_board_column_starts_in_its_status() {
    let (dir, mut store) = store();
    store.send(Action::NewNote(Status::Blocked), |state| {
        assert_eq!(state.palette.as_ref().unwrap().status, Some(Status::Blocked));
    });
    store.send(Action::PaletteQuery("Waiting on review".into()), |_| {});
    let first = palette_items(store.state()).into_iter().next().unwrap();
    assert_eq!(first.label, "New note: Waiting on review");
    store.send(Action::PaletteRun, |state| {
        state.palette = None;
        state.opening = Some("Waiting on review".into());
    });
    store.receive_matching("Applied", |a| matches!(a, Action::Applied(Ok(()))), |_| {});
    store.receive_matching(
        "Loaded",
        |a| matches!(a, Action::Loaded(Ok(_))),
        |state| state.opening = None,
    );
    assert_eq!(
        vault(&dir).resolve("Waiting on review").unwrap().summary.status,
        Status::Blocked
    );
    assert_eq!(store.state().selected_row().unwrap().summary.title, "Waiting on review");
}

#[test]
fn commands_open_scopes_and_the_board() {
    let (_dir, mut store) = store();
    store.send(Action::OpenPalette, |_| {});
    store.send(Action::PaletteQuery(">board".into()), |_| {});
    let items = palette_items(store.state());
    let board = items
        .iter()
        .position(|i| matches!(i.kind, ItemKind::Command(_)) && i.label.contains("board"))
        .unwrap();
    store.send(Action::PalettePick(board), |state| {
        state.route = Route::Board;
        state.palette = None;
    });
    store.send(Action::ShowScope(Scope::Tag("sync".into())), |state| {
        state.scope = Scope::Tag("sync".into())
    });
}

#[test]
fn ticking_a_task_rewrites_only_that_line() {
    let (dir, mut store) = store();
    let note = id(&store, "Sync engine design");
    let body = store.state().open_detail().unwrap().view.body.clone();
    let line = body.lines().position(|l| l.contains("push interval")).unwrap();
    store.send(Action::ToggleTask(note.clone(), line), |state| {
        let body = &mut state.detail.as_mut().unwrap().view.body;
        *body = body.replace("- [ ] Decide the push", "- [x] Decide the push");
    });
    store.receive_matching("Applied", |a| matches!(a, Action::Applied(Ok(()))), |_| {});
    let saved = vault(&dir).resolve(&note).unwrap();
    assert!(saved.note.body().contains("- [x] Decide the push interval on iOS"));
    assert!(saved.note.body().contains("- [ ] Merge frontmatter lists"));
    assert_eq!(saved.summary.status, Status::Active);
}

#[test]
fn a_tick_right_after_an_undo_keeps_the_undo() {
    let (dir, mut store) = store();
    let note = id(&store, "Sync engine design");
    let tick = |store: &mut TestStore<App>, words: &str| {
        let body = store.state().open_detail().unwrap().view.body.clone();
        let line = body.lines().position(|l| l.contains(words)).unwrap();
        store.send(Action::ToggleTask(note.clone(), line), |_| {});
    };
    tick(&mut store, "push interval");
    saved(&mut store);
    tick(&mut store, "Merge frontmatter");
    saved(&mut store);
    // Undo the last tick, and tick another task before the note reloads.
    store.send(Action::UndoChange, |_| {});
    store.receive_matching("Applied", |a| matches!(a, Action::Applied(Ok(()))), |_| {});
    tick(&mut store, "gitoxide");
    store.receive_matching("Applied", |a| matches!(a, Action::Applied(Ok(()))), |_| {});
    let body = vault(&dir).resolve(&note).unwrap().note.body().to_string();
    assert!(
        body.contains("- [ ] Merge frontmatter"),
        "the undo stays undone:\n{body}"
    );
    assert!(body.contains("- [x] Decide the push interval"), "{body}");
    assert!(body.contains("- [ ] Pick gitoxide"), "{body}");
}

#[test]
fn editing_a_block_in_place_rewrites_only_that_block() {
    let (dir, mut store) = store();
    let note = id(&store, "Sync engine design");
    let body = store.state().open_detail().unwrap().view.body.clone();
    let original = "- [ ] Merge frontmatter lists";
    let start = body.find(original).unwrap();
    let range = start..start + original.len();
    let text = "- [ ] Merge front matter lists **first**".to_string();
    store.send(
        Action::EditBlock {
            note: note.clone(),
            range,
            original: original.into(),
            text: text.clone(),
        },
        |state| {
            let body = &mut state.detail.as_mut().unwrap().view.body;
            *body = body.replace(original, &text);
        },
    );
    store.receive_matching("Applied", |a| matches!(a, Action::Applied(Ok(()))), |_| {});
    let saved = vault(&dir).resolve(&note).unwrap();
    assert_eq!(saved.note.body(), body.replace(original, &text));
}

#[test]
fn a_block_edit_finds_its_text_after_the_note_moved_on_and_refuses_when_it_cant() {
    use kb_app::model::splice_block;
    let body = "# T\n\nAlpha.\n\nBeta.\n";
    // The range is stale, as if a line was added above: found by its text.
    assert_eq!(
        splice_block(body, 0..6, "Alpha.", "Alpha, edited."),
        Some("# T\n\nAlpha, edited.\n\nBeta.\n".into())
    );
    // Emptied, the block and its blank line go.
    assert_eq!(
        splice_block(body, 5..11, "Alpha.", "  \n"),
        Some("# T\n\nBeta.\n".into())
    );
    // An empty range adds a paragraph at the end; nothing typed adds nothing.
    assert_eq!(
        splice_block(body, body.len()..body.len(), "", "Gamma.\n"),
        Some("# T\n\nAlpha.\n\nBeta.\n\nGamma.\n".into())
    );
    assert_eq!(splice_block("", 0..0, "", "First."), Some("First.\n".into()));
    assert_eq!(splice_block(body, body.len()..body.len(), "", " "), Some(body.into()));
    // Gone, or there twice: nothing to go by.
    assert_eq!(splice_block(body, 5..11, "Delta.", "x"), None);
    assert_eq!(splice_block("A.\n\nA.\n", 9..9, "A.", "x"), None);
}

#[test]
fn a_block_edit_on_a_note_that_changed_shows_an_error_and_writes_nothing() {
    let (_dir, mut store) = store();
    let note = id(&store, "Sync engine design");
    store.send(
        Action::EditBlock {
            note,
            range: 0..5,
            original: "Nothing like this is in the note".into(),
            text: "x".into(),
        },
        |state| state.error = Some("The note changed while you were editing it, so that edit wasn't saved.".into()),
    );
}

#[test]
fn history_lists_the_versions_and_shows_the_newest_change() {
    let (_dir, mut store) = store();
    store.send(Action::ShowHistory(None), |state| state.route = Route::History);
    store.receive_matching(
        "RevisionsLoaded",
        |a| matches!(a, Action::RevisionsLoaded(_, Ok(_))),
        |_| {},
    );
    store.receive_matching(
        "VersionLoaded",
        |a| matches!(a, Action::VersionLoaded(_, Ok(_))),
        |_| {},
    );
    let history = store.state().history.clone().unwrap();
    let revisions = history.revisions.as_ref().unwrap();
    let subjects: Vec<&str> = revisions.iter().map(|r| r.commit.summary.as_str()).collect();
    assert!(subjects[0].starts_with("edit: Sync engine design"), "{subjects:?}");
    assert!(
        subjects.last().unwrap().starts_with("new: Sync engine design"),
        "{subjects:?}"
    );
    assert_eq!(history.selected.as_ref(), Some(&revisions[0].commit.id));
    assert_eq!((revisions[0].added, revisions[0].removed), (7, 0));
    let version = history.version.unwrap();
    assert!(version.after.contains("sync.idle_ms") && !version.before.contains("sync.idle_ms"));
}

#[test]
fn a_filter_that_hides_the_selected_version_moves_to_the_newest_it_lists() {
    let (_dir, mut store) = store();
    store.send(Action::ShowHistory(None), |_| {});
    store.receive_matching(
        "RevisionsLoaded",
        |a| matches!(a, Action::RevisionsLoaded(_, Ok(_))),
        |_| {},
    );
    store.receive_matching(
        "VersionLoaded",
        |a| matches!(a, Action::VersionLoaded(_, Ok(_))),
        |_| {},
    );
    let revisions = store.state().history.as_ref().unwrap().revisions.clone().unwrap();
    let status = revisions[1].commit.id.clone();

    // The agent's edit is still listed under Agents.
    store.send(Action::FilterHistory(HistoryFilter::Agents), |state| {
        state.history.as_mut().unwrap().filter = HistoryFilter::Agents;
    });
    // Under Events it isn't, so the status change is selected and read.
    store.send(Action::FilterHistory(HistoryFilter::Events), |state| {
        let history = state.history.as_mut().unwrap();
        history.filter = HistoryFilter::Events;
        history.selected = Some(status.clone());
    });
    store.receive_matching(
        "VersionLoaded",
        |a| matches!(a, Action::VersionLoaded(_, Ok(v)) if v.commit == status),
        |_| {},
    );
    let version = store.state().history.as_ref().unwrap().version.clone().unwrap();
    assert!(version.before.contains("status: todo") && version.after.contains("status: active"));
}

#[test]
fn the_graph_picks_the_open_note_and_a_local_graph_centres_on_one() {
    let (_dir, mut store) = store();
    let sync = id(&store, "Sync engine design");
    let spike = id(&store, "Conflict resolution spike");
    store.send(Action::ShowGraph, |s| {
        s.route = Route::Graph;
        s.graph.selected = Some(sync.clone());
        s.graph.focus = Some(sync.clone());
    });
    let library = store.state().library.clone().unwrap();
    let global = kb_app::graph::visible(&library, &store.state().graph);
    assert_eq!(global.ids.len(), library.notes.len());

    store.send(Action::LocalGraph(spike.clone()), |s| {
        s.graph.scope = GraphScope::Local;
        s.graph.focus = Some(spike.clone());
        s.graph.selected = Some(spike.clone());
    });
    let local = kb_app::graph::visible(&library, &store.state().graph);
    let graph = vault(&_dir).graph().unwrap().local(&spike, 2);
    let mut want: Vec<String> = graph.nodes.into_iter().map(|n| n.id).collect();
    let mut got = local.ids.clone();
    want.sort();
    got.sort();
    assert_eq!(got, want);

    // Depth stays within its range.
    store.send(Action::SetGraphDepth(9), |s| s.graph.depth = 3);
    store.send(Action::SetGraphDepth(0), |s| s.graph.depth = 1);
    store.send(Action::SetGraphScope(GraphScope::Global), |s| {
        s.graph.scope = GraphScope::Global
    });
}

#[test]
fn zooming_the_graph_keeps_its_centre_and_its_limits() {
    let (_dir, mut store) = store();
    store.send(Action::ShowGraph, |_| {});
    store.send(Action::PanGraph(40., -20.), |s| s.graph.pan = (40., -20.));
    store.send(Action::ZoomGraph(2.), |s| {
        s.graph.zoom = 2.;
        s.graph.pan = (80., -40.);
    });
    store.send(Action::ZoomGraph(100.), |s| {
        s.graph.zoom = GraphView::MAX_ZOOM;
        s.graph.pan = (120., -60.);
    });
    store.send(Action::ZoomGraph(0.0001), |s| {
        s.graph.zoom = GraphView::MIN_ZOOM;
        s.graph.pan = (8., -4.);
    });
}

#[test]
fn graph_filters_keep_notes_by_status_type_and_tag() {
    let (_dir, mut store) = store();
    store.send(Action::ShowGraph, |_| {});
    store.send(Action::FilterGraphStatus(Some(Status::Active)), |s| {
        s.graph.status = Some(Status::Active)
    });
    let library = store.state().library.clone().unwrap();
    let shown = kb_app::graph::visible(&library, &store.state().graph);
    assert!(!shown.ids.is_empty());
    assert!(
        shown
            .ids
            .iter()
            .all(|id| library.note(id).unwrap().summary.status == Status::Active)
    );
    // Lines only join notes both shown.
    assert!(
        shown
            .lines
            .iter()
            .all(|l| l.from < shown.ids.len() && l.to < shown.ids.len())
    );

    store.send(Action::FilterGraphStatus(None), |s| s.graph.status = None);
    store.send(Action::ToggleGraphKind("project".into()), |s| {
        s.graph.kinds.insert("project".into());
    });
    let shown = kb_app::graph::visible(&library, &store.state().graph);
    assert!(
        shown
            .ids
            .iter()
            .all(|id| library.note(id).unwrap().summary.kind.as_deref() == Some("project"))
    );
    store.send(Action::ToggleGraphKind("project".into()), |s| {
        s.graph.kinds.clear();
    });

    // A tag keeps its notes, and the notes up to `depth` links from them.
    store.send(Action::FilterGraphTag(Some("Reading".into())), |s| {
        s.graph.tag = Some("reading".into())
    });
    let logseq = id(&store, "Read the Logseq DB post");
    let shown = kb_app::graph::visible(&library, &store.state().graph);
    assert_eq!(shown.ids, [logseq]);
}

/// Waits for the write and the reload after it.
fn saved(store: &mut TestStore<App>) {
    store.receive_matching("Applied", |a| matches!(a, Action::Applied(Ok(()))), |_| {});
    // The library and the note reload side by side, in either order.
    for _ in 0..2 {
        store.receive_matching(
            "Loaded or DetailLoaded",
            |a| matches!(a, Action::Loaded(Ok(_)) | Action::DetailLoaded(_, Ok(_))),
            |_| {},
        );
    }
}

#[test]
fn a_comment_starts_on_a_passage_and_is_saved_with_the_note() {
    let (dir, mut store) = store();
    let note = id(&store, "Sync engine design");
    store.send(Action::StartComment(" every edit is in history ".into()), |state| {
        state.comments = CommentsView {
            open: true,
            quote: Some("every edit is in history".into()),
            ..CommentsView::default()
        };
    });
    // An empty comment posts nothing and keeps the passage.
    store.send(Action::PostComment("  ".into()), |_| {});
    store.send(Action::PostComment("Even a draft?".into()), |state| {
        state.comments.quote = None;
    });
    saved(&mut store);

    let threads = vault(&dir).comments(&note).unwrap();
    let thread = threads.iter().find(|t| t.quote == "every edit is in history").unwrap();
    assert_eq!(thread.comments[0].body, "Even a draft?");
    assert_eq!(thread.comments[0].actor, Actor::Human("jeff".into()));
    let shown = &store.state().open_detail().unwrap().threads;
    assert!(shown.iter().any(|t| t.id == thread.id), "the panel lists it");
}

#[test]
fn replying_and_resolving_a_thread() {
    let (dir, mut store) = store();
    let detail = store.state().open_detail().unwrap();
    let open = detail.threads.iter().filter(|t| t.state == ThreadState::Open).count();
    assert_eq!(open, 2);
    let thread = detail
        .threads
        .iter()
        .find(|t| t.comments.len() == 1 && t.state == ThreadState::Open)
        .unwrap()
        .id
        .clone();

    store.send(Action::PickThread(Some(thread.clone())), |state| {
        state.comments.open = true;
        state.comments.picked = Some(thread.clone());
    });
    store.send(
        Action::ReplyTo {
            thread: thread.clone(),
            body: "The newer one wins.".into(),
        },
        |_| {},
    );
    saved(&mut store);
    let (stored, _) = vault(&dir).thread(&thread).unwrap();
    assert_eq!(stored.comments.last().unwrap().body, "The newer one wins.");

    store.send(
        Action::ResolveThread {
            thread: thread.clone(),
            resolved: true,
        },
        |state| state.comments.picked = None,
    );
    saved(&mut store);
    assert_eq!(vault(&dir).thread(&thread).unwrap().0.state, ThreadState::Resolved);

    // Picking a resolved thread shows the resolved list.
    store.send(Action::PickThread(Some(thread.clone())), |state| {
        state.comments.resolved = true;
        state.comments.picked = Some(thread.clone());
    });
    // Another note drops the pick.
    let other = id(&store, "Git primer");
    store.send(Action::Select(other.clone()), |state| {
        state.selected = Some(other.clone());
        state.comments.picked = None;
    });
}

fn titles(state: &State) -> Vec<String> {
    kb_app::model::tree_rows(state)
        .iter()
        .map(|r| r.node.note.title.clone())
        .collect()
}

fn cursor_title(store: &TestStore<App>) -> Option<String> {
    let state = store.state();
    let id = state.cursor.as_ref()?;
    Some(state.library.as_ref()?.note(id)?.summary.title.clone())
}

/// Waits for the layout the store keeps in the vault's cache.
fn kept_layout(dir: &tempfile::TempDir, until: impl Fn(&Layout) -> bool) -> Layout {
    let backend = LocalBackend::new(dir.path().to_path_buf(), Actor::Human("jeff".into()));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Some(layout) = backend.layout().filter(&until) {
            return layout;
        }
        assert!(std::time::Instant::now() < deadline, "the layout wasn't kept");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn the_filter_narrows_the_tree_to_matching_titles_and_the_notes_above_them() {
    let (_dir, mut store) = store();
    store.send(Action::FilterNotes("SPIKE".into()), |_| {});
    let state = store.state();
    assert_eq!(
        titles(state),
        ["Projects", "Knowledge base app", "Conflict resolution spike"]
    );
    let matched: Vec<bool> = kb_app::model::tree_rows(state).iter().map(|r| r.matched).collect();
    assert_eq!(matched, [false, false, true]);
    // The keyboard is on the first match, and Enter opens it.
    assert_eq!(cursor_title(&store).as_deref(), Some("Conflict resolution spike"));
    store.send(Action::OpenCursor, |_| {});
    assert_eq!(
        store.state().selected_row().unwrap().summary.title,
        "Conflict resolution spike"
    );
    assert_eq!(store.state().cursor, None);
    // Every word has to be in the title, in any order.
    store.send(Action::FilterNotes("design sync".into()), |_| {});
    assert_eq!(
        titles(store.state()),
        ["Projects", "Knowledge base app", "Sync engine design"]
    );
    store.send(Action::FilterNotes("nothing like it".into()), |_| {});
    assert!(titles(store.state()).is_empty());
    assert_eq!(store.state().cursor, None);
    store.send(Action::FilterNotes(String::new()), |_| {});
    assert!(titles(store.state()).len() > 10);
}

#[test]
fn the_arrow_keys_move_through_the_tree_and_fold_it() {
    let (_dir, mut store) = store();
    // From the open note, down a row and back up past it.
    store.send(Action::MoveCursor(1), |_| {});
    assert_eq!(cursor_title(&store).as_deref(), Some("Read the Logseq DB post"));
    store.send(Action::MoveCursor(-2), |_| {});
    assert_eq!(cursor_title(&store).as_deref(), Some("Mermaid renderer"));
    // Left on a note with nothing open goes to its parent, and Left again
    // folds the parent; Right opens it and then goes into it.
    store.send(Action::FoldCursor(false), |_| {});
    assert_eq!(cursor_title(&store).as_deref(), Some("Knowledge base app"));
    let app = id(&store, "Knowledge base app");
    store.send(Action::FoldCursor(false), |_| {});
    assert!(!store.state().expanded.contains(&app));
    assert!(!titles(store.state()).contains(&"Graph view".to_string()));
    store.send(Action::FoldCursor(true), |_| {});
    assert!(store.state().expanded.contains(&app));
    store.send(Action::FoldCursor(true), |_| {});
    assert_eq!(cursor_title(&store).as_deref(), Some("Conflict resolution spike"));
    // Home and End, and no further.
    store.send(Action::MoveCursor(isize::MIN), |_| {});
    let first = titles(store.state())[0].clone();
    assert_eq!(cursor_title(&store), Some(first));
    store.send(Action::MoveCursor(-1), |_| {});
    let first = titles(store.state())[0].clone();
    assert_eq!(cursor_title(&store), Some(first));
    store.send(Action::MoveCursor(isize::MAX), |_| {});
    let last = titles(store.state()).last().unwrap().clone();
    assert_eq!(cursor_title(&store), Some(last.clone()));
    store.send(Action::OpenCursor, |_| {});
    assert_eq!(store.state().selected_row().unwrap().summary.title, last);
}

#[test]
fn folded_sections_and_the_sidebars_width_are_kept_for_next_time() {
    let (dir, mut store) = store();
    store.send(Action::FoldSection(Section::Notes), |state| {
        state.folded.insert(Section::Notes);
    });
    // A folded tree has no rows for the keyboard.
    assert!(titles(store.state()).is_empty());
    store.send(Action::MoveCursor(1), |_| {});
    assert_eq!(store.state().cursor, None);
    store.send(Action::FoldSection(Section::Status), |_| {});
    store.send(Action::ResizeSidebar(300.4), |state| state.sidebar_width = 300.);
    store.send(Action::ToggleInspector, |state| state.inspector = false);
    let layout = kept_layout(&dir, |l| l.sidebar_width == 300. && !l.inspector);
    assert_eq!(
        layout.folded.into_iter().collect::<Vec<_>>(),
        [Section::Status, Section::Notes]
    );
    // The next window opens as this one was left.
    let backend = LocalBackend::new(dir.path().to_path_buf(), Actor::Human("jeff".into()));
    let state = State::default().with_layout(backend.layout().unwrap());
    assert_eq!(state.sidebar_width, 300.);
    assert!(!state.inspector && state.sidebar);
    assert!(state.folded.contains(&Section::Notes));
}

#[test]
fn the_sidebars_width_stays_in_its_range() {
    let (_dir, mut store) = store();
    store.send(Action::ResizeSidebar(20.), |state| state.sidebar_width = SIDEBAR_MIN);
    store.send(Action::ResizeSidebar(5000.), |state| state.sidebar_width = SIDEBAR_MAX);
    store.send(Action::ResizeSidebar(f32::NAN), |state| {
        state.sidebar_width = SIDEBAR_WIDTH
    });
    let odd = Layout {
        sidebar_width: f32::INFINITY,
        ..Layout::default()
    };
    assert_eq!(State::default().with_layout(odd).sidebar_width, SIDEBAR_WIDTH);
}

#[test]
fn the_palette_installs_the_agent_skills_on_the_desktop() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".claude")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    kb_app::fixture::fill(dir.path());
    let backend = LocalBackend::new(dir.path().to_path_buf(), Actor::Human("jeff".into())).with_skills_home(
        kb_core::skills::Home {
            dir: home.path().to_path_buf(),
            commands: Some(Vec::new()),
        },
    );
    let state = State {
        can_install_skills: backend.can_install_skills(),
        ..State::default()
    };
    let mut store = TestStore::new(state, App::new(Arc::new(backend)))
        // A busy CI runner can take longer than the default second.
        .with_timeout(std::time::Duration::from_secs(15))
        .non_exhaustive();
    store.send(Action::OpenPalette, |_| {});
    store.send(Action::PaletteQuery(">skills".into()), |_| {});
    let first = palette_items(store.state()).into_iter().next().unwrap();
    assert_eq!(first.label, "Install agent skills");
    store.send(Action::PaletteRun, |state| state.palette = None);
    store.receive_matching(
        "SkillsInstalled",
        |a| matches!(a, Action::SkillsInstalled(Ok(_))),
        |state| state.notice = Some("Installed the kb skills for Claude Code.".into()),
    );
    assert!(
        home.path()
            .join(".claude/plugins/knowledge-base/skills/kb/SKILL.md")
            .is_file()
    );
    store.send(Action::DismissError, |state| state.notice = None);
}

/// A store over the fixture, with Claude Code and Codex on the computer.
fn memory_store() -> (tempfile::TempDir, tempfile::TempDir, TestStore<App>) {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".claude")).unwrap();
    std::fs::create_dir(home.path().join(".codex")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    kb_app::fixture::fill(dir.path());
    let backend = LocalBackend::new(dir.path().to_path_buf(), Actor::Human("jeff".into()))
        .with_store(home.path().join("store"))
        .with_skills_home(kb_core::skills::Home {
            dir: home.path().to_path_buf(),
            commands: Some(Vec::new()),
        });
    let state = State {
        can_set_memory: backend.can_set_memory(),
        ..State::default()
    };
    let mut store = TestStore::new(state, App::new(Arc::new(backend)))
        .with_timeout(std::time::Duration::from_secs(15))
        .non_exhaustive();
    store.send(Action::Load, |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    (dir, home, store)
}

fn memory_loaded(store: &mut TestStore<App>) {
    store.receive_matching("MemoryLoaded", |a| matches!(a, Action::MemoryLoaded(Ok(_))), |_| {});
}

fn switches(store: &TestStore<App>) -> kb_core::layers::Switches {
    let sheet = store.state().memory.as_ref().unwrap();
    sheet.shown().unwrap().switches
}

#[test]
fn the_palette_turns_lessons_on_and_off_for_the_open_vault() {
    let (_dir, _home, mut store) = memory_store();
    let first = |store: &TestStore<App>, start: &str| {
        let items = palette_items(store.state());
        items.into_iter().find(|i| i.label.starts_with(start)).unwrap()
    };
    store.send(Action::OpenPalette, |_| {});
    store.send(Action::PaletteQuery(">memory".into()), |_| {});
    let labels: Vec<String> = palette_items(store.state()).into_iter().map(|i| i.label).collect();
    assert_eq!(
        labels,
        [
            "Memory settings…",
            "Turn on Lessons",
            "Turn on History",
            "Choose where agents save…"
        ]
    );
    store.send(Action::PaletteQuery(">turn on lessons".into()), |_| {});
    assert_eq!(first(&store, "Turn on Lessons").shortcut, "off");
    store.send(Action::PaletteRun, |_| {});
    memory_loaded(&mut store);
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    assert!(store.state().library.as_ref().unwrap().settings.memory);
    // It's done without opening the sheet, and is offered the other way.
    assert!(store.state().memory.is_none());
    store.send(Action::OpenPalette, |_| {});
    store.send(Action::PaletteQuery(">turn off lessons".into()), |_| {});
    assert_eq!(first(&store, "Turn off Lessons").shortcut, "on");
}

#[test]
fn turning_history_on_asks_first_and_speaking_up_needs_it() {
    let (dir, _home, mut store) = memory_store();
    // From the palette it opens the sheet at the question.
    store.send(Action::OpenPalette, |_| {});
    store.send(Action::PaletteQuery(">turn on history".into()), |_| {});
    store.send(Action::PaletteRun, |_| {});
    memory_loaded(&mut store);
    let sheet = store.state().memory.clone().unwrap();
    let place = sheet.shown().unwrap().place.clone();
    assert_eq!(sheet.confirm, Some(place.clone()));
    // No leaves it off.
    store.send(Action::AnswerMemory(false), |_| {});
    assert_eq!(store.state().memory.as_ref().unwrap().confirm, None);
    assert!(!switches(&store).history);
    // Yes turns it on, here alone.
    let turn = |layer, on| {
        Action::ChangeMemory(SetupChange::Turn {
            vault: place.clone(),
            layer,
            on,
        })
    };
    store.send(turn(Layer::Speak, true), |_| {});
    memory_loaded(&mut store);
    assert!(!switches(&store).is_on(Layer::Speak));
    store.send(turn(Layer::History, true), |_| {});
    assert!(!switches(&store).history);
    store.send(Action::AnswerMemory(true), |_| {});
    memory_loaded(&mut store);
    assert!(switches(&store).history);
    assert!(!switches(&store).lessons);
    store.send(turn(Layer::History, false), |_| {});
    memory_loaded(&mut store);
    assert!(!switches(&store).history);
    // Looking and turning never wrote in the vault.
    assert!(!dir.path().join(".kb/memory").exists());
    store.send(Action::CloseMemory, |state| state.memory = None);
}

#[test]
fn the_memory_sheet_picks_a_vault_for_a_folder_and_connects_an_agent() {
    let (_dir, home, mut store) = memory_store();
    store.send(Action::OpenMemory(false), |_| {});
    memory_loaded(&mut store);
    let place = store.state().memory.as_ref().unwrap().shown().unwrap().place.clone();
    let work = home.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let save = |vault| {
        Action::ChangeMemory(SetupChange::SaveTo {
            folder: Some(work.to_string_lossy().into_owned()),
            vault,
        })
    };
    let folders = |store: &TestStore<App>| {
        let setup = store.state().memory.as_ref().unwrap().setup.clone().unwrap();
        setup
            .folders
            .into_iter()
            .map(|f| (f.shown, f.vault))
            .collect::<Vec<_>>()
    };
    store.send(save(Some(place.clone())), |_| {});
    memory_loaded(&mut store);
    assert_eq!(folders(&store)[0], ("~/work".into(), Some(place)));
    store.send(save(None), |_| {});
    memory_loaded(&mut store);
    assert_eq!(folders(&store)[0], ("~/work".into(), None));
    assert_eq!(folders(&store).len(), 2);
    let folder = store.state().memory.as_ref().unwrap().setup.as_ref().unwrap().folders[0]
        .folder
        .clone()
        .unwrap();
    store.send(Action::ChangeMemory(SetupChange::Forget { folder }), |_| {});
    memory_loaded(&mut store);
    assert_eq!(folders(&store).len(), 1);

    let connected = |store: &TestStore<App>, id: &str| {
        let setup = store.state().memory.as_ref().unwrap().setup.clone().unwrap();
        setup.agents.iter().find(|a| a.id == id).unwrap().connected
    };
    let connect = |agent: &str| Action::ChangeMemory(SetupChange::Connect { agent: agent.into() });
    assert!(!connected(&store, "codex"));
    // Codex adds the plugin with its own command, which isn't here: the
    // message says what's left to do.
    store.send(connect("codex"), |s| {
        s.memory.as_mut().unwrap().connecting = Some("codex".into());
    });
    store.receive_matching("MemoryLoaded", |a| matches!(a, Action::MemoryLoaded(Err(_))), |_| {});
    let error = store.state().error.clone().unwrap();
    assert!(error.starts_with("Codex isn't connected yet. "), "{error}");
    assert!(
        error.contains("codex plugin add knowledge-base@knowledge-base"),
        "{error}"
    );
    store.send(Action::DismissError, |state| state.error = None);
    // As Codex writes it once the plugin is added.
    std::fs::write(
        home.path().join(".codex/config.toml"),
        "[plugins.\"knowledge-base@knowledge-base\"]\nenabled = true\n",
    )
    .unwrap();
    store.send(connect("codex"), |s| {
        s.memory.as_mut().unwrap().connecting = Some("codex".into());
    });
    memory_loaded(&mut store);
    assert!(connected(&store, "codex"));
    assert_eq!(store.state().memory.as_ref().unwrap().connecting, None);
    // Claude Code turns the plugin on with its own command, which isn't
    // here: the message says what's left to do.
    store.send(connect("claude"), |_| {});
    store.receive_matching("MemoryLoaded", |a| matches!(a, Action::MemoryLoaded(Err(_))), |_| {});
    let error = store.state().error.clone().unwrap();
    assert!(error.starts_with("Claude Code isn't connected yet. "), "{error}");
    assert!(error.contains("claude plugin"), "{error}");
    assert!(!connected(&store, "claude"));
}

#[test]
fn the_web_app_doesnt_offer_to_set_memory_up() {
    let (_dir, mut store) = store();
    store.send(Action::OpenPalette, |_| {});
    store.send(Action::PaletteQuery(">memory".into()), |_| {});
    assert!(palette_items(store.state()).is_empty());
}

#[test]
fn the_web_app_doesnt_offer_to_install_skills() {
    let (_dir, mut store) = store();
    store.send(Action::OpenPalette, |_| {});
    store.send(Action::PaletteQuery(">skills".into()), |_| {});
    assert!(
        palette_items(store.state())
            .iter()
            .all(|item| item.label != "Install agent skills")
    );
}

#[test]
fn moving_a_note_under_another_saves_it_and_shows_where_it_went() {
    let (dir, mut store) = store();
    let note = id(&store, "Read the Logseq DB post");
    let projects = id(&store, "Projects");
    let sync = id(&store, "Sync engine design");
    // Not under one of its own children, and not where it already is:
    // nothing changes and nothing is written.
    store.send(
        Action::MoveNote {
            note: projects.clone(),
            parent: Some(sync.clone()),
        },
        |_| {},
    );
    store.send(
        Action::MoveNote {
            note: sync.clone(),
            parent: Some(id(&store, "Knowledge base app")),
        },
        |_| {},
    );
    store.send(
        Action::MoveNote {
            note: note.clone(),
            parent: Some(sync.clone()),
        },
        |state| {
            state.expanded.insert(sync.clone());
        },
    );
    store.receive_matching("Applied", |a| matches!(a, Action::Applied(Ok(()))), |_| {});
    let moved = vault(&dir).resolve(&note).unwrap();
    assert_eq!(moved.note.parent().as_deref(), Some("Sync engine design"));
    assert_eq!(vault(&dir).resolve(&projects).unwrap().note.parent(), None);
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});

    // Back to the top level.
    store.send(
        Action::MoveNote {
            note: note.clone(),
            parent: None,
        },
        |_| {},
    );
    store.receive_matching("Applied", |a| matches!(a, Action::Applied(Ok(()))), |_| {});
    assert_eq!(vault(&dir).resolve(&note).unwrap().note.parent(), None);
}

#[test]
fn to_do_lists_switch_off_and_on_from_the_palette() {
    let (dir, mut store) = store_with(|root| {
        let me = Vault::open(root, Actor::Human("jeff".into())).unwrap();
        me.add_todo("Sync engine design", "Write the commit loop").unwrap();
        me.add_todo("Sync engine design", "Test it on iOS").unwrap();
    });
    let note = id(&store, "Sync engine design");
    assert!(store.state().library.as_ref().unwrap().settings.todos);
    let todos = |store: &TestStore<App>| store.state().open_detail().map(|d| d.todos.len()).unwrap_or(0);
    let before = todos(&store);
    assert_eq!(before, 2);

    store.send(Action::OpenPalette, |_| {});
    store.send(Action::PaletteQuery(">to-do".into()), |_| {});
    let first = palette_items(store.state()).into_iter().next().unwrap();
    assert_eq!(first.label, "Turn off to-do lists");
    store.send(Action::PaletteRun, |state| state.palette = None);
    saved(&mut store);
    let library = store.state().library.as_ref().unwrap();
    assert!(!library.settings.todos);
    assert!(library.note(&note).unwrap().todo.is_none());
    assert_eq!(todos(&store), 0);
    // The lists are still in the notes.
    let stored = vault(&dir).resolve(&note).unwrap();
    assert_eq!(stored.note.todos().len(), before);

    store.send(Action::OpenPalette, |_| {});
    store.send(Action::PaletteQuery(">to-do".into()), |_| {});
    let first = palette_items(store.state()).into_iter().next().unwrap();
    assert_eq!(first.label, "Turn on to-do lists");
}

#[test]
fn your_own_change_in_the_app_clears_an_agents_mark() {
    let (_dir, mut store) = store_with(|root| {
        let agent = Actor::Agent {
            name: "claude-code".into(),
            machine: "laptop".into(),
        };
        let vault = Vault::open(root, agent).unwrap();
        vault.add_todo("Sync engine design", "Write the commit loop").unwrap();
    });
    let note = id(&store, "Sync engine design");
    let mark = |store: &TestStore<App>| {
        store
            .state()
            .library
            .as_ref()
            .unwrap()
            .note(&note)
            .unwrap()
            .agent_change
            .clone()
    };
    assert!(mark(&store).is_some());
    let body = store.state().open_detail().unwrap().view.body.clone();
    let line = body.lines().position(|l| l.contains("push interval")).unwrap();
    store.send(Action::ToggleTask(note.clone(), line), |_| {});
    saved(&mut store);
    assert_eq!(mark(&store), None);
}

#[test]
fn opening_a_note_clears_an_agents_mark_until_an_agent_changes_it_again() {
    let agent = || Actor::Agent {
        name: "claude-code".into(),
        machine: "laptop".into(),
    };
    let (dir, mut store) = store_with(|root| {
        let vault = Vault::open(root, agent()).unwrap();
        vault.add_todo("Git primer", "Add a section on rebasing").unwrap();
    });
    let primer = id(&store, "Git primer");
    let marked = |store: &TestStore<App>| {
        let state = store.state();
        let row = state.library.as_ref().unwrap().note(&primer).unwrap();
        state.agent_mark(row).is_some()
    };
    assert!(marked(&store));

    store.send(Action::Select(primer.clone()), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    assert!(!marked(&store));
    // It stays seen once you've moved on, and it's kept for the next run.
    let other = id(&store, "Sync engine design");
    store.send(Action::Select(other), |_| {});
    store.receive_matching("DetailLoaded", |a| matches!(a, Action::DetailLoaded(_, Ok(_))), |_| {});
    assert!(!marked(&store));
    assert!(store.state().layout().seen.contains_key(&primer));

    // A new change by an agent marks it again.
    std::thread::sleep(std::time::Duration::from_millis(20));
    Vault::open(dir.path(), agent())
        .unwrap()
        .add_todo("Git primer", "Add a section on bisect")
        .unwrap();
    store.send(Action::VaultChanged, |_| {});
    store.receive_matching("Loaded", |a| matches!(a, Action::Loaded(Ok(_))), |_| {});
    assert!(marked(&store));
}

#[test]
fn a_due_date_is_typed_in_the_palette_and_sorts_the_board() {
    let (dir, mut store) = store();
    let note = id(&store, "Sync engine design");
    store.send(Action::Select(note.clone()), |_| {});
    store.send(Action::PickNote(kb_app::model::Pick::Due), |_| {});
    // With nothing typed, it offers days to pick from.
    let labels = |store: &TestStore<App>| -> Vec<String> {
        kb_app::model::palette_items(store.state())
            .into_iter()
            .map(|i| i.label)
            .collect()
    };
    assert_eq!(labels(&store)[..2], ["Today", "Tomorrow"]);
    store.send(Action::PaletteQuery("2027-03-01".into()), |_| {});
    assert_eq!(labels(&store), ["Due Mar 1, 2027"]);
    store.send(Action::PaletteRun, |_| {});
    store.receive_matching("Applied", |a| matches!(a, Action::Applied(Ok(()))), |_| {});
    let due = vault(&dir).resolve(&note).unwrap().summary.due;
    assert_eq!(due, Some("2027-03-01".parse().unwrap()));
    assert!(
        vault(&dir)
            .resolve(&note)
            .unwrap()
            .note
            .to_markdown()
            .contains("due: 2027-03-01")
    );

    // Sorted by due date, the soonest come first and notes with none last.
    let state = store.state();
    let library = state.library.as_ref().unwrap();
    let mut rows: Vec<&kb_app::backend::NoteRow> = library.notes.iter().collect();
    kb_app::model::Sort::Due.apply(&mut rows);
    let titles: Vec<&str> = rows.iter().take(3).map(|r| r.summary.title.as_str()).collect();
    assert_eq!(titles, ["Graph view", "Inline comments", "Sync engine design"]);

    // Clearing it takes the field away.
    store.send(Action::SetDue(note.clone(), None), |_| {});
    store.receive_matching("Applied", |a| matches!(a, Action::Applied(Ok(()))), |_| {});
    assert_eq!(vault(&dir).resolve(&note).unwrap().summary.due, None);
}
