//! rb against a repository on disk that has pull request refs the way
//! GitHub's do, so nothing here needs the network.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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

    fn rb_bin() -> PathBuf {
        std::path::absolute(env!("CARGO_BIN_EXE_rb")).unwrap()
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
            // kb isn't installed here; rb goes on without it.
            .env("PATH", path_without_kb());
    }

    fn rb(&self, dir: &Path, args: &[&str]) -> String {
        let mut command = Command::new(World::rb_bin());
        self.env(&mut command);
        let out = command.current_dir(dir).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "rb {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn rb_fails(&self, dir: &Path, args: &[&str]) -> String {
        let mut command = Command::new(World::rb_bin());
        self.env(&mut command);
        let out = command.current_dir(dir).args(args).output().unwrap();
        assert!(!out.status.success(), "rb {} should have failed", args.join(" "));
        String::from_utf8(out.stderr).unwrap()
    }

    fn json(&self, dir: &Path, args: &[&str]) -> Value {
        let mut all = args.to_vec();
        all.push("--json");
        serde_json::from_str(&self.rb(dir, &all)).unwrap()
    }

    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let mut command = Command::new("git");
        self.env(&mut command);
        let out = command.current_dir(dir).args(args).output().unwrap();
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

    /// A repository with `main`, and a branch for each pull request,
    /// published under refs/pull/N/head as GitHub publishes them.
    fn origin(&self) -> PathBuf {
        let origin = self.root.join("widgets");
        std::fs::create_dir_all(&origin).unwrap();
        self.git(&origin, &["init", "-q", "-b", "main"]);
        let long = "a line that makes the file long enough to be seen as renamed\n".repeat(8);
        self.write(origin.join("keep.txt"), "kept\n");
        self.write(origin.join("change.txt"), "before\n");
        self.write(origin.join("gone.txt"), "deleted in the pull request\n");
        self.write(origin.join("old/name.txt"), &long);
        self.write(origin.join("dir/only.txt"), "the folder's only file\n");
        self.git(&origin, &["add", "-A"]);
        self.git(&origin, &["commit", "-q", "-m", "main"]);

        self.git(&origin, &["checkout", "-q", "-b", "seven"]);
        self.write(origin.join("change.txt"), "after\n");
        self.write(origin.join("new.txt"), "brand new\n");
        std::fs::remove_file(origin.join("gone.txt")).unwrap();
        std::fs::remove_dir_all(origin.join("dir")).unwrap();
        std::fs::create_dir_all(origin.join("new")).unwrap();
        std::fs::rename(origin.join("old/name.txt"), origin.join("new/name.txt")).unwrap();
        self.git(&origin, &["add", "-A"]);
        self.git(&origin, &["commit", "-q", "-m", "seven"]);
        self.git(&origin, &["update-ref", "refs/pull/7/head", "seven"]);

        self.git(&origin, &["checkout", "-q", "main"]);
        self.git(&origin, &["checkout", "-q", "-b", "eight"]);
        std::fs::remove_file(origin.join("gone.txt")).unwrap();
        self.git(&origin, &["add", "-A"]);
        self.git(&origin, &["commit", "-q", "-m", "eight"]);
        self.git(&origin, &["update-ref", "refs/pull/8/head", "eight"]);
        self.git(&origin, &["checkout", "-q", "main"]);
        origin
    }
}

fn path_without_kb() -> String {
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|dir| !dir.join("kb").exists())
        .map(|d| d.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(":")
}

