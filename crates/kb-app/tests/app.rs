//! End-to-end tests: the real window over a real vault on disk, driven the
//! way a person would, with clicks, keys and typing.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, AppContext as _, Entity, SharedString, TestAppContext, Window, WindowHandle, point, px, size};
use kb_app::local::LocalBackend;
use kb_app::ui::{self, Workspace};
use kb_core::{Actor, Status, Vault};

struct Harness {
    dir: tempfile::TempDir,
    window: WindowHandle<gpui_kit::base::Root>,
    workspace: Entity<Workspace>,
    // Last, so the window's tasks go before the runtime they use.
    _runtime: tokio::runtime::Runtime,
}

impl Harness {
    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn vault(&self) -> Vault {
        Vault::open(self.root(), Actor::Cli { machine: "test".into() }).unwrap()
    }

    fn id(&self, title: &str) -> String {
        self.vault().resolve(title).unwrap().summary.id
    }

    fn file(&self, title: &str) -> String {
        let path: PathBuf = self.root().join(self.vault().resolve(title).unwrap().summary.path);
        std::fs::read_to_string(path).unwrap()
    }

    /// Runs the window until `ready` holds. The store's effects run on real
    /// threads, so this waits in real time, up to a few seconds.
    #[track_caller]
    fn until(&self, cx: &mut TestAppContext, what: &str, mut ready: impl FnMut(&mut Window, &mut App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            let done = cx
                .update_window(self.window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    ready(window, cx)
                })
                .unwrap();
            if done {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
            // Timers in the window, such as the palette's pause before it
            // searches, run on the test's clock: it keeps time with the wait.
            cx.executor().advance_clock(Duration::from_millis(10));
        }
    }

    fn act<T>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            act(window, cx)
        })
        .unwrap()
    }

    fn title(&self, cx: &mut TestAppContext) -> Option<String> {
        self.act(cx, |window, _| {
            window
                .try_find("note-title")
                .and_then(|t| t.label().map(str::to_string))
        })
    }

    #[track_caller]
    fn until_open(&self, cx: &mut TestAppContext, title: &str) {
        self.until(cx, &format!("{title} to open"), |window, _| {
            window
                .try_find("note-title")
                .and_then(|t| t.label().map(|l| l == title))
                .unwrap_or(false)
        });
    }

    #[track_caller]
    fn until_file(&self, cx: &mut TestAppContext, title: &str, has: &str) {
        let what = format!("{title}'s file to have {has:?}");
        self.until(cx, &what, |_, _| self.file(title).contains(has));
    }
}

fn open(cx: &mut TestAppContext) -> Harness {
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        ui::init(cx);
    });
    let dir = tempfile::tempdir().unwrap();
    kb_app::fixture::fill(dir.path());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let backend = Arc::new(LocalBackend::new(dir.path().to_path_buf(), Actor::Human("jeff".into())));
    let handle = runtime.handle().clone();
    let mut content = None;
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let workspace = cx.new(|cx| Workspace::new(backend, kb_app::spawn_on(&handle), window, cx));
        content = Some(workspace.clone());
        gpui_kit::base::Root::new(cx.new(|cx| ui::Shell::new(workspace, cx)), window, cx)
    });
    let harness = Harness {
        dir,
        window,
        workspace: content.unwrap(),
        _runtime: runtime,
    };
    harness.until(cx, "the library to load", |window, _| {
        window.try_find("note-title").is_some()
    });
    harness
}

fn palette_key() -> &'static str {
    if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" }
}

#[gpui_kit::test]
fn opens_the_latest_active_note_with_its_flowchart(cx: &mut TestAppContext) {
    let app = open(cx);
    assert_eq!(app.title(cx).as_deref(), Some("Sync engine design"));
    app.act(cx, |window, _| {
        assert!(window.try_find("flowchart-2").is_some() || window.try_find("flowchart-3").is_some());
        let status = window.find("status-button");
        assert_eq!(status.label(), Some("Status: Active"));
        assert_eq!(window.find("sync").label(), Some("synced"));
    });
}

#[gpui_kit::test]
fn the_sidebar_opens_notes_and_links_follow(cx: &mut TestAppContext) {
    let app = open(cx);
    let id = app.id("Read the Logseq DB post");
    app.act(cx, |window, cx| {
        window.click(SharedString::from(format!("note-{id}")), cx)
    });
    app.until_open(cx, "Read the Logseq DB post");
    let id = app.id("Sync engine design");
    app.act(cx, |window, cx| {
        window.click(SharedString::from(format!("note-{id}")), cx)
    });
    app.until_open(cx, "Sync engine design");
    // The inspector's parent link.
    app.act(cx, |window, cx| window.click("link-parent", cx));
    app.until_open(cx, "Knowledge base app");
}

#[gpui_kit::test]
fn ticking_a_task_saves_the_note_and_keeps_its_frontmatter(cx: &mut TestAppContext) {
    let app = open(cx);
    // Tasks tick in source preview; the rendered note is only read.
    app.act(cx, |window, cx| window.click("view-preview", cx));
    let task = app.act(cx, |window, _| {
        (0..200)
            .map(|line| SharedString::from(format!("task-{line}")))
            .find(|id| {
                window
                    .try_find(id.clone())
                    .and_then(|t| t.label().map(|l| l.contains("push interval")))
                    .unwrap_or(false)
            })
            .expect("the push interval task")
    });
    app.act(cx, |window, cx| window.click(task, cx));
    app.until_file(cx, "Sync engine design", "- [x] Decide the push interval on iOS");
    let file = app.file("Sync engine design");
    assert!(file.contains("status: active"), "{file}");
    assert!(file.contains("- architecture"), "{file}");
}

#[gpui_kit::test]
fn undo_and_redo_step_through_changes_to_the_vault(cx: &mut TestAppContext) {
    let app = open(cx);
    let set = |app: &Harness, cx: &mut TestAppContext, status: &str| {
        app.act(cx, |window, cx| window.click("status-button", cx));
        app.act(cx, |window, cx| {
            window.click(SharedString::from(format!("set-{status}")), cx)
        });
        app.until_file(cx, "Sync engine design", &format!("status: {status}"));
        // The file lands before its commit; an undo before then would
        // step back past it.
        app.until(cx, "the change's commit", |_, _| {
            app.vault().log(None, 1).unwrap()[0]
                .summary
                .ends_with(&format!("-> {status}"))
        });
    };
    set(&app, cx, "blocked");
    set(&app, cx, "done");
    let undo = primary("z");
    let redo = primary("shift-z");
    // Each step waits for its commit as well as its file, since the next
    // key acts on the history as it stands.
    let step = |app: &Harness, cx: &mut TestAppContext, key: &str, status: &str| {
        let before = app.vault().log(None, 10_000).unwrap().len();
        app.act(cx, |window, cx| window.press(key, cx));
        app.until_file(cx, "Sync engine design", &format!("status: {status}"));
        app.until(cx, "the step's commit", |_, _| {
            app.vault().log(None, 10_000).unwrap().len() > before
        });
    };
    // Each undo steps one change further back.
    step(&app, cx, &undo, "blocked");
    step(&app, cx, &undo, "active");
    // Redo puts them back in turn.
    step(&app, cx, &redo, "blocked");
    step(&app, cx, &redo, "done");
    app.until(cx, "the button to show it", |window, _| {
        window.find("status-button").label() == Some("Status: Done")
    });
    // The file lands before its commit.
    app.until(cx, "the redo's commit", |_, _| {
        app.vault().log(None, 1).unwrap()[0]
            .summary
            .starts_with("redo: status:")
    });
    let log = app.vault().log(None, 1).unwrap();
    // Nothing is left to redo: the key changes nothing.
    app.act(cx, |window, cx| window.press(&redo, cx));
    cx.run_until_parked();
    assert_eq!(app.vault().log(None, 1).unwrap()[0].id, log[0].id);
    // A new change after an undo can't be redone over.
    app.act(cx, |window, cx| window.press(&undo, cx));
    app.until_file(cx, "Sync engine design", "status: blocked");
    set(&app, cx, "shelved");
    app.act(cx, |window, cx| window.press(&redo, cx));
    cx.run_until_parked();
    assert!(app.file("Sync engine design").contains("status: shelved"));
    // In a text field the keys undo the typing, not the vault.
    app.act(cx, |window, cx| window.press(palette_key(), cx));
    app.until(cx, "the palette", |window, _| window.try_find("palette").is_some());
    app.act(cx, |window, cx| {
        window.input("abc", cx);
        window.press(&undo, cx);
    });
    cx.run_until_parked();
    let query = app.act(cx, |window, _| window.find("palette-query").value().map(str::to_string));
    assert_ne!(query.as_deref(), Some("abc"), "the field undid its typing");
    assert!(app.file("Sync engine design").contains("status: shelved"));
}

#[gpui_kit::test]
fn the_status_menu_sets_the_status(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.click("status-button", cx));
    app.act(cx, |window, cx| window.click("set-blocked", cx));
    app.until_file(cx, "Sync engine design", "status: blocked");
    app.until(cx, "the button to show it", |window, _| {
        window.find("status-button").label() == Some("Status: Blocked")
    });
    assert!(
        app.act(cx, |window, _| window.try_find("status-menu").is_none()),
        "the menu closes"
    );
}

#[gpui_kit::test]
fn the_inspector_adds_a_tag(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.click("add-tag", cx));
    app.act(cx, |window, cx| {
        window.input("urgent", cx);
        window.press("enter", cx);
    });
    app.until_file(cx, "Sync engine design", "- urgent");
    assert!(
        app.act(cx, |window, _| window.try_find("tag-input").is_none()),
        "the field closes"
    );
}

#[gpui_kit::test]
fn a_link_in_the_text_opens_its_note(cx: &mut TestAppContext) {
    let app = open(cx);
    // "Git primer", at the end of the opening paragraph's second line. A
    // drag that doesn't move is a click with frames between the press and
    // the release, as in the app.
    let at = app.act(cx, |window, _| window.find("text-1").bounds().origin) + gpui_kit::point(px(560.), px(34.));
    app.act(cx, |window, cx| window.drag(at, at, cx));
    app.until_open(cx, "Git primer");
}

#[gpui_kit::test]
fn the_palette_finds_and_opens_a_note(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.press(palette_key(), cx));
    app.until(cx, "the palette", |window, _| window.try_find("palette").is_some());
    app.act(cx, |window, cx| window.input("primer", cx));
    app.until(cx, "Git primer to be listed", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .and_then(|r| r.label().map(|l| l == "Git primer"))
            .unwrap_or(false)
    });
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until_open(cx, "Git primer");
    assert!(
        app.act(cx, |window, _| window.try_find("palette").is_none()),
        "the palette closes"
    );
}

#[gpui_kit::test]
fn the_title_bars_controls_click_without_moving_the_window(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| {
        let at = window.find("search").bounds().center();
        window.drag(at, at + point(px(2.), px(1.)), cx);
    });
    app.until(cx, "the palette", |window, _| window.try_find("palette").is_some());
    app.act(cx, |window, cx| window.press("escape", cx));
    app.act(cx, |window, cx| window.click("toggle-sidebar", cx));
    app.until(cx, "the sidebar to hide", |window, _| {
        window.try_find("sidebar").is_none()
    });
}

/// The test window can't move, so a press on the bar that moves the window
/// shows up as this panic.
#[cfg(target_os = "macos")]
#[gpui_kit::test]
#[should_panic(expected = "not implemented")]
fn dragging_the_title_bar_moves_the_window(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| {
        // The empty stretch just left of the search field: nothing there
        // takes the press, so it falls through to the bar itself.
        let search = window.find("search").bounds();
        let at = point(search.left() - px(40.), search.center().y);
        window.drag(at, at + point(px(30.), px(10.)), cx);
    });
}

#[gpui_kit::test]
fn the_palettes_arrow_keys_move_the_selection(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.press(palette_key(), cx));
    app.act(cx, |window, cx| window.input("sync", cx));
    // The second note can be a match in a note's text, which comes a
    // moment after the titles.
    app.until(cx, "two notes", |window, _| {
        window
            .try_find(("palette-row", 1usize))
            .is_some_and(|r| r.label().is_some_and(|l| !l.starts_with("New note")))
    });
    let second = app.act(cx, |window, _| {
        window.find(("palette-row", 1usize)).label().unwrap().to_string()
    });
    app.act(cx, |window, cx| window.press("down", cx));
    app.until(cx, "the second row to be selected", |window, _| {
        window.find(("palette-row", 1usize)).selected() == Some(true)
    });
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until_open(cx, &second);
}

#[gpui_kit::test]
fn command_shift_p_opens_the_palette_to_its_commands(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.press(&primary("shift-p"), cx));
    app.until(cx, "the palette's commands", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .and_then(|r| r.label().map(|l| l.starts_with("Set status")))
            .unwrap_or(false)
    });
    app.act(cx, |window, cx| window.input("show board", cx));
    app.until(cx, "Show board", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .and_then(|r| r.label().map(|l| l == "Show board"))
            .unwrap_or(false)
    });
    // The desktop app offers to install the agent skills.
    app.act(cx, |window, cx| {
        window.press(select_all_key(), cx);
        window.input("install skills", cx);
    });
    app.until(cx, "Install agent skills", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .and_then(|r| r.label().map(|l| l == "Install agent skills"))
            .unwrap_or(false)
    });
}

#[gpui_kit::test]
fn command_shift_o_finds_notes_like_command_k(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.press(&primary("shift-o"), cx));
    app.until(cx, "the palette", |window, _| window.try_find("palette").is_some());
    app.act(cx, |window, cx| window.input("primer", cx));
    app.until(cx, "Git primer to be listed", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .and_then(|r| r.label().map(|l| l == "Git primer"))
            .unwrap_or(false)
    });
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until_open(cx, "Git primer");
}

#[gpui_kit::test]
fn escape_closes_the_palette(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.press(palette_key(), cx));
    app.until(cx, "the palette", |window, _| window.try_find("palette").is_some());
    app.act(cx, |window, cx| window.press("escape", cx));
    app.until(cx, "the palette to close", |window, _| {
        window.try_find("palette").is_none()
    });
}

#[gpui_kit::test]
fn the_palette_makes_a_new_note(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.press(palette_key(), cx));
    app.act(cx, |window, cx| window.input("Offline mode", cx));
    app.until(cx, "the new note row", |window, _| {
        (0..5usize).any(|n| {
            window
                .try_find(("palette-row", n))
                .and_then(|r| r.label().map(|l| l.starts_with("New note")))
                .unwrap_or(false)
        })
    });
    let row = app.act(cx, |window, _| {
        (0..5usize)
            .find(|&n| {
                window
                    .try_find(("palette-row", n))
                    .and_then(|r| r.label().map(|l| l.starts_with("New note")))
                    .unwrap_or(false)
            })
            .unwrap()
    });
    app.act(cx, |window, cx| window.click(("palette-row", row), cx));
    app.until_open(cx, "Offline mode");
    assert_eq!(
        app.vault().resolve("Offline mode").unwrap().summary.status,
        Status::Todo
    );
}

#[gpui_kit::test]
fn the_board_moves_a_card_to_another_status(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.click("scope-all", cx));
    app.until(cx, "the board", |window, _| window.try_find("board").is_some());
    let id = app.id("Read the Logseq DB post");
    let card = SharedString::from(format!("card-{id}"));
    app.until(cx, "the card in Todo", |window, _| {
        window.try_find(card.clone()).is_some()
    });
    app.act(cx, |window, cx| window.drag_to(card.clone(), "column-done", cx));
    app.until(cx, "the move to be saved", |_, _| {
        app.vault().resolve("Read the Logseq DB post").unwrap().summary.status == Status::Done
    });
    // Its column's add button opens the palette ready to make a note there.
    app.act(cx, |window, cx| window.click("add-blocked", cx));
    app.act(cx, |window, cx| window.input("Waiting on review", cx));
    app.until(cx, "the new note row", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .and_then(|r| r.label().map(|l| l.starts_with("New note")))
            .unwrap_or(false)
    });
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until_open(cx, "Waiting on review");
    assert_eq!(
        app.vault().resolve("Waiting on review").unwrap().summary.status,
        Status::Blocked
    );
}

