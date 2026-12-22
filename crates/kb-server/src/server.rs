//! `kb serve`: the web app, the JSON API and live updates for one vault.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use kb_core::{Actor, Error, Filter, Vault, screens};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};

use crate::api::{self, ListQuery, Op};
use crate::index::{Index, IndexError};
use crate::web::WebAssets;

/// The cookie that carries the access token after the first visit.
const COOKIE: &str = "kb_token";

pub struct Options {
    pub vault: PathBuf,
    pub addr: SocketAddr,
    /// Required on every API call, as a cookie or `Authorization: Bearer`.
    pub token: String,
    /// The person using the web app; their edits are `human:<user>`.
    pub user: String,
    pub web: WebAssets,
    /// Runs kb commands sent by kb on other computers (`POST /api/cli`).
    /// Without it the server takes only the web app's API.
    pub cli: Option<api::CliHandler>,
}

#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    #[error(transparent)]
    Vault(#[from] Error),

    #[error(transparent)]
    Index(#[from] IndexError),

    #[error("couldn't listen on {addr}: {source}. Is another kb serve running? Try --port.")]
    Bind {
        addr: SocketAddr,
        #[source]
        source: std::io::Error,
    },

    #[error("the server stopped: {0}")]
    Serve(#[source] std::io::Error),

    #[error("couldn't watch {path} for changes: {source}")]
    Watch {
        path: PathBuf,
        #[source]
        source: notify::Error,
    },
}

struct AppState {
    root: PathBuf,
    user: String,
    token: String,
    index: Mutex<Index>,
    revision: AtomicU64,
    changes: broadcast::Sender<u64>,
    web: WebAssets,
    cli: Option<api::CliHandler>,
}

impl AppState {
    fn vault(&self) -> Result<Vault, Error> {
        let mut vault = Vault::open(&self.root, Actor::Human(self.user.clone()))?;
        vault.set_settings(kb_core::global::settings_at(&self.root));
        Ok(vault)
    }

    /// Re-reads changed files into the index; if anything changed, bumps
    /// the revision and tells connected clients.
    fn refresh(&self) -> Result<(), ApiError> {
        let vault = self.vault()?;
        let stats = self.index.lock().unwrap_or_else(|e| e.into_inner()).sync(&vault)?;
        if stats.changed() {
            let rev = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
            let _ = self.changes.send(rev);
        }
        Ok(())
    }

    fn index(&self) -> std::sync::MutexGuard<'_, Index> {
        self.index.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Builds the app for a vault, indexing it first. `serve` adds the file
/// watcher and the listener; tests call this directly.
pub fn app(options: &Options) -> Result<Router, ServeError> {
    build(options).map(|(router, _)| router)
}

fn build(options: &Options) -> Result<(Router, Arc<AppState>), ServeError> {
    let vault = Vault::open(&options.vault, Actor::Human(options.user.clone()))?;
    let mut index = Index::open(vault.root())?;
    index.sync(&vault)?;
    let (changes, _) = broadcast::channel(64);
    let state = Arc::new(AppState {
        root: vault.root().to_path_buf(),
        user: options.user.clone(),
        token: options.token.clone(),
        index: Mutex::new(index),
        revision: AtomicU64::new(1),
        changes,
        web: options.web.clone(),
        cli: options.cli.clone(),
    });
    Ok((router(state.clone()), state))
}

fn router(state: Arc<AppState>) -> Router {
    let api = Router::new()
        .route("/info", get(info))
        .route("/notes", get(list))
        .route("/search", get(search))
        .route("/note", get(note))
        .route("/tree", get(tree))
        .route("/graph", get(graph))
        .route("/log", get(log))
        .route("/diff", get(diff))
        .route("/version", get(version))
        .route("/events", get(events))
        .route("/comments", get(comments))
        .route("/thread", get(thread))
        .route("/changes", get(changes))
        .route("/op", post(op))
        .route("/attachments", get(attachments))
        .route("/attachment", get(attachment))
        .route(
            "/attach",
            post(attach).layer(axum::extract::DefaultBodyLimit::max(
                kb_core::attachments::MAX_SIZE as usize + 64 * 1024,
            )),
        )
        .route("/screens/library", get(screen_library))
        .route("/screens/detail", get(screen_detail))
        .route("/screens/search", get(screen_search))
        .route("/screens/revisions", get(screen_revisions))
        .route("/screens/version", get(screen_version))
        .route("/screens/attachment-diff", get(screen_attachment_diff))
        .route(
            "/cli",
            post(cli).layer(axum::extract::DefaultBodyLimit::max(
                // A command may carry an attachment, base64 in JSON.
                kb_core::attachments::MAX_SIZE as usize * 2 + 1024 * 1024,
            )),
        )
        // Packing goes inside the token check, so nobody unpacks a body for
        // a caller without the token.
        .route_layer(axum::middleware::from_fn(compression))
        .route_layer(axum::middleware::from_fn_with_state(state.clone(), require_token));
    Router::new()
        .nest("/api", api)
        .fallback(get(static_file))
        .with_state(state)
}

/// Runs the server until `shutdown` resolves. `ready` runs once the port
/// is open, so a printed link always works.
pub async fn serve(
    options: Options,
    ready: impl FnOnce(SocketAddr),
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), ServeError> {
    let (router, state) = build(&options)?;
    let _watcher = watch(state.clone())?;
    let listener = tokio::net::TcpListener::bind(options.addr)
        .await
        .map_err(|source| ServeError::Bind {
            addr: options.addr,
            source,
        })?;
    ready(listener.local_addr().unwrap_or(options.addr));
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown)
        .await
        .map_err(ServeError::Serve)
}

/// Watches the vault's files so edits made outside the app (another
/// editor, `kb` in a terminal, `git pull`) reach open browsers.
fn watch(state: Arc<AppState>) -> Result<notify::RecommendedWatcher, ServeError> {
    use notify::Watcher;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let root = state.root.clone();
    let cache = root.join(".kb").join("cache");
    let git = root.join(".git");
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event
            && event
                .paths
                .iter()
                .any(|p| !p.starts_with(&cache) && !p.starts_with(&git))
        {
            let _ = tx.send(());
        }
    })
    .map_err(|source| ServeError::Watch {
        path: root.clone(),
        source,
    })?;
    watcher
        .watch(&root, notify::RecursiveMode::Recursive)
        .map_err(|source| ServeError::Watch {
            path: root.clone(),
            source,
        })?;
    tokio::spawn(async move {
        while rx.recv().await.is_some() {
            // Let a burst of writes (a save, a commit) settle, then sync once.
            tokio::time::sleep(Duration::from_millis(150)).await;
            while rx.try_recv().is_ok() {}
            let state = state.clone();
            let _ = tokio::task::spawn_blocking(move || state.refresh()).await;
        }
    });
    Ok(watcher)
}

