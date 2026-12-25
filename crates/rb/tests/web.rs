//! `rb web` and comments, against a repository on disk reviewed with
//! `rb local`. The server is started as the person would start it, and
//! these requests are what the page sends.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl World {
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("home")).unwrap();
        World { _dir: dir, root }
    }

    fn env(&self, command: &mut Command) {
        command
            .env("HOME", self.root.join("home"))
            .env_remove("XDG_CONFIG_HOME")
            .env("RB_HOME", self.root.join("rb"))
            .env("RB_GITHUB_API", "off")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.root.join("home/.gitconfig"))
            .env("GIT_AUTHOR_NAME", "Ada")
            .env("GIT_AUTHOR_EMAIL", "ada@example.com")
            .env("GIT_COMMITTER_NAME", "Ada")
            .env("GIT_COMMITTER_EMAIL", "ada@example.com")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("SSH_CONNECTION")
            .env_remove("CMUX_WORKSPACE_ID")
            .env_remove("CMUX_SURFACE_ID")
            .env_remove("CMUX_SOCKET_PATH")
            .env_remove("RB_NO_CMUX")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY");
    }

    fn command(&self, dir: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_rb")).unwrap());
        self.env(&mut command);
        command.current_dir(dir).args(args);
        command
    }

    fn rb(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.command(dir, args).output().unwrap();
        assert!(
            out.status.success(),
            "rb {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn rb_fails(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.command(dir, args).output().unwrap();
        assert!(!out.status.success(), "rb {} should have failed", args.join(" "));
        String::from_utf8(out.stderr).unwrap()
    }

    fn json(&self, dir: &Path, args: &[&str]) -> Value {
        let mut all = args.to_vec();
        all.push("--json");
        serde_json::from_str(&self.rb(dir, &all)).unwrap()
    }

    fn git(&self, dir: &Path, args: &[&str]) {
        let mut command = Command::new("git");
        self.env(&mut command);
        let out = command.current_dir(dir).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn write(&self, file: PathBuf, text: &str) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    /// A repository on a branch that changed, added and deleted a file
    /// since main, reviewed with `rb local`.
    fn review(&self) -> PathBuf {
        let repo = self.root.join("widgets");
        std::fs::create_dir_all(&repo).unwrap();
        self.git(&repo, &["init", "-q", "-b", "main"]);
        self.write(repo.join("src/lib.rs"), "fn one() {}\nfn two() {}\nfn three() {}\n");
        self.write(repo.join("src/gone.rs"), "// going\n");
        self.write(repo.join("README.md"), "# Widgets\n");
        self.git(&repo, &["add", "-A"]);
        self.git(&repo, &["commit", "-q", "-m", "main"]);
        self.git(&repo, &["checkout", "-q", "-b", "feature"]);
        self.write(repo.join("src/lib.rs"), "fn one() {}\nfn two() { 2 }\nfn three() {}\n");
        self.write(repo.join("src/new.rs"), "fn new() {}\n");
        std::fs::remove_file(repo.join("src/gone.rs")).unwrap();
        self.git(&repo, &["add", "-A"]);
        self.git(&repo, &["commit", "-q", "-m", "feature"]);
        self.rb(&repo, &["local", "--base", "main"]);
        repo
    }
}

struct Server {
    child: Option<Child>,
    port: u16,
    url: String,
    cookie: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Server {
    fn start(world: &World) -> Server {
        Server::start_with(world, &[])
    }

    fn start_with(world: &World, extra: &[&str]) -> Server {
        let mut args = vec!["web", "--port", "0", "--no-open", "--json"];
        args.extend_from_slice(extra);
        let mut child = world
            .command(&world.root, &args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let ready: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("rb web said {line:?}"));
        let port = ready["port"].as_u64().unwrap() as u16;
        let url = ready["url"].as_str().unwrap().to_string();
        let mut server = Server {
            child: Some(child),
            port,
            url,
            cookie: String::new(),
        };
        let Some(token) = server.url.split("t=").nth(1).map(str::to_string) else {
            return server;
        };
        let (status, head, _) = server.request("GET", &format!("/?t={token}"), None, &[]);
        assert_eq!(status, 302, "{head}");
        let cookie = head
            .lines()
            .find_map(|l| l.strip_prefix("Set-Cookie: "))
            .expect("a cookie")
            .split(';')
            .next()
            .unwrap()
            .to_string();
        assert!(head.contains("HttpOnly") && head.contains("SameSite=Strict"), "{head}");
        server.cookie = cookie;
        server
    }

    /// One request, as raw HTTP; returns the status, the head and the body.
    fn request(&self, method: &str, path: &str, body: Option<&Value>, extra: &[&str]) -> (u16, String, Vec<u8>) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let body = body.map(|b| b.to_string()).unwrap_or_default();
        let mut head = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n", self.port);
        if !self.cookie.is_empty() {
            head.push_str(&format!("Cookie: other=1; {}\r\n", self.cookie));
        }
        for line in extra {
            head.push_str(line);
            head.push_str("\r\n");
        }
        if method == "POST" && !extra.iter().any(|l| l.starts_with("Content-Type")) {
            head.push_str("Content-Type: application/json\r\n");
        }
        head.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()));
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body.as_bytes()).unwrap();
        let mut all = Vec::new();
        stream.read_to_end(&mut all).unwrap();
        let split = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&all[..split]).into_owned();
        let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
        (status, head, all[split + 4..].to_vec())
    }

    fn get(&self, path: &str) -> Value {
        let (status, head, body) = self.request("GET", path, None, &[]);
        assert_eq!(status, 200, "GET {path}: {head}\n{}", String::from_utf8_lossy(&body));
        serde_json::from_slice(&body).unwrap()
    }

    fn post(&self, path: &str, body: Value) -> Value {
        let (status, head, answer) = self.request("POST", path, Some(&body), &[]);
        assert_eq!(status, 200, "POST {path}: {head}\n{}", String::from_utf8_lossy(&answer));
        serde_json::from_slice(&answer).unwrap()
    }

    fn text(&self, path: &str) -> String {
        let (status, head, body) = self.request("GET", path, None, &[]);
        assert_eq!(status, 200, "GET {path}: {head}");
        String::from_utf8(body).unwrap()
    }
}

