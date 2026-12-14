//! Typing stays quick in a big vault. Over thousands of notes, a key in the
//! palette draws the palette alone, and a key in the note's source or a
//! field leaves the sidebar, which lists every note, as it was drawn. Each
//! key is timed too, against a budget far above what it takes, so only a
//! key that has started doing work for every note fails it.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Keystroke, TestAppContext, Window, WindowHandle, px, size};
use kb_app::local::LocalBackend;
use kb_app::ui::{self, Workspace};
use kb_core::Actor;

const NOTES: usize = 3000;

/// Writes `NOTES` more notes beside the fixture's, in a few folders, with
/// parents and links, as files the way an editor or git pull would leave
/// them.
fn grow(root: &Path) {
    let words = [
        "sync", "graph", "parser", "notes", "design", "review", "bench", "cache", "layout", "search",
    ];
    for folder in 0..10 {
        std::fs::create_dir_all(root.join(format!("bulk/{folder}"))).unwrap();
    }
    for n in 0..NOTES {
        let title = format!("{} {} {n}", words[n % 10], words[(n / 10) % 10]);
        let parent = if n % 50 == 0 {
            String::new()
        } else {
            format!(
                "parent: \"[[{} {} {}]]\"\n",
                words[(n / 50 * 50) % 10],
                words[(n / 50 * 50 / 10) % 10],
                n / 50 * 50
            )
        };
        let body = format!(
            "# {title}\n\nSee [[{} {} {}]] and the notes before it. {}\n\n- [ ] A task\n- [x] Another\n",
            words[(n + 1) % 10],
            words[((n + 1) / 10) % 10],
            (n + 1) % NOTES,
            "Some words about the work, to search through. ".repeat(20)
        );
        let file = format!(
            "---\nid: BULK{n:06}\ntitle: {title}\nstatus: active\ntags: [bulk, t{}]\n{parent}---\n\n{body}",
            n % 7
        );
        std::fs::write(root.join(format!("bulk/{}/note-{n}.md", n % 10)), file).unwrap();
    }
}

/// The draw counts are the whole process's, so the tests here run one at
/// a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// A key's frame, debug build and a busy machine included, is well under
/// this; a key that reads or lists every note takes many times it.
const BUDGET: Duration = Duration::from_millis(150);

struct App {
    _dir: tempfile::TempDir,
    window: WindowHandle<gpui_kit::base::Root>,
    _runtime: tokio::runtime::Runtime,
}

impl App {
    fn until(&self, cx: &mut TestAppContext, what: &str, mut ready: impl FnMut(&mut Window) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            cx.run_until_parked();
            let done = cx
                .update_window(self.window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    ready(window)
                })
                .unwrap();
            if done {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
            cx.executor().advance_clock(Duration::from_millis(10));
        }
    }

    /// Types `text` a key at a time, each key followed by the frame it
    /// draws, and gives each key's time. The frames are drawn as the app
    /// draws them, keeping what didn't change; the test helpers' frames
    /// draw everything again.
    fn type_keys(&self, cx: &mut TestAppContext, text: &str) -> Vec<Duration> {
        text.chars()
            .map(|c| {
                let start = Instant::now();
                cx.update_window(self.window.into(), |_, window, cx| {
                    let text = c.to_string();
                    let mut key = Keystroke::parse_with_os(&text, cx.platform_info().os).expect("a character is a key");
                    key.key_char = Some(c.to_string());
                    window.dispatch_keystroke(key, cx);
                    window.draw(cx).clear(cx);
                })
                .unwrap();
                start.elapsed()
            })
            .collect()
    }

    /// Lets what the last step started finish, and draws it.
    fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(200));
            std::thread::sleep(Duration::from_millis(20));
        }
        cx.run_until_parked();
        self.idle_frame(cx);
    }

    /// Draws a frame the way the app does, with nothing new to show.
    fn idle_frame(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    }

    fn act(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut gpui_kit::App)) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            act(window, cx)
        })
        .unwrap();
    }
}

fn open(cx: &mut TestAppContext) -> App {
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        ui::bind_keys(cx);
    });
    let dir = tempfile::tempdir().unwrap();
    kb_app::fixture::fill(dir.path());
    grow(dir.path());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let backend = Arc::new(LocalBackend::new(dir.path().to_path_buf(), Actor::Human("jeff".into())));
    let handle = runtime.handle().clone();
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let workspace = cx.new(|cx| Workspace::new(backend, kb_app::spawn_on(&handle), window, cx));
        gpui_kit::base::Root::new(cx.new(|cx| ui::Shell::new(workspace, cx)), window, cx)
    });
    let app = App {
        _dir: dir,
        window,
        _runtime: runtime,
    };
    // Reading thousands of notes once each is quick; reading them all again
    // for each note, as the library once did, took minutes.
    app.until(cx, "the library to load", |window| {
        window.try_find("note-title").is_some()
    });
    app
}