#[gpui_kit::test]
fn dragging_a_note_in_the_sidebar_puts_it_under_another(cx: &mut TestAppContext) {
    let app = open(cx);
    let note = app.id("Read the Logseq DB post");
    let sync = app.id("Sync engine design");
    let row = SharedString::from(format!("note-{note}"));
    app.act(cx, |window, cx| {
        window.drag_to(row.clone(), SharedString::from(format!("note-{sync}")), cx)
    });
    app.until(cx, "the move to be saved", |_, _| {
        app.vault()
            .resolve("Read the Logseq DB post")
            .unwrap()
            .note
            .parent()
            .as_deref()
            == Some("Sync engine design")
    });
    // It shows under its new parent, which opened to show it.
    app.until(cx, "the row under Sync engine design", |window, _| {
        window.try_find(row.clone()).is_some()
    });
    // Dropping a note on one of its own children changes nothing.
    let projects = SharedString::from(format!("note-{}", app.id("Projects")));
    app.act(cx, |window, cx| {
        window.drag_to(projects, SharedString::from(format!("note-{sync}")), cx)
    });
    // Let the tree settle from that drop before the next drag measures it.
    app.until(cx, "the tree after the refused drop", |window, _| {
        window.try_find(row.clone()).is_some() && window.try_find("section-notes").is_some()
    });
    assert_eq!(app.vault().resolve("Projects").unwrap().note.parent(), None);
    // The Notes heading, like the space under the tree, is the top level.
    app.act(cx, |window, cx| window.drag_to(row.clone(), "section-notes", cx));
    app.until(cx, "the move to the top level", |_, _| {
        app.vault()
            .resolve("Read the Logseq DB post")
            .unwrap()
            .note
            .parent()
            .is_none()
    });
    assert_eq!(app.vault().resolve("Projects").unwrap().note.parent(), None);
}

#[gpui_kit::test]
fn the_table_lists_the_same_notes(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.click("scope-all", cx));
    app.act(cx, |window, cx| window.click("layout-table", cx));
    let id = app.id("Read the Logseq DB post");
    let row = |id: &str| SharedString::from(format!("row-{id}"));
    app.until(cx, "the table", |window, _| window.try_find(row(&id)).is_some());
    // Done notes are rows like any other.
    let done = app.id("Git primer");
    app.until(cx, "the done notes", |window, _| window.try_find(row(&done)).is_some());
    app.act(cx, |window, cx| window.click(row(&done), cx));
    app.until_open(cx, "Git primer");
}

#[gpui_kit::test]
fn the_board_shows_every_status_but_archived(cx: &mut TestAppContext) {
    let app = open(cx);
    let archived = "Read the Logseq DB post";
    app.vault().archive(archived).unwrap();
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(kb_app::model::Action::VaultChanged, cx)
    });
    app.act(cx, |window, cx| window.click("scope-all", cx));
    app.until(cx, "the board", |window, _| window.try_find("column-done").is_some());
    let card = |title: &str| SharedString::from(format!("card-{}", app.id(title)));
    // Shelved and done are full columns; archived notes are gone.
    app.until(cx, "the done card", |window, _| {
        window.try_find(card("Git primer")).is_some()
    });
    app.act(cx, |window, _| {
        assert!(window.try_find("column-shelved").is_some());
        assert!(window.try_find("column-archived").is_none());
        assert!(window.try_find(card(archived)).is_none());
    });
    // The archive shows them, and an archived note can't be changed.
    app.act(cx, |window, cx| window.click("scope-archived", cx));
    app.until(cx, "the archive", |window, _| window.try_find(card(archived)).is_some());
    app.act(cx, |window, cx| window.click(card(archived), cx));
    app.until_open(cx, archived);
    app.act(cx, |window, _| {
        assert!(window.try_find("archived-banner").is_some());
        assert!(window.try_find("view-preview").is_none(), "no editing modes");
        assert!(window.try_find("add-tag").is_none());
        assert!(window.try_find("add-link").is_none());
    });
    app.act(cx, |window, cx| window.click("unarchive", cx));
    app.until(cx, "the note to come back", |_, _| {
        app.vault().resolve(archived).unwrap().summary.status != Status::Archived
    });
    // Sorting by creation day is kept with the layout.
    app.act(cx, |window, cx| window.click("scope-all", cx));
    app.until(cx, "the board", |window, _| window.try_find("sort-created").is_some());
    app.act(cx, |window, cx| window.click("sort-created", cx));
    let backend = LocalBackend::new(app.vault().root().to_path_buf(), Actor::Human("jeff".into()));
    app.until(cx, "the sort to be kept", |_, _| {
        kb_app::backend::Backend::layout(&backend).is_some_and(|l| l.sort == kb_app::model::Sort::Created)
    });
}

#[gpui_kit::test]
fn the_inspectors_sections_fold_and_the_todo_list_ticks(cx: &mut TestAppContext) {
    let app = open(cx);
    // Folding a section hides its body and is kept with the layout.
    app.act(cx, |window, _| assert!(window.try_find("link-parent").is_some()));
    app.act(cx, |window, cx| window.click("fold-parent", cx));
    app.until(cx, "the parent to fold", |window, _| {
        window.try_find("link-parent").is_none()
    });
    app.act(cx, |window, _| {
        assert_eq!(window.find("fold-parent").expanded(), Some(false))
    });
    let backend = LocalBackend::new(app.vault().root().to_path_buf(), Actor::Human("jeff".into()));
    app.until(cx, "the fold to be kept", |_, _| {
        kb_app::backend::Backend::layout(&backend)
            .is_some_and(|l| l.panel_folded.contains(&kb_app::model::Panel::Parent))
    });
    app.act(cx, |window, cx| window.click("fold-parent", cx));
    app.until(cx, "the parent to open", |window, _| {
        window.try_find("link-parent").is_some()
    });

    // A to-do goes in the note's own Todo list, which shows at the top of
    // the note and ticks there.
    let texts = |window: &Window| -> Vec<usize> {
        (0..40)
            .filter(|n| window.try_find(SharedString::from(format!("text-{n}"))).is_some())
            .collect()
    };
    let texts_before = app.act(cx, |window, _| texts(window));
    app.act(cx, |window, cx| window.click("add-todo", cx));
    app.until(cx, "the to-do field", |window, _| {
        window.try_find("todo-input").is_some()
    });
    app.act(cx, |window, cx| {
        window.input("Write the migration", cx);
        window.press("enter", cx);
    });
    app.until_file(cx, "Sync engine design", "## Todo\n\n- [ ] Write the migration\n");
    app.until(cx, "the to-do row", |window, _| window.try_find("todo-0").is_some());
    app.act(cx, |window, _| {
        // Above the note's first paragraph, and not again at the bottom.
        let todo = window.find("todo-0").bounds();
        let text = window.find("text-1").bounds();
        assert!(todo.origin.y < text.origin.y, "{todo:?} {text:?}");
    });
    // The Todo section at the end of the body isn't drawn a second time.
    assert_eq!(app.act(cx, |window, _| texts(window)), texts_before);
    app.act(cx, |window, cx| window.click("todo-0", cx));
    app.until_file(cx, "Sync engine design", "- [x] Write the migration");

    // Finished to-dos squash into one pill at the top of the list, which
    // the card shows, and opens in place.
    // The file is written before the app reads it back and offers this.
    app.until(cx, "the compact button", |window, _| {
        window.try_find("compact-todos").is_some()
    });
    app.act(cx, |window, cx| window.click("compact-todos", cx));
    app.until_file(cx, "Sync engine design", "|1 done to-do}}");
    // The file is written before the app reads it back, so wait for that.
    let workspace = app.workspace.clone();
    app.until(cx, "the pill in the note's state", |_, cx| {
        workspace
            .read(cx)
            .read(|s| s.open_detail().is_some_and(|d| !d.todo_pills.is_empty()))
    });
    let pill = app.act(cx, |_, cx| {
        app.workspace
            .read(cx)
            .read(|s| s.open_detail().map(|d| d.todo_pills.clone()))
            .unwrap_or_default()
    });
    assert_eq!(pill.len(), 1, "{pill:?}");
    let close = format!("close-pill-{}", pill[0].id);
    let pill = format!("pill-{}", pill[0].id);
    app.until(cx, "the pill in the to-do card", |window, _| {
        window.try_find(SharedString::from(pill.clone())).is_some() && window.try_find("todo-0").is_none()
    });
    app.act(cx, |window, cx| window.click(SharedString::from(pill.clone()), cx));
    app.until(cx, "the done to-dos to show", |window, _| {
        window.try_find(SharedString::from(close.clone())).is_some() && window.try_find("compact-todos").is_none()
    });
}

#[gpui_kit::test]
fn edits_made_outside_the_app_show_after_a_reload(cx: &mut TestAppContext) {
    let app = open(cx);
    app.vault()
        .set_status("Sync engine design", Status::Done, None)
        .unwrap();
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(kb_app::model::Action::VaultChanged, cx)
    });
    app.until(cx, "the new status", |window, _| {
        window.find("status-button").label() == Some("Status: Done")
    });
}

/// The labels of the history screen's diff lines, in order.
fn diff_lines(window: &Window) -> Vec<String> {
    (0..200usize)
        .filter_map(|i| window.try_find(("diff-line", i)))
        .filter_map(|line| line.label().map(str::to_string))
        .collect()
}

/// The version rows the history screen lists, by label.
fn versions(app: &Harness, window: &Window) -> Vec<String> {
    let vault = app.vault();
    let note = vault.resolve("Sync engine design").unwrap();
    vault
        .log(Some(&note), 50)
        .unwrap()
        .into_iter()
        .filter_map(|c| window.try_find(format!("version-{}", c.short_id)))
        .filter_map(|row| row.label().map(str::to_string))
        .collect()
}

fn version_title(window: &Window) -> String {
    window
        .try_find("version-title")
        .and_then(|t| t.label().map(str::to_string))
        .unwrap_or_default()
}

fn open_history(cx: &mut TestAppContext) -> Harness {
    let app = open(cx);
    app.act(cx, |window, cx| window.click("open-history", cx));
    app.until(cx, "the newest version's change", |window, _| {
        version_title(window) == "Edit, Commit flow" && !diff_lines(window).is_empty()
    });
    app
}

#[gpui_kit::test]
fn history_shows_what_the_newest_version_changed(cx: &mut TestAppContext) {
    let app = open_history(cx);
    app.act(cx, |window, _| {
        assert_eq!(
            versions(&app, window),
            [
                "Edit, Commit flow",
                "Status → active",
                "Blocked by · Conflict resolution spike",
                "Created"
            ]
        );
        let lines = diff_lines(window);
        assert!(lines.contains(&"+```yaml".to_string()), "{lines:?}");
        assert!(
            lines.contains(&"+  idle_ms: 3000   # longer on battery".to_string()),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l == "  C --> D[Push to remote]"),
            "context shows: {lines:?}"
        );
        assert_eq!(window.find("title").label(), Some("Sync engine design"));
        assert_eq!(window.find("show-history").selected(), Some(true));
    });
    // The newest version is the note as it is, so there's nothing to restore.
    let commits = app.vault().log(None, 100).unwrap().len();
    app.act(cx, |window, cx| window.click("restore-version", cx));
    app.until(cx, "a frame", |_, _| true);
    assert_eq!(app.vault().log(None, 100).unwrap().len(), commits);
}

#[gpui_kit::test]
fn history_filters_by_who_made_a_change(cx: &mut TestAppContext) {
    let app = open_history(cx);
    app.act(cx, |window, cx| window.click("filter-agents", cx));
    app.until(cx, "the agent's versions", |window, _| {
        versions(&app, window) == ["Edit, Commit flow"]
    });
    app.act(cx, |window, cx| window.click("filter-events", cx));
    app.until(cx, "the events", |window, _| {
        versions(&app, window) == ["Status → active", "Blocked by · Conflict resolution spike"]
    });
    // The selected version left the list, so the newest listed one shows.
    app.act(cx, |window, _| assert_eq!(version_title(window), "Status → active"));
    app.act(cx, |window, cx| window.click("filter-me", cx));
    app.until(cx, "my versions", |window, _| versions(&app, window).len() == 3);
    app.act(cx, |window, cx| window.click("filter-all", cx));
    app.until(cx, "every version", |window, _| versions(&app, window).len() == 4);
}

#[gpui_kit::test]
fn restoring_an_old_version_brings_its_text_back(cx: &mut TestAppContext) {
    let app = open_history(cx);
    let note = app.vault().resolve("Sync engine design").unwrap();
    let created = app.vault().log(Some(&note), 50).unwrap().pop().unwrap();
    app.act(cx, |window, cx| {
        window.click(format!("version-{}", created.short_id), cx)
    });
    app.until(cx, "the first version", |window, _| version_title(window) == "Created");
    app.act(cx, |window, cx| window.click("restore-version", cx));
    app.until_file(cx, "Sync engine design", "status: todo");
    assert!(!app.file("Sync engine design").contains("idle_ms"));
    // The restore is the newest version now, and it's the one shown.
    app.until(cx, "the restore to show", |window, _| {
        version_title(window).starts_with("Restored from ") && versions(&app, window).len() == 5
    });
}

#[gpui_kit::test]
fn undoing_a_change_keeps_the_ones_after_it(cx: &mut TestAppContext) {
    let app = open_history(cx);
    app.act(cx, |window, cx| window.click("undo-version", cx));
    app.until(cx, "the undo to show", |window, _| {
        version_title(window) == "Undid edit, Commit flow"
    });
    let file = app.file("Sync engine design");
    assert!(!file.contains("idle_ms"), "{file}");
    assert!(file.contains("status: active"), "{file}");
    app.until(cx, "the undo's diff", |window, _| {
        diff_lines(window).contains(&"-```yaml".to_string())
    });
}

#[gpui_kit::test]
fn history_shows_a_change_side_by_side_and_as_it_read(cx: &mut TestAppContext) {
    let app = open_history(cx);
    app.act(cx, |window, cx| window.click("mode-side", cx));
    app.until(cx, "the side-by-side view", |window, _| {
        (0..100usize).any(|i| {
            window
                .try_find(("diff-pair", i))
                .and_then(|p| p.label().map(|l| l == " | ```yaml"))
                .unwrap_or(false)
        })
    });
    app.act(cx, |window, cx| window.click("mode-rendered", cx));
    app.until(cx, "the rendered version", |window, _| {
        window.try_find("rendered").is_some()
    });
    // A task in an old version can't be ticked.
    let before = app.file("Sync engine design");
    let task = app.act(cx, |window, _| {
        (0..80usize)
            .map(|line| format!("task-{line}"))
            .find(|id| window.try_find(SharedString::from(id.clone())).is_some())
            .expect("the rendered version shows its tasks")
    });
    app.act(cx, |window, cx| window.click(SharedString::from(task), cx));
    app.until(cx, "a frame", |_, _| true);
    assert_eq!(app.file("Sync engine design"), before);
}

#[gpui_kit::test]
fn the_inspector_opens_history_at_a_version(cx: &mut TestAppContext) {
    let app = open(cx);
    let note = app.vault().resolve("Sync engine design").unwrap();
    let status = app.vault().log(Some(&note), 50).unwrap().remove(1);
    app.act(cx, |window, cx| window.click(format!("recent-{}", status.short_id), cx));
    app.until(cx, "that version", |window, _| {
        version_title(window) == "Status → active"
    });
    // ⌘Y goes back to the note.
    let key = if cfg!(target_os = "macos") { "cmd-y" } else { "ctrl-y" };
    app.act(cx, |window, cx| window.press(key, cx));
    app.until_open(cx, "Sync engine design");
}

fn label(window: &Window, id: impl Into<gpui_kit::ElementId>) -> Option<String> {
    window.try_find(id).and_then(|e| e.label().map(str::to_string))
}

fn node(app: &Harness, title: &str) -> SharedString {
    SharedString::from(format!("node-{}", app.id(title)))
}

