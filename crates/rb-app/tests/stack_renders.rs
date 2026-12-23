//! Pictures of stacks across repositories, for Jeff to see first, from the app over the
//! review in memory, as the snapshot tests draw it: `RB_RENDER=before cargo
//! test -p review-base-app --test stack_renders -- --ignored` writes
//! `target/snapshots/<RB_RENDER>-stack-*.png`. Ignored by default: it only draws.

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, HeadlessAppContext, Window, px, size};
use rb_app::api::Api;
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

/// Reviews in two repositories: acme/core's two pull requests, and
/// acme/sync's, whose bottom one says it depends on acme/core#12.
fn add_core(rows: &mut Vec<serde_json::Value>, after: bool) {
    use serde_json::json;
    const AT: u64 = 1_765_900_000;
    let layers = json!([
        { "position": 1, "repo": "acme/core", "pr": 11, "title": "Backoff type", "branch": "backoff", "state": "OPEN",
          "decision": "APPROVED", "review": 10, "url": "https://github.com/acme/core/pull/11", "trunk": "main" },
        { "position": 2, "repo": "acme/core", "pr": 12, "title": "Retry policy", "branch": "retry-policy", "state": "OPEN",
          "review": 9, "url": "https://github.com/acme/core/pull/12", "pending": 1 },
        { "position": 3, "repo": "acme/sync", "pr": 40, "title": "Retry settings", "branch": "retry-config", "state": "OPEN",
          "decision": "APPROVED", "review": 5, "url": "https://github.com/acme/sync/pull/40", "trunk": "main",
          "waits_on": "acme/core#12", "linked": "Depends on acme/core#12, in #40's description" },
        { "position": 4, "repo": "acme/sync", "pr": 42, "title": "Retry failed copies", "branch": "retry", "state": "OPEN",
          "review": 7, "url": "https://github.com/acme/sync/pull/42", "waits_on": "acme/core#12" },
    ]);
    let stack = |position: u64| json!({ "trunk": "main", "position": position, "size": 4, "repos": 2, "github": true, "layers": layers.clone() });
    let core_only = |position: u64| {
        json!({ "trunk": "main", "position": position, "size": 2, "github": true,
        "layers": [layers[0].clone(), { "position": 2, "pr": 12, "title": "Retry policy", "branch": "retry-policy",
            "state": "OPEN", "review": 9, "url": "https://github.com/acme/core/pull/12", "pending": 1 }] })
    };
    rows.push(
        json!({ "name": "core-12", "path": "/home/jeff/rb/core-12", "repo": "acme/core", "pr": 12,
        "number": 9, "opened_by": "Claude", "opened_at": AT - 7200, "kind": "self", "slug": "acme/core",
        "status": "open", "title": "Retry policy", "branch": "retry-policy", "base": "backoff", "open": 1,
        "pending": 1, "stack": if after { stack(2) } else { core_only(2) } }),
    );
    rows.push(
        json!({ "name": "core-11", "path": "/home/jeff/rb/core-11", "repo": "acme/core", "pr": 11,
        "number": 10, "opened_by": "Claude", "opened_at": AT - 9000, "kind": "self", "slug": "acme/core",
        "status": "open", "title": "Backoff type", "branch": "backoff", "base": "main", "open": 0,
        "stack": if after { stack(1) } else { core_only(1) } }),
    );
    if after {
        for row in rows.iter_mut() {
            match row["number"].as_u64() {
                Some(7) => row["stack"] = stack(4),
                Some(5) => row["stack"] = stack(3),
                _ => {}
            }
        }
    }
}

#[test]
#[ignore]
fn stacks() {
    let tag = std::env::var("RB_RENDER").unwrap_or_else(|_| "render".into());
    let fake = Fake::new();
    fake.edit_rows(|rows| add_core(rows, tag == "after"));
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
            let editor = Editor::new(Api::new(fake.clone()));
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
        tag: format!("{tag}-stack"),
    };
    screen.until("the first change", |window, _| window.try_find("tab-0-1").is_some());
    screen.settle();
    // The review's page: the stack at the foot of the conversation.
    screen.act(|window, cx| window.click("tab-0-0", cx));
    screen.act(|window, cx| window.click("open-as-pull-request", cx));
    screen.until("the conversation", |window, _| window.try_find("stack-box").is_some());
    screen.settle();
    let workbench = screen.workbench.clone();
    let mut top = None;
    screen.act(|window, _| top = Some(window.find("stack-box").bounds().top()));
    screen.cx.update(|cx| {
        let scroll = workbench.read(cx).pull_scroll();
        let at = scroll.offset();
        scroll.set_offset(gpui_kit::point(at.x, at.y - (top.unwrap() - px(120.))));
    });
    screen.settle();
    screen.shoot(&mut snapshots, "review-page");
    // The list of every review, in every repository.
    screen.send(Action::Navigate(rb_app::model::Route::parse("/pulls", "")));
    screen.until("the list", |window, _| window.try_find("pull-row-0").is_some());
    screen.settle();
    screen.shoot(&mut snapshots, "list");
}
