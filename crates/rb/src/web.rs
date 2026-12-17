//! `rb web`: a page for reading reviews in a browser, for when you're on a
//! computer without your editor, or reviewing a box you reach over SSH.
//!
//! It serves one page, built into rb, and a small JSON API, on 127.0.0.1
//! only, so it's like a desktop app: open localhost:7420 and it's there.
//! Other sites open in the same browser can't read it or post to it: it
//! answers only to its own host name, takes changes only as JSON from its
//! own origin, and turns away other sites' requests. On a computer other
//! people log in to, `--token` puts it behind a token too. The page is Monaco, the
//! editor inside VS Code, with file tabs and its diff editor, beside a
//! folder tree that colours the review's changes the way the editor
//! plugins do. Everything comes from the same reviews the plugins read,
//! so clearing a file or resolving a comment here does it there too. It is
//! read-only apart from comments and Clear.
//!
//! `rb web --ssh devbox` starts it on devbox, forwards its port here and
//! keeps the forward up, so the page is at localhost:7420.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::comments::{self, New};
use crate::store::{Side, State, Store};
use crate::{Error, git, review};

/// The page and its scripts, gzipped. `scripts/build-rb-web.sh` makes
/// them from crates/rb/web and writes this list.
mod assets {
    include!("../web/dist/assets.rs");
}

pub const DEFAULT_PORT: u16 = 7420;

pub struct Options {
    pub port: u16,
    pub open: bool,
    pub ssh: Option<String>,
    /// The command that runs rb on the SSH host.
    pub remote_rb: Option<String>,
    /// Quit when stdin closes; set by `--ssh` on the far side.
    pub lifeline: bool,
    /// Only answer a browser that opened the address with a token.
    pub token: bool,
    /// Read the token from stdin's first line instead of making one.
    pub token_stdin: bool,
    pub json: bool,
}

pub fn run(options: Options) -> Result<(), Error> {
    if let Some(host) = options.ssh.clone() {
        return over_ssh(&host, &options);
    }
    git::NO_PROMPT.store(true, std::sync::atomic::Ordering::Relaxed);
    let store = Store::open()?;
    let listener = TcpListener::bind(("127.0.0.1", options.port)).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrInUse {
            Error::new(format!(
                "Port {} is in use here, maybe by another rb web. --port picks another.",
                options.port
            ))
        } else {
            Error::new(format!("Couldn't listen on 127.0.0.1:{}: {e}", options.port))
        }
    })?;
    let port = listener.local_addr().map_err(|e| Error::new(e.to_string()))?.port();

    let token = if options.token_stdin {
        let mut given = String::new();
        let _ = std::io::stdin().read_line(&mut given);
        let given = given.trim().to_string();
        if given.len() < 32 || !given.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(Error::new("The token on stdin isn't one rb made."));
        }
        Some(given)
    } else if options.token {
        Some(token()?)
    } else {
        None
    };
    let url = match &token {
        Some(token) => format!("http://127.0.0.1:{port}/?t={token}"),
        None => format!("http://127.0.0.1:{port}/"),
    };
    let count = store.load().map(|s| s.reviews.len()).unwrap_or(0);
    if options.json {
        println!("{}", json!({ "port": port, "url": url, "checkouts": count }));
    } else {
        println!(
            "rb web: serving {} on 127.0.0.1:{port}, for this computer only.\n\nOpen {url}\n",
            plural(count, "checkout")
        );
        if std::env::var_os("SSH_CONNECTION").is_some() {
            println!(
                "You're on this computer over SSH. From your own computer, `rb web --ssh {}`\n\
                 starts this and forwards it for you, or forward it yourself:\n  ssh -N -L {port}:127.0.0.1:{port} {}\n\
                 and open http://localhost:{port}/ there.{}",
                host_name(),
                host_name(),
                if token.is_some() {
                    ", adding the ?t= part of the address above"
                } else {
                    ""
                }
            );
        }
        println!("Ctrl-C stops it.");
    }
    let _ = std::io::stdout().flush();
    if options.lifeline {
        // The far end of `rb web --ssh` closes stdin when it stops.
        std::thread::spawn(move || {
            for line in std::io::stdin().lines() {
                if line.is_err() {
                    break;
                }
            }
            std::process::exit(0);
        });
    }
    if options.open && std::env::var_os("SSH_CONNECTION").is_none() {
        open_browser(&url);
    }

    let shared = Arc::new(Shared {
        home: store.home.clone(),
        cookie: format!(
            "rb-{}",
            &hex(&Sha256::digest(token.as_deref().unwrap_or("").as_bytes()))[..8]
        ),
        token,
        listeners: Mutex::new(Vec::new()),
        writing: Mutex::new(()),
    });
    let watcher = shared.clone();
    std::thread::spawn(move || watch(&watcher));
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let shared = shared.clone();
        std::thread::spawn(move || {
            let _ = serve(stream, &shared);
        });
    }
    Ok(())
}

