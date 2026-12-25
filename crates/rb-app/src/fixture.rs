//! A review in memory that answers as `rb web` does, for tests and for
//! drawing the screens.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use kb_app::backend::Reply;
use kb_app::remote::{Response, Transport};
use serde_json::{Value, json};

#[derive(Clone)]
pub struct Fake {
    state: Arc<Mutex<Review>>,
}

struct Review {
    head: BTreeMap<String, String>,
    base: BTreeMap<String, String>,
    comments: Vec<Value>,
    context: Vec<Value>,
    seen: Vec<String>,
    /// Reviews taken off with Remove Review.
    removed: Vec<String>,
    next: u64,
    /// Calls made, as `METHOD path`, for tests to look at.
    calls: Vec<String>,
    /// Every review in the lists, as rb web lists them.
    rows: Vec<Value>,
    /// What `/api/names` answers for each side, and `/api/uses`. With none,
    /// no file is read, as for a language rb doesn't know.
    names: Vec<Value>,
    uses: Value,
}

const AT: u64 = 1_765_900_000;

impl Default for Fake {
    fn default() -> Self {
        Fake::new()
    }
}

impl Fake {
    pub fn new() -> Fake {
        let base: BTreeMap<String, String> = [
            ("README.md", "# Sync\n\nKeeps two folders the same.\n"),
            (
                "src/sync.rs",
                "use std::time::Duration;\n\n/// Copies what changed.\npub fn sync(from: &str, to: &str) -> Result<(), String> {\n    let changes = scan(from)?;\n    for change in changes {\n        copy(&change, to)?;\n    }\n    Ok(())\n}\n\nfn scan(dir: &str) -> Result<Vec<String>, String> {\n    Ok(vec![dir.to_string()])\n}\n\nfn copy(path: &str, to: &str) -> Result<(), String> {\n    let _ = (path, to);\n    Ok(())\n}\n",
            ),
            ("src/old.rs", "// Gone in this change.\npub fn old() {}\n"),
            ("src/lib.rs", "pub mod sync;\npub mod old;\n"),
            ("Cargo.toml", "[package]\nname = \"sync\"\nversion = \"0.1.0\"\n"),
        ]
        .into_iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect();
        let mut head = base.clone();
        head.remove("src/old.rs");
        head.insert(
            "src/sync.rs".into(),
            "use std::time::Duration;\n\nuse crate::retry::retry;\n\n/// Copies what changed, trying each copy again when it fails.\npub fn sync(from: &str, to: &str) -> Result<(), String> {\n    let changes = scan(from)?;\n    for change in changes {\n        retry(3, Duration::from_millis(200), || copy(&change, to))?;\n    }\n    Ok(())\n}\n\nfn scan(dir: &str) -> Result<Vec<String>, String> {\n    Ok(vec![dir.to_string()])\n}\n\nfn copy(path: &str, to: &str) -> Result<(), String> {\n    let _ = (path, to);\n    Ok(())\n}\n".into(),
        );
        head.insert(
            "src/retry.rs".into(),
            "use std::time::Duration;\n\n/// Runs `work` up to `times` times, waiting `pause` between tries.\npub fn retry<T, E>(times: u32, pause: Duration, mut work: impl FnMut() -> Result<T, E>) -> Result<T, E> {\n    let mut left = times;\n    loop {\n        match work() {\n            Ok(value) => return Ok(value),\n            Err(e) if left <= 1 => return Err(e),\n            Err(_) => {\n                left -= 1;\n                std::thread::sleep(pause);\n            }\n        }\n    }\n}\n".into(),
        );
        head.insert("src/lib.rs".into(), "pub mod retry;\npub mod sync;\n".into());
        let comments = vec![
            json!({
                "id": 1, "path": "src/sync.rs", "line": 9, "from": 8, "author": "jeff",
                "body": "Should this back off?\n\n- 200 ms feels short for a network drive\n- maybe `Duration::from_secs(1)`",
                "at": AT, "replies": [{
                    "author": "Claude", "at": AT + 120, "meta": session_a(),
                    "body": "It could. I'd make the pause grow each time:\n\n```rust\nlet pause = base * 2u32.pow(tries);\n```",
                }],
            }),
            json!({
                "id": 2, "path": "src/retry.rs", "line": 7, "author": "Claude", "suggested": true, "meta": session_a(),
                "body": "My own change: `times` of 0 still runs `work` once. Should it run zero times instead?",
                "at": AT + 300,
            }),
            json!({
                "id": 3, "path": "src/sync.rs", "line": 14, "author": "jeff",
                "body": "Does `scan` follow symlinks?", "at": AT + 400,
            }),
            json!({
                "id": 4, "path": "src/lib.rs", "line": 1, "author": "jeff", "resolved": true,
                "body": "Keep `retry` private?", "at": AT + 500, "replies": [{
                    "author": "copilot", "at": AT + 640, "resolves": true, "meta": session_b(),
                    "body": "Made `retry` private to the crate; `sync` is its only caller.",
                }],
            }),
        ];
        // An agent's notes on what each hunk does and why.
        let note = |id: u64, path: &str, side: &str, from: u32, line: u32, what: &str, why: &str| {
            json!({
                "id": id, "path": path, "side": side, "from": from, "line": line, "note": true,
                "author": "rb-annotator", "at": AT + 700, "meta": session_a(),
                "body": format!("**What:** {what}\n\n**Why:** {why}"),
            })
        };
        let mut comments = comments;
        comments.extend([
            note(
                5,
                "src/lib.rs",
                "base",
                2,
                2,
                "The crate no longer has the old module.",
                "Nobody calls it. (the description)",
            ),
            note(
                6,
                "src/lib.rs",
                "head",
                1,
                1,
                "The crate has a retry module.",
                "Not recorded.",
            ),
            note(
                7,
                "src/old.rs",
                "base",
                1,
                2,
                "old() is gone, with its file.",
                "Nobody calls it. (the description)",
            ),
            note(
                8,
                "src/sync.rs",
                "base",
                3,
                7,
                "A failed copy no longer ends the sync on its first try.",
                "Not recorded.",
            ),
            note(
                9,
                "src/sync.rs",
                "head",
                3,
                9,
                "Each copy is tried up to three times, 200 ms apart, before the sync gives up.",
                "Copies over a flaky network drive fail now and then. (the description)",
            ),
        ]);
        let context = vec![
            json!({
                "id": 1, "kind": "description", "title": "Retry failed copies", "author": "GitHub",
                "target": "https://github.com/acme/sync/pull/42", "at": AT,
                "body": "Copies over a flaky network drive fail now and then. This tries each copy again, up to three times.\n\n- adds `retry`\n- removes the old module nobody calls",
            }),
            json!({
                "id": 2, "kind": "note", "title": "Why", "author": "Claude", "at": AT + 60,
                "body": "The nightly sync job failed twice last week on one file each time.",
            }),
        ];
        Fake {
            state: Arc::new(Mutex::new(Review {
                head,
                base,
                comments,
                context,
                seen: Vec::new(),
                removed: Vec::new(),
                next: 10,
                calls: Vec::new(),
                names: Vec::new(),
                uses: json!({}),
                rows: rows(),
            })),
        }
    }