fn files(status: &Value) -> Vec<(String, String)> {
    status["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["path"].as_str().unwrap().to_string(),
                f["status"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn pair(path: &str, status: &str) -> (String, String) {
    (path.to_string(), status.to_string())
}

#[test]
fn a_pull_request_is_checked_out_with_its_changes_marked_and_seen_files_cleared() {
    let world = World::new();
    let origin = world.origin();
    let remote = format!("file://{}", origin.display());
    let anywhere = world.root.join("home");

    let status = world.json(&anywhere, &["pr", "7", "--repo", "acme/widgets", "--remote", &remote]);
    assert_eq!(
        files(&status),
        vec![
            pair("change.txt", "modified"),
            pair("dir/only.txt", "deleted"),
            pair("gone.txt", "deleted"),
            pair("new.txt", "added"),
            pair("new/name.txt", "renamed"),
        ]
    );
    let renamed = &status["files"][4];
    assert_eq!(renamed["from"], "old/name.txt");
    assert_eq!(status["review"]["name"], "acme/widgets#7");
    assert_eq!(status["review"]["base"], "main", "it measures from the default branch");

    let checkout = PathBuf::from(status["review"]["path"].as_str().unwrap());
    assert_eq!(checkout, world.root.join("rb/checkouts/acme-widgets/pr-7"));
    assert_eq!(std::fs::read_to_string(checkout.join("change.txt")).unwrap(), "after\n");

    // Deleted files are back, read-only, where the tree would show them,
    // and git doesn't count them as new.
    assert_eq!(status["files"][2]["ghost"], true);
    let ghost = checkout.join("gone.txt");
    assert_eq!(
        std::fs::read_to_string(&ghost).unwrap(),
        "deleted in the pull request\n"
    );
    assert!(std::fs::metadata(&ghost).unwrap().permissions().readonly());
    assert!(checkout.join("dir/only.txt").exists());
    assert_eq!(world.git(&checkout, &["status", "--porcelain"]), "");

    // The base of any file, a renamed one's from its old path.
    assert_eq!(world.rb(&checkout, &["base", "change.txt"]), "before\n");
    assert!(
        world
            .rb(&checkout.join("new"), &["base", "name.txt"])
            .starts_with("a line")
    );
    assert!(world.rb_fails(&checkout, &["base", "new.txt"]).contains("it's new"));

    // Clearing a deleted file takes its ghost away, and its folder with it.
    let cleared = world.json(&checkout, &["clear", "gone.txt", "dir"]);
    assert_eq!(cleared["cleared"], 2);
    assert!(!ghost.exists());
    assert!(!checkout.join("dir").exists());
    let status = world.json(&checkout, &["status"]);
    assert_eq!(status["seen"], 2);
    assert_eq!(files(&status).len(), 3);
    assert_eq!(files(&world.json(&checkout, &["status", "--all"])).len(), 5);

    // A file seen and then changed again is marked again.
    world.rb(&checkout, &["clear", "change.txt"]);
    assert!(!files(&world.json(&checkout, &["status"])).contains(&pair("change.txt", "modified")));
    std::fs::write(checkout.join("change.txt"), "after, and then some\n").unwrap();
    assert!(files(&world.json(&checkout, &["status"])).contains(&pair("change.txt", "modified")));

    // Undo brings the ghost back.
    world.rb(&checkout, &["clear", "--undo", "gone.txt"]);
    assert!(ghost.exists());

    // A second pull request shares the clone; both are listed.
    let eight = world.json(&anywhere, &["pr", "acme/widgets#8", "--remote", &remote]);
    assert_eq!(files(&eight), vec![pair("gone.txt", "deleted")]);
    let eight_path = PathBuf::from(eight["review"]["path"].as_str().unwrap());
    assert!(eight_path.join("gone.txt").exists());
    let repos: Vec<_> = std::fs::read_dir(world.root.join("rb/repos/acme")).unwrap().collect();
    assert_eq!(repos.len(), 1, "one clone for the repository");
    let list = world.json(&anywhere, &["ls"]);
    assert_eq!(list["reviews"].as_array().unwrap().len(), 2);
    assert_eq!(
        world.rb(&anywhere, &["path", "8"]).trim(),
        eight_path.display().to_string()
    );

    // Removing 7 keeps 8's ghost out of git, though they share info/exclude.
    world.rb(&anywhere, &["rm", "7"]);
    assert!(!checkout.exists());
    assert_eq!(world.git(&eight_path, &["status", "--porcelain"]), "");
    assert!(world.rb_fails(&anywhere, &["path", "7"]).contains("No review"));

    // Checking it out again brings it back up to date.
    world.rb(&anywhere, &["pr", "8", "--repo", "acme/widgets", "--remote", &remote]);
    assert_eq!(world.json(&anywhere, &["ls"])["reviews"].as_array().unwrap().len(), 1);
}

#[test]
fn a_repository_of_your_own_is_reviewed_against_its_branch() {
    let world = World::new();
    let origin = world.origin();
    let mine = world.root.join("mine");
    world.git(
        &world.root,
        &["clone", "-q", origin.to_str().unwrap(), mine.to_str().unwrap()],
    );
    world.git(&mine, &["checkout", "-q", "-b", "work"]);
    world.write(mine.join("keep.txt"), "kept, and changed in a commit\n");
    world.git(&mine, &["commit", "-qam", "work"]);
    world.write(mine.join("change.txt"), "changed, not committed\n");
    world.write(mine.join("scratch.txt"), "not added yet\n");
    std::fs::remove_file(mine.join("gone.txt")).unwrap();

    let status = world.json(&mine.join("old"), &["local"]);
    assert_eq!(status["review"]["base"], "origin/HEAD");
    assert_eq!(status["review"]["local"], true);
    assert_eq!(
        files(&status),
        vec![
            pair("change.txt", "modified"),
            pair("gone.txt", "deleted"),
            pair("keep.txt", "modified"),
            pair("scratch.txt", "added"),
        ]
    );
    // Your own deletion stays deleted: rb writes nothing into your work.
    assert!(!mine.join("gone.txt").exists());

    world.rb(&mine, &["clear"]);
    assert!(files(&world.json(&mine, &["status"])).is_empty());

    // Outside any review, editors get an empty answer, not an error.
    let none = world.json(&world.root.join("home"), &["status"]);
    assert_eq!(none["review"], Value::Null);
    world.rb(&world.root, &["rm", "mine"]);
    assert!(
        mine.join("change.txt").exists(),
        "removing a local review keeps the repository"
    );
}

#[test]
fn an_agent_submits_a_pull_request_and_links_to_it() {
    let world = World::new();
    let origin = world.origin();
    let mine = world.root.join("mine");
    world.git(
        &world.root,
        &["clone", "-q", origin.to_str().unwrap(), mine.to_str().unwrap()],
    );
    world.git(&mine, &["checkout", "-q", "-b", "retry"]);
    world.write(mine.join("keep.txt"), "kept, and retried\n");
    world.git(&mine, &["commit", "-qam", "retry"]);

    // A pull request checked out first takes number 1.
    world.rb(
        &world.root,
        &["pr", "acme/widgets#8", "--remote", origin.to_str().unwrap()],
    );
    // It says what the change is about, in the same sections every time.
    let refused = world.rb_fails(&mine, &["submit", "--title", "Retry", "--what", "It retries."]);
    assert!(
        refused.contains("- why: ") && refused.contains("- tested: "),
        "{refused}"
    );
    assert!(!refused.contains("- what: "), "{refused}");
    let opened = world.json(
        &mine,
        &[
            "submit",
            "--title",
            "Retry failed copies",
            "--what",
            "Retries **twice**.",
            "--why",
            "Drives fail.",
            "--approach",
            "- Start at keep.txt",
            "--tradeoffs",
            "None",
            "--tested",
            "Nothing yet, by hand.",
            "--as",
            "Claude",
        ],
    );
    assert_eq!(opened["number"], 2);
    assert_eq!(opened["title"], "Retry failed copies");
    assert_eq!(opened["opened_by"], "Claude");
    assert_eq!(opened["link"], "http://localhost:7420/local/mine/pull/2");
    assert!(opened["opened_at"].as_u64().unwrap() > 0);

    // Submitting again updates it and keeps its number.
    let again = world.json(&mine, &["submit", "--title", "Retry failed copies, twice"]);
    assert_eq!(again["number"], 2);
    assert_eq!(again["title"], "Retry failed copies, twice");
    assert_eq!(
        again["opened_by"], "Claude",
        "the opener stays when nobody new is named"
    );
    let context = world.json(&mine, &["context"]);
    let description = &context["context"][0]["body"];
    assert_eq!(
        description,
        "**What:** Retries **twice**.\n\n**Why:** Drives fail.\n\n**Approach:**\n- Start at keep.txt\n\n**Tested:** Nothing yet, by hand."
    );
    // One section is brought up to date by itself.
    world.json(&mine, &["submit", "--tested", "The unit tests."]);
    let context = world.json(&mine, &["context"]).to_string();
    assert!(context.contains("**Tested:** The unit tests.") && context.contains("Drives fail."));

    // Links, by number, #number, a link rb printed or the folder.
    assert_eq!(
        world.rb(&world.root, &["link", "2"]).trim(),
        "http://localhost:7420/local/mine/pull/2"
    );
    assert_eq!(
        world.rb(&world.root, &["link", "#2"]).trim(),
        "http://localhost:7420/local/mine/pull/2"
    );
    assert_eq!(
        world.rb(&mine, &["link", "--file", "keep.txt", "--line", "1"]).trim(),
        "http://localhost:7420/local/mine/pull/2/files#keep.txt:1"
    );
    assert_eq!(
        world
            .rb(&world.root, &["path", "http://localhost:7420/pull/2/files"])
            .trim(),
        mine.to_str().unwrap()
    );
    // owner/repo#8 is still the pull request on GitHub.
    assert_eq!(
        world.rb(&world.root, &["link", "acme/widgets#8"]).trim(),
        "http://localhost:7420/acme/widgets/pull/1"
    );
    let listed = world.rb(&world.root, &["ls"]);
    assert!(listed.contains("#1 acme/widgets#8"), "{listed}");
    assert!(listed.contains("#2 mine  Retry failed copies, twice"), "{listed}");

    // Numbers aren't given twice.
    world.rb(&world.root, &["rm", "2"]);
    let back = world.json(&mine, &["submit", "--title", "Again", "--no-description"]);
    assert_eq!(back["number"], 3);
}

#[test]
fn an_agent_checks_a_pull_request_out_over_mcp() {
    let world = World::new();
    let origin = world.origin();
    let remote = format!("file://{}", origin.display());
    let mut command = Command::new(World::rb_bin());
    world.env(&mut command);
    let mut child = command
        .arg("mcp")
        .current_dir(world.root.join("home"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let calls = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"Claude Code"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"checkout_pr","arguments":{"pr":"acme/widgets#7","remote":remote}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"base_file","arguments":{"review":"7","path":"change.txt"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"mark_seen","arguments":{"review":"acme/widgets#7","paths":["new.txt"]}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"list_reviews","arguments":{}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"review_status","arguments":{"review":"99"}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"add_comment","arguments":{"review":"7","path":"change.txt","line":1,"body":"Changed on purpose?"}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"add_comment","arguments":{"review":"7","reply_to":1,"body":"Yes."}}}),
        json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"resolve_comment","arguments":{"review":"7","id":1,"reason":"Answered: the change was on purpose.","meta":{"session":"cc-42","tool":"Claude Code"}}}}),
        json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"list_comments","arguments":{"review":"7","all":true}}}),
    ];
    let mut stdin = child.stdin.take().unwrap();
    for call in &calls {
        writeln!(stdin, "{call}").unwrap();
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    let answers: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(answers.len(), 11, "the notification gets no answer");
    assert_eq!(answers[0]["result"]["serverInfo"]["name"], "rb");
    assert_eq!(answers[1]["result"]["tools"].as_array().unwrap().len(), 24);
    let checked = &answers[2]["result"]["structuredContent"];
    // A pull request checked out gets rb's own number, and a link to it.
    assert_eq!(checked["review"]["number"], 1);
    assert_eq!(checked["review"]["link"], "http://localhost:7420/acme/widgets/pull/1");
    assert_eq!(files(checked).len(), 5);
    assert_eq!(answers[3]["result"]["structuredContent"]["text"], "before\n");
    assert_eq!(answers[4]["result"]["structuredContent"]["marked"], 1);
    assert_eq!(answers[5]["result"]["structuredContent"]["reviews"][0]["open"], 4);
    assert_eq!(answers[6]["result"]["isError"], true);
    // The agent's comments carry its own name.
    let comment = &answers[10]["result"]["structuredContent"]["comments"][0];
    assert_eq!(comment["author"], "Claude Code");
    assert_eq!(comment["body"], "Changed on purpose?");
    assert_eq!(comment["replies"][0]["body"], "Yes.");
    assert_eq!(comment["resolved"], true);
    // Resolving says why, as the thread's last message, tagged with the session.
    assert_eq!(comment["replies"][1]["body"], "Answered: the change was on purpose.");
    assert_eq!(comment["replies"][1]["resolves"], true);
    assert_eq!(comment["replies"][1]["meta"]["session"], "cc-42");
}