struct Shared {
    home: PathBuf,
    /// The token a browser must bring, with `--token`.
    token: Option<String>,
    /// The cookie's name, from the token, so two rb webs on one computer
    /// don't overwrite each other's.
    cookie: String,
    /// Pages listening for changes.
    listeners: Mutex<Vec<Sender<String>>>,
    /// Held while the server writes rb's state, so two of its own writes
    /// don't cross.
    writing: Mutex<()>,
}

impl Shared {
    fn store(&self) -> Store {
        Store {
            home: self.home.clone(),
        }
    }

    fn tell(&self, event: &Value) {
        let text = event.to_string();
        let mut listeners = self.listeners.lock().unwrap_or_else(|e| e.into_inner());
        listeners.retain(|l| l.send(text.clone()).is_ok());
    }
}

/// Looks at the checkouts every second while a page is open, and tells
/// the pages when one changes: a commit, an edited file, a file marked as
/// seen or a comment, from rb web or anywhere else.
fn watch(shared: &Shared) {
    let mut last: std::collections::HashMap<String, String> = Default::default();
    let mut names: Vec<String> = Vec::new();
    loop {
        std::thread::sleep(Duration::from_millis(1000));
        let listening = !shared.listeners.lock().map(|l| l.is_empty()).unwrap_or(true);
        if !listening {
            last.clear();
            continue;
        }
        let Ok(state) = shared.store().load() else { continue };
        let now: Vec<String> = state.reviews.iter().map(|r| r.name.clone()).collect();
        if !names.is_empty() && now != names {
            shared.tell(&json!({ "reviews": true }));
        }
        names = now;
        for review in &state.reviews {
            let mut hash = Sha256::new();
            hash.update(git::run(&review.path, &["rev-parse", "HEAD"]).unwrap_or_default());
            hash.update(git::output(&review.path, &["status", "--porcelain", "-z"]).unwrap_or_default());
            hash.update(serde_json::to_string(&review.seen).unwrap_or_default());
            hash.update(serde_json::to_string(&review.comments).unwrap_or_default());
            let print = hex(&hash.finalize());
            match last.insert(review.name.clone(), print.clone()) {
                Some(before) if before != print => shared.tell(&json!({ "review": review.name })),
                _ => {}
            }
        }
    }
}

struct Request {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn param(&self, name: &str) -> Option<&str> {
        self.query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    stream.set_read_timeout(Some(Duration::from_secs(30))).ok()?;
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.by_ref().take(8192).read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        if reader.by_ref().take(8192).read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if headers.len() > 100 {
            return None;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let length: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    if length > 1 << 20 {
        return None;
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    Some(Request {
        method,
        path: decode(path),
        query: query
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                (decode(k), decode(v))
            })
            .collect(),
        headers,
        body,
    })
}

/// Percent-decoding, with `+` as a space as forms send it.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => match std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                Some(b) => {
                    out.push(b);
                    i += 3;
                    continue;
                }
                None => out.push(b'%'),
            },
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct Response {
    status: u16,
    kind: &'static str,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

impl Response {
    fn json(value: &Value) -> Response {
        Response {
            status: 200,
            kind: "application/json",
            headers: vec![("Cache-Control", "no-store".into())],
            body: value.to_string().into_bytes(),
        }
    }

    fn error(status: u16, message: &str) -> Response {
        Response {
            status,
            kind: "application/json",
            headers: vec![("Cache-Control", "no-store".into())],
            body: json!({ "error": message }).to_string().into_bytes(),
        }
    }

    fn page(status: u16, text: &str) -> Response {
        let html = format!(
            "<!doctype html><meta charset=utf-8><title>rb web</title>\
             <body style=\"font:16px system-ui;margin:48px;max-width:40em;color-scheme:light dark\">\
             <h1 style=\"font-size:22px\">rb web</h1><p>{}</p>",
            text.replace('&', "&amp;").replace('<', "&lt;")
        );
        Response {
            status,
            kind: "text/html; charset=utf-8",
            headers: vec![("Cache-Control", "no-store".into())],
            body: html.into_bytes(),
        }
    }
}

fn send(stream: &mut TcpStream, response: Response) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        _ => "Error",
    };
    let mut head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n",
        response.status,
        response.kind,
        response.body.len()
    );
    for (k, v) in &response.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()
}

