//! Runs the `kb` binary the way an agent or a script would.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|e| panic!("{e}: {}", self.stdout))
    }

    fn error(&self) -> Value {
        serde_json::from_str::<Value>(&self.stderr).unwrap_or_else(|e| panic!("{e}: {}", self.stderr))["error"].clone()
    }
}

/// The folder kb keeps its list of vaults in, for every test here: never
/// the real one.
fn home() -> &'static Path {
    static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    HOME.get_or_init(|| tempfile::tempdir().unwrap()).path()
}

fn kb_in(dir: &Path, args: &[&str], stdin: Option<&str>) -> Run {
    let mut child = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_kb")).unwrap())
        .args(args)
        .current_dir(dir)
        .env("HOSTNAME", "test")
        .env("KB_HOME", home())
        .env_remove("KB_AGENT")
        .env_remove("KB_VAULT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(stdin.unwrap_or_default().as_bytes()).unwrap();
    drop(input);
    let out = child.wait_with_output().unwrap();
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

fn vault() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(kb_in(dir.path(), &["init"], None).code, 0);
    dir
}

fn ok(dir: &Path, args: &[&str]) -> Value {
    let run = kb_in(dir, args, None);
    assert_eq!(run.code, 0, "kb {args:?}: {}", run.stderr);
    run.json()
}

#[test]
fn whoami_names_the_agent_and_machine() {
    let dir = vault();
    let me = ok(dir.path(), &["--agent", "claude-code", "whoami", "--json"]);
    assert_eq!(me["actor"], "agent:claude-code via cli:test");
    let me = ok(dir.path(), &["whoami", "--json"]);
    assert_eq!(me["actor"], "cli:test");
}

#[test]
fn notes_are_created_listed_and_shown_with_links_and_backlinks() {
    let dir = vault();
    let d = dir.path();
    ok(
        d,
        &[
            "new",
            "Sync engine design",
            "--type",
            "project",
            "--tag",
            "sync",
            "--json",
        ],
    );
    let run = kb_in(
        d,
        &["new", "Git primer", "--body", "-", "--json"],
        Some("Read [[Sync engine design]] first."),
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.json()["note"]["path"], "git-primer.md");

    let projects = ok(d, &["ls", "--type", "project", "--json"]);
    assert_eq!(projects.as_array().unwrap().len(), 1);

    let shown = ok(d, &["show", "Sync engine design", "--json"]);
    assert_eq!(shown["note"]["tags"][0], "sync");
    assert_eq!(shown["backlinks"][0]["note"]["title"], "Git primer");
    assert_eq!(shown["backlinks"][0]["source"], "body");
}

#[test]
fn every_write_is_attributed_in_the_log() {
    let dir = vault();
    let d = dir.path();
    ok(d, &["new", "Doc", "--json"]);
    ok(
        d,
        &["--agent", "claude-code", "status", "set", "Doc", "active", "--json"],
    );
    ok(d, &["tag", "add", "Doc", "a", "b", "--json", "--agent", "claude-code"]);
    let log = ok(d, &["log", "Doc", "--json"]);
    let actors: Vec<_> = log
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["actor"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        actors,
        [
            "agent:claude-code via cli:test",
            "agent:claude-code via cli:test",
            "cli:test"
        ]
    );
    let events = ok(d, &["events", "Doc", "--json"]);
    assert_eq!(events.as_array().unwrap().len(), 3);
}

#[test]
fn links_with_labels_and_the_parent_tree() {
    let dir = vault();
    let d = dir.path();
    for title in ["Project", "Task", "Spike"] {
        ok(d, &["new", title, "--json"]);
    }
    ok(d, &["link", "Task", "Spike", "--label", "blocked by", "--json"]);
    ok(d, &["move", "Task", "--parent", "Project", "--json"]);
    let tree = ok(d, &["tree", "--json"]);
    let project = tree
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["title"] == "Project")
        .unwrap();
    assert_eq!(project["children"][0]["title"], "Task");

    let graph = ok(d, &["graph", "--json"]);
    assert_eq!(graph["edges"][0]["label"], "blocked by");

    let run = kb_in(d, &["move", "Project", "--parent", "Task", "--json"], None);
    assert_eq!(run.code, 4);
    assert_eq!(run.error()["code"], "invalid");

    ok(d, &["move", "Task", "--parent", "none", "--json"]);
    assert_eq!(ok(d, &["tree", "--json"]).as_array().unwrap().len(), 3);
}