fn q(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[test]
fn comments_follow_their_line_and_come_back_with_their_replies() {
    let world = World::new();
    let repo = world.review();
    assert_eq!(
        world.rb(&repo, &["comment", "src/lib.rs:2", "Why", "two?"]).trim(),
        "Comment 1 added."
    );
    world.rb(
        &repo,
        &[
            "comment",
            "src/gone.rs:1",
            "--base",
            "--as",
            "Claude Code",
            "Was this used?",
        ],
    );
    world.rb(&repo, &["reply", "1", "--as", "Claude Code", "It returns `2` now."]);

    let listed = world.json(&repo, &["comments"]);
    let comments = listed["comments"].as_array().unwrap();
    assert_eq!(comments.len(), 2);
    assert_eq!(comments[0]["author"], "Ada");
    assert_eq!(comments[0]["path"], "src/lib.rs");
    assert_eq!(comments[0]["line"], 2);
    assert_eq!(comments[0]["replies"][0]["author"], "Claude Code");
    assert_eq!(comments[1]["side"], "base");

    // Lines added above it move it down with its line.
    world.write(
        repo.join("src/lib.rs"),
        "// top\n// more\nfn one() {}\nfn two() { 2 }\nfn three() {}\n",
    );
    let listed = world.json(&repo, &["comments"]);
    assert_eq!(listed["comments"][0]["line"], 4);
    assert!(listed["comments"][0].get("outdated").is_none());

    assert!(
        world.rb_fails(&repo, &["resolve", "1"]).contains("--reason"),
        "an agent says why it resolves"
    );
    world.rb(
        &repo,
        &["resolve", "1", "--reason", "Fixed the count.", "--as", "Claude"],
    );
    assert_eq!(
        world.json(&repo, &["comments"])["comments"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        world.json(&repo, &["comments", "--all"])["comments"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let text = world.rb(&repo, &["comments", "--all"]);
    assert!(text.contains("src/lib.rs:4 [resolved]"), "{text}");

    assert!(
        world
            .rb_fails(&repo, &["comment", "src/lib.rs:99", "x"])
            .contains("no line 99")
    );
    assert!(
        world
            .rb_fails(&repo, &["comment", "src/lib.rs", "x"])
            .contains("file and line")
    );
    assert!(
        world
            .rb_fails(&repo, &["resolve", "9", "--reviewer"])
            .contains("no comment 9")
    );

    // A checkout brought up to date keeps its comments.
    world.rb(&repo, &["local", "--base", "main"]);
    assert_eq!(
        world.json(&repo, &["comments", "--all"])["comments"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn rb_web_opens_at_a_plain_address_and_only_for_this_computer() {
    let world = World::new();
    world.review();
    let server = Server::start(&world);
    assert_eq!(server.url, format!("http://127.0.0.1:{}/", server.port));
    let (status, _, _) = server.request("GET", "/api/reviews", None, &[]);
    assert_eq!(status, 200);

    // Another site that points its own name at 127.0.0.1 isn't let in.
    let mut stream = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    write!(
        stream,
        "GET /api/reviews HTTP/1.1\r\nHost: evil.example:{}\r\n\r\n",
        server.port
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");

    // A page on another site can link here, but can't fetch from here.
    let (status, _, _) = server.request(
        "GET",
        "/api/reviews",
        None,
        &["Sec-Fetch-Site: cross-site", "Sec-Fetch-Mode: cors"],
    );
    assert_eq!(status, 403);
    let (status, _, _) = server.request(
        "GET",
        "/",
        None,
        &["Sec-Fetch-Site: cross-site", "Sec-Fetch-Mode: navigate"],
    );
    assert_eq!(status, 200);

    // Changes come only as JSON from the page's own origin.
    let body = json!({ "review": "widgets", "paths": [] });
    let (status, _, _) = server.request("POST", "/api/clear", Some(&body), &["Content-Type: text/plain"]);
    assert_eq!(status, 403);
    let (status, _, _) = server.request(
        "POST",
        "/api/clear",
        Some(&body),
        &["Origin: http://evil.example", "Content-Type: application/json"],
    );
    assert_eq!(status, 403);
    let (status, _, _) = server.request(
        "POST",
        "/api/clear",
        Some(&body),
        &["Sec-Fetch-Site: cross-site", "Sec-Fetch-Mode: navigate"],
    );
    assert_eq!(status, 403);

    // The page itself, gzipped, with a policy that keeps scripts its own.
    let (status, head, page) = server.request("GET", "/", None, &[]);
    assert_eq!(status, 200);
    assert!(head.contains("Content-Encoding: gzip"), "{head}");
    assert!(head.contains("script-src 'self'"), "{head}");
    assert_eq!(&page[..2], &[0x1f, 0x8b]);
    let (status, _, _) = server.request("GET", "/assets/nothing.js", None, &[]);
    assert_eq!(status, 404);

    // The page's files carry a hash of what's in them, so the browser keeps
    // them for good; the page itself it checks each time, and gets a short
    // answer when it hasn't changed.
    let etag = head
        .lines()
        .find_map(|l| l.strip_prefix("ETag: "))
        .expect("an ETag")
        .to_string();
    assert!(head.contains("Cache-Control: no-cache"), "{head}");
    let (status, again, body) = server.request("GET", "/", None, &[&format!("If-None-Match: {etag}")]);
    assert_eq!(status, 304, "{again}");
    assert!(body.is_empty());

    // One connection answers request after request, as browsers like.
    let mut stream = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
    for _ in 0..3 {
        write!(
            stream,
            "GET /api/reviews HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
            server.port
        )
        .unwrap();
        let mut length = 0;
        let mut status = String::new();
        std::io::BufRead::read_line(&mut reader, &mut status).unwrap();
        assert!(status.starts_with("HTTP/1.1 200"), "{status}");
        loop {
            let mut line = String::new();
            std::io::BufRead::read_line(&mut reader, &mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            if let Some(n) = line.strip_prefix("Content-Length: ") {
                length = n.trim().parse().unwrap();
            }
            if let Some(c) = line.strip_prefix("Connection: ") {
                assert_eq!(c.trim(), "keep-alive");
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["reviews"][0]["name"], "widgets");
    }
}

#[test]
fn rb_web_with_a_token_answers_only_the_browser_that_brought_it() {
    let world = World::new();
    world.review();
    // start_with signs in with the printed address, as the browser would.
    let server = Server::start_with(&world, &["--token"]);
    assert!(server.url.contains("/?t="), "{}", server.url);
    assert_eq!(server.get("/api/reviews")["reviews"][0]["name"], "widgets");
    let anon = Server {
        child: None,
        port: server.port,
        url: String::new(),
        cookie: String::new(),
    };
    let (status, _, _) = anon.request("GET", "/api/reviews", None, &[]);
    assert_eq!(status, 401);
    let (status, _, _) = anon.request("GET", "/?t=0000", None, &[]);
    assert_eq!(status, 401);
    let (status, _, _) = anon.request("GET", "/", None, &[]);
    assert_eq!(status, 401);
}

#[test]
fn the_page_reads_a_review_comments_on_it_and_clears_it() {
    let world = World::new();
    let repo = world.review();
    let server = Server::start(&world);

    let reviews = server.get("/api/reviews");
    assert_eq!(reviews["reviews"][0]["name"], "widgets");
    assert_eq!(reviews["reviews"][0]["open"], 3);

    let review = server.get("/api/review?r=widgets");
    let files: Vec<(String, String)> = review["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["path"].as_str().unwrap().into(), f["status"].as_str().unwrap().into()))
        .collect();
    assert_eq!(
        files,
        [
            ("src/gone.rs".into(), "deleted".into()),
            ("src/lib.rs".into(), "modified".into()),
            ("src/new.rs".into(), "added".into()),
        ]
    );
    // Each file's lines added and removed, the commits, and rb's number.
    let counts: Vec<(u64, u64)> = review["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["added"].as_u64().unwrap(), f["removed"].as_u64().unwrap()))
        .collect();
    assert_eq!(counts, [(0, 1), (1, 1), (1, 0)]);
    assert_eq!(review["commits"].as_array().unwrap().len(), 1);
    assert_eq!(review["commits"][0]["subject"], "feature");
    assert_eq!(review["review"]["number"], 1);
    assert_eq!(review["review"]["link"], "http://localhost:7420/local/widgets/pull/1");
    // A review's address opens the page, which reads where it is.
    let (status, _, page) = server.request("GET", "/pull/1/files", None, &[]);
    assert_eq!(status, 200);
    assert!(!page.is_empty());
    // The tree has every file, the deleted one too.
    let tree: Vec<&str> = review["tree"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert_eq!(tree, ["README.md", "src/gone.rs", "src/lib.rs", "src/new.rs"]);
    // Where things are defined, for go to definition. uh is off unless
    // asked for, and then rb only scans.
    let scanned = server.get("/api/symbols?r=widgets");
    assert_eq!(scanned["source"], "scan");
    assert_eq!(scanned["uh"], false);
    // The editor can turn uh, which rb builds in, on.
    let symbols = server.get("/api/symbols?r=widgets&uh=1");
    assert_eq!(symbols["source"], "uh");
    assert_eq!(symbols["uh"], true);
    let found: Vec<(&str, &str, u64)> = symbols["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["name"].as_str().unwrap(),
                s["file"].as_str().unwrap(),
                s["line"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("one", "src/lib.rs", 1),
            ("two", "src/lib.rs", 2),
            ("three", "src/lib.rs", 3),
            ("new", "src/new.rs", 1)
        ]
    );

    // What each file defines and calls, for the Calls panel.
    let calls = server.get("/api/calls?r=widgets&p=src/lib.rs");
    let nodes = calls["nodes"].as_array().unwrap();
    let outline: Vec<(&str, &Value)> = calls["files"][0]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| &nodes[i.as_u64().unwrap() as usize])
        .map(|n| (n["name"].as_str().unwrap(), &n["edit"]))
        .collect();
    assert_eq!(
        outline,
        [
            ("one", &Value::Null),
            ("two", &json!("changed")),
            ("three", &Value::Null)
        ]
    );
    let all = server.get("/api/calls?r=widgets");
    let files: Vec<&str> = all["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["src/lib.rs", "src/new.rs"], "the files whose functions changed");

    assert_eq!(
        server.text("/api/file?r=widgets&p=src/lib.rs&side=head"),
        "fn one() {}\nfn two() { 2 }\nfn three() {}\n"
    );
    assert_eq!(
        server.text("/api/file?r=widgets&p=src/lib.rs&side=base"),
        "fn one() {}\nfn two() {}\nfn three() {}\n"
    );
    // A deleted file reads as it was.
    assert_eq!(server.text("/api/file?r=widgets&p=src/gone.rs&side=head"), "// going\n");
    let (status, _, _) = server.request("GET", "/api/file?r=widgets&p=src/new.rs&side=base", None, &[]);
    assert_eq!(status, 404);
    for bad in ["../home/.gitconfig", ".git/config", "src/../../x"] {
        let (status, _, _) = server.request("GET", &format!("/api/file?r=widgets&p={}", q(bad)), None, &[]);
        assert_ne!(status, 200, "{bad} was served");
    }
    // A link out of the checkout isn't followed.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(world.root.join("home"), repo.join("out")).unwrap();
        world.write(world.root.join("home/secret"), "secret\n");
        let (status, _, _) = server.request("GET", "/api/file?r=widgets&p=out/secret", None, &[]);
        assert_eq!(status, 403);
        std::fs::remove_file(repo.join("out")).unwrap();
    }

    // Listen for changes before making them.
    let mut events = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    events.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(
        events,
        "GET /api/events HTTP/1.1\r\nHost: localhost:{}\r\nCookie: {}\r\n\r\n",
        server.port, server.cookie
    )
    .unwrap();
    let mut events = BufReader::new(events);
    let mut line = String::new();
    events.read_line(&mut line).unwrap();
    assert!(line.starts_with("HTTP/1.1 200"), "{line}");

    let made = server.post(
        "/api/comment",
        json!({ "review": "widgets", "path": "src/lib.rs", "line": 2, "body": "Return a constant?" }),
    );
    assert_eq!(made["id"], 1);
    server.post("/api/reply", json!({ "review": "widgets", "id": 1, "body": "Yes." }));
    let listed = world.json(&repo, &["comments"]);
    assert_eq!(listed["comments"][0]["body"], "Return a constant?");
    assert_eq!(listed["comments"][0]["author"], "Ada");
    assert_eq!(listed["comments"][0]["replies"][0]["body"], "Yes.");
    let (status, _, body) = server.request(
        "POST",
        "/api/comment",
        Some(&json!({ "review": "widgets", "path": "../x", "line": 1, "body": "no" })),
        &[],
    );
    assert_eq!(status, 400, "{}", String::from_utf8_lossy(&body));

    // Copy as prompt hands over what `rb pull` prints.
    let pulled = server.get("/api/prompt?r=widgets");
    assert_eq!(pulled["count"], 1);
    assert_eq!(
        pulled["prompt"].as_str().unwrap().trim_end(),
        world.rb(&repo, &["pull"]).trim_end()
    );
    assert!(
        pulled["prompt"]
            .as_str()
            .unwrap()
            .contains("> Ada: Return a constant?\n> Ada: Yes.")
    );

    // A thread is new to the reviewer once someone else answers it, until
    // they ack it.
    let new = |server: &Server| server.get("/api/review?r=widgets")["comments"][0]["new"].clone();
    assert_eq!(new(&server), false, "Ada said the last word");
    world.rb(&repo, &["reply", "1", "Done", "--as", "Claude"]);
    assert_eq!(new(&server), true);
    assert_eq!(server.get("/api/reviews")["reviews"][0]["new"], 1);
    server.post("/api/ack", json!({ "review": "widgets", "id": 1 }));
    assert_eq!(new(&server), false);

    let cleared = server.post("/api/clear", json!({ "review": "widgets", "paths": ["src/lib.rs"] }));
    assert_eq!(cleared["cleared"], 1);
    let status = world.json(&repo, &["status"]);
    let open: Vec<&str> = status["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(open, ["src/gone.rs", "src/new.rs"]);
    server.post("/api/resolve", json!({ "review": "widgets", "id": 1 }));
    assert!(
        world.json(&repo, &["comments"])["comments"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // The page hears about it, and about a commit made outside rb web.
    let mut heard = String::new();
    while !heard.contains("\"review\":\"widgets\"") {
        let mut line = String::new();
        if events.read_line(&mut line).unwrap() == 0 {
            break;
        }
        heard.push_str(&line);
    }
    assert!(heard.contains("data: {\"review\":\"widgets\"}"), "{heard}");
    world.write(repo.join("src/new.rs"), "fn new() { /* more */ }\n");
    let mut later = String::new();
    loop {
        let mut line = String::new();
        if events.read_line(&mut line).unwrap() == 0 {
            break;
        }
        if line.starts_with("data:") {
            later = line;
            break;
        }
    }
    assert_eq!(later.trim(), "data: {\"review\":\"widgets\"}");
    let hash = |review: &Value| {
        review["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == "src/new.rs")
            .map(|f| f["hash"].as_str().unwrap().to_string())
            .unwrap()
    };
    let before = hash(&server.get("/api/review?r=widgets"));

    // A second edit to a file that's already changed leaves git's status as
    // it was; the page hears about it all the same, and gets the new text.
    world.write(repo.join("src/new.rs"), "fn new() { /* more, and more */ }\n");
    let mut again = String::new();
    loop {
        let mut line = String::new();
        if events.read_line(&mut line).unwrap() == 0 {
            break;
        }
        if line.starts_with("data:") {
            again = line;
            break;
        }
    }
    assert_eq!(again.trim(), "data: {\"review\":\"widgets\"}");
    // That event can be a late one from the first edit, so give the second
    // a moment to land rather than read the review once.
    let start = std::time::Instant::now();
    while hash(&server.get("/api/review?r=widgets")) == before && start.elapsed() < std::time::Duration::from_secs(10) {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_ne!(hash(&server.get("/api/review?r=widgets")), before);
    assert_eq!(
        server.text("/api/file?r=widgets&p=src/new.rs&side=head"),
        "fn new() { /* more, and more */ }\n"
    );

    // Removing a review of your own repository takes rb's marks and leaves
    // the files.
    assert_eq!(
        server.post("/api/remove", json!({ "review": "widgets" }))["removed"],
        "widgets"
    );
    assert!(server.get("/api/reviews")["reviews"].as_array().unwrap().is_empty());
    assert!(repo.join("src/new.rs").exists());
}

#[test]
fn rb_web_loads_plugins_from_its_folder() {
    let world = World::new();
    world.review();
    world.write(
        world.root.join("rb/web/plugins/hello.js"),
        "export default (rb) => rb.toast('hi');\n",
    );
    world.write(world.root.join("rb/web/plugins/notes.txt"), "not a plugin\n");
    let server = Server::start(&world);
    assert_eq!(server.get("/api/plugins")["plugins"], json!(["hello.js"]));
    assert!(server.text("/plugins/hello.js").contains("rb.toast"));
    let (status, _, _) = server.request("GET", "/plugins/notes.txt", None, &[]);
    assert_eq!(status, 404);
    let (status, _, _) = server.request("GET", "/plugins/..%2Fstate.json", None, &[]);
    assert_eq!(status, 404);
}

#[test]
fn a_second_rb_web_on_the_same_port_points_to_the_first() {
    let world = World::new();
    world.review();
    let server = Server::start(&world);
    let port = server.port.to_string();
    let said = world.rb(&world.root, &["web", "--port", &port, "--no-open"]);
    assert!(
        said.contains(&format!("already running here: http://127.0.0.1:{port}/")),
        "{said}"
    );

    // Something else on the port isn't mistaken for it.
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port().to_string();
    std::thread::spawn(move || {
        for stream in other.incoming() {
            drop(stream);
        }
    });
    let said = world.rb_fails(&world.root, &["web", "--port", &port, "--no-open"]);
    assert!(said.contains("in use"), "{said}");
}

/// `rb web --ssh` with an ssh that treats every host as this computer:
/// it starts rb web "there", forwards a port here, and keeps both up.
#[cfg(unix)]
#[test]
fn rb_web_over_ssh_forwards_a_port_and_keeps_it_up() {
    use std::os::unix::fs::PermissionsExt;

    let world = World::new();
    world.review();
    let bin = world.root.join("bin");
    let logs = world.root.join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    world.write(bin.join("ssh"), include_str!("fixtures/fake-ssh"));
    std::fs::set_permissions(bin.join("ssh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let rb = std::path::absolute(env!("CARGO_BIN_EXE_rb")).unwrap();
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();

    let mut command = world.command(
        &world.root,
        &[
            "web",
            "--ssh",
            "devbox",
            "--remote-rb",
            rb.to_str().unwrap(),
            "--port",
            &free.to_string(),
            "--no-open",
            "--json",
        ],
    );
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // Its own process group, as a command typed in a terminal has, so the
    // test can press Ctrl-C on it and its ssh processes together.
    use std::os::unix::process::CommandExt;
    let mut child = command
        .env("PATH", path)
        .env("SHELL", "/bin/sh")
        .env("FAKE_SSH_LOG", &logs)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let group = Group(child.id() as i32);
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("rb web --ssh said {line:?}"));
    assert_eq!(ready["port"], free);
    assert_eq!(ready["host"], "devbox");
    let url = ready["url"].as_str().unwrap().to_string();
    assert_eq!(url, format!("http://localhost:{free}/"));

    // The page works through the forward, and comes back after the
    // forward and then the server are lost and brought back.

    let server = Server {
        child: None,
        port: free,
        url,
        cookie: String::new(),
    };
    let wait_for = |server: &Server| {
        for _ in 0..60 {
            if TcpStream::connect(("127.0.0.1", free)).is_ok() {
                let (status, _, _) = server.request("GET", "/api/reviews", None, &[]);
                if status != 0 {
                    return status;
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        panic!("the forward never came up");
    };
    for _ in 0..60 {
        if TcpStream::connect(("127.0.0.1", free)).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    assert_eq!(server.get("/api/reviews")["reviews"][0]["name"], "widgets");

    let kill = |file: &str| {
        let pid = std::fs::read_to_string(logs.join(file)).unwrap();
        std::fs::remove_file(logs.join(file)).unwrap();
        Command::new("kill").arg(pid.trim()).status().unwrap();
    };
    kill("forward.pid");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(wait_for(&server), 200);
    assert_eq!(server.get("/api/reviews")["reviews"][0]["name"], "widgets");

    kill("server.pid");
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(wait_for(&server), 200);
    assert_eq!(
        server.get("/api/review?r=widgets")["files"].as_array().unwrap().len(),
        3
    );

    // Ctrl-C stops both: rb web on the host and the forward. Nothing it
    // started is left running, holding the terminal's output open.
    group.interrupt();
    child.wait().unwrap();
    group.wait_until_empty();
}

/// A process group that a test started. Dropping it stops whatever of the
/// group is still running.
#[cfg(unix)]
struct Group(i32);

#[cfg(unix)]
impl Group {
    /// Ctrl-C, as a terminal sends it: to every process in the group.
    fn interrupt(&self) {
        unsafe { libc::kill(-self.0, libc::SIGINT) };
    }

    fn empty(&self) -> bool {
        unsafe { libc::kill(-self.0, 0) != 0 }
    }

    /// Waits up to ten seconds for the group to be gone, and fails naming
    /// what's left.
    fn wait_until_empty(&self) {
        for _ in 0..100 {
            if self.empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let ps = Command::new("ps")
            .args(["-axo", "pid=,pgid=,command="])
            .output()
            .unwrap();
        let left: Vec<String> = String::from_utf8_lossy(&ps.stdout)
            .lines()
            .filter(|line| line.split_whitespace().nth(1) == Some(&self.0.to_string()))
            .map(str::to_string)
            .collect();
        panic!("still running ten seconds after Ctrl-C:\n{}", left.join("\n"));
    }
}

#[cfg(unix)]
impl Drop for Group {
    fn drop(&mut self) {
        if !self.empty() {
            unsafe { libc::kill(-self.0, libc::SIGKILL) };
        }
    }
}

#[cfg(unix)]
#[test]
fn rb_web_over_ssh_says_when_rb_is_missing_there() {
    use std::os::unix::fs::PermissionsExt;

    let world = World::new();
    let said = world.rb_fails(&world.root, &["web", "--ssh=-oProxyCommand=x", "--no-open"]);
    assert!(said.contains("isn't a host name"), "{said}");

    let bin = world.root.join("bin");
    world.write(bin.join("ssh"), include_str!("fixtures/fake-ssh"));
    std::fs::set_permissions(bin.join("ssh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = world
        .command(
            &world.root,
            &[
                "web",
                "--ssh",
                "devbox",
                "--remote-rb",
                "/nowhere/rb",
                "--port",
                "0",
                "--no-open",
            ],
        )
        .env("PATH", path)
        .env("SHELL", "/bin/sh")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("rb web didn't start on devbox"), "{said}");
}

#[test]
fn rb_web_opens_in_a_cmux_split_and_again_when_it_is_running() {
    use std::os::unix::fs::PermissionsExt;

    let world = World::new();
    let repo = world.review();
    // Stand-ins for cmux: one that notes what it's asked, and one that's
    // turned away, as cmux ssh is for now.
    let log = world.root.join("cmux.log");
    for (dir, script) in [
        ("bin", "#!/bin/sh\necho \"$@\" >> \"$CMUX_LOG\"\n"),
        ("refused", "#!/bin/sh\necho 'remote_relay_denied' >&2\nexit 1\n"),
    ] {
        let file = world.root.join(dir).join("cmux");
        world.write(file.clone(), script);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let in_cmux = |dir: &str, command: &mut Command| {
        let path = format!("{}:{}", world.root.join(dir).display(), std::env::var("PATH").unwrap());
        command
            .env("PATH", path)
            .env("CMUX_WORKSPACE_ID", "workspace-1")
            .env("CMUX_LOG", &log);
    };
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
        .to_string();
    let lines = || std::fs::read_to_string(&log).unwrap_or_default();

    // Started in the checkout, it opens that review beside the terminal.
    let mut command = world.command(&repo.join("src"), &["web", "--port", &port, "--json"]);
    in_cmux("bin", &mut command);
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut server = Server {
        child: Some(child),
        port: port.parse().unwrap(),
        url: String::new(),
        cookie: String::new(),
    };
    let mut line = String::new();
    BufReader::new(server.child.as_mut().unwrap().stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(ready["url"], format!("http://127.0.0.1:{port}/?r=widgets"));
    for _ in 0..100 {
        if !lines().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        lines(),
        format!("browser open-split http://localhost:{port}/?r=widgets\n")
    );

    // rb web again, with a file, opens it in the one that's running.
    let mut command = world.command(&repo, &["web", "src/lib.rs", "--port", &port]);
    in_cmux("bin", &mut command);
    let out = command.output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("already running"), "{said}");
    assert!(said.contains("cmux browser split"), "{said}");
    assert!(
        lines().ends_with(&format!(
            "browser open-split http://localhost:{port}/?r=widgets&f=src/lib.rs\n"
        )),
        "{}",
        lines()
    );
    let (status, _, _) = server.request("GET", "/?r=widgets&f=src/lib.rs", None, &[]);
    assert_eq!(status, 200);

    // A file outside every review is turned away.
    let said = world.rb_fails(&world.root, &["web", "home", "--port", &port]);
    assert!(said.contains("isn't in a review"), "{said}");

    // In a cmux ssh session cmux won't open its browser yet, so rb says how.
    let mut command = world.command(&repo, &["web", "--port", &port]);
    in_cmux("refused", &mut command);
    let out = command
        .env("SSH_CONNECTION", "10.0.0.1 1 10.0.0.2 22")
        .output()
        .unwrap();
    assert!(out.status.success());
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("Cmd-Shift-L"), "{said}");
    assert!(said.contains(&format!("http://localhost:{port}/?r=widgets")), "{said}");
}

/// `rb web --full` with a stand-in for openvscode-server: a script that
/// notes how it was run and answers HTTP, packed the way the release is.
#[cfg(target_os = "linux")]
#[test]
fn rb_web_full_downloads_checks_and_runs_vs_code_for_the_review() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new();
    let repo = world.review();
    let name = match std::env::consts::ARCH {
        "x86_64" => "linux-x64",
        "aarch64" => "linux-arm64",
        _ => "linux-armhf",
    };
    let top = format!("openvscode-server-v1.109.5-{name}");
    let stage = world.root.join("stage").join(&top);
    let script = stage.join("bin/openvscode-server");
    world.write(
        script.clone(),
        "#!/bin/sh\n\
         echo \"$*\" >> \"$(dirname \"$0\")/../calls.log\"\n\
         port=\n\
         while [ $# -gt 0 ]; do\n\
           case \"$1\" in --install-extension) exit 0 ;; --port) port=$2; shift ;; esac\n\
           shift\n\
         done\n\
         cd \"$(dirname \"$0\")\" && exec python3 -m http.server --bind 127.0.0.1 \"$port\"\n",
    );
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let releases = world.root.join("releases/openvscode-server-v1.109.5");
    std::fs::create_dir_all(&releases).unwrap();
    let tarball = releases.join(format!("{top}.tar.gz"));
    let out = Command::new("tar")
        .arg("-czf")
        .arg(&tarball)
        .arg("-C")
        .arg(world.root.join("stage"))
        .arg(&top)
        .output()
        .unwrap();
    assert!(out.status.success());
    let sum = String::from_utf8(Command::new("sha256sum").arg(&tarball).output().unwrap().stdout).unwrap();
    let sum = sum.split_whitespace().next().unwrap().to_string();
    world.write(world.root.join("review-base.vsix"), "a stand-in");
    let full = |sha: &str, args: &[&str]| {
        let mut command = world.command(&repo, &[&["web", "--full", "--no-open", "--json"][..], args].concat());
        command
            .env(
                "RB_OPENVSCODE_RELEASES",
                format!("file://{}", world.root.join("releases").display()),
            )
            .env("RB_OPENVSCODE_SHA256", sha)
            .env("RB_VSIX", world.root.join("review-base.vsix"));
        command
    };
    let installed = world.root.join(format!("rb/openvscode/1.109.5-{name}"));

    // A download that isn't the release is turned away and not kept.
    let out = full(&"0".repeat(64), &["--port", "0"]).output().unwrap();
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains(&format!("its SHA-256 is {sum}")), "{said}");
    assert!(!installed.exists());

    let mut first = full(&sum, &["--port", "0", "--lifeline"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(first.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("{line}"));
    let port = ready["port"].as_u64().unwrap();
    let url = ready["url"].as_str().unwrap().to_string();
    let token = std::fs::read_to_string(world.root.join("rb/openvscode/token")).unwrap();
    assert_eq!(
        url,
        format!("http://127.0.0.1:{port}/?tkn={token}&folder={}", repo.display())
    );
    let mode = std::fs::metadata(world.root.join("rb/openvscode/token"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);

    // The extension went in first, then the server for the review's folder.
    let calls = std::fs::read_to_string(installed.join("calls.log")).unwrap();
    let calls: Vec<&str> = calls.lines().collect();
    assert!(calls[0].starts_with("--install-extension"), "{calls:?}");
    assert!(calls[0].contains("--extensions-dir"), "{calls:?}");
    assert!(
        calls[1].starts_with(&format!("--host 127.0.0.1 --port {port} --connection-token-file")),
        "{calls:?}"
    );
    assert!(
        calls[1].contains(&format!("--default-folder {}", repo.display())),
        "{calls:?}"
    );
    let settings: Value = serde_json::from_str(
        &std::fs::read_to_string(world.root.join("rb/openvscode/data/data/Machine/settings.json")).unwrap(),
    )
    .unwrap();
    assert!(settings["reviewBase.rbPath"].as_str().unwrap().ends_with("rb"));

    // Again, with it running: the same page, and nothing installed twice.
    let again: Value =
        serde_json::from_str(&String::from_utf8(full(&sum, &["--port", "0"]).output().unwrap().stdout).unwrap())
            .unwrap();
    assert_eq!(again["running"], true);
    assert_eq!(again["url"], url.as_str());
    assert_eq!(
        std::fs::read_to_string(installed.join("calls.log"))
            .unwrap()
            .lines()
            .count(),
        2
    );

    // Closing its stdin, as `rb web --ssh` does when it stops, stops both.
    drop(first.stdin.take());
    let status = first.wait().unwrap();
    assert!(status.success());
    // VS Code's server stops a moment after rb does.
    let stopped = (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        TcpStream::connect(("127.0.0.1", port as u16)).is_err()
    });
    assert!(stopped, "VS Code's server is still listening");
}

#[test]
fn settings_turn_uhs_extras_off_in_rb_web() {
    let world = World::new();
    let repo = world.review();
    let listed = world.rb(&repo, &["config"]);
    assert!(
        listed.contains("uh-extras    on") && listed.contains("calls-panel  on"),
        "{listed}"
    );
    let server = Server::start_with(&world, &["--uh"]);
    let settings = server.get("/api/settings");
    assert_eq!(settings["uh"], true);
    assert_eq!(settings["uh_extras"], true);
    assert_eq!(settings["calls_panel"], true);

    // Turned off while rb web runs: the next page has it.
    world.rb(&repo, &["config", "calls-panel", "off"]);
    let settings = server.get("/api/settings");
    assert_eq!(
        (&settings["uh_extras"], &settings["calls_panel"]),
        (&json!(true), &json!(false))
    );
    world.rb(&repo, &["config", "calls-panel", "on"]);
    world.rb(&repo, &["config", "uh-extras", "off"]);
    let settings = server.get("/api/settings");
    assert_eq!(settings["uh"], false, "--uh gives way to the setting");
    assert_eq!(settings["uh_extras"], false);
    let file = world.json(&repo, &["config"])["file"].as_str().unwrap().to_string();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("uh-extras = false") && text.contains("calls-panel = true"),
        "{text}"
    );
    assert_eq!(world.rb(&repo, &["config", "uh-extras"]).trim(), "off");

    assert!(world.rb_fails(&repo, &["config", "uh"]).contains("no setting"));
    std::fs::write(&file, "uh-extras = maybe\n").unwrap();
    assert!(world.rb_fails(&repo, &["config"]).contains("config.toml"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "uh-extras = maybe\n");
}

/// Go to definition for code uh can't read: the server answers with a scan and
/// why, and goes on. Before uh had a process of its own, this ended rb web.
#[test]
fn code_uh_stops_on_leaves_the_server_running() {
    let world = World::new();
    let repo = world.review();
    // A test that stores the function it tests, which had uh go round for
    // good, and code nested deeper than a thread's usual stack takes.
    world.write(repo.join("go.mod"), "module example.com/m\n\ngo 1.21\n");
    world.write(repo.join("foo/foo.go"), "package foo\n\nfunc New() int { return 1 }\n");
    world.write(
        repo.join("foo/foo_test.go"),
        "package foo_test\n\nimport \"example.com/m/foo\"\n\nvar New = foo.New\n",
    );
    let nested = format!(
        "fn deep(a: i32) -> i32 {{ {}a{} }}\n",
        "(".repeat(4000),
        ")".repeat(4000)
    );
    world.write(repo.join("src/deep.rs"), &nested);
    world.git(&repo, &["add", "-A"]);
    world.git(&repo, &["commit", "-q", "-m", "more"]);
    let server = Server::start(&world);
    let found = server.get("/api/symbols?r=widgets&uh=1");
    assert_eq!(found["source"], "uh", "{found}");
    assert_eq!(found["failed"], Value::Null);
    let names: Vec<&str> = found["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["name"].as_str())
        .collect();
    assert!(names.contains(&"New") && names.contains(&"deep"), "{names:?}");

    // Deeper than any stack: uh is lost, and nothing else.
    let bottomless = format!(
        "fn deep(a: i32) -> i32 {{ {}a{} }}\n",
        "(".repeat(900_000),
        ")".repeat(900_000)
    );
    world.write(repo.join("src/deep.rs"), &bottomless);
    let found = server.get("/api/symbols?r=widgets&uh=1");
    assert_eq!(found["source"], "scan");
    assert!(
        found["failed"].as_str().unwrap().contains("uh stopped"),
        "{}",
        found["failed"]
    );
    assert!(found["symbols"].as_array().unwrap().iter().any(|s| s["name"] == "two"));
    // The calls in what rb reads itself don't need it.
    let calls = server.get("/api/calls?r=widgets&p=src/lib.rs");
    assert_eq!(calls["files"][0]["items"].as_array().unwrap().len(), 3, "{calls}");
    world.write(repo.join("src/Row.java"), "class Row { void go() { } }\n");
    let all = server.get("/api/calls?r=widgets");
    assert!(all["missing"].as_str().unwrap().contains("uh stopped"), "{all}");
    assert!(!all["files"].as_array().unwrap().is_empty(), "{all}");
    let (status, _, body) = server.request("GET", "/api/calls?r=widgets&p=src/Row.java", None, &[]);
    assert!(status >= 400 && String::from_utf8_lossy(&body).contains("uh stopped"));
    assert_eq!(server.get("/api/reviews")["reviews"].as_array().unwrap().len(), 1);
}

/// uh reads the whole folder. What isn't the review's stays out, and so do the
/// files it deletes, which rb puts back to look at.
#[test]
fn definitions_come_from_the_reviews_own_files() {
    let world = World::new();
    let repo = world.review();
    world.write(repo.join(".gitignore"), ".venv/\n");
    world.write(repo.join(".venv/lib/two.rs"), "fn two() {}\n");
    world.write(repo.join("src/gone.rs"), "fn two() {}\n");
    world.git(&repo, &["add", "-A"]);
    world.git(&repo, &["commit", "-q", "-m", "ignored"]);
    let server = Server::start(&world);
    let found = server.get("/api/symbols?r=widgets&uh=1");
    let mut files: Vec<&str> = found["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["name"] == "two")
        .filter_map(|s| s["file"].as_str())
        .collect();
    files.sort_unstable();
    assert_eq!(files, ["src/gone.rs", "src/lib.rs"], "nothing git ignores");
}

/// Every name in a file says where it's defined, and a definition says where
/// it's used, on both sides of a change.
#[test]
fn names_say_where_they_are_defined_and_used() {
    let world = World::new();
    let repo = world.review();
    world.write(
        repo.join("src/names.rs"),
        "pub struct Row {\n    pub id: u32,\n}\n\npub fn first(rows: &[Row]) -> u32 {\n    rows[0].id\n}\n",
    );
    let server = Server::start(&world);
    let got = server.get("/api/names?r=widgets&p=src/names.rs");
    let rows = got["files"]["src/names.rs"].as_array().unwrap();
    let places = got["places"].as_array().unwrap();
    let at = |line: u64, col: u64| {
        let row = rows
            .iter()
            .find(|r| r[0] == line && r[1] == col)
            .unwrap_or_else(|| panic!("no name at {line}:{col} in {got}"));
        assert_eq!(row[3], 0, "known for certain");
        let place = &places[row[4][0].as_u64().unwrap() as usize];
        (
            place[0].as_str().unwrap().to_string(),
            place[1].as_u64().unwrap(),
            place[4].as_str().unwrap().to_string(),
        )
    };
    assert_eq!(at(6, 4), ("src/names.rs".into(), 5, "rows".into()));
    assert_eq!(at(6, 12), ("src/names.rs".into(), 2, "id".into()));
    let used = server.get("/api/uses?r=widgets&p=src/names.rs&line=2&col=8");
    assert_eq!(used["uses"].as_array().unwrap().len(), 1, "{used}");
    // The file as it was, for the lines a change removes: this one is new.
    let before = server.get("/api/names?r=widgets&p=src/names.rs&side=base");
    assert!(before["files"].get("src/names.rs").is_none(), "{before}");
    let was = server.get("/api/names?r=widgets&p=src/lib.rs&side=base");
    assert!(!was["files"]["src/lib.rs"].as_array().unwrap().is_empty(), "{was}");
}

/// The Calls panel's rows by name, each with what's under it and what it
/// calls.
fn drawn(calls: &Value, list: &str) -> Vec<String> {
    let nodes = calls["nodes"].as_array().unwrap();
    let node = |i: &Value| &nodes[i.as_u64().unwrap() as usize];
    let names = |of: &Value, field: &str| -> Vec<String> {
        let all = of[field].as_array().into_iter().flatten();
        all.map(|i| node(i)["name"].as_str().unwrap().to_string()).collect()
    };
    let mut out = Vec::new();
    for file in calls["files"].as_array().unwrap() {
        for i in file[list].as_array().unwrap() {
            let of = node(i);
            let mut parts = vec![format!(
                "{} {}",
                of["kind"].as_str().unwrap(),
                of["name"].as_str().unwrap()
            )];
            for (word, field) in [("has", "members"), ("calls", "calls"), ("also", "unchanged")] {
                let names = names(of, field);
                if !names.is_empty() {
                    parts.push(format!("{word} {}", names.join(", ")));
                }
            }
            if let Some(edit) = of["edit"].as_str() {
                parts.push(edit.into());
            }
            out.push(parts.join("; "));
        }
    }
    out
}

#[test]
fn the_calls_panel_has_what_tests_are_told_to_be_called_and_calls_in_macros() {
    let world = World::new();
    let repo = world.review();
    world.write(
        repo.join("web/add.ts"),
        "export const add = (a: number, b: number) => plus(a, b);\nfunction plus(a: number, b: number) { return a + b; }\n",
    );
    world.write(
        repo.join("web/add.test.ts"),
        "import { add } from './add';\ndescribe('adding', () => {\n  it('adds two', () => {\n    expect(add(1, 1)).toBe(2);\n  });\n});\ntest('alone', () => {});\n",
    );
    world.write(
        repo.join("src/say.rs"),
        "trait Say { fn say(&self) -> String; }\nstruct Row;\nimpl Say for Row { fn say(&self) -> String { words() } }\nfn words() -> String { String::new() }\npub fn print(all: &[&dyn Say]) { for one in all { println!(\"{}\", one.say()); } }\n",
    );
    let server = Server::start(&world);
    let tests = server.get("/api/calls?r=widgets&p=web/add.test.ts");
    assert_eq!(
        drawn(&tests, "tests"),
        ["describe adding; has adds two", "function alone; added"]
    );
    let code = server.get("/api/calls?r=widgets&p=web/add.ts");
    assert_eq!(drawn(&code, "items"), ["function add; calls plus; added"]);
    let rust = server.get("/api/calls?r=widgets&p=src/say.rs");
    assert_eq!(
        drawn(&rust, "items"),
        ["function print; calls say; added"],
        "nothing else is a place to start"
    );
    assert_eq!(
        drawn(&rust, "types"),
        ["trait Say; has say; added", "struct Row; has say; added"]
    );
    // The trait's method leads to the one that runs.
    let say = rust["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["owner"] == "Say")
        .unwrap();
    assert_eq!(
        rust["nodes"][say["calls"][0].as_u64().unwrap() as usize]["owner"],
        "Row"
    );
    let all = server.get("/api/calls?r=widgets");
    assert!(all.get("missing").is_none(), "{all}");
    assert!(
        drawn(&all, "tests").contains(&"function adds two; calls add; added".into()),
        "{all}"
    );
}
