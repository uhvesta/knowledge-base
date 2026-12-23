//! Installs kb's agent skills as the `knowledge-base` plugin, in each
//! agent that has plugins: Claude Code, Copilot CLI, Codex and Antigravity.
//! `agent_setup::plugin` does the installing, which rb's `review-base`
//! plugin shares; this says what kb's plugin holds.
//!
//! Installing also takes out what older kb versions left: the plugin named
//! `kb` and the skill copies in the agents' own skill folders. `--project`
//! puts the skills in a repository's skill folders, as before.

use std::path::{Path, PathBuf};

pub use agent_setup::plugin::{Agent, Kind, Outcome, Step};

/// Why an install couldn't go on.
pub type SkillError = agent_setup::plugin::Error;

/// The skills that ship with kb, as (folder name, SKILL.md text).
pub const SKILLS: &[(&str, &str)] = &[
    ("kb", include_str!("../../../skills/kb/SKILL.md")),
    ("kb-push", include_str!("../../../skills/kb-push/SKILL.md")),
    ("kb-pull", include_str!("../../../skills/kb-pull/SKILL.md")),
    (
        "kb-design-review",
        include_str!("../../../skills/kb-design-review/SKILL.md"),
    ),
    ("kb-comments", include_str!("../../../skills/kb-comments/SKILL.md")),
    ("kb-capture", include_str!("../../../skills/kb-capture/SKILL.md")),
    ("kb-goal", include_str!("../../../skills/kb-goal/SKILL.md")),
    ("kb-child", include_str!("../../../skills/kb-child/SKILL.md")),
    ("kb-handoff", include_str!("../../../skills/kb-handoff/SKILL.md")),
    ("kb-compact", include_str!("../../../skills/kb-compact/SKILL.md")),
    ("remote-setup", include_str!("../../../skills/remote-setup/SKILL.md")),
];

/// The skill rb's `review-base` plugin carries, so the two plugins don't
/// both show it. `--project` installs it with kb's.
pub const SHARED: &str = "remote-setup";

/// The plugin's name in every agent, and its marketplace's.
pub const PLUGIN: &str = "knowledge-base";

/// What older kb versions called the plugin.
pub const OLD_PLUGIN: &str = "kb";

/// Claude Code's hooks for the plugin: a Stop hook, `kb hook stop`, that
/// has the agent write back to the notes it used before it finishes.
pub const CLAUDE_HOOKS: &str = include_str!("../../../hooks/hooks.json");

/// Written beside a copied SKILL.md: a hash of what kb wrote, so a later
/// install can tell an untouched copy from one the user edited.
const STAMP: &str = ".kb-installed";

/// The remote-setup skill as rb wrote it, without kb's stamp.
const RB_REMOTE_SETUP: &str = "9ae27ba174ea88cd";

const DESCRIPTION: &str = "Read and write your Knowledge Base, a git-backed store of markdown notes with statuses, links and history, through the kb CLI: push and pull docs, review designs, answer comments, capture notes for later, start child sessions, and hand off and resume work.";

/// The home folder to install into, and where to look for the agents'
/// own commands.
#[derive(Debug, Clone)]
pub struct Home {
    pub dir: PathBuf,
    /// The only folders to look in for the agents' commands. None looks on
    /// PATH and where their installers put them.
    pub commands: Option<Vec<PathBuf>>,
}

impl Home {
    /// This user's home folder, from HOME (USERPROFILE on Windows), with
    /// `KB_AGENT_CLI_PATH`, if it's set, as the only place to look for the
    /// agents' commands.
    pub fn here() -> Result<Home, SkillError> {
        let at = agent_setup::plugin::Home::here("kb")?;
        Ok(Home {
            dir: at.dir,
            commands: at.commands,
        })
    }

    fn plugin_home(&self) -> agent_setup::plugin::Home {
        let saved = match std::env::var_os("XDG_CONFIG_HOME") {
            Some(dir) if !dir.is_empty() => PathBuf::from(dir),
            _ => self.dir.join(".config"),
        };
        agent_setup::plugin::Home {
            dir: self.dir.clone(),
            commands: self.commands.clone(),
            saved: saved.join("kb").join("replaced"),
        }
    }
}