/// Shows the graph and waits for its card.
fn open_graph(app: &Harness, cx: &mut TestAppContext) {
    app.act(cx, |window, cx| window.click("show-graph", cx));
    app.until(cx, "the graph", |window, _| window.try_find("graph-card").is_some());
}

/// Picks the choice called `name` in the open menu of the filter `chip`.
fn choose(app: &Harness, cx: &mut TestAppContext, chip: &str, name: &str) {
    app.act(cx, |window, cx| window.click(SharedString::from(chip.to_string()), cx));
    let menu = format!("{chip}-choice");
    let at = app.act(cx, |window, _| {
        (0..40usize)
            .find(|i| label(window, (SharedString::from(menu.clone()), *i)).as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no {name:?} in the {chip} menu"))
    });
    app.act(cx, |window, cx| {
        window.click((SharedString::from(menu.clone()), at), cx)
    });
}

#[gpui_kit::test]
fn the_graph_shows_every_note_with_the_open_one_picked(cx: &mut TestAppContext) {
    let app = open(cx);
    open_graph(&app, cx);
    let notes = app.vault().notes().unwrap().len();
    let sync = node(&app, "Sync engine design");
    app.act(cx, |window, _| {
        assert_eq!(label(window, "title").as_deref(), Some("Graph"));
        assert_eq!(label(window, "graph-count"), Some(format!("{notes} of {notes} notes")));
        assert_eq!(window.find(sync.clone()).selected(), Some(true));
        assert_eq!(label(window, "graph-card").as_deref(), Some("Sync engine design"));
        // Git primer and the spike out; six notes link back.
        assert_eq!(
            label(window, "graph-card-links").as_deref(),
            Some("2 links · 6 backlinks")
        );
        assert_eq!(window.find("show-graph").selected(), Some(true));
    });
    // The toolbar button goes back to the note.
    app.act(cx, |window, cx| window.click("show-graph", cx));
    app.until_open(cx, "Sync engine design");

    // The inspector lists three backlinks, and shows the rest on a graph
    // of the notes one link away.
    let near = app
        .vault()
        .graph()
        .unwrap()
        .local(&app.id("Sync engine design"), 1)
        .nodes
        .len();
    app.act(cx, |window, cx| {
        assert!(window.try_find("backlink-3").is_none());
        assert_eq!(label(window, "backlinks-graph").as_deref(), Some("3 more on the graph"));
        window.click("backlinks-graph", cx)
    });
    app.until(cx, "the notes around it", |window, _| {
        label(window, "graph-count") == Some(format!("{near} of {notes} notes"))
    });
    // ⌘G goes back to the note, and comes back to the graph.
    let key = if cfg!(target_os = "macos") { "cmd-g" } else { "ctrl-g" };
    app.act(cx, |window, cx| window.press(key, cx));
    app.until_open(cx, "Sync engine design");
    app.act(cx, |window, cx| window.press(key, cx));
    app.until(cx, "the graph again", |window, _| {
        window.try_find("graph-card").is_some()
    });
}

#[gpui_kit::test]
fn picking_a_note_on_the_graph_shows_its_card_and_opens_it(cx: &mut TestAppContext) {
    let app = open(cx);
    open_graph(&app, cx);
    let primer = node(&app, "Git primer");
    app.act(cx, |window, cx| window.click(primer.clone(), cx));
    app.until(cx, "Git primer's card", |window, _| {
        label(window, "graph-card").as_deref() == Some("Git primer")
    });
    app.act(cx, |window, _| {
        assert_eq!(window.find(primer.clone()).selected(), Some(true));
        assert_eq!(
            label(window, "graph-card-links").as_deref(),
            Some("0 links · 2 backlinks")
        );
    });
    app.act(cx, |window, cx| window.click("graph-open", cx));
    app.until_open(cx, "Git primer");
    // A double click opens a note straight from the graph.
    open_graph(&app, cx);
    let spike = node(&app, "Conflict resolution spike");
    app.act(cx, |window, cx| window.double_click(spike, cx));
    app.until_open(cx, "Conflict resolution spike");
}

#[gpui_kit::test]
fn a_local_graph_shows_the_notes_a_few_links_from_one(cx: &mut TestAppContext) {
    let app = open(cx);
    open_graph(&app, cx);
    let notes = app.vault().notes().unwrap().len();
    let spike = app.id("Conflict resolution spike");
    let graph = app.vault().graph().unwrap();
    let within = |depth| format!("{} of {notes} notes", graph.local(&spike, depth).nodes.len());
    app.act(cx, |window, cx| {
        window.click(node(&app, "Conflict resolution spike"), cx)
    });
    app.act(cx, |window, cx| window.click("graph-around", cx));
    app.until(cx, "the local graph", |window, _| {
        label(window, "graph-count") == Some(within(2))
    });
    app.act(cx, |window, _| {
        assert_eq!(window.find("graph-local").selected(), Some(true));
        assert!(window.try_find(node(&app, "Read the Logseq DB post")).is_none());
        assert_eq!(label(window, "graph-around").as_deref(), Some("Global graph"));
    });
    choose(&app, cx, "filter-depth", "1 link");
    app.until(cx, "one link out", |window, _| {
        label(window, "graph-count") == Some(within(1))
    });
    assert_eq!(within(1), format!("2 of {notes} notes"));
    app.act(cx, |window, cx| window.click("graph-around", cx));
    app.until(cx, "the whole vault again", |window, _| {
        label(window, "graph-count") == Some(format!("{notes} of {notes} notes"))
    });
}

#[gpui_kit::test]
fn filters_narrow_the_graph_by_status_type_and_tag(cx: &mut TestAppContext) {
    let app = open(cx);
    open_graph(&app, cx);
    let vault = app.vault();
    let notes = vault.notes().unwrap();
    let total = notes.len();
    let done = notes.iter().filter(|n| n.summary.status == Status::Done).count();
    choose(&app, cx, "filter-status", "Done");
    app.until(cx, "the done notes", |window, _| {
        label(window, "graph-count") == Some(format!("{done} of {total} notes"))
    });
    assert_eq!(
        app.act(cx, |window, _| label(window, "filter-status")).as_deref(),
        Some("Status: done")
    );
    choose(&app, cx, "filter-status", "All");

    // Types tick one by one, and the menu stays open for more.
    let projects = notes
        .iter()
        .filter(|n| n.summary.kind.as_deref() == Some("project"))
        .count();
    choose(&app, cx, "filter-type", "project");
    app.until(cx, "the projects", |window, _| {
        label(window, "graph-count") == Some(format!("{projects} of {total} notes"))
    });
    app.act(cx, |window, _| {
        assert!(window.try_find("filter-type-menu").is_some());
        assert_eq!(label(window, "filter-type").as_deref(), Some("Type: project"));
    });
    app.act(cx, |window, cx| window.click(("filter-type-choice", 0usize), cx));

    // A tag starts from its notes and reaches two links out.
    let tagged: Vec<String> = notes
        .iter()
        .filter(|n| n.summary.tags.iter().any(|t| t == "architecture"))
        .map(|n| n.summary.id.clone())
        .collect();
    choose(&app, cx, "filter-tag", "#architecture");
    app.until(cx, "the tagged notes", |window, _| {
        window.find("filter-tag").selected() == Some(true) && label(window, "filter-depth").is_some()
    });
    app.act(cx, |window, _| {
        for id in &tagged {
            assert!(
                window.try_find(SharedString::from(format!("node-{id}"))).is_some(),
                "{id}"
            );
        }
        assert!(window.try_find(node(&app, "Read the Logseq DB post")).is_none());
        assert_eq!(label(window, "title").as_deref(), Some("Graph"));
    });
}

#[gpui_kit::test]
fn tree_lines_join_each_note_to_its_parent(cx: &mut TestAppContext) {
    let app = open(cx);
    open_graph(&app, cx);
    let parents = app.vault().graph().unwrap().parents.len();
    let lines = |window: &Window| -> usize {
        let label = label(window, "graph").unwrap();
        let (_, lines) = label.split_once(" and ").unwrap();
        lines.split(' ').next().unwrap().parse().unwrap()
    };
    let before = app.act(cx, |window, _| lines(window));
    app.act(cx, |window, cx| window.click("tree-lines", cx));
    app.until(cx, "tree lines", |window, _| lines(window) == before + parents);
    assert_eq!(
        app.act(cx, |window, _| label(window, "tree-lines")).as_deref(),
        Some("Tree lines: on")
    );
}

#[gpui_kit::test]
fn the_graph_zooms_and_drags(cx: &mut TestAppContext) {
    let app = open(cx);
    open_graph(&app, cx);
    let primer = node(&app, "Git primer");
    let sync = node(&app, "Sync engine design");
    let gap = |window: &Window| {
        let (a, b) = (window.find(primer.clone()).bounds(), window.find(sync.clone()).bounds());
        let d = a.center() - b.center();
        f32::from(d.x).hypot(f32::from(d.y))
    };
    let before = app.act(cx, |window, _| gap(window));
    app.act(cx, |window, cx| window.click("zoom-in", cx));
    app.until(cx, "the zoom", |window, _| (gap(window) - before * 1.25).abs() < 1.);

    // Dragging the background moves every note with it, and keeps the pick.
    let at = app.act(cx, |window, _| window.find(primer.clone()).bounds().center());
    let graph = app.act(cx, |window, _| window.find("graph").bounds());
    let from = graph.bottom_left() + gpui_kit::point(px(320.), px(-120.));
    app.act(cx, |window, cx| {
        window.drag(from, from + gpui_kit::point(px(60.), px(-40.)), cx)
    });
    app.until(cx, "the drag", |window, _| {
        let moved = window.find(primer.clone()).bounds().center() - at;
        (f32::from(moved.x) - 60.).abs() < 1. && (f32::from(moved.y) + 40.).abs() < 1.
    });
    assert!(app.act(cx, |window, _| window.try_find("graph-card").is_some()));

    // A click on the background lets the pick go.
    app.act(cx, |window, cx| {
        window.click_at("graph", gpui_kit::point(px(320.), px(560.)), cx)
    });
    app.until(cx, "no pick", |window, _| window.try_find("graph-card").is_none());
}

/// The note's threads as the vault has them, open ones first.
fn threads(app: &Harness, title: &str) -> Vec<kb_core::Thread> {
    let mut threads = app.vault().comments(&app.id(title)).unwrap();
    threads.sort_by_key(|t| (t.state == kb_core::ThreadState::Resolved, t.position));
    threads
}

fn open_comments(cx: &mut TestAppContext) -> Harness {
    let app = open(cx);
    app.act(cx, |window, cx| window.click("show-comments", cx));
    app.until(cx, "the comments", |window, _| {
        window.try_find("comments-open").is_some()
    });
    app
}

fn comments_key() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-shift-m"
    } else {
        "ctrl-shift-m"
    }
}

#[gpui_kit::test]
fn the_comments_panel_lists_the_open_threads(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, _| {
        let crumbs = label(window, "crumbs").unwrap_or_default();
        assert!(crumbs.ends_with(" · 2 open comments"), "{crumbs}");
        assert!(window.try_find("comments-open").is_none());
        assert!(window.try_find("inspector").is_some());
    });
    app.act(cx, |window, cx| window.press(comments_key(), cx));
    app.until(cx, "the comments", |window, _| {
        window.try_find("comments-open").is_some()
    });
    let threads = threads(&app, "Sync engine design");
    app.act(cx, |window, _| {
        assert!(
            window.try_find("inspector").is_none(),
            "the panel takes the inspector's place"
        );
        assert_eq!(label(window, "comments-open").as_deref(), Some("Open 2"));
        assert_eq!(label(window, "comments-resolved").as_deref(), Some("Resolved 1"));
        assert_eq!(window.find("comments-open").selected(), Some(true));
        assert_eq!(window.find("show-comments").selected(), Some(true));
        for thread in &threads[..2] {
            let card = label(window, format!("thread-{}", thread.id));
            assert_eq!(card.as_deref(), Some(thread.quote.as_str()));
        }
        assert!(
            window
                .try_find(SharedString::from(format!("thread-{}", threads[2].id)))
                .is_none()
        );
        // The first thread's reply is there, with what the agent said.
        let reply = label(window, format!("comment-{}-1", threads[0].id)).unwrap();
        assert!(reply.contains("sync.idle_ms"), "{reply}");
    });
    // Resolved threads show behind the other half of the switch.
    app.act(cx, |window, cx| window.click("show-resolved", cx));
    app.until(cx, "the resolved thread", |window, _| {
        window
            .try_find(SharedString::from(format!("thread-{}", threads[2].id)))
            .is_some()
    });
    app.act(cx, |window, _| {
        assert_eq!(window.find("comments-resolved").selected(), Some(true));
        assert!(
            window
                .try_find(SharedString::from(format!("thread-{}", threads[0].id)))
                .is_none()
        );
    });
    app.act(cx, |window, cx| window.click("comments-open", cx));
    app.until(cx, "the open threads", |window, _| {
        window
            .try_find(SharedString::from(format!("thread-{}", threads[0].id)))
            .is_some()
    });
    // The same key closes it again.
    app.act(cx, |window, cx| window.press(comments_key(), cx));
    app.until(cx, "the panel to close", |window, _| {
        window.try_find("comments-open").is_none()
    });
}

#[gpui_kit::test]
fn the_copy_key_copies_text_selected_in_the_note(cx: &mut TestAppContext) {
    let app = open(cx);
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("before".into()));
    // Drag along the first line of the opening paragraph.
    let text = app.act(cx, |window, _| window.find("text-1").bounds());
    let line = text.origin.y + px(12.);
    app.act(cx, |window, cx| {
        window.drag(
            gpui_kit::point(text.origin.x + px(2.), line),
            gpui_kit::point(text.origin.x + px(160.), line),
            cx,
        )
    });
    app.until(cx, "the selection's toolbar", |window, _| {
        window.try_find("selection-comment").is_some()
    });
    app.act(cx, |window, cx| window.press(&primary("c"), cx));
    cx.run_until_parked();
    let copied = clipboard(cx);
    assert!(copied.starts_with("Each vault"), "{copied}");
    assert!(copied.len() > 10 && !copied.contains('\n'), "{copied}");
    // The selection stays, to comment on or copy again.
    assert!(app.act(cx, |window, _| window.try_find("selection-comment").is_some()));
}

#[gpui_kit::test]
fn a_comment_starts_on_selected_text(cx: &mut TestAppContext) {
    let app = open_comments(cx);
    // Drag along the first line of the opening paragraph.
    let text = app.act(cx, |window, _| window.find("text-1").bounds());
    let line = text.origin.y + px(12.);
    app.act(cx, |window, cx| {
        window.drag(
            gpui_kit::point(text.origin.x + px(2.), line),
            gpui_kit::point(text.origin.x + px(160.), line),
            cx,
        )
    });
    app.until(cx, "the selection's toolbar", |window, _| {
        window.try_find("selection-comment").is_some()
    });
    app.act(cx, |window, cx| window.click("selection-comment", cx));
    app.until(cx, "the new comment", |window, _| {
        window.try_find("comment-input").is_some()
    });
    let quote = app.act(cx, |window, _| label(window, "new-comment").unwrap());
    assert!(quote.starts_with("Each vault"), "{quote}");
    app.act(cx, |window, cx| {
        window.input("Is this per vault or per note?", cx);
        window.press("enter", cx);
    });
    app.until(cx, "the thread to be saved", |_, _| {
        threads(&app, "Sync engine design").len() == 4
    });
    let thread = threads(&app, "Sync engine design")
        .into_iter()
        .find(|t| t.quote == quote)
        .expect("a thread on the selected text");
    assert_eq!(thread.comments[0].body, "Is this per vault or per note?");
    assert_eq!(thread.comments[0].actor.to_string(), "human:jeff");
    app.until(cx, "its card", |window, _| {
        window
            .try_find(SharedString::from(format!("thread-{}", thread.id)))
            .is_some()
            && window.try_find("comment-input").is_none()
    });
    app.act(cx, |window, _| {
        assert_eq!(label(window, "comments-open").as_deref(), Some("Open 3"));
    });
    // The comment is committed with the note's history.
    // The file lands before its commit.
    app.until(cx, "the comment's commit", |_, _| {
        app.vault().log(None, 1).unwrap()[0].summary.starts_with("comment:")
    });
}

