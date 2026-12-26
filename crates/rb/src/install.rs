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
/// The skill that puts another review's findings on their lines.
const FINDINGS_SKILL: &str = include_str!("../skill/findings/SKILL.md");
/// What the helper agent that writes the annotations is told.
const ANNOTATOR: &str = include_str!("../skill/annotator.md");
/// The step-by-step guide to remote mode, which rb's plugin carries for kb
/// too.
const REMOTE_SKILL: &str = include_str!("../../../skills/remote-setup/SKILL.md");

/// rb's plugin's name in every agent, and its marketplace's.
pub const PLUGIN: &str = "review-base";

/// The skills older rb versions copied into the agents' skill folders.
const OLD_SKILLS: &[&str] = &["rb", "rb-annotate", "remote-setup"];

/// Every version of those that rb shipped, by `agent_setup::plugin::hash`,
/// so a copy that matches one is taken out without being saved.
const SHIPPED: &[&str] = &[
    "96d23c19457f0d0c",
    "3381cda775ffedfb",
    "ecc92541a51b1780",
    "09507d0ed4cc4d1f",
    "dacef6a470c139e3",
    "38e7ff8b7d913c50",
    "501ec5663f673beb",
    "7547f4c82d1a77b2",
    "0fa3a9af139b6195",
    "cba8c342a8cdac3b",
    "c5a983c12fafb552",
    "23c4cc6dcdbab87d",
    "9ae27ba174ea88cd",
    "a1df6cc9fdd8603d",
    "e4dd393d0a278003",
];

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
    let with_skills = parts.contains(&Part::Skills);
    // One part failing doesn't stop the others.
    for part in parts {
        let done = match part {
            Part::Vscode => vscode(options, all),
            Part::Nvim => nvim(all).map(|step| vec![step]),
            Part::Mcp => Ok(mcp(all)),
            // The plugin, below, carries the skills.
            Part::Skills => Ok(Vec::new()),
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
        steps.extend(plugin_steps(with_skills, options, all));
    }
    Ok(steps)
}

/// rb's plugin: in skills mode the rb and remote-setup skills, and in
/// either mode the annotate skill and the cheap helper agent it hands the
/// writing to, and the skill that puts another review's findings inline.
pub fn plugin(with_skills: bool, model: Option<String>) -> agent_setup::plugin::Plugin {
    let text = |s: &str| s.to_string();
    let mut skills = Vec::new();
    if with_skills {
        skills.push((text("rb"), text(SKILL)));
        skills.push((text("remote-setup"), text(REMOTE_SKILL)));
    }
    skills.push((text("rb-annotate"), text(ANNOTATE_SKILL)));
    skills.push((text("rb-findings"), text(FINDINGS_SKILL)));
    agent_setup::plugin::Plugin {
        name: text(PLUGIN),
        display: text("review-base"),
        description: text(
            "Review pull requests and local branches with review-base (rb): check one out, read what changed, answer review comments, annotate every hunk with what it does and why, put another review's findings on their lines, and open your own change for review.",
        ),
        keywords: ["code-review", "pull-requests", "review-base", "diff"]
            .map(text)
            .to_vec(),
        version: text(env!("CARGO_PKG_VERSION")),
        tool: text("rb"),
        reinstall: text("rb install"),
        skills,
        helpers: vec![helper(model)],
        claude_hooks: None,
        copilot_agent: None,
        antigravity_rules: None,
        prompts: vec![
            text("Review my open pull request with rb."),
            text("Pull my review comments from rb and address them."),
            text("Annotate every hunk of this review with what and why."),
            text("Put that review's findings inline in rb."),
        ],
        retired: agent_setup::plugin::Retired {
            plugins: Vec::new(),
            skills: OLD_SKILLS.iter().map(|s| text(s)).collect(),
            helpers: vec![text(crate::annotations::DEFAULT_AGENT)],
            shipped: SHIPPED.iter().map(|s| text(s)).collect(),
            stamp: None,
        },
    }
}

/// The cheap helper agent that writes hunk annotations.
fn helper(model: Option<String>) -> agent_setup::Subagent {
    agent_setup::Subagent {
        name: crate::annotations::DEFAULT_AGENT.into(),
        description: "Writes rb's hunk annotations: what each part of a review's change does and why, from what the change records. Hand it batches of hunks from list_hunks.".into(),
        instructions: ANNOTATOR.into(),
        model,
        claude_model: Some("haiku".into()),
        codex_effort: Some("low".into()),
    }
}