/// The middle key's time, printed with the slowest.
fn median(what: &str, keys: &[Duration]) -> Duration {
    let mut sorted = keys.to_vec();
    sorted.sort();
    let median = sorted[sorted.len() / 2];
    eprintln!(
        "{what}: median {median:?}, slowest {:?}, over {} keys",
        sorted.last().unwrap(),
        keys.len()
    );
    median
}

fn primary(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("cmd-{key}")
    } else {
        format!("ctrl-{key}")
    }
}

#[gpui_kit::test]
fn typing_in_the_palette_draws_the_palette_alone(cx: &mut TestAppContext) {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let app = open(cx);
    app.act(cx, |window, cx| window.press(&primary("k"), cx));
    app.until(cx, "the palette", |window| window.try_find("palette").is_some());
    app.settle(cx);
    let (workspace, sidebar) = (ui::workspace_draws(), ui::sidebar_draws());
    let keys = app.type_keys(cx, "sync engine design");
    assert_eq!(
        ui::workspace_draws() - workspace,
        0,
        "a key in the palette drew the whole window"
    );
    assert_eq!(
        ui::sidebar_draws() - sidebar,
        0,
        "a key in the palette drew the sidebar"
    );
    assert!(median("palette", &keys) < BUDGET);
    // The search after the last key finds the note.
    app.until(cx, "the note in the palette", |window| {
        window
            .try_find(("palette-row", 0usize))
            .is_some_and(|r| r.label() == Some("Sync engine design"))
    });
}

#[gpui_kit::test]
fn typing_in_the_source_leaves_the_sidebar_alone(cx: &mut TestAppContext) {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let app = open(cx);
    app.act(cx, |window, cx| window.press(&primary("e"), cx));
    app.until(cx, "the source", |window| window.try_find("source").is_some());
    app.settle(cx);
    let sidebar = ui::sidebar_draws();
    let keys = app.type_keys(cx, "a few more words");
    assert_eq!(ui::sidebar_draws() - sidebar, 0, "a key in the source drew the sidebar");
    assert!(median("source", &keys) < BUDGET);
}

#[gpui_kit::test]
fn typing_a_tag_leaves_the_sidebar_alone(cx: &mut TestAppContext) {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let app = open(cx);
    app.act(cx, |window, cx| window.click("add-tag", cx));
    app.until(cx, "the tag field", |window| window.try_find("tag-input").is_some());
    // The field's first key draws the window once as it takes the keys
    // over; the keys after it are what typing costs.
    app.type_keys(cx, "p");
    app.settle(cx);
    let sidebar = ui::sidebar_draws();
    let keys = app.type_keys(cx, "erformance");
    assert_eq!(
        ui::sidebar_draws() - sidebar,
        0,
        "a key in the tag field drew the sidebar"
    );
    assert!(median("tag", &keys) < BUDGET);
}

#[gpui_kit::test]
fn a_still_window_draws_nothing_again(cx: &mut TestAppContext) {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let app = open(cx);
    for (what, key) in [("note", None), ("source", Some("e")), ("palette", Some("k"))] {
        if let Some(key) = key {
            app.act(cx, |window, cx| window.press(&primary(key), cx));
            app.until(cx, what, |window| window.try_find(what).is_some());
        }
        app.settle(cx);
        let (workspace, sidebar) = (ui::workspace_draws(), ui::sidebar_draws());
        for _ in 0..5 {
            app.idle_frame(cx);
        }
        assert_eq!(
            ui::workspace_draws() - workspace,
            0,
            "the {what} drew the window again on its own"
        );
        assert_eq!(
            ui::sidebar_draws() - sidebar,
            0,
            "the {what} drew the sidebar again on its own"
        );
    }
}

#[gpui_kit::test]
fn typing_in_the_sidebars_filter_keeps_up(cx: &mut TestAppContext) {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let app = open(cx);
    app.act(cx, |window, cx| window.click("filter-input", cx));
    app.settle(cx);
    let keys = app.type_keys(cx, "engine design");
    assert!(median("filter", &keys) < BUDGET);
    app.until(cx, "the matching notes", |window| {
        window.try_find("no-matches").is_none()
    });
}
