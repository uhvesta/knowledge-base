//! Selecting text with the pointer on the review screens, and copying
//! it, as on GitHub's pages: descriptions, comments, titles and the lines
//! of a diff, in Unified and in Split.

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::base::TextSelection;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, HeadlessAppContext, Pixels, Point, Window, point, px, size,
};
use rb_app::api::Api;
use rb_app::fixture::{Fake, FakeShell};
use rb_app::model::{Action, Editor, Route, State};
use rb_app::ui::{self, Workbench};

fn out_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots")
}

struct Screen<'a> {
    cx: &'a mut HeadlessAppContext,
    window: AnyWindowHandle,
    workbench: Entity<Workbench>,
}

impl Screen<'_> {
    #[track_caller]
    fn until(&mut self, what: &str, mut ready: impl FnMut(&mut Window, &mut App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.cx.run_until_parked();
            let done = self
                .cx
                .update_window(self.window, |_, window, cx| {
                    window.render_frame(cx);
                    ready(window, cx)
                })
                .unwrap();
            if done {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
            self.cx.advance_clock(Duration::from_millis(10));
        }
    }

    fn act(&mut self, act: impl FnOnce(&mut Window, &mut App)) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                act(window, cx);
            })
            .unwrap();
    }

    fn send(&mut self, action: Action) {
        let workbench = self.workbench.clone();
        self.cx.update(|cx| workbench.update(cx, |w, cx| w.send(action, cx)));
    }

    fn state<T>(&mut self, read: impl FnOnce(&State) -> T) -> T {
        let workbench = self.workbench.clone();
        self.cx.update(|cx| workbench.read(cx).read(read))
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
            self.cx
                .update_window(self.window, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
    }
}

impl Screen<'_> {
    /// Drags from one place to another in the window, then says what's
    /// selected.
    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) -> String {
        self.act(|window, cx| window.drag(from, to, cx));
        self.settle();
        let mut text = String::new();
        self.act(|window, cx| text = TextSelection::selected_text(window, cx));
        text
    }

    /// Where an element is: by its id, inside `scope` when the id alone is
    /// in more than one place.
    fn bounds(&mut self, scope: Option<&str>, id: &str) -> gpui_kit::Bounds<Pixels> {
        let mut b = None;
        let id = gpui_kit::SharedString::from(id.to_string());
        let scope = scope.map(|s| gpui_kit::SharedString::from(s.to_string()));
        self.act(|window, _| {
            b = Some(match scope {
                Some(scope) => window.within(scope).find(id).bounds(),
                None => window.find(id).bounds(),
            })
        });
        b.unwrap()
    }
}

fn pin_fonts() {
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kb-app/fonts");
    let output = out_dir();
    std::fs::create_dir_all(&output).unwrap();
    let config = output.join("rb-fonts.conf");
    std::fs::write(
        &config,
        format!(
            "<?xml version=\"1.0\"?>\n<fontconfig>\n  <dir>{}</dir>\n  \
             <alias><family>sans-serif</family><prefer><family>Inter</family></prefer></alias>\n  \
             <alias><family>monospace</family><prefer><family>DejaVu Sans Mono</family></prefer></alias>\n\
             </fontconfig>\n",
            fonts.display()
        ),
    )
    .unwrap();
    // SAFETY: set before the app or any thread that reads the environment
    // starts; this test is the only one in its binary.
    unsafe { std::env::set_var("FONTCONFIG_FILE", &config) };
}

