//! `rb install` with stand-ins for VS Code's `code` and Claude Code's
//! `claude` that write down what they were asked, so nothing here touches
//! this computer's editors or needs the network.

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

struct Machine {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Machine {
    fn new() -> Machine {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        for sub in ["bin", "home", "data"] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        let machine = Machine { _dir: dir, root };
        machine.fake("code");
        machine.fake("claude");
        machine
    }

    /// A command that appends its arguments to `<name>.log`.
    fn fake(&self, name: &str) {
        let path = self.root.join("bin").join(name);
        let log = self.root.join(format!("{name}.log"));
        std::fs::write(&path, format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display())).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn log(&self, name: &str) -> String {
        std::fs::read_to_string(self.root.join(format!("{name}.log"))).unwrap_or_default()
    }

    fn rb(&self, args: &[&str]) -> (bool, String) {
        let out = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_rb")).unwrap())
            .env("HOME", self.root.join("home"))
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("RB_HOME", self.root.join("rb"))
            .env("PATH", self.root.join("bin"))
            .env("AGENT_SETUP_PATH", self.root.join("bin"))
            .env("RB_RELEASES", "http://127.0.0.1:9/nowhere")
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("AGENT_SETUP_VSCODE_CONFIG", self.root.join("vscode"))
            .args(args)
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
        )
    }

    fn json(&self, file: &str) -> Value {
        std::fs::read_to_string(self.root.join(file))
            .map(|text| serde_json::from_str(&text).unwrap())
            .unwrap_or(Value::Null)
    }

    fn plugin(&self) -> PathBuf {
        self.root.join("data/nvim/site/pack/review-base/start/review-base")
    }
}