#[gpui_kit::test]
fn cancelling_a_new_comment_saves_nothing(cx: &mut TestAppContext) {
    let app = open_comments(cx);
    let text = app.act(cx, |window, _| window.find("text-1").bounds());
    let line = text.origin.y + px(12.);
    app.act(cx, |window, cx| {
        window.drag(
            gpui_kit::point(text.origin.x + px(2.), line),
            gpui_kit::point(text.origin.x + px(80.), line),
            cx,
        )
    });
    app.until(cx, "the selection's toolbar", |window, _| {
        window.try_find("selection-comment").is_some()
    });
    app.act(cx, |window, cx| window.click("selection-comment", cx));
    app.until(cx, "the new comment", |window, _| {
        window.try_find("comment-input").is_some()
    });
    app.act(cx, |window, cx| window.click("cancel-comment", cx));
    app.until(cx, "the field to go", |window, _| {
        window.try_find("comment-input").is_none()
    });
    assert_eq!(threads(&app, "Sync engine design").len(), 3);
}

#[gpui_kit::test]
fn replying_to_a_thread_and_resolving_it(cx: &mut TestAppContext) {
    let app = open_comments(cx);
    let thread = threads(&app, "Sync engine design").remove(1);
    app.act(cx, |window, cx| window.click(format!("reply-{}", thread.id), cx));
    app.until(cx, "the reply field", |window, _| {
        window.try_find("reply-input").is_some()
    });
    app.act(cx, |window, cx| {
        window.input("A conflict, so neither side wins quietly.", cx);
        window.press("enter", cx);
    });
    app.until(cx, "the reply to be saved", |_, _| {
        threads(&app, "Sync engine design")[1].comments.len() == 2
    });
    app.until(cx, "the reply to show", |window, _| {
        label(window, format!("comment-{}-1", thread.id)).as_deref()
            == Some("A conflict, so neither side wins quietly.")
            && window.try_find("reply-input").is_none()
    });

    app.act(cx, |window, cx| window.click(format!("resolve-{}", thread.id), cx));
    app.until(cx, "the thread to be resolved", |_, _| {
        threads(&app, "Sync engine design")
            .iter()
            .any(|t| t.id == thread.id && t.state == kb_core::ThreadState::Resolved)
    });
    app.until(cx, "the card to leave the open list", |window, _| {
        window
            .try_find(SharedString::from(format!("thread-{}", thread.id)))
            .is_none()
            && label(window, "comments-resolved").as_deref() == Some("Resolved 2")
    });

    // Reopening brings it back.
    app.act(cx, |window, cx| window.click("comments-resolved", cx));
    app.until(cx, "the resolved card", |window, _| {
        window
            .try_find(SharedString::from(format!("reopen-{}", thread.id)))
            .is_some()
    });
    app.act(cx, |window, cx| window.click(format!("reopen-{}", thread.id), cx));
    app.until(cx, "the thread to be open again", |_, _| {
        threads(&app, "Sync engine design")
            .iter()
            .any(|t| t.id == thread.id && t.state == kb_core::ThreadState::Open)
    });
}

#[gpui_kit::test]
fn clicking_a_highlight_picks_its_thread(cx: &mut TestAppContext) {
    let app = open(cx);
    let thread = threads(&app, "Sync engine design").remove(0);
    // The highlight sits in the opening paragraph, past "Each vault is a
    // git repository. The app ".
    // A drag that doesn't move is a click with frames between the press and
    // the release, which is how the text sees a click in the app.
    let at = app.act(cx, |window, _| window.find("text-1").bounds().origin) + gpui_kit::point(px(420.), px(12.));
    app.act(cx, |window, cx| window.drag(at, at, cx));
    app.until(cx, "the panel with the thread picked", |window, _| {
        window
            .try_find(SharedString::from(format!("thread-{}", thread.id)))
            .and_then(|card| card.selected())
            == Some(true)
    });
}

fn source_key() -> &'static str {
    if cfg!(target_os = "macos") { "cmd-e" } else { "ctrl-e" }
}

fn save_key() -> &'static str {
    if cfg!(target_os = "macos") { "cmd-s" } else { "ctrl-s" }
}

fn paste_key() -> &'static str {
    if cfg!(target_os = "macos") { "cmd-v" } else { "ctrl-v" }
}

fn select_all_key() -> &'static str {
    if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" }
}

/// Shows the open note's source, with the field focused.
fn open_source(app: &Harness, cx: &mut TestAppContext) {
    app.act(cx, |window, cx| window.press(source_key(), cx));
    app.until(cx, "the source", |window, _| window.try_find("source").is_some());
}

#[gpui_kit::test]
fn the_source_switch_shows_the_whole_file(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, _| {
        assert_eq!(window.find("view-rendered").selected(), Some(true));
        assert!(window.try_find("source").is_none());
    });
    // Source preview draws the note the same way, ready to edit.
    app.act(cx, |window, cx| window.click("view-preview", cx));
    app.until(cx, "source preview", |window, _| {
        window.find("view-preview").selected() == Some(true)
    });
    app.act(cx, |window, _| assert!(window.try_find("note-title").is_some()));
    app.act(cx, |window, cx| window.click("view-source", cx));
    app.until(cx, "the source", |window, _| window.try_find("source").is_some());
    app.act(cx, |window, _| {
        assert_eq!(window.find("view-source").selected(), Some(true));
        assert!(window.try_find("note-title").is_none(), "the rendered note goes");
    });
    app.act(cx, |window, cx| window.click("view-rendered", cx));
    app.until_open(cx, "Sync engine design");
    // The flowchart's caption opens the source too.
    let edit = app.act(cx, |window, _| {
        (0..20usize)
            .map(|i| SharedString::from(format!("edit-source-{i}")))
            .find(|id| window.try_find(id.clone()).is_some())
            .expect("an Edit source link under the flowchart")
    });
    app.act(cx, |window, cx| window.click(edit, cx));
    app.until(cx, "the source", |window, _| window.try_find("source").is_some());
    // The same key goes back.
    app.act(cx, |window, cx| window.press(source_key(), cx));
    app.until_open(cx, "Sync engine design");
}

#[gpui_kit::test]
fn editing_the_source_saves_the_note(cx: &mut TestAppContext) {
    let app = open(cx);
    let before = app.file("Sync engine design");
    open_source(&app, cx);
    let after = before
        .replace("status: active", "status: blocked")
        .replace("## Commit flow", "## How commits happen");
    app.act(cx, |window, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(after.clone()));
        window.press(select_all_key(), cx);
        window.press(paste_key(), cx);
        window.press(save_key(), cx);
    });
    app.until_file(cx, "Sync engine design", "## How commits happen");
    let file = app.file("Sync engine design");
    assert!(file.contains("status: blocked"), "{file}");
    assert!(file.contains("- architecture"), "{file}");
    // It is one commit, made just after the file is written.
    app.until(cx, "the edit's commit", |_, _| {
        app.vault().log(None, 1).unwrap()[0].summary == "edit: Sync engine design"
    });

    // The rendered note shows the change.
    app.act(cx, |window, cx| window.click("view-rendered", cx));
    app.until(cx, "the new status", |window, _| {
        window.find("status-button").label() == Some("Status: Blocked")
    });
}

#[gpui_kit::test]
fn clicking_a_block_in_source_preview_edits_it_in_place(cx: &mut TestAppContext) {
    let app = open(cx);
    // The rendered note only reads; source preview is where blocks open.
    app.act(cx, |window, _| assert!(window.try_find("note-end").is_none()));
    app.act(cx, |window, cx| window.click("view-preview", cx));
    app.until(cx, "source preview", |window, _| window.try_find("note-end").is_some());
    let before = app.file("Sync engine design");
    let body = app
        .vault()
        .resolve("Sync engine design")
        .unwrap()
        .note
        .body()
        .to_string();
    use kb_app::markdown::{Block, plain};
    let blocks = kb_app::markdown::parse(&body);
    let at = |text: &str| {
        let index = blocks
            .iter()
            .position(|b| match b {
                Block::Paragraph(spans) | Block::Heading { spans, .. } => plain(spans).starts_with(text),
                _ => false,
            })
            .unwrap();
        SharedString::from(format!("block-{index}"))
    };
    let (paragraph, heading) = (at("Each vault"), at("Open questions"));
    // The first paragraph opens as its markdown, link and all.
    app.act(cx, |window, cx| window.click(paragraph, cx));
    app.until(cx, "the block's field", |window, _| {
        window.try_find("block-editor").is_some()
    });
    let text = app.workspace.read_with(cx, |w, cx| w.editing_text(cx)).unwrap();
    assert!(
        text.starts_with("Each vault is a git repository.") && text.contains("[[Git primer]]"),
        "{text}"
    );
    app.act(cx, |window, cx| {
        window.press(select_all_key(), cx);
        window.input("Each vault is a **git** repository, see [[Git primer]].", cx);
    });
    // Opening another block saves the first.
    app.act(cx, |window, cx| window.click(heading, cx));
    app.until_file(
        cx,
        "Sync engine design",
        "Each vault is a **git** repository, see [[Git primer]].",
    );
    let file = app.file("Sync engine design");
    assert!(!file.contains("The app commits after"), "{file}");
    assert!(
        file.contains("status: active") && file.contains("## Commit flow"),
        "{file}"
    );
    app.until(cx, "the edit's commit", |_, _| {
        app.vault().log(None, 1).unwrap()[0].summary == "edit: Sync engine design"
    });
    let text = app.workspace.read_with(cx, |w, cx| w.editing_text(cx));
    assert_eq!(text.as_deref(), Some("## Open questions"));

    // Escape puts it back as it was.
    app.act(cx, |window, cx| {
        window.press(select_all_key(), cx);
        window.input("## Something else", cx);
        window.press("escape", cx);
    });
    app.until(cx, "the field to close", |window, _| {
        window.try_find("block-editor").is_none()
    });
    assert!(app.file("Sync engine design").contains("## Open questions"));
    assert!(before.contains("## Open questions"));
}

#[gpui_kit::test]
fn clicking_under_the_note_adds_a_paragraph(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.press(&primary("shift-e"), cx));
    app.until(cx, "source preview", |window, _| window.try_find("note-end").is_some());
    app.act(cx, |window, cx| {
        window.scroll(
            "note-scroll",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-2000.))),
            cx,
        )
    });
    app.act(cx, |window, cx| window.click("note-end", cx));
    app.until(cx, "the new paragraph's field", |window, _| {
        window.try_find("block-editor").is_some()
    });
    app.act(cx, |window, cx| {
        window.input("A closing line.", cx);
        window.press(&primary("enter"), cx);
    });
    app.until_file(
        cx,
        "Sync engine design",
        "- blocked by:: [[Conflict resolution spike]]\n\nA closing line.\n",
    );
    app.until(cx, "the field to close", |window, _| {
        window.try_find("block-editor").is_none()
    });
}

#[gpui_kit::test]
fn going_back_to_rendered_saves_what_was_typed(cx: &mut TestAppContext) {
    let app = open(cx);
    let before = app.file("Sync engine design");
    open_source(&app, cx);
    let after = before.replace("Decide the push interval on iOS", "Decide the push interval on Android");
    app.act(cx, |window, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(after.clone()));
        window.press(select_all_key(), cx);
        window.press(paste_key(), cx);
    });
    app.act(cx, |window, cx| window.click("view-rendered", cx));
    app.until_file(cx, "Sync engine design", "push interval on Android");
    app.until_open(cx, "Sync engine design");
}

#[gpui_kit::test]
fn the_source_follows_changes_made_outside_the_app(cx: &mut TestAppContext) {
    let app = open(cx);
    open_source(&app, cx);
    app.vault()
        .append(
            "Sync engine design",
            "Open questions",
            "- [ ] Decide what a shelved note syncs",
        )
        .unwrap();
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(kb_app::model::Action::VaultChanged, cx)
    });
    app.until(cx, "the new line in the source", |_, cx| {
        let workspace = app.workspace.read(cx);
        workspace
            .source_text(cx)
            .is_some_and(|t| t.contains("what a shelved note syncs"))
    });
}

fn primary(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("cmd-{key}")
    } else {
        format!("ctrl-{key}")
    }
}

fn clipboard(cx: &mut TestAppContext) -> String {
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .expect("text on the clipboard")
}

#[gpui_kit::test]
fn the_copy_menu_copies_the_markdown_a_link_and_an_agent_line(cx: &mut TestAppContext) {
    let app = open(cx);
    let id = app.id("Sync engine design");

    app.act(cx, |window, cx| window.click("copy-button", cx));
    app.until(cx, "the copy menu", |window, _| window.try_find("copy-menu").is_some());
    app.act(cx, |window, cx| window.click("copy-agent", cx));
    app.until(cx, "the menu to close", |window, _| {
        window.try_find("copy-menu").is_none()
    });
    let line = clipboard(cx);
    assert_eq!(line, kb_core::share::agent_prompt("Sync engine design", &id));
    assert!(line.contains(&format!("kb show {id} --json")), "{line}");
    app.act(cx, |window, _| {
        assert_eq!(window.find("copy-button").label(), Some("Copied"));
    });

    app.act(cx, |window, cx| window.click("copy-button", cx));
    app.until(cx, "the copy menu", |window, _| window.try_find("copy-menu").is_some());
    app.act(cx, |window, cx| window.click("copy-link", cx));
    let link = clipboard(cx);
    assert_eq!(link, format!("kb://note/{id}"));
    // kb takes the link wherever it takes a note.
    assert_eq!(app.vault().resolve(&link).unwrap().summary.title, "Sync engine design");

    // The shortcut copies the whole file, frontmatter and all.
    app.act(cx, |window, cx| window.press(&primary("shift-c"), cx));
    app.until(cx, "the markdown on the clipboard", |_, cx| {
        cx.read_from_clipboard()
            .and_then(|i| i.text())
            .is_some_and(|t| t.starts_with("---"))
    });
    assert_eq!(clipboard(cx), app.file("Sync engine design"));
}

#[gpui_kit::test]
fn escape_and_a_second_press_close_the_copy_menu(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.click("copy-button", cx));
    app.until(cx, "the copy menu", |window, _| window.try_find("copy-menu").is_some());
    app.act(cx, |window, cx| window.press("escape", cx));
    app.until(cx, "escape to close it", |window, _| {
        window.try_find("copy-menu").is_none()
    });

    app.act(cx, |window, cx| window.click("copy-button", cx));
    app.until(cx, "the copy menu", |window, _| window.try_find("copy-menu").is_some());
    app.act(cx, |window, cx| window.click("copy-button", cx));
    app.until(cx, "a second press to close it", |window, _| {
        window.try_find("copy-menu").is_none()
    });
}

fn open_spike(app: &Harness, cx: &mut TestAppContext) {
    let id = app.id("Conflict resolution spike");
    app.act(cx, |window, cx| {
        window.click(SharedString::from(format!("note-{id}")), cx)
    });
    app.until_open(cx, "Conflict resolution spike");
    app.until(cx, "the attachments", |window, _| {
        window.try_find("attachment-3").is_some()
    });
}