#[test]
fn pull_hands_an_agent_the_open_comments_to_answer() {
    let world = World::new();
    let origin = world.origin();
    let mine = world.root.join("mine");
    world.git(
        &world.root,
        &["clone", "-q", origin.to_str().unwrap(), mine.to_str().unwrap()],
    );
    world.write(mine.join("change.txt"), "one\ntwo\nthree\nfour\nfive\nsix\n");
    world.rb(&mine, &["local"]);

    assert_eq!(world.rb(&mine, &["pull"]), "mine has no open review comments.\n");

    world.rb(&mine, &["comment", "change.txt:4", "Why", "four?", "--as", "Jeff"]);
    world.rb(&mine, &["comment", "change.txt:1", "Rename", "this", "--as", "Jeff"]);
    world.rb(
        &mine,
        &[
            "comment",
            "change.txt:1",
            "--base",
            "Was",
            "this",
            "needed?",
            "--as",
            "Jeff",
        ],
    );
    world.rb(
        &mine,
        &["reply", "1", "Because", "of", "the", "count", "--as", "Claude"],
    );
    world.rb(&mine, &["resolve", "2", "--reviewer"]);

    let prompt = world.rb(&mine, &["pull"]);
    assert!(
        prompt.starts_with("Here are the 2 open review comments on mine"),
        "{prompt}"
    );
    assert!(prompt.contains("If it's a question, answer it."), "{prompt}");
    assert!(prompt.contains("rb reply ID --in 'mine'"), "{prompt}");
    assert!(prompt.contains("you may resolve it with a short reason"), "{prompt}");
    // The comment with the code around its line and its thread so far.
    assert!(
        prompt.contains(
            "## Comment 1 on change.txt line 4\n\n```\n 2 | two\n 3 | three\n>4 | four\n 5 | five\n 6 | six\n```\n\n> Jeff: Why four?\n> Claude: Because of the count\n"
        ),
        "{prompt}"
    );
    // A comment on a removed line shows the old version of the file.
    assert!(
        prompt.contains("## Comment 3 on change.txt line 1, in the old version of the file\n\n```\n>1 | before\n```"),
        "{prompt}"
    );
    // Resolved ones stay out.
    assert!(!prompt.contains("Rename this"), "{prompt}");

    assert_eq!(world.rb(&mine, &["comments", "--prompt"]), prompt);
    let pulled = world.json(&mine, &["pull"]);
    assert_eq!(pulled["review"], "mine");
    assert_eq!(pulled["prompt"].as_str().unwrap().trim_end(), prompt.trim_end());
    assert_eq!(pulled["comments"].as_array().unwrap().len(), 2);
    // Pulling resolves nothing.
    assert_eq!(
        world.json(&mine, &["comments"])["comments"].as_array().unwrap().len(),
        2
    );
}

#[test]
fn an_agent_reviews_its_own_change_and_pull_gives_back_what_the_reviewer_kept() {
    let world = World::new();
    let origin = world.origin();
    let mine = world.root.join("mine");
    world.git(
        &world.root,
        &["clone", "-q", origin.to_str().unwrap(), mine.to_str().unwrap()],
    );
    world.write(mine.join("change.txt"), "one\ntwo\nthree\nfour\n");
    world.rb(&mine, &["local"]);

    let ask = world.rb(&mine, &["review", "--self"]);
    assert!(ask.starts_with("Review your own change in mine"), "{ask}");
    assert!(ask.contains("--self-review --in 'mine'"), "{ask}");
    assert!(ask.contains("Don't change any code"), "{ask}");

    let comment = |line: &str, text: &str| world.rb(&mine, &["comment", line, text, "--self-review", "--as", "Claude"]);
    comment("change.txt:1", "Off by one?");
    comment("change.txt:2", "Unclear name");
    comment("change.txt:3", "Missing test");
    comment("change.txt:4", "Not needed");
    world.rb(&mine, &["comment", "change.txt:4", "Mine", "--as", "Jeff"]);

    // Nothing from the self-review comes back until the reviewer looks.
    let prompt = world.rb(&mine, &["pull"]);
    assert!(
        prompt.starts_with("Here is the 1 open review comment on mine"),
        "{prompt}"
    );
    assert!(
        prompt.contains("4 comments from a self-review are still waiting for the reviewer"),
        "{prompt}"
    );
    assert!(!prompt.contains("Off by one?"), "{prompt}");
    let listed = world.rb(&mine, &["comments"]);
    assert!(listed.contains("[new, self-review, waiting for you]"), "{listed}");
    // Acking a thread takes it off the new count, and undo puts it back.
    world.rb(&mine, &["ack", "2"]);
    let listed = world.rb(&mine, &["comments"]);
    assert!(
        listed.contains("2 change.txt:2 [self-review, waiting for you]"),
        "{listed}"
    );
    world.rb(&mine, &["ack", "2", "--undo"]);
    assert!(
        world
            .rb(&mine, &["comments"])
            .contains("2 change.txt:2 [new, self-review")
    );

    world.rb(&mine, &["accept", "1"]);
    world.rb(&mine, &["dismiss", "4"]);
    // An answer from the reviewer brings it back too.
    world.rb(&mine, &["reply", "2", "Call", "it", "tries", "--as", "Jeff"]);
    // The agent answering itself doesn't.
    world.rb(&mine, &["reply", "3", "Still", "true", "--as", "Claude"]);
    // Only self-review comments take a verdict.
    assert!(
        world
            .rb_fails(&mine, &["accept", "5"])
            .contains("isn't from a self-review")
    );

    let prompt = world.rb(&mine, &["pull"]);
    assert!(
        prompt.starts_with("Here are the 3 open review comments on mine"),
        "{prompt}"
    );
    assert!(
        prompt.contains("## Comment 1 on change.txt line 1, from your self-review, accepted by the reviewer"),
        "{prompt}"
    );
    assert!(
        prompt.contains("## Comment 2 on change.txt line 2, from your self-review, answered by the reviewer"),
        "{prompt}"
    );
    assert!(prompt.contains("> Jeff: Call it tries"), "{prompt}");
    assert!(
        prompt.contains("1 comment from a self-review is still waiting"),
        "{prompt}"
    );
    assert!(!prompt.contains("Not needed"), "dismissed: {prompt}");
    assert!(!prompt.contains("Missing test"), "{prompt}");
    assert_eq!(world.json(&mine, &["pull"])["comments"].as_array().unwrap().len(), 3);

    // Taking the call back puts it back to waiting.
    world.rb(&mine, &["accept", "1", "--undo"]);
    assert!(!world.rb(&mine, &["pull"]).contains("Off by one?"));
}

