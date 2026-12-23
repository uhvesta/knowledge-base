//! Snapshot tests: rb web's editor, driven with keys, clicks and typing
//! over a review in memory, rendered offscreen and compared with the
//! reference images in `tests/snapshots/`.
//!
//! Every run writes what it rendered to `target/snapshots/`, and a
//! `<name>.diff.png` beside any screen that changed. To accept the new
//! look, run `RB_UPDATE_SNAPSHOTS=1 cargo test -p review-base-app --test
//! snapshots` and commit the images.
//!
//! Linux only, as the app's own: the references are drawn with Inter and
//! DejaVu Sans Mono by the wgpu renderer.

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, HeadlessAppContext, Window, px, size};
use image::{Rgba, RgbaImage};
use rb_app::api::{Api, Side};
use rb_app::fixture::{Fake, FakeShell};
use rb_app::model::{Action, Editor, State};
use rb_app::ui::{self, Workbench};

const CHANNEL_TOLERANCE: u8 = 40;
const PIXEL_TOLERANCE: usize = 60;

fn references() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")
}

fn output() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots")
}

struct Snapshots {
    update: bool,
    failures: Vec<String>,
}

impl Snapshots {
    fn new() -> Snapshots {
        std::fs::create_dir_all(output()).unwrap();
        std::fs::create_dir_all(references()).unwrap();
        Snapshots {
            update: std::env::var_os("RB_UPDATE_SNAPSHOTS").is_some(),
            failures: Vec::new(),
        }
    }

    fn check(&mut self, name: &str, image: RgbaImage) {
        // The app's own snapshots share the folder, so these are rb-.
        image.save(output().join(format!("rb-{name}.png"))).unwrap();
        let reference = references().join(format!("{name}.png"));
        if self.update {
            save_small(&image, &reference);
            return;
        }
        let Ok(expected) = image::open(&reference) else {
            self.failures
                .push(format!("{name}: no reference image, run with RB_UPDATE_SNAPSHOTS=1"));
            return;
        };
        let expected = expected.to_rgba8();
        if expected.dimensions() != image.dimensions() {
            self.failures.push(format!(
                "{name}: {:?} now, {:?} in the reference",
                image.dimensions(),
                expected.dimensions()
            ));
            return;
        }
        let mut diff = RgbaImage::new(image.width(), image.height());
        let mut changed = 0;
        for (x, y, now) in image.enumerate_pixels() {
            let was = expected.get_pixel(x, y);
            if now.0.iter().zip(was.0).any(|(a, b)| a.abs_diff(b) > CHANNEL_TOLERANCE) {
                changed += 1;
                diff.put_pixel(x, y, Rgba([230, 30, 30, 255]));
            } else {
                let [r, g, b, _] = now.0;
                let grey = ((u16::from(r) + u16::from(g) + u16::from(b)) / 3) as u8;
                diff.put_pixel(x, y, Rgba([grey, grey, grey, 60]));
            }
        }
        if changed > PIXEL_TOLERANCE {
            diff.save(output().join(format!("rb-{name}.diff.png"))).unwrap();
            self.failures.push(format!("{name}: {changed} pixels changed"));
        }
    }

    fn finish(self) {
        assert!(
            self.failures.is_empty(),
            "screens differ from tests/snapshots/ (see target/snapshots/):\n{}",
            self.failures.join("\n")
        );
    }
}

/// Moves the pointer to a place with ⌘ (Ctrl) down, and says which name
/// it's then on, and that name's line.
fn hover_at(screen: &mut Screen, x: gpui_kit::Pixels, y: gpui_kit::Pixels) -> Option<(String, Option<u32>)> {
    screen.act(|window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
                position: gpui_kit::point(x, y),
                pressed_button: None,
                modifiers: gpui_kit::Modifiers {
                    platform: true,
                    control: true,
                    ..Default::default()
                },
            }),
            cx,
        );
    });
    screen.cx.run_until_parked();
    let workbench = screen.workbench.clone();
    screen.cx.update(|cx| {
        let w = workbench.read(cx);
        w.hovered_word().map(|(word, _)| (word.to_string(), w.hovered_line()))
    })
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

    fn shoot(&mut self, snapshots: &mut Snapshots, name: &str) {
        self.settle();
        let image = self.cx.capture_screenshot(self.window).expect("offscreen rendering");
        snapshots.check(name, image);
    }
}

fn save_small(image: &RgbaImage, path: &Path) {
    use image::ImageEncoder as _;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    PngEncoder::new_with_quality(file, CompressionType::Best, FilterType::Adaptive)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
}

