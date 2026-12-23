//! rb web's editor in the browser. `rb web` hands out this crate built to
//! WebAssembly; it opens rb-app's window on a canvas and reads the reviews
//! through rb web's JSON API.

#![cfg(target_family = "wasm")]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use gpui_kit::*;
use kb_app::assets::Assets;
use kb_app::backend::Reply;
use kb_app::remote::{Response, Transport};
use rb_app::api::Api;
use rb_app::model::{Action, Editor, Route, State};
use rb_app::terminal::{Connection, FromShell, Shell, ToShell};
use rb_app::ui::{self, Workbench};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

#[wasm_bindgen(start)]
pub fn start() {
    gpui_kit::platform::web_init();
    let window = web_sys::window().expect("no browser window");
    let mac = on_a_mac(&window);
    kb_app::use_mac_keys(mac);
    // rb web's links name a review and a file: `/?r=sync-42&f=src/lib.rs`.
    let query = window
        .location()
        .search()
        .ok()
        .and_then(|s| web_sys::UrlSearchParams::new_with_str(&s).ok());
    // And the pull request view's: `/pull/7/files#src/lib.rs:9`.
    let here = address(&window);
    let route = Route::parse(&here.0, &here.1);
    let review = query.as_ref().and_then(|q| q.get("r")).filter(|r| !r.is_empty());
    let file = query.as_ref().and_then(|q| q.get("f")).filter(|f| !f.is_empty());

    gpui_kit::platform::single_threaded_web()
        .with_assets(Assets)
        .run(move |cx| {
            // The browser has no fonts of its own: the app's go in before
            // gpui-kit looks for its monospace font.
            kb_app::fonts::register(cx);
            gpui_kit::init(cx);
            ui::init(mac, cx);
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("rb web".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                let workbench = cx.new(|cx| {
                    let editor = Editor::new(Api::new(Fetch));
                    let spawn: kb_app::Spawner = Arc::new(wasm_bindgen_futures::spawn_local);
                    let mut workbench = Workbench::new(editor, State::new(mac), spawn, window, cx);
                    if let Some((events, receiver)) = events() {
                        workbench.listen(Box::new(events), receiver, cx);
                    }
                    workbench.use_clipboard(Arc::new(copy));
                    workbench.use_shell(Arc::new(WebShell));
                    workbench.use_router(Arc::new(go), format!("{}{}", here.0, here.1));
                    workbench.use_new_tab(Arc::new(open_tab));
                    if route != Route::default() {
                        workbench.send(Action::Navigate(route), cx);
                    }
                    if let Some(review) = review {
                        workbench.send(Action::OpenReview(review), cx);
                    }
                    if let Some(file) = file {
                        workbench.send(Action::OpenFile(file), cx);
                    }
                    workbench
                });
                // Back and forward go where the address says.
                if let Some(mut popped) = popstate() {
                    let router = workbench.clone();
                    cx.spawn(async move |cx| {
                        while let Some((path, hash)) = popped.recv().await {
                            router.update(cx, |w, cx| {
                                w.arrived(format!("{path}{hash}"));
                                w.send(Action::Navigate(Route::parse(&path, &hash)), cx)
                            });
                        }
                    })
                    .detach();
                }
                // rb web says what it was started with, and what `rb
                // config` leaves on.
                let settings = workbench.clone();
                cx.spawn(async move |cx| {
                    let Ok(reply) = request("GET", "/api/settings".into(), None).await else {
                        return;
                    };
                    let said = serde_json::from_slice::<serde_json::Value>(&reply.body).unwrap_or_default();
                    // An rb web from before these settings has them all.
                    let on = |name: &str, unless: bool| said[name].as_bool().unwrap_or(unless);
                    let action = Action::Settings {
                        terminal: on("terminal", false),
                        uh: on("uh", false),
                        uh_extras: on("uh_extras", true),
                        calls_panel: on("calls_panel", true),
                    };
                    settings.update(cx, |w, cx| w.send(action, cx));
                })
                .detach();
                cx.new(|cx| gpui_kit::base::Root::new(workbench, window, cx))
            })
            .detach_and_log_err(cx);
        });
}

