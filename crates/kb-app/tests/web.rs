//! The browser's app end to end: the same window, reading and writing the
//! vault through `kb serve`'s API as the web build does, with the server's
//! own router standing in for `fetch`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, AppContext as _, Entity, TestAppContext, Window, WindowHandle, px, size};
use http_body_util::BodyExt;
use kb_app::backend::Reply;
use kb_app::remote::{RemoteBackend, Response, Transport};
use kb_app::ui::{self, Workspace};
use kb_core::{Actor, Vault};
use kb_server::{Options, WebAssets};
use serde_json::json;
use tower::ServiceExt;

const TOKEN: &str = "web-test-token-0123456789";

/// `fetch`, as the web build makes it, answered by the server's router.
struct Fetch {
    router: Router,
    token: &'static str,
}

impl Fetch {
    fn send(&self, request: axum::http::request::Builder, body: Body) -> Reply<Response> {
        let request = request
            .header(header::AUTHORIZATION, format!("Bearer {}", self.token))
            .body(body)
            .unwrap();
        let router = self.router.clone();
        Box::pin(async move {
            let Ok(response) = router.oneshot(request).await;
            let status = response.status().as_u16();
            let body = response.into_body().collect().await.map_err(|e| e.to_string())?;
            Ok(Response {
                status,
                body: body.to_bytes().to_vec(),
            })
        })
    }
}

impl Transport for Fetch {
    fn get(&self, path: String) -> Reply<Response> {
        self.send(Request::get(path), Body::empty())
    }

    fn post(&self, path: String, body: Vec<u8>, content_type: &'static str) -> Reply<Response> {
        self.send(
            Request::post(path).header(header::CONTENT_TYPE, content_type),
            Body::from(body),
        )
    }
}

struct Harness {
    dir: tempfile::TempDir,
    router: Router,
    window: WindowHandle<gpui_kit::base::Root>,
    workspace: Entity<Workspace>,
    // Last, so the window's tasks go before the runtime they use.
    runtime: tokio::runtime::Runtime,
}

impl Harness {
    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn vault(&self) -> Vault {
        Vault::open(self.root(), Actor::Cli { machine: "test".into() }).unwrap()
    }

    fn file(&self, title: &str) -> String {
        let path: PathBuf = self.root().join(self.vault().resolve(title).unwrap().summary.path);
        std::fs::read_to_string(path).unwrap()
    }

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

    #[track_caller]
    fn until_open(&self, cx: &mut TestAppContext, title: &str) {
        self.until(cx, &format!("{title} to open"), |window, _| {
            label(window, "note-title").as_deref() == Some(title)
        });
    }

    #[track_caller]
    fn until_file(&self, cx: &mut TestAppContext, title: &str, has: &str) {
        let what = format!("{title}'s file to have {has:?}");
        self.until(cx, &what, |_, _| self.file(title).contains(has));
    }

    /// Someone else's change, through the API.
    fn op(&self, op: serde_json::Value) {
        let router = self.router.clone();
        let status = self.runtime.block_on(async move {
            let request = Request::post("/api/op")
                .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(op.to_string()))
                .unwrap();
            router.oneshot(request).await.unwrap().status()
        });
        assert!(status.is_success(), "{status}");
    }
}

fn label(window: &Window, id: impl Into<gpui_kit::ElementId>) -> Option<String> {
    window.try_find(id).and_then(|e| e.label().map(str::to_string))
}

fn open(cx: &mut TestAppContext) -> Harness {
    open_with(cx, TOKEN)
}