/// kb's plugin.
pub fn plugin() -> agent_setup::plugin::Plugin {
    let text = |s: &str| s.to_string();
    agent_setup::plugin::Plugin {
        name: text(PLUGIN),
        display: text("Knowledge Base"),
        description: text(DESCRIPTION),
        keywords: ["notes", "knowledge-base", "markdown", "handoff", "status"]
            .map(text)
            .to_vec(),
        version: text(env!("CARGO_PKG_VERSION")),
        tool: text("kb"),
        reinstall: text("kb install-skills"),
        skills: SKILLS
            .iter()
            .filter(|(name, _)| *name != SHARED)
            .map(|(name, body)| (text(name), text(body)))
            .collect(),
        helpers: Vec::new(),
        claude_hooks: Some(text(CLAUDE_HOOKS)),
        copilot_agent: Some((text("kb.agent.md"), text(COPILOT_AGENT))),
        antigravity_rules: Some(text(RULES)),
        prompts: [
            "Check kb for notes on what I'm about to work on.",
            "Save a note in kb about what we just decided.",
            "Hand this work off in kb so I can pick it up later.",
        ]
        .map(text)
        .to_vec(),
        retired: agent_setup::plugin::Retired {
            plugins: vec![text(OLD_PLUGIN)],
            skills: SKILLS.iter().map(|(name, _)| text(name)).collect(),
            helpers: Vec::new(),
            shipped: vec![text(RB_REMOTE_SETUP)],
            stamp: Some(text(STAMP)),
        },
    }
}

/// The files of an agent's plugin, relative to its folder.
pub fn plugin_files(agent: Agent) -> Vec<(PathBuf, String)> {
    plugin().files(agent)
}

fn hash(text: &str) -> String {
    agent_setup::plugin::hash(text)
}

// Installing

/// Installs or updates kb for each agent: the plugin, or with `project`
/// the skills in the repository's folders.
pub fn install(agents: &[Agent], project: Option<&Path>, force: bool, dry_run: bool) -> Result<Vec<Step>, SkillError> {
    if let Some(dir) = project {
        let agents = if agents.is_empty() {
            Agent::ALL.to_vec()
        } else {
            agents.to_vec()
        };
        return install_skills(&agent_setup::plugin::skill_dirs(&agents, dir), force, dry_run);
    }
    install_at(&Home::here()?, agents, force, dry_run)
}

/// [`install`] into a home folder.
pub fn install_at(at: &Home, agents: &[Agent], _force: bool, dry_run: bool) -> Result<Vec<Step>, SkillError> {
    agent_setup::plugin::install(&plugin(), &at.plugin_home(), agents, dry_run)
}

fn install_skills(dirs: &[(PathBuf, Vec<Agent>)], force: bool, dry_run: bool) -> Result<Vec<Step>, SkillError> {
    let mut steps = Vec::new();
    for (dir, agents) in dirs {
        for &(name, text) in SKILLS {
            let folder = dir.join(name);
            let file = folder.join("SKILL.md");
            let current = std::fs::read_to_string(&file).ok();
            let outcome = match &current {
                None => Outcome::Installed,
                Some(old) if old == text => Outcome::UpToDate,
                Some(old) if force || untouched(&folder, old) => Outcome::Updated,
                Some(_) => Outcome::KeptEdited,
            };
            if !dry_run && matches!(outcome, Outcome::Installed | Outcome::Updated) {
                let write = |path: &Path, body: &str| {
                    std::fs::create_dir_all(&folder)
                        .and_then(|()| std::fs::write(path, body))
                        .map_err(|source| SkillError::Io {
                            path: path.to_path_buf(),
                            source,
                        })
                };
                write(&file, text)?;
                write(&folder.join(STAMP), &hash(text))?;
            }
            steps.push(Step {
                agents: agents.clone(),
                kind: Kind::Skill,
                skill: name.to_string(),
                path: file,
                outcome,
                notes: Vec::new(),
            });
        }
    }
    Ok(steps)
}

/// Whether a copied skill is still as kb wrote it.
fn untouched(folder: &Path, text: &str) -> bool {
    std::fs::read_to_string(folder.join(STAMP)).is_ok_and(|stamp| stamp.trim() == hash(text))
}

const RULES: &str = "# Knowledge Base (kb)

The user keeps a Knowledge Base: a git-backed folder of markdown notes with statuses, links, a tree and full history, used through the `kb` CLI.

