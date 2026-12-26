//! Remote mode: rb on one computer uses the reviews another keeps. Here
//! both are this one, with two rb homes: the host runs `rb web`, and the
//! remote side's rb reaches it with the host's token, as it would over an
//! SSH port forward.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde_json::{Value, json};

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    url: String,
    token: String,
    host: Option<Child>,
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(child) = &mut self.host {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Host,
    Remote,
    /// The remote side, without the host's token.
    NoToken,
}

impl World {
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("home")).unwrap();
        let mut world = World {
            _dir: dir,
            root,
            url: String::new(),
            token: String::new(),
            host: None,
        };
        let mut child = world
            .command(
                Side::Host,
                &world.root.clone(),
                &["web", "--port", "0", "--no-open", "--json"],
            )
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
        world.url = format!("http://127.0.0.1:{}", ready["port"]);
        world.host = Some(child);
        world.token = world
            .rb(Side::Host, &world.root.clone(), &["remote", "token"])
            .trim()
            .to_string();
        assert_eq!(world.token.len(), 64);
        world
    }

    fn command(&self, side: Side, dir: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_rb")).unwrap());
        command
            .env("HOME", self.root.join("home"))
            .env("RB_GITHUB_API", "off")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.root.join("home/.gitconfig"))
            .env("GIT_AUTHOR_NAME", "Ada")
            .env("GIT_AUTHOR_EMAIL", "ada@example.com")
            .env("GIT_COMMITTER_NAME", "Ada")
            .env("GIT_COMMITTER_EMAIL", "ada@example.com")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("RB_AGENT_SESSION")
            .env_remove("RB_AGENT_META")
            .env_remove("SSH_CONNECTION")
            .env_remove("CMUX_WORKSPACE_ID")
            .env_remove("CMUX_SURFACE_ID")
            .env_remove("CMUX_SOCKET_PATH")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .current_dir(dir)
            .args(args);
        match side {
            Side::Host => {
                command
                    .env("RB_HOME", self.root.join("host"))
                    .env_remove("RB_REMOTE")
                    .env_remove("RB_REMOTE_TOKEN");
            }
            Side::Remote | Side::NoToken => {
                command
                    .env("RB_HOME", self.root.join("remote"))
                    .env("RB_REMOTE", &self.url)
                    .env(
                        "RB_REMOTE_TOKEN",
                        if side == Side::Remote { &self.token } else { "wrong" },
                    );
            }
        }
        command
    }

    fn rb(&self, side: Side, dir: &Path, args: &[&str]) -> String {
        let out = self.command(side, dir, args).output().unwrap();
        assert!(
            out.status.success(),
            "rb {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn rb_in(&self, dir: &Path, args: &[&str], input: &str) -> String {
        let mut child = self
            .command(Side::Remote, dir, args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    fn fails(&self, side: Side, dir: &Path, args: &[&str]) -> String {
        let out = self.command(side, dir, args).output().unwrap();
        assert!(!out.status.success(), "rb {} should have failed", args.join(" "));
        String::from_utf8(out.stderr).unwrap()
    }

    fn json(&self, side: Side, dir: &Path, args: &[&str]) -> Value {
        let mut all = args.to_vec();
        all.push("--json");
        let text = self.rb(side, dir, &all);
        serde_json::from_str(&text).unwrap_or_else(|_| panic!("not JSON: {text}"))
    }

    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.root.join("home/.gitconfig"))
            .env("GIT_AUTHOR_NAME", "Ada")
            .env("GIT_AUTHOR_EMAIL", "ada@example.com")
            .env("GIT_COMMITTER_NAME", "Ada")
            .env("GIT_COMMITTER_EMAIL", "ada@example.com")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn write(&self, file: PathBuf, text: &str) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    /// A clone on the remote side of a repository both sides reach, on a
    /// branch with a commit of its own that isn't pushed yet.
    fn work(&self) -> PathBuf {
        let origin = self.root.join("origin/widgets.git");
        std::fs::create_dir_all(&origin).unwrap();
        self.git(&origin, &["init", "-q", "--bare", "-b", "main"]);
        let work = self.root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        self.git(&work, &["init", "-q", "-b", "main"]);
        self.git(&work, &["remote", "add", "origin", origin.to_str().unwrap()]);
        self.write(work.join("src/lib.rs"), "fn one() {}\nfn two() {}\nfn three() {}\n");
        self.write(work.join("README.md"), "# Widgets\n");
        self.git(&work, &["add", "-A"]);
        self.git(&work, &["commit", "-q", "-m", "main"]);
        self.git(&work, &["push", "-q", "origin", "main"]);
        self.git(&work, &["checkout", "-q", "-b", "feature/count"]);
        self.write(work.join("src/lib.rs"), "fn one() {}\nfn two() { 2 }\nfn three() {}\n");
        self.write(work.join("src/new.rs"), "fn new() {}\n");
        self.git(&work, &["add", "-A"]);
        self.git(&work, &["commit", "-q", "-m", "count"]);
        work
    }
}

#[test]
fn a_remote_computer_submits_its_branch_and_pulls_the_hosts_comments() {
    let world = World::new();
    let work = world.work();
    let origin = world.root.join("origin/widgets.git");

    // Not reachable without the host's token.
    let refused = world.fails(Side::NoToken, &work, &["ls"]);
    assert!(refused.contains("rb remote token"), "{refused}");

    // Submitting pushes the branch, and the host fetches that commit.
    let sha = world.git(&work, &["rev-parse", "HEAD"]);
    let submitted = world.json(
        Side::Remote,
        &work,
        &[
            "submit",
            "--title",
            "Count to two",
            "--no-description",
            "--meta",
            "session=remote-1",
        ],
    );
    assert_eq!(world.git(&origin, &["rev-parse", "feature/count"]), sha);
    let number = submitted["number"].as_u64().unwrap();
    assert_eq!(submitted["title"], "Count to two");
    let listed = world.json(Side::Host, &world.root, &["ls"]);
    let review = &listed["reviews"][0];
    assert_eq!(review["name"], "origin/widgets:feature/count");
    assert_eq!(review["number"], number);
    assert_eq!(review["opened_by"], "Ada");
    let folder = PathBuf::from(world.rb(Side::Host, &world.root, &["path", &number.to_string()]).trim());
    assert_eq!(world.git(&folder, &["rev-parse", "HEAD"]), sha);
    assert!(!folder.starts_with(&work));

    // What changed, from the remote side, by the branch it's on.
    let status = world.rb(Side::Remote, &work.join("src"), &["status"]);
    assert!(
        status.contains("M src/lib.rs") && status.contains("A src/new.rs"),
        "{status}"
    );

    // The person comments on the host; the remote agent pulls and answers.
    world.rb(
        Side::Host,
        &folder,
        &["comment", "src/lib.rs:2", "--as", "Jeff", "Why", "two?"],
    );
    let prompt = world.rb(Side::Remote, &work, &["pull"]);
    assert!(prompt.contains("Why two?"), "{prompt}");
    assert!(
        prompt.contains(work.to_str().unwrap()),
        "the prompt names the remote folder: {prompt}"
    );
    assert!(!prompt.contains(folder.to_str().unwrap()), "{prompt}");
    world.rb_in(
        &work,
        &["reply", "1", "--meta", "session=remote-1", "-"],
        "Two is the count.\n\nSee `two`.",
    );
    let gone = world.fails(Side::Remote, &work, &["resolve", "1"]);
    assert!(gone.contains("--reason"), "{gone}");
    world.rb(
        Side::Remote,
        &work,
        &["resolve", "1", "--reason", "Answered: two is the count."],
    );
    let comments = world.json(Side::Host, &folder, &["comments", "--all"]);
    let thread = &comments["comments"][0];
    assert_eq!(thread["resolved"], true);
    assert_eq!(thread["replies"][0]["author"], "Ada");
    assert_eq!(thread["replies"][0]["body"], "Two is the count.\n\nSee `two`.");
    assert_eq!(thread["replies"][0]["meta"]["session"], "remote-1");

    // Another commit and submit updates the same review.
    world.write(
        work.join("src/lib.rs"),
        "fn one() {}\nfn two() { 2 }\nfn three() { 3 }\n",
    );
    world.git(&work, &["commit", "-qam", "three"]);
    let again = world.json(Side::Remote, &work, &["submit"]);
    assert_eq!(again["number"], number);
    assert_eq!(
        world.git(&folder, &["rev-parse", "HEAD"]),
        world.git(&work, &["rev-parse", "HEAD"])
    );
    assert_eq!(
        world.json(Side::Host, &world.root, &["ls"])["reviews"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // A branch the host hasn't seen.
    world.git(&work, &["checkout", "-q", "-b", "other"]);
    let unknown = world.fails(Side::Remote, &work, &["comments"]);
    assert!(unknown.contains("other isn't on the host yet"), "{unknown}");
    // Named, it works from anywhere.
    let named = world.json(
        Side::Remote,
        &world.root,
        &["comments", "--all", "--in", &number.to_string()],
    );
    assert_eq!(named["comments"].as_array().unwrap().len(), 1);

    // rb remote says where it points.
    let said = world.rb(Side::Remote, &work, &["remote"]);
    assert!(said.contains(&world.url) && said.contains("1 reviews"), "{said}");
}

#[test]
fn a_remote_agents_mcp_tools_run_on_the_host() {
    let world = World::new();
    let work = world.work();
    let mut mcp = world
        .command(Side::Remote, &work, &["mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    let mut output = BufReader::new(mcp.stdout.take().unwrap());
    let mut ask = |id: u64, method: &str, params: Value| -> Value {
        let line = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(input, "{line}").unwrap();
        let mut answer = String::new();
        output.read_line(&mut answer).unwrap();
        serde_json::from_str(&answer).unwrap()
    };
    ask(
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "clientInfo": { "name": "copilot-cli" } }),
    );
    let call = |name: &str, arguments: Value| json!({ "name": name, "arguments": arguments });
    let submitted = ask(
        2,
        "tools/call",
        call(
            "submit_pull_request",
            json!({ "path": work, "title": "Count", "what": "It counts.", "why": "Asked for.", "approach": "By hand.", "tested": "No.", "meta": { "session": "cop-9" } }),
        ),
    );
    let result = &submitted["result"];
    assert_ne!(result["isError"], true, "{submitted}");
    let name = result["structuredContent"]["review"]["name"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(name, "origin/widgets:feature/count");

    world.rb(
        Side::Host,
        &world.root,
        &["comment", "src/lib.rs:2", "--in", &name, "--as", "Jeff", "Why?"],
    );
    let pulled = ask(3, "tools/call", call("pull_comments", json!({ "review": name })));
    let pulled = &pulled["result"]["structuredContent"];
    assert!(pulled["prompt"].as_str().unwrap().contains("Why?"), "{pulled}");
    assert_eq!(pulled["folder"], work.to_str().unwrap());

    let replied = ask(
        4,
        "tools/call",
        call(
            "add_comment",
            json!({ "review": name, "reply_to": 1, "body": "Because." }),
        ),
    );
    assert_ne!(replied["result"]["isError"], true, "{replied}");
    let comments = world.json(Side::Host, &world.root, &["comments", "--in", &name]);
    assert_eq!(comments["comments"][0]["replies"][0]["author"], "Copilot Cli");

    let local = ask(5, "tools/call", call("review_local", json!({ "path": work })));
    assert_eq!(local["result"]["isError"], true);
    drop(input);
    let _ = mcp.wait();
}

/// Stands in for ssh: runs the command here, in another home folder, and
/// notes the options it got.
#[cfg(unix)]
fn fake_ssh(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = root.join("fake-ssh");
    let there = root.join("there");
    std::fs::create_dir_all(&there).unwrap();
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
echo "$@" >> "{log}"
while [ $# -gt 0 ]; do
  case "$1" in
    -o|-R|-S|-O|-p) shift 2 ;;
    -*) shift ;;
    *) break ;;
  esac
done
shift
HOME="{there}" RB_HOME="{there}/.rb" exec sh -c "$*"
"#,
            log = root.join("ssh.log").display(),
            there = there.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

#[cfg(unix)]
#[test]
fn rb_ssh_puts_rb_there_points_it_here_and_forwards_the_port() {
    let world = World::new();
    let ssh = fake_ssh(&world.root);
    let port = world.url.rsplit(':').next().unwrap().to_string();
    let ran = world
        .command(
            Side::Host,
            &world.root,
            &[
                "ssh",
                "devbox",
                "--port",
                &port,
                "--remote-port",
                "7499",
                "--",
                "remote",
                "--json",
            ],
        )
        .env("RB_SSH", &ssh)
        .output()
        .unwrap();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    let said: Value = serde_json::from_slice(&ran.stdout).unwrap();
    assert_eq!(said["url"], "http://127.0.0.1:7499");
    let there = world.root.join("there");
    assert!(there.join(".local/bin/rb").exists());
    let settings = std::fs::read_to_string(there.join(".rb/remote.json")).unwrap();
    assert!(settings.contains(&world.token), "the token went along");
    let log = std::fs::read_to_string(world.root.join("ssh.log")).unwrap();
    assert!(
        log.contains(&format!("-R 127.0.0.1:7499:127.0.0.1:{port} devbox")),
        "{log}"
    );
    assert!(
        !log.contains(&world.token),
        "the token isn't on the command line: {log}"
    );
    // Once there, the same version stays.
    let again = world
        .command(
            Side::Host,
            &world.root,
            &["ssh", "devbox", "--port", &port, "--", "remote", "off"],
        )
        .env("RB_SSH", &ssh)
        .output()
        .unwrap();
    assert!(again.status.success(), "{}", String::from_utf8_lossy(&again.stderr));
    assert!(!String::from_utf8_lossy(&again.stderr).contains("Putting rb"));
}
