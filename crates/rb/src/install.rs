//! `rb install`: puts rb's editor plugins, and its MCP server or its skill,
//! where the editors and agents on this computer look for them, the way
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
const CODES: &[&str] = &["code", "code-insiders", "cursor", "codium", "windsurf", "antigravity"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Part {
    /// The VS Code extension, in VS Code and the editors built on it.
    Vscode,
    /// The Neovim plugin, as a package Neovim loads by itself.
    Nvim,
    /// rb's MCP server, for Claude Code, Codex, Copilot and Antigravity.
    Mcp,
    /// rb's skill, which teaches those agents the rb CLI instead.
    Skills,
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
    /// How agents use rb. Named, it's kept for later installs, and the
    /// other way is taken out.
    pub mode: Option<agent_setup::Mode>,
    /// The helper agent that writes hunk annotations, when the person
    /// named their own; kept for later.
    pub annotator: Option<String>,
    /// The model rb-annotator runs on, in place of each agent's cheap one.
    pub annotator_model: Option<String>,
}

/// The skill agents get in skills mode.
const SKILL: &str = include_str!("../skill/SKILL.md");
/// The skill that annotates every hunk with what and why, in either mode.
const ANNOTATE_SKILL: &str = include_str!("../skill/annotate/SKILL.md");
/// What the helper agent that writes the annotations is told.
const ANNOTATOR: &str = include_str!("../skill/annotator.md");
/// The step-by-step guide to remote mode, which kb installs too.
const REMOTE_SKILL: &str = include_str!("../../../skills/remote-setup/SKILL.md");
/// The file kb leaves in a skill folder it installed.
const KB_STAMP: &str = ".kb-installed";

/// What agents get when nobody has picked: the MCP server, as before modes.
const DEFAULT_MODE: agent_setup::Mode = agent_setup::Mode::Mcp;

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
/// for, with agents set up the way `--mode` (or the last one) says.
pub fn install(parts: &[Part], options: &Options) -> Result<Vec<Step>, Error> {
    let all = parts.is_empty();
    let mut parts: Vec<Part> = if all {
        vec![Part::Vscode, Part::Nvim]
    } else {
        parts.to_vec()
    };
    parts.retain(|p| !matches!(p, Part::Mcp | Part::Skills) || options.mode.is_none());
    // A mode settles the agents' parts, and takes the other way out.
    // With no mode picked, ever, nothing is taken out.
    let picked = options
        .mode
        .or_else(|| all.then(|| agent_setup::remembered("rb")).flatten());
    let mode = picked.or(all.then_some(DEFAULT_MODE));
    let mut remove = Vec::new();
    if let Some(mode) = mode {
        for (part, on) in [(Part::Mcp, mode.mcp()), (Part::Skills, mode.skills())] {
            if on {
                parts.push(part);
            } else if picked.is_some() {
                remove.push(part);
            }
        }
    }
    if let Some(mode) = options.mode {
        agent_setup::remember("rb", mode);
    }
    let mut steps = Vec::new();
    let agents_too = parts.iter().any(|p| matches!(p, Part::Mcp | Part::Skills));
    // One part failing doesn't stop the others.
    for part in parts {
        let done = match part {
            Part::Vscode => vscode(options, all),
            Part::Nvim => nvim(all).map(|step| vec![step]),
            Part::Mcp => Ok(mcp(all)),
            Part::Skills => Ok(skills(all)),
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
    for part in remove {
        steps.extend(take_out(part));
    }
    if agents_too {
        steps.extend(annotator(options));
    }
    Ok(steps)
}

/// The annotate skill and the cheap helper agent it hands the writing to,
/// with the default the person picked.
fn annotator(options: &Options) -> Vec<Step> {
    let mut steps = agents(Part::Skills, agent_setup::add_skill("rb-annotate", ANNOTATE_SKILL));
    let kept = crate::annotations::settings();
    let model = options
        .annotator_model
        .clone()
        .or_else(|| kept.get("model").and_then(|m| m.as_str()).map(String::from));
    steps.extend(agents(
        Part::Skills,
        agent_setup::add_subagent(&agent_setup::Subagent {
            name: crate::annotations::DEFAULT_AGENT.into(),
            description: "Writes rb's hunk annotations: what each part of a review's change does and why, from what the change records. Hand it batches of hunks from list_hunks.".into(),
            instructions: ANNOTATOR.into(),
            model: model.clone(),
            claude_model: Some("haiku".into()),
            codex_effort: Some("low".into()),
        }),
    ));
    if options.annotator.is_some() || options.annotator_model.is_some() {
        let done = crate::annotations::remember(options.annotator.as_deref(), options.annotator_model.as_deref());
        let agent = options
            .annotator
            .as_deref()
            .unwrap_or(crate::annotations::DEFAULT_AGENT);
        steps.push(Step {
            part: Part::Skills,
            outcome: did(done.is_ok()),
            what: match done {
                Ok(()) => match &model {
                    Some(model) => format!("Hunk annotations go to {agent}, on {model}, unless you name another."),
                    None => format!("Hunk annotations go to {agent} unless you name another."),
                },
                Err(e) => e.to_string(),
            },
        });
    }
    steps
}

/// The agents' steps as rb's.
fn agents(part: Part, steps: Vec<agent_setup::Step>) -> Vec<Step> {
    steps
        .into_iter()
        .map(|s| Step {
            part,
            outcome: match s.outcome {
                agent_setup::Outcome::Done => Outcome::Done,
                agent_setup::Outcome::Skipped => Outcome::Skipped,
                agent_setup::Outcome::Failed => Outcome::Failed,
            },
            what: s.what,
        })
        .collect()
}

/// rb's MCP server or skill out of every agent that has it.
fn take_out(part: Part) -> Vec<Step> {
    match part {
        Part::Mcp => agents(part, agent_setup::remove_mcp("rb")),
        Part::Skills => {
            let mut steps = agents(part, agent_setup::remove_skill("rb"));
            steps.extend(agents(
                part,
                agent_setup::remove_skill_unless("remote-setup", Some(KB_STAMP)),
            ));
            steps
        }
        Part::Vscode | Part::Nvim => Vec::new(),
    }
}

pub fn uninstall(parts: &[Part], options: &Options) -> Result<Vec<Step>, Error> {
    let parts: Vec<Part> = if parts.is_empty() {
        vec![Part::Vscode, Part::Nvim, Part::Mcp, Part::Skills]
    } else {
        parts.to_vec()
    };
    let mut steps = Vec::new();
    for &part in &parts {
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
            Part::Mcp | Part::Skills => steps.extend(take_out(part)),
        }
    }
    if parts.contains(&Part::Skills) {
        steps.extend(agents(Part::Skills, agent_setup::remove_skill("rb-annotate")));
        steps.extend(agents(
            Part::Skills,
            agent_setup::remove_subagent(crate::annotations::DEFAULT_AGENT),
        ));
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
pub(crate) fn download_vsix(to: &Path) -> Result<(), Error> {
    let base = std::env::var("RB_RELEASES")
        .unwrap_or_else(|_| "https://github.com/uhvesta/knowledge-base/releases/download".into());
    let url = format!(
        "{}/v{}/review-base.vsix",
        base.trim_end_matches('/'),
        env!("CARGO_PKG_VERSION")
    );
    download(&url, to, 64 << 20).map_err(|e| {
        Error::new(format!(
            "{e}. A build of rb that wasn't released has no extension to download; give one with --vsix."
        ))
    })
}

/// Saves what's at `url` to `to`, at most `limit` bytes.
pub(crate) fn download(url: &str, to: &Path, limit: u64) -> Result<(), Error> {
    eprintln!("rb: downloading {url}");
    // curl first: it's on nearly every computer and knows the proxies
    // and certificates set up there.
    let curl = Command::new("curl")
        .args(["-fsSL", "--retry", "2", "--max-filesize", &limit.to_string(), "-o"])
        .arg(to)
        .arg(url)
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
        .timeout_global(Some(std::time::Duration::from_secs(600)))
        .build()
        .new_agent();
    let response = agent
        .get(url)
        .header("User-Agent", "review-base")
        .call()
        .map_err(|e| Error::new(format!("Couldn't download {url}: {e}")))?;
    let bytes = response
        .into_body()
        .with_config()
        .limit(limit)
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

fn mcp(all: bool) -> Vec<Step> {
    let server = agent_setup::Server::of("rb", &["mcp"]);
    let mut steps = agents(Part::Mcp, agent_setup::add_mcp(&server));
    if steps.is_empty() || !all {
        steps.push(Step {
            part: Part::Mcp,
            outcome: Outcome::Skipped,
            what: format!("For any other agent, add this to its MCP settings: {}", server.json()),
        });
    }
    steps
}

fn skills(all: bool) -> Vec<Step> {
    let mut steps = agents(Part::Skills, agent_setup::add_skill("rb", SKILL));
    steps.extend(agents(
        Part::Skills,
        agent_setup::add_skill("remote-setup", REMOTE_SKILL),
    ));
    if steps.is_empty() && all {
        steps.push(Step {
            part: Part::Skills,
            outcome: Outcome::Skipped,
            what: "No agents here for rb's skill.".into(),
        });
    }
    steps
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
