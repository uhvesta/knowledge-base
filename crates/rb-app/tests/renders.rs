//! Pictures for a change Jeff is to see first, from the app over the
//! review in memory, as the snapshot tests draw it: `RB_RENDER=before cargo
//! test -p review-base-app --test renders -- --ignored` writes
//! `target/snapshots/<RB_RENDER>-*.png`. Ignored by default: it only draws.

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, HeadlessAppContext, Window, px, size};
use rb_app::api::{Api, Side};
use rb_app::fixture::{Fake, FakeShell};
use rb_app::model::{Action, Editor, State};
use rb_app::ui::{self, Workbench};

fn output() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots")
}

struct Snapshots {
    tag: String,
}

impl Snapshots {
    fn check(&mut self, name: &str, image: image::RgbaImage) {
        image.save(output().join(format!("{}-{name}.png", self.tag))).unwrap();
    }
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

/// Five lines, the last long enough to wrap, typed with Enter between.
const LINES: &[&str] = &[
    "Line 1: cap the retries.",
    "Line 2: what happens on a full disk?",
    "Line 3: log the path that failed.",
    "Line 4: and say how many tries it took.",
    "Line 5 runs on past the edge of the box, so it has to wrap onto the next line rather than run off to the side, which is where text goes missing today.",
];

fn type_lines(screen: &mut Screen) {
    for (i, line) in LINES.iter().enumerate() {
        if i > 0 {
            screen.act(|window, cx| window.press("enter", cx));
        }
        screen.act(|window, cx| window.input(line, cx));
    }
    screen.settle();
}

#[test]
#[ignore]
fn comment_boxes() {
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
    let mut snapshots = Snapshots {
        tag: std::env::var("RB_RENDER").unwrap_or_else(|_| "render".into()),
    };
    screen.until("the first change", |window, _| window.try_find("tab-0-1").is_some());
    let loaded = |s: &State| s.texts.values().all(|t| t.head.is_some());
    while !screen.state(loaded) {
        screen.settle();
    }
    screen.act(|window, cx| window.click("tree-src/sync.rs", cx));
    while !screen.state(|s| {
        s.texts
            .get("src/sync.rs")
            .is_some_and(|t| t.base.is_some() && t.head.is_some())
    }) {
        screen.settle();
    }

    // The editor view: a new comment, then a reply.
    screen.send(Action::StartComment {
        path: "src/sync.rs".into(),
        side: Side::Head,
        from: 3,
        line: 3,
    });
    screen.settle();
    type_lines(&mut screen);
    screen.shoot(&mut snapshots, "editor-new-comment");
    screen.act(|window, cx| window.press("escape", cx));
    screen.settle();
    screen.send(Action::StartReply(1));
    screen.settle();
    type_lines(&mut screen);
    screen.shoot(&mut snapshots, "editor-reply");
    screen.act(|window, cx| window.press("escape", cx));
    screen.settle();

    // The GitHub view.
    screen.act(|window, cx| window.click("tab-0-0", cx));
    screen.act(|window, cx| window.click("open-as-pull-request", cx));
    screen.until("the conversation", |window, _| window.try_find("merge-box").is_some());
    screen.settle();
    // The box for the whole pull request, at the foot of the conversation.
    let workbench = screen.workbench.clone();
    screen
        .cx
        .update(|cx| workbench.read(cx).pull_scroll().scroll_to_bottom());
    screen.settle();
    screen.send(Action::StartPullComment);
    screen.settle();
    type_lines(&mut screen);
    screen
        .cx
        .update(|cx| workbench.read(cx).pull_scroll().scroll_to_bottom());
    screen.shoot(&mut snapshots, "github-conversation-box");
    screen.act(|window, cx| window.press("escape", cx));
    screen.settle();

    // Files changed, Unified: a new comment, and a reply.
    screen.cx.update(|cx| {
        workbench
            .read(cx)
            .pull_scroll()
            .set_offset(gpui_kit::point(px(0.), px(0.)))
    });
    screen.settle();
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
    screen.act(|window, cx| window.click("file-tree-src/sync.rs", cx));
    screen.settle();
    screen.send(Action::StartComment {
        path: "src/sync.rs".into(),
        side: Side::Head,
        from: 3,
        line: 3,
    });
    screen.settle();
    type_lines(&mut screen);
    screen.shoot(&mut snapshots, "github-unified-new-comment");
    screen.act(|window, cx| window.press("escape", cx));
    screen.settle();
    screen.act(|window, cx| window.click("file-tree-src/lib.rs", cx));
    screen.settle();
    screen.send(Action::StartReply(4));
    screen.settle();
    type_lines(&mut screen);
    screen.shoot(&mut snapshots, "github-unified-reply");
    screen.act(|window, cx| window.press("escape", cx));
    screen.settle();

    // Split.
    let diff = screen.state(|s| s.diff);
    screen.send(Action::SetDiff(rb_app::model::DiffOptions { split: true, ..diff }));
    screen.settle();
    screen.act(|window, cx| window.click("file-tree-src/sync.rs", cx));
    screen.settle();
    screen.send(Action::StartComment {
        path: "src/sync.rs".into(),
        side: Side::Head,
        from: 3,
        line: 3,
    });
    screen.settle();
    type_lines(&mut screen);
    screen.shoot(&mut snapshots, "github-split-new-comment");
    screen.act(|window, cx| window.press("escape", cx));
    screen.settle();

    // The review summary, in Finish your review.
    screen.send(Action::Finish(Some("COMMENT".into())));
    screen.settle();
    screen.send(Action::FinishBody(LINES.join("\n")));
    screen.settle();
    screen.shoot(&mut snapshots, "github-review-summary");
}