#[gpui_kit::test]
fn attached_files_show_in_the_note_and_the_inspector(cx: &mut TestAppContext) {
    let app = open(cx);
    open_spike(&app, cx);
    app.act(cx, |window, _| {
        assert_eq!(window.find("attachments").label(), Some("Attachments · 4"));
        // In the order the note mentions them, then the pull request, which
        // is only listed, by what it points at.
        assert_eq!(window.find("attachment-0").label(), Some("frontmatter-merge.diff"));
        assert_eq!(window.find("attachment-1").label(), Some("conflict-banner.png"));
        assert_eq!(window.find("attachment-2").label(), Some("sync-trace.log"));
        assert_eq!(window.find("attachment-3").label(), Some("uhvesta/knowledge-base #142"));
        assert!(window.try_find("figure-frontmatter-merge.diff").is_some());
        assert!(window.try_find("figure-conflict-banner.png").is_some());
        assert!(window.find("crumbs").label().unwrap().ends_with("· 4 attachments"));
    });
    app.until(cx, "the picture", |window, _| {
        window.try_find("picture-conflict-banner.png").is_some()
    });

    // The diff side by side, and back.
    app.act(cx, |window, cx| window.click("diff-split-frontmatter-merge.diff", cx));
    app.until(cx, "the split diff", |window, _| {
        window
            .try_find("diff-split-frontmatter-merge.diff")
            .is_some_and(|b| b.checked() == Some(true))
    });

    // Picking a file, then removing it, commits and takes its reference out.
    app.act(cx, |window, cx| window.click("attachment-0", cx));
    app.until(cx, "the remove button", |window, _| {
        window.try_find("remove-attachment-0").is_some()
    });
    app.act(cx, |window, cx| window.click("remove-attachment-0", cx));
    app.until(cx, "the diff to go", |window, _| {
        window.try_find("figure-frontmatter-merge.diff").is_none()
            && window.find("attachments").label() == Some("Attachments · 3")
    });
    assert!(!app.file("Conflict resolution spike").contains("frontmatter-merge.diff"));
    let id = app.id("Conflict resolution spike");
    assert!(
        !app.root()
            .join(format!(".kb/attachments/{id}/frontmatter-merge.diff"))
            .exists()
    );
}

#[gpui_kit::test]
fn files_dropped_or_picked_attach_to_the_open_note(cx: &mut TestAppContext) {
    let app = open(cx);
    open_spike(&app, cx);
    let file = app.root().join("..").join("notes-from-call.txt");
    std::fs::write(&file, "Ship the merge fix first.\n").unwrap();
    let id = app.id("Conflict resolution spike");
    let workspace = app.workspace.clone();
    cx.update(|cx| workspace.update(cx, |this, cx| this.attach_paths(id.clone(), vec![file.clone()], cx)));
    app.until(cx, "the new file", |window, _| {
        window
            .try_find("attachment-3")
            .is_some_and(|r| r.label() == Some("notes-from-call.txt"))
    });
    // A text file is linked, not embedded.
    app.until_file(cx, "Conflict resolution spike", "[[notes-from-call.txt]]");
    assert!(
        !app.file("Conflict resolution spike")
            .contains("![[notes-from-call.txt]]")
    );
    let stored = app.root().join(format!(".kb/attachments/{id}/notes-from-call.txt"));
    assert_eq!(std::fs::read_to_string(stored).unwrap(), "Ship the merge fix first.\n");
    std::fs::remove_file(file).ok();
}

#[gpui_kit::test]
fn a_web_link_attaches_from_the_inspector_and_comes_off_again(cx: &mut TestAppContext) {
    let app = open(cx);
    open_spike(&app, cx);
    let id = app.id("Conflict resolution spike");
    let before = app.file("Conflict resolution spike");

    // "Add URL…" opens the palette for an address; it reads a pull
    // request by its repo and number before it's attached.
    app.act(cx, |window, cx| window.click("add-url", cx));
    app.until(cx, "the URL picker", |window, _| {
        window.try_find("palette-pick").is_some() && window.try_find(("palette-row", 0usize)).is_none()
    });
    app.act(cx, |window, cx| {
        window.input("https://github.com/rust-lang/rust/pull/9001", cx)
    });
    app.until(cx, "the pull request in the palette", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .is_some_and(|r| r.label() == Some("rust-lang/rust #9001"))
    });
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until(cx, "the link in the inspector", |window, _| {
        window.try_find("palette").is_none()
            && window.find("attachments").label() == Some("Attachments · 5")
            && window
                .try_find("attachment-3")
                .is_some_and(|r| r.label() == Some("rust-lang/rust #9001"))
    });
    let stored = app
        .root()
        .join(format!(".kb/attachments/{id}/rust-lang-rust-pr-9001.url"));
    assert!(
        std::fs::read_to_string(&stored)
            .unwrap()
            .contains("URL=https://github.com/rust-lang/rust/pull/9001")
    );
    // Listed with the note, by name after the files it mentions; its text
    // stays as it was.
    assert_eq!(app.file("Conflict resolution spike"), before);

    // Picked, it has a button to open it and one to take it off, which
    // asks nothing first.
    app.act(cx, |window, cx| window.click("attachment-3", cx));
    app.until(cx, "the link's buttons", |window, _| {
        window.try_find("open-attachment-3").is_some() && window.try_find("remove-attachment-3").is_some()
    });
    app.act(cx, |window, _| {
        assert_eq!(
            window.find("open-attachment-3").label(),
            Some("Open rust-lang/rust #9001")
        );
        // A file has no open button.
        assert!(window.try_find("open-attachment-0").is_none());
    });
    app.act(cx, |window, cx| window.click("remove-attachment-3", cx));
    app.until(cx, "the link to go", |window, _| {
        window.find("attachments").label() == Some("Attachments · 4")
    });
    assert!(!stored.exists());
}

#[gpui_kit::test]
fn the_palette_attaches_a_url_from_its_commands(cx: &mut TestAppContext) {
    let app = open(cx);
    open_spike(&app, cx);
    app.act(cx, |window, cx| window.press(palette_key(), cx));
    app.until(cx, "the palette", |window, _| window.try_find("palette").is_some());
    app.act(cx, |window, cx| window.input(">attach url", cx));
    app.until(cx, "the command", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .is_some_and(|r| r.label() == Some("Attach URL…"))
    });
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until(cx, "the URL picker", |window, _| {
        window.try_find("palette-pick").is_some()
    });
    app.act(cx, |window, cx| window.input("https://docs.rs/git2/latest/git2/", cx));
    app.until(cx, "the page in the palette", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .is_some_and(|r| r.label() == Some("docs.rs/git2/latest/git2"))
    });
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until(cx, "the page in the inspector", |window, _| {
        window
            .try_find("attachment-3")
            .is_some_and(|r| r.label() == Some("docs.rs/git2/latest/git2"))
    });
}

#[gpui_kit::test]
fn the_inspector_moves_a_note_and_adds_a_labelled_link(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, _| {
        assert_eq!(window.find("link-parent").label(), Some("Knowledge base app"));
    });

    // Move "Sync engine design" under "Projects".
    app.act(cx, |window, cx| window.click("change-parent", cx));
    app.until(cx, "the picker", |window, _| window.try_find("palette-pick").is_some());
    app.act(cx, |window, cx| window.input("Projects", cx));
    app.until(cx, "Projects in the picker", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .is_some_and(|r| r.label() == Some("Projects"))
    });
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until(cx, "the new parent", |window, _| {
        window
            .try_find("link-parent")
            .is_some_and(|l| l.label() == Some("Projects"))
    });

    assert_eq!(
        app.vault().view("Sync engine design").unwrap().parent.unwrap().title,
        "Projects"
    );

    // Its own children can't be its parent.
    app.act(cx, |window, cx| window.click("change-parent", cx));
    app.until(cx, "the picker", |window, _| window.try_find("palette-pick").is_some());
    app.act(cx, |window, cx| window.input("Sync engine", cx));
    app.until(cx, "the rows", |window, _| {
        window.try_find(("palette-row", 0usize)).is_some()
    });
    app.act(cx, |window, _| {
        let labels: Vec<String> = (0..8usize)
            .filter_map(|i| {
                window
                    .try_find(("palette-row", i))
                    .and_then(|r| r.label().map(str::to_string))
            })
            .collect();
        assert!(!labels.contains(&"Sync engine design".to_string()), "{labels:?}");
    });
    app.act(cx, |window, cx| window.press("escape", cx));
    app.until(cx, "the picker to close", |window, _| {
        window.try_find("palette-pick").is_none()
    });

    // A labelled link, typed as "label: note".
    app.act(cx, |window, cx| window.click("add-link", cx));
    app.until(cx, "the picker", |window, _| window.try_find("palette-pick").is_some());
    app.act(cx, |window, cx| window.input("depends on: Git primer", cx));
    app.until(cx, "Git primer in the picker", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .is_some_and(|r| r.label() == Some("Git primer"))
    });
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until_file(cx, "Sync engine design", "depends on");
    let view = app.vault().view("Sync engine design").unwrap();
    assert!(
        view.links
            .iter()
            .any(|l| l.note.title == "Git primer" && l.label.as_deref() == Some("depends on")),
        "{:?}",
        view.links
    );
    app.until(cx, "the link in the inspector", |window, _| {
        (0..6usize).any(|n| {
            window
                .try_find(SharedString::from(format!("link-{n}")))
                .is_some_and(|l| l.label() == Some("depends on · Git primer"))
        })
    });
}

/// Opens the palette's command list, which runs past a page.
fn open_commands(cx: &mut TestAppContext) -> Harness {
    let app = open(cx);
    app.act(cx, |window, cx| window.press(palette_key(), cx));
    app.act(cx, |window, cx| window.input(">", cx));
    // The commands list as soon as the > is typed, before any more keys.
    app.until(cx, "more commands than a page", |window, _| {
        window.try_find("palette-count").is_some()
            && window
                .try_find(("palette-row", 0usize))
                .and_then(|r| r.label().map(|l| l.starts_with("Set status")))
                .unwrap_or(false)
    });
    app
}

/// How many rows the palette lists, from its count under the list: the
/// rows far out of view aren't drawn.
fn palette_count(app: &Harness, cx: &mut TestAppContext) -> usize {
    app.act(cx, |window, _| {
        let label = window.find("palette-count").label().unwrap().to_string();
        label.rsplit(' ').next().unwrap().parse().unwrap()
    })
}

/// The palette row that's selected, and whether all of it shows.
fn palette_selection(window: &Window) -> (usize, bool) {
    let rows = window.find("palette-rows").bounds();
    let selected: Vec<usize> = (0..50usize)
        .filter(|&n| {
            window
                .try_find(("palette-row", n))
                .is_some_and(|r| r.selected() == Some(true))
        })
        .collect();
    assert_eq!(selected.len(), 1, "one row selected: {selected:?}");
    let row = window.find(("palette-row", selected[0])).bounds();
    let shown = row.top() >= rows.top() && row.bottom() <= rows.bottom();
    (selected[0], shown)
}

#[track_caller]
fn until_selected(app: &Harness, cx: &mut TestAppContext, index: usize) {
    app.until(cx, &format!("row {index} to be selected and in view"), |window, _| {
        palette_selection(window) == (index, true)
    });
}

#[gpui_kit::test]
fn the_palette_scrolls_to_keep_the_selection_in_view(cx: &mut TestAppContext) {
    let app = open_commands(cx);
    let count = palette_count(&app, cx);
    assert!(count > 12, "{count} commands");
    // The ninth row shows only its top half, to say there are more, until
    // the selection gets there.
    let ninth_cut = app.act(cx, |window, _| {
        window.find(("palette-row", 8usize)).bounds().bottom() > window.find("palette-rows").bounds().bottom()
    });
    assert!(ninth_cut, "the list shows eight rows and a half");
    for _ in 0..8 {
        app.act(cx, |window, cx| window.press("down", cx));
    }
    until_selected(&app, cx, 8);
    // Up from the first row goes round to the last, scrolled into view.
    app.act(cx, |window, cx| window.press("home", cx));
    until_selected(&app, cx, 0);
    app.act(cx, |window, cx| window.press("up", cx));
    until_selected(&app, cx, count - 1);
    app.act(cx, |window, cx| window.press("down", cx));
    until_selected(&app, cx, 0);
    // Enter runs the row picked past the first page.
    for _ in 0..10 {
        app.act(cx, |window, cx| window.press("down", cx));
    }
    until_selected(&app, cx, 10);
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until(cx, "the palette to close", |window, _| {
        window.try_find("palette").is_none()
    });
}

#[gpui_kit::test]
fn the_palette_takes_the_usual_list_keys(cx: &mut TestAppContext) {
    let app = open_commands(cx);
    let count = palette_count(&app, cx);
    assert!(count > 12, "{count} commands");
    let steps: [(&str, usize); 10] = [
        ("ctrl-n", 1),
        ("tab", 2),
        ("ctrl-p", 1),
        ("shift-tab", 0),
        ("pagedown", 8),
        ("pagedown", (16).min(count - 1)),
        ("pageup", (16).min(count - 1) - 8),
        ("end", count - 1),
        ("pagedown", count - 1),
        ("home", 0),
    ];
    for (key, index) in steps {
        app.act(cx, |window, cx| window.press(key, cx));
        until_selected(&app, cx, index);
    }
    // None of them typed into the field or moved focus away from it.
    let query = app.act(cx, |window, _| window.find("palette-query").value().map(str::to_string));
    assert_eq!(query.as_deref(), Some(""));
    app.act(cx, |window, cx| window.input("board", cx));
    app.until(cx, "the board command", |window, _| {
        (0..8usize).any(|n| {
            window
                .try_find(("palette-row", n))
                .is_some_and(|r| r.label() == Some("Show board"))
        }) && window.try_find("palette-count").is_none()
    });
}

#[gpui_kit::test]
fn hovering_a_palette_row_selects_it_but_a_still_pointer_does_not(cx: &mut TestAppContext) {
    let app = open_commands(cx);
    // A little below the row's middle, so that once the list scrolls the
    // pointer is over a row and not the gap between two.
    app.act(cx, |window, cx| {
        let row = window.find(("palette-row", 2usize)).bounds();
        move_mouse(window, point(row.center().x, row.center().y + px(8.)), cx);
    });
    until_selected(&app, cx, 2);
    // One row picked at a time: the keyboard takes it from the pointer.
    app.act(cx, |window, cx| window.press("down", cx));
    until_selected(&app, cx, 3);
    // The list scrolls under the pointer, which hasn't moved: the
    // keyboard's row stays picked, even when the window reports the pointer
    // where it was.
    for _ in 0..9 {
        app.act(cx, |window, cx| window.press("down", cx));
    }
    until_selected(&app, cx, 12);
    app.act(cx, |window, cx| {
        let position = window.mouse_position();
        let under = (0..50usize).find(|&n| {
            window
                .try_find(("palette-row", n))
                .is_some_and(|r| r.bounds().contains(&position))
        });
        assert!(
            under.is_some_and(|n| n != 12),
            "another row is under the pointer: {under:?}"
        );
        move_mouse(window, position, cx);
    });
    until_selected(&app, cx, 12);
    // Moving it again picks the row under it.
    app.act(cx, |window, cx| window.hover(("palette-row", 11usize), cx));
    until_selected(&app, cx, 11);
}

/// Moves the pointer, as the window reports a move.
fn move_mouse(window: &mut Window, position: gpui_kit::Point<gpui_kit::Pixels>, cx: &mut App) {
    window.dispatch_event(
        gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Default::default(),
        }),
        cx,
    );
}

/// The palette's list starts at its top, with its first row picked and in
/// view, and the count under it says so.
#[track_caller]
fn palette_at_top(window: &Window) -> bool {
    let rows = window.find("palette-rows").bounds();
    let first = window.find(("palette-row", 0usize)).bounds();
    let count = window.try_find("palette-count").map(|c| c.label().unwrap().to_string());
    palette_selection(window) == (0, true)
        && first.top() >= rows.top()
        && first.top() < rows.top() + px(10.)
        && count.is_none_or(|c| c.starts_with("1 of "))
}