#[test]
fn a_comment_covers_several_lines_and_a_review_carries_context() {
    let world = World::new();
    let origin = world.origin();
    let mine = world.root.join("mine");
    world.git(
        &world.root,
        &["clone", "-q", origin.to_str().unwrap(), mine.to_str().unwrap()],
    );
    world.write(mine.join("change.txt"), "one\ntwo\nthree\nfour\nfive\nsix\n");
    world.write(mine.join("NOTES.md"), "# Plan\nRetry at most 3 times.\n");
    world.rb(&mine, &["local"]);

    // Markdown with line breaks comes in on stdin.
    let mut command = Command::new(World::rb_bin());
    world.env(&mut command);
    let mut child = command
        .current_dir(&mine)
        .args(["comment", "change.txt:2-4", "-", "--as", "Jeff"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"Should these **three** go?\n\n- two\n- four\n")
        .unwrap();
    assert!(child.wait().unwrap().success());

    let list = world.json(&mine, &["comments"]);
    let c = &list["comments"][0];
    assert_eq!((c["from"].as_u64(), c["line"].as_u64()), (Some(2), Some(4)));
    assert_eq!(c["body"], "Should these **three** go?\n\n- two\n- four");
    assert!(world.rb(&mine, &["comments"]).contains("1 change.txt:2-4"));

    // The range follows its lines when lines above it move.
    world.write(mine.join("change.txt"), "zero\none\ntwo\nthree\nfour\nfive\nsix\n");
    let c = &world.json(&mine, &["comments"])["comments"][0];
    assert_eq!((c["from"].as_u64(), c["line"].as_u64()), (Some(3), Some(5)));

    assert!(
        world
            .rb_fails(&mine, &["comment", "change.txt:5-2", "backwards"])
            .contains("The first line comes before the last")
    );

    world.rb(
        &mine,
        &[
            "context",
            "add",
            "--text",
            "Why: the sync job fails on a flaky upstream.",
            "--title",
            "Why",
            "--as",
            "Claude",
        ],
    );
    world.rb(&mine, &["context", "add", "--file", "NOTES.md"]);
    world.rb(
        &mine,
        &[
            "context",
            "add",
            "--url",
            "https://example.com/spec",
            "--about",
            "The spec",
        ],
    );
    assert!(
        world
            .rb_fails(&mine, &["context", "add", "--url", "example.com"])
            .contains("isn't a web address")
    );
    assert!(
        world
            .rb_fails(&mine, &["context", "add", "--file", "missing.md"])
            .contains("isn't a file")
    );

    let context = world.json(&mine, &["context"]);
    let items = context["context"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["author"], "Claude");
    assert_eq!(items[1]["text"], "# Plan\nRetry at most 3 times.\n");
    assert_eq!(items[2]["kind"], "url");

    let prompt = world.rb(&mine, &["pull"]);
    assert!(prompt.contains("# About this review"), "{prompt}");
    assert!(
        prompt.contains("## Why\n\nnote, attached by Claude.\n\nWhy: the sync job fails"),
        "{prompt}"
    );
    assert!(prompt.contains("Retry at most 3 times."), "{prompt}");
    assert!(prompt.contains("## Comment 1 on change.txt lines 3 to 5"), "{prompt}");
    assert!(prompt.contains(">3 | two\n>4 | three\n>5 | four\n"), "{prompt}");

    world.rb(&mine, &["context", "rm", "2"]);
    assert_eq!(world.json(&mine, &["context"])["context"].as_array().unwrap().len(), 2);
    assert!(
        world
            .rb_fails(&mine, &["context", "rm", "9"])
            .contains("nothing attached with id 9")
    );
}

#[test]
fn an_agent_tags_its_work_with_its_session_and_resolves_with_a_reason() {
    let world = World::new();
    let mine = world.root.join("mine");
    std::fs::create_dir_all(&mine).unwrap();
    world.git(&mine, &["init", "-q", "-b", "main"]);
    world.write(mine.join("change.txt"), "one\ntwo\n");
    world.git(&mine, &["add", "-A"]);
    world.git(&mine, &["commit", "-q", "-m", "main"]);
    world.git(&mine, &["checkout", "-q", "-b", "fix"]);
    world.write(mine.join("change.txt"), "one\ntwo\nthree\n");
    world.git(&mine, &["commit", "-qam", "three"]);
    world.rb(&mine, &["local"]);

    // Tags from the flag, with the session from the environment's name for it.
    let tagged = |args: &[&str], session: &str| {
        let mut command = std::process::Command::new(World::rb_bin());
        world.env(&mut command);
        let out = command
            .current_dir(&mine)
            .env("RB_AGENT_SESSION", session)
            .env("RB_AGENT_META", "tool=Claude Code,model=claude-opus")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    world.rb(&mine, &["comment", "change.txt:3", "Why", "three?", "--as", "Jeff"]);
    tagged(
        &["reply", "1", "It counts the tries.", "--as", "Claude"],
        "s-1234567890",
    );
    tagged(
        &[
            "--meta",
            "resume=claude --resume s-1234567890",
            "reply",
            "1",
            "See above.",
            "--as",
            "Claude",
        ],
        "s-1234567890",
    );

    // Resolving takes a short reason, which ends the thread.
    assert!(
        world
            .rb_fails(&mine, &["resolve", "1", "--as", "Claude"])
            .contains("--reason")
    );
    let long = "x".repeat(300);
    assert!(!world.rb_fails(&mine, &["resolve", "1", "--reason", &long]).is_empty());
    tagged(
        &[
            "resolve",
            "1",
            "--reason",
            "Explained the count; nothing to change.",
            "--as",
            "Claude",
        ],
        "s-1234567890",
    );
    let all = world.json(&mine, &["comments", "--all"]);
    let replies = all["comments"][0]["replies"].as_array().unwrap();
    let last = replies.last().unwrap();
    assert_eq!(last["body"], "Explained the count; nothing to change.");
    assert_eq!(last["resolves"], true);
    assert_eq!(last["meta"]["session"], "s-1234567890");
    assert_eq!(last["meta"]["tool"], "Claude Code");
    assert_eq!(replies[1]["meta"]["resume"], "claude --resume s-1234567890");

    // rb sessions lists who worked on it, and ls finds the review by session.
    let sessions = world.json(&mine, &["sessions"]);
    let list = sessions["sessions"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{sessions}");
    assert_eq!(list[0]["id"], "s-1234567890");
    assert_eq!(list[0]["replies"], 2, "{sessions}");
    assert_eq!(list[0]["resolved"], 1);
    assert!(world.rb(&mine, &["sessions"]).contains("s-1234567890"));
    assert!(world.rb(&mine, &["ls", "--session", "s-123"]).contains("mine"));
    assert!(!world.rb(&mine, &["ls", "--session", "nobody"]).contains("mine"));

    // Untagging takes the session off everything.
    world.rb(&mine, &["untag", "mine", "--session", "s-1234567890"]);
    assert!(
        world.json(&mine, &["sessions"])["sessions"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

/// A stand-in for gh: answers for acme/widgets' pull requests 7 and 9,
/// where 9 is stacked on 7, logs every call, and keeps what's posted.
fn fake_gh(world: &World) -> (PathBuf, PathBuf) {
    let log = world.root.join("gh.log");
    let gh = world.root.join("bin/gh");
    let pull = |n: u64, head: &str, base: &str, title: &str| {
        json!({
            "title": title, "state": "open", "merged": false,
            "base": { "ref": base }, "head": { "ref": head, "sha": "0" },
            "html_url": format!("https://github.com/acme/widgets/pull/{n}"),
            "user": { "login": "ada" }, "body": "From GitHub."
        })
        .to_string()
    };
    let list = json!([
        { "number": 7, "title": "Seven", "headRefName": "seven", "baseRefName": "main", "state": "OPEN", "reviewDecision": "APPROVED" },
        { "number": 9, "title": "Nine", "headRefName": "nine", "baseRefName": "seven", "state": "OPEN", "reviewDecision": "REVIEW_REQUIRED" }
    ]);
    let script = format!(
        r#"#!/bin/sh
echo "$@" >> '{log}'
case "$1 $2" in
  "api repos/acme/widgets/pulls/7") echo '{seven}' ;;
  "api repos/acme/widgets/pulls/9") echo '{nine}' ;;
  "pr list") echo '{list}' ;;
  "api --method") cat > '{log}.post'; echo '{{"html_url": "https://github.com/acme/widgets/pull/9"}}' ;;
  "pr close") ;;
  "pr reopen") ;;
  stack*) echo 'unknown command "stack" for "gh"' >&2; exit 1 ;;
  *) echo "gh: not faked: $@" >&2; exit 1 ;;