fn serve(mut stream: TcpStream, shared: &Shared) -> std::io::Result<()> {
    let Some(request) = read_request(&mut stream) else {
        return send(&mut stream, Response::error(400, "That isn't a request rb web reads."));
    };
    // Only pages on this computer: a site that points its own name at
    // 127.0.0.1 doesn't get in.
    let host = request.header("host").unwrap_or_default();
    let name = host.rsplit_once(':').map_or(host, |(name, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) {
            name
        } else {
            host
        }
    });
    if !matches!(name, "127.0.0.1" | "localhost" | "[::1]") {
        return send(
            &mut stream,
            Response::page(403, "rb web answers only at 127.0.0.1 or localhost."),
        );
    }
    // Another site's page can send this browser here, but can't have it
    // fetch, embed or post anything: browsers mark those requests.
    let cross = matches!(request.header("sec-fetch-site"), Some("cross-site" | "same-site"));
    let navigating = request.method == "GET" && request.header("sec-fetch-mode") == Some("navigate");
    if cross && !navigating {
        return send(&mut stream, Response::error(403, "rb web doesn't answer other sites."));
    }
    let Some(token) = &shared.token else {
        return answer(stream, shared, &request, host);
    };
    if request.method == "GET"
        && let Some(given) = request.param("t")
    {
        if !same(given, token) {
            return send(
                &mut stream,
                Response::page(
                    401,
                    "That token isn't this rb web's. Open the address it printed when it started.",
                ),
            );
        }
        let rest: Vec<String> = request
            .query
            .iter()
            .filter(|(k, _)| k != "t")
            .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
            .collect();
        let to = if rest.is_empty() {
            request.path.clone()
        } else {
            format!("{}?{}", request.path, rest.join("&"))
        };
        return send(
            &mut stream,
            Response {
                status: 302,
                kind: "text/plain",
                headers: vec![
                    ("Location", to),
                    (
                        "Set-Cookie",
                        format!("{}={}; Path=/; HttpOnly; SameSite=Strict", shared.cookie, token),
                    ),
                    ("Cache-Control", "no-store".into()),
                ],
                body: Vec::new(),
            },
        );
    }
    let signed_in = request
        .header("cookie")
        .unwrap_or_default()
        .split(';')
        .filter_map(|c| c.trim().split_once('='))
        .any(|(k, v)| k == shared.cookie && same(v, token));
    if !signed_in {
        return send(
            &mut stream,
            Response::page(
                401,
                "Open the address rb web printed when it started: it carries the token that lets this browser in.",
            ),
        );
    }
    answer(stream, shared, &request, host)
}

/// A request that's been let in: checks a change came from the page, then
/// answers it.
fn answer(mut stream: TcpStream, shared: &Shared, request: &Request, host: &str) -> std::io::Result<()> {
    if request.method == "POST" {
        // Another site can't post here: it would need this origin, and a
        // form can't send JSON.
        let origin_ok = request.header("origin").is_none_or(|o| o == format!("http://{host}"));
        let json_ok = request
            .header("content-type")
            .is_some_and(|t| t.starts_with("application/json"));
        if !origin_ok || !json_ok {
            return send(
                &mut stream,
                Response::error(403, "rb web takes changes only from its own page."),
            );
        }
    }
    if request.method == "GET" && request.path == "/api/events" {
        return events(stream, shared);
    }
    let response = route(request, shared).unwrap_or_else(|e| Response::error(400, &e.to_string()));
    send(&mut stream, response)
}

