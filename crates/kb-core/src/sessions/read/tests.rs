use serde_json::json;

use super::*;

/// A session file as Claude Code writes one, a line at a time.
struct File {
    dir: tempfile::TempDir,
    calls: usize,
}

impl File {
    fn new() -> File {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("s.jsonl"), "").unwrap();
        File { dir, calls: 0 }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("s.jsonl")
    }

    fn add(&self, kind: &str, minute: u32, content: Value) {
        use std::io::Write;
        let line = json!({
            "type": kind, "isSidechain": false, "sessionId": "s", "cwd": "/code/app", "gitBranch": "SYNC-9-fix",
            "timestamp": format!("2026-12-21T19:{minute:02}:00.000Z"),
            "message": { "role": kind, "content": content }
        });
        let mut file = std::fs::OpenOptions::new().append(true).open(self.path()).unwrap();
        writeln!(file, "{line}").unwrap();
    }

    fn run(&mut self, minute: u32, command: &str, output: &str, failed: bool) {
        self.calls += 1;
        let id = format!("t{}", self.calls);
        let call = json!([{ "type": "tool_use", "id": id, "name": "Bash", "input": { "command": command } }]);
        self.add("assistant", minute, call);
        let result = json!([{ "type": "tool_result", "tool_use_id": id, "is_error": failed, "content": output }]);
        self.add("user", minute, result);
    }
}

fn reader() -> Reader {
    Reader::new("0f9c2d4e", "claude-code", "laptop")
}

fn asked(record: &Session) -> Vec<&str> {
    record.asked.iter().map(|a| a.text.as_str()).collect()
}

#[test]
fn keeps_what_happened_and_nothing_else() {
    let mut file = File::new();
    file.add(
        "user",
        1,
        json!("fix the Bazel job for SYNC-412,\nit fails in CI. my password is hunter2"),
    );
    file.add("user", 1, json!("<system-reminder>be nice</system-reminder>"));
    let timed_out = "Loading\n\u{1b}[31mERROR:\u{1b}[0m Error downloading [https://musl.libc.org/musl-1.2.3.tar.gz]: connect timed out\nFAILED";
    file.run(2, "bazel test //...", timed_out, true);
    file.run(3, "bazel test //...", &timed_out.replace("1.2.3", "1.2.4"), true);
    file.run(4, "grep -r foo", "", true);
    file.run(5, "cargo test", "test result: ok. 12 passed; 0 failed", false);
    let edit = json!([{ "type": "tool_use", "id": "e", "name": "Edit", "input": { "file_path": "/code/app/.github/workflows/ci.yml" } }]);
    file.add("assistant", 6, edit);
    file.run(
        7,
        "git commit -m x",
        "[SYNC-9-fix 8af956a] CI: a cache for downloads\n 1 file changed",
        false,
    );
    file.add(
        "assistant",
        8,
        json!([{ "type": "text", "text": "Downloads now have\n\ntheir own cache." }]),
    );

    let mut reader = reader();
    reader.read(&file.path()).unwrap();
    let r = &reader.record;
    assert_eq!(
        asked(r),
        ["fix the Bazel job for SYNC-412, it fails in CI. my password is [removed]"]
    );
    assert_eq!(r.said.as_deref(), Some("Downloads now have\n\ntheir own cache."));
    assert_eq!(r.failures.len(), 1, "{:?}", r.failures);
    assert_eq!(
        (r.failures[0].times, r.failures[0].command.as_str()),
        (2, "bazel test //...")
    );
    assert!(r.failures[0].error.contains("connect timed out"));
    assert_eq!(
        r.commits,
        [CommitMade {
            at: "2026-12-21T19:07:00Z".parse().unwrap(),
            id: "8af956a".into(),
            summary: "CI: a cache for downloads".into()
        }]
    );
    assert_eq!(r.files, [".github/workflows/ci.yml"]);
    assert_eq!(r.tickets, ["SYNC-412", "SYNC-9"]);
    assert_eq!(r.topics, ["infra", "ci", "bazel", "tests"]);
    assert_eq!(r.branch.as_deref(), Some("SYNC-9-fix"));
    assert_eq!(
        (r.started.to_string(), r.ended.to_string()),
        ("2026-12-21T19:01:00Z".into(), "2026-12-21T19:08:00Z".into())
    );
}