esac
"#,
        log = log.display(),
        seven = pull(7, "seven", "main", "Seven"),
        nine = pull(9, "nine", "seven", "Nine"),
        list = list,
    );
    world.write(gh.clone(), &script);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    (gh, log)
}

impl World {
    /// rb with gh answering, and what it printed and whether it worked.
    fn rb_gh(&self, gh: &Path, dir: &Path, args: &[&str]) -> (bool, String) {
        let mut command = Command::new(World::rb_bin());
        self.env(&mut command);
        command.env("RB_GITHUB_API", "on").env("RB_GH", gh);
        let out = command.current_dir(dir).args(args).output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.success(), text)
    }
}

#[test]
fn external_reviews_are_tagged_stacked_posted_closed_and_archived_through_gh() {
    let world = World::new();
    let origin = world.origin();
    // Nine is stacked on seven.
    world.git(&origin, &["checkout", "-q", "seven"]);
    world.git(&origin, &["checkout", "-q", "-b", "nine"]);
    world.write(origin.join("change.txt"), "after\nand more\n");
    world.git(&origin, &["commit", "-q", "-am", "nine"]);
    world.git(&origin, &["update-ref", "refs/pull/9/head", "nine"]);
    world.git(&origin, &["checkout", "-q", "main"]);
    let remote = format!("file://{}", origin.display());
    let anywhere = world.root.join("home");
    let (gh, log) = fake_gh(&world);
    let ok = |args: &[&str]| {
        let (ok, text) = world.rb_gh(&gh, &anywhere, args);
        assert!(ok, "rb {} failed: {text}", args.join(" "));
        text
    };

    // Checking nine out brings seven, below it in its stack, too.
    ok(&[
        "pr",
        "9",
        "--repo",
        "acme/widgets",
        "--remote",
        &remote,
        "--tag",
        "Jira:SYNC-1",
    ]);
    let listed: Value = serde_json::from_str(&ok(&["ls", "--json"])).unwrap();
    let reviews = listed["reviews"].as_array().unwrap();
    assert_eq!(reviews.len(), 2, "{listed}");
    assert_eq!(reviews[0]["kind"], "external");
    assert_eq!(reviews[0]["slug"], "acme/widgets");
    assert_eq!(reviews[0]["stack"]["position"], 2);
    assert_eq!(reviews[0]["stack"]["size"], 2);
    assert_eq!(reviews[0]["stack"]["layers"][0]["review"], 2, "seven is #2 here");
    assert_eq!(reviews[0]["link"], "http://localhost:7420/acme/widgets/pull/1");
    let view = ok(&["stack", "view", "1"]);
    assert!(view.contains("> 2  #1   Nine  PR 9"), "{view}");
    assert!(view.contains("  1  #2   Seven  PR 7  Approved"), "{view}");

    // Tags ignore case, and filters find them, or a word in them.
    ok(&["tag", "2", "jira:sync-1", "kb:Rate limiting"]);
    let tagged: Value = serde_json::from_str(&ok(&["ls", "JIRA:Sync-1", "--json"])).unwrap();
    assert_eq!(tagged["reviews"].as_array().unwrap().len(), 2);
    assert!(ok(&["tags", "jira"]).contains("SYNC-1  2 reviews"));
    let by_word = ok(&["ls", "rate"]);
    assert!(by_word.contains("#2") && !by_word.contains("#1 "), "{by_word}");
    assert!(
        world
            .rb_gh(&gh, &anywhere, &["tag", "2", "is:open"])
            .1
            .contains("rb's own filter words")
    );

    // Comments wait as pending until they're posted, and one off the diff
    // goes in the summary.
    let nine = PathBuf::from(reviews[0]["path"].as_str().unwrap());
    world.rb(&nine, &["comment", "change.txt:2", "Why more?"]);
    world.rb(&nine, &["comment", "keep.txt:1", "Off the diff."]);
    assert!(ok(&["ls", "is:pending"]).contains("2 pending"));
    let posted = ok(&["post", "1", "--body", "Looks close.", "--request-changes"]);
    assert!(posted.contains("Posted a review asking for changes with 1 comment to acme/widgets#9. 1 on lines outside the diff went in the summary."), "{posted}");
    let sent: Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{}.post", log.display())).unwrap()).unwrap();
    assert_eq!(sent["event"], "REQUEST_CHANGES");
    assert_eq!(sent["comments"][0]["path"], "change.txt");
    assert_eq!(sent["comments"][0]["line"], 2);
    assert!(sent["body"].as_str().unwrap().contains("`keep.txt:1`: Off the diff."));
    assert!(ok(&["ls", "is:pending"]).contains("No reviews match"));

    // Links to lists, by filter or by number.
    assert_eq!(
        ok(&["link", "--filter", "jira:SYNC-1", "--repo", "acme/widgets"]).trim(),
        "http://localhost:7420/acme/widgets/pulls?q=is:open+jira:SYNC-1"
    );
    assert_eq!(
        ok(&["link", "1", "2"]).trim(),
        "http://localhost:7420/pulls?q=is:open+number:1,2"
    );

    // Every conversation for a filter, grouped by review, each with its
    // diff hunk, in an order that skips what it can't use.
    let page: Value = serde_json::from_str(&ok(&["comments", "jira:SYNC-1", "--order", "2,1", "--json"])).unwrap();
    let listed = page["reviews"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "only #1 has conversations: {page}");
    assert_eq!(listed[0]["number"], 1);
    assert_eq!(page["order"]["skipped"], json!([2]), "#2 has none, so it's skipped");
    let talks = listed[0]["conversations"].as_array().unwrap();
    assert_eq!(talks.len(), 2);
    let on_diff = talks.iter().find(|c| c["path"] == "change.txt").unwrap();
    assert_eq!(on_diff["hunk"]["in_diff"], true);
    assert!(
        on_diff["hunk"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["kind"] == "+" && l["text"] == "and more"),
        "{on_diff}"
    );
    let off = talks.iter().find(|c| c["path"] == "keep.txt").unwrap();
    assert_eq!(off["hunk"]["in_diff"], false);
    let by_path: Value = serde_json::from_str(&ok(&["comments", "jira:SYNC-1", "path:keep", "--json"])).unwrap();
    assert_eq!(by_path["reviews"][0]["conversations"].as_array().unwrap().len(), 1);
    assert!(ok(&["comments", "jira:SYNC-1"]).contains("change.txt:2"));
    assert_eq!(
        ok(&["link", "--comments", "--filter", "jira:SYNC-1", "--order", "1,2"]).trim(),
        "http://localhost:7420/pulls/comments?q=jira:SYNC-1+is:unresolved&order=1,2"
    );

    // Closing a pull request closes it on GitHub; archiving is rb's alone.
    assert!(ok(&["close", "1"]).contains("Closed acme/widgets#9 on GitHub"));
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .contains("pr close 9 --repo acme/widgets")
    );
    assert!(ok(&["ls", "is:closed"]).contains("#1"));
    ok(&["archive", "2"]);
    assert!(ok(&["ls", "is:archived"]).contains("#2"));
    ok(&["archive", "2", "--undo"]);
    assert!(ok(&["ls", "is:open"]).contains("#2"));

    // Rebasing is for your own stacks, and needs gh stack.
    assert!(
        world
            .rb_gh(&gh, &anywhere, &["stack", "rebase", "2"])
            .1
            .contains("your own stacks")
    );
    ok(&["kind", "2", "self"]);
    assert!(
        world
            .rb_gh(&gh, &anywhere, &["stack", "rebase", "2"])
            .1
            .contains("gh extension install github/gh-stack")
    );

    // Without gh, rb says what to install.
    let missing = world.root.join("bin/no-gh-here");
    let (worked, said) = world.rb_gh(&missing, &anywhere, &["close", "2"]);
    assert!(!worked && said.contains("gh isn't on PATH"), "{said}");
}

