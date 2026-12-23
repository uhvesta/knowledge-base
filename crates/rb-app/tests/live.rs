//! The app against a real `rb web`, for a picture of a real review: run
//! `rb web --port P` over the review, then
//! `RB_LIVE=http://127.0.0.1:P RB_LIVE_ROUTE=/pull/1/files cargo test -p
//! review-base-app --test live -- --ignored`. It writes
//! `target/snapshots/live-*.png`. Ignored by default: it needs the server.

#![cfg(target_os = "linux")]

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, HeadlessAppContext, px, size};
use kb_app::backend::Reply;
use kb_app::remote::{Response, Transport};
use rb_app::api::Api;
use rb_app::fixture::FakeShell;
use rb_app::model::{Action, Editor, Route, State};
use rb_app::ui::{self, Workbench};

fn out_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots")
}

/// Plain HTTP to rb web on 127.0.0.1, one connection a request.
struct Http {
    host: String,
}

impl Http {
    fn send(&self, method: &str, path: &str, body: &[u8], kind: &str) -> Result<Response, String> {
        let mut stream = std::net::TcpStream::connect(&self.host).map_err(|e| e.to_string())?;
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n",
            self.host,
            body.len()
        );
        stream.write_all(head.as_bytes()).map_err(|e| e.to_string())?;
        stream.write_all(body).map_err(|e| e.to_string())?;
        let mut all = Vec::new();
        stream.read_to_end(&mut all).map_err(|e| e.to_string())?;
        let split = all.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no headers")?;
        let status = String::from_utf8_lossy(&all[..split])
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(500);
        Ok(Response {
            status,
            body: all[split + 4..].to_vec(),
        })
    }
}

impl Transport for Http {
    fn get(&self, path: String) -> Reply<Response> {
        let answer = self.send("GET", &path, &[], "text/plain");
        Box::pin(async move { answer })
    }

    fn post(&self, path: String, body: Vec<u8>, content_type: &'static str) -> Reply<Response> {
        let answer = self.send("POST", &path, &body, content_type);
        Box::pin(async move { answer })
    }
}

struct Screen<'a> {
    cx: &'a mut HeadlessAppContext,
    window: AnyWindowHandle,
    workbench: Entity<Workbench>,
}

impl Screen<'_> {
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
#[ignore = "needs a running rb web: set RB_LIVE"]
fn live() {
    let Ok(url) = std::env::var("RB_LIVE") else {
        return;
    };
    let host = url.trim_start_matches("http://").trim_end_matches('/').to_string();
    let route = std::env::var("RB_LIVE_ROUTE").unwrap_or_else(|_| "/pulls".into());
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
            let editor = Editor::new(Api::new(Http { host }));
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
    let (path, hash) = route.split_once('#').unwrap_or((&route, ""));
    screen.send(Action::Navigate(Route::parse(path, hash)));
    let started = Instant::now();
    while started.elapsed()
        < Duration::from_secs(
            std::env::var("RB_LIVE_WAIT")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(8),
        )
    {
        screen.settle();
    }
    // Again, now every file's diff is read, so a file in the address is
    // where the page stays.
    for _ in 0..3 {
        screen.send(Action::Navigate(Route::parse(path, hash)));
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) {
            screen.settle();
        }
    }
    let dir = out_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let name = std::env::var("RB_LIVE_NAME").unwrap_or_else(|_| "live".into());
    let image = screen
        .cx
        .capture_screenshot(screen.window)
        .expect("offscreen rendering");
    image.save(dir.join(format!("{name}.png"))).unwrap();
}
