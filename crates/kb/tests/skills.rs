//! `kb install-skills` and `kb skill`: a plugin for the agents that have
//! plugins, skills for Codex and for a repository.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// Runs kb with `home` as the home folder, and `bin` as the only place it
/// looks for an agent's command.
fn kb_with(home: &Path, bin: &Path, args: &[&str]) -> (i32, Value) {
    let out = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_kb")).unwrap())
        .args(args)
        .arg("--json")
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("KB_HOME", home.join(".kb-home"))
        .env("KB_AGENT_CLI_PATH", bin)
        // The mode kb keeps, and VS Code's settings, in the test's home.
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("AGENT_SETUP_VSCODE_CONFIG", home.join(".vscode-config"))
        .output()
        .unwrap();
    let text = if out.status.success() { out.stdout } else { out.stderr };
    (out.status.code().unwrap(), serde_json::from_slice(&text).unwrap())
}

/// Runs kb where no agent's command is installed.
fn kb(home: &Path, args: &[&str]) -> (i32, Value) {
    let none = home.join(".no-agent-commands");
    std::fs::create_dir_all(&none).unwrap();
    kb_with(home, &none, args)
}

fn outcomes(steps: &Value) -> Vec<String> {
    steps
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["outcome"].as_str().unwrap().to_string())
        .collect()
}

fn notes(step: &Value) -> String {
    step["notes"]
        .as_array()
        .map(|n| n.iter().filter_map(|n| n.as_str()).collect::<Vec<_>>().join("\n"))
        .unwrap_or_default()
}

#[test]
fn installs_a_plugin_for_the_agents_set_up_in_the_home_folder() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".claude")).unwrap();
    std::fs::create_dir(home.path().join(".copilot")).unwrap();
    let (code, steps) = kb(home.path(), &["install-skills"]);
    assert_eq!(code, 0, "{steps}");
    assert_eq!(outcomes(&steps), ["installed"; 2]);
    assert_eq!(steps[0]["kind"], "plugin");
    for path in [
        ".claude/plugins/kb/.claude-plugin/plugin.json",
        ".claude/plugins/kb/.claude-plugin/marketplace.json",
        ".claude/plugins/kb/skills/kb/SKILL.md",
        ".claude/plugins/kb/skills/kb-handoff/SKILL.md",
        ".claude/plugins/kb/skills/kb-child/SKILL.md",
        ".claude/plugins/kb/.kb-manifest",
        ".copilot/installed-plugins/kb/plugin.json",
        ".copilot/installed-plugins/kb/com.github.copilot/agents/kb.agent.md",
        ".copilot/installed-plugins/kb/skills/kb/SKILL.md",
    ] {
        assert!(home.path().join(path).is_file(), "{path}");
    }
    let plugin: Value = serde_json::from_str(
        &std::fs::read_to_string(home.path().join(".claude/plugins/kb/.claude-plugin/plugin.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        plugin["skills"],
        serde_json::json!([
            "./skills/kb",
            "./skills/kb-push",
            "./skills/kb-pull",
            "./skills/kb-design-review",
            "./skills/kb-comments",
            "./skills/kb-capture",
            "./skills/kb-goal",
            "./skills/kb-child",
            "./skills/kb-handoff",
            "./skills/kb-compact",
            "./skills/remote-setup"
        ])
    );
    // With no `claude` command here, it says how to turn the plugin on.
    assert!(notes(&steps[0]).contains("claude plugin install kb@kb"), "{steps}");
    assert!(!home.path().join(".agents").exists());

    // `kb skill install` is the same command.
    let (_, again) = kb(home.path(), &["skill", "install"]);
    assert_eq!(outcomes(&again), ["up_to_date"; 2]);
}

#[test]
fn says_so_when_no_agent_is_set_up() {
    let home = tempfile::tempdir().unwrap();
    let (code, err) = kb(home.path(), &["install-skills"]);
    assert_eq!(code, 2);
    assert!(err["error"]["message"].as_str().unwrap().contains("--for"));
}

#[test]
fn codex_gets_skills_and_antigravity_a_plugin() {
    let home = tempfile::tempdir().unwrap();
    let (_, steps) = kb(
        home.path(),
        &["install-skills", "--for", "codex", "--for", "antigravity"],
    );
    // Codex gets each of the eleven skills; Antigravity gets one plugin.
    assert_eq!(steps.as_array().unwrap().len(), 12, "{steps}");
    assert!(home.path().join(".agents/skills/kb/SKILL.md").is_file());
    assert!(home.path().join(".agents/skills/kb-handoff/SKILL.md").is_file());
    assert!(home.path().join(".agents/skills/remote-setup/SKILL.md").is_file());
    let root = home.path().join(".gemini/config/plugins/kb");
    assert!(root.join("plugin.json").is_file());
    assert!(root.join("rules/AGENTS.md").is_file());
    assert!(root.join("skills/kb-handoff/SKILL.md").is_file());
}

#[test]
fn updating_a_plugin_keeps_your_own_files_and_uninstall_removes_only_ours() {
    let home = tempfile::tempdir().unwrap();
    kb(home.path(), &["install-skills", "--for", "antigravity"]);
    let root = home.path().join(".gemini/config/plugins/kb");
    std::fs::create_dir_all(root.join("rules")).unwrap();
    std::fs::write(root.join("rules/mine.md"), "my own rule").unwrap();
    // An older kb wrote a different manifest.
    std::fs::write(root.join("plugin.json"), "{\"name\": \"kb\", \"version\": \"0.0.1\"}").unwrap();

    let (_, status) = kb(home.path(), &["skill", "status"]);
    let antigravity = status
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["agents"][0] == "antigravity")
        .unwrap();
    assert_eq!(antigravity["outcome"], "outdated");

    let (_, steps) = kb(home.path(), &["install-skills", "--for", "antigravity"]);
    assert_eq!(outcomes(&steps), ["updated"]);
    assert!(
        std::fs::read_to_string(root.join("plugin.json"))
            .unwrap()
            .contains("Knowledge Base")
    );
    assert_eq!(
        std::fs::read_to_string(root.join("rules/mine.md")).unwrap(),
        "my own rule"
    );
    // Nothing left over from the swap.
    let leftovers: Vec<_> = std::fs::read_dir(root.parent().unwrap())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name() != "kb")
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    let (_, steps) = kb(home.path(), &["skill", "uninstall", "--for", "antigravity"]);
    assert_eq!(outcomes(&steps), ["removed"]);
    assert!(!root.join("plugin.json").exists());
    assert!(!root.join("skills").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("rules/mine.md")).unwrap(),
        "my own rule"
    );
}

