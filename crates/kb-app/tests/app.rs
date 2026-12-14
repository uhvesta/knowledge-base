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
        ui::bind_keys(cx);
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
        let workspace = cx.new(|cx| Workspace::new(backend, &handle, window, cx));
        content = Some(workspace.clone());
        gpui_kit::base::Root::new(workspace, window, cx)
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
        let title = window.find("title").bounds();
        let at = point(title.right() + px(40.), title.center().y);
        window.drag(at, at + point(px(30.), px(10.)), cx);
    });
}

#[gpui_kit::test]
fn the_palettes_arrow_keys_move_the_selection(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.press(palette_key(), cx));
    app.act(cx, |window, cx| window.input("sync", cx));
    app.until(cx, "two results", |window, _| {
        window.try_find(("palette-row", 1usize)).is_some()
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
        Status::Inbox
    );
}

#[gpui_kit::test]
fn the_board_moves_a_card_to_another_status(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.click("scope-all", cx));
    app.until(cx, "the board", |window, _| window.try_find("board").is_some());
    let id = app.id("Read the Logseq DB post");
    let card = SharedString::from(format!("card-{id}"));
    app.until(cx, "the card in Inbox", |window, _| {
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
fn the_table_lists_the_same_notes(cx: &mut TestAppContext) {
    let app = open(cx);
    app.act(cx, |window, cx| window.click("scope-all", cx));
    app.act(cx, |window, cx| window.click("layout-table", cx));
    let id = app.id("Git primer");
    app.until(cx, "the table", |window, _| {
        window.try_find(SharedString::from(format!("row-{id}"))).is_some()
    });
    app.act(cx, |window, cx| {
        window.click(SharedString::from(format!("row-{id}")), cx)
    });
    app.until_open(cx, "Git primer");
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
    app.until_file(cx, "Sync engine design", "status: inbox");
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
