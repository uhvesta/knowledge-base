//! Where a vault comes from: a folder here, a name in this computer's list
//! of vaults, or another computer's `kb serve` over HTTP. Also the
//! settings and the plugin switch that hold for every vault.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use serde_json::Value;

/// One computer: its own list of vaults, and its own home folder.
struct Computer {
    home: tempfile::TempDir,
}

struct Run {
    code: i32,
    stdout: Vec<u8>,
    stderr: String,
}

impl Run {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}{}", String::from_utf8_lossy(&self.stdout), self.stderr))
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
}

impl Computer {
    fn new() -> Computer {
        Computer {
            home: tempfile::tempdir().unwrap(),
        }
    }

    fn command(&self, dir: &Path, args: &[&str]) -> Command {
        let mut cmd = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_kb")).unwrap());
        cmd.args(args)
            .current_dir(dir)
            .env("HOME", self.home.path())
            .env("USERPROFILE", self.home.path())
            .env("KB_HOME", self.home.path().join("kb"))
            .env("KB_AGENT_CLI_PATH", self.home.path().join("no-agent-commands"))
            .env("XDG_CONFIG_HOME", self.home.path().join(".config"))
            .env("AGENT_SETUP_VSCODE_CONFIG", self.home.path().join(".vscode-config"))
            .env("HOSTNAME", "test")
            .env_remove("KB_AGENT")
            .env_remove("KB_VAULT")
            .env_remove("KB_TOKEN")
            .env_remove("KB_SERVE_TOKEN");
        cmd
    }

