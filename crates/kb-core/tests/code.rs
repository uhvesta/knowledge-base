//! Attached code read as a diff, and comments on its lines.

use std::sync::Mutex;

use kb_core::attachments::code::{Fetch, Source};
use kb_core::ops::{Op, apply};
use kb_core::{Actor, CodeAnchor, NewNote, Place, Side, ThreadState, Vault};

const PATCH: &str = "diff --git a/src/sync.rs b/src/sync.rs\n--- a/src/sync.rs\n+++ b/src/sync.rs\n@@ -10,4 +10,5 @@ fn commit()\n let idle = 3000;\n-flush(idle);\n+let wait = idle * 2;\n+flush(wait);\n log();\n done();\n";

fn vault() -> (tempfile::TempDir, Vault) {
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::init(dir.path(), Actor::Cli { machine: "test".into() }).unwrap();
    vault
        .create(NewNote {
            title: "Review".into(),
            ..NewNote::default()
        })
        .unwrap();
    (dir, vault)
}

fn anchor(attachment: Option<&str>, path: &str, side: Side, start: usize, end: usize) -> CodeAnchor {
    CodeAnchor {
        attachment: attachment.map(str::to_string),
        path: path.into(),
        side,
        start,
        end,
    }
}

#[test]
fn a_comment_on_lines_of_an_attached_patch_quotes_them() {
    let (_dir, vault) = vault();
    vault
        .attach("Review", "fix.diff", PATCH.as_bytes(), Place::Embed)
        .unwrap();
    let diff = vault.attachment_diff("Review", "fix.diff", None, None, false).unwrap();
    assert_eq!(diff.source, Source::Patch);
    assert_eq!(diff.text, PATCH);
    // The path is found by its end, and the attachment by the path.
    let thread = vault
        .add_code_comment("Review", anchor(None, "sync.rs", Side::New, 11, 12), "Why twice?")
        .unwrap();
    assert_eq!(thread.quote, "let wait = idle * 2;\nflush(wait);");
    assert_eq!(thread.state, ThreadState::Open);
    let code = thread.code.clone().unwrap();
    assert_eq!(code.attachment.as_deref(), Some("fix.diff"));
    assert_eq!(code.label(), "src/sync.rs:11-12");
    let old = vault
        .add_code_comment(
            "Review",
            anchor(Some("fix.diff"), "src/sync.rs", Side::Old, 11, 11),
            "gone",
        )
        .unwrap();
    assert_eq!(old.quote, "flush(idle);");
    assert_eq!(old.code.unwrap().label(), "src/sync.rs:11 (old)");
    // It lists with the note's other comments.
    let threads = vault.comments("Review").unwrap();
    assert_eq!(threads.len(), 2);
    // Lines the diff doesn't show, and files it doesn't have, are refused.
    let err = vault
        .add_code_comment("Review", anchor(None, "src/sync.rs", Side::New, 40, 41), "x")
        .unwrap_err();
    assert!(err.to_string().contains("doesn't show lines 40-41"), "{err}");
    assert!(
        vault
            .add_code_comment("Review", anchor(None, "src/other.rs", Side::New, 1, 1), "x")
            .is_err()
    );
    // The op the app sends does the same.
    let op: Op = serde_json::from_str(
        r#"{"op":"code_comment","note":"Review","attachment":"fix.diff","path":"src/sync.rs","side":"new","start":10,"end":10,"body":"ok"}"#,
    )
    .unwrap();
    let out = apply(&vault, op).unwrap();
    assert_eq!(out["quote"], "let idle = 3000;");
    assert_eq!(out["code"]["start"], 10);
}

#[test]
fn a_code_file_shows_what_its_newest_version_changed() {
    let (_dir, vault) = vault();
    vault
        .attach("Review", "main.rs", b"fn main() {\n    a();\n}\n", Place::Link)
        .unwrap();
    let first = vault.attachment_diff("Review", "main.rs", None, None, false).unwrap();
    assert_eq!(first.source, Source::Versions);
    assert_eq!(first.detail, "its first version");
    assert!(first.text.contains("+fn main() {"), "{}", first.text);
    vault
        .attach("Review", "main.rs", b"fn main() {\n    b();\n}\n", Place::Link)
        .unwrap();
    let second = vault.attachment_diff("Review", "main.rs", None, None, false).unwrap();
    assert!(second.text.contains("-    a();\n+    b();"), "{}", second.text);
    assert!(second.detail.starts_with("compared with "), "{}", second.detail);
    let thread = vault
        .add_code_comment("Review", anchor(Some("main.rs"), "main.rs", Side::New, 2, 2), "b?")
        .unwrap();
    assert_eq!(thread.quote, "    b();");
}

struct Fixture {
    asked: Mutex<usize>,
}

impl Fetch for Fixture {
    fn get(&self, url: &str, _: &[(&str, &str)]) -> Result<Vec<u8>, String> {
        *self.asked.lock().unwrap() += 1;
        assert!(url.contains("o/r"), "{url}");
        Ok(PATCH.as_bytes().to_vec())
    }
}

#[test]
fn a_pull_request_is_fetched_once_and_read_from_the_cache_after() {
    let (dir, vault) = vault();
    let (_, name) = vault
        .attach_link("Review", "https://github.com/o/r/pull/7", None, Place::None)
        .unwrap();
    // Not fetched yet, and nothing to fetch with.
    let err = vault.attachment_diff("Review", &name, None, None, false).unwrap_err();
    assert!(err.to_string().contains("hasn't been fetched yet"), "{err}");
    let fetch = Fixture { asked: Mutex::new(0) };
    let diff = vault
        .attachment_diff("Review", &name, None, Some(&fetch), false)
        .unwrap();
    assert_eq!(diff.source, Source::Pull);
    assert_eq!(diff.title, "o/r #7");
    assert_eq!(diff.text, PATCH);
    assert!(dir.path().join(".kb/cache/pulls/o-r-7.diff").exists());
    // Offline after that, and found by what it points at too.
    let again = vault.attachment_diff("Review", "o/r #7", None, None, false).unwrap();
    assert_eq!(again.text, PATCH);
    vault
        .attachment_diff("Review", &name, None, Some(&fetch), false)
        .unwrap();
    assert_eq!(*fetch.asked.lock().unwrap(), 1);
    vault
        .attachment_diff("Review", &name, None, Some(&fetch), true)
        .unwrap();
    assert_eq!(*fetch.asked.lock().unwrap(), 2);
    // A comment on it anchors to the pull request.
    let thread = vault
        .add_code_comment("Review", anchor(None, "src/sync.rs", Side::New, 13, 14), "fine")
        .unwrap();
    assert_eq!(thread.code.unwrap().attachment.as_deref(), Some(name.as_str()));
    // The cache isn't committed.
    assert_eq!(vault.uncommitted().unwrap(), 0);
}

#[test]
fn a_picture_has_no_diff() {
    let (_dir, vault) = vault();
    vault.attach("Review", "shot.png", b"\x89PNG", Place::None).unwrap();
    assert!(vault.attachment_diff("Review", "shot.png", None, None, false).is_err());
    assert!(vault.attachment_diff("Review", "nope.diff", None, None, false).is_err());
}