#[gpui_kit::test]
fn the_palette_starts_each_list_at_its_top_whatever_the_pointer_is_over(cx: &mut TestAppContext) {
    let app = open_commands(cx);
    let count = palette_count(&app, cx);
    app.until(cx, "the first row, at the top", |window, _| palette_at_top(window));
    let label = app.act(cx, |window, _| {
        window.find("palette-count").label().unwrap().to_string()
    });
    assert_eq!(label, format!("1 of {count}"));
    // A pointer resting where the second row comes up, as it can be when
    // the palette opens over the note, reports itself a hair away now and
    // then: that's not a move, and the first row stays picked.
    let resting = app.act(cx, |window, _| window.find(("palette-row", 1usize)).bounds().center());
    app.act(cx, |window, cx| window.press("escape", cx));
    app.until(cx, "the palette to close", |window, _| {
        window.try_find("palette").is_none()
    });
    app.act(cx, |window, cx| move_mouse(window, resting, cx));
    app.act(cx, |window, cx| window.press(&primary("shift-p"), cx));
    app.until(cx, "the commands again", |window, _| {
        window.try_find("palette-count").is_some() && palette_at_top(window)
    });
    for nudge in [0.5, 1., 1.5] {
        app.act(cx, |window, cx| {
            move_mouse(window, resting + point(px(nudge), px(nudge / 2.)), cx)
        });
        app.until(cx, "the first row, still", |window, _| palette_at_top(window));
    }
    // Scrolled away, with a row far down picked by the pointer, the list
    // goes back to its top as soon as the query changes.
    app.act(cx, |window, cx| {
        window.scroll(
            "palette-rows",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-200.))),
            cx,
        )
    });
    app.act(cx, |window, cx| window.hover(("palette-row", 11usize), cx));
    until_selected(&app, cx, 11);
    app.act(cx, |window, cx| window.input("s", cx));
    app.until(cx, "the narrower list, at its top", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .is_some_and(|r| r.label().is_some_and(|l| l.starts_with("Set status")))
            && palette_at_top(window)
    });
    // And again as the query empties.
    app.act(cx, |window, cx| window.press("down", cx));
    app.act(cx, |window, cx| window.press("down", cx));
    until_selected(&app, cx, 2);
    app.act(cx, |window, cx| window.press("backspace", cx));
    app.until(cx, "every command, at the top", |window, _| {
        palette_at_top(window) && window.try_find("palette-count").is_some()
    });
    let label = app.act(cx, |window, _| {
        window.find("palette-count").label().unwrap().to_string()
    });
    assert_eq!(label, format!("1 of {count}"));
}

#[gpui_kit::test]
fn the_mouse_wheel_scrolls_the_palette(cx: &mut TestAppContext) {
    let app = open_commands(cx);
    let top = |window: &Window| window.find(("palette-row", 0usize)).bounds().top();
    let before = app.act(cx, |window, _| top(window));
    app.act(cx, |window, cx| {
        window.scroll(
            "palette-rows",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-200.))),
            cx,
        )
    });
    app.until(cx, "the list to scroll", |window, _| top(window) < before - px(100.));
    // The ninth row has scrolled into view, and the pointer can pick it.
    app.act(cx, |window, cx| window.hover(("palette-row", 8usize), cx));
    app.until(cx, "the ninth row to be selected", |window, _| {
        window.find(("palette-row", 8usize)).selected() == Some(true)
    });
    app.act(cx, |window, cx| window.click(("palette-row", 8usize), cx));
    app.until(cx, "the palette to close", |window, _| {
        window.try_find("palette").is_none()
    });
}

/// A wheel or a trackpad at a point in the window, as the platform sends
/// it: the pointer moves there, then the wheel turns.
fn wheel_at(window: &mut Window, position: gpui_kit::Point<gpui_kit::Pixels>, dy: f32, cx: &mut App) {
    move_mouse(window, position, cx);
    window.dispatch_event(
        gpui_kit::PlatformInput::Scroll(gpui_kit::ScrollEvent {
            position,
            delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..Default::default()
        }),
        cx,
    );
}

#[gpui_kit::test]
fn the_mouse_wheel_over_the_palette_leaves_the_note_where_it_is(cx: &mut TestAppContext) {
    let app = open(cx);
    // A note long enough to scroll.
    let rows: String = (1..=60).map(|n| format!("- row {n}\n")).collect();
    app.vault().append("Sync engine design", "Commit flow", &rows).unwrap();
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(kb_app::model::Action::VaultChanged, cx)
    });
    app.until(cx, "the long section", |window, _| {
        // Its tasks moved down past the new rows.
        (60..120).any(|line| window.try_find(format!("task-{line}")).is_some())
    });
    let note_top = |window: &Window| window.find("note-title").bounds().top();
    let before = app.act(cx, |window, _| note_top(window));

    app.act(cx, |window, cx| window.press(palette_key(), cx));
    app.until(cx, "the palette", |window, _| window.try_find("palette").is_some());
    let (rows, veil) = app.act(cx, |window, _| {
        let note = window.find("note-scroll").bounds();
        let palette = window.find("palette").bounds();
        let rows = window.find("palette-rows").bounds().center();
        // On the veil, over the note, under the palette.
        let veil = point(
            note.center().x,
            (palette.bottom() + px(40.)).min(note.bottom() - px(20.)),
        );
        assert!(note.contains(&veil) && !palette.contains(&veil));
        (rows, veil)
    });
    for at in [rows, veil, rows] {
        for dy in [-300., 300., -300.] {
            app.act(cx, |window, cx| wheel_at(window, at, dy, cx));
        }
    }
    for _ in 0..5 {
        app.act(cx, |_, _| {});
        cx.run_until_parked();
    }
    assert_eq!(app.act(cx, |window, _| note_top(window)), before, "the note scrolled");
    assert!(app.act(cx, |window, _| window.try_find("palette").is_some()));

    // Closed, the same wheel over the same point scrolls the note.
    app.act(cx, |window, cx| window.press("escape", cx));
    app.until(cx, "the palette to close", |window, _| {
        window.try_find("palette").is_none()
    });
    app.act(cx, |window, cx| wheel_at(window, veil, -300., cx));
    app.until(cx, "the note to scroll", |window, _| {
        note_top(window) < before - px(100.)
    });
}

#[gpui_kit::test]
fn the_sidebar_marks_the_notes_an_agent_changed_last(cx: &mut TestAppContext) {
    let app = open(cx);
    let (sync, primer, resolver) = (
        app.id("Sync engine design"),
        app.id("Git primer"),
        app.id("Conflict resolver"),
    );
    let mark = |window: &Window, id: &str| {
        window
            .try_find(format!("agent-change-{id}"))
            .and_then(|e| e.label().map(str::to_string))
    };
    // The fixture's agent changed the design and the resolver last, the
    // resolver four times since jeff did; the design is open, so only the
    // resolver is marked. Nobody but jeff
    // touched the primer.
    app.act(cx, |window, _| {
        assert_eq!(
            mark(window, &resolver).as_deref(),
            Some("4 changes by Claude Code, the last just now")
        );
        assert_eq!(mark(window, &sync), None);
        assert_eq!(mark(window, &primer), None);
    });
    // Opening it takes the mark off, and it stays off once you've moved on.
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(kb_app::model::Action::Select(resolver.clone()), cx)
    });
    app.until_open(cx, "Conflict resolver");
    app.act(cx, |window, _| assert_eq!(mark(window, &resolver), None));
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(kb_app::model::Action::Select(sync.clone()), cx)
    });
    app.until_open(cx, "Sync engine design");
    app.act(cx, |window, _| assert_eq!(mark(window, &resolver), None));
    // An agent's change marks a note; someone else's change since takes the
    // mark off.
    let agent = kb_core::Vault::open(
        app.root(),
        kb_core::Actor::Agent {
            name: "claude-code".into(),
            machine: "laptop".into(),
        },
    )
    .unwrap();
    agent.add_tags("Git primer", &["later".into()]).unwrap();
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(kb_app::model::Action::VaultChanged, cx)
    });
    app.until(cx, "the primer's mark", |window, _| mark(window, &primer).is_some());
    // Each change since you looked counts.
    agent.add_tags("Git primer", &["soon".into()]).unwrap();
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(kb_app::model::Action::VaultChanged, cx)
    });
    app.until(cx, "the count", |window, _| {
        mark(window, &primer).as_deref() == Some("2 changes by Claude Code, the last just now")
    });
    app.vault().add_tags("Git primer", &["now".into()]).unwrap();
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(kb_app::model::Action::VaultChanged, cx)
    });
    app.until(cx, "the mark to go", |window, _| mark(window, &primer).is_none());
}

fn sidebar_width(app: &Harness, cx: &mut TestAppContext) -> f32 {
    app.act(cx, |window, _| f32::from(window.find("sidebar").bounds().size.width))
}

#[gpui_kit::test]
fn cmd_b_hides_the_sidebar_and_cmd_shift_b_opens_the_board(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.press(&primary("b"), cx));
    // It slides away, then it's gone.
    app.until(cx, "the sidebar to hide", |window, _| {
        window.try_find("sidebar").is_none()
    });
    app.act(cx, |window, cx| window.press(&primary("b"), cx));
    app.until(cx, "the sidebar to show", |window, _| {
        window.try_find("sidebar").is_some()
    });
    // The old shortcut still works.
    app.act(cx, |window, cx| window.press(&primary("\\"), cx));
    app.until(cx, "the sidebar to hide again", |window, _| {
        window.try_find("sidebar").is_none()
    });
    app.act(cx, |window, cx| window.press(&primary("shift-b"), cx));
    app.until(cx, "the board", |window, _| window.try_find("board").is_some());
    // The app opens with the sidebar as it was left.
    let backend = LocalBackend::new(app.root().to_path_buf(), Actor::Human("jeff".into()));
    let deadline = Instant::now() + Duration::from_secs(5);
    while kb_app::backend::Backend::layout(&backend).is_none_or(|l| l.sidebar) {
        assert!(Instant::now() < deadline, "the hidden sidebar wasn't kept");
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn the_sidebar_filters_and_folds(cx: &mut TestAppContext) {
    let app = open(cx);
    let spike = SharedString::from(format!("note-{}", app.id("Conflict resolution spike")));
    let primer = SharedString::from(format!("note-{}", app.id("Git primer")));
    app.act(cx, |window, cx| window.click("filter-input", cx));
    app.act(cx, |window, cx| window.input("spike", cx));
    app.until(cx, "the tree to narrow", |window, _| {
        window.try_find(primer.clone()).is_none() && window.try_find(spike.clone()).is_some()
    });
    assert!(
        app.act(cx, |window, _| window.try_find("scope-all").is_none()),
        "the library's rows hide while filtering"
    );
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until_open(cx, "Conflict resolution spike");
    app.act(cx, |window, cx| window.click("clear-filter", cx));
    app.until(cx, "the whole tree", |window, _| {
        window.try_find(primer.clone()).is_some() && window.try_find("scope-all").is_some()
    });
    // A filter nothing matches says so.
    app.act(cx, |window, cx| window.click("filter-input", cx));
    app.act(cx, |window, cx| window.input("zzz", cx));
    app.until(cx, "no matches", |window, _| window.try_find("no-matches").is_some());
    app.act(cx, |window, cx| window.press("escape", cx));
    app.until(cx, "the filter to clear", |window, _| {
        window.try_find(primer.clone()).is_some()
    });

    // Each section folds away and comes back.
    app.act(cx, |window, cx| window.click("section-status", cx));
    app.until(cx, "the statuses to fold", |window, _| {
        window.try_find("scope-todo").is_none() && window.try_find("scope-all").is_some()
    });
    app.act(cx, |window, cx| window.click("section-notes", cx));
    app.until(cx, "the notes to fold", |window, _| {
        window.try_find(primer.clone()).is_none()
    });
    app.act(cx, |window, cx| window.click("section-notes", cx));
    app.act(cx, |window, cx| window.click("section-status", cx));
    app.until(cx, "both to open", |window, _| {
        window.try_find(primer.clone()).is_some() && window.try_find("scope-todo").is_some()
    });
    // Every note shows its status.
    let dot = SharedString::from(format!("status-dot-{}", app.id("Conflict resolution spike")));
    assert_eq!(
        app.act(cx, |window, _| window.find(dot).label().map(str::to_string))
            .as_deref(),
        Some("Blocked")
    );
}

#[gpui_kit::test]
fn the_arrow_keys_move_through_the_sidebar_and_enter_opens(cx: &mut TestAppContext) {
    let app = open(cx);
    let row = |title: &str| SharedString::from(format!("note-{}", app.id(title)));
    app.act(cx, |window, cx| window.click(row("Git primer"), cx));
    app.until_open(cx, "Git primer");
    app.act(cx, |window, cx| window.press("down", cx));
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until_open(cx, "GPUI notes");
    // Down to Projects, Left folds it, Right opens it and goes in.
    let projects = app.id("Projects");
    app.act(cx, |window, cx| window.press("down", cx));
    app.act(cx, |window, cx| window.press("left", cx));
    app.until(cx, "Projects to fold", |window, _| {
        window.try_find(row("Knowledge base app")).is_none()
    });
    app.act(cx, |window, cx| window.press("right", cx));
    app.act(cx, |window, cx| window.press("right", cx));
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until_open(cx, "Knowledge base app");
    assert!(
        app.workspace
            .read_with(cx, |w, _| w.read(|s| s.expanded.contains(&projects)))
    );
}

#[gpui_kit::test]
fn dragging_the_sidebars_edge_sets_its_width(cx: &mut TestAppContext) {
    let app = open(cx);
    assert_eq!(sidebar_width(&app, cx), 232.);
    let at = app.act(cx, |window, _| window.find("sidebar-edge").bounds().center());
    app.act(cx, |window, cx| window.drag(at, at + point(px(80.), px(0.)), cx));
    app.until(cx, "the sidebar to widen", |window, _| {
        (f32::from(window.find("sidebar").bounds().size.width) - 312.).abs() < 4.
    });
    // A double click puts it back.
    app.act(cx, |window, cx| window.double_click("sidebar-edge", cx));
    app.until(cx, "the sidebar's own width", |window, _| {
        window.find("sidebar").bounds().size.width == px(232.)
    });
}

#[gpui_kit::test]
fn the_sidebars_plus_makes_a_note(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.click("new-note", cx));
    app.until(cx, "the palette", |window, _| window.try_find("palette").is_some());
    app.act(cx, |window, cx| window.input("Sidebar idea", cx));
    app.until(cx, "the new note row", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .and_then(|r| r.label().map(|l| l.starts_with("New note")))
            .unwrap_or(false)
    });
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until_open(cx, "Sidebar idea");
}

/// The id of the first pill in a note's file.
fn first_pill(text: &str) -> String {
    kb_core::compact::pills(text)
        .first()
        .map(|p| p.id.clone())
        .unwrap_or_else(|| panic!("no pill in {text}"))
}

/// Compacts the "Commit flow" section of "Sync engine design" into a pill
/// in place, as selecting it and compacting does.
fn compact_commit_flow(app: &Harness, cx: &mut TestAppContext, summary: &str) {
    let section = kb_app::fixture::SYNC_ENGINE
        .split("## Open questions")
        .next()
        .and_then(|before| before.split_once("## Commit flow"))
        .map(|(_, rest)| format!("## Commit flow{}", rest.trim_end()))
        .unwrap();
    app.vault()
        .compact_selection(
            "Sync engine design",
            &kb_core::compact::Selection::Text {
                text: section,
                occurrence: None,
            },
            Some(summary),
            None,
        )
        .unwrap();
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(kb_app::model::Action::VaultChanged, cx)
    });
}

#[gpui_kit::test]
fn compacted_text_is_a_pill_that_opens_in_place(cx: &mut TestAppContext) {
    let app = open(cx);
    compact_commit_flow(&app, cx, "Commit flow");
    app.until_file(cx, "Sync engine design", "|Commit flow}}");
    let text = app.file("Sync engine design");
    assert!(!text.contains("## Commit flow"), "{text}");
    // The pill is where the section was, not at the bottom.
    assert!(text.contains("the basics.\n\n{{compacted:"), "{text}");
    let id = first_pill(&text);
    app.until(cx, "the pill, closed", |window, _| {
        window
            .try_find(format!("pill-{id}"))
            .is_some_and(|p| p.expanded() == Some(false))
    });
    // Clicking the pill opens its text in place; the note keeps the pill.
    app.act(cx, |window, cx| window.click(format!("pill-{id}"), cx));
    app.until(cx, "the pill, open", |window, _| {
        window.try_find(format!("pill-open-{id}")).is_some()
            && window.find(format!("pill-{id}")).expanded() == Some(true)
    });
    assert!(app.file("Sync engine design").contains(&format!("{{{{compacted:{id}|")));
    // Clicking it again closes it, and so does Close.
    app.act(cx, |window, cx| window.click(format!("pill-{id}"), cx));
    app.until(cx, "the pill to close", |window, _| {
        window.try_find(format!("pill-open-{id}")).is_none()
    });
    app.act(cx, |window, cx| window.click(format!("pill-{id}"), cx));
    app.act(cx, |window, cx| window.click(format!("close-pill-{id}"), cx));
    app.until(cx, "the pill to close", |window, _| {
        window.try_find(format!("pill-open-{id}")).is_none()
    });
    // Uncompact puts the text back where the pill was.
    app.act(cx, |window, cx| window.click(format!("pill-{id}"), cx));
    app.act(cx, |window, cx| window.click(format!("uncompact-{id}"), cx));
    app.until(cx, "the note to have it back", |_, _| {
        let text = app.file("Sync engine design");
        text.contains("## Commit flow") && !text.contains("{{compacted:")
    });
    app.until(cx, "the pill gone", |window, _| {
        window.try_find(format!("pill-{id}")).is_none()
    });
}

