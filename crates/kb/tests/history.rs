//! `kb history`, from Claude Code's session files to answers.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

struct Setup {
    dir: tempfile::TempDir,
    app: PathBuf,
}

impl Setup {
    fn new() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("app");
        std::fs::create_dir_all(&app).unwrap();
        for args in [
            &["init", "-q"][..],
            &["remote", "add", "origin", "git@github.com:o/app.git"],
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
        let kb = Setup { dir, app };
        kb.ok(&["init"]);
        kb.ok(&["memory", "on", "history"]);
        kb
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_kb")).unwrap());
        cmd.args(args)
            .current_dir(&self.app)
            .env("HOSTNAME", "test")
            .env("TZ", "UTC")
            .env("KB_HOME", self.path("home"))
            .env("KB_VAULT", self.path("notes"))
            .env("CLAUDE_CONFIG_DIR", self.path("claude"))
            .env_remove("CLAUDECODE")
            .env_remove("KB_AGENT")
            .stdin(Stdio::null());
        cmd
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let out = self.command(args).output().unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (out.status.code().unwrap(), text(out.stdout), text(out.stderr))
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, out, err) = self.run(args);
        assert_eq!((code, err.as_str()), (0, ""), "{args:?}: {out}");
        out
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.ok(&[args, &["--json"]].concat())).unwrap()
    }

    /// A session file such as Claude Code keeps, for a session on a day in
    /// which one command failed.
    fn session(&self, id: &str, day: &str, asked: &str, command: &str, error: &str) -> PathBuf {
        let folder = self.path("claude/projects/app");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(format!("{id}.jsonl"));
        let line = |kind: &str, minute: u32, content: Value| {
            json!({ "type": kind, "sessionId": id, "cwd": self.app, "timestamp": format!("{day}T20:{minute:02}:00Z"),
                "message": { "role": kind, "content": content } })
            .to_string()
        };
        let lines = [
            line("user", 1, json!(asked)),
            line(
                "assistant",
                2,
                json!([{ "type": "tool_use", "id": "t", "name": "Bash", "input": { "command": command } }]),
            ),
            line(
                "user",
                3,
                json!([{ "type": "tool_result", "tool_use_id": "t", "is_error": true, "content": error }]),
            ),
            line("assistant", 4, json!([{ "type": "text", "text": "I looked into it." }])),
        ];
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        path
    }

    fn hook(&self, event: &str, id: &str, transcript: &Path) {
        assert_eq!(self.hook_says(event, id, transcript), "");
    }

    fn hook_says(&self, event: &str, id: &str, transcript: &Path) -> String {
        let mut child = self
            .command(&["hook", event])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = json!({ "session_id": id, "transcript_path": transcript, "cwd": self.app });
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    }
}

const BAZEL: (&str, &str, &str) = (
    "fix the bazel job in CI for SYNC-412. the password is hunter2",
    "bazel test //...",
    "ERROR: Error downloading musl-1.2.3.tar.gz: connect timed out",
);

#[test]
fn is_off_until_its_turned_on() {
    let kb = Setup::new();
    kb.ok(&["memory", "off", "history"]);
    let file = kb.session("aaaa-1", "2026-12-19", BAZEL.0, BAZEL.1, BAZEL.2);
    kb.hook("end", "aaaa-1", &file);
    for args in [
        &["history"][..],
        &["history", "import", "--yes"],
        &["history", "ci", "bugs"],
    ] {
        let (code, _, err) = kb.run(args);
        assert!(code == 5 && err.contains("kb memory on history"), "{err}");
    }
    assert!(!kb.path("notes/.kb/sessions").exists());
}