/// Server-sent events: a line each time a checkout changes.
fn events(mut stream: TcpStream, shared: &Shared) -> std::io::Result<()> {
    let (tx, rx): (Sender<String>, Receiver<String>) = mpsc::channel();
    shared.listeners.lock().unwrap_or_else(|e| e.into_inner()).push(tx);
    stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n\
          Connection: keep-alive\r\nX-Content-Type-Options: nosniff\r\n\r\nretry: 2000\n\n",
    )?;
    stream.flush()?;
    loop {
        match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(event) => stream.write_all(format!("data: {event}\n\n").as_bytes())?,
            Err(mpsc::RecvTimeoutError::Timeout) => stream.write_all(b": still here\n\n")?,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        }
        stream.flush()?;
    }
}

fn route(request: &Request, shared: &Shared) -> Result<Response, Error> {
    let path = request.path.as_str();
    let get = request.method == "GET";
    if path.starts_with("/api/") {
        let body: Value = if get {
            Value::Null
        } else {
            serde_json::from_slice(&request.body).map_err(|e| Error::new(format!("That isn't JSON: {e}")))?
        };
        return match (request.method.as_str(), path) {
            ("GET", "/api/reviews") => reviews(shared),
            ("GET", "/api/review") => one_review(shared, param(request, "r")?),
            ("GET", "/api/file") => file(shared, request),
            ("GET", "/api/plugins") => Ok(Response::json(&json!({ "plugins": plugins(shared) }))),
            ("POST", "/api/clear") => change(shared, &body, |state, i| {
                let paths: Vec<String> = strings(&body["paths"]);
                let undo = body["undo"].as_bool().unwrap_or(false);
                // Paths come from the page, relative to the checkout.
                let root = state.reviews[i].path.clone();
                let paths: Vec<String> = paths
                    .iter()
                    .map(|p| safe_path(p).map(|p| root.join(p).to_string_lossy().into_owned()))
                    .collect::<Result<_, _>>()?;
                let count = review::clear(state, i, &paths, undo)?;
                Ok(json!({ "cleared": count, "undo": undo }))
            }),
            ("POST", "/api/comment") => change(shared, &body, |state, i| {
                let path = safe_path(body["path"].as_str().unwrap_or_default())?;
                let root = state.reviews[i].path.clone();
                let id = comments::add(
                    state,
                    i,
                    New {
                        path: root.join(&path).to_string_lossy().into_owned(),
                        line: body["line"].as_u64().unwrap_or(0) as u32,
                        side: if body["side"] == "base" { Side::Base } else { Side::Head },
                        author: author(state, i),
                        body: body["body"].as_str().unwrap_or_default().to_string(),
                    },
                )?;
                Ok(json!({ "id": id }))
            }),
            ("POST", "/api/reply") => change(shared, &body, |state, i| {
                let id = body["id"].as_u64().ok_or_else(|| Error::new("Which comment?"))?;
                let who = author(state, i);
                comments::reply(state, i, id, who, body["body"].as_str().unwrap_or_default().to_string())?;
                Ok(json!({ "id": id }))
            }),
            ("POST", "/api/resolve") => change(shared, &body, |state, i| {
                let id = body["id"].as_u64().ok_or_else(|| Error::new("Which comment?"))?;
                let resolved = body["resolved"].as_bool().unwrap_or(true);
                comments::resolve(state, i, &[id], resolved)?;
                Ok(json!({ "id": id, "resolved": resolved }))
            }),
            (_, _) if !get && !matches!(request.method.as_str(), "POST") => {
                Ok(Response::error(405, "rb web takes GET and POST."))
            }
            _ => Ok(Response::error(404, "rb web has no such call.")),
        };
    }
    if !get {
        return Ok(Response::error(405, "rb web takes GET and POST."));
    }
    if let Some(name) = path.strip_prefix("/plugins/") {
        return Ok(plugin(shared, name));
    }
    let wanted = if path.starts_with("/assets/") {
        path
    } else {
        // Every other address is the page, which reads where it is.
        "/index.html"
    };
    match assets::ASSETS.iter().find(|(p, _, _)| *p == wanted) {
        Some((_, kind, bytes)) => Ok(Response {
            status: 200,
            kind,
            headers: vec![
                ("Content-Encoding", "gzip".into()),
                (
                    "Cache-Control",
                    if wanted == "/index.html" {
                        "no-cache".into()
                    } else {
                        "max-age=31536000, immutable".into()
                    },
                ),
                (
                    "Content-Security-Policy",
                    "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
                     img-src 'self' data:; font-src 'self' data:; worker-src 'self' blob:; \
                     connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"
                        .into(),
                ),
            ],
            body: bytes.to_vec(),
        }),
        None => Ok(Response::error(404, "rb web has no such file.")),
    }
}