#[gpui_kit::test]
fn compacting_the_whole_note_puts_earlier_pills_inside_the_new_one(cx: &mut TestAppContext) {
    let app = open(cx);
    // An agent compacts a section first, with a summary.
    compact_commit_flow(&app, cx, "Commits go through one queue.");
    let inner = first_pill(&app.file("Sync engine design"));
    app.until(cx, "the agent's pill", |window, _| {
        window
            .try_find(format!("pill-{inner}"))
            .is_some_and(|p| p.label() == Some("Commits go through one queue."))
    });
    app.act(cx, |window, cx| window.click("compact-note", cx));
    app.until(cx, "one pill for everything", |_, _| {
        kb_core::compact::pills(&app.file("Sync engine design"))
            .first()
            .is_some_and(|p| p.id != inner)
    });
    let outer = first_pill(&app.file("Sync engine design"));
    app.until(cx, "only the new pill", |window, _| {
        window.try_find(format!("pill-{outer}")).is_some() && window.try_find(format!("pill-{inner}")).is_none()
    });
    // Opening the new pill shows the earlier one inside it, still closed,
    // and that one opens inside it in turn.
    app.act(cx, |window, cx| window.click(format!("pill-{outer}"), cx));
    app.until(cx, "the inner pill", |window, _| {
        window
            .try_find(format!("pill-{inner}"))
            .is_some_and(|p| p.expanded() == Some(false))
    });
    app.act(cx, |window, cx| window.click(format!("pill-{inner}"), cx));
    app.until(cx, "the inner pill, open", |window, _| {
        window.try_find(format!("pill-open-{inner}")).is_some()
    });
    // New writing goes in the note, the pill stays where it is.
    app.vault()
        .append("Sync engine design", "Next", "Try two queues.")
        .unwrap();
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(kb_app::model::Action::VaultChanged, cx)
    });
    app.until_file(cx, "Sync engine design", "Try two queues.");
    let text = app.file("Sync engine design");
    assert!(text.contains("|Compacted}}\n\n## Next\n\nTry two queues."), "{text}");
}

#[gpui_kit::test]
fn enter_in_a_blocks_field_keeps_what_was_typed(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.press(&primary("shift-e"), cx));
    app.until(cx, "source preview", |window, _| window.try_find("note-end").is_some());
    app.act(cx, |window, cx| {
        window.scroll(
            "note-scroll",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-2000.))),
            cx,
        )
    });
    app.act(cx, |window, cx| window.click("note-end", cx));
    app.until(cx, "the new paragraph's field", |window, _| {
        window.try_find("block-editor").is_some()
    });
    app.act(cx, |window, cx| {
        window.input("First line", cx);
        window.press("enter", cx);
    });
    let text = app.workspace.read_with(cx, |w, cx| w.editing_text(cx));
    assert_eq!(text.as_deref(), Some("First line\n"), "Enter dropped the text");
    app.act(cx, |window, cx| {
        window.input("Second line", cx);
        window.press(&primary("enter"), cx);
    });
    app.until_file(cx, "Sync engine design", "First line\nSecond line\n");
}

#[gpui_kit::test]
fn enter_in_the_source_keeps_what_was_typed_through_a_save(cx: &mut TestAppContext) {
    let app = open(cx);
    open_source(&app, cx);
    app.act(cx, |window, cx| {
        window.press(
            if cfg!(target_os = "macos") {
                "cmd-down"
            } else {
                "ctrl-end"
            },
            cx,
        );
        window.press("enter", cx);
        window.press("enter", cx);
        window.input("A new line", cx);
        window.press("enter", cx);
    });
    let typed = app.workspace.read_with(cx, |w, cx| w.source_text(cx)).unwrap();
    assert!(typed.ends_with("A new line\n"), "{typed:?}");
    // The save after a pause, and the note read back after it, leave the
    // field as typed.
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    app.until_file(cx, "Sync engine design", "A new line");
    for _ in 0..5 {
        cx.executor().advance_clock(std::time::Duration::from_millis(500));
        cx.run_until_parked();
    }
    let after = app.workspace.read_with(cx, |w, cx| w.source_text(cx)).unwrap();
    assert_eq!(after, typed);
    app.act(cx, |window, cx| window.input("More", cx));
    let more = app.workspace.read_with(cx, |w, cx| w.source_text(cx)).unwrap();
    assert!(more.ends_with("A new line\nMore"), "{more:?}");
}

fn body(app: &Harness, title: &str) -> String {
    app.vault().resolve(title).unwrap().note.body().to_string()
}

#[gpui_kit::test]
fn selected_text_in_the_rendered_note_compacts_into_a_pill_where_it_was(cx: &mut TestAppContext) {
    let app = open(cx);
    let before = body(&app, "Sync engine design");
    let text = app.act(cx, |window, _| window.find("text-1").bounds());
    let line = text.origin.y + px(12.);
    app.act(cx, |window, cx| {
        window.drag(
            gpui_kit::point(text.origin.x + px(2.), line),
            gpui_kit::point(text.origin.x + px(160.), line),
            cx,
        )
    });
    app.until(cx, "the selection's toolbar", |window, _| {
        window.try_find("selection-compact").is_some()
    });
    app.act(cx, |window, cx| window.click("selection-compact", cx));
    app.until_file(cx, "Sync engine design", "{{compacted:");
    app.until(cx, "the toolbar to go", |window, _| {
        window.try_find("selection-toolbar").is_none()
    });
    // The pill sits inside the paragraph, where the words were, and the
    // rest of the sentence goes on after it.
    let after = body(&app, "Sync engine design");
    let pill = kb_core::compact::pills(&after).remove(0);
    let line = after[..pill.span.end].rsplit('\n').next().unwrap().to_string()
        + after[pill.span.end..].split('\n').next().unwrap();
    assert!(line.starts_with("{{compacted:") && !line.ends_with("}}"), "{line}");
    assert!(pill.label.starts_with("Each vault"), "{}", pill.label);
    let (_, kept) = app.vault().expand("Sync engine design", &pill.id).unwrap();
    assert!(kept.starts_with("Each vault"), "{kept}");
    app.until(cx, "the commit", |_, _| {
        app.vault().log(None, 1).unwrap()[0]
            .summary
            .starts_with("compact: Sync engine design")
    });
    // Uncompacting puts the very same text back.
    app.vault().uncompact("Sync engine design", &pill.id).unwrap();
    assert_eq!(body(&app, "Sync engine design"), before);
}

#[gpui_kit::test]
fn a_heading_folds_its_section_away_without_changing_the_note(cx: &mut TestAppContext) {
    let app = open(cx);
    let before = app.file("Sync engine design");
    // The chevron shows with the pointer over the heading.
    let heading = app.act(cx, |window, _| window.find("text-2").bounds());
    app.act(cx, |window, cx| move_mouse(window, heading.center(), cx));
    app.until(cx, "the chevron", |window, _| window.find("fold-heading-2").visible());
    app.act(cx, |window, cx| window.click("fold-heading-2", cx));
    app.until(cx, "the section to fold", |window, _| {
        window.try_find("flowchart-3").is_none()
    });
    app.act(cx, |window, _| {
        // Everything under "Commit flow" goes, up to the next heading.
        assert!(window.try_find("text-4").is_none());
        assert!(window.try_find("text-2").is_some());
        assert!(window.try_find("text-6").is_some());
        assert_eq!(window.find("fold-heading-2").label(), Some("Unfold Commit flow"));
    });
    assert_eq!(app.file("Sync engine design"), before);
    app.act(cx, |window, cx| window.click("fold-heading-2", cx));
    app.until(cx, "the section to open", |window, _| {
        window.try_find("flowchart-3").is_some() && window.try_find("text-4").is_some()
    });
}

/// Drags in the rendered note from the start of the opening paragraph to
/// `to` in the "Open questions" heading's text.
fn select_to_open_questions(
    app: &Harness,
    cx: &mut TestAppContext,
    to: impl Fn(gpui_kit::Bounds<gpui_kit::Pixels>) -> gpui_kit::Pixels,
) {
    let first = app.act(cx, |window, _| window.find("text-1").bounds());
    let heading = app.act(cx, |window, _| window.find("text-6").bounds());
    app.act(cx, |window, cx| {
        window.drag(
            gpui_kit::point(first.origin.x + px(1.), first.origin.y + px(12.)),
            gpui_kit::point(to(heading), heading.center().y),
            cx,
        )
    });
    app.until(cx, "the selection's toolbar", |window, _| {
        window.try_find("selection-compact").is_some()
    });
}

#[gpui_kit::test]
fn a_selection_runs_across_paragraphs_headings_and_code(cx: &mut TestAppContext) {
    let app = open(cx);
    // From the opening words to the middle of a heading three blocks down,
    // past a diagram.
    select_to_open_questions(&app, cx, |heading| heading.origin.x + px(40.));
    app.act(cx, |window, cx| window.press(&primary("c"), cx));
    cx.run_until_parked();
    let copied = clipboard(cx);
    assert!(copied.starts_with("Each vault is a git repository."), "{copied}");
    assert!(
        copied.contains("for the basics.\n\nCommit flow\n\n```mermaid"),
        "{copied}"
    );
    assert!(
        copied.contains("Set it per vault in .kb/config.yaml:\n\n```yaml"),
        "{copied}"
    );
    assert!(copied.contains("```\n\nOp"), "{copied}");
    assert!(!copied.ends_with("questions"), "{copied}");
}

#[gpui_kit::test]
fn whole_blocks_selected_together_compact_into_a_pill_on_its_own_line(cx: &mut TestAppContext) {
    let app = open(cx);
    let before = body(&app, "Sync engine design");
    select_to_open_questions(&app, cx, |heading| heading.right() - px(2.));
    app.act(cx, |window, cx| window.click("selection-compact", cx));
    app.until_file(cx, "Sync engine design", "{{compacted:");
    let after = body(&app, "Sync engine design");
    let pill = kb_core::compact::pills(&after).remove(0);
    // The pill takes the place of all four blocks, on a line of its own,
    // and the list under the heading stays.
    assert!(
        after[..pill.span.start].ends_with("# Sync engine design\n\n"),
        "{after}"
    );
    assert!(after[pill.span.end..].starts_with("\n\n- [x] Pick gitoxide"), "{after}");
    let (_, kept) = app.vault().expand("Sync engine design", &pill.id).unwrap();
    assert!(kept.starts_with("Each vault"), "{kept}");
    assert!(kept.trim_end().ends_with("## Open questions"), "{kept:?}");
    app.vault().uncompact("Sync engine design", &pill.id).unwrap();
    assert_eq!(body(&app, "Sync engine design"), before);
}

#[gpui_kit::test]
fn a_block_being_edited_compacts_what_is_selected_with_what_was_typed(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.click("view-preview", cx));
    app.until(cx, "source preview", |window, _| window.try_find("note-end").is_some());
    let blocks = kb_app::markdown::parse(&body(&app, "Sync engine design"));
    let index = blocks
        .iter()
        .position(|b| matches!(b, kb_app::markdown::Block::Paragraph(spans) if kb_app::markdown::plain(spans).starts_with("Each vault")))
        .unwrap();
    app.act(cx, |window, cx| {
        window.click(SharedString::from(format!("block-{index}")), cx)
    });
    app.until(cx, "the block's field", |window, _| {
        window.try_find("block-editor").is_some()
    });
    // Typed and not saved yet: compacting keeps it.
    app.act(cx, |window, cx| {
        window.press(select_all_key(), cx);
        window.input("Freshly typed words, never saved.", cx);
        window.press(select_all_key(), cx);
        window.press(&primary("shift-k"), cx);
    });
    app.until_file(cx, "Sync engine design", "|Freshly typed words, never saved.}}");
    app.until(cx, "the field to close", |window, _| {
        window.try_find("block-editor").is_none()
    });
    let after = body(&app, "Sync engine design");
    assert!(!after.contains("Each vault"), "{after}");
    let pill = kb_core::compact::pills(&after).remove(0);
    // The whole block went, so the pill has its line to itself.
    assert!(after.contains(&format!("\n\n{{{{compacted:{}|", pill.id)), "{after}");
    assert!(after[pill.span.end..].starts_with("\n"), "{after}");
    let (_, kept) = app.vault().expand("Sync engine design", &pill.id).unwrap();
    assert_eq!(kept, "Freshly typed words, never saved.\n");
    app.until(cx, "the pill drawn", |window, _| {
        window.try_find(format!("pill-{}", pill.id)).is_some()
    });
}

#[gpui_kit::test]
fn the_palette_compacts_lines_selected_in_the_source(cx: &mut TestAppContext) {
    let app = open(cx);
    open_source(&app, cx);
    // Nothing selected says so, and compacts nothing.
    app.act(cx, |window, cx| window.press(&primary("shift-k"), cx));
    app.until(cx, "the hint", |window, _| {
        window
            .try_find("error")
            .is_some_and(|e| e.label() == Some("Select the text to compact first."))
    });
    // The last line, the way a person selects it: to the end, then up.
    let end = if cfg!(target_os = "macos") {
        "cmd-down"
    } else {
        "ctrl-end"
    };
    app.act(cx, |window, cx| {
        window.press(end, cx);
        window.press("shift-up", cx);
    });
    app.act(cx, |window, cx| window.press(palette_key(), cx));
    app.act(cx, |window, cx| window.input(">compact selection", cx));
    app.until(cx, "the command", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .and_then(|r| r.label().map(|l| l.starts_with("Compact selection")))
            .unwrap_or(false)
    });
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until_file(cx, "Sync engine design", "|blocked by:: Conflict resolution spike}}");
    let after = body(&app, "Sync engine design");
    let pill = kb_core::compact::pills(&after).remove(0);
    assert!(after[..pill.span.start].ends_with('\n'), "{after}");
    assert_eq!(&after[pill.span.end..], "\n");
    assert!(!after.contains("- blocked by:: [[Conflict"), "{after}");
    // The source shows the pill too.
    app.until(cx, "the pill in the source", |_, cx| {
        app.workspace
            .read(cx)
            .source_text(cx)
            .is_some_and(|t| t.contains("|blocked by:: Conflict resolution spike}}"))
    });
}

/// The line-number cell of `line` on one side of the review's diff.
fn gutter(window: &Window, side: &str, line: usize) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
    let wanted = format!("Select {side} line {line}");
    (0..200usize)
        .flat_map(|ix| window.find_all(("line", ix)))
        .find(|e| e.label() == Some(wanted.as_str()))
        .map(|e| e.bounds())
}

/// Opens the spike's attached patch on the review screen.
fn review_patch(cx: &mut TestAppContext) -> Harness {
    let app = open(cx);
    open_spike(&app, cx);
    app.act(cx, |window, cx| window.click("review-frontmatter-merge.diff", cx));
    app.until(cx, "the review", |window, _| {
        window.try_find("review-code").is_some() && gutter(window, "Modified", 43).is_some()
    });
    app
}