#[test]
fn a_session_becomes_an_answer() {
    let kb = Setup::new();
    assert_eq!(
        kb.ok(&["history", "ci", "bugs"]),
        "Nothing is recorded in this vault yet.\n"
    );
    let first = kb.session("aaaa-1", "2026-12-04", "why is bazel red in CI", BAZEL.1, BAZEL.2);
    kb.hook("end", "aaaa-1", &first);
    let second = kb.session(
        "aaaa-2",
        "2026-12-19",
        BAZEL.0,
        BAZEL.1,
        &BAZEL.2.replace("1.2.3", "1.2.4"),
    );
    // Saved after the first turn, and the end changes nothing.
    kb.hook("stop", "aaaa-2", &second);
    let commits = || {
        let out = Command::new("git")
            .args(["log", "--oneline"])
            .current_dir(kb.path("notes"))
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().lines().count()
    };
    let after_stop = commits();
    kb.hook("end", "aaaa-2", &second);
    assert_eq!(commits(), after_stop);

    let said = kb.ok(&["history", "what was that infra ci bazel bug we hit?"]);
    assert!(
        said.starts_with("1 error about infra, ci and bazel. History has 2 sessions"),
        "{said}"
    );
    assert!(
        said.contains("connect timed out") && said.contains("2 times, "),
        "{said}"
    );
    let none = kb.ok(&["history", "terraform", "bugs"]);
    assert!(
        none.starts_with("Nothing recorded about terraform. No record has terraform."),
        "{none}"
    );

    let day = kb.json(&["history", "what was ai doing 2026-12-19"]);
    assert_eq!(
        day["sessions"][0]["asked"][0]["text"],
        "fix the bazel job in CI for SYNC-412. the password is [removed]"
    );
    assert_eq!(day["sessions"][0]["repo"], "o/app");
    assert_eq!(kb.json(&["history", "--day", "2026-12-05"])["total"], 0);
    assert_eq!(
        kb.json(&["history", "the jira tickets"])["tickets"][0]["ticket"],
        "SYNC-412"
    );

    // Not among the changes a person made, nor in the tree.
    assert!(!kb.ok(&["log"]).contains("history:"));
    assert!(!kb.ok(&["ls"]).contains("aaaa"));

    let id = day["sessions"][0]["id"].as_str().unwrap();
    assert!(kb.ok(&["history", "--show", id]).contains("## Asked"));
    let (code, ..) = kb.run(&["--agent", "x", "history", "--delete", id]);
    assert_eq!(code, 5);
    kb.ok(&["history", "--delete", id]);
    assert_eq!(kb.json(&["history"])["recorded"], 1);
}

#[test]
fn a_session_left_open_is_saved_by_the_next_one() {
    let kb = Setup::new();
    let left = kb.session("aaaa-1", "2026-12-04", "why is bazel red in CI", BAZEL.1, BAZEL.2);
    kb.hook("stop", "aaaa-1", &left);
    // It went on, and then its terminal was closed.
    let more =
        json!({ "type": "user", "timestamp": "2026-12-04T22:00:00Z", "message": { "content": "now write it down" } });
    std::fs::write(
        &left,
        std::fs::read_to_string(&left).unwrap() + &more.to_string() + "\n",
    )
    .unwrap();
    kb.hook("stop", "aaaa-1", &left);
    assert!(!kb.ok(&["history"]).contains("write it down"), "at most once an hour");
    let draft = kb.path("home/sessions/aaaa-1.json");
    let mut old: Value = serde_json::from_str(&std::fs::read_to_string(&draft).unwrap()).unwrap();
    old["seen"] = json!("2026-12-04T22:01:00Z");
    std::fs::write(&draft, old.to_string()).unwrap();
    let next = kb.session("bbbb-2", "2026-12-05", "something else", "ls", "");
    kb.hook("stop", "bbbb-2", &next);
    assert!(kb.ok(&["history"]).contains("write it down"));
    assert!(!draft.exists());
}

#[test]
fn imports_older_sessions_when_told_to() {
    let kb = Setup::new();
    kb.session("aaaa-1", "2026-12-04", "why is bazel red in CI", BAZEL.1, BAZEL.2);
    kb.session("agent-9", "2026-12-04", "a helper's brief", "ls", "");
    let said = kb.ok(&["history", "import"]);
    assert!(
        said.contains("Found 1 session") && said.contains("o/app") && said.contains("--yes"),
        "{said}"
    );
    assert_eq!(kb.json(&["history"])["recorded"], 0);
    assert!(
        kb.ok(&["history", "import", "--yes"])
            .starts_with("Recorded 1 session in ")
    );
    assert!(kb.ok(&["history", "import", "--yes"]).contains("1 were there already"));
    assert_eq!(kb.json(&["history", "ci bugs"])["total"], 1);
}