fn open_with(cx: &mut TestAppContext, token: &'static str) -> Harness {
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
    let router = {
        let _inside = runtime.enter();
        kb_server::app(&Options {
            vault: dir.path().into(),
            addr: "127.0.0.1:0".parse().unwrap(),
            token: TOKEN.into(),
            user: "jeff".into(),
            web: WebAssets::Dir(PathBuf::from("/nonexistent")),
            cli: None,
        })
        .unwrap()
    };
    let backend = Arc::new(RemoteBackend::new(Fetch {
        router: router.clone(),
        token,
    }));
    let handle = runtime.handle().clone();
    let mut content = None;
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let workspace = cx.new(|cx| Workspace::new(backend, kb_app::spawn_on(&handle), window, cx));
        content = Some(workspace.clone());
        gpui_kit::base::Root::new(cx.new(|cx| ui::Shell::new(workspace, cx)), window, cx)
    });
    Harness {
        dir,
        router,
        window,
        workspace: content.unwrap(),
        runtime,
    }
}

fn opened(cx: &mut TestAppContext) -> Harness {
    let app = open(cx);
    app.until(cx, "the library to load", |window, _| {
        window.try_find("note-title").is_some()
    });
    app
}

#[gpui_kit::test]
fn opens_the_latest_active_note_from_the_server(cx: &mut TestAppContext) {
    let app = opened(cx);
    app.act(cx, |window, _| {
        assert_eq!(label(window, "note-title").as_deref(), Some("Sync engine design"));
        assert_eq!(window.find("status-button").label(), Some("Status: Active"));
        assert!(window.try_find("flowchart-2").is_some() || window.try_find("flowchart-3").is_some());
    });
}

#[gpui_kit::test]
fn the_status_menu_saves_through_the_server(cx: &mut TestAppContext) {
    let app = opened(cx);
    app.act(cx, |window, cx| window.click("status-button", cx));
    app.act(cx, |window, cx| window.click("set-blocked", cx));
    app.until_file(cx, "Sync engine design", "status: blocked");
    app.until(cx, "the button to show it", |window, _| {
        window.find("status-button").label() == Some("Status: Blocked")
    });
    // The server writes as the person it serves. The file lands before
    // its commit, so wait for the commit too.
    app.until(cx, "the change's commit", |_, _| {
        let log = app.vault().log(None, 1).unwrap();
        log[0].actor.as_deref() == Some("human:jeff")
    });
}

#[gpui_kit::test]
fn the_palette_searches_on_the_server(cx: &mut TestAppContext) {
    let app = opened(cx);
    let key = if kb_app::mac_keys() { "cmd-k" } else { "ctrl-k" };
    app.act(cx, |window, cx| window.press(key, cx));
    app.until(cx, "the palette", |window, _| window.try_find("palette").is_some());
    app.act(cx, |window, cx| window.input("primer", cx));
    app.until(cx, "Git primer to be listed", |window, _| {
        label(window, ("palette-row", 0usize)).as_deref() == Some("Git primer")
    });
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until_open(cx, "Git primer");
}

#[gpui_kit::test]
fn the_palettes_list_keys_work_on_the_web_too(cx: &mut TestAppContext) {
    let app = opened(cx);
    let key = if kb_app::mac_keys() { "cmd-k" } else { "ctrl-k" };
    app.act(cx, |window, cx| window.press(key, cx));
    app.until(cx, "the palette", |window, _| window.try_find("palette").is_some());
    app.act(cx, |window, cx| window.input(">", cx));
    app.until(cx, "the commands", |window, _| {
        window.try_find("palette-count").is_some()
    });
    let count = |window: &Window| label(window, "palette-count").unwrap_or_default();
    let total = app.act(cx, |window, _| count(window).rsplit(' ').next().unwrap().to_string());
    app.act(cx, |window, cx| window.press("end", cx));
    app.until(cx, "the last command", |window, _| {
        count(window) == format!("{total} of {total}")
    });
    app.act(cx, |window, cx| window.press("pageup", cx));
    app.act(cx, |window, cx| window.press("ctrl-p", cx));
    app.until(cx, "a page and a row up", |window, _| {
        let total: usize = total.parse().unwrap();
        count(window) == format!("{} of {total}", total - 9)
    });
}

