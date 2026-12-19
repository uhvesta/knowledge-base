//! The reviews part against a real `rb web`: Workbase starts it the way the
//! app does, then the agent's tools list, read and comment on a review over
//! HTTP, and rb web's change events come through. Needs the rb binary:
//! `WORKBASE_TEST_RB=target/debug/rb`, which CI sets; skipped without it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use wb_app::parts::reviews::host::Host;
use wb_app::parts::reviews::http::Http;
use wb_core::Toolbox;

fn git(root: &Path, dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("home/.gitconfig"))
        .env("GIT_AUTHOR_NAME", "Ada")
        .env("GIT_AUTHOR_EMAIL", "ada@example.com")
        .env("GIT_COMMITTER_NAME", "Ada")
        .env("GIT_COMMITTER_EMAIL", "ada@example.com")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write(path: PathBuf, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn the_tools_read_and_comment_on_a_review_in_rb_web() {
    // A relative path is from the workspace, where CI runs.
    let Some(rb) = std::env::var_os("WORKBASE_TEST_RB").map(PathBuf::from).map(|p| {
        if p.is_absolute() {
            p
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(p)
        }
    }) else {
        eprintln!("WORKBASE_TEST_RB isn't set; skipped");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join("home")).unwrap();
    // SAFETY: set before any thread starts; this is the only test here.
    unsafe {
        std::env::set_var("HOME", root.join("home"));
        std::env::set_var("RB_HOME", root.join("rb"));
        std::env::set_var("RB_GITHUB_API", "off");
        std::env::set_var("RB_NO_CMUX", "1");
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        std::env::set_var("GIT_CONFIG_GLOBAL", root.join("home/.gitconfig"));
        std::env::remove_var("DISPLAY");
    }
    let repo = root.join("widgets");
    std::fs::create_dir_all(&repo).unwrap();
    git(&root, &repo, &["init", "-q", "-b", "main"]);
    write(repo.join("src/lib.rs"), "fn one() {}\nfn two() {}\n");
    git(&root, &repo, &["add", "-A"]);
    git(&root, &repo, &["commit", "-q", "-m", "main"]);
    git(&root, &repo, &["checkout", "-q", "-b", "feature"]);
    write(repo.join("src/lib.rs"), "fn one() {}\nfn two() { 2 }\n");
    git(&root, &repo, &["commit", "-qam", "feature"]);
    let out = Command::new(&rb)
        .args(["local", "--base", "main"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "rb local: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let host = Host::start(Some(rb.clone())).expect("rb web starts");
    assert!(host.url.starts_with("http://127.0.0.1:"), "{}", host.url);
    let http = Http::new(host.url.clone());
    let (sender, mut changes) = tokio::sync::mpsc::unbounded_channel();
    let _stop = http.listen(sender);
    let mut tools = Toolbox::new();
    tools.add(wb_app::parts::reviews::tools(Arc::new(http), "Copilot".into()));

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let call = |name: &str, args: Value| runtime.block_on(tools.call(name, args));

    let listed: Value = serde_json::from_str(&call("reviews_list", json!({})).unwrap()).unwrap();
    assert_eq!(listed[0]["name"], "widgets", "{listed}");
    let number = listed[0]["number"].to_string();

    let read: Value = serde_json::from_str(&call("review_read", json!({"review": number})).unwrap()).unwrap();
    assert_eq!(read["files"][0]["path"], "src/lib.rs", "{read}");
    assert_eq!(read["files"][0]["status"], "M");

    let file = call(
        "review_file",
        json!({"review": "widgets", "path": "src/lib.rs", "side": "base"}),
    )
    .unwrap();
    assert_eq!(file, "fn one() {}\nfn two() {}\n");

    // rb web is listening; give its event stream a moment to connect.
    std::thread::sleep(Duration::from_millis(500));
    let said = call(
        "review_comment",
        json!({"review": "widgets", "path": "src/lib.rs", "line": 2, "body": "Why `2`?"}),
    )
    .unwrap();
    assert!(said.starts_with("Left comment"), "{said}");
    let out = Command::new(&rb)
        .args(["comments", "--json"])
        .current_dir(&repo)
        .output()
        .unwrap();
    let comments: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(comments["comments"][0]["author"], "Copilot", "{comments}");
    assert_eq!(comments["comments"][0]["body"], "Why `2`?");

    let heard = runtime.block_on(async { tokio::time::timeout(Duration::from_secs(15), changes.recv()).await });
    assert_eq!(
        heard.ok().flatten().as_deref(),
        Some("widgets"),
        "rb web's change event came through"
    );

    let wrong = call("review_read", json!({"review": "nope"})).unwrap_err();
    assert!(wrong.contains("No review is called nope"), "{wrong}");
    drop(host);
}
