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
//! keeps the forward up, so the page is at localhost:7420. In a cmux
//! terminal the page opens in a cmux browser split.
//!
//! git is asked about a checkout once each time it changes, not on every
//! request, and a connection carries many requests, so the page stays
//! quick in a big checkout and over a forward.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::comments::{self, New};
use crate::review::{Change, Kind};
use crate::store::{Review, Side, State, Store};
use crate::{Error, git, review};

/// The page and its scripts, gzipped. `scripts/build-rb-web.sh` makes
/// them from crates/rb/web and writes this list.
mod assets {
    include!("../web/dist/assets.rs");
}

/// The new editor, rb-app in the browser, which `rb web` serves. Empty
/// when rb was built without it.
mod next {
    include!(concat!(env!("OUT_DIR"), "/next_assets.rs"));
}

/// Whether this rb carries the new editor.
pub fn has_next() -> bool {
    !next::ASSETS.is_empty()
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
    /// A file or folder in a review to open the page at.
    pub path: Option<PathBuf>,
    /// VS Code in the browser instead of rb web's page.
    pub full: bool,
    /// The new editor, built with GPUI, instead of rb web's page.
    pub next: bool,
    /// The earlier page, asked for with --classic.
    pub classic: bool,
    /// Let the new editor open a shell in a review's folder.
    pub terminal: bool,
    /// Ask uh where things are defined, unless the editor says not to.
    /// On with --uh.
    pub uh: bool,
}

pub fn run(options: Options) -> Result<(), Error> {
    if let Some(host) = options.ssh.clone() {
        return over_ssh(&host, &options);
    }
    if options.full {
        return crate::full::run(&options);
    }
    if options.next && !has_next() {
        return Err(Error::new(
            "This rb was built without the new editor. rb's releases carry it: brew upgrade rb, \
             or build it with scripts/build-web.sh and RB_WEB_DIST=target/web-rb. \
             rb web --classic serves the earlier page.",
        ));
    }
    if options.terminal && !crate::terminal::AVAILABLE {
        return Err(Error::new("rb web's terminal needs macOS or Linux."));
    }
    match crate::config::load() {
        Err(e) => eprintln!("rb web: {e}\nUntil that's fixed, every setting counts as on."),
        Ok(config) if options.uh && !config.uh_extras => {
            eprintln!("rb web: --uh does nothing while uh-extras is off. `rb config uh-extras on` turns it on.");
        }
        Ok(_) => {}
    }
    git::NO_PROMPT.store(true, std::sync::atomic::Ordering::Relaxed);
    let store = Store::open()?;
    let link = review_link(&store, options.path.as_deref())?;
    let listener = match TcpListener::bind(("127.0.0.1", options.port)) {
        Ok(listener) => listener,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            // `rb web` again, with one already running, opens its page.
            if !options.token && !options.token_stdin && !options.terminal && serving(options.port) {
                let url = format!("http://127.0.0.1:{}/{}", options.port, link);
                if options.json {
                    println!("{}", json!({ "port": options.port, "url": url, "running": true }));
                } else {
                    println!("rb web is already running here: {url}");
                }
                if options.open {
                    open_page(&url, options.json);
                }
                return Ok(());
            }
            return Err(Error::new(format!(
                "Port {} is in use here, maybe by another rb web. --port picks another.",
                options.port
            )));
        }
        Err(e) => {
            return Err(Error::new(format!(
                "Couldn't listen on 127.0.0.1:{}: {e}",
                options.port
            )));
        }
    };
    let port = listener.local_addr().map_err(|e| Error::new(e.to_string()))?.port();

    let token = if options.token_stdin {
        let mut given = String::new();
        let _ = std::io::stdin().read_line(&mut given);
        let given = given.trim().to_string();
        if given.len() < 32 || !given.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(Error::new("The token on stdin isn't one rb made."));
        }
        Some(given)
    } else if options.token || options.terminal {
        // A shell is behind the terminal, so only the browser rb opens gets
        // in, not another user of this computer.
        Some(token()?)
    } else {
        None
    };
    let url = match &token {
        Some(token) if link.is_empty() => format!("http://127.0.0.1:{port}/?t={token}"),
        Some(token) => format!("http://127.0.0.1:{port}/?t={token}&{}", &link[1..]),
        None => format!("http://127.0.0.1:{port}/{link}"),
    };
    let count = store.load().map(|s| s.reviews.len()).unwrap_or(0);
    if options.json {
        println!("{}", json!({ "port": port, "url": url, "checkouts": count }));
    } else {
        println!(
            "rb web: serving {} on 127.0.0.1:{port}, for this computer only.\n\nOpen {url}\n",
            plural(count, "checkout")
        );
        if std::env::var_os("SSH_CONNECTION").is_some() && cmux().is_none() {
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
    if options.open {
        open_page(&url, options.json);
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
        prints: Mutex::new(HashMap::new()),
        snapshots: Mutex::new(HashMap::new()),
        symbols: Mutex::new(HashMap::new()),
        names: Mutex::new(HashMap::new()),
        naming: Mutex::new(()),
        calls: Mutex::new(HashMap::new()),
        reading: Mutex::new(()),
        calling: Mutex::new(()),
        blobs: Mutex::new(Blobs::default()),
        next: options.next,
        terminal: options.terminal,
        uh: options.uh,
    });
    if shared.next && !options.json && !plugins(&shared).is_empty() {
        eprintln!("rb web: the plugins in ~/.rb/web/plugins load only in rb web --classic.");
    }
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

/// Something worked out once, with the key it's good for.
type Keyed<T> = (String, T);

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
    /// Each checkout's [`fingerprint`], kept by the watcher while a page is
    /// open, so a request needn't ask git again.
    prints: Mutex<HashMap<String, String>>,
    /// Each review's files as git last gave them, and the key they're good
    /// for: a page asks for them often, and asking git takes a while in a
    /// big checkout.
    snapshots: Mutex<HashMap<String, (String, Snapshot)>>,
    /// Each review's definitions and resolved names, from uh or a scan,
    /// and the files they're good for.
    symbols: Mutex<HashMap<String, Keyed<Arc<Found>>>>,
    /// Where each review's names are defined, and the files it's good for.
    names: Mutex<HashMap<String, Keyed<Arc<crate::names::Names>>>>,
    /// Held while names are worked out, so a page's files, asked for one by
    /// one, share one answer.
    naming: Mutex<()>,
    /// Each review's call graph, for the Calls panel, and the files it's
    /// good for.
    calls: Mutex<HashMap<String, Keyed<Arc<crate::calls::Graph>>>>,
    /// Held while a checkout is read, so the panel and go to definition,
    /// asked for together, don't both read it.
    reading: Mutex<()>,
    /// Held while the Calls panel's graph is made, so two asks make one.
    calling: Mutex<()>,
    /// Files as they are in a base commit, which never change.
    blobs: Mutex<Blobs>,
    /// Serve the new editor instead of the page.
    next: bool,
    /// The page may open a terminal in a review's folder.
    terminal: bool,
    /// Whether `/api/symbols` asks uh when the editor doesn't say.
    uh: bool,
}

