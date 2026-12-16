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
            .env("RB_RELEASES", "http://127.0.0.1:9/nowhere")
            .args(args)
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
        )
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
        ]
    );
    assert_eq!(
        machine.log("code"),
        format!("--install-extension {} --force\n", vsix.display())
    );
    let claude = machine.log("claude");
    assert!(claude.contains("mcp remove --scope user rb\n"), "{claude}");
    assert!(claude.contains("mcp add --scope user rb -- "), "{claude}");
    assert!(claude.trim_end().ends_with(" mcp"), "{claude}");
    assert!(!machine.plugin().exists());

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
    assert!(!machine.plugin().exists());
}

#[test]
fn rb_install_vscode_without_vs_code_says_how_to_get_its_command() {
    let machine = Machine::new();
    std::fs::remove_file(machine.root.join("bin/code")).unwrap();
    let (ok, out) = machine.rb(&["install", "vscode"]);
    assert!(!ok);
    assert!(out.contains("Install 'code' command in PATH"), "{out}");
}