fn pin_fonts() {
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kb-app/fonts");
    let output = output();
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
fn screens() {
    pin_fonts();
    // Two hours after the fixture's comments were written.
    kb_core::clock::freeze(jiff::Timestamp::from_second(1_765_900_000 + 2 * 3600).unwrap());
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
    let shell = FakeShell::default();
    let mut opened = None;
    let window: AnyWindowHandle = cx
        .open_window(size(px(1280.), px(800.)), |window, cx| {
            let editor = Editor::new(Api::new(Fake::new()));
            let workbench =
                cx.new(|cx| Workbench::new(editor, State::new(true), kb_app::spawn_on(&handle), window, cx));
            workbench.update(cx, |w, _| w.use_shell(Arc::new(shell.clone())));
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
    let mut snapshots = Snapshots::new();

    // The review opens on its first change, with its context beside it.
    screen.until("the first change", |window, _| window.try_find("tab-0-1").is_some());
    screen.until("its text", |_, _| true);
    let loaded = |s: &State| s.texts.values().all(|t| t.head.is_some());
    while !screen.state(loaded) {
        screen.settle();
    }

    // A file with a thread on two lines, where an agent answered.
    screen.act(|window, cx| window.click("tree-src/sync.rs", cx));
    while !screen.state(|s| {
        s.texts
            .get("src/sync.rs")
            .is_some_and(|t| t.base.is_some() && t.head.is_some())
    }) {
        screen.settle();
    }
    screen.shoot(&mut snapshots, "main");

    // The agent's reply carries its session; the chip opens the session's
    // card, with its id to copy so the person can resume it.
    screen.act(|window, cx| window.click("chip-reply-1-0", cx));
    assert_eq!(
        screen.state(|s| s.session_card.clone()).as_deref(),
        Some("a1f4c9d2-7e3b-4c8a-9f21-5d6e0b7c3e41")
    );
    screen.shoot(&mut snapshots, "session-card-editor");
    screen.act(|window, cx| window.press("escape", cx));
    screen.settle();
    assert!(screen.state(|s| s.session_card.is_none()), "escape closes the card");

    // A new comment on three lines, written in markdown.
    screen.send(Action::StartComment {
        path: "src/sync.rs".into(),
        side: Side::Head,
        from: 6,
        line: 7,
    });
    screen.settle();
    screen.act(|window, cx| window.input("Does `scan` need the retry too?", cx));
    screen.shoot(&mut snapshots, "comment");
    screen.act(|window, cx| window.press("escape", cx));
    screen.settle();
    assert!(screen.state(|s| s.composer.is_none()), "escape closes the comment");

    // About this review: the PR's description and a note.
    screen.act(|window, cx| window.click("tab-0-0", cx));
    screen.shoot(&mut snapshots, "about");

    // Two groups side by side.
    screen.act(|window, cx| window.click("tab-0-2", cx));
    screen.act(|window, cx| window.press("cmd-\\", cx));
    screen.act(|window, cx| window.click("tree-src/retry.rs", cx));
    while !screen.state(|s| s.texts.get("src/retry.rs").is_some_and(|t| t.head.is_some())) {
        screen.settle();
    }
    // The agent's self-review comment waits there for accept or dismiss.
    screen.shoot(&mut snapshots, "panes");
    screen.act(|window, cx| window.click("accept-2", cx));
    screen.until("the comment accepted", |window, _| {
        window.try_find("undo-verdict-2").is_some()
    });
    screen.shoot(&mut snapshots, "self-review");

    // ⌘F finds text in the file; Enter goes to the next match.
    screen.act(|window, cx| window.press("cmd-f", cx));
    screen.settle();
    screen.act(|window, cx| window.input("left", cx));
    screen.settle();
    screen.act(|window, cx| window.press("enter", cx));
    screen.until("the second match", |window, _| window.try_find("find-count").is_some());
    assert_eq!(
        screen.state(|s| s.find.clone().map(|f| (f.query, f.at))),
        Some(("left".into(), 1))
    );
    screen.shoot(&mut snapshots, "find");
    screen.act(|window, cx| window.press("escape", cx));
    screen.settle();
    assert!(screen.state(|s| s.find.is_none()));

    // ⇧⌘O finds a file by its letters.
    screen.act(|window, cx| window.press("cmd-shift-o", cx));
    screen.settle();
    screen.act(|window, cx| window.input("lib", cx));
    screen.shoot(&mut snapshots, "quick-open");
    screen.act(|window, cx| window.press("escape", cx));
    screen.settle();
    assert!(screen.state(|s| s.overlay.is_none()), "escape closes quick open");

    // ⇧⌘P lists the commands with their keys.
    screen.act(|window, cx| window.press("cmd-shift-p", cx));
    screen.shoot(&mut snapshots, "palette");
    screen.act(|window, cx| window.press("escape", cx));

    // ⌃Tab lists the open editors, the last one shown first.
    screen.act(|window, cx| window.press("ctrl-tab", cx));
    screen.shoot(&mut snapshots, "switcher");
    screen.act(|window, cx| window.press("escape", cx));

    // The review switcher.
    screen.act(|window, cx| window.press("cmd-r", cx));
    screen.until("the reviews", |window, _| window.try_find("quick-row-1").is_some());
    screen.shoot(&mut snapshots, "reviews");
    // Its trash button asks before the review goes.
    screen.act(|window, cx| window.click("remove-review-0", cx));
    screen.settle();
    assert!(screen.state(|s| matches!(s.overlay, Some(rb_app::model::Overlay::Remove { .. }))));
    screen.shoot(&mut snapshots, "remove");
    screen.act(|window, cx| window.press("escape", cx));

    // ⌃` opens a shell in the review's folder on the right, with --terminal.
    screen.send(Action::AllowTerminal(true));
    screen.act(|window, cx| window.press("ctrl-`", cx));
    screen.until("the terminal", |window, _| window.try_find("terminal").is_some());
    for key in "git status --short".chars() {
        let key = if key == ' ' {
            "space".to_string()
        } else {
            key.to_string()
        };
        screen.act(|window, cx| window.press(&key, cx));
    }
    screen.act(|window, cx| window.press("enter", cx));
    // Escape and Ctrl+R are the shell's there, not the editor's.
    screen.act(|window, cx| window.press("escape", cx));
    screen.act(|window, cx| window.press("ctrl-r", cx));
    let workbench = screen.workbench.clone();
    let mut text = String::new();
    for _ in 0..200 {
        screen.settle();
        text = screen.cx.update(|cx| {
            workbench
                .read(cx)
                .terminal("sync-42")
                .map(|t| t.read(cx).text())
                .unwrap_or_default()
        });
        if text.contains("D  src/old.rs") {
            break;
        }
    }
    assert!(text.contains("D  src/old.rs"), "the shell answered: {text}");
    assert!(screen.state(|s| s.overlay.is_none()), "ctrl-r stayed in the shell");
    let sent: Vec<u8> = shell
        .sent
        .lock()
        .unwrap()
        .iter()
        .filter_map(|m| match m {
            rb_app::terminal::ToShell::Bytes(b) => Some(b.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        sent.ends_with(b"\r\x1b\x12"),
        "escape and ctrl-r went to the shell: {sent:?}"
    );
    assert!(
        shell
            .sent
            .lock()
            .unwrap()
            .iter()
            .any(|m| matches!(m, rb_app::terminal::ToShell::Resize { .. })),
        "the shell was told its size"
    );
    screen.shoot(&mut snapshots, "terminal");
    // ⌃` again closes it, and the editor has the keys back.
    screen.act(|window, cx| window.press("ctrl-`", cx));
    screen.settle();
    assert!(!screen.state(|s| s.terminal), "ctrl-` closes the terminal");

    // The pull request view. The editor's button opens the review as a
    // pull request, at its conversation.
    screen.act(|window, cx| window.click("tab-0-0", cx));
    screen.act(|window, cx| window.click("open-as-pull-request", cx));
    screen.until("the conversation", |window, _| window.try_find("merge-box").is_some());
    assert_eq!(screen.state(|s| s.route().address()), "/acme/sync/pull/7");
    let threads = |s: &State| {
        s.detail().is_some_and(|d| {
            d.comments.iter().all(|c| {
                s.texts
                    .get(&c.path)
                    .is_some_and(|t| t.head.is_some() && t.base.is_some())
            })
        })
    };
    while !screen.state(threads) {
        screen.settle();
    }
    screen.shoot(&mut snapshots, "pull-conversation");

    // The session that opened the review: its card, Copy id, and Show only
    // this session.
    screen.act(|window, cx| window.click("chip-opened", cx));
    screen.until("the session card", |window, _| {
        window.try_find("session-card").is_some()
    });
    screen.shoot(&mut snapshots, "pull-session-card");
    screen.act(|window, cx| window.click("session-copy-id", cx));
    screen.settle();
    assert!(
        screen.state(|s| s.notice.clone()).is_some_and(|n| n.contains("Copied")),
        "Copy id copies the session's id"
    );
    screen.act(|window, cx| window.click("session-filter-button", cx));
    assert_eq!(
        screen.state(|s| s.session_filter.clone()).as_deref(),
        Some("a1f4c9d2-7e3b-4c8a-9f21-5d6e0b7c3e41")
    );
    assert!(screen.state(|s| s.session_card.is_none()), "the filter closes the card");
    screen.shoot(&mut snapshots, "pull-session-filter");
    screen.act(|window, cx| window.click("session-filter-clear", cx));
    assert!(screen.state(|s| s.session_filter.is_none()));
    screen.settle();
    let workbench = screen.workbench.clone();
    screen
        .cx
        .update(|cx| workbench.read(cx).pull_scroll().scroll_to_bottom());
    screen.shoot(&mut snapshots, "pull-merge-box");
    screen.cx.update(|cx| {
        workbench
            .read(cx)
            .pull_scroll()
            .set_offset(gpui_kit::point(px(0.), px(0.)))
    });
    screen.settle();

    // Files changed: every file's diff, with its threads on their lines.
    screen.act(|window, cx| window.click("tab-files", cx));
    let files = |s: &State| {
        s.detail().is_some_and(|d| {
            d.files.iter().all(|c| {
                s.texts
                    .get(&c.path)
                    .is_some_and(|t| t.head.is_some() && t.base.is_some())
            })
        })
    };
    while !screen.state(files) {
        screen.settle();
    }
    screen.shoot(&mut snapshots, "pull-files");
    // A resolved thread stays under its line, marked, with Unresolve.
    screen.act(|window, _| {
        assert!(window.try_find("thread-4").is_some(), "a resolved thread stays in view");
        assert!(window.try_find("resolved-4").is_some(), "marked resolved");
        assert!(window.try_find("unresolve-4").is_some(), "with Unresolve");
    });
    // A thread's file name goes to its file there.
    screen.act(|window, cx| window.click("file-tree-src/sync.rs", cx));
    assert_eq!(
        screen.state(|s| s.route().address()),
        "/acme/sync/pull/7/files#src/sync.rs"
    );
    screen.shoot(&mut snapshots, "pull-files-sync");
    // An agent's notes on what each hunk does and why sit under the lines
    // they're on, and the toolbar hides them.
    screen.act(|window, _| {
        let note = window.find("thread-8").bounds();
        let line = window.find("line-src/sync.rs-base-7").bounds();
        assert!(
            note.top() >= line.bottom(),
            "the note is under its last line: {note:?} {line:?}"
        );
        assert!(window.try_find("note-mark-8").is_some(), "marked as a hunk note");
        assert!(window.try_find("resolve-8").is_some(), "resolved like any comment");
    });
    screen.shoot(&mut snapshots, "pull-files-annotations");
    screen.act(|window, cx| window.click("sticky-annotations-toggle", cx));
    screen.settle();
    assert!(screen.state(|s| s.diff.hide_annotations));
    screen.act(|window, _| assert!(window.try_find("thread-8").is_none(), "hidden"));
    screen.act(|window, _| assert!(window.try_find("thread-1").is_some(), "comments stay"));
    screen.act(|window, cx| window.click("sticky-annotations-toggle", cx));
    screen.settle();
    assert!(screen.state(|s| !s.diff.hide_annotations));
    // Calls, beside Files: what the file defines and what each calls. uh
    // reads it, so without uh the panel says how to turn it on.
    screen.act(|window, cx| window.click("tab-calls", cx));
    screen.settle();
    screen.act(|window, cx| window.click("calls-turn-uh-on", cx));
    screen.until("the calls", |window, _| {
        window.try_find(("calls-row", 0usize)).is_some()
    });
    screen.act(|window, cx| window.click(("calls-open", 0usize), cx));
    screen.act(|window, cx| window.click(("calls-row", 2usize), cx));
    screen.shoot(&mut snapshots, "pull-files-calls");
    screen.send(Action::GoBack);
    screen.send(Action::ShowCalls(false));
    screen.send(Action::SetUh(false));
    screen.settle();
    // Split shows the old file beside the new, threads under their lines.
    screen.act(|window, cx| window.click("sticky-diff-split", cx));
    screen.settle();
    assert!(screen.state(|s| s.diff.split));
    // A long line wraps, and both sides of its row grow together.
    screen.act(|window, _| {
        let old = window.find("line-src/sync.rs-base-7").bounds();
        let new = window.find("line-src/sync.rs-head-9").bounds();
        assert!(f32::from(new.size.height) > 20., "line 9 wraps: {new:?}");
        assert_eq!(old.size.height, new.size.height, "the sides stay lined up");
        assert_eq!(old.top(), new.top());
    });
    screen.shoot(&mut snapshots, "pull-files-split");
    screen.act(|window, cx| window.click("sticky-diff-unified", cx));
    screen.settle();
    assert!(screen.state(|s| !s.diff.split));
    // Viewed is Mark as Seen.
    screen.act(|window, cx| window.click("viewed-src/sync.rs", cx));
    let seen = |s: &State| s.detail().and_then(|d| d.change("src/sync.rs")).is_some_and(|c| c.seen);
    for _ in 0..200 {
        if screen.state(seen) {
            break;
        }
        screen.settle();
    }
    assert!(screen.state(seen), "Viewed marks the file as seen");
    // The + beside a line starts a comment there.
    screen.act(|window, cx| window.hover("line-src/sync.rs-head-3", cx));
    screen.settle();
    screen.act(|window, cx| window.click("add-comment-src/sync.rs-head-3", cx));
    assert!(
        screen.state(|s| s.composer.as_ref().is_some_and(|c| c.path == "src/sync.rs")),
        "the + opens a comment on its line"
    );
    // The sticky bar's Jump to lists every file.
    screen.act(|window, cx| window.click("sticky-menu-jump-to", cx));
    screen.until("the menu", |window, _| window.try_find("jump-src/lib.rs").is_some());
    screen.act(|window, cx| window.click("jump-src/lib.rs", cx));
    assert_eq!(
        screen.state(|s| s.route().address()),
        "/acme/sync/pull/7/files#src/lib.rs"
    );
    assert_eq!(screen.state(|s| s.menu), None, "picking a file closes the menu");
    // The file stays where the jump put it while a file above it folds,
    // and lets go once you scroll.
    screen.settle();
    let tops = |screen: &mut Screen| {
        let mut tops = Vec::new();
        screen.act(|window, _| {
            for p in ["src/lib.rs", "src/old.rs", "src/retry.rs", "src/sync.rs"] {
                if let Some(e) = window.try_find(format!("file-{p}")) {
                    tops.push((p, f32::from(e.bounds().top())));
                }
            }
        });
        tops
    };
    let before = tops(&mut screen);
    let lib = before.iter().find(|(p, _)| *p == "src/lib.rs").unwrap().1;
    // The files above it are off the page.
    let above: Vec<&str> = ["src/old.rs", "src/retry.rs", "src/sync.rs"]
        .into_iter()
        .filter(|p| before.iter().all(|(q, _)| q != p))
        .collect();
    assert!(!above.is_empty(), "a file above src/lib.rs: {before:?}");
    for p in &above {
        screen.send(Action::FoldFile(p.to_string()));
    }
    screen.settle();
    let after = tops(&mut screen);
    let lib_after = after.iter().find(|(p, _)| *p == "src/lib.rs").unwrap().1;
    assert!(
        (lib_after - lib).abs() < 1.,
        "src/lib.rs moved from {lib} to {lib_after}"
    );
    for p in &above {
        screen.send(Action::FoldFile(p.to_string()));
    }
    screen.settle();
    // Back at the top, File filter hides a kind of file.
    screen.cx.update(|cx| {
        workbench
            .read(cx)
            .files_list()
            .scroll_to(gpui_kit::ListOffset::default())
    });
    screen.settle();
    screen.act(|window, cx| window.click("menu-file-filter", cx));
    screen.until("the menu", |window, _| window.try_find("filter-viewed").is_some());
    screen.act(|window, cx| window.click("filter-viewed", cx));
    assert!(screen.state(|s| s.hide_viewed), "File filter hides viewed files");
    screen.act(|window, cx| window.click("filter-viewed", cx));
    screen.act(|window, cx| window.click("menu-file-filter", cx));
    assert_eq!(screen.state(|s| s.menu), None);

    // `.` opens the editor in pull request mode, on the file Files changed
    // was at, with the pull request's changes as a tree. In one group of
    // editors, the second closed.
    while screen.state(|s| s.panes.len()) > 1 {
        screen.send(Action::CloseTab { pane: 1, index: 0 });
    }
    screen.act(|window, cx| window.press(".", cx));
    screen.until("pull request mode", |window, _| window.try_find("pull-panel").is_some());
    assert_eq!(
        screen.state(|s| s.route().address()),
        "/acme/sync/pull/7/code#src/lib.rs"
    );
    screen.until("the file", |window, _| window.try_find("code-0").is_some());
    screen.shoot(&mut snapshots, "pull-mode");
    // Split, and only the changes.
    screen.act(|window, cx| window.click("diff-split", cx));
    screen.act(|window, cx| window.click("diff-changes-only", cx));
    assert!(screen.state(|s| s.diff.split && s.diff.changes_only));
    screen.act(|window, cx| window.click("pull-tree-src/sync.rs", cx));
    screen.until("sync.rs", |window, _| window.try_find("code-0").is_some());
    screen.shoot(&mut snapshots, "pull-mode-split");
    screen.act(|window, cx| window.click("diff-unified", cx));
    screen.act(|window, cx| window.click("diff-full-file", cx));
    // Navigation from uh, turned on from the status bar: the card over
    // `retry` with ⌘ down, where uh says it's defined, then its definition.
    screen.act(|window, cx| window.click("status-uh", cx));
    assert!(screen.state(|s| s.uh_on()), "the status bar turns uh on");
    for _ in 0..500 {
        if screen.state(|s| s.symbols.is_some()) {
            break;
        }
        screen.settle();
    }
    assert!(
        screen.state(|s| s.symbols.is_some()),
        "the editor asked where things are defined"
    );
    let retry = rb_app::model::Word {
        path: "src/sync.rs".into(),
        line: 9,
        word: "retry".into(),
        ..Default::default()
    };
    while screen.state(|s| s.composer.is_some()) {
        screen.send(Action::Dismiss);
    }
    screen.send(Action::GoToLine("src/sync.rs".into(), 9));
    screen.settle();
    screen.send(Action::HighlightWord(Some(retry.clone())));
    screen.settle();
    let code = {
        let mut found = None;
        screen.act(|window, _| found = Some(window.find("code-0").bounds()));
        found.unwrap()
    };
    // Down the code for line 9, then along it for `retry`.
    let mut row = None;
    'rows: for i in 0..400 {
        let y = code.top() + px(2. * i as f32);
        if y > code.bottom() {
            break;
        }
        for j in 0..24 {
            if let Some((_, Some(9))) = hover_at(&mut screen, code.left() + px(40. + 30. * j as f32), y) {
                row = Some(y);
                break 'rows;
            }
        }
    }
    let row = row.expect("line 9 is on screen");
    let mut on_word = false;
    for (dy, i) in [0., 3., -3.].into_iter().flat_map(|dy| (0..250).map(move |i| (dy, i))) {
        if let Some((word, Some(9))) = hover_at(&mut screen, code.left() + px(40. + 3. * i as f32), row + px(dy))
            && word == "retry"
        {
            on_word = true;
            break;
        }
    }
    assert!(on_word, "the pointer found `retry` on line 9");
    let workbench_entity = screen.workbench.clone();
    let mut card = false;
    for _ in 0..200 {
        screen.settle();
        screen.cx.advance_clock(Duration::from_millis(50));
        card = screen
            .cx
            .update(|cx| workbench_entity.read(cx).hovered_word().is_some_and(|(_, c)| c));
        if card {
            break;
        }
    }
    assert!(card, "the card shows once the pointer rests");
    screen.until("the card", |window, _| window.try_find("hover-card").is_some());
    screen.shoot(&mut snapshots, "pull-mode-navigation");
    screen.send(Action::GoToDefinition(retry));
    screen.until("retry.rs", |window, _| window.try_find("code-0").is_some());
    assert_eq!(
        screen.state(|s| s.shown_path().map(String::from)),
        Some("src/retry.rs".into())
    );
    assert_eq!(screen.state(|s| s.goto.as_ref().map(|g| g.1)), Some(4));
    screen.act(|window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
                position: gpui_kit::point(px(5.), px(5.)),
                pressed_button: None,
                modifiers: Default::default(),
            }),
            cx,
        );
    });
    screen.shoot(&mut snapshots, "pull-mode-definition");
    screen.send(Action::Dismiss);
    screen.send(Action::Dismiss);
    // The sidebar's CALLS section, over every file in the review.
    screen.act(|window, cx| window.click("calls-heading", cx));
    screen.settle();
    screen.send(Action::CallsScope(rb_app::calls::Scope::Review));
    screen.until("the calls", |window, _| {
        window.try_find(("calls-row", 1usize)).is_some()
    });
    screen.act(|window, cx| window.click(("calls-open", 2usize), cx));
    screen.shoot(&mut snapshots, "pull-mode-calls");
    screen.act(|window, cx| window.click("calls-heading", cx));
    screen.settle();
    assert!(screen.state(|s| !s.calls.shown), "folded away again");
    screen.act(|window, cx| window.click("pull-tree-src/sync.rs", cx));
    // Viewed boxes are on files only; ticking one marks it seen.
    let mut folder_box = true;
    screen.act(|window, _| folder_box = window.try_find("pull-viewed-src").is_some());
    assert!(!folder_box, "folders have no Viewed box");
    screen.act(|window, cx| window.click("pull-viewed-src/retry.rs", cx));
    let retry_seen = |s: &State| {
        s.detail()
            .and_then(|d| d.change("src/retry.rs"))
            .is_some_and(|c| c.seen)
    };
    for _ in 0..200 {
        if screen.state(retry_seen) {
            break;
        }
        screen.settle();
    }
    assert!(screen.state(retry_seen), "the tree's Viewed box marks the file as seen");
    // Folders close, and the list shows every path.
    screen.act(|window, cx| window.click("pull-tree-src", cx));
    assert!(screen.state(|s| s.pull_closed.contains("src")));
    screen.act(|window, cx| window.click("pull-tree-src", cx));
    screen.act(|window, cx| window.click("pull-as-list", cx));
    assert!(screen.state(|s| s.pull_list));
    screen.act(|window, cx| window.click("pull-as-tree", cx));
    // And back to the GitHub view.
    screen.act(|window, cx| window.click("pull-back", cx));
    assert_eq!(screen.state(|s| s.view), rb_app::model::View::Files);
    screen.settle();
    screen.cx.update(|cx| {
        workbench
            .read(cx)
            .files_list()
            .scroll_to(gpui_kit::ListOffset::default())
    });
    screen.settle();

    // The commits.
    screen.act(|window, cx| window.click("tab-commits", cx));
    screen.shoot(&mut snapshots, "pull-commits");

    // The two lists, as GitHub lists pull requests: Self reviews first.
    screen.act(|window, cx| window.click("tab-self", cx));
    screen.until("the list", |window, _| window.try_find("pull-row-1").is_some());
    assert_eq!(screen.state(|s| s.route().address()), "/pulls?q=is:open+is:self");
    screen.shoot(&mut snapshots, "pull-list");
    screen.act(|window, cx| window.click("tab-external", cx));
    screen.until("the external list", |window, _| {
        window.try_find("pull-row-1").is_some() && window.try_find("pull-row-2").is_none()
    });
    assert_eq!(screen.state(|s| s.route().address()), "/pulls?q=is:open+is:external");
    screen.shoot(&mut snapshots, "pull-list-external");
    // Typing a tag's key offers its values, in either list.
    screen.send(Action::PullsQuery("jira:".into()));
    screen.send(Action::PullsSuggest(true));
    screen.until("the suggestions", |window, _| {
        window.try_find("pulls-suggestions").is_some()
    });
    screen.shoot(&mut snapshots, "pull-list-suggestions");
    screen.act(|window, cx| window.click("suggest-0", cx));
    screen.settle();
    assert!(screen.state(|s| s.pulls_filter().starts_with("jira:")));
    // A bare word, with no key and in any case, offers the tag values that
    // have it in them, then the reviews whose titles do.
    screen.send(Action::PullsQuery("sync".into()));
    screen.send(Action::PullsSuggest(true));
    screen.until("the suggestions", |window, _| {
        window.try_find("pulls-suggestions").is_some()
    });
    let offered = screen.state(|s| s.suggestions());
    let tags: Vec<String> = offered
        .iter()
        .filter_map(|o| match o {
            rb_query::Suggestion::Word { key, value, .. } => Some(format!("{key}:{value}")),
            _ => None,
        })
        .collect();
    assert_eq!(tags, ["jira:SYNC-412", "jira:SYNC-418", "jira:SYNC-420"]);
    let first_review = offered
        .iter()
        .position(|o| matches!(o, rb_query::Suggestion::Review { .. }))
        .expect("a review whose title has sync in it");
    assert_eq!(first_review, tags.len(), "{offered:?}");
    screen.shoot(&mut snapshots, "pull-list-bare-word");
    screen.send(Action::PullsSuggest(false));
    // One repository, from the name at the top.
    screen.send(Action::PullsQuery("is:open is:external".into()));
    screen.act(|window, cx| window.click("repo-picker", cx));
    screen.until("the repositories", |window, _| window.try_find("repos-menu").is_some());
    screen.shoot(&mut snapshots, "pull-list-repositories");
    screen.act(|window, cx| window.click("repo-local/partner-export", cx));
    screen.settle();
    assert_eq!(
        screen.state(|s| s.route().address()),
        "/local/partner-export/pulls?q=is:open+is:external"
    );
    screen.send(Action::PullsRepo(None));
    // New review: a pull request or a folder, into either list.
    screen.act(|window, cx| window.click("new-review", cx));
    screen.until("New review", |window, _| window.try_find("new-review-menu").is_some());
    screen.act(|window, cx| window.click("new-external", cx));
    screen.send(Action::NewReviewTarget("acme/sync#44".into()));
    screen.shoot(&mut snapshots, "pull-list-new-review");
    screen.send(Action::PullsMenu(None));
    // Archived reviews, put away in rb.
    screen.act(|window, cx| window.click("show-archived", cx));
    screen.settle();
    screen.shoot(&mut snapshots, "pull-list-archived");

    // Every conversation for a filter, grouped by review, in the order the
    // link gives: one review folded, one conversation folded, one hunk
    // showing more lines.
    screen.send(Action::Navigate(rb_app::model::Route::parse(
        "/pulls/comments?q=jira:&order=6,99,7",
        "",
    )));
    screen.until("the comments", |window, _| {
        window.try_find("comments-review-7").is_some()
    });
    screen.send(Action::FoldReview(6));
    screen.send(Action::FoldThread(7, 2));
    screen.send(Action::MoreLines(7, 1, false));
    for _ in 0..200 {
        if screen.state(|s| s.more_lines.get(&(7, 1)).is_some_and(|m| m.2.is_some())) {
            break;
        }
        screen.settle();
    }
    assert!(screen.state(|s| s.more_lines.get(&(7, 1)).is_some_and(|m| m.2.is_some())));
    screen.shoot(&mut snapshots, "pull-comments");
    // A reply in place, with the rest folded.
    screen.send(Action::FoldThread(7, 1));
    screen.send(Action::ReplyIn(Some((7, 3))));
    screen.send(Action::ReplyInText("It doesn't: scan stops at symlinks.".into()));
    screen.until("the reply box", |window, _| window.try_find("reply-send-7-3").is_some());
    screen
        .cx
        .update(|cx| workbench.read(cx).pull_scroll().scroll_to_bottom());
    screen.shoot(&mut snapshots, "pull-comments-reply");
    screen.send(Action::ReplyIn(None));
    screen.cx.update(|cx| {
        workbench
            .read(cx)
            .pull_scroll()
            .set_offset(gpui_kit::point(px(0.), px(0.)))
    });
    // The list of reviews takes an order too.
    screen.send(Action::Navigate(rb_app::model::Route::parse(
        "/pulls?q=is:open+is:external&order=8,5",
        "",
    )));
    screen.until("the ordered list", |window, _| window.try_find("order-note").is_some());
    screen.shoot(&mut snapshots, "pull-list-order");

    // An external review: its comments wait as Pending until Finish your
    // review posts them, and closing asks first.
    screen.send(Action::OpenPull("sync-41".into()));
    screen.until("the external review", |window, _| {
        window.try_find("merge-box").is_some()
    });
    screen.until("the pending marks", |window, _| window.try_find("pending-1").is_some());
    screen.shoot(&mut snapshots, "pull-external");
    screen.act(|window, cx| window.click("edit-tags", cx));
    screen.until("the tag box", |window, _| window.try_find("tag-editor").is_some());
    screen.send(Action::TagEditor(Some("jira:SY".into())));
    screen.shoot(&mut snapshots, "pull-tags");
    screen.send(Action::TagEditor(None));
    screen.act(|window, cx| window.click("head-finish-review", cx));
    screen.until("Finish your review", |window, _| {
        window.try_find("finish-review").is_some()
    });
    screen.send(Action::FinishBody("Looks close. One question on the scan.".into()));
    screen.shoot(&mut snapshots, "pull-finish-review");
    screen.act(|window, cx| window.click("finish-cancel", cx));
    screen.send(Action::AskPull(Some(rb_app::model::PullConfirm::Close)));
    screen.until("the question", |window, _| window.try_find("pull-confirm").is_some());
    screen.shoot(&mut snapshots, "pull-close");
    screen.act(|window, cx| window.click("confirm-cancel", cx));
    // A stacked self review: its place in the stack, and the stack map.
    screen.send(Action::OpenPull("sync-42".into()));
    screen.until("the stacked review", |window, _| window.try_find("stack-box").is_some());
    screen
        .cx
        .update(|cx| workbench.read(cx).pull_scroll().scroll_to_bottom());
    screen.shoot(&mut snapshots, "pull-stack");
    screen.cx.update(|cx| {
        workbench
            .read(cx)
            .pull_scroll()
            .set_offset(gpui_kit::point(px(0.), px(0.)))
    });
    screen.send(Action::ShowView(rb_app::model::View::Pulls));
    screen.send(Action::PullsQuery("is:open is:self".into()));
    screen.until("the list", |window, _| window.try_find("pull-row-0").is_some());

    // Code goes back to the editor.
    screen.send(Action::OpenPull("sync-42".into()));
    screen.until("the conversation", |window, _| window.try_find("merge-box").is_some());
    screen.act(|window, cx| window.click("tab-code", cx));
    screen.until("the editor", |window, _| window.try_find("pane-0").is_some());
    assert_eq!(screen.state(|s| s.view), rb_app::model::View::Editor);

    snapshots.finish();
}