// Errors

struct ApiError(ApiErrorKind);

enum ApiErrorKind {
    Vault(Error),
    Index(IndexError),
    BadRequest(String),
}

impl From<Error> for ApiError {
    fn from(e: Error) -> Self {
        ApiError(ApiErrorKind::Vault(e))
    }
}

impl From<IndexError> for ApiError {
    fn from(e: IndexError) -> Self {
        ApiError(ApiErrorKind::Index(e))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message, candidates) = match &self.0 {
            ApiErrorKind::Vault(e) => {
                let (status, code) = match e {
                    Error::NotFound { .. } | Error::NotAVault { .. } => (StatusCode::NOT_FOUND, "not_found"),
                    Error::Ambiguous { .. } => (StatusCode::CONFLICT, "ambiguous"),
                    Error::Invalid(_) | Error::Parse { .. } | Error::BadStatus { .. } | Error::AlreadyAVault { .. } => {
                        (StatusCode::UNPROCESSABLE_ENTITY, "invalid")
                    }
                    Error::Refused(_) => (StatusCode::FORBIDDEN, "refused"),
                    _ => (StatusCode::INTERNAL_SERVER_ERROR, "failed"),
                };
                let candidates = match e {
                    Error::Ambiguous { candidates, .. } => candidates.clone(),
                    _ => Vec::new(),
                };
                (status, code, e.to_string(), candidates)
            }
            ApiErrorKind::Index(e) => (StatusCode::INTERNAL_SERVER_ERROR, "failed", e.to_string(), Vec::new()),
            ApiErrorKind::BadRequest(m) => (StatusCode::BAD_REQUEST, "invalid", m.clone(), Vec::new()),
        };
        let body = json!({ "error": { "code": code, "message": message, "candidates": candidates } });
        (status, Json(body)).into_response()
    }
}