#[test]
fn selecting_and_copying_text() {
    pin_fonts();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(kb_app::assets::Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        kb_app::fonts::register(cx);
        ui::init(true, cx);
    });
    let handle = runtime.handle().clone();
    let mut opened = None;
    let window: AnyWindowHandle = cx
        .open_window(size(px(1280.), px(800.)), |window, cx| {
            let editor = Editor::new(Api::new(Fake::new()));
            let workbench =
                cx.new(|cx| Workbench::new(editor, State::new(true), kb_app::spawn_on(&handle), window, cx));
            workbench.update(cx, |w, _| w.use_shell(Arc::new(FakeShell::default())));
            opened = Some(workbench.clone());
            cx.new(|cx| gpui_kit::base::Root::new(workbench, window, cx))
        })
        .expect("open an offscreen window")
        .into();
    let mut screen = Screen {
        cx: &mut cx,
        window,
        workbench: opened.unwrap(),
    };
    let _ = out_dir();

    // A pull request's description, across its paragraphs and list.
    screen.send(Action::Navigate(Route::parse("/acme/sync/pull/7", "")));
    screen.until("the description", |window, _| window.try_find("description").is_some());
    screen.settle();
    let d = screen.bounds(Some("description"), "body");
    let text = screen.drag(
        point(d.left() + px(1.), d.top() + px(4.)),
        point(d.right() - px(2.), d.bottom() - px(4.)),
    );
    assert!(text.starts_with("Copies over a flaky network drive"), "{text:?}");
    assert!(text.contains("adds retry"), "{text:?}");
    assert!(text.contains("removes the old module nobody calls"), "{text:?}");
    assert!(
        !text.contains("Should this back off"),
        "it stops at the description: {text:?}"
    );

    // Copy puts it on the clipboard.
    screen.act(|window, cx| window.press("ctrl-c", cx));
    let copied = screen.cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some(text.trim()));

    // A double click takes a word, a triple click its paragraph.
    let word = point(d.left() + px(20.), d.top() + px(10.));
    screen.act(|window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::MouseDown(gpui_kit::MouseDownEvent {
                button: gpui_kit::MouseButton::Left,
                position: word,
                modifiers: Default::default(),
                click_count: 2,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            gpui_kit::PlatformInput::MouseUp(gpui_kit::MouseUpEvent {
                button: gpui_kit::MouseButton::Left,
                position: word,
                modifiers: Default::default(),
                click_count: 2,
            }),
            cx,
        );
    });
    screen.settle();
    let mut picked = String::new();
    screen.act(|window, cx| picked = TextSelection::selected_text(window, cx));
    assert_eq!(picked, "Copies", "a double click takes the word");

    // The title, and the branch names under it.
    let t = screen.bounds(None, "pull-title");
    let text = screen.drag(
        point(t.left() + px(1.), t.center().y),
        point(t.right() - px(1.), t.center().y),
    );
    assert!(text.starts_with("Retry failed copies #7"), "{text:?}");

    // Files changed: a drag down the lines copies the code alone, without
    // the numbers or the + and -, and starts no comment.
    screen.send(Action::Navigate(Route::parse("/acme/sync/pull/7/files", "")));
    screen.until("the files", |window, _| {
        window.try_find("file-tree-src/sync.rs").is_some()
    });
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(2) {
        screen.settle();
    }
    screen.act(|window, cx| window.click("file-tree-src/sync.rs", cx));
    screen.until("the diff", |window, _| {
        window.try_find("line-src/sync.rs-head-9").is_some()
    });
    screen.settle();
    let from = screen.bounds(None, "line-src/sync.rs-head-5");
    let to = screen.bounds(None, "line-src/sync.rs-head-9");
    let text = screen.drag(
        point(from.left() + px(124.), from.center().y),
        point(to.right() - px(4.), to.center().y),
    );
    assert!(text.starts_with("/// Copies what changed, trying"), "{text:?}");
    assert!(text.contains("pub fn sync(from: &str"), "{text:?}");
    assert!(
        text.contains("retry(3, Duration::from_millis(200), || copy(&change, to))?;"),
        "{text:?}"
    );
    assert!(
        !text.contains('+') && !text.contains(" 9 "),
        "no markers or numbers: {text:?}"
    );
    // The removed line and the hunk note between them come too, as on
    // GitHub, a line each.
    assert!(text.contains("\n        copy(&change, to)?;\n"), "{text:?}");
    assert!(
        text.contains("\nWhat: A failed copy no longer ends the sync"),
        "{text:?}"
    );
    assert!(text.contains("\n        copy(&change, to)?;\n"), "{text:?}");
    assert!(screen.state(|s| s.composer.is_none()), "a drag starts no comment");

    // An empty line keeps its place when copied.
    let from = screen.bounds(None, "line-src/sync.rs-head-3");
    let to = screen.bounds(None, "line-src/sync.rs-head-5");
    screen.drag(
        point(from.left() + px(124.), from.center().y),
        point(to.right() - px(4.), to.center().y),
    );
    screen.act(|window, cx| window.press("ctrl-c", cx));
    let copied = screen.cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(
        copied.as_deref(),
        Some("use crate::retry::retry;\n\n/// Copies what changed, trying each copy again when it fails.")
    );

    // Split: a drag down the old side stays on it.
    screen.act(|window, cx| window.click("sticky-diff-split", cx));
    screen.settle();
    let from = screen.bounds(None, "line-src/sync.rs-base-3");
    let to = screen.bounds(None, "line-src/sync.rs-base-7");
    let text = screen.drag(
        point(from.left() + px(72.), from.center().y),
        point(to.right() - px(4.), to.top() + px(10.)),
    );
    assert!(text.starts_with("/// Copies what changed."), "{text:?}");
    assert!(text.trim_end().ends_with("copy(&change, to)?;"), "{text:?}");
    assert!(!text.contains("use crate::retry"), "the new side stays out: {text:?}");
    // A line that wraps copies as one line.
    let long = screen.bounds(None, "line-src/sync.rs-head-9");
    let text = screen.drag(
        point(long.left() + px(72.), long.top() + px(10.)),
        point(long.right() - px(30.), long.bottom() - px(6.)),
    );
    assert!(
        text.contains("retry(3, Duration::from_millis(200), || copy(&change, to))?;"),
        "{text:?} {long:?}"
    );
    assert_eq!(text.trim().lines().count(), 1, "{text:?}");

    // The notes on a hunk.
    let note = screen.bounds(Some("thread-8"), "message-8-0");
    let text = screen.drag(
        point(note.left() + px(60.), note.top() + px(42.)),
        point(note.right() - px(40.), note.bottom() - px(10.)),
    );
    assert!(text.contains("A failed copy no longer ends the sync"), "{text:?}");
    assert!(
        text.find("failed").unwrap() < text.find("Not recorded").unwrap(),
        "what, then why: {text:?}"
    );
}