/// The plugin in every agent here, Codex's helper agent beside it (a Codex
/// plugin can't carry one), and the annotator the person picked.
fn plugin_steps(with_skills: bool, options: &Options, all: bool) -> Vec<Step> {
    let kept = crate::annotations::settings();
    let model = options
        .annotator_model
        .clone()
        .or_else(|| kept.get("model").and_then(|m| m.as_str()).map(String::from));
    let mut steps = match agent_setup::plugin::Home::here("rb")
        .and_then(|at| agent_setup::plugin::install(&plugin(with_skills, model.clone()), &at, &[], false))
    {
        Ok(done) => done.iter().map(plugin_step).collect(),
        Err(agent_setup::plugin::Error::NoAgents { .. }) => vec![Step {
            part: Part::Skills,
            outcome: Outcome::Skipped,
            what: if all {
                "No agents here for rb's plugin.".into()
            } else {
                "No coding agent here (Claude Code, Copilot CLI, Codex or Antigravity) for rb's plugin.".into()
            },
        }],
        Err(e) => vec![Step {
            part: Part::Skills,
            outcome: Outcome::Failed,
            what: e.to_string(),
        }],
    };
    steps.extend(agents(
        Part::Skills,
        agent_setup::add_subagent_to(&helper(model.clone()), &[agent_setup::Agent::Codex]),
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

/// One agent's plugin step, as rb says it.
fn plugin_step(step: &agent_setup::plugin::Step) -> Step {
    use agent_setup::plugin::Outcome as Was;
    let agent = step.agents.first().map(|a| a.to_string()).unwrap_or_default();
    let path = step.path.display();
    let (outcome, said) = match step.outcome {
        Was::Installed => (
            Outcome::Done,
            format!("Installed the {PLUGIN} plugin for {agent}, in {path}."),
        ),
        Was::Updated => (
            Outcome::Done,
            format!("Updated the {PLUGIN} plugin for {agent}, in {path}."),
        ),
        Was::UpToDate => (
            Outcome::Skipped,
            format!("The {PLUGIN} plugin for {agent} is up to date, in {path}."),
        ),
        Was::Removed => (Outcome::Done, format!("Took the {PLUGIN} plugin out of {agent}.")),
        Was::NotInstalled => (Outcome::Skipped, format!("{agent} didn't have the {PLUGIN} plugin.")),
        Was::Outdated | Was::KeptEdited => (Outcome::Skipped, format!("The {PLUGIN} plugin for {agent}, in {path}.")),
    };
    let failed = step.notes.iter().any(|n| n.starts_with("Couldn't"));
    let mut what = said;
    for note in step.notes.iter().filter(|n| !n.starts_with("Turned off in")) {
        what.push(' ');
        what.push_str(note);
    }
    Step {
        part: Part::Skills,
        outcome: if failed { Outcome::Failed } else { outcome },
        what,
    }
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

/// rb's MCP server out of every agent that has it. Skills mode's skills
/// come out of the plugin, which is installed again without them.
fn take_out(part: Part) -> Vec<Step> {
    match part {
        Part::Mcp => agents(part, agent_setup::remove_mcp("rb")),
        Part::Skills | Part::Vscode | Part::Nvim => Vec::new(),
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
            Part::Mcp => steps.extend(take_out(part)),
            // The plugin and what older versions left.
            Part::Skills => {
                match agent_setup::plugin::Home::here("rb")
                    .and_then(|at| agent_setup::plugin::uninstall(&plugin(true, None), &at, &[], false))
                {
                    Ok(done) => steps.extend(
                        done.iter()
                            .filter(|s| s.outcome == agent_setup::plugin::Outcome::Removed)
                            .map(plugin_step),
                    ),
                    Err(e) => steps.push(Step {
                        part,
                        outcome: Outcome::Failed,
                        what: e.to_string(),
                    }),
                }
                steps.extend(agents(
                    part,
                    agent_setup::remove_subagent_from(crate::annotations::DEFAULT_AGENT, &[agent_setup::Agent::Codex]),
                ));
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
