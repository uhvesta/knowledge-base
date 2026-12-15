//! The desktop app and `kb serve` open on the same vault at once, as when
//! the web app and the desktop app are both in use: each one's writes show
//! in the other, and writes made at the same moment all land.

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, AppContext as _, Entity, TestAppContext, Window, WindowHandle, px, size};
use kb_app::backend::Backend as _;
use kb_app::local::LocalBackend;
use kb_app::model::Action;
use kb_app::ui::{self, Workspace};
use kb_core::ops::Op;
use kb_core::{Actor, Status, Vault};
use serde_json::{Value, json};

const TOKEN: &str = "shared-vault-test-token-0123";

struct Harness {
    dir: tempfile::TempDir,
    window: WindowHandle<gpui_kit::base::Root>,
    workspace: Entity<Workspace>,
    backend: Arc<LocalBackend>,
    server: SocketAddr,
    _stop: tokio::sync::oneshot::Sender<()>,
    // Last, so the window's tasks and the server go before the runtime.
    _runtime: tokio::runtime::Runtime,
}

impl Harness {
    #[track_caller]
    fn until(&self, cx: &mut TestAppContext, what: &str, mut ready: impl FnMut(&mut Window, &mut App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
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
            std::thread::sleep(Duration::from_millis(20));
            cx.executor().advance_clock(Duration::from_millis(20));
        }
    }

    /// A call to the running server's API.
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        http(self.server, method, path, body)
    }

    fn vault(&self) -> Vault {
        Vault::open(self.dir.path(), Actor::Cli { machine: "test".into() }).unwrap()
    }
}

/// A plain HTTP/1.1 request, read to the end.
fn http(server: SocketAddr, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let mut stream = TcpStream::connect(server).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {server}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let response = String::from_utf8_lossy(&response);
    let (head, rest) = response.split_once("\r\n\r\n").unwrap();
    let status: u16 = head.split(' ').nth(1).unwrap().parse().unwrap();
    // The server may send the body in chunks.
    let text = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let mut out = String::new();
        let mut rest = rest;
        while let Some((size, after)) = rest.split_once("\r\n") {
            let size = usize::from_str_radix(size.trim(), 16).unwrap();
            if size == 0 {
                break;
            }
            out.push_str(&after[..size]);
            rest = &after[size + 2..];
        }
        out
    } else {
        rest.to_string()
    };
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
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
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let handle = runtime.handle().clone();

    // `kb serve`, on a port of its own.
    let options = kb_server::Options {
        vault: dir.path().to_path_buf(),
        addr: "127.0.0.1:0".parse().unwrap(),
        token: TOKEN.into(),
        user: "sam".into(),
        web: kb_server::WebAssets::Dir("/nonexistent".into()),
        cli: None,
    };
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    runtime.spawn(async move {
        kb_server::serve(options, move |addr| ready_tx.send(addr).unwrap(), async {
            let _ = stopped.await;
        })
        .await
        .unwrap();
    });
    let server = ready_rx.recv_timeout(Duration::from_secs(30)).unwrap();

    // The desktop app, watching the vault's files as it does when opened.
    let backend = Arc::new(LocalBackend::new(dir.path().to_path_buf(), Actor::Human("jeff".into())));
    let (watch, changes) = kb_app::watch::watch(dir.path(), &handle).unwrap();
    let mut content = None;
    let for_window = backend.clone();
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let workspace = cx.new(|cx| {
            let mut workspace = Workspace::new(for_window, kb_app::spawn_on(&handle), window, cx);
            workspace.listen(Box::new(watch), changes, cx);
            workspace
        });
        content = Some(workspace.clone());
        gpui_kit::base::Root::new(cx.new(|cx| ui::Shell::new(workspace, cx)), window, cx)
    });
    let harness = Harness {
        dir,
        window,
        workspace: content.unwrap(),
        backend,
        server,
        _stop: stop,
        _runtime: runtime,
    };
    harness.until(cx, "the library to load", |window, _| {
        window.try_find("note-title").is_some()
    });
    harness
}

#[gpui_kit::test]
fn a_change_made_through_the_server_shows_in_the_open_app(cx: &mut TestAppContext) {
    let app = open(cx);
    app.until(cx, "Sync engine design to open", |window, _| {
        window.find("note-title").label() == Some("Sync engine design")
    });
    let (status, _) = app.call(
        "POST",
        "/api/op",
        Some(json!({ "op": "set_status", "note": "Sync engine design", "status": "done" })),
    );
    assert_eq!(status, 200);
    // No reload asked for: the app sees the file change by itself.
    app.until(cx, "the server's new status", |window, _| {
        window.find("status-button").label() == Some("Status: Done")
    });
}

#[gpui_kit::test]
fn a_change_made_in_the_app_reaches_the_servers_search(cx: &mut TestAppContext) {
    let app = open(cx);
    let id = app.vault().resolve("Git primer").unwrap().summary.id;
    app.workspace.update(cx, |workspace, cx| {
        workspace.send(
            Action::Apply(Op::Append {
                note: id,
                section: "Notes".into(),
                text: "Remember the zebracorn rebase trick.".into(),
            }),
            cx,
        )
    });
    // The server keeps its SQLite search index in step with the files.
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        cx.run_until_parked();
        let (status, hits) = app.call("GET", "/api/search?q=zebracorn", None);
        assert_eq!(status, 200, "{hits}");
        if hits.to_string().contains("Git primer") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the server never found the app's edit: {hits}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    // And a status set in the app is what the server reports.
    app.workspace.update(cx, |workspace, cx| {
        let id = app.vault().resolve("Git primer").unwrap().summary.id;
        workspace.send(Action::SetStatus(id, Status::Blocked), cx)
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        cx.run_until_parked();
        let (_, note) = app.call("GET", "/api/note?note=Git%20primer", None);
        if note.to_string().contains("\"blocked\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the server never saw the app's status: {note}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[gpui_kit::test]
fn writes_from_the_app_and_the_server_at_once_all_land(cx: &mut TestAppContext) {
    let app = open(cx);
    cx.run_until_parked();
    let id = app.vault().resolve("Git primer").unwrap().summary.id;
    let commits = |app: &Harness| {
        let vault = app.vault();
        vault.log(Some(&vault.resolve(&id).unwrap()), 1000).unwrap().len()
    };
    let before = commits(&app);
    let server = app.server;
    // Eight writes through the server and eight from the app's own
    // backend, all at the same moment, into the same section of one note.
    let mut writers = Vec::new();
    for i in 0..8 {
        let note = id.clone();
        writers.push(std::thread::spawn(move || {
            let (status, body) = http(
                server,
                "POST",
                "/api/op",
                Some(json!({ "op": "append", "note": note, "section": "Log", "text": format!("from the web {i}") })),
            );
            assert_eq!(status, 200, "{body}");
        }));
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let from_app: Vec<_> = (0..8)
        .map(|i| {
            let reply = app.backend.apply(Op::Append {
                note: id.clone(),
                section: "Log".into(),
                text: format!("from the desktop {i}"),
            });
            runtime.spawn(reply)
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }
    for write in from_app {
        runtime.block_on(write).unwrap().unwrap();
    }
    let text = std::fs::read_to_string(app.dir.path().join(app.vault().resolve(&id).unwrap().summary.path)).unwrap();
    for i in 0..8 {
        assert!(text.contains(&format!("from the web {i}")), "lost a web write:\n{text}");
        assert!(
            text.contains(&format!("from the desktop {i}")),
            "lost a desktop write:\n{text}"
        );
    }
    // Each write is its own commit in the note's history.
    assert_eq!(commits(&app), before + 16);
}
