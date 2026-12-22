//! How memory is set up: a switch for each vault, a vault for each folder.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

struct Setup {
    dir: tempfile::TempDir,
}

impl Setup {
    /// Two vaults, Notes with no remote (the default) and Work with one,
    /// and two folders to work in.
    fn new() -> Setup {
        let kb = Setup {
            dir: tempfile::tempdir().unwrap(),
        };
        for folder in ["app", "code/payments", "Notes", "Work"] {
            std::fs::create_dir_all(kb.path(folder)).unwrap();
        }
        for vault in ["Notes", "Work"] {
            kb.ok(vault, &["init"]);
        }
        let git = ["remote", "add", "origin", "git@github.com:you/work-notes.git"];
        let added = Command::new("git").args(git).current_dir(kb.path("Work")).status();
        assert!(added.unwrap().success());
        kb.ok("app", &["vaults", "default", "Notes"]);
        kb
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join(name)
    }

    fn command(&self, folder: &str, args: &[&str]) -> Command {
        let mut cmd = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_kb")).unwrap());
        cmd.args(args)
            .current_dir(self.path(folder))
            .env("HOSTNAME", "test")
            .env("TZ", "UTC")
            .env("HOME", self.path(""))
            .env("KB_HOME", self.path("home"))
            .env("CLAUDE_CONFIG_DIR", self.path("claude"))
            .env_remove("KB_VAULT")
            .env_remove("CLAUDECODE")
            .env_remove("KB_AGENT")
            .stdin(Stdio::null());
        cmd
    }

    fn run(&self, folder: &str, args: &[&str]) -> (i32, String, String) {
        let out = self.command(folder, args).output().unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (out.status.code().unwrap(), text(out.stdout), text(out.stderr))
    }

    fn ok(&self, folder: &str, args: &[&str]) -> String {
        let (code, out, err) = self.run(folder, args);
        assert_eq!((code, err.as_str()), (0, ""), "{args:?}: {out}");
        out
    }