/// A second repository, acme/api, with pull requests 40 and 41 on
/// branches of their own.
fn api_origin(world: &World) -> PathBuf {
    let api = world.root.join("api");
    std::fs::create_dir_all(&api).unwrap();
    world.git(&api, &["init", "-q", "-b", "main"]);
    world.write(api.join("limits.rs"), "pub const RATE: u32 = 10;\n");
    world.git(&api, &["add", "-A"]);
    world.git(&api, &["commit", "-q", "-m", "main"]);
    for (n, branch, text) in [(40, "forty", "20"), (41, "fortyone", "30")] {
        world.git(&api, &["checkout", "-q", "-b", branch, "main"]);
        world.write(api.join("limits.rs"), &format!("pub const RATE: u32 = {text};\n"));
        world.git(&api, &["commit", "-q", "-am", branch]);
        world.git(&api, &["update-ref", &format!("refs/pull/{n}/head"), branch]);
    }
    world.git(&api, &["checkout", "-q", "main"]);
    api
}

/// A stand-in for gh across two repositories: acme/widgets' 7 and 9,
/// stacked, where 9's description says it depends on acme/api#41. Merges
/// are logged and remembered, and fail while `fail` is there.
fn fake_gh_across(world: &World) -> (PathBuf, PathBuf) {
    let log = world.root.join("gh.log");
    let gh = world.root.join("bin/gh");
    let state = world.root.join("merged");
    std::fs::create_dir_all(&state).unwrap();
    let pull = |repo: &str, n: u64, head: &str, base: &str, title: &str, body: &str| {
        json!({
            "title": title, "state": "open", "merged": false,
            "base": { "ref": base }, "head": { "ref": head, "sha": "0" },
            "html_url": format!("https://github.com/{repo}/pull/{n}"),
            "user": { "login": "ada" }, "body": body
        })
        .to_string()
    };
    let merged = |repo: &str, n: u64| {
        json!({
            "title": format!("{n}"), "state": "closed", "merged": true,
            "base": { "ref": "main" }, "head": { "ref": "x", "sha": "0" },
            "html_url": format!("https://github.com/{repo}/pull/{n}"),
            "user": { "login": "ada" }, "body": ""
        })
        .to_string()
    };
    let widgets = json!([
        { "number": 7, "title": "Seven", "headRefName": "seven", "baseRefName": "main", "state": "OPEN", "reviewDecision": "APPROVED" },
        { "number": 9, "title": "Nine", "headRefName": "nine", "baseRefName": "seven", "state": "OPEN", "reviewDecision": "REVIEW_REQUIRED" }
    ]);
    let api = json!([
        { "number": 40, "title": "Forty", "headRefName": "forty", "baseRefName": "main", "state": "OPEN" },
        { "number": 41, "title": "Raise the rate", "headRefName": "fortyone", "baseRefName": "main", "state": "OPEN", "reviewDecision": "APPROVED" }
    ]);
    let script = format!(
        r#"#!/bin/sh
echo "$@" >> '{log}'
case "$*" in
  "api repos/acme/widgets/pulls/7") printf '%s\n' '{seven}' ;;
  "api repos/acme/widgets/pulls/9") if [ -e '{state}/9' ]; then printf '%s\n' '{nine_merged}'; else printf '%s\n' '{nine}'; fi ;;
  "api repos/acme/api/pulls/40") printf '%s\n' '{forty}' ;;
  "api repos/acme/api/pulls/41") if [ -e '{state}/41' ]; then printf '%s\n' '{fortyone_merged}'; else printf '%s\n' '{fortyone}'; fi ;;
  "api repos/acme/api") printf '%s\n' '{{"allow_squash_merge": false, "allow_merge_commit": true}}' ;;
  "pr list --repo acme/widgets"*) printf '%s\n' '{widgets}' ;;
  "pr list --repo acme/api"*) printf '%s\n' '{api}' ;;
  "pr merge 41 --repo acme/api --merge")
    if [ -e '{state}/fail' ]; then echo 'Pull request acme/api#41 is not mergeable: the base branch policy prohibits the merge.' >&2; exit 1; fi
    touch '{state}/41' ;;
  "stack merge 9 --yes") touch '{state}/9' ;;
  *) echo "gh: not faked: $@" >&2; exit 1 ;;
