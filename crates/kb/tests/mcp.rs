//! `kb mcp` as a process: an agent's session over stdin and stdout.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn kb(dir: &std::path::Path, home: &std::path::Path) -> Command {
    let mut cmd = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_kb")).unwrap());
    cmd.current_dir(dir)
        .env("HOSTNAME", "test")
        .env("KB_HOME", home)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env_remove("KB_AGENT")
        .env_remove("KB_VAULT");
    cmd
}

/// Sends each message in turn and returns the answers, by id.
fn session(dir: &std::path::Path, home: &std::path::Path, messages: &[Value]) -> Vec<Value> {
    let mut child = kb(dir, home)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut answers = Vec::new();
    for message in messages {
        writeln!(stdin, "{message}").unwrap();
        stdin.flush().unwrap();
        if message.get("id").is_some() {
            let mut line = String::new();
            stdout.read_line(&mut line).unwrap();
            answers.push(serde_json::from_str(&line).unwrap());
        }
    }
    drop(stdin);
    child.wait().unwrap();
    answers
}

fn call(id: u64, name: &str, arguments: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } })
}

#[test]
fn an_agent_builds_a_tree_and_each_edit_is_its_own_commit_under_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    assert!(kb(dir.path(), home.path()).arg("init").status().unwrap().success());
    let answers = session(
        dir.path(),
        home.path(),
        &[
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "Claude Code" } } }),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
            call(3, "create", json!({ "title": "Launch", "due": "2026-12-20" })),
            call(4, "create", json!({ "title": "Write docs", "parent": "Launch" })),
            call(5, "create", json!({ "title": "Record demo", "parent": "Launch" })),
            call(
                6,
                "update",
                json!({ "note": "Write docs", "status": "done", "add_tags": ["docs"] }),
            ),
            call(7, "todo", json!({ "note": "Launch", "add": "Tell the team" })),
            call(8, "tree", json!({})),
            call(9, "read", json!({ "note": "Launch" })),
            call(10, "read", json!({ "note": "No such note" })),
            json!({ "jsonrpc": "2.0", "id": 11, "method": "nope" }),
        ],
    );
    assert_eq!(answers[0]["result"]["serverInfo"]["name"], "kb");
    let tools: Vec<&str> = answers[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for name in [
        "tree", "read", "search", "create", "update", "todo", "compact", "attach", "delete",
    ] {
        assert!(tools.contains(&name), "{name} in {tools:?}");
    }
    let tree = &answers[7]["result"]["structuredContent"]["tree"];
    assert_eq!(tree[0]["title"], "Launch");
    assert_eq!(tree[0]["progress"], json!({ "done": 1, "total": 2 }));
    assert_eq!(tree[0]["children"].as_array().unwrap().len(), 2);
    let read = &answers[8]["result"]["structuredContent"];
    assert!(read["body"].as_str().unwrap().contains("Tell the team"), "{read}");
    assert_eq!(answers[9]["result"]["isError"], true);
    assert_eq!(answers[10]["error"]["code"], -32601);

    let log = kb(dir.path(), home.path()).args(["log", "--json"]).output().unwrap();
    let log: Value = serde_json::from_slice(&log.stdout).unwrap();
    let authors: Vec<&str> = log
        .as_array()
        .or(log["commits"].as_array())
        .unwrap()
        .iter()
        .map(|c| c["author"].as_str().unwrap())
        .collect();
    assert_eq!(
        authors.iter().filter(|a| **a == "agent:claude-code").count(),
        6,
        "{authors:?}"
    );
}

#[test]
fn an_agent_is_told_which_files_the_tree_leaves_out() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    assert!(kb(dir.path(), home.path()).arg("init").status().unwrap().success());
    std::fs::write(dir.path().join("fine.md"), "---\ntitle: Fine\n---\n").unwrap();
    std::fs::write(dir.path().join("bad.md"), "---\ntitle: Bad: one\n---\n").unwrap();
    let answers = session(
        dir.path(),
        home.path(),
        &[
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
            call(2, "tree", json!({})),
        ],
    );
    let result = &answers[1]["result"]["structuredContent"];
    assert_eq!(result["tree"].as_array().unwrap().len(), 1, "{result}");
    assert_eq!(result["unreadable"][0]["path"], "bad.md");
}