    fn hook(&self, event: &str, folder: &str, input: Value) -> String {
        let mut child = self
            .command(folder, &["hook", event])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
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

    /// A session in `folder` that ends, as Claude Code tells of it.
    fn session(&self, id: &str, folder: &str) -> PathBuf {
        let logs = self.path("claude/projects/x");
        std::fs::create_dir_all(&logs).unwrap();
        let file = logs.join(format!("{id}.jsonl"));
        let line = json!({ "type": "user", "cwd": self.path(folder), "timestamp": "2026-12-19T20:00:00Z",
            "message": { "content": format!("work in {folder}") } });
        std::fs::write(&file, format!("{line}\n")).unwrap();
        file
    }

    fn ends(&self, id: &str, folder: &str) {
        let file = self.session(id, folder);
        let input = json!({ "session_id": id, "transcript_path": file, "cwd": self.path(folder) });
        assert_eq!(self.hook("end", folder, input), "");
    }

    fn records(&self, vault: &str) -> usize {
        let folder: &Path = &self.path(vault).join(".kb/sessions");
        std::fs::read_dir(folder).map_or(0, Iterator::count)
    }
}

#[test]
fn each_vault_has_switches_of_its_own() {
    let kb = Setup::new();
    let said = kb.ok("app", &["memory"]);
    assert!(
        said.starts_with("Vault: Notes (~/Notes, no remote)\n  lessons   off\n"),
        "{said}"
    );
    kb.ok("app", &["memory", "on"]);
    kb.ok("app", &["remember", "The build needs Rust 1.90.", "--kind", "gotcha"]);
    assert!(kb.ok("app", &["memory"]).contains("lessons   on   1 saved"));
    assert!(kb.ok("Work", &["memory"]).contains("lessons   off"));
    assert_eq!(kb.run("Work", &["recall", "rust"]).0, 5);
    assert!(kb.ok("app", &["--vault", "Work", "memory"]).starts_with("Vault: Work"));
    // Everything goes off at once, and what's saved stays.
    assert_eq!(
        kb.ok("app", &["memory", "off"]),
        "Lessons and history are off for Notes.\nEverything saved stays in the vault.\n"
    );
    kb.ok("app", &["memory", "on"]);
    assert!(kb.ok("app", &["recall", "which", "rust", "build"]).contains("1.90"));
    // The old switch isn't a setting any more.
    assert_eq!(kb.run("app", &["config", "memory", "on"]).0, 4);
}

#[test]
fn turning_history_on_says_where_records_go() {
    let kb = Setup::new();
    let said = kb.ok("app", &["memory", "on", "history"]);
    assert!(
        said.starts_with("History is on for Notes.\nRecords stay in this vault, on this computer.\n"),
        "{said}"
    );
    let (code, out, err) = kb.run("Work", &["memory", "on", "history"]);
    assert_eq!((code, out.as_str()), (5, ""));
    for part in [
        "Work syncs to github.com/you/work-notes.",
        "Anyone who can read it",
        "kb memory on history --yes",
    ] {
        assert!(err.contains(part), "{part}: {err}");
    }
    assert!(kb.ok("Work", &["memory"]).contains("history   off"));
    assert!(
        kb.ok("Work", &["memory", "on", "history", "--yes"])
            .contains("Records go wherever it's pushed: github.com/you/work-notes.")
    );
    let (code, _, err) = kb.run("app", &["memory", "on", "nonsense"]);
    assert!(code == 4 && err.contains("lessons, history or speak"), "{err}");
}

#[test]
fn agents_save_to_the_vault_of_their_folder() {
    let kb = Setup::new();
    kb.ok("app", &["memory", "on", "history"]);
    let said = kb.ok("code", &["memory", "save-to", "Work"]);
    assert!(
        said.starts_with("Agents in ~/code now save to Work.\nNothing is on for Work yet"),
        "{said}"
    );
    kb.ends("a-1", "app");
    kb.ends("a-2", "code/payments");
    assert_eq!(
        (kb.records("Notes"), kb.records("Work")),
        (1, 0),
        "Work's history is off"
    );
    kb.ok("code/payments", &["memory", "on", "history", "--yes"]);
    kb.ends("a-3", "code/payments");
    assert_eq!((kb.records("Notes"), kb.records("Work")), (1, 1));
    assert!(kb.ok("code/payments", &["history"]).contains("work in code/payments"));
    assert!(!kb.ok("app", &["history"]).contains("payments"));
    // Import goes by the same folders.
    let said = kb.ok("app", &["history", "import", "--yes"]);
    assert!(
        said.contains("Left out 2 sessions from folders") && said.contains("Recorded 0 sessions"),
        "{said}"
    );

    let status = kb.ok("app", &["memory"]);
    assert!(status.contains("  ~/code -> Work\n"), "{status}");
    kb.ok("app", &["memory", "save-to", "none"]);
    kb.ends("a-4", "app");
    assert_eq!(kb.records("Notes"), 1);
    assert!(kb.ok("app", &["memory"]).starts_with("Agents in ~/app save nothing."));
    assert_eq!(kb.run("app", &["history"]).0, 5);
    assert!(kb.ok("app", &["--vault", "Notes", "history"]).contains("work in app"));
    kb.ok("app", &["memory", "save-to", "--forget"]);
    kb.ok("app", &["memory", "save-to", "--any", "Work"]);
    kb.ends("a-5", "app");
    assert_eq!((kb.records("Notes"), kb.records("Work")), (1, 2));
}

#[test]
fn an_agent_hears_of_memory_only_while_its_on() {
    let kb = Setup::new();
    let start = || kb.hook("start", "app", json!({ "session_id": "a", "cwd": kb.path("app") }));
    assert_eq!(start(), "");
    kb.ok("app", &["memory", "on"]);
    let said = start();
    assert!(said.contains("kb recall") && !said.contains("kb history"), "{said}");
    kb.ok("app", &["memory", "on", "history"]);
    assert!(start().contains("kb history"));
    kb.ok("app", &["memory", "save-to", "none"]);
    assert_eq!(start(), "");
}

#[test]
fn speaking_up_needs_history() {
    let kb = Setup::new();
    let (code, _, err) = kb.run("app", &["memory", "on", "speak"]);
    assert!(code == 5 && err.contains("kb memory on history"), "{err}");
    kb.ok("app", &["memory", "on", "history"]);
    assert!(
        kb.ok("app", &["memory", "on", "speak"])
            .starts_with("Speak up is on for Notes.")
    );
    kb.ok("app", &["memory", "off", "history"]);
    assert!(kb.ok("app", &["memory"]).contains("speak up  off"));
}
