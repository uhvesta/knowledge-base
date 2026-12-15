//! The web API end to end: auth, reads, writes, errors, live updates and
//! the web app's files.

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use kb_core::{Actor, Vault};
use kb_server::{Options, WebAssets, app};
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "test-token-0123456789";

struct Server {
    _dir: tempfile::TempDir,
    router: Router,
}

fn server_with(web: WebAssets) -> Server {
    let dir = tempfile::tempdir().unwrap();
    Vault::init(dir.path(), Actor::Cli { machine: "test".into() }).unwrap();
    let router = app(&Options {
        vault: dir.path().into(),
        addr: "127.0.0.1:0".parse().unwrap(),
        token: TOKEN.into(),
        user: "jeff".into(),
        web,
        cli: None,
    })
    .unwrap();
    Server { _dir: dir, router }
}

fn server() -> Server {
    server_with(WebAssets::Dir(std::path::PathBuf::from("/nonexistent")))
}

impl Server {
    async fn send(&self, request: Request<Body>) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let body = response.into_body().collect().await.unwrap().to_bytes().to_vec();
        (status, headers, body)
    }

    async fn get(&self, uri: &str) -> (StatusCode, Value) {
        let request = Request::get(uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty());
        let (status, _, body) = self.send(request.unwrap()).await;
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    async fn op(&self, op: Value) -> (StatusCode, Value) {
        let request = Request::post("/api/op")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(op.to_string()));
        let (status, _, body) = self.send(request.unwrap()).await;
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }
}

