//! `kb skill`: installing the agent skills into a home folder or a repo.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn kb(home: &Path, args: &[&str]) -> (i32, Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_kb"))
        .args(args)
        .arg("--json")
        .env("HOME", home)
        .env("USERPROFILE", home)
        .output()
        .unwrap();
    let text = if out.status.success() { out.stdout } else { out.stderr };
    (out.status.code().unwrap(), serde_json::from_slice(&text).unwrap())
}

fn outcomes(steps: &Value) -> Vec<String> {
    steps
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["outcome"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn installs_for_the_agents_set_up_in_the_home_folder() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".claude")).unwrap();
    std::fs::create_dir(home.path().join(".copilot")).unwrap();
    let (code, steps) = kb(home.path(), &["skill", "install"]);
    assert_eq!(code, 0);
    assert_eq!(outcomes(&steps), ["installed"; 4]);
    for path in [
        ".claude/skills/kb/SKILL.md",
        ".claude/skills/kb-handoff/SKILL.md",
        ".copilot/skills/kb/SKILL.md",
    ] {
        assert!(home.path().join(path).is_file(), "{path}");
    }
    assert!(!home.path().join(".agents").exists());

    let (_, again) = kb(home.path(), &["skill", "install"]);
    assert_eq!(outcomes(&again), ["up_to_date"; 4]);
}

#[test]
fn says_so_when_no_agent_is_set_up() {
    let home = tempfile::tempdir().unwrap();
    let (code, err) = kb(home.path(), &["skill", "install"]);
    assert_eq!(code, 2);
    assert!(err["error"]["message"].as_str().unwrap().contains("--for"));
}

#[test]
fn installs_for_named_agents_in_their_own_folders() {
    let home = tempfile::tempdir().unwrap();
    kb(
        home.path(),
        &["skill", "install", "--for", "codex", "--for", "antigravity"],
    );
    assert!(home.path().join(".agents/skills/kb/SKILL.md").is_file());
    assert!(home.path().join(".gemini/config/skills/kb-handoff/SKILL.md").is_file());
}

#[test]
fn updates_untouched_copies_but_keeps_edited_ones() {
    let home = tempfile::tempdir().unwrap();
    kb(home.path(), &["skill", "install", "--for", "claude"]);
    let kb_skill = home.path().join(".claude/skills/kb/SKILL.md");
    let handoff = home.path().join(".claude/skills/kb-handoff/SKILL.md");
    // An older kb wrote a different version of kb-handoff (its stamp matches).
    std::fs::write(&handoff, "old version").unwrap();
    std::fs::write(
        home.path().join(".claude/skills/kb-handoff/.kb-installed"),
        fnv("old version"),
    )
    .unwrap();
    // The user edited the kb skill by hand.
    std::fs::write(&kb_skill, "my own notes").unwrap();

    let (_, steps) = kb(home.path(), &["skill", "install", "--for", "claude"]);
    assert_eq!(outcomes(&steps), ["kept_edited", "updated"]);
    assert_eq!(std::fs::read_to_string(&kb_skill).unwrap(), "my own notes");

    let (_, steps) = kb(home.path(), &["skill", "install", "--for", "claude", "--force"]);
    assert_eq!(outcomes(&steps), ["updated", "up_to_date"]);
}

#[test]
fn project_install_uses_repo_folders_and_uninstall_removes_only_ours() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let repo_path = repo.path().to_str().unwrap();
    let (_, steps) = kb(home.path(), &["skill", "install", "--project", repo_path]);
    // Claude, Copilot, and one shared folder for Codex and Antigravity.
    assert_eq!(steps.as_array().unwrap().len(), 6);
    for dir in [".claude/skills", ".agents/skills", ".github/skills"] {
        assert!(repo.path().join(dir).join("kb/SKILL.md").is_file(), "{dir}");
    }
    std::fs::create_dir_all(repo.path().join(".claude/skills/other")).unwrap();
    kb(home.path(), &["skill", "uninstall", "--project", repo_path]);
    assert!(!repo.path().join(".claude/skills/kb").exists());
    assert!(repo.path().join(".claude/skills/other").exists());
}

#[test]
fn show_prints_a_skill() {
    let home = tempfile::tempdir().unwrap();
    let (_, skill) = kb(home.path(), &["skill", "show", "kb-handoff"]);
    assert!(skill["text"].as_str().unwrap().contains("name: kb-handoff"));
    let (code, _) = kb(home.path(), &["skill", "show", "nope"]);
    assert_eq!(code, 2);
}

fn fnv(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        h ^= u64::from(byte);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}