#[test]
fn agents_get_a_tool_while_its_on() {
    let kb = Setup::new();
    let file = kb.session("aaaa-1", "2026-12-04", "why is bazel red in CI", BAZEL.1, BAZEL.2);
    kb.hook("end", "aaaa-1", &file);
    let ask = |method: &str, params: Value| json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let messages = [
        ask("initialize", json!({ "clientInfo": { "name": "Claude Code" } })),
        ask("tools/list", json!({})),
        ask(
            "tools/call",
            json!({ "name": "past_sessions", "arguments": { "topics": ["infra"], "show": "problems" } }),
        ),
        ask(
            "tools/call",
            json!({ "name": "past_sessions", "arguments": { "about": "kafka", "since": "dec 1" } }),
        ),
        ask(
            "tools/call",
            json!({ "name": "past_sessions", "arguments": { "day": "someday" } }),
        ),
    ];
    let mut child = kb
        .command(&["mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let answers: Vec<Value> = messages
        .iter()
        .map(|m| {
            writeln!(stdin, "{m}").unwrap();
            serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap()["result"].clone()
        })
        .collect();
    drop(stdin);
    child.wait().unwrap();
    assert!(answers[0]["instructions"].as_str().unwrap().contains("past_sessions"));
    let tools: Vec<&str> = answers[1]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(
        tools.contains(&"past_sessions") && !tools.contains(&"recall"),
        "{tools:?}"
    );
    assert_eq!(answers[2]["structuredContent"]["problems"][0]["times"], 1);
    assert!(
        answers[3]["structuredContent"]["upshot"]
            .as_str()
            .unwrap()
            .starts_with("Nothing recorded about kafka")
    );
    assert_eq!(answers[4]["isError"], true);
}

#[test]
fn an_error_that_comes_back_is_asked_about_once() {
    let kb = Setup::new();
    let again = BAZEL.2.replace("1.2.3", "1.2.4");
    let first = kb.session("aaaa-1", "2026-12-04", "why is bazel red in CI", BAZEL.1, BAZEL.2);
    kb.hook("end", "aaaa-1", &first);
    let second = kb.session("aaaa-2", "2026-12-19", "bazel again", BAZEL.1, &again);
    // Only with lessons on too.
    kb.hook("stop", "aaaa-2", &second);
    kb.ok(&["memory", "on"]);
    let said: Value = serde_json::from_str(&kb.hook_says("stop", "aaaa-2", &second)).unwrap();
    let reason = said["reason"].as_str().unwrap();
    assert_eq!(said["decision"], "block");
    for part in [
        "on 2 days (Dec 4 and Dec 19)",
        "connect timed out",
        "Save this lesson?",
        "only once they've said yes",
    ] {
        assert!(reason.contains(part), "{part}: {reason}");
    }
    kb.hook("stop", "aaaa-2", &second);
    assert_eq!(
        kb.ok(&["memory", "ls"]),
        "There's nothing in memory yet.\n",
        "nothing is saved by asking"
    );
    // A third day says nothing, and a fourth asks again.
    let third = kb.session("aaaa-3", "2026-12-20", "bazel again", BAZEL.1, &again);
    kb.hook("stop", "aaaa-3", &third);
    let fourth = kb.session("aaaa-4", "2026-12-21", "bazel again", BAZEL.1, &again);
    assert!(kb.hook_says("stop", "aaaa-4", &fourth).contains("on 4 days"));
}

#[test]
fn a_lesson_that_covers_it_ends_the_asking() {
    let kb = Setup::new();
    kb.ok(&["memory", "on"]);
    kb.ok(&[
        "remember",
        "The runner can't reach musl's site. Rerun the job, or use the mirror.",
        "--kind",
        "fix",
        "--about",
        "error error downloading musltargz connect timed out",
    ]);
    for (id, day) in [("aaaa-1", "2026-12-04"), ("aaaa-2", "2026-12-19")] {
        let file = kb.session(id, day, "why is bazel red in CI", BAZEL.1, BAZEL.2);
        kb.hook("stop", id, &file);
    }
    // And a file that wasn't there twice is no lesson.
    for (id, day) in [("bbbb-1", "2026-12-04"), ("bbbb-2", "2026-12-19")] {
        let file = kb.session(
            id,
            day,
            "look",
            "cat notes.txt",
            "cat: notes.txt: No such file or directory",
        );
        kb.hook("stop", id, &file);
    }
}

#[test]
fn speaks_up_only_when_a_prompt_picks_something_up() {
    let kb = Setup::new();
    let file = kb.session(
        "aaaa-1",
        "2026-12-19",
        "the bazel job in CI is flaky, SYNC-412",
        BAZEL.1,
        BAZEL.2,
    );
    kb.hook("end", "aaaa-1", &file);
    let says = |session: &str, prompt: &str| {
        let mut child = kb
            .command(&["hook", "prompt"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = json!({ "session_id": session, "prompt": prompt });
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    };
    let flakes = "continue fixing infra flake issues";
    assert_eq!(says("b", flakes), "", "off unless it's turned on");
    kb.ok(&["memory", "on", "speak"]);
    let said = says("b", flakes);
    assert!(
        said.contains("a session on Dec 19") && said.lines().count() == 2,
        "{said}"
    );
    assert_eq!(says("b", flakes), "", "once in a session");
    assert_eq!(says("aaaa-1", flakes), "", "not about the session itself");
    for prompt in [
        "ok continue",
        "still failing",
        "yes",
        "add a bazel target for the docs",
        "SYNC-999 please",
    ] {
        assert_eq!(says("c", prompt), "", "{prompt}");
    }
    assert!(says("d", "what's left on sync-412").contains("(SYNC-412)"));
    let pasted = "got this\nERROR: Error downloading musl-1.9.9.tar.gz: connect timed out";
    assert!(says("e", pasted).contains("Dec 19"));
}