#[gpui_kit::test]
fn a_pull_request_attaches_and_comes_off_through_the_server(cx: &mut TestAppContext) {
    let app = opened(cx);
    app.act(cx, |window, cx| window.click("add-url", cx));
    app.until(cx, "the URL picker", |window, _| {
        window.try_find("palette-pick").is_some()
    });
    app.act(cx, |window, cx| {
        window.input("https://github.com/uhvesta/knowledge-base/pull/7", cx)
    });
    app.until(cx, "the pull request in the palette", |window, _| {
        label(window, ("palette-row", 0usize)).as_deref() == Some("uhvesta/knowledge-base #7")
    });
    app.act(cx, |window, cx| window.press("enter", cx));
    app.until(cx, "the pull request in the inspector", |window, _| {
        label(window, "attachment-0").as_deref() == Some("uhvesta/knowledge-base #7")
    });
    app.act(cx, |window, cx| window.click("attachment-0", cx));
    app.until(cx, "its buttons", |window, _| {
        window.try_find("open-attachment-0").is_some() && window.try_find("remove-attachment-0").is_some()
    });
    app.act(cx, |window, cx| window.click("remove-attachment-0", cx));
    app.until(cx, "the pull request to go", |window, _| {
        window.try_find("attachment-0").is_none()
    });
}

#[gpui_kit::test]
fn history_reads_versions_and_diffs_from_the_server(cx: &mut TestAppContext) {
    let app = opened(cx);
    app.act(cx, |window, cx| window.click("open-history", cx));
    app.until(cx, "the newest version's change", |window, _| {
        label(window, "version-title").as_deref() == Some("Edit, Commit flow")
            && (0..200usize).any(|i| label(window, ("diff-line", i)).as_deref() == Some("+```yaml"))
    });
}

#[gpui_kit::test]
fn the_comments_panel_lists_the_servers_threads(cx: &mut TestAppContext) {
    let app = opened(cx);
    app.act(cx, |window, cx| window.click("show-comments", cx));
    app.until(cx, "the comments", |window, _| {
        label(window, "comments-open").as_deref() == Some("Open 2")
    });
}

#[gpui_kit::test]
fn a_change_made_elsewhere_shows_up_live(cx: &mut TestAppContext) {
    let app = opened(cx);
    // The web build's change feed: an EventSource on /api/changes, where
    // each `revision` after the first reloads the window.
    let (changes, receiver) = tokio::sync::mpsc::unbounded_channel();
    let router = app.router.clone();
    let feed = app.runtime.spawn(async move {
        let request = Request::get("/api/changes")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap();
        let mut body = router.oneshot(request).await.unwrap().into_body();
        let mut first = true;
        while let Some(Ok(frame)) = body.frame().await {
            if frame.data_ref().is_some() && !std::mem::take(&mut first) && changes.send(()).is_err() {
                break;
            }
        }
    });
    let feed: Box<dyn std::any::Any> = Box::new(AbortOnDrop(feed));
    app.workspace
        .update(cx, |workspace, cx| workspace.listen(feed, receiver, cx));

    app.op(json!({ "op": "set_status", "note": "Sync engine design", "status": "done" }));
    app.until(cx, "the new status", |window, _| {
        window.find("status-button").label() == Some("Status: Done")
    });
}

#[gpui_kit::test]
fn without_the_token_the_window_says_how_to_get_in(cx: &mut TestAppContext) {
    let app = open_with(cx, "wrong-token");
    app.until(cx, "the message", |window, _| {
        window
            .try_find("error")
            .and_then(|e| e.label().map(|l| l.contains("open the link")))
            .unwrap_or(false)
    });
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[gpui_kit::test]
fn the_sidebar_marks_an_agents_change_from_the_server(cx: &mut TestAppContext) {
    let app = opened(cx);
    let id = app.vault().resolve("Conflict resolution spike").unwrap().summary.id;
    app.until(cx, "the agent's mark", |window, _| {
        label(window, format!("agent-change-{id}")).is_some_and(|l| l.starts_with("Changed by Claude Code"))
    });
}