fn param<'a>(request: &'a Request, name: &str) -> Result<&'a str, Error> {
    request.param(name).ok_or_else(|| Error::new(format!("Give {name}.")))
}

fn strings(value: &Value) -> Vec<String> {
    match value {
        Value::Array(list) => list.iter().filter_map(Value::as_str).map(String::from).collect(),
        Value::String(one) => vec![one.clone()],
        _ => Vec::new(),
    }
}

/// Who a comment from the page is by: the checkout's git user.name.
fn author(state: &State, i: usize) -> String {
    comments::default_author(&state.reviews[i])
}

/// Runs a change to one review's state and saves it.
fn change(
    shared: &Shared,
    body: &Value,
    work: impl FnOnce(&mut State, usize) -> Result<Value, Error>,
) -> Result<Response, Error> {
    let _held = shared.writing.lock().unwrap_or_else(|e| e.into_inner());
    let store = shared.store();
    let mut state = store.load()?;
    let name = body["review"].as_str().ok_or_else(|| Error::new("Which review?"))?;
    let i = index(&state, name)?;
    let answer = work(&mut state, i)?;
    store.save(&state)?;
    shared.tell(&json!({ "review": name }));
    Ok(Response::json(&answer))
}

fn index(state: &State, name: &str) -> Result<usize, Error> {
    state
        .reviews
        .iter()
        .position(|r| r.name == name)
        .ok_or_else(|| Error::new(format!("No review is called {name} any more.")))
}

fn reviews(shared: &Shared) -> Result<Response, Error> {
    let state = shared.store().load()?;
    let list: Vec<Value> = state
        .reviews
        .iter()
        .map(|r| {
            let mut about = review::about(r);
            about["open"] = json!(review::changes(r).ok().map(|c| c.iter().filter(|c| !c.seen).count()));
            about["comments"] = json!(r.comments.iter().filter(|c| !c.resolved).count());
            about
        })
        .collect();
    Ok(Response::json(&json!({
        "reviews": list,
        "host": host_name(),
        "version": env!("CARGO_PKG_VERSION"),
    })))
}

fn one_review(shared: &Shared, name: &str) -> Result<Response, Error> {
    let state = shared.store().load()?;
    let review = &state.reviews[index(&state, name)?];
    let changes = review::changes(review)?;
    let mut tree: BTreeSet<String> = git::fields(&git::output(&review.path, &["ls-files", "-z"])?)
        .into_iter()
        .collect();
    tree.extend(git::fields(&git::output(
        &review.path,
        &["ls-files", "-z", "--others", "--exclude-standard"],
    )?));
    tree.extend(changes.iter().map(|c| c.path.clone()));
    Ok(Response::json(&json!({
        "review": review::about(review),
        "files": changes,
        "tree": tree,
        "comments": comments::list(review, true),
    })))
}

/// Refuses paths that leave the checkout or reach into git's own files.
fn safe_path(path: &str) -> Result<String, Error> {
    let path = path.trim_start_matches('/');
    let bad = path.is_empty()
        || path.contains('\\')
        || path.contains('\0')
        || path
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == ".." || p == ".git");
    if bad {
        return Err(Error::new(format!("{path} isn't a file in the checkout.")));
    }
    Ok(path.to_string())
}

const LARGEST: u64 = 8 << 20;