esac
"#,
        log = log.display(),
        state = state.display(),
        seven = pull("acme/widgets", 7, "seven", "main", "Seven", "From GitHub."),
        nine = pull(
            "acme/widgets",
            9,
            "nine",
            "seven",
            "Nine",
            "Uses the new limit.\n\nDepends on acme/api#41"
        ),
        nine_merged = merged("acme/widgets", 9),
        forty = pull("acme/api", 40, "forty", "main", "Forty", ""),
        fortyone = pull("acme/api", 41, "fortyone", "main", "Raise the rate", ""),
        fortyone_merged = merged("acme/api", 41),
        widgets = widgets,
        api = api,
    );
    world.write(gh.clone(), &script);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    (gh, log)
}

#[test]
fn a_stack_spans_repositories_and_merges_in_order() {
    let world = World::new();
    let origin = world.origin();
    world.git(&origin, &["checkout", "-q", "seven"]);
    world.git(&origin, &["checkout", "-q", "-b", "nine"]);
    world.write(origin.join("change.txt"), "after\nand more\n");
    world.git(&origin, &["commit", "-q", "-am", "nine"]);
    world.git(&origin, &["update-ref", "refs/pull/9/head", "nine"]);
    world.git(&origin, &["checkout", "-q", "main"]);
    let api = api_origin(&world);
    let anywhere = world.root.join("home");
    let (gh, log) = fake_gh_across(&world);
    let ok = |args: &[&str]| {
        let (ok, text) = world.rb_gh(&gh, &anywhere, args);
        assert!(ok, "rb {} failed: {text}", args.join(" "));
        text
    };
    let widgets = format!("file://{}", origin.display());
    let api_remote = format!("file://{}", api.display());

    // rb knows acme/api from an earlier review there.
    ok(&["pr", "40", "--repo", "acme/api", "--remote", &api_remote]);
    // Nine brings seven, below it in its stack, and acme/api#41, which its
    // description says it depends on.
    let said = ok(&["pr", "9", "--repo", "acme/widgets", "--remote", &widgets]);
    assert!(
        said.contains("waits on acme/api#41"),
        "{said}\n{}",
        std::fs::read_to_string(&log).unwrap()
    );
    let listed: Value = serde_json::from_str(&ok(&["ls", "--json"])).unwrap();
    let nine = listed["reviews"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["pr"] == 9)
        .unwrap()
        .clone();
    let number = nine["number"].to_string();
    let stack = &nine["stack"];
    assert_eq!(stack["repos"], 2, "{stack}");
    assert_eq!(stack["size"], 3);
    assert_eq!(stack["position"], 3);
    assert_eq!(stack["trunk"], "main");
    let layers = stack["layers"].as_array().unwrap();
    assert_eq!(layers[0]["repo"], "acme/api");
    assert_eq!(layers[0]["pr"], 41);
    assert!(layers[0]["review"].is_u64(), "41 is a review in rb too");
    assert_eq!(layers[1]["repo"], "acme/widgets");
    assert_eq!(layers[1]["pr"], 7);
    assert_eq!(layers[1]["waits_on"], "acme/api#41");
    assert!(
        layers[1]["linked"]
            .as_str()
            .unwrap()
            .contains("Depends on acme/api#41, in #9's description")
    );
    assert_eq!(layers[2]["pr"], 9);
    let view = ok(&["stack", "view", &number]);
    assert!(view.contains("  acme/widgets, waits on acme/api#41"), "{view}");
    assert!(view.contains("  acme/api\n"), "{view}");
    assert!(view.contains("Merge in order"), "{view}");
    // For a picture of the page: keep this world, before anything merges.
    if let Ok(keep) = std::env::var("RB_KEEP_STACK_WORLD") {
        std::fs::write(keep, world.root.display().to_string()).unwrap();
        std::mem::forget(world);
        return;
    }

    // Merging is for your own stacks; it starts at the lowest repository
    // and stops at the first that can't go, with nothing above it merged.
    assert!(
        world
            .rb_gh(&gh, &anywhere, &["stack", "merge", &number])
            .1
            .contains("your own stacks")
    );
    ok(&["kind", &number, "self"]);
    std::fs::write(world.root.join("merged/fail"), "").unwrap();
    let (worked, stopped) = world.rb_gh(&gh, &anywhere, &["stack", "merge", &number]);
    assert!(!worked, "{stopped}");
    assert!(
        stopped.contains("Stopped at acme/api, and merged nothing above it"),
        "{stopped}"
    );
    assert!(stopped.contains("base branch policy"), "{stopped}");
    assert!(!std::fs::read_to_string(&log).unwrap().contains("stack merge"));
    std::fs::remove_file(world.root.join("merged/fail")).unwrap();
    let merged = ok(&["stack", "merge", &number]);
    assert!(merged.contains("Merged acme/api up to #41."), "{merged}");
    assert!(merged.contains("Merged acme/widgets up to #9."), "{merged}");
    let calls = std::fs::read_to_string(&log).unwrap();
    let first = calls.rfind("pr merge 41 --repo acme/api --merge").unwrap();
    let then = calls.rfind("stack merge 9 --yes").unwrap();
    assert!(first < then, "acme/api merges first: {calls}");

    // A link made by hand works like a Depends on line, and comes off.
    let forty = listed["reviews"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["pr"] == 40)
        .unwrap()["number"]
        .to_string();
    assert!(
        world
            .rb_gh(&gh, &anywhere, &["stack", "link", &forty, "acme/api#41"])
            .1
            .contains("own repository")
    );
    assert!(
        ok(&["stack", "link", &forty, "https://github.com/acme/widgets/pull/7"]).contains("waits on acme/widgets#7")
    );
    let linked: Value = serde_json::from_str(&ok(&["stack", "view", &forty, "--json"])).unwrap();
    assert_eq!(linked["repos"], 2, "{linked}");
    assert_eq!(linked["layers"][0]["pr"], 7);
    assert_eq!(linked["layers"][1]["linked"], "linked in rb");
    ok(&["stack", "unlink", &forty]);
    assert!(ok(&["stack", "view", &forty]).contains("isn't in a stack"));
}

#[test]
fn another_reviews_findings_go_on_their_lines_once() {
    let world = World::new();
    let origin = world.origin();
    let mine = world.root.join("mine");
    world.git(
        &world.root,
        &["clone", "-q", origin.to_str().unwrap(), mine.to_str().unwrap()],
    );
    world.git(&mine, &["checkout", "-q", "-b", "work"]);
    world.write(mine.join("keep.txt"), "kept\nand a second line\n");
    world.git(&mine, &["commit", "-qam", "work"]);
    // What a review that knows nothing about rb wrote.
    let review = "## Findings\n\n\
1. **keep.txt:2** — Why a second line?\n\
2. `change.txt:1`: This line isn't in the diff.\n\
3. `keep.txt:40`: Past the end of the file.\n\
\n\
The change has no tests.\n";
    let file = world.root.join("review.md");
    world.write(file.clone(), review);

    // No review for the branch yet: rb makes one.
    let first = world.json(&mine, &["findings", file.to_str().unwrap(), "--as", "code-review"]);
    assert_eq!(first["added"].as_array().unwrap().len(), 2, "{first}");
    assert_eq!(first["outside_diff"], 1);
    assert_eq!(first["on_review"], 2, "past the end and no line");
    let said = world.rb(&mine, &["findings", file.to_str().unwrap(), "--as", "code-review"]);
    assert!(said.contains("No new findings"), "{said}");
    assert!(said.contains("2 were there already"), "{said}");

    let listed = world.json(&mine, &["comments", "--all"]);
    let comments = listed["comments"].as_array().unwrap();
    assert_eq!(comments.len(), 2, "{listed}");
    let on_two = comments.iter().find(|c| c["line"] == 2).unwrap();
    assert_eq!(on_two["path"], "keep.txt");
    assert_eq!(on_two["author"], "code-review");
    assert_eq!(
        on_two["suggested"], true,
        "a self-review comment, waiting to be accepted"
    );
    let context = world.json(&mine, &["context"]);
    let note = context["context"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["title"] == "Findings from code-review with no line")
        .unwrap()
        .clone();
    assert!(
        note["body"].as_str().unwrap().contains("The change has no tests."),
        "{note}"
    );
    assert!(note["body"].as_str().unwrap().contains("`keep.txt:40`"), "{note}");

    // JSON works too, and a dismissed one doesn't come back.
    let id = on_two["id"].to_string();
    world.rb(&mine, &["dismiss", &id]);
    world.write(
        file.clone(),
        r#"[{"file": "keep.txt", "line": 2, "body": "Why a second line?"}, {"file": "keep.txt", "line": 1, "severity": "low", "body": "Say what's kept."}]"#,
    );
    let again = world.json(&mine, &["findings", file.to_str().unwrap(), "--as", "code-review"]);
    assert_eq!(again["added"].as_array().unwrap().len(), 1, "{again}");
    assert_eq!(again["already_there"], 1);
}

