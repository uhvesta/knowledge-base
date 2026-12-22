//! `kb memory`, `kb remember` and `kb recall` as commands and as tools.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

struct Setup {
    dir: tempfile::TempDir,
    vault: PathBuf,
    /// A repository with code in it, where the commands run.
    app: PathBuf,
}

impl Setup {
    fn new() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let (vault, app) = (dir.path().join("notes"), dir.path().join("app"));
        std::fs::create_dir_all(app.join("src")).unwrap();
        std::fs::write(app.join("src/term.rs"), "one\ntwo\nthree\nfour\n").unwrap();
        for args in [
            &["init", "-q"][..],
            &["remote", "add", "origin", "git@github.com:o/app.git"],
            &["add", "."],
            &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "first"],
        ] {
            assert!(
                Command::new("git")
                    .args(args)
                    .current_dir(&app)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let setup = Setup { dir, vault, app };
        setup.ok(&["init"]);
        setup
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_kb")).unwrap());
        cmd.args(args)
            .current_dir(&self.app)
            .env("HOSTNAME", "test")
            .env("KB_HOME", self.dir.path().join("home"))
            .env("KB_VAULT", &self.vault)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .env_remove("CLAUDECODE")
            .env_remove("KB_AGENT");
        cmd
    }

    /// Runs kb, and returns its exit code, output and errors.
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let out = self.command(args).output().unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (out.status.code().unwrap(), text(out.stdout), text(out.stderr))
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, out, err) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {err}");
        out
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.ok(&[args, &["--json"]].concat())).unwrap()
    }

    fn mcp(&self, messages: &[Value]) -> Vec<Value> {
        let mut child = self
            .command(&["mcp"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut answers = Vec::new();
        for message in messages {
            writeln!(stdin, "{message}").unwrap();
            let mut line = String::new();
            stdout.read_line(&mut line).unwrap();
            answers.push(serde_json::from_str::<Value>(&line).unwrap()["result"].clone());
        }
        drop(stdin);
        child.wait().unwrap();
        answers
    }
}

fn ask(method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
}

fn call(name: &str, arguments: Value) -> Value {
    ask("tools/call", json!({ "name": name, "arguments": arguments }))
}

fn hello() -> Value {
    ask("initialize", json!({ "clientInfo": { "name": "Claude Code" } }))
}

#[test]
fn off_is_the_default_and_changes_nothing() {
    let kb = Setup::new();
    assert!(
        kb.ok(&["memory"])
            .contains("  lessons   off\n  history   off\n  speak up  off\n")
    );
    for args in [
        &["recall", "anything"][..],
        &["remember", "Something.", "--kind", "fix"],
        &["memory", "ls"],
        &["memory", "clear"],
    ] {
        let (code, _, err) = kb.run(args);
        assert_eq!(code, 5, "{args:?}");
        assert!(err.contains("kb memory on"), "{err}");
    }
    let answers = kb.mcp(&[
        hello(),
        ask("tools/list", json!({})),
        call("recall", json!({ "about": "x" })),
    ]);
    assert!(!answers[0]["instructions"].as_str().unwrap().contains("memory"));
    assert_eq!(answers[1]["tools"].as_array().unwrap().len(), 13);
    assert_eq!(answers[2]["isError"], true);
    assert!(!kb.vault.join(".kb/memory").exists());
    assert!(!kb.vault.join(".kb/cache/memory.sqlite").exists());
}

#[test]
fn remembers_and_recalls_and_says_when_the_code_changed() {
    let kb = Setup::new();
    kb.ok(&["memory", "on"]);
    let fact = "Pasting into the terminal needs bracketed paste switched on first.";
    let dry = kb.ok(&["remember", fact, "--kind", "gotcha", "--dry-run"]);
    assert!(dry.contains("dry run"), "{dry}");
    let saved = kb.json(&[
        "remember",
        fact,
        "--kind",
        "gotcha",
        "--code",
        "src/term.rs:2-3",
        "--about",
        "-M",
    ]);
    let id = saved["fact"]["id"].as_str().unwrap();
    assert_eq!(saved["fact"]["repo"], "o/app");
    assert_eq!(saved["fact"]["commit"].as_str().unwrap().len(), 7);
    assert_eq!(saved["fact"]["code"][0]["path"], "src/term.rs");

    let found = kb.json(&["recall", "why does pasting in the terminal break?"]);
    assert_eq!((&found[0]["id"], &found[0]["code_is"]), (&json!(id), &json!("same")));
    std::fs::write(kb.app.join("src/term.rs"), "one\ntwo\n3\nfour\n").unwrap();
    let shown = kb.ok(&["recall", "term.rs"]);
    assert!(
        shown.contains(fact) && shown.contains("src/term.rs:2-3 has changed since"),
        "{shown}"
    );
    assert_eq!(kb.ok(&["recall", "lunch on friday"]), "Nothing in memory about that.\n");

    // The same thing again isn't saved twice.
    let (code, _, err) = kb.run(&[
        "remember",
        "The terminal needs bracketed paste for pasting.",
        "--kind",
        "gotcha",
    ]);
    assert_eq!(code, 3, "{err}");
    assert!(err.contains(id) && err.contains("--replaces"), "{err}");

    // Off hides it and keeps it.
    kb.ok(&["memory", "off"]);
    assert!(!kb.vault.join(".kb/cache/memory.sqlite").exists());
    assert_eq!(kb.run(&["recall", "term.rs"]).0, 5);
    kb.ok(&["memory", "on"]);
    assert!(kb.ok(&["memory"]).contains("lessons   on   1 saved"));
    kb.ok(&["memory", "wrong", id, "--reason", "It's on by default now."]);
    assert_eq!(kb.json(&["recall", "term.rs"]), json!([]));
    assert_eq!(kb.json(&["memory", "ls"])[0]["reason"], "It's on by default now.");
    kb.ok(&["undo"]);
    assert_eq!(kb.json(&["recall", "term.rs"])[0]["id"], id);
    kb.ok(&["memory", "clear"]);
    assert_eq!(kb.json(&["memory", "ls"]), json!([]));
}

#[test]
fn an_agents_shell_counts_as_the_agent() {
    let kb = Setup::new();
    kb.ok(&["memory", "on"]);
    let as_claude = |args: &[&str]| kb.command(args).env("CLAUDECODE", "1").output().unwrap();
    let out = as_claude(&["remember", "Never merge on a Friday.", "--kind", "rule", "--json"]);
    let saved: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(saved["fact"]["state"], "suggested");
    let id = saved["fact"]["id"].as_str().unwrap();
    assert_eq!(kb.json(&["recall", "merge on friday"]), json!([]));
    assert_eq!(as_claude(&["memory", "confirm", id]).status.code(), Some(5));
    kb.ok(&["memory", "confirm", id]);
    assert_eq!(kb.json(&["recall", "merge on friday"])[0]["id"], id);
}

#[test]
fn agents_get_two_tools_while_its_on() {
    let kb = Setup::new();
    kb.ok(&["memory", "on"]);
    let fact = "Deleting a remote branch through the cloud proxy is refused.";
    let answers = kb.mcp(&[
        hello(),
        ask("tools/list", json!({})),
        call(
            "remember",
            json!({ "fact": fact, "kind": "dead-end", "code": ["src/term.rs:1-2"] }),
        ),
        call("recall", json!({ "about": "proxy refuses to delete the branch" })),
        call("recall", json!({ "about": "what's for lunch" })),
        call(
            "remember",
            json!({ "fact": "The cloud proxy refuses deleting a remote branch.", "kind": "dead-end" }),
        ),
        call("remember", json!({ "fact": "x", "kind": "hunch" })),
        call(
            "remember",
            json!({ "fact": "Ask before force-pushing.", "kind": "rule", "everywhere": true }),
        ),
    ]);
    assert!(answers[0]["instructions"].as_str().unwrap().contains("recall"));
    let tools = answers[1]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 15);
    assert_eq!(
        (&tools[13]["name"], &tools[14]["name"]),
        (&json!("recall"), &json!("remember"))
    );
    let result = |i: usize| &answers[i]["structuredContent"];
    assert_eq!(result(2)["fact"]["by"], "agent:claude-code via cli:test");
    assert_eq!(result(3)["facts"][0]["fact"], fact);
    assert_eq!(result(3)["facts"][0]["code_is"], "same");
    assert_eq!(result(4)["facts"], json!([]));
    assert_eq!(result(5)["saved"], false);
    assert_eq!(result(5)["close_to"]["id"], result(2)["fact"]["id"]);
    assert_eq!(answers[6]["isError"], true);
    assert_eq!(result(7)["fact"]["state"], "suggested");
    assert_eq!(result(7)["fact"]["repo"], Value::Null);
}

