//! Knowledge Base in the browser. `kb serve` hands out this crate built to
//! WebAssembly; it opens the desktop app's window on a canvas and reads the
//! vault through the server's JSON API.

#![cfg(target_family = "wasm")]

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Context, Poll};

use gpui_kit::*;
use kb_app::assets::Assets;
use kb_app::backend::Reply;
use kb_app::remote::{RemoteBackend, Response, Transport};
use kb_app::ui::{self, Workspace};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

#[wasm_bindgen(start)]
pub fn start() {
    gpui_kit::platform::web_init();
    let window = web_sys::window().expect("no browser window");
    kb_app::use_mac_keys(on_a_mac(&window));
    // The note in the address, as in `/#Roadmap`, opens first.
    let open = window
        .location()
        .hash()
        .ok()
        .map(|hash| hash.trim_start_matches('#').to_string())
        .and_then(|hash| js_sys::decode_uri_component(&hash).ok().map(String::from))
        .filter(|title| !title.is_empty());

    gpui_kit::platform::single_threaded_web()
        .with_assets(Assets)
        .run(move |cx| {
            // The browser has no fonts of its own: the app's go in before
            // gpui-kit looks for its monospace font, and before any text
            // is laid out.
            kb_app::fonts::register(cx);
            gpui_kit::init(cx);
            ui::bind_keys(cx);
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Knowledge Base".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                let workspace = cx.new(|cx| {
                    let backend = Arc::new(RemoteBackend::new(Fetch));
                    let spawn: kb_app::Spawner = Arc::new(wasm_bindgen_futures::spawn_local);
                    let mut workspace = Workspace::new(backend, spawn, window, cx);
                    if let Some((changes, receiver)) = changes() {
                        workspace.listen(Box::new(changes), receiver, cx);
                    }
                    if let Some((picker, receiver)) = files() {
                        workspace.take_files(picker, receiver, cx);
                    }
                    if let Some(title) = open {
                        workspace.send(kb_app::model::Action::Open(title), cx);
                    }
                    workspace
                });
                cx.new(|cx| ui::Shell::new(workspace, cx))
            })
            .detach_and_log_err(cx);
        });
}

fn on_a_mac(window: &web_sys::Window) -> bool {
    let navigator = window.navigator();
    let platform = navigator.platform().unwrap_or_default();
    let agent = navigator.user_agent().unwrap_or_default();
    platform.starts_with("Mac") || agent.contains("Macintosh")
}

/// `kb serve`'s API on the page's own origin. The cookie the server set on
/// the first visit carries the token.
struct Fetch;

impl Transport for Fetch {
    fn get(&self, path: String) -> Reply<Response> {
        request("GET", path, None)
    }

    fn post(&self, path: String, body: Vec<u8>, content_type: &'static str) -> Reply<Response> {
        request("POST", path, Some((body, content_type)))
    }

    fn layout(&self) -> Option<String> {
        storage()?.get_item(LAYOUT_KEY).ok().flatten()
    }

    fn keep_layout(&self, json: String) {
        if let Some(storage) = storage() {
            // A full or blocked storage loses the layout, nothing more.
            let _ = storage.set_item(LAYOUT_KEY, &json);
        }
    }
}

/// Where the browser keeps the window's layout, for this server's pages.
const LAYOUT_KEY: &str = "knowledge-base.layout";

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

fn request(method: &'static str, path: String, body: Option<(Vec<u8>, &'static str)>) -> Reply<Response> {
    Box::pin(OneThread(async move {
        let failed = |error: JsValue| {
            let detail = error.as_string().unwrap_or_else(|| format!("{error:?}"));
            format!("couldn't reach kb serve ({detail}). Check that it's still running.")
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

/// The server's change feed: a message on the channel for each `revision`
/// event, which the workspace answers by reloading.
struct Changes {
    source: web_sys::EventSource,
    _on_revision: Closure<dyn FnMut(web_sys::MessageEvent)>,
}

impl Drop for Changes {
    fn drop(&mut self) {
        self.source.close();
    }
}

fn changes() -> Option<(Changes, tokio::sync::mpsc::UnboundedReceiver<()>)> {
    let source = web_sys::EventSource::new("/api/changes").ok()?;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    // The first event is the revision when the page connected, which the
    // window already shows.
    let mut first = true;
    let on_revision = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |_| {
        if !std::mem::take(&mut first) {
            let _ = sender.send(());
        }
    });
    source
        .add_event_listener_with_callback("revision", on_revision.as_ref().unchecked_ref())
        .ok()?;
    Some((
        Changes {
            source,
            _on_revision: on_revision,
        },
        receiver,
    ))
}

/// Files by name, with their bytes.
type Picked = Vec<(String, Vec<u8>)>;
type Files = tokio::sync::mpsc::UnboundedSender<Picked>;
/// Opens the file chooser; what it picks comes on the receiver.
type Chooser = (Rc<dyn Fn()>, tokio::sync::mpsc::UnboundedReceiver<Picked>);

/// The page's way in for files: a hidden file chooser that "Add file…"
/// opens, and files dropped anywhere on the page. Both go to the open note.
fn files() -> Option<Chooser> {
    let window = web_sys::window()?;
    let document = window.document()?;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();

    let input: web_sys::HtmlInputElement = document.create_element("input").ok()?.dyn_into().ok()?;
    input.set_type("file");
    input.set_multiple(true);
    input.style().set_property("display", "none").ok()?;
    document.body()?.append_child(&input).ok()?;
    let chosen = {
        let input = input.clone();
        let sender = sender.clone();
        Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
            if let Some(list) = input.files() {
                read(list, sender.clone());
            }
            input.set_value("");
        })
    };
    input
        .add_event_listener_with_callback("change", chosen.as_ref().unchecked_ref())
        .ok()?;
    chosen.forget();

    // Dropping a file on the page attaches it, rather than opening it.
    let over = Closure::<dyn FnMut(web_sys::DragEvent)>::new(|event: web_sys::DragEvent| event.prevent_default());
    document
        .add_event_listener_with_callback("dragover", over.as_ref().unchecked_ref())
        .ok()?;
    over.forget();
    let dropped = Closure::<dyn FnMut(web_sys::DragEvent)>::new(move |event: web_sys::DragEvent| {
        event.prevent_default();
        if let Some(list) = event.data_transfer().and_then(|t| t.files()) {
            read(list, sender.clone());
        }
    });
    document
        .add_event_listener_with_callback("drop", dropped.as_ref().unchecked_ref())
        .ok()?;
    dropped.forget();

    let picker: Rc<dyn Fn()> = Rc::new(move || input.click());
    Some((picker, receiver))
}

/// Reads the files' bytes, then hands them on together.
fn read(list: web_sys::FileList, sender: Files) {
    let files: Vec<web_sys::File> = (0..list.length()).filter_map(|i| list.get(i)).collect();
    if files.is_empty() {
        return;
    }
    wasm_bindgen_futures::spawn_local(async move {
        let mut out = Vec::new();
        for file in files {
            if let Ok(buffer) = JsFuture::from(file.array_buffer()).await {
                out.push((file.name(), js_sys::Uint8Array::new(&buffer).to_vec()));
            }
        }
        if !out.is_empty() {
            let _ = sender.send(out);
        }
    });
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