#[test]
fn annotations_cover_every_hunk_and_stay_out_of_the_comments() {
    let world = World::new();
    let origin = world.origin();
    let mine = world.root.join("mine");
    world.git(
        &world.root,
        &["clone", "-q", origin.to_str().unwrap(), mine.to_str().unwrap()],
    );
    // A changed line, a deleted file, and lines only taken out.
    world.write(mine.join("change.txt"), "after\n");
    std::fs::remove_file(mine.join("gone.txt")).unwrap();
    let long = "a line that makes the file long enough to be seen as renamed\n".repeat(6);
    world.write(mine.join("old/name.txt"), &long);
    world.rb(&mine, &["local"]);

    let listed: Value = serde_json::from_str(&world.rb(&mine, &["hunks", "--json"])).unwrap();
    assert_eq!(listed["counts"]["hunks"], 3, "{listed:#}");
    assert_eq!(listed["counts"]["sides"], 4, "change.txt has two sides, the others one");
    assert_eq!(listed["annotator"]["agent"], "rb-annotator");
    // Helpers write side by side, and none loses another's note.
    let mut calls = Vec::new();
    for hunk in listed["hunks"].as_array().unwrap() {
        let path = hunk["path"].as_str().unwrap();
        for (side, base) in [("removed", true), ("added", false)] {
            let span = &hunk[side];
            if span.is_null() {
                continue;
            }
            let mut args = vec![
                "annotate".to_string(),
                format!("{path}:{}-{}", span["from"], span["to"]),
                "--what".into(),
                "Something is true now.".into(),
            ];
            if base {
                args.push("--base".into());
            }
            if path == "change.txt" {
                args.extend(["--why", "The description says so.", "--source", "the description"].map(String::from));
            }
            calls.push(args);
        }
    }
    std::thread::scope(|s| {
        for args in &calls {
            let (world, mine) = (&world, &mine);
            s.spawn(move || world.rb(mine, &args.iter().map(String::as_str).collect::<Vec<_>>()));
        }
    });
    let left: Value = serde_json::from_str(&world.rb(&mine, &["hunks", "--missing", "--json"])).unwrap();
    assert_eq!(left["counts"]["missing"], 0);
    assert_eq!(left["hunks"], json!([]));

    // A note on lines no hunk has is refused. Running again rewrites an
    // unanswered note in place rather than adding another.
    let refused = world.rb_fails(&mine, &["annotate", "keep.txt:1", "--what", "x"]);
    assert!(refused.contains("No hunk in keep.txt"), "{refused}");
    let again = world.rb(&mine, &["annotate", "change.txt:1", "--what", "It says after."]);
    assert!(again.contains("updated"), "{again}");
    let text = world.rb(&mine, &["annotations"]);
    assert_eq!(text.matches("\n#").count() + 1, 4, "{text}");
    assert!(text.contains("Why: Not recorded."), "{text}");
    assert!(
        text.contains("Why: The description says so. (the description)"),
        "{text}"
    );

    // They're comments, but untouched ones need nobody and stay out of
    // rb pull.
    let listed = world.json(&mine, &["comments"]);
    let notes = listed["comments"].as_array().unwrap().clone();
    assert_eq!(notes.len(), 4);
    assert!(
        notes.iter().all(|c| c["note"] == true && c["new"] == false),
        "{listed:#}"
    );
    assert_eq!(world.rb(&mine, &["pull"]), "mine has no open review comments.\n");

    // Answered, a note comes back to the agent like any comment; resolved,
    // running again leaves it resolved.
    let id = notes
        .iter()
        .find(|c| c["path"] == "change.txt" && c["side"] == "head")
        .unwrap()["id"]
        .to_string();
    world.rb(&mine, &["reply", &id, "Why", "after?", "--as", "Jeff"]);
    assert!(world.rb(&mine, &["pull"]).contains("Why after?"));
    let kept = world.rb(&mine, &["annotate", "change.txt:1", "--what", "Something else."]);
    assert!(kept.contains("kept"), "an answered note stays: {kept}");
    world.rb(&mine, &["resolve", &id, "--reviewer"]);
    let kept = world.rb(&mine, &["annotate", "change.txt:1", "--what", "Something else."]);
    assert!(kept.contains("kept"), "{kept}");
    let listed = world.json(&mine, &["comments", "--all"]);
    let note = listed["comments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"].as_u64().map(|n| n.to_string()) == Some(id.clone()))
        .unwrap()
        .clone();
    assert_eq!(note["resolved"], true, "it stays resolved");
    assert_eq!(
        world.rb(&mine, &["annotations"]).matches("\n#").count() + 1,
        4,
        "none twice"
    );

    // Clearing takes off the notes nobody answered, and keeps the
    // conversation.
    assert_eq!(world.rb(&mine, &["annotations", "--clear"]), "Took 3 notes off.\n");
}

#[test]
fn notes_kept_apart_by_0_3_42_become_comments() {
    let world = World::new();
    let origin = world.origin();
    let mine = world.root.join("mine");
    world.git(
        &world.root,
        &["clone", "-q", origin.to_str().unwrap(), mine.to_str().unwrap()],
    );
    world.write(mine.join("change.txt"), "after\n");
    world.rb(&mine, &["local"]);
    // What 0.3.42 saved: a note beside the comments.
    let file = world.root.join("rb/state.json");
    let mut state: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    state["reviews"][0]["annotations"] = json!([{
        "id": 1, "path": "change.txt", "from": 1, "line": 1, "what": "It says after.",
        "why": "", "author": "rb-annotator", "at": 1
    }]);
    std::fs::write(&file, state.to_string()).unwrap();
    let listed = world.json(&mine, &["comments"]);
    let c = &listed["comments"][0];
    assert_eq!(c["note"], true, "{listed:#}");
    assert_eq!(c["body"], "**What:** It says after.\n\n**Why:** Not recorded.");
    let saved = world.rb(&mine, &["annotate", "change.txt:1", "--what", "Again."]);
    assert!(saved.contains("updated"), "the same note, not a second: {saved}");
    let state: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert!(state["reviews"][0]["annotations"].is_null(), "{state:#}");
}
