//! `rb install`: puts rb's editor plugins and its MCP server where the
//! editors and agents on this computer look for them, the way
//! `kb install-skills` does for kb. Over SSH, run it on the remote
//! computer: that's where VS Code's server and Neovim run.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use clap::ValueEnum;
use serde::Serialize;

use crate::Error;

/// The extension's ID in VS Code.
pub const EXTENSION: &str = "uhvesta.review-base";

/// VS Code and the editors built on it, by their command line's name.
const CODES: &[&str] = &["code", "code-insiders", "cursor", "codium", "windsurf"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Part {
    /// The VS Code extension, in VS Code and the editors built on it.
    Vscode,
    /// The Neovim plugin, as a package Neovim loads by itself.
    Nvim,
    /// rb's MCP server, for Claude Code and Codex.
    Mcp,
}

/// What one step did, for the person and for --json.
#[derive(Debug, Serialize)]
pub struct Step {
    pub part: Part,
    pub outcome: Outcome,
    pub what: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Done,
    /// Nothing to do here, or a note on doing it by hand.
    Skipped,
    Failed,
}

fn did(ok: bool) -> Outcome {
    if ok { Outcome::Done } else { Outcome::Failed }
}

pub struct Options {
    pub editors: Vec<String>,
    pub vsix: Option<PathBuf>,
}

/// The Neovim plugin, carried in rb so it always matches it.
const NVIM: &[(&str, &str)] = &[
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
    (
        "plugin/review-base.lua",
        include_str!("../../../editors/nvim/plugin/review-base.lua"),
    ),
    ("README.md", include_str!("../../../editors/nvim/README.md")),
];

/// With no parts named, everything this computer has an editor or agent
/// for.
pub fn install(parts: &[Part], options: &Options) -> Result<Vec<Step>, Error> {
    let all = parts.is_empty();
    let parts: Vec<Part> = if all {
        vec![Part::Vscode, Part::Nvim, Part::Mcp]
    } else {
        parts.to_vec()
    };
    let mut steps = Vec::new();
    // One part failing doesn't stop the others.
    for part in parts {
        let done = match part {
            Part::Vscode => vscode(options, all),
            Part::Nvim => nvim(all).map(|step| vec![step]),
            Part::Mcp => mcp(all),
        };
        match done {
            Ok(done) => steps.extend(done),
            Err(err) => steps.push(Step {
                part,
                outcome: Outcome::Failed,
                what: err.to_string(),
            }),
        }
    }
    Ok(steps)
}

pub fn uninstall(parts: &[Part], options: &Options) -> Result<Vec<Step>, Error> {
    let parts: Vec<Part> = if parts.is_empty() {
        vec![Part::Vscode, Part::Nvim, Part::Mcp]
    } else {
        parts.to_vec()
    };
    let mut steps = Vec::new();
    for part in parts {
        match part {
            Part::Vscode => {
                for editor in editors(options) {
                    let ok = quiet(&editor, &["--uninstall-extension", EXTENSION]);
                    steps.push(Step {
                        part,
                        outcome: if ok { Outcome::Done } else { Outcome::Skipped },
                        what: if ok {
                            format!("Removed the extension from {editor}.")
                        } else {
                            format!("{editor} didn't have the extension.")
                        },
                    });
                }
            }
            Part::Nvim => {
                let dir = nvim_pack()?;
                let had = dir.exists();
                if had {
                    std::fs::remove_dir_all(&dir)
                        .map_err(|e| Error::new(format!("Couldn't remove {}: {e}", dir.display())))?;
                }
                steps.push(Step {
                    part,
                    outcome: if had { Outcome::Done } else { Outcome::Skipped },
                    what: if had {
                        format!("Removed the Neovim plugin from {}.", dir.display())
                    } else {
                        "The Neovim plugin wasn't installed.".into()
                    },
                });
            }
            Part::Mcp => {
                for agent in ["claude", "codex"] {
                    if found(agent) {
                        let args: &[&str] = if agent == "claude" {
                            &["mcp", "remove", "--scope", "user", "rb"]
                        } else {
                            &["mcp", "remove", "rb"]
                        };
                        let ok = quiet(agent, args);
                        steps.push(Step {
                            part,
                            outcome: if ok { Outcome::Done } else { Outcome::Skipped },
                            what: if ok {
                                format!("Removed rb's MCP server from {agent}.")
                            } else {
                                format!("{agent} didn't have rb's MCP server.")
                            },
                        });
                    }
                }
            }
        }
    }
    Ok(steps)
}

fn vscode(options: &Options, all: bool) -> Result<Vec<Step>, Error> {
    let editors = editors(options);
    if editors.is_empty() {
        if all {
            return Ok(vec![Step {
                part: Part::Vscode,
                outcome: Outcome::Skipped,
                what: "No VS Code here, so no extension. In VS Code, open its terminal and run `rb install vscode`, or turn on its `code` command (Shell Command: Install 'code' command in PATH).".into(),
            }]);
        }
        return Err(Error::new(
            "rb couldn't find VS Code's `code` command. Turn it on in VS Code (Shell Command: Install 'code' command in PATH), or name the editor's command with --editor.",
        ));
    }
    let temp = std::env::temp_dir().join(format!("rb-vsix-{}", std::process::id()));
    let vsix = match &options.vsix {
        Some(file) => file.clone(),
        None => {
            std::fs::create_dir_all(&temp).map_err(|e| Error::new(e.to_string()))?;
            let file = temp.join("review-base.vsix");
            download_vsix(&file)?;
            file
        }
    };
    let path = vsix.to_string_lossy().to_string();
    let mut steps = Vec::new();
    for editor in editors {
        let out = Command::new(&editor)
            .args(["--install-extension", &path, "--force"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| Error::new(format!("Couldn't run {editor}: {e}")))?;
        let done = out.status.success();
        steps.push(Step {
            part: Part::Vscode,
            outcome: did(done),
            what: if done {
                format!("Installed the extension in {editor}. Reload its windows to start it.")
            } else {
                format!(
                    "{editor} couldn't install the extension: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                )
            },
        });
    }
    let _ = std::fs::remove_dir_all(&temp);
    Ok(steps)
}

/// The .vsix from the release this rb came from, so the two match.
fn download_vsix(to: &Path) -> Result<(), Error> {
    let base = std::env::var("RB_RELEASES")
        .unwrap_or_else(|_| "https://github.com/uhvesta/knowledge-base/releases/download".into());
    let url = format!(
        "{}/v{}/review-base.vsix",
        base.trim_end_matches('/'),
        env!("CARGO_PKG_VERSION")
    );
    eprintln!("rb: downloading {url}");
    // curl first: it's on nearly every computer and knows the proxies
    // and certificates set up there.
    let curl = Command::new("curl")
        .args(["-fsSL", "--retry", "2", "-o"])
        .arg(to)
        .arg(&url)
        .stdin(Stdio::null())
        .status();
    if curl.is_ok_and(|s| s.success()) {
        return Ok(());
    }
    let agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(std::time::Duration::from_secs(120)))
        .build()
        .new_agent();
    let response = agent
        .get(&url)
        .header("User-Agent", "review-base")
        .call().map_err(|e| {
        Error::new(format!(
            "Couldn't download the extension from {url}: {e}. A build of rb that wasn't released has no extension to download; give one with --vsix."
        ))
    })?;
    let bytes = response
        .into_body()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| Error::new(format!("Couldn't download {url}: {e}")))?;
    std::fs::write(to, bytes).map_err(|e| Error::new(format!("Couldn't save {}: {e}", to.display())))
}

/// The Neovim plugin as a package in Neovim's own data folder, which
/// Neovim loads at start without a plugin manager.
fn nvim(all: bool) -> Result<Step, Error> {
    if all && !found("nvim") {
        return Ok(Step {
            part: Part::Nvim,
            outcome: Outcome::Skipped,
            what: "No Neovim here, so no plugin.".into(),
        });
    }
    let dir = nvim_dir()?;
    for (file, text) in NVIM {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().expect("a file has a folder"))
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|e| Error::new(format!("Couldn't write {}: {e}", path.display())))?;
    }
    Ok(Step {
        part: Part::Nvim,
        outcome: Outcome::Done,
        what: format!(
            "Installed the Neovim plugin in {}. It starts by itself; to colour nvim-tree or neo-tree, add it to the tree's setup as its README says.",
            dir.display()
        ),
    })
}