    /// Changes the reviews the lists hold, for a test that needs others.
    pub fn edit_rows(&self, edit: impl FnOnce(&mut Vec<Value>)) {
        edit(&mut self.state.lock().unwrap().rows);
    }

    /// Has `/api/names` answer with this, for the files as they are and at
    /// the base, and `/api/uses` with that.
    pub fn read_names(&self, head: Value, base: Value, uses: Value) {
        let mut review = self.state.lock().unwrap();
        review.names = vec![head, base];
        review.uses = uses;
    }

    /// The review's files as they are now, or at the base.
    pub fn files(&self, base: bool) -> Vec<(String, String)> {
        let review = self.state.lock().unwrap();
        let files = if base { &review.base } else { &review.head };
        files.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    pub fn calls(&self) -> Vec<String> {
        self.state.lock().unwrap().calls.clone()
    }

    fn answer(&self, method: &str, path: &str, body: &[u8]) -> Response {
        let mut review = self.state.lock().unwrap();
        review.calls.push(format!("{method} {path}"));
        let (route, query) = path.split_once('?').unwrap_or((path, ""));
        let param = |name: &str| {
            query
                .split('&')
                .filter_map(|p| p.split_once('='))
                .find(|(k, _)| *k == name)
                .map(|(_, v)| decode(v))
        };
        let ok = |value: Value| Response {
            status: 200,
            body: value.to_string().into_bytes(),
        };
        let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        match (method, route) {
            ("GET", "/api/reviews") => {
                let untouched = |c: &&Value| c["note"] == true && c["replies"].as_array().is_none_or(|r| r.is_empty());
                let open = review
                    .comments
                    .iter()
                    .filter(|c| c["resolved"] != true && !untouched(c))
                    .count();
                let new = review.comments.iter().filter(|c| fresh(c)).count();
                let unposted = review
                    .comments
                    .iter()
                    .filter(|c| {
                        c["resolved"] != true && c["suggested"] != true && c["note"] != true && c["posted"].is_null()
                    })
                    .count();
                let reviews: Vec<Value> = review
                    .rows
                    .iter()
                    .filter(|r| !review.removed.iter().any(|n| r["name"] == *n))
                    .map(|r| {
                        let mut r = r.clone();
                        if r["name"] == "sync-42" || r["name"] == "sync-41" {
                            r["comments"] = json!(open);
                            r["new"] = json!(new);
                        }
                        if r["name"] == "sync-41" && r["kind"] == "external" {
                            r["pending"] = json!(unposted);
                        }
                        r
                    })
                    .collect();
                ok(json!({ "host": "devbox", "version": "0.3.12", "reviews": reviews }))
            }
            ("GET", "/api/review")
                if matches!(param("r").as_deref(), Some("sync-42" | "sync-41"))
                    && !review.removed.contains(&param("r").unwrap_or_default()) =>
            {
                let mut tree: Vec<String> = review.head.keys().cloned().collect();
                tree.push("src/old.rs".into());
                tree.sort();
                let status = |path: &str| match (review.base.get(path), review.head.get(path)) {
                    (None, Some(_)) => Some("added"),
                    (Some(_), None) => Some("deleted"),
                    (Some(a), Some(b)) if a != b => Some("modified"),
                    _ => None,
                };
                let files: Vec<Value> = tree
                    .iter()
                    .filter_map(|p| {
                        let s = status(p)?;
                        let (added, removed) = counts(
                            review.base.get(p).map_or("", |t| t.as_str()),
                            review.head.get(p).map_or("", |t| t.as_str()),
                        );
                        Some(json!({
                            "path": p, "status": s, "seen": review.seen.contains(p),
                            "added": added, "removed": removed,
                            "hash": format!("{}", review.head.get(p).map_or(0, |t| t.len())),
                        }))
                    })
                    .collect();
                ok(json!({
                    "review": { "name": "sync-42", "path": "/home/jeff/rb/sync-42", "repo": "acme/sync",
                                "pr": 42, "title": "Retry failed copies", "branch": "retry", "base": "retry-config",
                                "number": 7, "link": "http://localhost:7420/pull/7", "opened_by": "Claude",
                                "opened_at": AT, "opened_meta": session_a(), "sessions": 2 },
                    "commits": [
                        { "sha": "4f1c2e9a7b3d5e8f0a1b2c3d4e5f60718293a4b5", "author": "Claude", "at": AT + 30,
                          "subject": "Add a retry helper", "meta": session_a() },
                        { "sha": "9b8a7c6d5e4f30211f2e3d4c5b6a798867564534", "author": "Claude", "at": AT + 90,
                          "subject": "Retry each copy in sync", "meta": session_a() },
                        { "sha": "c0ffee1234567890abcdef1234567890abcdef12", "author": "Claude", "at": AT + 150,
                          "subject": "Remove the old module", "meta": session_b() },
                    ],
                    "sessions": [
                        { "id": SESSION_A, "short": "a1f4c9d2-…e41", "agent": "Claude", "meta": session_a(),
                          "first_seen": AT, "last_seen": AT + 300, "opened": true,
                          "commits": ["4f1c2e9a7b3d5e8f0a1b2c3d4e5f60718293a4b5", "9b8a7c6d5e4f30211f2e3d4c5b6a798867564534"],
                          "comments": 1, "replies": 1, "resolved": 0 },
                        { "id": SESSION_B, "short": "copilot-7…a90", "agent": "copilot", "meta": session_b(),
                          "first_seen": AT + 150, "last_seen": AT + 640, "opened": false,
                          "commits": ["c0ffee1234567890abcdef1234567890abcdef12"],
                          "comments": 0, "replies": 1, "resolved": 1 },
                    ],
                    "files": files, "tree": tree, "context": review.context,
                    "comments": review.comments.iter().map(|c| {
                        let mut c = c.clone();
                        c["new"] = json!(fresh(&c));
                        c
                    }).collect::<Vec<_>>(),
                }))
            }
            ("GET", "/api/review") => Response {
                status: 404,
                body: json!({ "error": "No such review." }).to_string().into_bytes(),
            },
            ("GET", "/api/file") => {
                let path = param("p").unwrap_or_default();
                let side = if param("side").as_deref() == Some("base") {
                    &review.base
                } else {
                    &review.head
                };
                match side.get(&path).or_else(|| review.base.get(&path)) {
                    Some(text) => Response {
                        status: 200,
                        body: text.clone().into_bytes(),
                    },
                    None => Response {
                        status: 404,
                        body: json!({ "error": format!("{path} isn't there.") })
                            .to_string()
                            .into_bytes(),
                    },
                }
            }
            ("GET", "/api/symbols") => {
                // At the base, the files as they were.
                let mut found = if param("side").as_deref() == Some("base") {
                    symbols(&review.base)
                } else {
                    symbols(&review.head)
                };
                // uh off unless asked for, as rb web starts: the same
                // definitions, from a scan, none resolved.
                if param("uh").as_deref() != Some("1") {
                    found["source"] = json!("scan");
                    found["uh"] = json!(false);
                    found["refs"] = json!([]);
                }
                ok(found)
            }
            ("GET", "/api/names") => ok(review
                .names
                .get(usize::from(param("side").as_deref() == Some("base")))
                .cloned()
                .unwrap_or_else(|| json!({}))),
            ("GET", "/api/uses") => ok(review.uses.clone()),
            ("GET", "/api/calls") => ok(calls(&review, param("p").as_deref())),
            ("GET", "/api/prompt") => ok(json!({ "prompt": "Answer each review comment.", "count": 1 })),
            ("POST", "/api/comment") => {
                let id = review.next;
                review.next += 1;
                review.comments.push(json!({
                    "id": id, "path": body["path"], "line": body["line"], "from": body["from"],
                    "author": "jeff", "body": body["body"], "at": AT + 600,
                }));
                ok(json!({ "id": id }))
            }
            ("POST", "/api/reply") => {
                let id = body["id"].as_u64().unwrap_or(0);
                for c in review.comments.iter_mut().filter(|c| c["id"] == id) {
                    let mut replies = c["replies"].as_array().cloned().unwrap_or_default();
                    replies.push(json!({ "author": "jeff", "body": body["body"], "at": AT + 700 }));
                    c["replies"] = Value::Array(replies);
                }
                ok(json!({ "id": id }))
            }
            ("POST", "/api/resolve") => {
                let id = body["id"].as_u64().unwrap_or(0);
                for c in review.comments.iter_mut().filter(|c| c["id"] == id) {
                    c["resolved"] = body["resolved"].clone();
                }
                ok(json!({ "id": id }))
            }
            ("POST", "/api/verdict") => {
                let id = body["id"].as_u64().unwrap_or(0);
                for c in review.comments.iter_mut().filter(|c| c["id"] == id) {
                    c["verdict"] = body["verdict"].clone();
                    c["acked"] = json!(messages(c));
                    c["resolved"] = json!(body["verdict"] == "dismissed");
                }
                ok(json!({ "id": id }))
            }
            ("POST", "/api/ack") => {
                let id = body["id"].as_u64().unwrap_or(0);
                for c in review.comments.iter_mut().filter(|c| c["id"] == id) {
                    c["acked"] = if body["undo"] == true {
                        Value::Null
                    } else {
                        json!(messages(c))
                    };
                }
                ok(json!({ "id": id }))
            }
            ("POST", "/api/remove") => {
                let name = body["review"].as_str().unwrap_or_default().to_string();
                review.removed.push(name.clone());
                ok(json!({ "removed": name }))
            }
            ("POST", "/api/tag") => {
                let name = body["review"].clone();
                let words = |key: &str| -> Vec<String> {
                    body[key]
                        .as_array()
                        .map(|a| a.iter().filter_map(|w| w.as_str().map(String::from)).collect())
                        .unwrap_or_default()
                };
                let (add, remove) = (words("add"), words("remove"));
                for r in review.rows.iter_mut().filter(|r| r["name"] == name) {
                    let mut tags = r["tags"].as_array().cloned().unwrap_or_default();
                    for word in &remove {
                        let (k, v) = word.split_once(':').unwrap_or((word, ""));
                        tags.retain(|t| {
                            !(t["key"].as_str().unwrap_or("").eq_ignore_ascii_case(k)
                                && (v.is_empty() || t["value"].as_str().unwrap_or("").eq_ignore_ascii_case(v)))
                        });
                    }
                    for word in &add {
                        let Some((k, v)) = word.split_once(':') else { continue };
                        let same = |t: &Value| {
                            t["key"].as_str().unwrap_or("").eq_ignore_ascii_case(k)
                                && t["value"].as_str().unwrap_or("").eq_ignore_ascii_case(v)
                        };
                        if !tags.iter().any(same) {
                            tags.push(json!({ "key": k.to_lowercase(), "value": v, "by": "jeff", "at": AT + 900 }));
                        }
                    }
                    r["tags"] = Value::Array(tags);
                }
                ok(json!({ "review": name }))
            }
            ("POST", "/api/kind") => {
                let name = body["review"].clone();
                for r in review.rows.iter_mut().filter(|r| r["name"] == name) {
                    r["kind"] = body["kind"].clone();
                }
                ok(json!({ "review": name }))
            }
            ("POST", "/api/archive") => {
                let name = body["review"].clone();
                for r in review.rows.iter_mut().filter(|r| r["name"] == name) {
                    r["status"] = json!(if body["undo"] == true { "open" } else { "archived" });
                }
                ok(json!({ "review": name }))
            }
            ("POST", "/api/close") => {
                let name = body["review"].clone();
                let reopen = body["reopen"] == true;
                let mut said = String::new();
                for r in review.rows.iter_mut().filter(|r| r["name"] == name) {
                    r["status"] = json!(if reopen { "open" } else { "closed" });
                    said = match (r["repo"].as_str(), r["pr"].as_u64()) {
                        (Some(repo), Some(pr)) if reopen => format!("Reopened {repo}#{pr} on GitHub."),
                        (Some(repo), Some(pr)) => format!("Closed {repo}#{pr} on GitHub."),
                        _ if reopen => "Reopened.".into(),
                        _ => "Closed.".into(),
                    };
                }
                ok(json!({ "said": said }))
            }
            ("POST", "/api/post") => {
                let mut n = 0;
                for c in review.comments.iter_mut().filter(|c| {
                    c["resolved"] != true
                        && c["suggested"] != true
                        && (c["note"] != true || body["notes"] == true)
                        && c["posted"].is_null()
                }) {
                    c["posted"] = json!(AT + 1000);
                    n += 1;
                }
                let name = body["review"].clone();
                let row = review
                    .rows
                    .iter()
                    .find(|r| r["name"] == name)
                    .cloned()
                    .unwrap_or(Value::Null);
                ok(json!({ "comments": n, "repo": row["repo"], "pr": row["pr"], "event": body["event"] }))
            }
            ("POST", "/api/stack") => ok(json!({
                "said": if body["action"] == "merge" {
                    "Merged the stack into main."
                } else {
                    "Rebased the stack and pushed it."
                }
            })),
            ("POST", "/api/new") => {
                let number = review
                    .rows
                    .iter()
                    .filter_map(|r| r["number"].as_u64())
                    .max()
                    .unwrap_or(0)
                    + 1;
                let target = body["target"].as_str().unwrap_or_default().to_string();
                let name = format!("new-{number}");
                review.rows.push(json!({
                    "name": name, "path": format!("/home/jeff/rb/{name}"), "number": number,
                    "kind": body["kind"], "status": "open", "opened_by": "jeff", "opened_at": AT + 1200,
                    "title": target, "base": "main", "slug": "local/new",
                }));
                ok(json!({ "number": number, "name": name }))
            }
            ("GET", "/api/comments") => {
                let query = param("q").unwrap_or_default();
                let order = param("order").unwrap_or_default();
                ok(comments_page(&review, &query, &order))
            }
            ("GET", "/api/hunk") => {
                let id: u64 = param("id").and_then(|v| v.parse().ok()).unwrap_or(0);
                let n = |k: &str| param(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                match conversations_of(&review, param("r").as_deref().unwrap_or(""))
                    .into_iter()
                    .find(|c| c["id"] == id)
                {
                    Some(c) => ok(hunk(&review, &c, n("above"), n("below"))),
                    None => Response {
                        status: 404,
                        body: json!({ "error": "No such comment." }).to_string().into_bytes(),
                    },
                }
            }
            ("GET", "/api/self-review") => ok(json!({ "prompt": "Review your own change." })),
            ("POST", "/api/clear") => {
                let paths: Vec<String> = body["paths"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|p| p.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                review.seen.extend(paths);
                ok(json!({ "cleared": 1 }))
            }
            ("POST", "/api/context") => {
                let id = review.next;
                review.next += 1;
                review.context.push(json!({
                    "id": id, "kind": body["kind"], "title": body["title"], "target": body["target"],
                    "body": body["body"], "author": "jeff", "at": AT + 800,
                }));
                ok(json!({ "id": id }))
            }
            ("POST", "/api/context/remove") => {
                let id = body["id"].as_u64().unwrap_or(0);
                review.context.retain(|c| c["id"] != id);
                ok(json!({ "id": id }))
            }
            _ => Response {
                status: 404,
                body: json!({ "error": "rb web has no such call." }).to_string().into_bytes(),
            },
        }
    }
}

impl Transport for Fake {
    fn get(&self, path: String) -> Reply<Response> {
        let response = self.answer("GET", &path, &[]);
        Box::pin(async move { Ok(response) })
    }

    fn post(&self, path: String, body: Vec<u8>, _content_type: &'static str) -> Reply<Response> {
        let response = self.answer("POST", &path, &body);
        Box::pin(async move { Ok(response) })
    }
}

/// A review's conversations in the comments view: sync-42's are the ones
/// the page writes to; the others are fixed.
fn conversations_of(review: &Review, name: &str) -> Vec<Value> {
    match name {
        "sync-42" => review.comments.clone(),
        "sync-41" => vec![
            json!({ "id": 21, "path": "src/sync.rs", "line": 14, "author": "jeff", "at": AT - 3600,
                    "body": "Does `scan` follow symlinks into another drive? That could copy a whole disk." }),
            json!({ "id": 22, "path": "src/retry.rs", "line": 11, "author": "Claude", "at": AT - 3000,
                    "meta": session_a(),
                    "body": "`left -= 1` before the sleep means the last try never waits. Fine, but worth a note." }),
        ],
        "partner-export" => vec![json!({ "id": 31, "path": "src/lib.rs", "line": 2, "author": "jeff",
                    "at": AT - 7200, "body": "Keep this module private to the crate?", "posted": AT - 7000 })],
        _ => Vec::new(),
    }
}

/// What rb web's `/api/comments` answers, worked out over the fake's
/// reviews with rb's own filter and order.
fn comments_page(review: &Review, query: &str, order: &str) -> Value {
    let filter = rb_query::Conversations::parse(query);
    let both =
        |resolved: bool| rb_query::Conversations::parse(&rb_query::Conversations::with_resolved(query, Some(resolved)));
    let (open, done) = (both(false), both(true));
    let mut counts = (0, 0, 0);
    let mut groups: Vec<(u64, Value)> = Vec::new();
    for row in &review.rows {
        let parsed: crate::api::ReviewRow = serde_json::from_value(row.clone()).unwrap_or_default();
        if review.removed.contains(&parsed.name) || !filter.reviews.matches(&parsed.item()) {
            continue;
        }
        let mut shown = Vec::new();
        for c in conversations_of(review, &parsed.name) {
            let external = parsed.external() && !parsed.local;
            let resolved = c["resolved"] == true;
            let suggested = c["suggested"] == true;
            let posted = !c["posted"].is_null();
            let pending = external && !posted && !resolved && !suggested;
            let mut people = vec![c["author"].as_str().unwrap_or_default()];
            for r in c["replies"].as_array().into_iter().flatten() {
                people.push(r["author"].as_str().unwrap_or_default());
            }
            let note = rb_query::Note {
                path: c["path"].as_str().unwrap_or_default(),
                people,
                resolved,
                posted,
                pending,
                self_review: suggested,
                ..rb_query::Note::default()
            };
            if open.matches(&note) {
                counts.0 += 1;
                if pending {
                    counts.1 += 1;
                }
            }
            if done.matches(&note) {
                counts.2 += 1;
            }
            if filter.matches(&note) {
                let mut c = c.clone();
                c["pending"] = json!(pending);
                c["new"] = json!(fresh(&c));
                c["hunk"] = hunk(review, &c, 0, 0);
                shown.push(c);
            }
        }
        if shown.is_empty() {
            continue;
        }
        let mut about = row.clone();
        about["conversations"] = Value::Array(shown);
        groups.push((parsed.number, about));
    }
    let numbers: Vec<u64> = groups.iter().map(|(n, _)| *n).collect();
    let (wanted, unread) = rb_query::parse_order(order);
    let arranged = rb_query::arrange(&numbers, &wanted);
    let mut slots: Vec<Option<Value>> = groups.into_iter().map(|(_, g)| Some(g)).collect();
    let reviews: Vec<Value> = arranged.order.iter().filter_map(|i| slots[*i].take()).collect();
    json!({
        "query": query,
        "reviews": reviews,
        "counts": { "unresolved": counts.0, "pending": counts.1, "resolved": counts.2 },
        "order": { "asked": !order.trim().is_empty(), "placed": arranged.placed,
                   "skipped": arranged.skipped, "unread": unread },
    })
}

/// A conversation's hunk from the fake's files, as rb web makes it: the
/// change around its line with three lines either side, and more when
/// asked.
fn hunk(review: &Review, c: &Value, above: u32, below: u32) -> Value {
    let path = c["path"].as_str().unwrap_or_default();
    let line = c["line"].as_u64().unwrap_or(1) as u32;
    let base = review.base.get(path).cloned().unwrap_or_default();
    let head = review.head.get(path).cloned().unwrap_or_default();
    let diff = similar::TextDiff::from_lines(&base, &head);
    let (head_len, base_len) = (head.lines().count() as u32, base.lines().count() as u32);
    for group in diff.grouped_ops((3 + above.max(below)) as usize) {
        let mut lines: Vec<(char, Option<u32>, Option<u32>, String)> = Vec::new();
        for op in &group {
            for change in diff.iter_changes(op) {
                let kind = match change.tag() {
                    similar::ChangeTag::Insert => '+',
                    similar::ChangeTag::Delete => '-',
                    similar::ChangeTag::Equal => ' ',
                };
                lines.push((
                    kind,
                    change.old_index().map(|i| i as u32 + 1),
                    change.new_index().map(|i| i as u32 + 1),
                    change.value().trim_end_matches('\n').to_string(),
                ));
            }
        }
        if !lines.iter().any(|l| l.2 == Some(line)) {
            continue;
        }
        let first = lines.iter().position(|l| l.0 != ' ').unwrap_or(0);
        let last = lines.iter().rposition(|l| l.0 != ' ').unwrap_or(0);
        let from = first.saturating_sub((3 + above) as usize);
        let to = (last + 1 + (3 + below) as usize).min(lines.len());
        let lines = &lines[from..to];
        let top_new = lines.iter().find_map(|l| l.2).unwrap_or(1);
        let top_old = lines.iter().find_map(|l| l.1).unwrap_or(1);
        let end_new = lines.iter().rev().find_map(|l| l.2).unwrap_or(top_new);
        let end_old = lines.iter().rev().find_map(|l| l.1).unwrap_or(top_old);
        let olds = lines.iter().filter(|l| l.1.is_some()).count();
        let news = lines.iter().filter(|l| l.2.is_some()).count();
        return json!({
            "header": format!("@@ -{top_old},{olds} +{top_new},{news} @@"),
            "lines": lines.iter().map(|l| json!({ "kind": l.0.to_string(), "old": l.1, "new": l.2, "text": l.3 })).collect::<Vec<_>>(),
            "above": (top_new - 1).min(top_old.saturating_sub(1)),
            "below": head_len.saturating_sub(end_new).min(base_len.saturating_sub(end_old)),
            "in_diff": true,
        });
    }
    let text: Vec<&str> = head.lines().collect();
    let start = line.saturating_sub(3 + above).max(1);
    let end = (line + 3 + below).min(text.len() as u32);
    json!({
        "header": format!("Lines {start} to {end}"),
        "lines": (start..=end).filter_map(|n| Some(json!({ "kind": " ", "old": null, "new": n,
                    "text": text.get(n as usize - 1)? }))).collect::<Vec<_>>(),
        "above": start - 1,
        "below": (text.len() as u32).saturating_sub(end),
        "in_diff": false,
    })
}

/// Every review the fake rb web lists: two stacked self reviews, external
/// ones from GitHub and from a folder, and a closed and an archived one.
fn rows() -> Vec<Value> {
    let stack = |position: u64| {
        json!({ "trunk": "main", "position": position, "size": 2, "github": true, "layers": [
            { "position": 1, "pr": 40, "title": "Retry settings", "branch": "retry-config", "state": "OPEN",
              "decision": "APPROVED", "review": 5, "url": "https://github.com/acme/sync/pull/40" },
            { "position": 2, "pr": 42, "title": "Retry failed copies", "branch": "retry", "state": "OPEN",
              "review": 7, "url": "https://github.com/acme/sync/pull/42" },
        ]})
    };
    vec![
        json!({ "name": "sync-42", "path": "/home/jeff/rb/sync-42", "repo": "acme/sync", "pr": 42,
          "number": 7, "link": "http://localhost:7420/acme/sync/pull/7", "opened_by": "Claude", "opened_at": AT,
          "opened_meta": session_a(), "sessions": 2, "kind": "self", "slug": "acme/sync", "status": "open",
          "title": "Retry failed copies", "branch": "retry", "base": "retry-config", "open": 4,
          "tags": [
              { "key": "jira", "value": "SYNC-412", "by": "jeff", "at": AT },
              { "key": "kb", "value": "Retries", "by": "Claude", "at": AT + 60, "meta": session_a() },
          ],
          "stack": stack(2) }),
        json!({ "name": "sync-40", "path": "/home/jeff/rb/sync-40", "repo": "acme/sync", "pr": 40,
          "number": 5, "link": "http://localhost:7420/acme/sync/pull/5", "opened_by": "Claude", "opened_at": AT - 3600,
          "kind": "self", "slug": "acme/sync", "status": "open",
          "title": "Retry settings", "branch": "retry-config", "base": "main", "open": 0, "comments": 0,
          "tags": [{ "key": "jira", "value": "SYNC-412", "by": "jeff", "at": AT }],
          "stack": stack(1) }),
        json!({ "name": "sync-41", "path": "/home/jeff/rb/sync-41", "repo": "acme/sync", "pr": 41,
          "number": 6, "link": "http://localhost:7420/acme/sync/pull/6", "opened_by": "Ada", "opened_at": AT - 2 * 86_400,
          "kind": "external", "slug": "acme/sync", "status": "open",
          "title": "Faster scans", "branch": "scan", "base": "main", "open": 0, "comments": 0,
          "tags": [
              { "key": "jira", "value": "SYNC-418", "by": "jeff", "at": AT },
              { "key": "team", "value": "platform", "by": "Claude", "at": AT, "meta": session_a() },
          ] }),
        json!({ "name": "partner-export", "path": "/home/jeff/src/partner-export", "local": true,
          "number": 8, "link": "http://localhost:7420/local/partner-export/pull/8", "opened_by": "Claude",
          "opened_at": AT - 86_400, "kind": "external", "slug": "local/partner-export", "status": "open",
          "title": "Partner export script", "branch": "export", "base": "main", "comments": 1, "pending": 1,
          "tags": [{ "key": "jira", "value": "SYNC-420", "by": "jeff", "at": AT }] }),
        json!({ "name": "sync-39", "path": "/home/jeff/rb/sync-39", "repo": "acme/sync", "pr": 39,
          "number": 4, "opened_by": "Claude", "opened_at": AT - 5 * 86_400, "kind": "self", "slug": "acme/sync",
          "status": "closed", "title": "Sync the lint rules with CI", "branch": "lint", "base": "main" }),
        json!({ "name": "api-118", "path": "/home/jeff/rb/api-118", "repo": "acme/api", "pr": 118,
          "number": 3, "opened_by": "Ada", "opened_at": AT - 9 * 86_400, "kind": "external", "slug": "acme/api",
          "status": "archived", "title": "Rate limits for the public API", "branch": "rate-limiter", "base": "main" }),
    ]
}

const SESSION_A: &str = "a1f4c9d2-7e3b-4c8a-9f21-5d6e0b7c3e41";
const SESSION_B: &str = "copilot-7d2e91b0a90";

/// The tags of the Claude Code session that opened the review.
fn session_a() -> Value {
    json!({ "session": SESSION_A, "tool": "Claude Code", "model": "claude-opus",
            "cwd": "/home/jeff/src/sync", "branch": "retry",
            "resume": format!("claude --resume {SESSION_A}") })
}

/// The tags of a Copilot session on a remote machine.
fn session_b() -> Value {
    json!({ "session": SESSION_B, "tool": "GitHub Copilot", "cwd": "/srv/build/sync", "branch": "retry" })
}

/// The comment and its replies.
fn messages(c: &Value) -> u64 {
    1 + c["replies"].as_array().map_or(0, |r| r.len() as u64)
}

/// As rb decides it: open, someone other than jeff said the last word, and
/// jeff hasn't acked it since.
fn fresh(c: &Value) -> bool {
    // A hunk note nobody answered needs nobody, as in rb.
    let answered = c["replies"]
        .as_array()
        .is_some_and(|r| r.iter().any(|r| r["author"] != c["author"]));
    if c["note"] == true && !answered {
        return false;
    }
    let last = c["replies"]
        .as_array()
        .and_then(|r| r.last())
        .map_or(&c["author"], |r| &r["author"]);
    c["resolved"] != true && last != "jeff" && c["acked"].as_u64().is_none_or(|n| n < messages(c))
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(b) = text.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A shell in memory: it echoes what's typed, answers a few commands as a
/// shell in the review's folder would, and keeps what it was sent.
#[derive(Clone, Default)]
pub struct FakeShell {
    pub sent: Arc<Mutex<Vec<crate::terminal::ToShell>>>,
}

const PROMPT: &str = "\x1b[32mjeff@devbox\x1b[0m:\x1b[34m~/rb/sync-42\x1b[0m$ ";

impl crate::terminal::Shell for FakeShell {
    fn open(&self, _review: &str, _cols: u16, _rows: u16) -> crate::terminal::Connection {
        use crate::terminal::{FromShell, ToShell};
        let (to, mut inbox) = tokio::sync::mpsc::unbounded_channel::<ToShell>();
        let (out, from) = tokio::sync::mpsc::unbounded_channel();
        let _ = out.send(FromShell::Bytes(PROMPT.as_bytes().to_vec()));
        let sent = self.sent.clone();
        std::thread::spawn(move || {
            let mut line = String::new();
            while let Some(message) = inbox.blocking_recv() {
                sent.lock().unwrap().push(message.clone());
                let ToShell::Bytes(bytes) = message else { continue };
                for b in bytes {
                    match b {
                        b'\r' => {
                            let answer = match line.trim() {
                                "git status --short" => {
                                    " M src/lib.rs\r\n M src/sync.rs\r\nA  src/retry.rs\r\nD  src/old.rs\r\n"
                                }
                                "exit" => {
                                    let _ = out.send(FromShell::Ended(None));
                                    return;
                                }
                                "" => "",
                                _ => "\x1b[31mcommand not found\x1b[0m\r\n",
                            };
                            let _ = out.send(FromShell::Bytes(format!("\r\n{answer}{PROMPT}").into_bytes()));
                            line.clear();
                        }
                        0x7f => {
                            if line.pop().is_some() {
                                let _ = out.send(FromShell::Bytes(b"\x08 \x08".to_vec()));
                            }
                        }
                        b => {
                            line.push(b as char);
                            let _ = out.send(FromShell::Bytes(vec![b]));
                        }
                    }
                }
            }
        });
        crate::terminal::Connection { to, from }
    }
}

/// Lines added and removed between two texts, as git counts them.
fn counts(base: &str, head: &str) -> (u64, u64) {
    let diff = similar::TextDiff::from_lines(base, head);
    diff.iter_all_changes().fold((0, 0), |(a, r), c| match c.tag() {
        similar::ChangeTag::Insert => (a + 1, r),
        similar::ChangeTag::Delete => (a, r + 1),
        similar::ChangeTag::Equal => (a, r),
    })
}

/// What uh would say of the fixture's files: each `fn`, and the calls of
/// each resolved to it.
fn symbols(files: &BTreeMap<String, String>) -> Value {
    let mut symbols: Vec<(String, String, u32, u32)> = Vec::new();
    for (path, text) in files.iter().filter(|(p, _)| p.ends_with(".rs")) {
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let Some(rest) = line
                .trim_start()
                .strip_prefix("pub fn ")
                .or(line.trim_start().strip_prefix("fn "))
            else {
                continue;
            };
            let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            // Ends at the first line after it that closes at the left edge.
            let end = lines[i..].iter().position(|l| *l == "}").map_or(i + 1, |e| i + e + 1);
            symbols.push((name, path.clone(), i as u32 + 1, end as u32));
        }
    }
    // Each call of a known name, resolved to its definition.
    let mut refs = Vec::new();
    for (path, text) in files.iter().filter(|(p, _)| p.ends_with(".rs")) {
        for (i, line) in text.lines().enumerate() {
            for (to, (name, file, start, _)) in symbols.iter().enumerate() {
                let at = i as u32 + 1;
                if line.contains(&format!("{name}(")) && !(file == path && *start == at) {
                    refs.push(json!({ "file": path, "line": at, "name": name, "to": [to] }));
                }
            }
        }
    }
    json!({
        "source": "uh",
        "uh": true,
        "symbols": symbols.iter().map(|(name, file, line, end)| json!({
            "name": name, "qualified": format!("{}::{name}", file.trim_end_matches(".rs").replace('/', "::")),
            "kind": "function", "file": file, "line": line, "end": end,
        })).collect::<Vec<_>>(),
        "refs": refs,
    })
}

/// What rb web would say calls what in the fixture's files, from the same
/// definitions as [`symbols`].
fn calls(review: &Review, path: Option<&str>) -> Value {
    let read = |files: &BTreeMap<String, String>| {
        let found = symbols(files);
        let list = |key: &str| found[key].as_array().cloned().unwrap_or_default();
        (list("symbols"), list("refs"))
    };
    let ((head, refs), (base, _)) = (read(&review.head), read(&review.base));
    let lines = |s: &Value| {
        let at = |key: &str| s[key].as_u64().unwrap_or(1);
        at("line")..=at("end")
    };
    let body = |files: &BTreeMap<String, String>, s: &Value| -> Vec<String> {
        let text = files.get(s["file"].as_str().unwrap_or_default());
        let kept = lines(s);
        text.into_iter()
            .flat_map(|t| t.lines().zip(1..))
            .filter(|(_, n)| kept.contains(n))
            .map(|(l, _)| l.to_string())
            .collect()
    };
    let same = |a: &Value, b: &Value| a["file"] == b["file"] && a["name"] == b["name"];
    let node = |s: &Value, edit: Value, calls: Vec<u64>| {
        json!({
            "name": s["name"], "kind": "function", "file": s["file"], "line": s["line"], "end": s["end"],
            "edit": edit, "calls": calls,
        })
    };
    let mut all: Vec<Value> = Vec::new();
    for s in &head {
        let edit = match base.iter().find(|b| same(b, s)) {
            None => json!("added"),
            Some(b) if body(&review.base, b) != body(&review.head, s) => json!("changed"),
            Some(_) => Value::Null,
        };
        let to = refs
            .iter()
            .filter(|r| r["file"] == s["file"] && r["line"].as_u64().is_some_and(|l| lines(s).contains(&l)))
            .filter_map(|r| r["to"][0].as_u64())
            .collect();
        all.push(node(s, edit, to));
    }
    for b in base.iter().filter(|b| !head.iter().any(|s| same(b, s))) {
        all.push(node(b, json!("removed"), Vec::new()));
    }
    let touched: Vec<bool> = all.iter().map(|n| !n["edit"].is_null()).collect();
    let homes: Vec<String> = all
        .iter()
        .map(|n| n["file"].as_str().unwrap_or_default().to_string())
        .collect();
    // One file's calls stay in it; across files, the ones the review left
    // alone go apart.
    for n in &mut all {
        let to: Vec<u64> = n["calls"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .filter(|&i| path.is_none_or(|p| homes[i as usize] == p))
            .collect();
        let (near, far): (Vec<u64>, Vec<u64>) = to.into_iter().partition(|&i| path.is_some() || touched[i as usize]);
        n["calls"] = json!(near);
        n["unchanged"] = json!(far);
    }
    let paths: std::collections::BTreeSet<&String> =
        homes.iter().filter(|h| path.is_none_or(|p| p == h.as_str())).collect();
    let files: Vec<Value> = paths
        .into_iter()
        .filter_map(|file| {
            let mine: Vec<usize> = (0..all.len()).filter(|&i| homes[i] == *file).collect();
            let called = |i: usize| {
                mine.iter()
                    .any(|&m| all[m]["calls"].as_array().is_some_and(|c| c.contains(&json!(i))))
            };
            let count = mine.iter().filter(|&&i| touched[i]).count();
            let items: Vec<usize> = mine
                .iter()
                .copied()
                .filter(|&i| (path.is_some() || touched[i]) && !called(i))
                .collect();
            (path.is_some() || count > 0).then(|| json!({ "path": file, "items": items, "tests": [], "count": count }))
        })
        .collect();
    json!({ "files": files, "nodes": all })
}