fn file(shared: &Shared, request: &Request) -> Result<Response, Error> {
    let state = shared.store().load()?;
    let review = &state.reviews[index(&state, param(request, "r")?)?];
    let path = safe_path(param(request, "p")?)?;
    let base = request.param("side") == Some("base");
    let bytes = if base {
        match review::base_file(review, &path) {
            Ok(bytes) => bytes,
            Err(_) => {
                return Ok(Response::error(
                    404,
                    &format!("{path} is new, so the base has no copy."),
                ));
            }
        }
    } else {
        let full = review.path.join(&path);
        let root = crate::store::canonical(&review.path);
        match std::fs::canonicalize(&full) {
            Ok(real) if !real.starts_with(&root) => {
                return Ok(Response::error(403, &format!("{path} points outside the checkout.")));
            }
            Ok(real) if real.is_file() => {
                if std::fs::metadata(&real).map(|m| m.len()).unwrap_or(0) > LARGEST {
                    return Ok(Response::error(413, &format!("{path} is over 8 MB, too big to show.")));
                }
                std::fs::read(&real).map_err(|e| Error::new(e.to_string()))?
            }
            // A deleted file shows as it was.
            _ => match review::base_file(review, &path) {
                Ok(bytes) => bytes,
                Err(_) => return Ok(Response::error(404, &format!("{path} isn't in {}.", review.name))),
            },
        }
    };
    if bytes.len() as u64 > LARGEST {
        return Ok(Response::error(413, &format!("{path} is over 8 MB, too big to show.")));
    }
    let binary = bytes.iter().take(8000).any(|b| *b == 0);
    Ok(Response {
        status: 200,
        kind: "text/plain; charset=utf-8",
        headers: vec![
            ("Cache-Control", "no-store".into()),
            ("X-Rb-Binary", if binary { "1" } else { "0" }.into()),
        ],
        body: if binary { Vec::new() } else { bytes },
    })
}