type ApiResult = Result<Json<Value>, ApiError>;

/// Runs blocking vault work off the async threads.
async fn blocking<T: Send + 'static>(
    state: &Arc<AppState>,
    work: impl FnOnce(&AppState) -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    let state = state.clone();
    tokio::task::spawn_blocking(move || work(&state))
        .await
        .unwrap_or_else(|e| Err(ApiError(ApiErrorKind::BadRequest(format!("the request failed: {e}")))))
}

fn to_json<T: serde::Serialize>(value: T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

// Auth

fn token_matches(given: &str, expected: &str) -> bool {
    // Constant time, so the token can't be guessed a byte at a time.
    given.len() == expected.len()
        && given
            .bytes()
            .zip(expected.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

fn presented_token(headers: &HeaderMap) -> Option<String> {
    if let Some(bearer) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    {
        return Some(bearer.trim().to_string());
    }
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE)
        .map(|(_, v)| v.to_string())
}

async fn require_token(
    State(state): State<Arc<AppState>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    match presented_token(request.headers()) {
        Some(t) if token_matches(&t, &state.token) => next.run(request).await,
        _ => (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "code": "unauthorized", "message": "open the link `kb serve` printed, or send the token as `Authorization: Bearer <token>`.", "candidates": [] } })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct TokenQuery {
    token: Option<String>,
}

/// Serves the web app. The first visit carries `?token=`; it's swapped for
/// a cookie so the token leaves the address bar and history.
async fn static_file(
    State(state): State<Arc<AppState>>,
    Query(q): Query<TokenQuery>,
    uri: axum::http::Uri,
    headers: HeaderMap,
) -> Response {
    if let Some(token) = q.token {
        if token_matches(&token, &state.token) {
            let cookie = format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict");
            let mut response = Redirect::to(uri.path()).into_response();
            if let Ok(value) = HeaderValue::from_str(&cookie) {
                response.headers_mut().insert(header::SET_COOKIE, value);
            }
            return response;
        }
        return (
            StatusCode::UNAUTHORIZED,
            "That link's token doesn't match this server. Open the link kb serve printed.",
        )
            .into_response();
    }
    let path = uri.path().trim_start_matches('/');
    let takes_gzip = headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|coding| {
            coding
                .split(';')
                .next()
                .is_some_and(|c| c.trim().eq_ignore_ascii_case("gzip"))
        });
    match state
        .web
        .get(path, takes_gzip)
        .or_else(|| state.web.get("index.html", takes_gzip))
    {
        Some(asset) => {
            let cache = if path.is_empty() || path == "index.html" {
                "no-cache"
            } else {
                "public, max-age=300"
            };
            let mut response = (
                [
                    (header::CONTENT_TYPE, asset.mime),
                    (header::CACHE_CONTROL, cache),
                    (header::VARY, "Accept-Encoding"),
                ],
                asset.bytes,
            )
                .into_response();
            if asset.gzipped {
                response
                    .headers_mut()
                    .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            }
            response
        }
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

// Reads

async fn info(State(state): State<Arc<AppState>>) -> ApiResult {
    blocking(&state, |s| {
        let index = s.index();
        let counts: serde_json::Map<String, Value> = index
            .counts()?
            .into_iter()
            .map(|(status, n)| (status.to_string(), json!(n)))
            .collect();
        Ok(Json(json!({
            "vault": s.root,
            "name": s.root.file_name().map(|n| n.to_string_lossy().into_owned()),
            "actor": Actor::Human(s.user.clone()).to_string(),
            "revision": s.revision.load(Ordering::SeqCst),
            "counts": counts,
            "storage": index.stats()?,
        })))
    })
    .await
}

async fn list(State(state): State<Arc<AppState>>, Query(q): Query<ListQuery>) -> ApiResult {
    let filter: Filter = q.into();
    blocking(&state, move |s| Ok(Json(to_json(s.index().list(&filter)?)))).await
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    limit: Option<usize>,
}

async fn search(State(state): State<Arc<AppState>>, Query(q): Query<SearchQuery>) -> ApiResult {
    blocking(&state, move |s| {
        Ok(Json(to_json(s.index().search(&q.q, q.limit.unwrap_or(50).min(500))?)))
    })
    .await
}

#[derive(Deserialize)]
struct NoteQuery {
    note: String,
    at: Option<String>,
    limit: Option<usize>,
}

async fn note(State(state): State<Arc<AppState>>, Query(q): Query<NoteQuery>) -> ApiResult {
    blocking(&state, move |s| Ok(Json(to_json(s.vault()?.view(&q.note)?)))).await
}

async fn tree(State(state): State<Arc<AppState>>) -> ApiResult {
    blocking(&state, |s| Ok(Json(to_json(s.vault()?.graph()?.tree())))).await
}

#[derive(Deserialize)]
struct GraphQuery {
    note: Option<String>,
    depth: Option<usize>,
}

async fn graph(State(state): State<Arc<AppState>>, Query(q): Query<GraphQuery>) -> ApiResult {
    blocking(&state, move |s| {
        let vault = s.vault()?;
        let graph = vault.graph()?;
        Ok(Json(to_json(match q.note {
            Some(note) => graph.local(&vault.resolve(&note)?.summary.id, q.depth.unwrap_or(1)),
            None => graph,
        })))
    })
    .await
}

async fn log(State(state): State<Arc<AppState>>, Query(q): Query<NoteQuery>) -> ApiResult {
    blocking(&state, move |s| {
        let vault = s.vault()?;
        let stored = vault.resolve(&q.note)?;
        Ok(Json(to_json(vault.log(Some(&stored), q.limit.unwrap_or(50))?)))
    })
    .await
}

async fn diff(State(state): State<Arc<AppState>>, Query(q): Query<NoteQuery>) -> ApiResult {
    blocking(&state, move |s| {
        let vault = s.vault()?;
        let stored = vault.resolve(&q.note)?;
        Ok(Json(
            json!({ "note": stored.summary, "diff": vault.diff(&stored, q.at.as_deref())? }),
        ))
    })
    .await
}

/// A note's text at a commit, cached compressed in the index.
async fn version(State(state): State<Arc<AppState>>, Query(q): Query<NoteQuery>) -> ApiResult {
    blocking(&state, move |s| {
        let at =
            q.at.ok_or_else(|| ApiError(ApiErrorKind::BadRequest("pass ?at=<commit>".into())))?;
        let vault = s.vault()?;
        let stored = vault.resolve(&q.note)?;
        let key = format!("{at}:{}", stored.summary.path);
        let cached = s.index().blob(&key)?;
        let text = match cached {
            Some(text) => Some(text),
            None => {
                let text = vault.note_at(&stored, &at)?;
                // Only full commit ids are stable keys; a branch name moves.
                if let Some(text) = &text
                    && at.len() == 40
                {
                    s.index().put_blob(&key, text)?;
                }
                text
            }
        };
        Ok(Json(json!({ "note": stored.summary, "at": at, "text": text })))
    })
    .await
}

#[derive(Deserialize)]
struct OptionalNote {
    note: Option<String>,
}

async fn events(State(state): State<Arc<AppState>>, Query(q): Query<OptionalNote>) -> ApiResult {
    blocking(&state, move |s| {
        let vault = s.vault()?;
        let id = q.note.map(|n| vault.resolve(&n)).transpose()?.map(|n| n.summary.id);
        Ok(Json(to_json(vault.events(id.as_deref())?)))
    })
    .await
}

async fn comments(State(state): State<Arc<AppState>>, Query(q): Query<NoteQuery>) -> ApiResult {
    blocking(&state, move |s| Ok(Json(to_json(s.vault()?.comments(&q.note)?)))).await
}

#[derive(Deserialize)]
struct ThreadQuery {
    thread: String,
}

async fn thread(State(state): State<Arc<AppState>>, Query(q): Query<ThreadQuery>) -> ApiResult {
    blocking(&state, move |s| {
        let (thread, events) = s.vault()?.thread(&q.thread)?;
        Ok(Json(json!({ "thread": thread, "events": events })))
    })
    .await
}

/// Server-sent events: one `revision` event now, then one each time the
/// vault changes. A client that falls behind just gets the newest.
async fn changes(State(state): State<Arc<AppState>>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let first = state.revision.load(Ordering::SeqCst);
    let later = BroadcastStream::new(state.changes.subscribe()).filter_map(|rev| rev.ok());
    let stream = tokio_stream::once(first)
        .chain(later)
        .map(|rev| Ok(Event::default().event("revision").data(rev.to_string())));
    Sse::new(stream).keep_alive(KeepAlive::default())
}

// The app's screens, as the desktop app reads them from the vault, so
// the browser build shows the same.

async fn screen_library(State(state): State<Arc<AppState>>) -> ApiResult {
    blocking(&state, |s| Ok(Json(to_json(screens::library(&s.vault()?)?)))).await
}

async fn screen_detail(State(state): State<Arc<AppState>>, Query(q): Query<NoteQuery>) -> ApiResult {
    blocking(&state, move |s| {
        Ok(Json(to_json(screens::detail(&s.vault()?, &q.note)?)))
    })
    .await
}

async fn screen_search(State(state): State<Arc<AppState>>, Query(q): Query<SearchQuery>) -> ApiResult {
    blocking(&state, move |s| Ok(Json(to_json(s.vault()?.search(&q.q)?)))).await
}

async fn screen_revisions(State(state): State<Arc<AppState>>, Query(q): Query<NoteQuery>) -> ApiResult {
    blocking(&state, move |s| {
        Ok(Json(to_json(screens::revisions(&s.vault()?, &q.note)?)))
    })
    .await
}

async fn screen_version(State(state): State<Arc<AppState>>, Query(q): Query<NoteQuery>) -> ApiResult {
    blocking(&state, move |s| {
        let at =
            q.at.ok_or_else(|| ApiError(ApiErrorKind::BadRequest("pass ?at=<commit>".into())))?;
        Ok(Json(to_json(screens::version(&s.vault()?, &q.note, &at)?)))
    })
    .await
}

#[derive(Deserialize)]
struct AttachmentDiffQuery {
    note: String,
    name: String,
    at: Option<String>,
    #[serde(default)]
    refresh: bool,
}

/// An attachment as a diff: a patch as it is, a code file's change, or a
/// pull request's diff, fetched once and read from the vault's cache after.
async fn screen_attachment_diff(State(state): State<Arc<AppState>>, Query(q): Query<AttachmentDiffQuery>) -> ApiResult {
    blocking(&state, move |s| {
        let fetch = kb_core::attachments::code::Web;
        Ok(Json(to_json(s.vault()?.attachment_diff(
            &q.note,
            &q.name,
            q.at.as_deref(),
            Some(&fetch),
            q.refresh,
        )?)))
    })
    .await
}

// Writes

#[derive(Deserialize)]
struct FileQuery {
    note: String,
    name: String,
    #[serde(default)]
    place: kb_core::Place,
}

async fn attachments(State(state): State<Arc<AppState>>, Query(q): Query<NoteQuery>) -> ApiResult {
    blocking(&state, move |s| Ok(Json(to_json(s.vault()?.attachments(&q.note)?)))).await
}

/// One attached file's bytes. Only images keep their own type; anything
/// else comes as plain text or a download, so a page can't run from it.
async fn attachment(State(state): State<Arc<AppState>>, Query(q): Query<FileQuery>) -> Result<Response, ApiError> {
    let name = q.name.clone();
    let bytes = blocking(&state, move |s| Ok(s.vault()?.read_attachment(&q.note, &q.name)?)).await?;
    let kind = kb_core::AttachmentKind::of(&name);
    let lower = name.to_ascii_lowercase();
    let content_type = match kind {
        kb_core::AttachmentKind::Image if lower.ends_with(".png") => "image/png",
        kb_core::AttachmentKind::Image if lower.ends_with(".gif") => "image/gif",
        kb_core::AttachmentKind::Image if lower.ends_with(".webp") => "image/webp",
        kb_core::AttachmentKind::Image if lower.ends_with(".bmp") => "image/bmp",
        kb_core::AttachmentKind::Image => "image/jpeg",
        kb_core::AttachmentKind::Diff | kb_core::AttachmentKind::Text | kb_core::AttachmentKind::Link => {
            "text/plain; charset=utf-8"
        }
        kb_core::AttachmentKind::File => "application/octet-stream",
    };
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox"));
    if kind == kb_core::AttachmentKind::File {
        headers.insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("attachment"));
    }
    Ok(response)
}

/// Attaches the request's body, as it is, to a note.
async fn attach(State(state): State<Arc<AppState>>, Query(q): Query<FileQuery>, body: axum::body::Bytes) -> ApiResult {
    blocking(&state, move |s| {
        let change = s.vault()?.attach(&q.note, &q.name, &body, q.place)?;
        s.refresh()?;
        Ok(Json(json!({ "note": change.note.summary, "commit": change.commit })))
    })
    .await
}

/// Runs a kb command from another computer's kb on this vault.
async fn cli(State(state): State<Arc<AppState>>, body: axum::body::Bytes) -> ApiResult {
    let Some(handler) = state.cli.clone() else {
        return Err(ApiError(ApiErrorKind::BadRequest(
            "this server doesn't run kb commands. Start it with `kb serve`.".into(),
        )));
    };
    let request: api::CliRequest = serde_json::from_slice(&body)
        .map_err(|e| ApiError(ApiErrorKind::BadRequest(format!("not a kb command: {e}"))))?;
    blocking(&state, move |s| {
        let reply = handler(&s.root, request);
        s.refresh()?;
        Ok(Json(to_json(reply)))
    })
    .await
}

/// Unpacks request bodies sent as zstd or LZ4, and packs answers worth
/// packing in whichever of the two the caller takes (see `codec`).
async fn compression(request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    use crate::codec::{self, Accepts};
    let accepts = request
        .headers()
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(Accepts::parse)
        .unwrap_or_default();
    let packed_as = request
        .headers()
        .get(header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let request = match packed_as {
        None => request,
        Some(encoding) => {
            let (mut parts, body) = request.into_parts();
            let unpacked = match axum::body::to_bytes(body, codec::MAX_UNPACKED as usize).await {
                Ok(bytes) => tokio::task::spawn_blocking(move || codec::decode(Some(&encoding), &bytes))
                    .await
                    .unwrap_or_else(|e| Err(std::io::Error::other(e))),
                Err(e) => Err(std::io::Error::other(e)),
            };
            match unpacked {
                Ok(bytes) => {
                    parts.headers.remove(header::CONTENT_ENCODING);
                    parts.headers.remove(header::CONTENT_LENGTH);
                    axum::extract::Request::from_parts(parts, axum::body::Body::from(bytes))
                }
                Err(e) => {
                    return ApiError(ApiErrorKind::BadRequest(format!("couldn't unpack the request: {e}")))
                        .into_response();
                }
            }
        }
    };
    let response = next.run(request).await;
    if accepts == Accepts::default() || response.headers().contains_key(header::CONTENT_ENCODING) {
        return response;
    }
    let kind = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    // Live updates stream; pictures, video and archives are packed already.
    let packed_already = ["text/event-stream", "image/", "video/", "audio/", "zip", "gzip", "zstd"]
        .iter()
        .any(|k| kind.contains(k));
    if packed_already {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, usize::MAX).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let (encoding, bytes) = tokio::task::spawn_blocking(move || codec::pack(bytes.to_vec(), accepts))
        .await
        .unwrap_or_else(|_| (None, Vec::new()));
    parts
        .headers
        .insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    if let Some(encoding) = encoding {
        parts
            .headers
            .insert(header::CONTENT_ENCODING, HeaderValue::from_static(encoding));
        parts.headers.remove(header::CONTENT_LENGTH);
    }
    Response::from_parts(parts, axum::body::Body::from(bytes))
}

async fn op(State(state): State<Arc<AppState>>, body: axum::body::Bytes) -> ApiResult {
    let op: Op = serde_json::from_slice(&body)
        .map_err(|e| ApiError(ApiErrorKind::BadRequest(format!("not a valid op: {e}"))))?;
    blocking(&state, move |s| {
        let result = api::apply(&s.vault()?, op)?;
        s.refresh()?;
        Ok(Json(result))
    })
    .await
}