#[test]
fn the_plugin_replaces_skill_copies_an_older_kb_made() {
    let home = tempfile::tempdir().unwrap();
    // What an older kb installed for Claude Code: plain skill copies.
    kb(
        home.path(),
        &[
            "skill",
            "install",
            "--project",
            home.path().to_str().unwrap(),
            "--for",
            "claude",
        ],
    );
    let old = home.path().join(".claude/skills");
    assert!(old.join("kb/SKILL.md").is_file());
    std::fs::write(old.join("kb-handoff/SKILL.md"), "edited by hand").unwrap();

    let (_, steps) = kb(home.path(), &["install-skills", "--for", "claude"]);
    assert!(!old.join("kb").exists(), "the untouched copy goes");
    assert!(old.join("kb-handoff/SKILL.md").is_file(), "the edited copy stays");
    assert!(notes(&steps[0]).contains("--force"), "{steps}");

    kb(home.path(), &["install-skills", "--for", "claude", "--force"]);
    assert!(!old.join("kb-handoff").exists());
}

#[test]
fn updates_untouched_skill_copies_but_keeps_edited_ones() {
    let home = tempfile::tempdir().unwrap();
    kb(home.path(), &["install-skills", "--for", "codex"]);
    let kb_skill = home.path().join(".agents/skills/kb/SKILL.md");
    let handoff = home.path().join(".agents/skills/kb-handoff/SKILL.md");
    // An older kb wrote a different version of kb-handoff (its stamp matches).
    std::fs::write(&handoff, "old version").unwrap();
    std::fs::write(
        home.path().join(".agents/skills/kb-handoff/.kb-installed"),
        fnv("old version"),
    )
    .unwrap();
    // The user edited the kb skill by hand.
    std::fs::write(&kb_skill, "my own notes").unwrap();

    let (_, steps) = kb(home.path(), &["install-skills", "--for", "codex"]);
    // kb comes first and kb-handoff ninth; the others are unchanged.
    let mut expected = vec!["kept_edited"];
    expected.extend(["up_to_date"; 7]);
    expected.push("updated");
    expected.extend(["up_to_date"; 2]);
    assert_eq!(outcomes(&steps), expected);
    assert_eq!(std::fs::read_to_string(&kb_skill).unwrap(), "my own notes");

    let (_, steps) = kb(home.path(), &["install-skills", "--for", "codex", "--force"]);
    let mut expected = vec!["updated"];
    expected.extend(["up_to_date"; 10]);
    assert_eq!(outcomes(&steps), expected);
}

#[test]
fn project_install_uses_repo_folders_and_uninstall_removes_only_ours() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let repo_path = repo.path().to_str().unwrap();
    let (_, steps) = kb(home.path(), &["install-skills", "--project", repo_path]);
    // Eleven skills each for Claude, Copilot, and one shared folder for
    // Codex and Antigravity.
    assert_eq!(steps.as_array().unwrap().len(), 33);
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

/// Stand-ins for the `claude` and `copilot` commands that log how they
/// were called, and, like the real `claude`, record the install.
#[cfg(unix)]
fn fake_agents(home: &Path) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = home.join("calls.log");
    let claude = format!(
        "#!/bin/sh\necho \"claude $*\" >> '{log}'\nif [ \"$2\" = install ]; then\n  mkdir -p '{home}/.claude/plugins'\n  echo '{{\"version\":2,\"plugins\":{{\"kb@kb\":[{{}}]}}}}' > '{home}/.claude/plugins/installed_plugins.json'\nfi\nif [ \"$2\" = uninstall ]; then rm -f '{home}/.claude/plugins/installed_plugins.json'; fi\n",
        log = log.display(),
        home = home.display()
    );
    let copilot = format!("#!/bin/sh\necho \"copilot $*\" >> '{}'\n", log.display());
    for (name, text) in [("claude", claude), ("copilot", copilot)] {
        let path = bin.join(name);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    (bin, log)
}