#[test]
fn errors_have_stable_exit_codes_and_json() {
    let dir = vault();
    let d = dir.path();
    ok(d, &["new", "Alpha one", "--json"]);
    ok(d, &["new", "Alpha two", "--json"]);

    let missing = kb_in(d, &["show", "Nope", "--json"], None);
    assert_eq!(missing.code, 2);
    assert_eq!(missing.error()["code"], "not_found");

    let ambiguous = kb_in(d, &["show", "Alpha", "--json"], None);
    assert_eq!(ambiguous.code, 3);
    assert_eq!(ambiguous.error()["candidates"].as_array().unwrap().len(), 2);

    let bad = kb_in(d, &["status", "set", "Alpha one", "finished"], None);
    assert_eq!(bad.code, 4);

    let refused = kb_in(d, &["--agent", "claude-code", "delete", "Alpha one", "--json"], None);
    assert_eq!(refused.code, 5);
    assert_eq!(refused.error()["code"], "refused");

    let outside = tempfile::tempdir().unwrap();
    let not_a_vault = kb_in(outside.path(), &["ls", "--json"], None);
    assert_eq!(not_a_vault.code, 2);
    assert_eq!(not_a_vault.error()["code"], "not_a_vault");
}

#[test]
fn vault_flag_works_from_anywhere() {
    let dir = vault();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    ok(elsewhere.path(), &["--vault", path, "new", "Remote", "--json"]);
    assert_eq!(ok(dir.path(), &["ls", "--json"]).as_array().unwrap().len(), 1);
}