/// A checkout's definitions, and the same as the page reads them.
struct Found {
    symbols: crate::symbols::Symbols,
    body: Vec<u8>,
}

/// A review's files as git gave them.
#[derive(Clone)]
struct Snapshot {
    base: String,
    changes: Arc<Vec<Change>>,
    tree: Arc<Vec<String>>,
}

/// Base files the page has read, up to [`BLOBS`] bytes.
#[derive(Default)]
struct Blobs {
    bytes: usize,
    files: HashMap<String, Arc<Vec<u8>>>,
}

const BLOBS: usize = 64 << 20;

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
    let mut last: HashMap<String, String> = Default::default();
    let mut names: Vec<String> = Vec::new();
    loop {
        std::thread::sleep(Duration::from_millis(1000));
        let listening = !shared.listeners.lock().map(|l| l.is_empty()).unwrap_or(true);
        if !listening {
            last.clear();
            lock(&shared.prints).clear();
            continue;
        }
        let Ok(state) = shared.store().load() else { continue };
        let now: Vec<String> = state.reviews.iter().map(|r| r.name.clone()).collect();
        if !names.is_empty() && now != names {
            shared.tell(&json!({ "reviews": true }));
        }
        lock(&shared.prints).retain(|name, _| now.contains(name));
        names = now;
        for review in &state.reviews {
            let print = fingerprint(review);
            lock(&shared.prints).insert(review.name.clone(), print.clone());
            let mut hash = Sha256::new();
            hash.update(print);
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

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a checkout holds now, cheaply: its commit, git's status, and the
/// size and time of each file the status names, so a second edit to a file
/// that's already changed counts too.
fn fingerprint(review: &Review) -> String {
    let mut hash = Sha256::new();
    hash.update(git::run(&review.path, &["rev-parse", "HEAD"]).unwrap_or_default());
    let status =
        git::output(&review.path, &["status", "--porcelain", "-z", "--untracked-files=all"]).unwrap_or_default();
    hash.update(&status);
    for field in git::fields(&status) {
        let path = match field.as_bytes().get(2) {
            Some(b' ') if field.len() > 3 => &field[3..],
            _ => field.as_str(),
        };
        if let Ok(meta) = std::fs::symlink_metadata(review.path.join(path)) {
            hash.update(meta.len().to_le_bytes());
            if let Some(time) = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()) {
                hash.update(time.as_nanos().to_le_bytes());
            }
        }
    }
    hex(&hash.finalize())
}

/// The review's files, from the last time git was asked if the checkout
/// hasn't changed since, with what's been seen as it is now.
fn snapshot(shared: &Shared, review: &Review) -> Result<Snapshot, Error> {
    let print = lock(&shared.prints)
        .get(&review.name)
        .cloned()
        .unwrap_or_else(|| fingerprint(review));
    let key = format!(
        "{print}\0{}\0{}\0{}",
        review.base,
        review.path.display(),
        review.ghosts.join("\0")
    );
    let cached = lock(&shared.snapshots)
        .get(&review.name)
        .filter(|(k, _)| *k == key)
        .map(|(_, s)| s.clone());
    let mut snapshot = match cached {
        Some(snapshot) => snapshot,
        None => {
            let base = review::merge_base(review)?;
            let changes = review::changes_from(review, &base)?;
            // Files git doesn't track yet are among the changes.
            let mut tree: BTreeSet<String> = git::fields(&git::output(&review.path, &["ls-files", "-z"])?)
                .into_iter()
                .collect();
            tree.extend(changes.iter().map(|c| c.path.clone()));
            let snapshot = Snapshot {
                base,
                changes: Arc::new(changes),
                tree: Arc::new(tree.into_iter().collect()),
            };
            lock(&shared.snapshots).insert(review.name.clone(), (key, snapshot.clone()));
            snapshot
        }
    };
    let mut changes = (*snapshot.changes).clone();
    for change in &mut changes {
        change.seen = review.seen.get(&change.path) == Some(&change.hash);
    }
    snapshot.changes = Arc::new(changes);
    Ok(snapshot)
}

/// A file as it is in the review's base, renamed files under their old
/// name.
fn base_file(shared: &Shared, review: &Review, path: &str) -> Result<Arc<Vec<u8>>, Error> {
    base_in(shared, review, &snapshot(shared, review)?, path)
}

/// [`base_file`], for who has the snapshot: making one asks git what changed.
fn base_in(shared: &Shared, review: &Review, snapshot: &Snapshot, path: &str) -> Result<Arc<Vec<u8>>, Error> {
    let change = snapshot.changes.iter().find(|c| c.path == path);
    let new = || Error::new(format!("{path} isn't in {}'s base: it's new.", review.name));
    if change.is_some_and(|c| c.status == review::Kind::Added) {
        return Err(new());
    }
    let old = change
        .filter(|c| c.status == review::Kind::Renamed)
        .and_then(|c| c.from.clone())
        .unwrap_or_else(|| path.to_string());
    let key = format!("{}:{old}", snapshot.base);
    if let Some(bytes) = lock(&shared.blobs).files.get(&key) {
        return Ok(bytes.clone());
    }
    let bytes = Arc::new(git::output(&review.path, &["cat-file", "blob", &key]).map_err(|_| new())?);
    let mut blobs = lock(&shared.blobs);
    if blobs.bytes + bytes.len() > BLOBS {
        blobs.files.clear();
        blobs.bytes = 0;
    }
    blobs.bytes += bytes.len();
    blobs.files.insert(key, bytes.clone());
    Ok(bytes)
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

fn read_request(reader: &mut BufReader<TcpStream>) -> Option<Request> {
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

/// Sends a response, and says the connection can take another request.
fn send(stream: &mut TcpStream, response: Response) -> std::io::Result<bool> {
    write_response(stream, response, true)
}

/// Turns a request away and closes the connection, so whoever sent it
/// gets nothing more from it.
fn refuse(stream: &mut TcpStream, response: Response) -> std::io::Result<bool> {
    write_response(stream, response, false)
}

fn write_response(stream: &mut TcpStream, response: Response, keep: bool) -> std::io::Result<bool> {
    let reason = match response.status {
        200 => "OK",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        _ => "Error",
    };
    let mut head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: {}\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n",
        response.status,
        response.kind,
        response.body.len(),
        if keep { "keep-alive" } else { "close" },
    );
    for (k, v) in &response.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()?;
    Ok(keep)
}

/// Answers one connection's requests, keeping it open between them as
/// browsers like, so a page with many files doesn't open a connection for
/// each, which is slow over an SSH forward.
fn serve(mut stream: TcpStream, shared: &Shared) -> std::io::Result<()> {
    // A connection left idle this long is closed; the browser opens another.
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = true;
    loop {
        let Some(request) = read_request(&mut reader) else {
            if first {
                refuse(&mut stream, Response::error(400, "That isn't a request rb web reads."))?;
            }
            return Ok(());
        };
        first = false;
        let close = request
            .header("connection")
            .is_some_and(|c| c.eq_ignore_ascii_case("close"));
        if !handle(&mut stream, shared, &request)? || close {
            return Ok(());
        }
    }
}

/// Answers a request, and says whether the connection can take another.
fn handle(stream: &mut TcpStream, shared: &Shared, request: &Request) -> std::io::Result<bool> {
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
        return refuse(
            stream,
            Response::page(403, "rb web answers only at 127.0.0.1 or localhost."),
        );
    }
    // Another site's page can send this browser here, but can't have it
    // fetch, embed or post anything: browsers mark those requests.
    let cross = matches!(request.header("sec-fetch-site"), Some("cross-site" | "same-site"));
    let navigating = request.method == "GET" && request.header("sec-fetch-mode") == Some("navigate");
    if cross && !navigating {
        return refuse(stream, Response::error(403, "rb web doesn't answer other sites."));
    }
    // Another computer's rb, over an SSH forward, with the host's token.
    if request.path.starts_with("/api/remote/") {
        return send(stream, remote(shared, request));
    }
    let Some(token) = &shared.token else {
        return answer(stream, shared, request, host);
    };
    if request.method == "GET"
        && let Some(given) = request.param("t")
    {
        if !same(given, token) {
            return refuse(
                stream,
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
        return refuse(
            stream,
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
        return refuse(
            stream,
            Response::page(
                401,
                "Open the address rb web printed when it started: it carries the token that lets this browser in.",
            ),
        );
    }
    answer(stream, shared, request, host)
}

/// A remote computer's rb: its commands and its MCP tools, run here.
fn remote(shared: &Shared, request: &Request) -> Response {
    if !crate::remote::allowed(&shared.home, request.header("authorization")) {
        return Response::error(
            401,
            "That isn't this rb web's token. `rb remote token` on the host prints it.",
        );
    }
    let read = |what: &str| -> Result<Value, Response> {
        serde_json::from_slice(&request.body).map_err(|e| Response::error(400, &format!("That isn't {what}: {e}")))
    };
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/api/remote/ping") => {
            let reviews = shared.store().load().map(|s| s.reviews.len()).unwrap_or(0);
            Response::json(&json!({ "rb": true, "version": env!("CARGO_PKG_VERSION"), "reviews": reviews }))
        }
        ("POST", "/api/remote/cli") => {
            let body = match read("a command").and_then(|v| {
                serde_json::from_value::<host_link::protocol::CliRequest>(v)
                    .map_err(|e| Response::error(400, &format!("That isn't a command: {e}")))
            }) {
                Ok(body) => body,
                Err(response) => return response,
            };
            let _held = shared.writing.lock().unwrap_or_else(|e| e.into_inner());
            let reply = crate::remote::answer_cli(body);
            Response::json(&serde_json::to_value(reply).unwrap_or_default())
        }
        ("POST", "/api/remote/mcp") => {
            let call = match read("a tool call").and_then(|v| {
                serde_json::from_value::<crate::remote::ToolCall>(v)
                    .map_err(|e| Response::error(400, &format!("That isn't a tool call: {e}")))
            }) {
                Ok(call) => call,
                Err(response) => return response,
            };
            let _held = shared.writing.lock().unwrap_or_else(|e| e.into_inner());
            Response::json(&crate::remote::answer_tool(call))
        }
        _ => Response::error(404, "rb web doesn't know that remote call."),
    }
}

/// A request that's been let in: checks a change came from the page, then
/// answers it.
fn answer(stream: &mut TcpStream, shared: &Shared, request: &Request, host: &str) -> std::io::Result<bool> {
    if request.method == "POST" {
        // Another site can't post here: it would need this origin, and a
        // form can't send JSON.
        let origin_ok = request.header("origin").is_none_or(|o| o == format!("http://{host}"));
        let json_ok = request
            .header("content-type")
            .is_some_and(|t| t.starts_with("application/json"));
        if !origin_ok || !json_ok {
            return refuse(
                stream,
                Response::error(403, "rb web takes changes only from its own page."),
            );
        }
    }
    if request.method == "GET" && request.path == "/api/events" {
        return events(stream, shared);
    }
    if request.method == "GET" && request.path == "/api/terminal" {
        return terminal(stream, shared, request, host);
    }
    let response = route(request, shared).unwrap_or_else(|e| Response::error(400, &e.to_string()));
    send(stream, response)
}

/// A shell in a review's folder, over a WebSocket, with `--terminal`.
fn terminal(stream: &mut TcpStream, shared: &Shared, request: &Request, host: &str) -> std::io::Result<bool> {
    if !shared.terminal {
        return refuse(
            stream,
            Response::error(403, "The terminal is off. Start rb web with --terminal to open one."),
        );
    }
    // Only rb's own page: a browser always says where a WebSocket comes from.
    let ours = request.header("origin") == Some(format!("http://{host}").as_str());
    let upgrade = request
        .header("upgrade")
        .is_some_and(|u| u.eq_ignore_ascii_case("websocket"));
    let (true, true, Some(key)) = (ours, upgrade, request.header("sec-websocket-key")) else {
        return refuse(stream, Response::error(403, "Only rb web's own page opens a terminal."));
    };
    let dir = match request
        .param("r")
        .ok_or_else(|| Error::new("Which review?"))
        .and_then(|name| {
            let state = shared.store().load()?;
            Ok(state.reviews[index(&state, name)?].path.clone())
        }) {
        Ok(dir) => dir,
        Err(e) => return refuse(stream, Response::error(400, &e.to_string())),
    };
    let number = |name: &str, default: u16| {
        request
            .param(name)
            .and_then(|n| n.parse::<u16>().ok())
            .unwrap_or(default)
            .clamp(2, 1000)
    };
    let (cols, rows) = (number("cols", 80), number("rows", 24).min(500));
    stream.write_all(
        format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Accept: {}\r\n\r\n",
            crate::terminal::accept_key(key)
        )
        .as_bytes(),
    )?;
    stream.flush()?;
    stream.set_read_timeout(None)?;
    if let Err(e) = crate::terminal::run(stream.try_clone()?, &dir, cols, rows) {
        let message = format!("\r\nrb couldn't start a shell here: {e}\r\n");
        let _ = crate::terminal::write_frame(stream, 0x2, message.as_bytes());
        let _ = crate::terminal::write_frame(stream, 0x8, &1011u16.to_be_bytes());
    }
    Ok(false)
}

/// Server-sent events: a line each time a checkout changes.
fn events(stream: &mut TcpStream, shared: &Shared) -> std::io::Result<bool> {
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
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(false),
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
            ("GET", "/api/comments") => {
                let state = shared.store().load()?;
                let page = crate::conversations::page(
                    &state,
                    request.param("q").unwrap_or(""),
                    request.param("order").unwrap_or(""),
                );
                Ok(Response::json(&page))
            }
            ("GET", "/api/hunk") => {
                let state = shared.store().load()?;
                let i = index(&state, param(request, "r")?)?;
                let number = |name: &str| request.param(name).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                let id: u64 = param(request, "id")?
                    .parse()
                    .map_err(|_| Error::new("Give id as a number."))?;
                match crate::conversations::hunk(&state.reviews[i], id, number("above"), number("below")) {
                    Some(hunk) => Ok(Response::json(&hunk)),
                    None => Ok(Response::error(404, "No such comment.")),
                }
            }
            ("GET", "/api/prompt") => prompt(shared, param(request, "r")?),
            ("GET", "/api/self-review") => self_review(shared, param(request, "r")?),
            ("GET", "/api/file") => file(shared, request),
            ("GET", "/api/symbols") => symbols(
                shared,
                param(request, "r")?,
                match request.param("uh") {
                    Some("0") => false,
                    Some("1") => true,
                    _ => shared.uh,
                } && settings().uh_extras,
                request.param("side") == Some("base"),
            ),
            ("GET", "/api/names") if settings().uh_extras => names(shared, request),
            ("GET", "/api/uses") if settings().uh_extras => uses(shared, request),
            ("GET", "/api/names" | "/api/uses") => Ok(Response::error(404, "Go to definition is off.")),
            ("GET", "/api/calls") if !settings().calls() => Ok(Response::error(
                404,
                "The Calls panel is off. `rb config` on the computer that runs rb web says how to turn it on.",
            )),
            ("GET", "/api/calls") => calls(shared, param(request, "r")?, request.param("p")),
            ("GET", "/api/settings") => {
                let config = settings();
                Ok(Response::json(&json!({
                    "terminal": shared.terminal,
                    "uh": shared.uh && config.uh_extras,
                    "uh_extras": config.uh_extras,
                    "calls_panel": config.calls(),
                })))
            }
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
                        from: body["from"].as_u64().map(|f| f as u32),
                        side: if body["side"] == "base" { Side::Base } else { Side::Head },
                        author: author(state, i),
                        body: body["body"].as_str().unwrap_or_default().to_string(),
                        suggested: false,
                        note: false,
                        meta: crate::store::Meta::from_json(body.get("meta"))?,
                    },
                )?;
                Ok(json!({ "id": id }))
            }),
            ("POST", "/api/verdict") => change(shared, &body, |state, i| {
                let id = body["id"].as_u64().ok_or_else(|| Error::new("Which comment?"))?;
                let verdict = match body["verdict"].as_str() {
                    Some("accepted") => Some(crate::store::Verdict::Accepted),
                    Some("dismissed") => Some(crate::store::Verdict::Dismissed),
                    _ => None,
                };
                comments::judge(state, i, &[id], verdict)?;
                Ok(json!({ "id": id, "verdict": verdict }))
            }),
            ("POST", "/api/reply") => change(shared, &body, |state, i| {
                let id = body["id"].as_u64().ok_or_else(|| Error::new("Which comment?"))?;
                let who = body["author"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| author(state, i));
                let meta = crate::store::Meta::from_json(body.get("meta"))?;
                comments::reply(
                    state,
                    i,
                    id,
                    who,
                    body["body"].as_str().unwrap_or_default().to_string(),
                    meta,
                )?;
                Ok(json!({ "id": id }))
            }),
            ("POST", "/api/ack") => change(shared, &body, |state, i| {
                let id = body["id"].as_u64().ok_or_else(|| Error::new("Which comment?"))?;
                let undo = body["undo"].as_bool().unwrap_or(false);
                comments::ack(state, i, &[id], undo)?;
                Ok(json!({ "id": id, "acked": !undo }))
            }),
            ("POST", "/api/remove") => remove(shared, &body),
            ("POST", "/api/resolve") => change(shared, &body, |state, i| {
                let id = body["id"].as_u64().ok_or_else(|| Error::new("Which comment?"))?;
                let resolved = body["resolved"].as_bool().unwrap_or(true);
                // The person on the page needn't say why; when a reason
                // comes, it goes on the thread.
                let reason = match body["reason"].as_str().filter(|r| !r.trim().is_empty()) {
                    Some(text) => Some(comments::Reason {
                        author: body["author"]
                            .as_str()
                            .map(String::from)
                            .unwrap_or_else(|| author(state, i)),
                        body: text.to_string(),
                        meta: crate::store::Meta::from_json(body.get("meta"))?,
                    }),
                    None => None,
                };
                comments::resolve(state, i, &[id], resolved, reason)?;
                Ok(json!({ "id": id, "resolved": resolved }))
            }),
            ("POST", "/api/context") => change(shared, &body, |state, i| {
                let word = body["kind"].as_str().unwrap_or("note");
                let kind = crate::context::kind(word)?;
                let text = |key: &str| body[key].as_str().map(String::from);
                let id = crate::context::add(
                    state,
                    i,
                    crate::context::New {
                        kind,
                        target: text("target"),
                        title: text("title"),
                        body: text("body"),
                        author: author(state, i),
                    },
                )?;
                Ok(json!({ "id": id }))
            }),
            ("POST", "/api/context/remove") => change(shared, &body, |state, i| {
                let id = body["id"].as_u64().ok_or_else(|| Error::new("Which item?"))?;
                crate::context::remove(state, i, id)?;
                Ok(json!({ "id": id }))
            }),
            ("POST", "/api/new") => new_review(shared, &body),
            ("POST", "/api/tag") => change(shared, &body, |state, i| {
                let who = author(state, i);
                let tags = crate::lists::tag(state, i, &strings(&body["add"]), &strings(&body["remove"]), &who, None)?;
                Ok(json!({ "tags": tags }))
            }),
            ("POST", "/api/kind") => change(shared, &body, |state, i| {
                let kind = match body["kind"].as_str().and_then(rb_query::Kind::from_word) {
                    Some(rb_query::Kind::Own) => crate::store::ReviewKind::Own,
                    Some(rb_query::Kind::External) => crate::store::ReviewKind::External,
                    None => return Err(Error::new("kind is self or external.")),
                };
                state.reviews[i].kind = Some(kind);
                Ok(json!({ "kind": kind }))
            }),
            ("POST", "/api/archive") => change(shared, &body, |state, i| {
                let on = !body["undo"].as_bool().unwrap_or(false);
                crate::lists::archive(state, i, on);
                Ok(json!({ "archived": on }))
            }),
            // These act on GitHub as the person, through gh; the page asks
            // first.
            ("POST", "/api/close") => change(shared, &body, |state, i| {
                let who = author(state, i);
                let said = crate::lists::close(state, i, &who, body["reopen"].as_bool().unwrap_or(false))?;
                Ok(json!({ "said": said }))
            }),
            ("POST", "/api/post") => change(shared, &body, |state, i| {
                crate::lists::post(
                    state,
                    i,
                    body["body"].as_str().unwrap_or_default(),
                    body["event"].as_str().unwrap_or("COMMENT"),
                    body["notes"].as_bool().unwrap_or(false),
                )
            }),
            ("POST", "/api/stack") => change(shared, &body, |state, i| {
                let merge = match body["action"].as_str() {
                    Some("merge") => true,
                    Some("rebase") => false,
                    _ => return Err(Error::new("action is rebase or merge.")),
                };
                let out = crate::lists::stack_action(state, i, merge)?;
                Ok(json!({ "said": out.trim() }))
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
    let (files, wanted) = if shared.next {
        let named = next::ASSETS.iter().any(|(p, _, _, _)| *p == path);
        (next::ASSETS, if named { path } else { "/index.html" })
    } else if path.starts_with("/assets/") {
        (assets::ASSETS, path)
    } else {
        // Every other address is the page, which reads where it is.
        (assets::ASSETS, "/index.html")
    };
    match files.iter().find(|(p, _, _, _)| *p == wanted) {
        // The page asks whether its copy is still good each time it opens.
        Some((_, kind, etag, _)) if request.header("if-none-match") == Some(&format!("\"{etag}\"")) => Ok(Response {
            status: 304,
            kind,
            headers: vec![("ETag", format!("\"{etag}\""))],
            body: Vec::new(),
        }),
        Some((_, kind, etag, bytes)) => Ok(Response {
            status: 200,
            kind,
            headers: vec![
                ("ETag", format!("\"{etag}\"")),
                ("Content-Encoding", "gzip".into()),
                (
                    "Cache-Control",
                    // The new editor's files keep their names from build to
                    // build, so the browser asks after them too.
                    if wanted == "/index.html" || shared.next {
                        "no-cache".into()
                    } else {
                        "max-age=31536000, immutable".into()
                    },
                ),
                (
                    "Content-Security-Policy",
                    "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; \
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
    let _locked = store.lock()?;
    let mut state = store.load()?;
    let name = body["review"].as_str().ok_or_else(|| Error::new("Which review?"))?;
    let i = index(&state, name)?;
    let answer = work(&mut state, i)?;
    store.save(&state)?;
    shared.tell(&json!({ "review": name }));
    Ok(Response::json(&answer))
}

/// Removes a review as `rb rm` does: a pull request's checkout and what rb
/// fetched for it, or only rb's marks and comments for a repository of
/// your own. The page asks first.
fn remove(shared: &Shared, body: &Value) -> Result<Response, Error> {
    let _held = shared.writing.lock().unwrap_or_else(|e| e.into_inner());
    let store = shared.store();
    let _locked = store.lock()?;
    let mut state = store.load()?;
    let name = body["review"].as_str().ok_or_else(|| Error::new("Which review?"))?;
    let i = index(&state, name)?;
    review::remove(&store, &mut state, i)?;
    store.save(&state)?;
    shared.tell(&json!({ "review": name, "removed": true }));
    Ok(Response::json(&json!({ "removed": name })))
}

/// Adds a review from the page's New review: a pull request's address
/// or `owner/repo#12`, or a folder on this computer, to one list.
fn new_review(shared: &Shared, body: &Value) -> Result<Response, Error> {
    let target = body["target"].as_str().unwrap_or_default().trim().to_string();
    if target.is_empty() {
        return Err(Error::new("Give a pull request's address, owner/repo#12, or a folder."));
    }
    let kind = match body["kind"].as_str().and_then(rb_query::Kind::from_word) {
        Some(rb_query::Kind::Own) => crate::store::ReviewKind::Own,
        _ => crate::store::ReviewKind::External,
    };
    let _held = shared.writing.lock().unwrap_or_else(|e| e.into_inner());
    let store = shared.store();
    let _locked = store.lock()?;
    let mut state = store.load()?;
    let folder = {
        let home = std::env::var("HOME").unwrap_or_default();
        let expanded = match target.strip_prefix("~/") {
            Some(rest) => format!("{home}/{rest}"),
            None => target.clone(),
        };
        let path = PathBuf::from(&expanded);
        (path.is_absolute() && path.exists()).then_some(path)
    };
    let i = match folder {
        Some(path) => review::local(&mut state, &path, None, false)?,
        None => review::checkout(
            &store,
            &mut state,
            review::Wanted {
                target,
                repo: None,
                remote: None,
                base: None,
                kb: None,
                show_deleted: true,
                kind: Some(kind),
            },
        )?,
    };
    state.reviews[i].kind = Some(kind);
    store.save(&state)?;
    let name = state.reviews[i].name.clone();
    shared.tell(&json!({ "review": name }));
    Ok(Response::json(
        &json!({ "review": name, "number": state.reviews[i].number }),
    ))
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
    // Each review's git work at once, so ten reviews take as long as one.
    let list: Vec<Value> = std::thread::scope(|scope| {
        let jobs: Vec<_> = state
            .reviews
            .iter()
            .map(|r| scope.spawn(move || snapshot(shared, r).ok()))
            .collect();
        state
            .reviews
            .iter()
            .enumerate()
            .zip(jobs)
            .map(|((i, r), job)| {
                let snapshot = job.join().ok().flatten();
                let mut about = review::about_at(r, snapshot.as_ref().map(|s| s.base.as_str()));
                crate::lists::describe(&state, i, &mut about);
                about["open"] = json!(snapshot.map(|s| s.changes.iter().filter(|c| !c.seen).count()));
                about["comments"] = json!(r.comments.iter().filter(|c| !c.resolved && !c.untouched_note()).count());
                about["new"] = json!(comments::new_count(r));
                about
            })
            .collect()
    });
    Ok(Response::json(&json!({
        "reviews": list,
        "host": host_name(),
        "version": env!("CARGO_PKG_VERSION"),
    })))
}

fn one_review(shared: &Shared, name: &str) -> Result<Response, Error> {
    let state = shared.store().load()?;
    let i = index(&state, name)?;
    let review = &state.reviews[i];
    let snapshot = snapshot(shared, review)?;
    let counts = review::line_counts(review, &snapshot.base, &snapshot.changes);
    let mut about = review::about_at(review, Some(&snapshot.base));
    crate::lists::describe(&state, i, &mut about);
    Ok(Response::json(&json!({
        "review": about,
        // With each file's hash, so the page keeps what it's read of a file
        // until that changes, and its lines added and removed.
        "files": snapshot.changes.iter().map(|c| {
            let mut file = json!(c);
            file["hash"] = json!(c.hash);
            if let Some((added, removed)) = counts.get(&c.path) {
                file["added"] = json!(added);
                file["removed"] = json!(removed);
            }
            file
        }).collect::<Vec<_>>(),
        // Each with the agent session that brought it, when one said.
        "commits": review::commits(review, &snapshot.base).into_iter().map(|c| {
            let mut commit = json!(c);
            if let Some(push) = review.pushes.iter().rev().find(|p| p.commits.contains(&c.sha)) {
                commit["meta"] = json!(push.meta);
            }
            commit
        }).collect::<Vec<_>>(),
        "sessions": crate::sessions::list(review),
        "tree": *snapshot.tree,
        "comments": comments::list(review, true),
        "context": crate::context::list(review),
    })))
}

/// rb's settings as they are now, so a page opened after `rb config`
/// changed one follows it. A file rb can't read counts as none, which
/// rb web said when it started.
fn settings() -> crate::config::Config {
    crate::config::load().unwrap_or_default()
}

/// Where things are defined in the review's checkout, and what each name
/// on each line means, for the editor's go to definition. Asks uh, or
/// scans, once for each state of the files. `uh` off only scans.
/// With `base`, the checkout as it was at the base, for removed lines.
fn symbols(shared: &Shared, name: &str, uh: bool, base: bool) -> Result<Response, Error> {
    let state = shared.store().load()?;
    let review = &state.reviews[index(&state, name)?];
    // The files as they are once it's this request's turn: ones asked for
    // while an earlier answer was worked out all get the latest.
    let _reading = lock(&shared.reading);
    let snapshot = snapshot(shared, review)?;
    let found = found(shared, review, &snapshot, uh, base)?;
    Ok(Response {
        status: 200,
        kind: "application/json",
        headers: vec![("Cache-Control", "no-store".into())],
        body: found.body.clone(),
    })
}

/// Where the names in a review's files are defined, by line and column: in
/// the file `p`, or in every file it changes. With `side=base`, as they were
/// at the base.
fn names(shared: &Shared, request: &Request) -> Result<Response, Error> {
    let state = shared.store().load()?;
    let review = &state.reviews[index(&state, param(request, "r")?)?];
    let base = request.param("side") == Some("base");
    let (snapshot, names) = named(shared, review, base)?;
    let paths = match request.param("p") {
        Some(path) => vec![safe_path(path)?],
        None => snapshot.changes.iter().map(|c| c.path.clone()).collect(),
    };
    Ok(Response::json(&json!(names.of(&paths))))
}

/// The lines that use the definition at `line` and `col` of the file `p`,
/// each with its text.
fn uses(shared: &Shared, request: &Request) -> Result<Response, Error> {
    let state = shared.store().load()?;
    let review = &state.reviews[index(&state, param(request, "r")?)?];
    let base = request.param("side") == Some("base");
    let number = |name: &str| {
        param(request, name)?
            .parse::<u32>()
            .map_err(|_| Error::new(format!("{name} isn't a number.")))
    };
    let path = safe_path(param(request, "p")?)?;
    let (_, names) = named(shared, review, base)?;
    let all = names.uses(&path, number("line")?, number("col")?);
    let mut texts: HashMap<String, Vec<String>> = HashMap::new();
    let shown: Vec<Value> = all
        .iter()
        .take(MOST_USES)
        .map(|at| {
            let lines = texts.entry(at.path.clone()).or_insert_with(|| {
                let now = || std::fs::read(review.path.join(&at.path)).ok();
                let then = || base_file(shared, review, &at.path).ok().map(|b| b.to_vec());
                let bytes = if base { then().or_else(now) } else { now() };
                String::from_utf8_lossy(&bytes.unwrap_or_default())
                    .lines()
                    .map(String::from)
                    .collect()
            });
            let text = lines.get(at.line as usize - 1).cloned().unwrap_or_default();
            json!({ "path": at.path, "line": at.line, "col": at.col, "len": at.len, "text": text })
        })
        .collect();
    Ok(Response::json(&json!({ "count": all.len(), "uses": shown })))
}

/// The most uses to show of one definition.
const MOST_USES: usize = 300;

/// A review's names, worked out once for each state of its files.
fn named(shared: &Shared, review: &Review, base: bool) -> Result<(Snapshot, Arc<crate::names::Names>), Error> {
    let _naming = lock(&shared.naming);
    let snapshot = snapshot(shared, review)?;
    let key = state_of(review, &snapshot);
    let slot = format!("{}{}", review.name, if base { "\0base" } else { "" });
    let cached = lock(&shared.names)
        .get(&slot)
        .filter(|(k, _)| *k == key)
        .map(|(_, names)| names.clone());
    if let Some(names) = cached {
        return Ok((snapshot, names));
    }
    let changed: HashMap<&str, Kind> = snapshot.changes.iter().map(|c| (c.path.as_str(), c.status)).collect();
    let wanted = |path: &str| crate::names::wants(path);
    let mut sources: Vec<crate::names::Source> = snapshot
        .tree
        .iter()
        .filter(|p| wanted(p))
        // The files the review deletes aren't there now, and those it changes
        // were something else at the base.
        .filter(|p| match changed.get(p.as_str()) {
            Some(kind) => !base && *kind != Kind::Deleted,
            None => true,
        })
        .map(|p| (p.clone(), review.path.join(p)))
        .collect();
    let names = if base {
        let (dir, written) = base_files(shared, review, &snapshot)?;
        sources.extend(written.iter().filter(|p| wanted(p)).map(|p| (p.clone(), dir.join(p))));
        let names = crate::names::ask(&sources);
        let _ = std::fs::remove_dir_all(&dir);
        names
    } else {
        crate::names::ask(&sources)
    };
    let names = Arc::new(names);
    lock(&shared.names).insert(slot, (key, names.clone()));
    Ok((snapshot, names))
}

/// What a checkout's definitions are good for: its files as they are.
fn state_of(review: &Review, snapshot: &Snapshot) -> String {
    let mut key = format!("{}\0{}", review.path.display(), snapshot.base);
    for change in snapshot.changes.iter() {
        key.push('\0');
        key.push_str(&change.path);
        key.push(':');
        key.push_str(&change.hash);
    }
    key
}

/// The definitions, read once for each state of the files. Called with
/// `reading` held.
fn found(shared: &Shared, review: &Review, snapshot: &Snapshot, uh: bool, base: bool) -> Result<Arc<Found>, Error> {
    let key = format!("{}\0{uh}\0{base}", state_of(review, snapshot));
    let slot = format!("{}{}", review.name, if base { "\0base" } else { "" });
    let cached = lock(&shared.symbols)
        .get(&slot)
        .filter(|(k, _)| *k == key)
        .map(|(_, found)| found.clone());
    if let Some(found) = cached {
        return Ok(found);
    }
    let symbols = if base {
        let head = found(shared, review, snapshot, uh, false)?.symbols.clone();
        let changed = snapshot.changes.iter().map(|c| c.path.clone()).collect();
        crate::symbols::on_base(head, base_symbols(shared, review, snapshot, uh)?, &changed)
    } else {
        // Not the files the review deletes, which rb can put back to look at.
        let gone: HashSet<&str> = snapshot
            .changes
            .iter()
            .filter(|c| c.status == Kind::Deleted)
            .map(|c| c.path.as_str())
            .collect();
        let files: Vec<String> = snapshot
            .tree
            .iter()
            .filter(|p| !gone.contains(p.as_str()))
            .cloned()
            .collect();
        crate::symbols::find(&review.path, &files, uh)
    };
    let body = serde_json::to_vec(&symbols).map_err(|e| Error::new(e.to_string()))?;
    let found = Arc::new(Found { symbols, body });
    lock(&shared.symbols).insert(slot, (key, found.clone()));
    Ok(found)
}

/// The Calls panel's data: one file's outline with `path`, and otherwise
/// every function the review touched. rb reads the calls itself, and asks uh
/// only for the languages it doesn't read.
fn calls(shared: &Shared, name: &str, path: Option<&str>) -> Result<Response, Error> {
    let state = shared.store().load()?;
    let review = &state.reviews[index(&state, name)?];
    let path = path.map(safe_path).transpose()?;
    let _calling = lock(&shared.calling);
    let (snapshot, names) = named(shared, review, false)?;
    // Whether it takes uh: for a file only uh reads.
    let only_uh = |path: &str| !crate::names::reads(path) && crate::symbols::reads(path);
    let uh = match &path {
        Some(path) => only_uh(path),
        None => snapshot.changes.iter().any(|c| only_uh(&c.path)),
    };
    let state = state_of(review, &snapshot);
    let key = format!("{state}\0{uh}");
    // One made with uh has all that one without it does.
    let cached = lock(&shared.calls)
        .get(&review.name)
        .filter(|(k, _)| *k == key || *k == format!("{state}\0true"))
        .map(|(_, graph)| graph.clone());
    let graph = match cached {
        Some(graph) => graph,
        None => {
            let (_, then) = named(shared, review, true)?;
            let (mut head, mut base) = (names.symbols(), then.symbols());
            let mut missing = None;
            // What only uh reads, or all of it when rb couldn't.
            let ours = names.failed.is_empty() && then.failed.is_empty();
            if uh || !ours {
                let _reading = lock(&shared.reading);
                let more = found(shared, review, &snapshot, true, false)?;
                let was = base_symbols(shared, review, &snapshot, true)?;
                missing = [&more.symbols, &was]
                    .iter()
                    .map(|s| s.failed.clone())
                    .find(|f| !f.is_empty());
                let some = snapshot.changes.iter().any(|c| crate::names::reads(&c.path));
                if let Some(why) = &missing
                    && (path.is_some() || !ours || !some)
                {
                    return Err(Error::new(format!("The calls come from uh, and {why}.")));
                }
                if !ours {
                    (head, base) = Default::default();
                }
                if missing.is_none() {
                    for (to, mut from) in [(&mut head, more.symbols.clone()), (&mut base, was)] {
                        from.keep(|s| !ours || !crate::names::reads(&s.file));
                        to.add(from);
                    }
                }
            }
            let graph = Arc::new(crate::calls::Graph::new(
                &review.path,
                &head,
                &base,
                &snapshot.changes,
                |path| {
                    base_in(shared, review, &snapshot, path)
                        .ok()
                        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                },
            ));
            if let Some(why) = missing {
                // Not kept, so the next ask tries uh again.
                let mut panel = graph.review();
                panel.missing = format!("Files in other languages aren't here: {why}.");
                return Ok(Response::json(&json!(panel)));
            }
            lock(&shared.calls).insert(review.name.clone(), (key, graph.clone()));
            graph
        }
    };
    let panel = match path {
        Some(path) => graph.file(&path),
        None => graph.review(),
    };
    Ok(Response::json(&json!(panel)))
}

/// The changed files' definitions as they were at the base.
fn base_symbols(
    shared: &Shared,
    review: &Review,
    snapshot: &Snapshot,
    uh: bool,
) -> Result<crate::symbols::Symbols, Error> {
    let (dir, written) = base_files(shared, review, snapshot)?;
    let found = crate::symbols::find(&dir, &written, uh);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(found)
}

/// The changed files' base versions, written to a folder of their own under
/// the names the diff shows. Whoever asks removes the folder.
fn base_files(shared: &Shared, review: &Review, snapshot: &Snapshot) -> Result<(PathBuf, Vec<String>), Error> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&(review.path.display().to_string(), &snapshot.base), &mut h);
    // A folder of its own for each answer, so two at once don't share one.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("rb-base-{:x}-{nanos:x}", std::hash::Hasher::finish(&h)));
    let _ = std::fs::remove_dir_all(&dir);
    let mut written = Vec::new();
    for change in snapshot.changes.iter() {
        let Ok(bytes) = base_in(shared, review, snapshot, &change.path) else {
            continue;
        };
        let to = dir.join(&change.path);
        // A file whose name is now a folder's has no place beside what's in
        // the folder. The rest still count.
        if to.parent().is_some_and(|p| std::fs::create_dir_all(p).is_err())
            || std::fs::write(&to, bytes.as_slice()).is_err()
        {
            continue;
        }
        written.push(change.path.clone());
    }
    std::fs::create_dir_all(&dir).map_err(|e| Error::new(e.to_string()))?;
    Ok((dir, written))
}

/// The open comments as a prompt for an agent, as `rb pull` prints them.
fn prompt(shared: &Shared, name: &str) -> Result<Response, Error> {
    let state = shared.store().load()?;
    let review = &state.reviews[index(&state, name)?];
    Ok(Response::json(&json!({
        "review": review.name,
        "prompt": comments::prompt(review),
        "count": review.comments.iter().filter(|c| !c.resolved && comments::wanted(c)).count(),
    })))
}

/// The prompt that asks an agent to review its own change, as `rb review
/// --self` prints it.
fn self_review(shared: &Shared, name: &str) -> Result<Response, Error> {
    let state = shared.store().load()?;
    let review = &state.reviews[index(&state, name)?];
    Ok(Response::json(&json!({
        "review": review.name,
        "prompt": comments::self_review_prompt(review),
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
        match base_file(shared, review, &path) {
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
                Arc::new(std::fs::read(&real).map_err(|e| Error::new(e.to_string()))?)
            }
            // A deleted file shows as it was.
            _ => match base_file(shared, review, &path) {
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
        body: if binary {
            Vec::new()
        } else {
            Arc::unwrap_or_clone(bytes)
        },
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

pub(crate) fn token() -> Result<String, Error> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| Error::new(format!("Couldn't make a token: {e}")))?;
    Ok(hex(&bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn encode(text: &str) -> String {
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
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(look_up_host_name).clone()
}

fn look_up_host_name() -> String {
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

/// The review `path` is in, or with no path the one this folder is in,
/// with the rest of the path inside it. The deepest checkout that holds
/// it, for one inside another.
fn find_review(
    store: &Store,
    path: Option<&std::path::Path>,
) -> Result<Option<(crate::store::Review, PathBuf, bool)>, Error> {
    let target = match path {
        Some(path) => std::path::absolute(path).map_err(|e| Error::new(e.to_string()))?,
        None => match std::env::current_dir() {
            Ok(here) => here,
            Err(_) => return Ok(None),
        },
    };
    let target = crate::store::canonical(&target);
    let state = store.load()?;
    let found = state
        .reviews
        .into_iter()
        .filter_map(|r| {
            let root = crate::store::canonical(&r.path);
            let rest = target.strip_prefix(&root).ok()?.to_path_buf();
            Some((root.components().count(), r, rest))
        })
        .max_by_key(|(depth, _, _)| *depth);
    match found {
        Some((_, review, rest)) => Ok(Some((review, rest, target.is_dir()))),
        None => match path {
            Some(path) => Err(Error::new(format!(
                "{} isn't in a review. `rb ls` lists them.",
                path.display()
            ))),
            None => Ok(None),
        },
    }
}

/// The folder of the review `path` is in, as [`find_review`] finds it.
pub(crate) fn review_folder(store: &Store, path: Option<&std::path::Path>) -> Result<Option<PathBuf>, Error> {
    Ok(find_review(store, path)?.map(|(review, _, _)| review.path))
}

/// The part of the page's address that opens a review: the one `path`
/// is in, or with no path the one this folder is in, at that file.
fn review_link(store: &Store, path: Option<&std::path::Path>) -> Result<String, Error> {
    let Some((review, rest, is_dir)) = find_review(store, path)? else {
        return Ok(String::new());
    };
    let mut link = format!("?r={}", encode(&review.name));
    let file: Vec<String> = rest
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if path.is_some() && !file.is_empty() && !is_dir {
        link.push_str(&format!("&f={}", encode(&file.join("/"))));
    }
    Ok(link)
}

/// Whether an rb web answers on this port already.
pub(crate) fn serving(port: u16) -> bool {
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_secs(1)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    if write!(
        stream,
        "GET /api/reviews HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .is_err()
    {
        return false;
    }
    let mut answer = Vec::new();
    let _ = stream.take(1 << 20).read_to_end(&mut answer);
    let answer = String::from_utf8_lossy(&answer);
    answer.starts_with("HTTP/1.1 200") && answer.contains("\"version\"")
}

/// cmux, when rb runs in one of its terminals: on PATH, or inside the app.
pub(crate) fn cmux() -> Option<PathBuf> {
    if std::env::var_os("RB_NO_CMUX").is_some() {
        return None;
    }
    let inside = ["CMUX_WORKSPACE_ID", "CMUX_SURFACE_ID", "CMUX_SOCKET_PATH"]
        .iter()
        .any(|v| std::env::var_os(v).is_some_and(|x| !x.is_empty()));
    if !inside {
        return None;
    }
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join("cmux"))
        .chain([PathBuf::from("/Applications/cmux.app/Contents/Resources/bin/cmux")])
        .find(|bin| bin.is_file())
}

/// Opens the page: in a cmux browser split beside the terminal when rb
/// runs inside cmux, and otherwise in the computer's browser.
pub(crate) fn open_page(url: &str, quiet: bool) {
    let over_ssh = std::env::var_os("SSH_CONNECTION").is_some();
    if let Some(bin) = cmux() {
        // cmux's browser reaches the machine the terminal is on as
        // localhost, over cmux ssh too.
        let url = url.replacen("http://127.0.0.1:", "http://localhost:", 1);
        if run_briefly(std::process::Command::new(bin).args(["browser", "open-split", &url])) {
            if !quiet {
                println!("Opened it in a cmux browser split.");
            }
            return;
        }
        if over_ssh {
            if !quiet {
                println!(
                    "cmux doesn't let a cmux ssh session open its browser yet. Open a browser pane\n\
                     (Cmd-Shift-L) at {url}: in a cmux ssh workspace it reaches this computer."
                );
            }
            return;
        }
    }
    if !over_ssh {
        open_browser(url);
    }
}

/// Runs a command with nothing on its stdin or stdout, and says whether it
/// worked within a few seconds.
fn run_briefly(command: &mut std::process::Command) -> bool {
    use std::process::Stdio;
    let Ok(mut child) = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    for _ in 0..100 {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => return false,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    false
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
    let token = if options.token || options.terminal {
        Some(token()?)
    } else {
        None
    };
    let rb = options.remote_rb.clone().unwrap_or_else(|| "rb".into());
    // A login shell, so rb is on PATH the way it is when you log in.
    let remote = format!(
        "exec $SHELL -lc '{} web --port 0 --no-open --lifeline{}{}{} --json'",
        rb.replace('\'', ""),
        if token.is_some() { " --token-stdin" } else { "" },
        // The far side picks its own default, so only what was asked for
        // goes along.
        if options.full {
            " --full"
        } else if options.classic {
            " --classic"
        } else if options.terminal {
            " --next --terminal"
        } else {
            ""
        },
        if options.uh { " --uh" } else { "" }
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
                let what = if options.full { "rb web --full" } else { "rb web" };
                println!("{what}: running on {host} and forwarded here.\n\nOpen {url}\n\nCtrl-C stops both.");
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
                open_page(&url, options.json);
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