/// Scripts in ~/.rb/web/plugins that the page loads after Monaco, to add
/// languages, commands or anything else.
fn plugins(shared: &Shared) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(shared.home.join("web").join("plugins"))
        .map(|dir| {
            dir.filter_map(Result::ok)
                .filter_map(|e| e.file_name().to_str().map(String::from))
                .filter(|n| plugin_name(n))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn plugin_name(name: &str) -> bool {
    name.ends_with(".js")
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn plugin(shared: &Shared, name: &str) -> Response {
    if !plugin_name(name) {
        return Response::error(404, "rb web has no such plugin.");
    }
    match std::fs::read(shared.home.join("web").join("plugins").join(name)) {
        Ok(body) => Response {
            status: 200,
            kind: "text/javascript; charset=utf-8",
            headers: vec![("Cache-Control", "no-store".into())],
            body,
        },
        Err(_) => Response::error(404, "rb web has no such plugin."),
    }
}

/// Compares in time that doesn't depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn token() -> Result<String, Error> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| Error::new(format!("Couldn't make a token: {e}")))?;
    Ok(hex(&bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn plural(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

fn host_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .filter(|h| !h.is_empty())
        .or_else(|| {
            std::process::Command::new("hostname")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|h| !h.is_empty())
        })
        .map(|h| h.split('.').next().unwrap_or(&h).to_string())
        .unwrap_or_else(|| "this computer".into())
}

fn open_browser(url: &str) {
    let opener = if cfg!(target_os = "macos") {
        Some(("open", vec![url.to_string()]))
    } else if cfg!(windows) {
        Some(("cmd", vec!["/c".into(), "start".into(), String::new(), url.to_string()]))
    } else if std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
        Some(("xdg-open", vec![url.to_string()]))
    } else {
        None
    };
    if let Some((command, args)) = opener {
        let _ = std::process::Command::new(command)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

/// `rb web --ssh host`: runs rb web on the host, forwards its port to this
/// computer's, and keeps both up until Ctrl-C. With `--token` the token
/// stays the same across reconnects, so an open page carries on.
fn over_ssh(host: &str, options: &Options) -> Result<(), Error> {
    use std::process::{Command, Stdio};

    if host.starts_with('-') {
        return Err(Error::new(format!("{host} isn't a host name.")));
    }
    // Check the port here is free before reaching for the host.
    drop(TcpListener::bind(("127.0.0.1", options.port)).map_err(|_| {
        Error::new(format!(
            "Port {} is in use on this computer. --port picks another.",
            options.port
        ))
    })?);
    let token = if options.token { Some(token()?) } else { None };
    let rb = options.remote_rb.clone().unwrap_or_else(|| "rb".into());
    // A login shell, so rb is on PATH the way it is when you log in.
    let remote = format!(
        "exec $SHELL -lc '{} web --port 0 --no-open --lifeline{} --json'",
        rb.replace('\'', ""),
        if token.is_some() { " --token-stdin" } else { "" }
    );
    let keepalive = ["-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3"];
    let local = options.port;
    let mut url = match &token {
        Some(token) => format!("http://localhost:{local}/?t={token}"),
        None => format!("http://localhost:{local}/"),
    };
    let mut first = true;
    loop {
        let mut server = Command::new("ssh")
            .args(keepalive)
            .args(["-o", "BatchMode=no", "-T", host, &remote])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| Error::new(format!("Couldn't run ssh: {e}")))?;
        let mut stdin = server.stdin.take().expect("piped");
        if let Some(token) = &token {
            let _ = writeln!(stdin, "{token}");
            let _ = stdin.flush();
        }
        let mut out = BufReader::new(server.stdout.take().expect("piped"));
        let mut line = String::new();
        let _ = out.read_line(&mut line);
        let ready: Option<Value> = serde_json::from_str(line.trim()).ok();
        let Some(port) = ready.as_ref().and_then(|r| r["port"].as_u64()) else {
            let _ = server.kill();
            let _ = server.wait();
            if first {
                return Err(Error::new(format!(
                    "rb web didn't start on {host}. Is rb {} or later installed there, and on PATH in a login shell? \
                     --remote-rb names it if it's somewhere else.",
                    env!("CARGO_PKG_VERSION")
                )));
            }
            eprintln!("rb: couldn't reach {host}; trying again in 5 seconds");
            std::thread::sleep(Duration::from_secs(5));
            continue;
        };
        // An rb on the host from before 0.3.10 always wants a token: use the
        // one it made.
        if token.is_none()
            && let Some(query) = ready
                .as_ref()
                .and_then(|r| r["url"].as_str())
                .and_then(|u| u.split_once('?'))
        {
            url = format!("http://localhost:{local}/?{}", query.1);
        }
        std::thread::spawn(move || {
            let mut sink = String::new();
            while out.read_line(&mut sink).is_ok_and(|n| n > 0) {
                sink.clear();
            }
        });
        if first {
            if options.json {
                println!("{}", json!({ "port": local, "url": url, "host": host }));
            } else {
                println!("rb web: running on {host} and forwarded here.\n\nOpen {url}\n\nCtrl-C stops both.");
            }
            let _ = std::io::stdout().flush();
        }
        let forward_spec = format!("127.0.0.1:{local}:127.0.0.1:{port}");
        let spawn_forward = || {
            Command::new("ssh")
                .args(keepalive)
                .args(["-N", "-o", "ExitOnForwardFailure=yes", "-L", &forward_spec, host])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
        };
        let mut forward = spawn_forward().map_err(|e| Error::new(format!("Couldn't run ssh: {e}")))?;
        if first {
            // Give the forward a moment before the browser asks for it.
            std::thread::sleep(Duration::from_millis(700));
            if options.open {
                open_browser(&url);
            }
            first = false;
        }
        loop {
            std::thread::sleep(Duration::from_millis(500));
            if server.try_wait().ok().flatten().is_some() {
                eprintln!("rb: lost {host}; reconnecting");
                let _ = forward.kill();
                let _ = forward.wait();
                break;
            }
            if forward.try_wait().ok().flatten().is_some() {
                eprintln!("rb: the forward to {host} dropped; reconnecting");
                std::thread::sleep(Duration::from_secs(1));
                if let Ok(again) = spawn_forward() {
                    forward = again;
                }
            }
        }
        drop(stdin);
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_from_the_page_stay_in_the_checkout() {
        assert_eq!(safe_path("src/a.rs").unwrap(), "src/a.rs");
        assert_eq!(safe_path("/src/a.rs").unwrap(), "src/a.rs");
        for bad in [
            "",
            "../x",
            "a/../../x",
            ".git/config",
            "a/.git/x",
            "a//b",
            "a\\b",
            "./a",
        ] {
            assert!(safe_path(bad).is_err(), "{bad} got through");
        }
    }

    #[test]
    fn decoding_reads_percents_and_pluses() {
        assert_eq!(decode("owner%2Frepo%2312"), "owner/repo#12");
        assert_eq!(decode("a+b%20c"), "a b c");
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz"), "%zz");
    }

    #[test]
    fn tokens_compare_whole() {
        assert!(same("abc", "abc"));
        assert!(!same("abc", "abd"));
        assert!(!same("abc", "abcd"));
    }
}