/// The address's path with its `?…`, and its `#…`.
fn address(window: &web_sys::Window) -> (String, String) {
    let location = window.location();
    (
        format!(
            "{}{}",
            location.pathname().unwrap_or_else(|_| "/".into()),
            location.search().unwrap_or_default()
        ),
        location.hash().unwrap_or_default(),
    )
}

/// Puts an address in the browser's bar and its history.
fn go(to: String) {
    let Some(window) = web_sys::window() else { return };
    let Ok(history) = window.history() else { return };
    // Typing a filter changes only the `?q=`: that replaces the address
    // instead of adding one to Back for every key.
    let here = window.location().pathname().unwrap_or_default();
    let path = to.split(['?', '#']).next().unwrap_or_default();
    if path == here && to.contains('?') {
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&to));
    } else {
        let _ = history.push_state_with_url(&JsValue::NULL, "", Some(&to));
    }
}

/// Opens an address of this site in a new browser tab.
fn open_tab(to: String) {
    if let Some(window) = web_sys::window() {
        let _ = window.open_with_url_and_target(&to, "_blank");
    }
}

/// The addresses the browser goes back or forward to.
fn popstate() -> Option<tokio::sync::mpsc::UnboundedReceiver<(String, String)>> {
    let window = web_sys::window()?;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let on_pop = Closure::<dyn FnMut(web_sys::PopStateEvent)>::new(move |_| {
        if let Some(window) = web_sys::window() {
            let _ = sender.send(address(&window));
        }
    });
    window
        .add_event_listener_with_callback("popstate", on_pop.as_ref().unchecked_ref())
        .ok()?;
    // The page lives as long as the window, and the listener with it.
    on_pop.forget();
    Some(receiver)
}

fn on_a_mac(window: &web_sys::Window) -> bool {
    let navigator = window.navigator();
    let platform = navigator.platform().unwrap_or_default();
    let agent = navigator.user_agent().unwrap_or_default();
    platform.starts_with("Mac") || agent.contains("Macintosh")
}

/// The browser's clipboard. It takes text only while the page has the
/// user's attention, which a key or a click gives it.
fn copy(text: String) {
    if let Some(window) = web_sys::window() {
        let _ = window.navigator().clipboard().write_text(&text);
    }
}

/// rb web's API on the page's own origin. Its cookie carries the token.
struct Fetch;

impl Transport for Fetch {
    fn get(&self, path: String) -> Reply<Response> {
        request("GET", path, None)
    }

    fn post(&self, path: String, body: Vec<u8>, content_type: &'static str) -> Reply<Response> {
        request("POST", path, Some((body, content_type)))
    }
}

fn request(method: &'static str, path: String, body: Option<(Vec<u8>, &'static str)>) -> Reply<Response> {
    Box::pin(OneThread(async move {
        let failed = |error: JsValue| {
            let detail = error.as_string().unwrap_or_else(|| format!("{error:?}"));
            format!("couldn't reach rb web ({detail}). Check that it's still running.")
        };
        let init = web_sys::RequestInit::new();
        init.set_method(method);
        init.set_credentials(web_sys::RequestCredentials::SameOrigin);
        if let Some((body, content_type)) = body {
            let headers = web_sys::Headers::new().map_err(failed)?;
            headers.set("Content-Type", content_type).map_err(failed)?;
            init.set_headers(&headers);
            init.set_body(&js_sys::Uint8Array::from(body.as_slice()));
        }
        let window = web_sys::window().ok_or("no browser window")?;
        let response: web_sys::Response = JsFuture::from(window.fetch_with_str_and_init(&path, &init))
            .await
            .map_err(failed)?
            .dyn_into()
            .map_err(failed)?;
        let buffer = JsFuture::from(response.array_buffer().map_err(failed)?)
            .await
            .map_err(failed)?;
        Ok(Response {
            status: response.status(),
            body: js_sys::Uint8Array::new(&buffer).to_vec(),
        })
    }))
}

/// The terminal's shells: rb web runs each in the review's folder and
/// talks to it over a WebSocket, which carries the page's cookie.
struct WebShell;