#[cfg(unix)]
#[test]
fn turns_the_plugin_on_with_the_agents_own_commands() {
    let home = tempfile::tempdir().unwrap();
    let (bin, log) = fake_agents(home.path());
    let claude_root = home.path().join(".claude/plugins/kb");
    let copilot_root = home.path().join(".copilot/installed-plugins/kb");

    let (code, steps) = kb_with(
        home.path(),
        &bin,
        &["install-skills", "--for", "claude", "--for", "copilot"],
    );
    assert_eq!(code, 0, "{steps}");
    let calls = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        calls.lines().collect::<Vec<_>>(),
        [
            format!("claude plugin marketplace add {}", claude_root.display()),
            "claude plugin install kb@kb".to_string(),
            "copilot plugin uninstall kb".to_string(),
            format!("copilot plugin install {}", copilot_root.display()),
        ]
    );
    assert!(notes(&steps[0]).contains("Turned on in Claude Code"), "{steps}");
    // Claude Code reads the plugin where it is; Copilot keeps its own copy.
    assert!(claude_root.join(".claude-plugin/plugin.json").is_file());
    assert!(!copilot_root.exists());

    // Already on in Claude Code: it isn't added a second time.
    std::fs::remove_file(&log).unwrap();
    kb_with(home.path(), &bin, &["install-skills", "--for", "claude"]);
    assert!(!log.exists(), "{:?}", std::fs::read_to_string(&log));

    kb_with(home.path(), &bin, &["skill", "uninstall", "--for", "claude"]);
    let calls = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        calls.lines().collect::<Vec<_>>(),
        ["claude plugin uninstall kb@kb", "claude plugin marketplace remove kb"]
    );
    assert!(!claude_root.exists());
}

fn fnv(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        h ^= u64::from(byte);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

#[cfg(unix)]
#[test]
fn mcp_mode_swaps_the_plugin_for_kbs_mcp_server_and_skills_mode_swaps_back() {
    let home = tempfile::tempdir().unwrap();
    let (bin, log) = fake_agents(home.path());
    for dir in [".gemini/config", ".claude"] {
        std::fs::create_dir_all(home.path().join(dir)).unwrap();
    }
    let read = |file: &str| -> Value {
        std::fs::read_to_string(home.path().join(file))
            .map(|t| serde_json::from_str(&t).unwrap())
            .unwrap_or(Value::Null)
    };
    let claude_plugin = home.path().join(".claude/plugins/kb/.claude-plugin/plugin.json");
    let antigravity_plugin = home.path().join(".gemini/config/plugins/kb/plugin.json");

    // Skills by default, and nothing about MCP touched.
    let (code, steps) = kb_with(home.path(), &bin, &["install-skills"]);
    assert_eq!(code, 0, "{steps}");
    assert!(steps.is_array(), "{steps}");
    assert!(claude_plugin.is_file() && antigravity_plugin.is_file());
    assert!(!std::fs::read_to_string(&log).unwrap().contains(" mcp "));

    let (code, out) = kb_with(home.path(), &bin, &["install-skills", "--mode", "mcp"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(out["mode"], "mcp", "{out}");
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(calls.contains("claude mcp add --scope user kb -- "), "{calls}");
    assert_eq!(read(".copilot/mcp-config.json")["mcpServers"]["kb"]["args"][0], "mcp");
    assert_eq!(
        read(".gemini/config/mcp_config.json")["mcpServers"]["kb"]["args"][0],
        "mcp"
    );
    assert!(!claude_plugin.exists() && !antigravity_plugin.exists(), "{out}");

    // Kept for the next install.
    let (_, out) = kb_with(home.path(), &bin, &["install-skills"]);
    assert_eq!(out["mode"], "mcp", "{out}");
    assert!(!claude_plugin.exists());

    let (code, out) = kb_with(home.path(), &bin, &["install-skills", "--mode", "skills"]);
    assert_eq!(code, 0, "{out}");
    assert!(claude_plugin.is_file() && antigravity_plugin.is_file());
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(calls.contains("claude mcp remove --scope user kb"), "{calls}");
    assert!(read(".copilot/mcp-config.json")["mcpServers"]["kb"].is_null());
    assert!(read(".gemini/config/mcp_config.json")["mcpServers"]["kb"].is_null());

    let (code, out) = kb_with(home.path(), &bin, &["install-skills", "--mode", "both"]);
    assert_eq!(code, 0, "{out}");
    assert!(claude_plugin.is_file());
    assert!(!read(".copilot/mcp-config.json")["mcpServers"]["kb"].is_null());
}