#[test]
fn dry_run_prints_a_diff_and_changes_nothing() {
    let dir = vault();
    let d = dir.path();
    ok(d, &["new", "Doc", "--json"]);
    let preview = ok(d, &["meta", "set", "Doc", "repo=kb", "--dry-run", "--json"]);
    assert_eq!(preview["dry_run"], true);
    assert!(preview["diff"].as_str().unwrap().contains("+repo: kb"));
    assert!(
        ok(d, &["show", "Doc", "--json"])["meta"]
            .as_object()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn handoff_then_resume_round_trips_a_handoff() {
    let dir = vault();
    let d = dir.path();
    ok(d, &["new", "Sync engine design", "--json"]);
    let run = kb_in(
        d,
        &[
            "--agent",
            "claude-code",
            "handoff",
            "Sync conflict resolution",
            "--summary",
            "Body merge works; frontmatter merge drops lists.",
            "--next",
            "Write a failing test for tag merging",
            "--tag",
            "sync",
            "--parent",
            "Sync engine design",
            "--meta",
            "branch=fix/merge",
            "--body",
            "-",
            "--json",
        ],
        Some("### Tried and ruled out\n- Merging YAML as text.\n"),
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.json()["note"]["status"], "todo");

    let pack = ok(d, &["--agent", "codex", "resume", "Sync conflict resolution", "--json"]);
    assert_eq!(pack["note"]["status"], "active");
    let handoff = pack["handoff"].as_str().unwrap();
    assert!(handoff.contains("Write a failing test") && handoff.contains("Merging YAML as text"));
    assert_eq!(pack["parent"]["title"], "Sync engine design");
    assert_eq!(pack["meta"]["branch"], "fix/merge");
}

#[test]
fn agents_answer_comment_threads() {
    let dir = vault();
    let d = dir.path();
    ok(
        d,
        &["new", "Design", "--body", "Sync runs every five minutes.", "--json"],
    );
    let thread = ok(
        d,
        &[
            "comments",
            "add",
            "Design",
            "--quote",
            "every five minutes",
            "--body",
            "Too often?",
            "--json",
        ],
    );
    let id = thread["id"].as_str().unwrap();

    let open = ok(d, &["comments", "list", "Design", "--open", "--json"]);
    assert_eq!(open.as_array().unwrap().len(), 1);

    let run = kb_in(
        d,
        &[
            "--agent",
            "claude-code",
            "comments",
            "reply",
            id,
            "--resolve",
            "--body",
            "-",
            "--json",
        ],
        Some("Made it hourly."),
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    let thread = run.json();
    assert_eq!(thread["state"], "resolved");
    assert_eq!(thread["comments"][1]["actor"], "agent:claude-code via cli:test");

    assert!(
        ok(d, &["comments", "list", "Design", "--open", "--json"])
            .as_array()
            .unwrap()
            .is_empty()
    );
    ok(d, &["comments", "reopen", id, "--json"]);
    let log = ok(d, &["comments", "log", id, "--json"]);
    assert_eq!(log.as_array().unwrap().len(), 4);
}

#[test]
fn history_diff_restore_and_undo() {
    let dir = vault();
    let d = dir.path();
    ok(d, &["new", "Doc", "--json"]);
    let first = ok(
        d,
        &[
            "note",
            "append",
            "Doc",
            "--section",
            "Notes",
            "--body",
            "first",
            "--json",
        ],
    );
    let first = first["commit"].as_str().unwrap().to_string();
    ok(
        d,
        &[
            "note",
            "append",
            "Doc",
            "--section",
            "Notes",
            "--body",
            "second",
            "--json",
        ],
    );

    let diff = ok(d, &["diff", "Doc", "--json"]);
    assert!(diff["diff"].as_str().unwrap().contains("+second"));

    let old = ok(d, &["show", "Doc", "--at", &first, "--json"]);
    assert!(!old["text"].as_str().unwrap().contains("second"));

    ok(d, &["restore", "Doc", "--at", &first, "--json"]);
    assert!(
        !ok(d, &["show", "Doc", "--json"])["body"]
            .as_str()
            .unwrap()
            .contains("second")
    );

    ok(d, &["undo", "--json"]);
    assert!(
        ok(d, &["show", "Doc", "--json"])["body"]
            .as_str()
            .unwrap()
            .contains("second")
    );

    // Undoing a named commit reverts just that one.
    let tagged = ok(d, &["tag", "add", "Doc", "sync", "--json"]);
    let tagged = tagged["commit"].as_str().unwrap().to_string();
    ok(d, &["status", "set", "Doc", "active", "--json"]);
    let undo = ok(d, &["undo", &tagged, "--json"]);
    assert!(
        undo["commit"]["summary"]
            .as_str()
            .unwrap()
            .starts_with("undo: tag: Doc")
    );
    let doc = ok(d, &["show", "Doc", "--json"]);
    assert_eq!(doc["note"]["tags"], serde_json::json!([]));
    assert_eq!(doc["note"]["status"], "active");
}

#[test]
fn sync_commits_edits_made_in_another_editor() {
    let dir = vault();
    let d = dir.path();
    std::fs::write(d.join("by-hand.md"), "---\ntitle: By hand\n---\nText\n").unwrap();
    assert!(ok(d, &["sync", "--json"])["commit"].is_string());
    assert!(ok(d, &["sync", "--json"])["commit"].is_null());
}

#[test]
fn text_output_is_readable() {
    let dir = vault();
    let d = dir.path();
    let run = kb_in(d, &["new", "Doc"], None);
    assert!(run.stdout.starts_with("Created Doc (doc.md)"), "{}", run.stdout);
    let run = kb_in(d, &["show", "Nope"], None);
    assert!(run.stderr.starts_with("kb: no note matches"), "{}", run.stderr);
}

#[test]
fn files_attach_to_a_note_and_come_back_out() {
    let dir = vault();
    let path = dir.path();
    ok(path, &["new", "Merge fix", "--agent", "claude", "--json"]);
    std::fs::write(path.join("shot.png"), b"\x89PNG\r\n\x1a\nnot really").unwrap();
    ok(
        path,
        &["attach", "Merge fix", "shot.png", "--agent", "claude", "--json"],
    );
    let diff = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n";
    let run = kb_in(
        path,
        &[
            "attach",
            "Merge fix",
            "-",
            "--name",
            "fix.diff",
            "--agent",
            "claude",
            "--json",
        ],
        Some(diff),
    );
    assert_eq!(run.code, 0, "{}", run.stderr);

    let list = ok(path, &["attachments", "Merge fix", "--json"]);
    let names: Vec<&str> = list
        .as_array()
        .or_else(|| list["attachments"].as_array())
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["shot.png", "fix.diff"]);
    let shown = ok(path, &["show", "Merge fix", "--json"]);
    assert!(shown["body"].as_str().unwrap().contains("![[fix.diff]]"));
    assert_eq!(shown["attachments"].as_array().unwrap().len(), 2);

    let out = path.join("out.diff");
    let run = kb_in(
        path,
        &["attachments", "Merge fix", "fix.diff", "-o", out.to_str().unwrap()],
        None,
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), diff);

    let log = kb_in(path, &["log", "Merge fix"], None);
    assert!(log.stdout.contains("attach: Merge fix fix.diff"), "{}", log.stdout);

    ok(
        path,
        &["detach", "Merge fix", "fix.diff", "--agent", "claude", "--json"],
    );
    let shown = ok(path, &["show", "Merge fix", "--json"]);
    assert!(!shown["body"].as_str().unwrap().contains("fix.diff"));
    assert_eq!(shown["attachments"].as_array().unwrap().len(), 1);

    // Reading stdin needs a name.
    let run = kb_in(
        path,
        &["attach", "Merge fix", "-", "--agent", "claude", "--json"],
        Some("x"),
    );
    assert_eq!(run.code, 1);
}

#[test]
fn agents_attach_links_and_prune_attachments_without_a_prompt() {
    let dir = vault();
    let path = dir.path();
    ok(path, &["new", "Merge fix", "--agent", "claude", "--json"]);
    std::fs::write(path.join("old.log"), b"stale\n").unwrap();
    let pr = "https://github.com/uhvesta/knowledge-base/pull/142";
    let attached = ok(
        path,
        &[
            "attach",
            "Merge fix",
            pr,
            "https://docs.rs/git2/",
            "old.log",
            "--agent",
            "claude",
            "--json",
        ],
    );
    assert_eq!(attached.as_array().map(Vec::len), Some(3));
    assert_eq!(attached[0]["name"], "uhvesta-knowledge-base-pr-142.url");
    let list = ok(path, &["attachments", "Merge fix", "--json"]);
    let rows = list.as_array().unwrap();
    let names: Vec<&str> = rows.iter().map(|a| a["name"].as_str().unwrap()).collect();
    // The file is mentioned in the note, so it comes first; the links are
    // only listed.
    assert_eq!(
        names,
        ["old.log", "docs-rs-git2.url", "uhvesta-knowledge-base-pr-142.url"]
    );
    assert_eq!(rows[2]["kind"], "link");
    assert_eq!(rows[2]["url"], pr);
    let shown = ok(path, &["show", "Merge fix", "--json"]);
    assert!(!shown["body"].as_str().unwrap().contains(".url"));

    let human = kb_in(path, &["attachments", "Merge fix"], None);
    assert!(
        human
            .stdout
            .contains(&format!("PR    uhvesta/knowledge-base #142  {pr}")),
        "{}",
        human.stdout
    );

    // Removing by address and by name is one commit, and asks nothing.
    let done = ok(
        path,
        &["detach", "Merge fix", pr, "old.log", "--agent", "claude", "--json"],
    );
    assert_eq!(
        done["removed"],
        serde_json::json!(["uhvesta-knowledge-base-pr-142.url", "old.log"])
    );
    let list = ok(path, &["attachments", "Merge fix", "--json"]);
    assert_eq!(list.as_array().unwrap().len(), 1);
    let log = kb_in(path, &["log", "Merge fix"], None);
    assert!(
        log.stdout
            .contains("detach: Merge fix uhvesta/knowledge-base #142, old.log"),
        "{}",
        log.stdout
    );

    // Undo brings both back.
    ok(path, &["undo", "--agent", "claude", "--json"]);
    let list = ok(path, &["attachments", "Merge fix", "--json"]);
    assert_eq!(list.as_array().unwrap().len(), 3);

    // --links takes every link and keeps the file; --all takes the rest.
    ok(path, &["detach", "Merge fix", "--links", "--agent", "claude", "--json"]);
    let list = ok(path, &["attachments", "Merge fix", "--json"]);
    let names: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["old.log"]);
    ok(path, &["detach", "Merge fix", "--all", "--agent", "claude", "--json"]);
    assert!(
        ok(path, &["attachments", "Merge fix", "--json"])
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Neither a name nor --all is an error.
    let run = kb_in(path, &["detach", "Merge fix", "--agent", "claude"], None);
    assert_ne!(run.code, 0);
}

#[test]
fn writes_from_many_processes_at_once_all_land() {
    let dir = vault();
    let d = dir.path();
    ok(d, &["new", "Shared", "--json"]);
    // The CLI, kb serve and the desktop app each write with their own
    // process; none of their changes may be lost when they overlap.
    let writers: Vec<_> = (0..8)
        .map(|i| {
            Command::new(std::path::absolute(env!("CARGO_BIN_EXE_kb")).unwrap())
                .args([
                    "note",
                    "append",
                    "Shared",
                    "--section",
                    "Log",
                    "--body",
                    &format!("entry {i}"),
                    "--json",
                ])
                .current_dir(d)
                .env("HOSTNAME", "test")
                .env("KB_HOME", home())
                .env_remove("KB_AGENT")
                .env_remove("KB_VAULT")
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for writer in writers {
        let out = writer.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let shown = ok(d, &["show", "Shared", "--json"]);
    let text = shown.to_string();
    for i in 0..8 {
        assert!(text.contains(&format!("entry {i}")), "entry {i} was lost: {text}");
    }
    let log = ok(d, &["log", "Shared", "--json"]);
    assert_eq!(log.as_array().unwrap().len(), 9, "{log}");
}

#[test]
fn archived_notes_leave_the_list_and_cant_be_changed_until_unarchived() {
    let dir = vault();
    ok(dir.path(), &["new", "Plan", "--json"]);
    ok(dir.path(), &["new", "Other", "--json"]);
    ok(dir.path(), &["archive", "Plan", "--json"]);

    let listed = ok(dir.path(), &["ls", "--json"]);
    let titles: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Other"]);
    let archived = ok(dir.path(), &["ls", "--status", "archived", "--json"]);
    assert_eq!(archived.as_array().unwrap().len(), 1);

    let refused = kb_in(dir.path(), &["todo", "add", "Plan", "more", "--json"], None);
    assert_ne!(refused.code, 0);
    assert!(refused.error()["message"].as_str().unwrap().contains("kb unarchive"));

    ok(dir.path(), &["unarchive", "Plan", "--json"]);
    let shown = ok(dir.path(), &["show", "Plan", "--json"]);
    assert_eq!(shown["note"]["status"], "todo");
}

#[test]
fn a_note_keeps_a_todo_list_and_links_in_its_text() {
    let dir = vault();
    ok(dir.path(), &["new", "Plan", "--json"]);
    ok(dir.path(), &["new", "Other", "--json"]);
    ok(dir.path(), &["todo", "add", "Plan", "write", "the", "spec", "--json"]);
    ok(dir.path(), &["todo", "add", "Plan", "ship it", "--json"]);
    ok(dir.path(), &["todo", "done", "Plan", "1", "--json"]);
    let todos = ok(dir.path(), &["todo", "ls", "Plan", "--json"]);
    assert_eq!(todos[0]["text"], "write the spec");
    assert_eq!(todos[0]["done"], true);
    assert_eq!(todos[1]["done"], false);
    ok(
        dir.path(),
        &["link", "Plan", "Other", "--label", "blocked by", "--json"],
    );

    let text = std::fs::read_to_string(dir.path().join("plan.md")).unwrap();
    assert!(
        text.contains("## Todo\n\n- [x] write the spec\n- [ ] ship it\n"),
        "{text}"
    );
    assert!(text.contains("## Links\n\n- blocked by:: [[Other]]\n"), "{text}");
    assert!(!text.contains("links:"), "{text}");

    ok(dir.path(), &["todo", "rm", "Plan", "2", "--json"]);
    let todos = ok(dir.path(), &["todo", "ls", "Plan", "--json"]);
    assert_eq!(todos.as_array().unwrap().len(), 1);
    let bad = kb_in(dir.path(), &["todo", "done", "Plan", "9", "--json"], None);
    assert_ne!(bad.code, 0);
}

#[test]
fn finished_to_dos_compact_into_one_pill_and_later_ones_follow_it() {
    let dir = vault();
    ok(dir.path(), &["new", "Plan", "--json"]);
    for item in ["write the spec", "ship it", "tell the team"] {
        ok(dir.path(), &["todo", "add", "Plan", item, "--json"]);
    }
    ok(dir.path(), &["todo", "done", "Plan", "1", "--json"]);
    ok(dir.path(), &["todo", "done", "Plan", "3", "--json"]);
    ok(dir.path(), &["todo", "compact", "Plan", "--json"]);
    let text = std::fs::read_to_string(dir.path().join("plan.md")).unwrap();
    assert!(
        !text.contains("write the spec") && !text.contains("tell the team"),
        "{text}"
    );
    assert!(text.contains("|2 done to-dos}}\n- [ ] ship it\n"), "{text}");

    // A later to-do goes after the pill, and compacting again folds the
    // old pill into one new one.
    ok(dir.path(), &["todo", "add", "Plan", "write the post", "--json"]);
    ok(dir.path(), &["todo", "done", "Plan", "1", "--json"]);
    ok(dir.path(), &["todo", "compact", "Plan", "--json"]);
    let text = std::fs::read_to_string(dir.path().join("plan.md")).unwrap();
    assert_eq!(text.matches("{{compacted:").count(), 1, "{text}");
    assert!(text.contains("|3 done to-dos}}\n- [ ] write the post\n"), "{text}");
    let todos = ok(dir.path(), &["todo", "ls", "Plan", "--json"]);
    assert_eq!(todos.as_array().unwrap().len(), 1, "{todos}");
    let shown = ok(dir.path(), &["show", "Plan", "--json"]);
    let id = shown["pills"][0]["id"].as_str().unwrap().to_string();
    let opened = ok(dir.path(), &["expand", "Plan", &id, "--json"]);
    let opened = opened.to_string();
    for item in ["write the spec", "tell the team", "ship it"] {
        assert!(opened.contains(item), "{opened}");
    }

    // Nothing finished: nothing to compact.
    let none = kb_in(dir.path(), &["todo", "compact", "Plan"], None);
    assert_ne!(none.code, 0);
}

#[test]
fn text_compacts_into_a_pill_that_an_agent_opens_on_purpose() {
    let dir = vault();
    ok(dir.path(), &["new", "Run", "--json"]);
    ok(dir.path(), &["todo", "add", "Run", "check the rows", "--json"]);
    // There's no compacting by heading: the heading's lines go by text.
    let by_heading = kb_in(dir.path(), &["compact", "Run", "Todo"], None);
    assert_ne!(by_heading.code, 0);
    ok(
        dir.path(),
        &[
            "compact",
            "Run",
            "--text",
            "## Todo\n\n- [ ] check the rows",
            "--summary",
            "One check, still open.",
            "--json",
        ],
    );
    let text = std::fs::read_to_string(dir.path().join("run.md")).unwrap();
    assert!(!text.contains("check the rows"), "{text}");
    let shown = ok(dir.path(), &["show", "Run", "--json"]);
    let id = shown["pills"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(shown["pills"][0]["label"], "One check, still open.");
    let body = shown["body"].as_str().unwrap();
    assert!(
        body.contains(&format!("{{{{compacted:{id}|One check, still open.}}}}")) && !body.contains("check the rows"),
        "{body}"
    );
    // Plain `kb show` leaves the pill closed and says how to open it.
    let plain = kb_in(dir.path(), &["show", "Run"], None);
    assert!(!plain.stdout.contains("check the rows"), "{}", plain.stdout);
    assert!(
        plain.stderr.contains(&format!("kb expand \"Run\" {id}")),
        "{}",
        plain.stderr
    );
    let open = kb_in(dir.path(), &["expand", "Run", &id], None);
    assert_eq!(open.code, 0, "{}", open.stderr);
    assert!(open.stdout.contains("- [ ] check the rows"), "{}", open.stdout);
    // Compacting everything takes the pill inside a new one, and expanding
    // the new one shows the old one still closed.
    let all = kb_in(
        dir.path(),
        &["compact", "Run", "--summary", "-", "--json"],
        Some("All of it."),
    );
    assert_eq!(all.code, 0, "{}", all.stderr);
    let shown = ok(dir.path(), &["show", "Run", "--json"]);
    assert_eq!(shown["pills"].as_array().unwrap().len(), 1);
    let outer = ok(dir.path(), &["expand", "Run", "all of it", "--json"]);
    let inner = outer["text"].as_str().unwrap();
    assert!(inner.contains(&id) && !inner.contains("check the rows"), "{inner}");
    ok(dir.path(), &["uncompact", "Run", "All of it.", "--json"]);
    ok(dir.path(), &["uncompact", "Run", &id, "--json"]);
    let text = std::fs::read_to_string(dir.path().join("run.md")).unwrap();
    assert!(!text.contains("{{compacted:"), "{text}");
    assert!(text.contains("- [ ] check the rows"), "{text}");
    let bad = kb_in(dir.path(), &["compact", "Run", "Missing", "--json"], None);
    assert_ne!(bad.code, 0);
    let bad = kb_in(dir.path(), &["expand", "Run", "nope"], None);
    assert_ne!(bad.code, 0);
}

#[test]
fn highlighted_text_or_lines_compact_where_they_are() {
    let dir = vault();
    ok(dir.path(), &["new", "Cache", "--json"]);
    ok(
        dir.path(),
        &[
            "note",
            "append",
            "Cache",
            "--section",
            "Notes",
            "--body",
            "We tried three ways to cache it, and one stuck.\n\nStep one.\nStep two.\nStep one.",
            "--json",
        ],
    );
    let before = ok(dir.path(), &["show", "Cache", "--json"])["body"]
        .as_str()
        .unwrap()
        .to_string();
    ok(
        dir.path(),
        &["compact", "Cache", "--text", "three ways to cache it", "--json"],
    );
    let shown = ok(dir.path(), &["show", "Cache", "--json"]);
    let words = shown["pills"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(shown["pills"][0]["label"], "three ways to cache it");
    let body = shown["body"].as_str().unwrap();
    assert!(
        body.contains(&format!(
            "We tried {{{{compacted:{words}|three ways to cache it}}}}, and one stuck."
        )),
        "{body}"
    );
    // Text that's there twice needs to say which.
    let twice = kb_in(dir.path(), &["compact", "Cache", "--text", "Step one.", "--json"], None);
    assert_ne!(twice.code, 0);
    assert!(twice.stderr.contains("2 times"), "{}", twice.stderr);
    let missing = kb_in(dir.path(), &["compact", "Cache", "--text", "nope", "--json"], None);
    assert_ne!(missing.code, 0);
    ok(
        dir.path(),
        &[
            "compact",
            "Cache",
            "--text",
            "Step one.",
            "--occurrence",
            "2",
            "-s",
            "Last step",
            "--json",
        ],
    );
    let body = ok(dir.path(), &["show", "Cache", "--json"])["body"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(body.contains("Step two.\n{{compacted:"), "{body}");
    // Whole lines, counted in the body as `kb show` prints it, with the
    // pill among them going along.
    let first = body.lines().position(|l| l == "Step one.").unwrap() + 1;
    ok(
        dir.path(),
        &[
            "compact",
            "Cache",
            "--lines",
            &format!("{}-{}", first, first + 2),
            "--json",
        ],
    );
    let shown = ok(dir.path(), &["show", "Cache", "--json"]);
    assert_eq!(shown["pills"].as_array().unwrap().len(), 2);
    let bad = kb_in(dir.path(), &["compact", "Cache", "--lines", "90-99", "--json"], None);
    assert_ne!(bad.code, 0);
    let bad = kb_in(dir.path(), &["compact", "Cache", "--lines", "3-1", "--json"], None);
    assert_ne!(bad.code, 0);
    // Uncompacting each puts the text back exactly as it was.
    for pill in shown["pills"].as_array().unwrap().iter().rev() {
        ok(
            dir.path(),
            &["uncompact", "Cache", pill["id"].as_str().unwrap(), "--json"],
        );
    }
    let shown = ok(dir.path(), &["show", "Cache", "--json"]);
    let pill = shown["pills"][0]["id"].as_str().unwrap().to_string();
    ok(dir.path(), &["uncompact", "Cache", &pill, "--json"]);
    let shown = ok(dir.path(), &["show", "Cache", "--json"]);
    assert_eq!(shown["body"].as_str().unwrap(), before);
    assert!(shown["pills"].as_array().unwrap().is_empty());
}

#[test]
fn attached_diffs_print_and_take_comments_on_their_lines() {
    let dir = vault();
    let path = dir.path();
    ok(path, &["new", "Review", "--agent", "claude", "--json"]);
    let patch = "diff --git a/src/sync.rs b/src/sync.rs\n--- a/src/sync.rs\n+++ b/src/sync.rs\n@@ -1,3 +1,3 @@\n fn sync() {\n-    pull();\n+    pull_and_merge();\n }\n";
    let run = kb_in(
        path,
        &["attach", "Review", "-", "--name", "fix.diff", "--json"],
        Some(patch),
    );
    assert_eq!(run.code, 0, "{}", run.stderr);

    let shown = kb_in(path, &["diff", "Review", "--attachment", "fix.diff"], None);
    assert_eq!(shown.code, 0, "{}", shown.stderr);
    assert_eq!(shown.stdout, patch);

    let thread = ok(
        path,
        &[
            "comments",
            "add",
            "Review",
            "--file",
            "sync.rs",
            "--line",
            "2",
            "--body",
            "Why merge here?",
            "--agent",
            "claude",
            "--json",
        ],
    );
    assert_eq!(thread["quote"], "    pull_and_merge();");
    assert_eq!(thread["code"]["path"], "src/sync.rs");
    assert_eq!(thread["code"]["side"], "new");
    assert_eq!(thread["code"]["attachment"], "fix.diff");
    ok(
        path,
        &[
            "comments",
            "add",
            "Review",
            "--file",
            "src/sync.rs",
            "--line",
            "1-2",
            "--side",
            "old",
            "--body",
            "Was fine",
            "--json",
        ],
    );

    let list = kb_in(path, &["comments", "list", "Review"], None);
    assert!(
        list.stdout.contains("src/sync.rs:2  \"pull_and_merge();\""),
        "{}",
        list.stdout
    );
    assert!(list.stdout.contains("src/sync.rs:1-2 (old)"), "{}", list.stdout);

    // A line past the end, and a file that isn't in the diff, are errors.
    let run = kb_in(
        path,
        &[
            "comments",
            "add",
            "Review",
            "--file",
            "src/sync.rs",
            "--line",
            "40",
            "--body",
            "x",
        ],
        None,
    );
    assert_ne!(run.code, 0);
    let run = kb_in(
        path,
        &[
            "comments", "add", "Review", "--file", "nope.rs", "--line", "1", "--body", "x",
        ],
        None,
    );
    assert_ne!(run.code, 0);
}

#[test]
fn a_pull_request_diff_comes_from_the_vault_cache() {
    let dir = vault();
    let path = dir.path();
    ok(path, &["new", "Review", "--json"]);
    ok(path, &["attach", "Review", "https://github.com/o/r/pull/7", "--json"]);
    // Fetched before, so nothing goes to the network.
    let cache = path.join(".kb/cache/pulls");
    std::fs::create_dir_all(&cache).unwrap();
    let patch = "diff --git a/a.py b/a.py\n--- a/a.py\n+++ b/a.py\n@@ -1 +1,2 @@\n x = 1\n+y = 2\n";
    std::fs::write(cache.join("o-r-7.diff"), patch).unwrap();

    let diff = ok(path, &["diff", "Review", "--attachment", "o/r #7", "--json"]);
    assert_eq!(diff["source"], "pull");
    assert_eq!(diff["text"], patch);
    let thread = ok(
        path,
        &[
            "comments", "add", "Review", "--file", "a.py", "--line", "2", "--body", "Name it", "--json",
        ],
    );
    assert_eq!(thread["quote"], "y = 2");
    assert_eq!(thread["code"]["attachment"], "o-r-pr-7.url");
}

#[test]
fn a_note_can_have_a_due_date_and_lose_it() {
    let dir = vault();
    let d = dir.path();
    let made = ok(d, &["new", "Ship the beta", "--due", "2027-01-15", "--json"]);
    assert_eq!(made["note"]["due"], "2027-01-15");
    ok(d, &["new", "No date", "--json"]);
    assert!(
        std::fs::read_to_string(d.join("ship-the-beta.md"))
            .unwrap()
            .contains("due: 2027-01-15")
    );

    let set = ok(d, &["due", "No date", "2027-01-02", "--json"]);
    assert_eq!(set["note"]["due"], "2027-01-02");
    let listed = ok(d, &["ls", "--due", "--json"]);
    let titles: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["No date", "Ship the beta"]);
    assert_eq!(ok(d, &["due", "Ship the beta", "--json"])["due"], "2027-01-15");

    let cleared = ok(d, &["due", "Ship the beta", "--clear", "--json"]);
    assert!(cleared["note"].get("due").is_none());
    assert_eq!(ok(d, &["ls", "--due", "--json"]).as_array().unwrap().len(), 1);

    let wrong = kb_in(d, &["due", "No date", "soon"], None);
    assert_ne!(wrong.code, 0);
    assert!(wrong.stderr.contains("isn't a date"), "{}", wrong.stderr);
    // kb manages the field, so metadata can't set it.
    let meta = kb_in(d, &["meta", "set", "No date", "due=2027-02-01"], None);
    assert_ne!(meta.code, 0);
}

#[test]
fn one_bad_note_is_named_and_the_rest_still_list() {
    let dir = vault();
    let d = dir.path();
    for title in ["One", "Two", "Three"] {
        ok(d, &["new", title, "--json"]);
    }
    std::fs::write(
        d.join("standup.md"),
        "---\ntitle: Standup: notes for Tuesday\n---\nhi\n",
    )
    .unwrap();
    for args in [&["ls", "--json"][..], &["tree", "--json"]] {
        let run = kb_in(d, args, None);
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
        // Stdout is the same list as ever, for scripts; stderr names the file.
        let notes: Value = serde_json::from_str(&run.stdout).unwrap();
        assert_eq!(notes.as_array().unwrap().len(), 3, "{notes}");
        assert!(run.stderr.starts_with("kb: left out standup.md: "), "{}", run.stderr);
    }
    assert_eq!(ok(d, &["show", "Two", "--json"])["note"]["title"], "Two");
    let run = kb_in(d, &["show", "standup"], None);
    assert_eq!(run.code, 4);
    assert!(run.stderr.contains("isn't valid YAML"), "{}", run.stderr);
}
