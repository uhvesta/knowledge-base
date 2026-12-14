//! Renders the app's main screens offscreen to PNG files, for comparing
//! with the mockups and for pull requests:
//! `cargo run -p knowledge-base-app --example screenshots -- <folder>`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, HeadlessAppContext, Window, px, size};
use kb_app::local::LocalBackend;
use kb_app::ui::{self, Workspace};
use kb_core::Actor;

fn until(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    what: &str,
    mut ready: impl FnMut(&mut Window, &mut App) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        let done = cx
            .update_window(window, |_, window, cx| {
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

fn act(cx: &mut HeadlessAppContext, window: AnyWindowHandle, act: impl FnOnce(&mut Window, &mut App)) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        act(window, cx);
    })
    .unwrap();
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "screenshots".into()));
    std::fs::create_dir_all(&out).expect("make the output folder");
    let vault = tempfile::tempdir().expect("make a folder for the vault");
    kb_app::fixture::fill(vault.path());

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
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
        ui::bind_keys(cx);
    });
    let backend = Arc::new(LocalBackend::new(
        vault.path().to_path_buf(),
        Actor::Human("jeff".into()),
    ));
    let handle = runtime.handle().clone();
    let window: AnyWindowHandle = cx
        .open_window(size(px(1280.), px(800.)), |window, cx| {
            let workspace = cx.new(|cx| Workspace::new(backend, &handle, window, cx));
            cx.new(|cx| gpui_kit::base::Root::new(workspace, window, cx))
        })
        .expect("open an offscreen window")
        .into();

    let shoot = |cx: &mut HeadlessAppContext, name: &str| {
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        let image = cx.capture_screenshot(window).expect("offscreen rendering");
        let path = out.join(format!("{name}.png"));
        image.save(&path).expect("save the screenshot");
        println!("{}", path.display());
    };

    until(&mut cx, window, "the note", |window, _| {
        window
            .try_find("note-title")
            .and_then(|t| t.label().map(|l| l == "Sync engine design"))
            .unwrap_or(false)
            && window.try_find("backlink-0").is_some()
    });
    shoot(&mut cx, "note");

    act(&mut cx, window, |window, cx| window.click("status-button", cx));
    until(&mut cx, window, "the status menu", |window, _| {
        window.try_find("status-menu").is_some()
    });
    shoot(&mut cx, "status-menu");
    act(&mut cx, window, |window, cx| window.press("escape", cx));
    act(&mut cx, window, |window, cx| window.click("status-button", cx));

    act(&mut cx, window, |window, cx| window.click("search", cx));
    act(&mut cx, window, |window, cx| window.input("sync", cx));
    until(&mut cx, window, "results", |window, _| {
        window.try_find(("palette-row", 2usize)).is_some()
    });
    shoot(&mut cx, "palette");
    act(&mut cx, window, |window, cx| window.press("escape", cx));

    act(&mut cx, window, |window, cx| window.click("open-history", cx));
    until(&mut cx, window, "the history", |window, _| {
        window.try_find(("diff-line", 1usize)).is_some()
    });
    shoot(&mut cx, "history");
    act(&mut cx, window, |window, cx| window.click("mode-side", cx));
    until(&mut cx, window, "side by side", |window, _| {
        window.try_find(("diff-pair", 1usize)).is_some()
    });
    shoot(&mut cx, "history-side-by-side");
    act(&mut cx, window, |window, cx| window.click("mode-unified", cx));

    act(&mut cx, window, |window, cx| window.click("scope-all", cx));
    until(&mut cx, window, "the board", |window, _| {
        window.try_find("board").is_some()
    });
    shoot(&mut cx, "board");

    act(&mut cx, window, |window, cx| window.click("layout-table", cx));
    until(&mut cx, window, "the table", |window, _| {
        window.try_find("board-table").is_some()
    });
    shoot(&mut cx, "table");
}