fn nvim_dir() -> Result<PathBuf, Error> {
    let data = match std::env::var_os("XDG_DATA_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("nvim"),
        _ if cfg!(windows) => std::env::var_os("LOCALAPPDATA")
            .map(|d| PathBuf::from(d).join("nvim-data"))
            .ok_or_else(|| Error::new("Set LOCALAPPDATA so rb knows where Neovim keeps plugins."))?,
        _ => std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(".local/share/nvim"))
            .ok_or_else(|| Error::new("Set HOME so rb knows where Neovim keeps plugins."))?,
    };
    Ok(data.join("site/pack/review-base/start/review-base"))
}

/// The package around it, which uninstall takes out whole.
fn nvim_pack() -> Result<PathBuf, Error> {
    Ok(nvim_dir()?
        .parent()
        .and_then(Path::parent)
        .expect("the package holds it")
        .to_path_buf())
}

fn mcp(all: bool) -> Result<Vec<Step>, Error> {
    // The name on PATH outlives an upgrade; a Homebrew Cellar path doesn't.
    let rb = if found("rb") {
        "rb".to_string()
    } else {
        std::env::current_exe().map_or("rb".into(), |p| p.to_string_lossy().to_string())
    };
    let mut steps = Vec::new();
    if found("claude") {
        let _ = quiet("claude", &["mcp", "remove", "--scope", "user", "rb"]);
        let ok = quiet("claude", &["mcp", "add", "--scope", "user", "rb", "--", &rb, "mcp"]);
        steps.push(Step {
            part: Part::Mcp,
            outcome: did(ok),
            what: if ok {
                "Added rb's MCP server to Claude Code, for every project.".into()
            } else {
                format!("Claude Code didn't take it. Run: claude mcp add --scope user rb -- {rb} mcp")
            },
        });
    }
    if found("codex") {
        let _ = quiet("codex", &["mcp", "remove", "rb"]);
        let ok = quiet("codex", &["mcp", "add", "rb", "--", &rb, "mcp"]);
        steps.push(Step {
            part: Part::Mcp,
            outcome: did(ok),
            what: if ok {
                "Added rb's MCP server to Codex.".into()
            } else {
                format!("Codex didn't take it. Run: codex mcp add rb -- {rb} mcp")
            },
        });
    }
    if steps.is_empty() || !all {
        steps.push(Step {
            part: Part::Mcp,
            outcome: Outcome::Skipped,
            what: format!(
                "For any other agent, add this to its MCP settings: {{ \"mcpServers\": {{ \"rb\": {{ \"command\": \"{rb}\", \"args\": [\"mcp\"] }} }} }}"
            ),
        });
    }
    Ok(steps)
}

/// The editors to install in: those named, or every one found.
fn editors(options: &Options) -> Vec<String> {
    if !options.editors.is_empty() {
        return options.editors.clone();
    }
    CODES.iter().filter(|c| found(c)).map(|c| c.to_string()).collect()
}

/// Whether a command is on PATH.
fn found(command: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        let file = dir.join(command);
        file.is_file()
            || (cfg!(windows)
                && ["exe", "cmd", "bat"]
                    .iter()
                    .any(|ext| file.with_extension(ext).is_file()))
    })
}

fn quiet(command: &str, args: &[&str]) -> bool {
    Command::new(command)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