/// A vault behind `kb serve`: the facts come from there, and the code they
/// cite is checked here.
#[test]
fn works_on_a_vault_behind_a_server() {
    let kb = Setup::new();
    kb.ok(&["memory", "on"]);
    let mut server = Running(
        kb.command(&["serve", "--port", "0", "--json"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut out = BufReader::new(server.0.stdout.take().unwrap());
    let started: Value = {
        let mut text = String::new();
        loop {
            assert!(out.read_line(&mut text).unwrap() > 0, "kb serve said {text}");
            if let Ok(value) = serde_json::from_str(&text) {
                break value;
            }
        }
    };
    let url = format!("http://{}", started["address"].as_str().unwrap());
    let token = started["token"].as_str().unwrap();
    let remote = |args: &[&str]| {
        let out = kb
            .command(args)
            .env("KB_VAULT", &url)
            .env("KB_TOKEN", token)
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    let fact = "Pasting into the terminal needs bracketed paste switched on first.";
    // This computer has a switch of its own for it.
    let off = remote(&["remember", fact, "--kind", "gotcha"]);
    assert!(
        off.0 == Some(5) && off.2.contains("memory is off for the vault at"),
        "{off:?}"
    );
    let on = remote(&["memory", "on"]);
    assert_eq!(on.0, Some(0), "{on:?}");
    let refused = remote(&["memory", "on", "history", "--yes"]);
    assert!(
        refused.0 == Some(5) && refused.2.contains("on the computer that serves it"),
        "{refused:?}"
    );
    let saved = remote(&["remember", fact, "--kind", "gotcha", "--code", "src/term.rs:2-3"]);
    assert_eq!(saved.0, Some(0), "{}", saved.2);
    let shown = remote(&["recall", "pasting in the terminal"]);
    assert!(
        shown.1.contains(fact) && shown.1.contains("is the same as then"),
        "{shown:?}"
    );
    assert!(folder(&kb.vault).len() == 1, "it's in the server's vault");
    kb.ok(&["memory", "off"]);
    let refused = remote(&["recall", "pasting in the terminal"]);
    assert_eq!(refused.0, Some(5));
    assert!(refused.2.contains("on the computer that serves it"), "{refused:?}");
}

/// Stops a server when the test ends, however it ends.
struct Running(std::process::Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn folder(vault: &Path) -> Vec<PathBuf> {
    let read = std::fs::read_dir(vault.join(".kb/memory")).unwrap();
    read.map(|e| e.unwrap().path()).collect()
}