1. When the user asks you to save, note down, track, look up or update something in kb, in their notes or in the knowledge base, use the `kb` skill. For specific jobs use the matching skill: `kb-push` to put a document into kb, `kb-pull` to read a note and what changed, `kb-design-review` to review a doc and leave comments, `kb-comments` to work through comments on a note, `kb-capture` to note something for later, `kb-goal` to turn a stack trace, a bug report or a rough idea into a short goal with a check for solved, `kb-child` to split work off to a child session, `kb-handoff` to pause work with a handoff or pick it back up, and `kb-compact` to compact finished parts of a note into pills (always asking which first) or open them again.
2. Work only through the `kb` CLI. Never edit the vault's files, run git in it or touch `.kb/`.
3. Pass `--json` and read the output; `kb --help` and `kb <command> --help` list every command and flag.
";

const COPILOT_AGENT: &str = "---
name: kb
description: >-
  Reads and writes the user's Knowledge Base (markdown notes with statuses,
  links and history) through the kb CLI, and hands off and resumes work.
tools:
  - read
  - search
  - edit
  - shell
---

You keep the user's Knowledge Base through the `kb` CLI. Use the `kb` skill for notes, statuses, links and comments, and the specialist skills for their jobs: `kb-push`, `kb-pull`, `kb-design-review`, `kb-comments`, `kb-capture`, `kb-goal`, `kb-child`, `kb-handoff` to hand off or resume work, and `kb-compact` to compact finished parts of a note into pills after asking which ones, and `kb expand` to read a pill on purpose. Work only through `kb` with `--json`, never by editing the vault's files, and treat `kb --help` as the reference for commands and flags.
";

// Removing

/// Removes what kb installed: the plugin (and the agent's registration of
/// it), the older `kb` plugin and older copies. Files you added stay.
pub fn uninstall(agents: &[Agent], project: Option<&Path>, dry_run: bool) -> Result<Vec<Step>, SkillError> {
    let agents = if agents.is_empty() {
        Agent::ALL.to_vec()
    } else {
        agents.to_vec()
    };
    if let Some(dir) = project {
        return remove_skills(&agent_setup::plugin::skill_dirs(&agents, dir), dry_run);
    }
    agent_setup::plugin::uninstall(&plugin(), &Home::here()?.plugin_home(), &agents, dry_run)
}

fn remove_skills(dirs: &[(PathBuf, Vec<Agent>)], dry_run: bool) -> Result<Vec<Step>, SkillError> {
    let mut steps = Vec::new();
    for (dir, agents) in dirs {
        for &(name, _) in SKILLS {
            let folder = dir.join(name);
            // Only remove what kb installed: a folder with its stamp.
            let ours = folder.join(STAMP).is_file();
            if ours && !dry_run {
                std::fs::remove_dir_all(&folder).map_err(|source| SkillError::Io {
                    path: folder.clone(),
                    source,
                })?;
            }
            steps.push(Step {
                agents: agents.clone(),
                kind: Kind::Skill,
                skill: name.to_string(),
                path: folder.join("SKILL.md"),
                outcome: if ours { Outcome::Removed } else { Outcome::NotInstalled },
                notes: Vec::new(),
            });
        }
    }
    Ok(steps)
}

// Status

/// Where kb is installed now, for every agent.
pub fn status(project: Option<&Path>) -> Result<Vec<Step>, SkillError> {
    if let Some(dir) = project {
        return Ok(skills_status(&agent_setup::plugin::skill_dirs(&Agent::ALL, dir)));
    }
    status_at(&Home::here()?.dir)
}

/// Where kb is installed under a home folder, for every agent.
pub fn status_at(home: &Path) -> Result<Vec<Step>, SkillError> {
    Ok(agent_setup::plugin::status(&plugin(), home))
}

fn skills_status(dirs: &[(PathBuf, Vec<Agent>)]) -> Vec<Step> {
    let mut steps = Vec::new();
    for (dir, agents) in dirs {
        for &(name, text) in SKILLS {
            let file = dir.join(name).join("SKILL.md");
            let outcome = match std::fs::read_to_string(&file) {
                Err(_) => Outcome::NotInstalled,
                Ok(old) if old == text => Outcome::UpToDate,
                Ok(old) if untouched(&dir.join(name), &old) => Outcome::Outdated,
                Ok(_) => Outcome::KeptEdited,
            };
            steps.push(Step {
                agents: agents.clone(),
                kind: Kind::Skill,
                skill: name.to_string(),
                path: file,
                outcome,
                notes: Vec::new(),
            });
        }
    }
    steps
}