fn titles(notes: &Value) -> Vec<&str> {
    notes
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["title"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn api_needs_the_token() {
    let s = server();
    let (status, _, body) = s.send(Request::get("/api/info").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["error"]["code"], "unauthorized");

    let wrong = Request::get("/api/info")
        .header(header::AUTHORIZATION, "Bearer nope")
        .body(Body::empty());
    assert_eq!(s.send(wrong.unwrap()).await.0, StatusCode::UNAUTHORIZED);

    let (status, info) = s.get("/api/info").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(info["actor"], "human:jeff");
}

#[tokio::test]
async fn the_link_swaps_the_token_for_a_cookie() {
    let s = server();
    let (status, headers, _) = s.send(Request::get("/?token=wrong").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(headers.get(header::SET_COOKIE).is_none());

    let (status, headers, _) = s
        .send(Request::get(format!("/?token={TOKEN}")).body(Body::empty()).unwrap())
        .await;
    assert!(status.is_redirection());
    assert_eq!(headers[header::LOCATION], "/");
    let cookie = headers[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));

    let pair = cookie.split(';').next().unwrap();
    let request = Request::get("/api/notes").header(header::COOKIE, format!("theme=dark; {pair}"));
    assert_eq!(s.send(request.body(Body::empty()).unwrap()).await.0, StatusCode::OK);
}

#[tokio::test]
async fn writes_show_up_in_lists_search_and_the_note_view() {
    let s = server();
    let (status, created) = s
        .op(
            json!({ "op": "create", "title": "Sync engine design", "status": "active", "tags": ["sync"],
                    "body": "Three-way merge of markdown files." }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert!(created["commit"].is_string());
    s.op(json!({ "op": "create", "title": "Conflict resolution spike" }))
        .await;
    let (status, _) = s
        .op(json!({ "op": "link", "from": "Sync engine design", "to": "Conflict resolution spike", "label": "blocked by" }))
        .await;
    assert_eq!(status, StatusCode::OK);
    s.op(json!({ "op": "move", "note": "Conflict resolution spike", "parent": "Sync engine design" }))
        .await;

    let (_, notes) = s.get("/api/notes").await;
    assert_eq!(titles(&notes), ["Conflict resolution spike", "Sync engine design"]);
    let (_, active) = s.get("/api/notes?status=active").await;
    assert_eq!(titles(&active), ["Sync engine design"]);

    let (_, hits) = s.get("/api/search?q=merg").await;
    assert_eq!(titles(&hits), ["Sync engine design"]);
    assert!(hits[0]["snippet"].as_str().unwrap().to_lowercase().contains("merge"));

    let (status, view) = s.get("/api/note?note=Conflict%20resolution%20spike").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["parent"]["title"], "Sync engine design");
    assert_eq!(view["backlinks"][0]["label"], "blocked by");

    let (_, tree) = s.get("/api/tree").await;
    assert_eq!(tree[0]["title"], "Sync engine design");
    assert_eq!(tree[0]["children"][0]["title"], "Conflict resolution spike");

    let (_, info) = s.get("/api/info").await;
    assert_eq!(info["counts"]["active"], 1);
    assert_eq!(info["counts"]["todo"], 1);
    assert_eq!(info["storage"]["notes"], 2);

    let (_, events) = s.get("/api/events?note=Sync%20engine%20design").await;
    assert!(events.as_array().unwrap().iter().all(|e| e["actor"] == "human:jeff"));
}

#[tokio::test]
async fn history_versions_and_diffs() {
    let s = server();
    s.op(json!({ "op": "create", "title": "Plan", "body": "First draft." }))
        .await;
    s.op(json!({ "op": "write", "note": "Plan", "text": "Second draft." }))
        .await;

    let (_, log) = s.get("/api/log?note=Plan").await;
    let commits = log.as_array().unwrap();
    assert_eq!(commits.len(), 2);
    let first = commits[1]["id"].as_str().unwrap();

    let uri = format!("/api/version?note=Plan&at={first}");
    for _ in 0..2 {
        // The second read comes from the compressed cache.
        let (status, version) = s.get(&uri).await;
        assert_eq!(status, StatusCode::OK);
        assert!(version["text"].as_str().unwrap().contains("First draft."));
    }
    let (_, info) = s.get("/api/info").await;
    assert_eq!(info["storage"]["history_blobs"], 1);

    let (_, diff) = s.get("/api/diff?note=Plan").await;
    let diff = diff["diff"].as_str().unwrap();
    assert!(diff.contains("-First draft.") && diff.contains("+Second draft."));

    let (status, _) = s.op(json!({ "op": "restore", "note": "Plan", "at": first })).await;
    assert_eq!(status, StatusCode::OK);
    let (_, view) = s.get("/api/note?note=Plan").await;
    assert!(view["body"].as_str().unwrap().contains("First draft."));
}

#[tokio::test]
async fn errors_have_a_status_and_a_code() {
    let s = server();
    s.op(json!({ "op": "create", "title": "Sync engine" })).await;
    s.op(json!({ "op": "create", "title": "Sync conflicts" })).await;

    let (status, body) = s.get("/api/note?note=nothing%20like%20this").await;
    assert_eq!(
        (status, body["error"]["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("not_found"))
    );

    let (status, body) = s.get("/api/note?note=sync").await;
    assert_eq!(
        (status, body["error"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("ambiguous"))
    );
    assert_eq!(body["error"]["candidates"].as_array().unwrap().len(), 2);

    let (status, body) = s
        .op(json!({ "op": "link", "from": "Sync engine", "to": "Sync engine" }))
        .await;
    assert_eq!(
        (status, body["error"]["code"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("invalid"))
    );

    let (status, body) = s.op(json!({ "op": "launch_rockets" })).await;
    assert_eq!(
        (status, body["error"]["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid"))
    );

    let (status, body) = s.get("/api/version?note=Sync%20engine").await;
    assert_eq!(
        (status, body["error"]["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid"))
    );
}

#[tokio::test]
async fn changes_stream_a_revision_after_each_write() {
    let s = server();
    let request = Request::get("/api/changes").header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    let response = s
        .router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CONTENT_TYPE], "text/event-stream");
    let mut body = response.into_body();

    let first = next_event(&mut body).await;
    assert!(first.contains("event: revision"), "{first}");
    let before: u64 = data(&first);

    s.op(json!({ "op": "create", "title": "Live" })).await;
    let after: u64 = data(&next_event(&mut body).await);
    assert!(after > before);
}

async fn next_event(body: &mut Body) -> String {
    let frame = tokio::time::timeout(std::time::Duration::from_secs(10), body.frame())
        .await
        .expect("an event within 10 seconds")
        .unwrap()
        .unwrap();
    String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap()
}

fn data(event: &str) -> u64 {
    event
        .lines()
        .find_map(|l| l.strip_prefix("data: "))
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

#[tokio::test]
async fn serves_the_web_app_with_a_fallback_to_index() {
    let web = tempfile::tempdir().unwrap();
    std::fs::write(web.path().join("index.html"), "<html>app</html>").unwrap();
    std::fs::write(web.path().join("kb_web_bg.wasm"), b"\0asm").unwrap();
    let s = server_with(WebAssets::Dir(web.path().into()));

    let (status, headers, body) = s.send(Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"<html>app</html>");
    assert!(headers[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/html"));

    let (_, headers, _) = s
        .send(Request::get("/kb_web_bg.wasm").body(Body::empty()).unwrap())
        .await;
    assert_eq!(headers[header::CONTENT_TYPE], "application/wasm");

    // Paths in the app go to index.html; nothing outside the folder is served.
    let (_, _, body) = s
        .send(Request::get("/notes/sync-engine").body(Body::empty()).unwrap())
        .await;
    assert_eq!(body, b"<html>app</html>");
    let (_, _, body) = s
        .send(Request::get("/../../etc/passwd").body(Body::empty()).unwrap())
        .await;
    assert_eq!(body, b"<html>app</html>");
}

#[tokio::test]
async fn a_gzipped_file_goes_out_gzipped_or_unpacked() {
    use std::io::Write;
    let web = tempfile::tempdir().unwrap();
    std::fs::write(web.path().join("index.html"), "<html>app</html>").unwrap();
    let mut packer = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    packer.write_all(b"\0asm module").unwrap();
    std::fs::write(web.path().join("kb_bg.wasm.gz"), packer.finish().unwrap()).unwrap();
    let s = server_with(WebAssets::Dir(web.path().into()));

    let request = Request::get("/kb_bg.wasm").header(header::ACCEPT_ENCODING, "br, gzip;q=0.9");
    let (status, headers, body) = s.send(request.body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_ENCODING], "gzip");
    assert_eq!(headers[header::CONTENT_TYPE], "application/wasm");
    assert_ne!(body, b"\0asm module");

    let (_, headers, body) = s.send(Request::get("/kb_bg.wasm").body(Body::empty()).unwrap()).await;
    assert!(headers.get(header::CONTENT_ENCODING).is_none());
    assert_eq!(body, b"\0asm module");
}

#[tokio::test]
async fn without_a_web_build_it_says_how_to_get_one() {
    let s = server();
    let (status, _, body) = s.send(Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8(body).unwrap().contains("web app"));
}

#[tokio::test]
async fn the_apps_screens_read_back_as_the_app_reads_them() {
    use kb_core::screens::{Detail, Library, Revision, Version};

    let s = server();
    s.op(json!({ "op": "create", "title": "Plan", "body": "First draft." }))
        .await;
    s.op(json!({ "op": "create", "title": "Notes", "body": "See [[Plan]] for the steps." }))
        .await;
    s.op(json!({ "op": "write", "note": "Plan", "text": "Second draft." }))
        .await;

    let (status, library) = s.get("/api/screens/library").await;
    assert_eq!(status, StatusCode::OK);
    let library: Library = serde_json::from_value(library).unwrap();
    assert_eq!(library.notes.len(), 2);
    assert_eq!(library.actor, "human:jeff");
    assert_eq!(library.links.len(), 1);

    let (_, detail) = s.get("/api/screens/detail?note=Plan").await;
    let detail: Detail = serde_json::from_value(detail).unwrap();
    assert!(detail.view.note.title.eq_ignore_ascii_case("plan"));
    assert!(detail.source.contains("Second draft."));
    assert_eq!(detail.history.len(), 2);
    assert_eq!(
        detail.snippets.values().next().map(String::as_str),
        Some("See Plan for the steps")
    );

    let (_, hits) = s.get("/api/screens/search?q=steps").await;
    let hits: Vec<kb_core::SearchHit> = serde_json::from_value(hits).unwrap();
    assert_eq!(hits[0].note.title, "Notes");

    let (_, revisions) = s.get("/api/screens/revisions?note=Plan").await;
    let revisions: Vec<Revision> = serde_json::from_value(revisions).unwrap();
    assert_eq!(revisions.len(), 2);
    assert!(revisions[0].added > 0 && revisions[0].removed > 0);

    let at = &revisions[0].commit.id;
    let (_, version) = s.get(&format!("/api/screens/version?note=Plan&at={at}")).await;
    let version: Version = serde_json::from_value(version).unwrap();
    assert!(version.before.contains("First draft.") && version.after.contains("Second draft."));

    let (status, _) = s.get("/api/screens/version?note=Plan").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn an_attached_patch_reads_as_a_diff_and_takes_comments_on_its_lines() {
    let s = server();
    s.op(json!({ "op": "create", "title": "Review" })).await;
    let patch = "--- a/main.rs\n+++ b/main.rs\n@@ -1,2 +1,2 @@\n fn main() {\n-    old();\n+    new();\n";
    let request = Request::post("/api/attach?note=Review&name=fix.patch")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::from(patch));
    let (status, _, _) = s.send(request.unwrap()).await;
    assert_eq!(status, StatusCode::OK);

    let (status, diff) = s.get("/api/screens/attachment-diff?note=Review&name=fix.patch").await;
    assert_eq!(status, StatusCode::OK, "{diff}");
    assert_eq!(diff["source"], "patch");
    assert_eq!(diff["text"], patch);

    let (status, thread) = s
        .op(
            json!({ "op": "code_comment", "note": "Review", "path": "main.rs", "side": "old",
                    "start": 2, "end": 2, "body": "Why?" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{thread}");
    assert_eq!(thread["quote"], "    old();");
    let (_, threads) = s.get("/api/comments?note=Review").await;
    assert_eq!(threads[0]["code"]["attachment"], "fix.patch");

    let (status, error) = s.get("/api/screens/attachment-diff?note=Review&name=nope.diff").await;
    assert!(status.is_client_error());
    assert!(
        error["error"]["message"].as_str().unwrap().contains("fix.patch"),
        "{error}"
    );
}

#[tokio::test]
async fn big_bodies_go_packed_both_ways_and_small_ones_plain() {
    use kb_server::codec;
    let s = server();
    // Varied enough not to pack to nothing, so both sizes are exercised.
    let body: String = (0..40_000).map(|i| format!("line {i} of the design\n")).collect();
    let op = json!({ "op": "create", "title": "Big", "body": body }).to_string();
    let packed = codec::encode("zstd", op.as_bytes()).unwrap();
    assert!(packed.len() < op.len() / 4);
    let request = Request::post("/api/op")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_ENCODING, "zstd")
        .body(Body::from(packed));
    let (status, _, reply) = s.send(request.unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&reply));

    // A big answer: zstd past 256 KiB, whichever the caller lists first.
    let get = |accept: &'static str| {
        Request::get("/api/note?note=Big")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::ACCEPT_ENCODING, accept)
            .body(Body::empty())
            .unwrap()
    };
    let (status, headers, packed) = s.send(get("lz4, zstd")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_ENCODING], "zstd");
    assert_eq!(headers[header::VARY], "accept-encoding");
    let note: Value = serde_json::from_slice(&codec::decode(Some("zstd"), &packed).unwrap()).unwrap();
    assert!(note.to_string().contains("line 39999 of the design"));

    // A middling answer: LZ4 when the caller takes it.
    let request = Request::get("/api/notes")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::ACCEPT_ENCODING, "zstd, lz4");
    s.op(json!({ "op": "create", "title": "Small" })).await;
    let (_, headers, small) = s.send(request.body(Body::empty()).unwrap()).await;
    // Two notes' summaries are under 1 KiB: not worth packing.
    assert!(headers.get(header::CONTENT_ENCODING).is_none());
    assert!(serde_json::from_slice::<Value>(&small).is_ok());

    // Without the token, nothing is unpacked or answered.
    let bomb = codec::encode("zstd", &vec![b'a'; 3_000_000]).unwrap();
    let request = Request::post("/api/op")
        .header(header::CONTENT_ENCODING, "zstd")
        .body(Body::from(bomb));
    let (status, _, _) = s.send(request.unwrap()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // A body that isn't what it says is refused plainly.
    let request = Request::post("/api/op")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_ENCODING, "lz4")
        .body(Body::from("not lz4 at all"));
    let (status, _, _) = s.send(request.unwrap()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