#[gpui_kit::test]
fn a_comment_starts_on_lines_selected_in_a_diff(cx: &mut TestAppContext) {
    let app = review_patch(cx);
    app.act(cx, |window, _| {
        assert_eq!(label(window, "review-title").as_deref(), Some("frontmatter-merge.diff"));
        // The comments panel opens with the review, empty for this file.
        assert!(window.try_find("comments-open").is_some());
    });
    // Drag down the new side's line numbers, from 42 to 44.
    let (from, to) = app.act(cx, |window, _| {
        let from = gutter(window, "Modified", 42).unwrap();
        let to = gutter(window, "Modified", 44).unwrap();
        (from.center(), to.center())
    });
    app.act(cx, |window, cx| window.drag(from, to, cx));
    // The button at the selection's end starts the comment.
    let add = app.act(cx, |window, _| {
        (0..200usize)
            .flat_map(|ix| window.find_all(("add-annotation", ix)))
            .filter(|e| e.label() == Some("Add annotation to line 44"))
            .min_by_key(|e| f32::from((e.bounds().center().y - to.y).abs()) as i64)
            .map(|e| e.bounds().center())
            .expect("the add button")
    });
    app.act(cx, |window, cx| window.drag(add, add, cx));
    app.until(cx, "the new comment", |window, _| {
        window.try_find("comment-input").is_some()
    });
    let quote = app.act(cx, |window, _| label(window, "new-comment").unwrap());
    assert!(quote.starts_with("        let v = match"), "{quote}");
    assert_eq!(quote.lines().count(), 3, "{quote}");
    app.act(cx, |window, cx| {
        window.input("Does this keep the order of the list?", cx);
        window.press("enter", cx);
    });
    let title = "Conflict resolution spike";
    app.until(cx, "the thread to be saved", |_, _| {
        threads(&app, title).iter().any(|t| t.code.is_some())
    });
    let thread = threads(&app, title).into_iter().find(|t| t.code.is_some()).unwrap();
    let code = thread.code.clone().unwrap();
    assert_eq!(code.path, "src/merge.rs");
    assert_eq!(code.side, kb_core::Side::New);
    assert_eq!((code.start, code.end), (42, 44));
    assert_eq!(code.attachment.as_deref(), Some("frontmatter-merge.diff"));
    assert!(thread.quote.contains("let v = match"), "{}", thread.quote);
    assert_eq!(thread.comments[0].body, "Does this keep the order of the list?");
    // It shows in the panel, and under the line it's on.
    app.until(cx, "its card and the inline thread", |window, _| {
        window
            .try_find(SharedString::from(format!("thread-{}", thread.id)))
            .is_some()
            && window
                .try_find(SharedString::from(format!("inline-thread-{}", thread.id)))
                .is_some()
            && window.try_find("comment-input").is_none()
    });
    // Resolving it inline takes it off the diff.
    app.act(cx, |window, cx| {
        window.click(format!("inline-resolve-{}", thread.id), cx)
    });
    app.until(cx, "the thread to be resolved", |window, _| {
        window
            .try_find(SharedString::from(format!("inline-thread-{}", thread.id)))
            .is_none()
    });
    assert_eq!(
        threads(&app, title)
            .into_iter()
            .find(|t| t.id == thread.id)
            .unwrap()
            .state,
        kb_core::ThreadState::Resolved
    );
    // Back to the note: the code thread isn't marked in its text.
    app.act(cx, |window, cx| window.click("review-back", cx));
    app.until_open(cx, title);
}

#[gpui_kit::test]
fn a_pull_request_reads_as_a_diff_from_the_cache(cx: &mut TestAppContext) {
    let app = open(cx);
    open_spike(&app, cx);
    app.act(cx, |window, cx| window.click("attachment-3", cx));
    app.until(cx, "the review button", |window, _| {
        window.try_find("review-attachment-3").is_some()
    });
    app.act(cx, |window, cx| window.click("review-attachment-3", cx));
    app.until(cx, "the pull request's diff", |window, _| {
        gutter(window, "Modified", 21).is_some()
    });
    app.act(cx, |window, _| {
        assert_eq!(
            label(window, "review-title").as_deref(),
            Some("uhvesta/knowledge-base #142")
        );
        assert!(window.try_find("review-open").is_some());
        assert!(window.try_find("review-refresh").is_some());
    });
    // Side by side, the old side's lines can be picked too.
    app.act(cx, |window, cx| window.click("review-split", cx));
    app.until(cx, "the split view", |window, _| {
        window
            .try_find("review-split")
            .is_some_and(|b| b.selected() == Some(true))
    });
}

/// The task in source preview whose line has these words.
fn task_with(window: &Window, words: &str) -> SharedString {
    (0..200)
        .map(|line| SharedString::from(format!("task-{line}")))
        .find(|id| {
            window
                .try_find(id.clone())
                .and_then(|t| t.label().map(|l| l.contains(words)))
                .unwrap_or(false)
        })
        .unwrap_or_else(|| panic!("a task with {words:?}"))
}

/// How many states the open note's edit tree holds, and which it's at.
fn edit_tree(app: &Harness, cx: &mut TestAppContext) -> Option<(usize, usize)> {
    app.workspace.read_with(cx, |w, _| {
        w.read(|s| {
            let id = s.open_detail()?.view.note.id.clone();
            s.edits.get(&id).map(|t| (t.nodes.len(), t.current))
        })
    })
}

#[gpui_kit::test]
fn undoing_an_edit_then_editing_again_starts_a_branch(cx: &mut TestAppContext) {
    let app = open(cx);
    let title = "Sync engine design";
    app.act(cx, |window, cx| window.click("view-preview", cx));
    app.until(cx, "source preview", |window, _| window.try_find("note-end").is_some());
    let tick = |app: &Harness, cx: &mut TestAppContext, words: &str, has: &str, states: usize| {
        app.act(cx, |window, cx| {
            let task = task_with(window, words);
            window.click(task, cx)
        });
        app.until_file(cx, title, has);
        app.until(cx, "the edit in the tree", |_, _| true);
        let what = format!("{states} states in the tree");
        let deadline = Instant::now() + Duration::from_secs(10);
        while edit_tree(app, cx).map(|t| t.0) != Some(states) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    tick(&app, cx, "push interval", "- [x] Decide the push interval", 2);
    tick(&app, cx, "Merge frontmatter", "- [x] Merge frontmatter", 3);
    // Undo steps back to the first edit, as a new version of the note.
    app.act(cx, |window, cx| window.press(&primary("z"), cx));
    app.until_file(cx, title, "- [ ] Merge frontmatter");
    assert!(app.file(title).contains("- [x] Decide the push interval"));
    assert_eq!(edit_tree(&app, cx), Some((3, 1)));
    let log = app.vault().log(None, 1).unwrap();
    assert!(!log[0].summary.starts_with("undo:"), "{}", log[0].summary);
    // A new edit from there is a branch; the undone edit stays in the tree.
    tick(&app, cx, "gitoxide", "- [ ] Pick gitoxide", 4);
    assert!(app.file(title).contains("- [ ] Merge frontmatter"));

    // The history shows the tree, newest first, at the newest edit.
    app.act(cx, |window, cx| window.click("open-history", cx));
    app.until(cx, "the edits", |window, _| window.try_find(("edit", 3usize)).is_some());
    app.act(cx, |window, _| {
        let rows: Vec<_> = (0..4usize).map(|n| window.find(("edit", n))).collect();
        assert_eq!(rows[3].selected(), Some(true));
        assert_eq!(rows[0].label(), Some("Opened"));
        assert_eq!(rows[2].label(), Some("Ticked a task"));
        assert!(rows[3].bounds().top() < rows[2].bounds().top(), "newest first");
        assert!(
            rows[2].bounds().left() == rows[3].bounds().left(),
            "rows line up whatever their lane"
        );
    });
    // Clicking the undone edit goes back to it: both first ticks, and the
    // gitoxide task as it was.
    app.act(cx, |window, cx| window.click(("edit", 2usize), cx));
    app.until_file(cx, title, "- [x] Merge frontmatter");
    let file = app.file(title);
    assert!(file.contains("- [x] Pick gitoxide"), "{file}");
    assert!(file.contains("- [x] Decide the push interval"), "{file}");
    app.until(cx, "the clicked edit to be current", |window, _| {
        window.find(("edit", 2usize)).selected() == Some(true)
    });
    assert_eq!(edit_tree(&app, cx), Some((4, 2)));
    // Undo goes to its parent, and redo follows the branch last visited.
    app.act(cx, |window, cx| window.press(&primary("z"), cx));
    app.until_file(cx, title, "- [ ] Merge frontmatter");
    assert!(app.file(title).contains("- [x] Pick gitoxide"));
    app.act(cx, |window, cx| window.press(&primary("shift-z"), cx));
    app.until_file(cx, title, "- [x] Merge frontmatter");
    assert!(app.file(title).contains("- [x] Pick gitoxide"));
    assert_eq!(edit_tree(&app, cx), Some((4, 2)));
    // Every step was saved as a version, so the git history has them all.
    let vault = app.vault();
    let note = vault.resolve(title).unwrap();
    let versions = vault.log(Some(&note), 50).unwrap().len();
    assert!(versions >= 8, "{versions}");
}

#[gpui_kit::test]
fn a_change_from_outside_stops_the_keys_walking_the_edits(cx: &mut TestAppContext) {
    let app = open(cx);
    let title = "Sync engine design";
    app.act(cx, |window, cx| window.click("view-preview", cx));
    app.until(cx, "source preview", |window, _| window.try_find("note-end").is_some());
    app.act(cx, |window, cx| {
        let task = task_with(window, "push interval");
        window.click(task, cx)
    });
    app.until_file(cx, title, "- [x] Decide the push interval");
    app.until(cx, "the edit", |_, _| true);
    let deadline = Instant::now() + Duration::from_secs(10);
    while edit_tree(&app, cx).map(|t| t.0) != Some(2) {
        assert!(Instant::now() < deadline, "timed out waiting for the edit");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    // The status menu changes the note outside the editor: the keys undo
    // the vault's changes again, the status first.
    app.act(cx, |window, cx| window.click("status-button", cx));
    app.act(cx, |window, cx| window.click("set-blocked", cx));
    app.until_file(cx, title, "status: blocked");
    let deadline = Instant::now() + Duration::from_secs(10);
    while edit_tree(&app, cx).map(|t| t.0) != Some(3) {
        assert!(Instant::now() < deadline, "timed out waiting for the outside change");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    app.act(cx, |window, cx| window.press(&primary("z"), cx));
    app.until_file(cx, title, "status: active");
    assert!(app.file(title).contains("- [x] Decide the push interval"));
    // The file lands before its commit.
    app.until(cx, "the undo's commit", |_, _| {
        app.vault().log(None, 1).unwrap()[0].summary.starts_with("undo:")
    });
}

#[gpui_kit::test]
fn going_back_to_an_edit_shows_in_the_source(cx: &mut TestAppContext) {
    let app = open(cx);
    let title = "Sync engine design";
    let before = app.file(title);
    open_source(&app, cx);
    let after = before.replace("## Commit flow", "## How commits happen");
    app.act(cx, |window, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(after.clone()));
        window.press(select_all_key(), cx);
        window.press(paste_key(), cx);
        window.press(save_key(), cx);
    });
    app.until_file(cx, title, "## How commits happen");
    let deadline = Instant::now() + Duration::from_secs(10);
    while edit_tree(&app, cx).map(|t| t.0) != Some(2) {
        assert!(Instant::now() < deadline, "timed out waiting for the edit");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    app.act(cx, |window, cx| window.click("open-history", cx));
    app.until(cx, "the edits", |window, _| window.try_find(("edit", 1usize)).is_some());
    assert_eq!(
        app.act(cx, |window, _| window
            .find(("edit", 1usize))
            .label()
            .map(str::to_string))
            .as_deref(),
        Some("Edited the source")
    );
    app.act(cx, |window, cx| window.click(("edit", 0usize), cx));
    app.until_file(cx, title, "## Commit flow");
    // The source shows the note as it was, and the edit is still there to
    // go forward to.
    open_source(&app, cx);
    app.until(cx, "the source as it was", |_, cx| {
        app.workspace
            .read(cx)
            .source_text(cx)
            .is_some_and(|t| t.contains("## Commit flow"))
    });
    assert_eq!(edit_tree(&app, cx), Some((2, 0)));
}

#[gpui_kit::test]
fn the_outline_shows_the_tree_with_progress_and_adds_items_in_place(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.click("scope-all", cx));
    app.act(cx, |window, cx| window.click("layout-outline", cx));
    let row = |title: &str| SharedString::from(format!("item-{}", app.id(title)));
    let (kba, sync, comments) = (
        app.id("Knowledge base app"),
        app.id("Sync engine design"),
        app.id("Inline comments"),
    );
    app.until(cx, "the outline", |window, _| {
        window.try_find(row("Sync engine design")).is_some()
    });
    let progress = |window: &Window| {
        window
            .find(format!("item-progress-{kba}"))
            .label()
            .map(str::to_string)
            .unwrap()
    };
    let before = app.act(cx, |window, _| {
        // A child sits further in than its parent.
        let parent = window.find(row("Knowledge base app")).bounds();
        let child = window.find(row("Sync engine design")).bounds();
        assert!(child.top() > parent.top());
        progress(window)
    });

    // Folding takes the items under it away, and says how many there are.
    app.act(cx, |window, cx| window.click(format!("item-toggle-{kba}"), cx));
    app.until(cx, "the fold", |window, _| {
        window.try_find(row("Sync engine design")).is_none()
    });
    app.act(cx, |window, cx| window.click(format!("item-toggle-{kba}"), cx));
    app.until(cx, "the unfold", |window, _| {
        window.try_find(row("Sync engine design")).is_some()
    });

    // The circle ticks an item done, and its parent's progress moves.
    app.act(cx, |window, cx| window.click(format!("item-done-{comments}"), cx));
    app.until(cx, "the status", |_, _| {
        app.vault().resolve("Inline comments").unwrap().summary.status == kb_core::Status::Done
    });
    app.until(cx, "the progress", |window, _| progress(window) != before);

    // The plus on a row opens a field under it; Enter adds and keeps it
    // open for the next.
    app.act(cx, |window, cx| window.hover(row("Sync engine design"), cx));
    app.act(cx, |window, cx| window.click(format!("item-add-{sync}"), cx));
    app.until(cx, "the field", |window, _| window.try_find("item-input").is_some());
    app.act(cx, |window, cx| {
        window.input("Write the outline tests", cx);
        window.press("enter", cx);
    });
    app.until(cx, "the new item", |_, _| {
        let vault = app.vault();
        let Ok(new) = vault.resolve("Write the outline tests") else {
            return false;
        };
        vault.graph().unwrap().parents.get(&new.summary.id) == Some(&sync)
    });
    app.until(cx, "its row", |window, _| {
        window.try_find(row("Write the outline tests")).is_some()
    });
    app.act(cx, |window, _| {
        assert!(window.try_find("item-input").is_some());
        let parent = window.find(row("Sync engine design")).bounds();
        let child = window.find(row("Write the outline tests")).bounds();
        assert!(child.left() >= parent.left() && child.top() > parent.top());
    });
    // The outline stays what the board shows next time.
    app.until(cx, "the layout", |_, cx| {
        app.workspace.read(cx).read(|s| s.layout().outline)
    });
}

#[gpui_kit::test]
fn a_note_that_cant_be_read_is_named_above_the_tree(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, _| assert!(window.try_find("unreadable").is_none()));
    let bad = app.root().join("standup.md");
    std::fs::write(&bad, "---\ntitle: Standup: notes for Tuesday\n---\nhi\n").unwrap();
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(kb_app::model::Action::VaultChanged, cx)
    });
    // The other notes stay in the tree.
    app.until(cx, "the file to be named", |window, _| {
        window.try_find("note-title").is_some()
            && window
                .try_find("unreadable")
                .and_then(|u| u.label().map(|l| l == "1 note can't be read: standup.md"))
                .unwrap_or(false)
    });
    let id = app.id("Read the Logseq DB post");
    app.act(cx, |window, _| {
        assert!(window.try_find(SharedString::from(format!("note-{id}"))).is_some())
    });
    std::fs::write(&bad, "---\ntitle: \"Standup: notes for Tuesday\"\n---\nhi\n").unwrap();
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(kb_app::model::Action::VaultChanged, cx)
    });
    app.until(cx, "the mark to go", |window, _| {
        window.try_find("unreadable").is_none()
    });
}