#[test]
fn reads_on_from_where_it_was() {
    let mut file = File::new();
    file.add("user", 1, json!("start"));
    let mut in_parts = reader();
    in_parts.read(&file.path()).unwrap();
    // As it's kept between turns.
    let kept = serde_json::to_string(&in_parts).unwrap();
    let mut in_parts: Reader = serde_json::from_str(&kept).unwrap();
    file.run(2, "make", "error: no rule to make target `x`", true);
    file.add("user", 3, json!([{ "type": "text", "text": "go on" }]));
    in_parts.read(&file.path()).unwrap();
    // Half a line is left for next time.
    let mut whole = std::fs::read_to_string(file.path()).unwrap();
    whole.push_str("{\"type\":\"user\"");
    std::fs::write(file.path(), &whole).unwrap();
    in_parts.read(&file.path()).unwrap();
    let mut at_once = reader();
    at_once.read(&file.path()).unwrap();
    assert_eq!(in_parts.record, at_once.record);
    assert_eq!(asked(&in_parts.record), ["start", "go on"]);
    assert_eq!(in_parts.record.failures.len(), 1);
}

#[test]
fn leaves_out_helpers_and_long_text() {
    let file = File::new();
    file.add("user", 1, json!("word ".repeat(400)));
    let helper = json!({ "type": "user", "isSidechain": true, "message": { "content": "helper's brief" } });
    let mut text = std::fs::read_to_string(file.path()).unwrap();
    text.push_str(&format!("{helper}\nnot json\n"));
    std::fs::write(file.path(), text).unwrap();
    let mut reader = reader();
    reader.read(&file.path()).unwrap();
    assert_eq!(reader.record.asked.len(), 1);
    assert_eq!(reader.record.asked[0].text.chars().count(), FIRST_ASKED);
}

#[test]
fn the_same_problem_reads_the_same_on_another_day() {
    let log = "test\tRun tests\t2026-12-22T17:31:20.123Z ##[error]The job was not acquired by Runner of type hosted";
    assert_eq!(
        error_lines(log),
        ["error: The job was not acquired by Runner of type hosted"]
    );
    let same = |a: &str, b: &str| assert_eq!(signature(a), signature(b));
    same(
        "thread 'a::b' panicked at crates/kb/src/run.rs:12:5",
        "thread 'a::b' panicked at /home/x/crates/kb/src/run.rs:99:1",
    );
    same(
        "curl: (28) timed out after 10001 ms",
        "curl: (28) timed out after 30000 ms",
    );
    assert_ne!(signature("connect timed out"), signature("permission denied"));
    assert_eq!(error_lines("all good\nnothing to see"), [""; 0]);
}

#[test]
fn tells_tickets_from_other_codes() {
    assert_eq!(
        tickets("SYNC-412 and (AB2-7), feat/SYNC-9-x"),
        ["SYNC-412", "AB2-7", "SYNC-9"]
    );
    assert_eq!(tickets("UTF-8, SHA-256, e2e-1, X-1, 2026-12-21, ISO-8601"), [""; 0]);
    assert_eq!(
        pulls("see https://github.com/o/app/pull/12#issuecomment-3, and https://github.com/o/app/issues/4"),
        ["https://github.com/o/app/pull/12"]
    );
}

#[test]
fn a_long_session_keeps_some_of_each_day_and_counts_the_rest() {
    let file = File::new();
    let day = |day: u32| {
        let line = |i: u32| {
            json!({ "type": "user", "timestamp": format!("2026-12-{day}T20:{i:02}:00Z"), "message": { "content": format!("thing {i}") } }).to_string()
        };
        (0..30).map(line).collect::<Vec<_>>().join("\n") + "\n"
    };
    std::fs::write(file.path(), day(20) + &day(21)).unwrap();
    let mut reader = reader();
    reader.read(&file.path()).unwrap();
    assert_eq!((reader.record.asked.len(), reader.record.more_asked), (30, 30));
    let last = reader.record.asked.last().unwrap();
    assert_eq!(
        (last.at.to_string().as_str(), last.text.as_str()),
        ("2026-12-21T20:14:00Z", "thing 14")
    );
}

#[test]
fn finds_the_telling_lines_among_a_tools_own() {
    let output = "Running checks\nFAILED: Multiple head revisions are present for given argument 'head'\nmake: *** [Makefile:41: check] Error 1";
    assert_eq!(
        error_lines(output),
        ["FAILED: Multiple head revisions are present for given argument 'head'"]
    );
    assert_eq!(error_lines("make: *** [Makefile:41: check] Error 1").len(), 1);
    assert_eq!(error_lines("test result: ok. 12 passed; 0 failed"), [""; 0]);
}