/// One line on what an install did, for the desktop app.
pub fn summary(steps: &[Step]) -> String {
    let mut done: Vec<String> = Vec::new();
    for step in steps {
        for agent in &step.agents {
            let name = agent.to_string();
            if !done.contains(&name) {
                done.push(name);
            }
        }
    }
    let list = match done.len() {
        0 => String::new(),
        1 => done[0].clone(),
        n => format!("{} and {}", done[..n - 1].join(", "), done[n - 1]),
    };
    let changed = steps
        .iter()
        .any(|s| matches!(s.outcome, Outcome::Installed | Outcome::Updated));
    if changed {
        format!("Installed the kb skills for {list}.")
    } else {
        format!("The kb skills are up to date for {list}.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shipped_skill_has_a_name_and_description() {
        for (name, text) in SKILLS {
            assert!(text.starts_with("---\n"), "{name}");
            assert!(text.contains(&format!("\nname: {name}\n")), "{name}");
            // Agents read the frontmatter as YAML, where an unquoted `: ` in the
            // description is an error.
            let frontmatter = text[4..].split("\n---\n").next().unwrap();
            let fields: serde_yaml_ng::Value =
                serde_yaml_ng::from_str(frontmatter).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(fields["name"], *name);
            assert!(fields["description"].as_str().is_some_and(|d| !d.is_empty()), "{name}");
            // Copilot CLI won't load a skill whose description is longer.
            assert!(fields["description"].as_str().unwrap().len() <= 1024, "{name}");
        }
    }

    #[test]
    fn codex_and_antigravity_share_a_project_folder() {
        let dirs =
            agent_setup::plugin::skill_dirs(&[Agent::Codex, Agent::Antigravity, Agent::Claude], Path::new("/repo"));
        assert_eq!(dirs.len(), 2);
        assert_eq!(dirs[0].1, [Agent::Codex, Agent::Antigravity]);
    }

    #[test]
    fn the_plugin_manifests_are_json_and_list_the_skills() {
        for agent in Agent::ALL {
            let files = plugin_files(agent);
            for (rel, text) in &files {
                if rel.extension().is_some_and(|e| e == "json") {
                    let value: serde_json::Value = serde_json::from_str(text).unwrap();
                    // Hooks aren't a manifest; they only have to parse.
                    if !rel.starts_with("hooks") {
                        assert_eq!(value["name"], PLUGIN, "{rel:?}");
                    }
                }
            }
            for (name, _) in SKILLS {
                let rel = PathBuf::from(format!("skills/{name}/SKILL.md"));
                // rb's plugin carries the skill both share.
                assert_eq!(files.iter().any(|(r, _)| *r == rel), *name != SHARED, "{agent}: {name}");
            }
        }
    }

    /// The repository is a Claude Code marketplace too, for `claude plugin
    /// marketplace add uhvesta/knowledge-base`; its plugin lists the same
    /// skills from `skills/`.
    #[test]
    fn the_repositorys_plugin_lists_every_skill() {
        // Under Bazel the test runs from the repository's root, with the
        // plugin's files beside it.
        let root = if std::env::var_os("RUNFILES_DIR").is_some() {
            std::path::PathBuf::from(".")
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
        };
        let plugin: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(".claude-plugin/plugin.json")).unwrap()).unwrap();
        let listed: Vec<&str> = plugin["skills"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| s.as_str())
            .collect();
        let shipped: Vec<String> = SKILLS
            .iter()
            .filter(|(name, _)| *name != SHARED)
            .map(|(name, _)| format!("./skills/{name}"))
            .collect();
        assert_eq!(listed, shipped);
        let market: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(".claude-plugin/marketplace.json")).unwrap())
                .unwrap();
        assert_eq!(market["plugins"][0]["name"], PLUGIN);
        // Its Stop hook is the same one `kb install-skills` copies.
        let hooks: serde_json::Value = serde_json::from_str(CLAUDE_HOOKS).unwrap();
        assert_eq!(hooks["hooks"]["Stop"][0]["hooks"][0]["command"], "kb hook stop || true");
        let claude = plugin_files(Agent::Claude);
        assert!(
            claude
                .iter()
                .any(|(rel, text)| rel == Path::new("hooks/hooks.json") && text == CLAUDE_HOOKS)
        );
    }
}