fn outcomes(json: &str) -> Vec<(String, String)> {
    let value: Value = serde_json::from_str(json).unwrap();
    value["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["part"].as_str().unwrap().to_string(),
                s["outcome"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// The plugin as it is in the repository.
const PLUGIN: &[(&str, &str)] = &[
    (
        "plugin/review-base.lua",
        include_str!("../../../editors/nvim/plugin/review-base.lua"),
    ),
    (
        "lua/review-base/init.lua",
        include_str!("../../../editors/nvim/lua/review-base/init.lua"),
    ),
    (
        "lua/review-base/nvim-tree.lua",
        include_str!("../../../editors/nvim/lua/review-base/nvim-tree.lua"),
    ),
    (
        "lua/review-base/neo-tree.lua",
        include_str!("../../../editors/nvim/lua/review-base/neo-tree.lua"),
    ),
];

#[test]
fn rb_install_sets_up_each_editor_and_agent_it_finds_and_uninstall_takes_them_out() {
    let machine = Machine::new();
    let vsix = machine.root.join("review-base.vsix");
    std::fs::write(&vsix, "not really a vsix").unwrap();

    // Everything: VS Code and Claude Code are here, Neovim isn't.
    let (ok, out) = machine.rb(&["--json", "install", "--vsix", vsix.to_str().unwrap()]);
    assert!(ok, "{out}");
    assert_eq!(
        outcomes(&out),
        [
            ("vscode".into(), "done".into()),
            ("nvim".into(), "skipped".into()),
            ("mcp".into(), "done".into()),
            ("mcp".into(), "done".into()),
            // The review-base plugin, with the hunk-annotation skill and
            // its cheap helper agent.
            ("skills".into(), "done".into()),
        ]
    );
    // Copilot in VS Code reads its MCP servers from VS Code's mcp.json.
    let vscode = machine.json("vscode/Code/User/mcp.json");
    assert_eq!(vscode["servers"]["rb"]["type"], "stdio", "{vscode}");
    assert_eq!(vscode["servers"]["rb"]["args"][0], "mcp", "{vscode}");
    assert_eq!(
        machine.log("code"),
        format!("--install-extension {} --force\n", vsix.display())
    );
    let claude = machine.log("claude");
    assert!(claude.contains("mcp remove --scope user rb\n"), "{claude}");
    assert!(claude.contains("mcp add --scope user rb -- "), "{claude}");
    assert!(
        claude
            .lines()
            .any(|l| l.starts_with("mcp add --scope user rb -- ") && l.ends_with(" mcp")),
        "{claude}"
    );
    // Turned on as a plugin from its own marketplace.
    let root = machine.root.join("home/.claude/plugins/review-base");
    assert!(
        claude.contains(&format!("plugin marketplace add {}\n", root.display())),
        "{claude}"
    );
    assert!(claude.contains("plugin install review-base@review-base\n"), "{claude}");
    assert!(!machine.plugin().exists());
    let annotate = root.join("skills/rb-annotate/SKILL.md");
    assert!(
        std::fs::read_to_string(&annotate)
            .unwrap()
            .starts_with("---\nname: rb-annotate\n")
    );
    // Skills mode's skills aren't in it.
    assert!(!root.join("skills/rb").exists());
    let helper = root.join("agents/rb-annotator.md");
    let text = std::fs::read_to_string(&helper).unwrap();
    assert!(text.starts_with("---\nname: rb-annotator\n"), "{text}");
    assert!(text.contains("\nmodel: \"haiku\"\n"), "{text}");

    // A default picked at install is kept, and the helper runs on it.
    let (ok, out) = machine.rb(&[
        "install",
        "mcp",
        "--annotator",
        "my-reviewer",
        "--annotator-model",
        "sonnet",
    ]);
    assert!(ok, "{out}");
    assert!(out.contains("Hunk annotations go to my-reviewer, on sonnet"), "{out}");
    assert!(
        std::fs::read_to_string(&helper)
            .unwrap()
            .contains("\nmodel: \"sonnet\"\n")
    );
    let kept = machine.json("config/rb/annotator.json");
    assert_eq!(kept["agent"], "my-reviewer", "{kept}");

    // Named, Neovim's plugin goes in whether or not nvim is on PATH, and
    // matches the one in the repository.
    let (ok, out) = machine.rb(&["install", "nvim"]);
    assert!(ok, "{out}");
    assert!(out.contains("Installed the Neovim plugin"), "{out}");
    for (file, text) in PLUGIN {
        assert_eq!(
            &std::fs::read_to_string(machine.plugin().join(file)).unwrap(),
            text,
            "{file}"
        );
    }

    // An editor that isn't here is an error, not a quiet skip.
    let (ok, out) = machine.rb(&[
        "install",
        "vscode",
        "--editor",
        "cursor",
        "--vsix",
        vsix.to_str().unwrap(),
    ]);
    assert!(!ok);
    assert!(out.contains("Couldn't run cursor"), "{out}");

    // Without --vsix, rb fetches the release's; a build that can't reach
    // one says so.
    let (ok, out) = machine.rb(&["install", "vscode"]);
    assert!(!ok);
    assert!(out.contains("--vsix"), "{out}");

    // And that doesn't stop the other parts.
    let (ok, out) = machine.rb(&["--json", "install"]);
    assert!(!ok);
    let json = &out[..out.find("\nrb: ").unwrap() + 1];
    assert_eq!(
        outcomes(json),
        [
            ("vscode".into(), "failed".into()),
            ("nvim".into(), "skipped".into()),
            ("mcp".into(), "done".into()),
            ("mcp".into(), "done".into()),
            // The plugin, as it was.
            ("skills".into(), "skipped".into()),
        ]
    );

    let (ok, out) = machine.rb(&["uninstall"]);
    assert!(ok, "{out}");
    assert!(
        machine
            .log("code")
            .contains("--uninstall-extension uhvesta.review-base\n")
    );
    assert!(machine.log("claude").ends_with("mcp remove --scope user rb\n"));
    assert!(machine.json("vscode/Code/User/mcp.json")["servers"]["rb"].is_null());
    assert!(!machine.plugin().exists());
    assert!(!annotate.exists() && !helper.exists() && !root.exists());
}

#[test]
fn rb_install_replaces_the_skill_copies_older_versions_made() {
    let machine = Machine::new();
    let home = machine.root.join("home");
    // What rb 0.3.45 wrote: copies in Claude Code's skills folder, one
    // since edited, and the helper agent beside them.
    let skills = home.join(".claude/skills");
    for (name, text) in [
        ("rb", include_str!("../skill/SKILL.md").to_string()),
        ("rb-annotate", include_str!("../skill/annotate/SKILL.md").to_string()),
        ("remote-setup", "my own notes on remote mode".to_string()),
    ] {
        std::fs::create_dir_all(skills.join(name)).unwrap();
        std::fs::write(skills.join(name).join("SKILL.md"), text).unwrap();
    }
    std::fs::create_dir_all(skills.join("mine")).unwrap();
    std::fs::write(skills.join("mine/SKILL.md"), "someone else's").unwrap();
    std::fs::create_dir_all(home.join(".claude/agents")).unwrap();
    std::fs::write(
        home.join(".claude/agents/rb-annotator.md"),
        "---\nname: rb-annotator\n---\nold\n",
    )
    .unwrap();

    let (ok, out) = machine.rb(&["install", "skills"]);
    assert!(ok, "{out}");
    for name in ["rb", "rb-annotate", "remote-setup"] {
        assert!(!skills.join(name).exists(), "{name}: {out}");
    }
    assert!(skills.join("mine/SKILL.md").is_file());
    assert!(!home.join(".claude/agents/rb-annotator.md").exists());
    // The edited copies were saved first, and the shipped one wasn't.
    let saved = machine.root.join("config/rb/replaced/claude");
    assert_eq!(
        std::fs::read_to_string(saved.join("skills/remote-setup/SKILL.md")).unwrap(),
        "my own notes on remote mode"
    );
    assert!(saved.join("agents/rb-annotator.md").is_file());
    assert!(!saved.join("skills/rb").exists());
    assert!(out.contains("saved to"), "{out}");
    // And the plugin has them now.
    let root = home.join(".claude/plugins/review-base");
    for file in [
        "skills/rb/SKILL.md",
        "skills/rb-annotate/SKILL.md",
        "skills/rb-findings/SKILL.md",
        "skills/remote-setup/SKILL.md",
        "agents/rb-annotator.md",
    ] {
        assert!(root.join(file).is_file(), "{file}");
    }
}

#[test]
fn rb_install_reaches_copilot_and_antigravity_and_switches_between_mcp_and_skills() {
    let machine = Machine::new();
    machine.fake("agy");
    std::fs::create_dir_all(machine.root.join("home/.copilot")).unwrap();
    std::fs::write(
        machine.root.join("home/.copilot/mcp-config.json"),
        r#"{"mcpServers":{"other":{"type":"local","command":"x","args":[]}}}"#,
    )
    .unwrap();
    let vsix = machine.root.join("review-base.vsix");
    std::fs::write(&vsix, "not really a vsix").unwrap();
    let vsix = vsix.to_str().unwrap();
    let copilot = "home/.copilot/mcp-config.json";
    let antigravity = "home/.gemini/config/mcp_config.json";
    let skills = [
        "home/.claude/plugins/review-base/skills/rb/SKILL.md",
        "home/.copilot/local-plugins/review-base/skills/rb/SKILL.md",
        "home/.gemini/config/plugins/review-base/skills/rb/SKILL.md",
    ];

    // MCP by default, in every agent here, beside what's there already.
    let (ok, out) = machine.rb(&["install", "--vsix", vsix]);
    assert!(ok, "{out}");
    assert!(out.contains("Copilot CLI") && out.contains("Antigravity"), "{out}");
    let json = machine.json(copilot);
    assert_eq!(json["mcpServers"]["rb"]["type"], "local", "{json}");
    assert_eq!(json["mcpServers"]["rb"]["args"][0], "mcp", "{json}");
    assert_eq!(json["mcpServers"]["other"]["command"], "x", "{json}");
    assert_eq!(machine.json(antigravity)["mcpServers"]["rb"]["args"][0], "mcp");
    assert!(skills.iter().all(|f| !machine.root.join(f).exists()));
    let helper = std::fs::read_to_string(
        machine
            .root
            .join("home/.copilot/local-plugins/review-base/com.github.copilot/agents/rb-annotator.agent.md"),
    )
    .unwrap();
    assert!(
        helper.starts_with("---\nname: rb-annotator\n") && !helper.contains("model:"),
        "{helper}"
    );

    // Skills mode: the skill goes in, every MCP entry comes out, and later
    // installs keep to it.
    let (ok, out) = machine.rb(&["install", "--mode", "skills", "--vsix", vsix]);
    assert!(ok, "{out}");
    for file in skills {
        let text = std::fs::read_to_string(machine.root.join(file)).unwrap();
        assert!(text.starts_with("---\nname: rb\n"), "{file}");
    }
    // With the step-by-step guide to remote mode beside it.
    let guide = "home/.claude/plugins/review-base/skills/remote-setup/SKILL.md";
    let text = std::fs::read_to_string(machine.root.join(guide)).unwrap();
    assert!(text.starts_with("---\nname: remote-setup\n"), "{text}");
    assert!(machine.json(copilot)["mcpServers"]["rb"].is_null());
    assert_eq!(machine.json(copilot)["mcpServers"]["other"]["command"], "x");
    assert!(machine.json(antigravity)["mcpServers"]["rb"].is_null());
    assert!(machine.json("vscode/Code/User/mcp.json")["servers"]["rb"].is_null());
    assert!(machine.log("claude").contains("mcp remove --scope user rb\n"));
    let adds = machine.log("claude").matches("mcp add").count();
    let (ok, out) = machine.rb(&["install", "--vsix", vsix]);
    assert!(ok, "{out}");
    assert_eq!(machine.log("claude").matches("mcp add").count(), adds);
    assert!(machine.json(copilot)["mcpServers"]["rb"].is_null());

    // MCP mode takes the skill out again; both has both.
    let (ok, out) = machine.rb(&["install", "--mode", "mcp", "--vsix", vsix]);
    assert!(ok, "{out}");
    assert!(skills.iter().all(|f| !machine.root.join(f).exists()));
    assert!(!machine.json(copilot)["mcpServers"]["rb"].is_null());
    let (ok, out) = machine.rb(&["install", "--mode", "both", "--vsix", vsix]);
    assert!(ok, "{out}");
    assert!(skills.iter().all(|f| machine.root.join(f).exists()));
    assert!(!machine.json(antigravity)["mcpServers"]["rb"].is_null());

    let (ok, out) = machine.rb(&["uninstall"]);
    assert!(ok, "{out}");
    assert!(skills.iter().all(|f| !machine.root.join(f).exists()));
    assert!(!machine.root.join(guide).exists());
    assert!(machine.json(copilot)["mcpServers"]["rb"].is_null());
    assert!(machine.json(antigravity)["mcpServers"]["rb"].is_null());
    let (ok, out) = machine.rb(&["install", "--mode", "nope"]);
    assert!(!ok && out.contains("skills, mcp or both"), "{out}");
}

#[test]
fn rb_install_vscode_without_vs_code_says_how_to_get_its_command() {
    let machine = Machine::new();
    std::fs::remove_file(machine.root.join("bin/code")).unwrap();
    let (ok, out) = machine.rb(&["install", "vscode"]);
    assert!(!ok);
    assert!(out.contains("Install 'code' command in PATH"), "{out}");
}