impl Shell for WebShell {
    fn open(&self, review: &str, cols: u16, rows: u16) -> Connection {
        let (to, mut inbox) = tokio::sync::mpsc::unbounded_channel::<ToShell>();
        let (out, from) = tokio::sync::mpsc::unbounded_channel();
        let location = web_sys::window().map(|w| w.location());
        let host = location.as_ref().and_then(|l| l.host().ok()).unwrap_or_default();
        let secure = location
            .as_ref()
            .and_then(|l| l.protocol().ok())
            .is_some_and(|p| p == "https:");
        let url = format!(
            "{}://{host}/api/terminal?r={}&cols={cols}&rows={rows}",
            if secure { "wss" } else { "ws" },
            String::from(js_sys::encode_uri_component(review)),
        );
        let ws = match web_sys::WebSocket::new(&url) {
            Ok(ws) => ws,
            Err(_) => {
                let _ = out.send(FromShell::Ended(Some("couldn't reach rb web".into())));
                return Connection { to, from };
            }
        };
        ws.set_binary_type(web_sys::BinaryType::Arraybuffer);
        let (opened, is_open) = tokio::sync::oneshot::channel::<()>();
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Some(opened)));
        let on_open = {
            let opened = opened.clone();
            Closure::<dyn FnMut()>::new(move || {
                if let Some(opened) = opened.borrow_mut().take() {
                    let _ = opened.send(());
                }
            })
        };
        let on_message = {
            let out = out.clone();
            Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
                if let Ok(buffer) = event.data().dyn_into::<js_sys::ArrayBuffer>() {
                    let _ = out.send(FromShell::Bytes(js_sys::Uint8Array::new(&buffer).to_vec()));
                }
            })
        };
        let on_close = Closure::<dyn FnMut(web_sys::CloseEvent)>::new(move |event: web_sys::CloseEvent| {
            // Never opened: the task waiting for it ends.
            opened.borrow_mut().take();
            let why = (event.code() != 1000).then(|| {
                let reason = event.reason();
                if reason.is_empty() {
                    "rb web closed it".to_string()
                } else {
                    reason
                }
            });
            let _ = out.send(FromShell::Ended(why));
        });
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
        wasm_bindgen_futures::spawn_local(async move {
            let _keep = (on_open, on_message, on_close);
            if is_open.await.is_ok() {
                while let Some(message) = inbox.recv().await {
                    let sent = match message {
                        ToShell::Bytes(bytes) => ws.send_with_u8_array(&bytes),
                        ToShell::Resize { cols, rows } => {
                            ws.send_with_str(&format!("{{\"cols\":{cols},\"rows\":{rows}}}"))
                        }
                    };
                    if sent.is_err() {
                        break;
                    }
                }
            }
            // The terminal went away, or the shell did.
            let _ = ws.close();
        });
        Connection { to, from }
    }
}

/// rb web's change feed: the name of each review that changed.
struct Events {
    source: web_sys::EventSource,
    _on_message: Closure<dyn FnMut(web_sys::MessageEvent)>,
}

impl Drop for Events {
    fn drop(&mut self) {
        self.source.close();
    }
}

fn events() -> Option<(Events, tokio::sync::mpsc::UnboundedReceiver<String>)> {
    let source = web_sys::EventSource::new("/api/events").ok()?;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let on_message = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
        let name = event
            .data()
            .as_string()
            .and_then(|data| serde_json::from_str::<serde_json::Value>(&data).ok())
            .and_then(|v| v["review"].as_str().map(String::from));
        if let Some(name) = name {
            let _ = sender.send(name);
        }
    });
    source.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    Some((
        Events {
            source,
            _on_message: on_message,
        },
        receiver,
    ))
}

/// The store wants `Send` futures; the browser's aren't. This build has one
/// thread (no `atomics`), so nothing is ever sent across one.
struct OneThread<F>(F);

// SAFETY: wasm32-unknown-unknown without the `atomics` feature runs on a
// single thread, so the future is only ever polled where it was made.
#[cfg(not(target_feature = "atomics"))]
unsafe impl<F> Send for OneThread<F> {}

impl<F: Future> Future for OneThread<F> {
    type Output = F::Output;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        // SAFETY: the inner future is never moved out of the pin.
        unsafe { self.map_unchecked_mut(|this| &mut this.0) }.poll(cx)
    }
}