    fn run(&self, dir: &Path, args: &[&str], stdin: &[u8]) -> Run {
        let mut child = self
            .command(dir, args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(stdin).unwrap();
        drop(input);
        let out = child.wait_with_output().unwrap();
        Run {
            code: out.status.code().unwrap_or(-1),
            stdout: out.stdout,
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    fn ok(&self, dir: &Path, args: &[&str]) -> Value {
        let run = self.run(dir, args, b"");
        assert_eq!(run.code, 0, "kb {args:?}: {}", run.stderr);
        run.json()
    }
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `kb serve` on `vault`, and its address and token.
fn serve(computer: &Computer, vault: &Path) -> (Running, String, String) {
    let child = computer
        .command(vault, &["serve", "--port", "0", "--json"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut running = Running(child);
    let mut stdout = BufReader::new(running.0.stdout.take().unwrap());
    let mut printed = String::new();
    let started: Value = loop {
        assert!(stdout.read_line(&mut printed).unwrap() > 0, "kb serve exited");
        if let Ok(value) = serde_json::from_str(&printed) {
            break value;
        }
    };
    let addr = started["address"].as_str().unwrap().to_string();
    let token = started["token"].as_str().unwrap().to_string();
    (running, format!("http://{addr}"), token)
}

#[test]
fn vaults_are_known_by_name_and_the_default_opens_from_anywhere() {
    let pc = Computer::new();
    let folders = tempfile::tempdir().unwrap();
    let work = folders.path().join("work");
    let ideas = folders.path().join("ideas");
    for dir in [&work, &ideas] {
        std::fs::create_dir(dir).unwrap();
        assert_eq!(pc.run(dir, &["init"], b"").code, 0);
    }
    pc.ok(&work, &["new", "Roadmap", "--json"]);
    pc.ok(&ideas, &["new", "Someday", "--json"]);

    let vaults = pc.ok(folders.path(), &["vaults", "--json"]);
    let names: Vec<&str> = vaults
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 2);
    assert!(names.contains(&"work") && names.contains(&"ideas"), "{vaults}");

    // Outside a vault, and with no default, kb says what to do.
    let outside = tempfile::tempdir().unwrap();
    let run = pc.run(outside.path(), &["ls", "--json"], b"");
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert!(run.stderr.contains("kb vaults default"), "{}", run.stderr);

    // By name, from anywhere.
    let listed = pc.ok(outside.path(), &["--vault", "ideas", "ls", "--json"]);
    assert!(listed.to_string().contains("Someday"));

    // The default, from anywhere.
    pc.ok(outside.path(), &["vaults", "default", "work", "--json"]);
    let listed = pc.ok(outside.path(), &["ls", "--json"]);
    assert!(listed.to_string().contains("Roadmap"), "{listed}");
    // Inside another vault, that vault still wins.
    let listed = pc.ok(&ideas, &["ls", "--json"]);
    assert!(listed.to_string().contains("Someday"), "{listed}");

    let renamed = pc.ok(outside.path(), &["vaults", "rename", "work", "job", "--json"]);
    assert_eq!(renamed["name"], "job");
    let me = pc.ok(outside.path(), &["whoami", "--json"]);
    assert_eq!(me["vault_name"], "job");
    assert_eq!(me["provider"], "folder");

    pc.ok(outside.path(), &["vaults", "rm", "ideas", "--json"]);
    let run = pc.run(outside.path(), &["--vault", "ideas", "ls", "--json"], b"");
    assert_ne!(run.code, 0);
    // Forgetting a vault leaves its notes.
    assert!(ideas.join("someday.md").is_file());
}

#[test]
fn to_dos_switch_off_for_every_vault_at_once() {
    let pc = Computer::new();
    let vault = tempfile::tempdir().unwrap();
    let v = vault.path();
    assert_eq!(pc.run(v, &["init"], b"").code, 0);
    pc.ok(v, &["new", "Launch", "--json"]);
    pc.ok(v, &["todo", "add", "Launch", "Write", "the", "post", "--json"]);

    let settings = pc.ok(v, &["config", "--json"]);
    assert_eq!(settings["todos"], true, "{settings}");
    let settings = pc.ok(v, &["config", "todos", "off", "--json"]);
    assert_eq!(settings["todos"], false, "{settings}");

    let run = pc.run(v, &["todo", "add", "Launch", "More", "--json"], b"");
    assert_ne!(run.code, 0);
    assert!(run.stderr.contains("kb config todos on"), "{}", run.stderr);
    // The list is still in the note, out of sight.
    let text = std::fs::read_to_string(v.join("launch.md")).unwrap();
    assert!(text.contains("Write the post"));

    pc.ok(v, &["config", "todos", "on", "--json"]);
    pc.ok(v, &["todo", "add", "Launch", "More", "--json"]);

    let run = pc.run(v, &["config", "colour", "blue", "--json"], b"");
    assert_ne!(run.code, 0);
}

#[test]
fn the_plugin_turns_off_and_on_in_one_command() {
    let pc = Computer::new();
    let dir = pc.home.path();
    std::fs::create_dir(dir.join(".claude")).unwrap();
    std::fs::create_dir_all(dir.join("no-agent-commands")).unwrap();
    pc.ok(dir, &["install-skills", "--json"]);
    let skill = dir.join(".claude/plugins/knowledge-base/skills/kb/SKILL.md");
    assert!(skill.is_file());

    let off = pc.ok(dir, &["plugin", "off", "--json"]);
    assert_eq!(off["plugin"], "off", "{off}");
    assert!(!skill.exists());
    // Its hook does nothing while it's off, even in a session that
    // loaded it before.
    let input = br#"{"session_id":"s","transcript_path":"/nonexistent","stop_hook_active":false}"#;
    let run = pc.run(dir, &["hook", "stop"], input);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.is_empty(), "{}", run.text());

    let status = pc.ok(dir, &["plugin", "--json"]);
    assert_eq!(status["plugin"], "off");

    let on = pc.ok(dir, &["plugin", "on", "--json"]);
    assert_eq!(on["plugin"], "on", "{on}");
    assert!(skill.is_file());
}

#[test]
fn a_vault_on_another_computer_works_like_one_here() {
    // The computer with the vault, and its server.
    let host = Computer::new();
    let vault = tempfile::tempdir().unwrap();
    assert_eq!(host.run(vault.path(), &["init"], b"").code, 0);
    host.ok(vault.path(), &["new", "Shared plan", "--json"]);
    let (_server, url, token) = serve(&host, vault.path());

    // Another computer, in a folder that is no vault.
    let laptop = Computer::new();
    let here = tempfile::tempdir().unwrap();
    let h = here.path();

    // Without the token, it says how to add one.
    let run = laptop.run(h, &["--vault", &url, "ls", "--json"], b"");
    assert_ne!(run.code, 0);
    assert!(run.stderr.contains("--token"), "{}", run.stderr);

    let added = laptop.run(
        h,
        &[
            "vaults",
            "add",
            &url,
            "--name",
            "desk",
            "--token",
            "-",
            "--default",
            "--json",
        ],
        token.as_bytes(),
    );
    assert_eq!(added.code, 0, "{}", added.stderr);
    assert_eq!(added.json()["name"], "desk");
    // The token isn't shown back.
    assert!(!added.text().contains(&token));

    let me = laptop.ok(h, &["whoami", "--json"]);
    assert_eq!(me["provider"], "http");
    assert_eq!(me["vault_name"], "desk");

    // Every command runs the same: reads, writes, stdin and files.
    let listed = laptop.ok(h, &["ls", "--json"]);
    assert!(listed.to_string().contains("Shared plan"), "{listed}");
    let made = laptop.ok(h, &["--agent", "claude-code", "new", "From the laptop", "--json"]);
    assert_eq!(made["note"]["path"], "from-the-laptop.md", "{made}");
    assert!(vault.path().join("from-the-laptop.md").is_file());

    // A big body: packed on the way there.
    let big: String = (0..30_000).map(|i| format!("step {i} of the plan\n")).collect();
    let run = laptop.run(
        h,
        &[
            "note",
            "append",
            "Shared plan",
            "--section",
            "Steps",
            "--body",
            "-",
            "--json",
        ],
        big.as_bytes(),
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    let text = std::fs::read_to_string(vault.path().join("shared-plan.md")).unwrap();
    assert!(text.contains("step 29999 of the plan"));
    // And on the way back.
    let shown = laptop.ok(h, &["show", "Shared plan", "--json"]);
    assert!(shown.to_string().contains("step 29999 of the plan"));

    // A file here, attached there.
    std::fs::write(h.join("fix.diff"), "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n").unwrap();
    let run = laptop.run(h, &["attach", "Shared plan", "fix.diff", "--json"], b"");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(vault.path().join(".kb").exists());
    let listed = laptop.ok(h, &["attachments", "Shared plan", "--json"]);
    assert!(listed.to_string().contains("fix.diff"), "{listed}");
    // And back out to a file here.
    let out = h.join("copy.diff");
    let run = laptop.run(
        h,
        &["attachments", "Shared plan", "fix.diff", "--out", out.to_str().unwrap()],
        b"",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        std::fs::read_to_string(h.join("fix.diff")).unwrap()
    );

    // Who made each change is kept, as on the laptop.
    let log = laptop.ok(h, &["log", "From the laptop", "--json"]);
    assert!(log.to_string().contains("agent:claude-code via cli:test"), "{log}");

    // Errors come back with their own exit code.
    let run = laptop.run(h, &["show", "No such note", "--json"], b"");
    assert_eq!(run.code, 2, "{}", run.stderr);
    let error: Value = serde_json::from_str(&run.stderr).unwrap();
    assert_eq!(error["error"]["code"], "not_found");

    // Commands about a computer stay on it.
    let run = laptop.run(h, &["--vault", &url, "init"], b"");
    assert_ne!(run.code, 0);
    let run = laptop.run(h, &["serve", "--port", "0"], b"");
    assert_ne!(run.code, 0);
    assert!(run.stderr.contains("Run it on that computer"), "{}", run.stderr);
}
