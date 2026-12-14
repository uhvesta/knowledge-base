//! Installs the `kb` agent skills where coding agents look for them.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// The skills that ship with kb, as (folder name, SKILL.md text).
pub(crate) const SKILLS: &[(&str, &str)] = &[
    ("kb", include_str!("../../../skills/kb/SKILL.md")),
    ("kb-handoff", include_str!("../../../skills/kb-handoff/SKILL.md")),
];

/// Written beside each installed SKILL.md: a hash of what kb wrote, so a
/// later install can tell an untouched copy (safe to update) from one the
/// user edited (left alone unless they pass --force).
const STAMP: &str = ".kb-installed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Agent {
    Claude,
    Codex,
    Antigravity,
    Copilot,
}

impl Agent {
    pub(crate) const ALL: [Agent; 4] = [Agent::Claude, Agent::Codex, Agent::Antigravity, Agent::Copilot];

    /// Where the agent reads personal skills, under the home folder.
    fn user_dir(self) -> &'static str {
        match self {
            Agent::Claude => ".claude/skills",
            Agent::Codex => ".agents/skills",
            Agent::Antigravity => ".gemini/config/skills",
            Agent::Copilot => ".copilot/skills",
        }
    }

    /// Where the agent reads a repository's skills, under its root.
    fn project_dir(self) -> &'static str {
        match self {
            Agent::Claude => ".claude/skills",
            Agent::Codex | Agent::Antigravity => ".agents/skills",
            Agent::Copilot => ".github/skills",
        }
    }

    /// The folder whose presence shows the agent is set up for this user.
    fn marker(self) -> &'static str {
        match self {
            Agent::Claude => ".claude",
            Agent::Codex => ".codex",
            Agent::Antigravity => ".gemini",
            Agent::Copilot => ".copilot",
        }
    }
}

impl fmt::Display for Agent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Antigravity => "Antigravity",
            Agent::Copilot => "Copilot CLI",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Installed,
    Updated,
    UpToDate,
    /// The installed copy was edited; it was left alone.
    KeptEdited,
    Removed,
    NotInstalled,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Step {
    pub(crate) agents: Vec<Agent>,
    pub(crate) skill: &'static str,
    pub(crate) path: PathBuf,
    pub(crate) outcome: Outcome,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SkillError {
    #[error("couldn't find your home folder. Set HOME, or pass --project to install into a repository.")]
    NoHome,

    #[error("no coding agent found in {home}. Pass --for claude, codex, antigravity or copilot.")]
    NoAgents { home: PathBuf },

    #[error("couldn't write {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

fn home() -> Result<PathBuf, SkillError> {
    ["HOME", "USERPROFILE"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find(|p| !p.as_os_str().is_empty())
        .ok_or(SkillError::NoHome)
}

/// The skill folders to write, one per distinct directory, with the agents
/// that read each (Codex and Antigravity share `.agents/skills` in a repo).
fn targets(agents: &[Agent], project: Option<&Path>) -> Result<Vec<(PathBuf, Vec<Agent>)>, SkillError> {
    let base = match project {
        Some(dir) => dir.to_path_buf(),
        None => home()?,
    };
    let chosen: Vec<Agent> = if agents.is_empty() {
        if project.is_some() {
            Agent::ALL.to_vec()
        } else {
            let found: Vec<Agent> = Agent::ALL
                .into_iter()
                .filter(|a| base.join(a.marker()).is_dir())
                .collect();
            if found.is_empty() {
                return Err(SkillError::NoAgents { home: base });
            }
            found
        }
    } else {
        agents.to_vec()
    };
    let mut out: Vec<(PathBuf, Vec<Agent>)> = Vec::new();
    for agent in chosen {
        let dir = base.join(if project.is_some() {
            agent.project_dir()
        } else {
            agent.user_dir()
        });
        match out.iter_mut().find(|(d, _)| *d == dir) {
            Some((_, list)) => list.push(agent),
            None => out.push((dir, vec![agent])),
        }
    }
    Ok(out)
}

/// FNV-1a: stable across Rust versions, unlike the std hasher.
fn hash(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        h ^= u64::from(byte);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> SkillError + '_ {
    move |source| SkillError::Io {
        path: path.to_path_buf(),
        source,
    }
}

pub(crate) fn install(
    agents: &[Agent],
    project: Option<&Path>,
    force: bool,
    dry_run: bool,
) -> Result<Vec<Step>, SkillError> {
    let mut steps = Vec::new();
    for (dir, agents) in targets(agents, project)? {
        for &(name, text) in SKILLS {
            let folder = dir.join(name);
            let file = folder.join("SKILL.md");
            let current = std::fs::read_to_string(&file).ok();
            let stamp = std::fs::read_to_string(folder.join(STAMP)).ok();
            let outcome = match &current {
                None => Outcome::Installed,
                Some(old) if old == text => Outcome::UpToDate,
                Some(old) if force || stamp.as_deref().map(str::trim) == Some(hash(old).as_str()) => Outcome::Updated,
                Some(_) => Outcome::KeptEdited,
            };
            if !dry_run && matches!(outcome, Outcome::Installed | Outcome::Updated) {
                std::fs::create_dir_all(&folder).map_err(io(&folder))?;
                std::fs::write(&file, text).map_err(io(&file))?;
                let stamp_path = folder.join(STAMP);
                std::fs::write(&stamp_path, hash(text)).map_err(io(&stamp_path))?;
            }
            steps.push(Step {
                agents: agents.clone(),
                skill: name,
                path: file,
                outcome,
            });
        }
    }
    Ok(steps)
}

pub(crate) fn uninstall(agents: &[Agent], project: Option<&Path>, dry_run: bool) -> Result<Vec<Step>, SkillError> {
    let agents = if agents.is_empty() {
        Agent::ALL.to_vec()
    } else {
        agents.to_vec()
    };
    let mut steps = Vec::new();
    for (dir, agents) in targets(&agents, project)? {
        for &(name, _) in SKILLS {
            let folder = dir.join(name);
            let file = folder.join("SKILL.md");
            // Only remove what kb installed: a folder with its stamp.
            let ours = folder.join(STAMP).is_file();
            let outcome = if ours { Outcome::Removed } else { Outcome::NotInstalled };
            if ours && !dry_run {
                std::fs::remove_dir_all(&folder).map_err(io(&folder))?;
            }
            steps.push(Step {
                agents: agents.clone(),
                skill: name,
                path: file,
                outcome,
            });
        }
    }
    Ok(steps)
}

/// Where the skills are installed now, for every agent.
pub(crate) fn status(project: Option<&Path>) -> Result<Vec<Step>, SkillError> {
    let mut steps = Vec::new();
    for (dir, agents) in targets(&Agent::ALL, project)? {
        for &(name, text) in SKILLS {
            let file = dir.join(name).join("SKILL.md");
            let outcome = match std::fs::read_to_string(&file) {
                Err(_) => Outcome::NotInstalled,
                Ok(old) if old == text => Outcome::UpToDate,
                Ok(_) => Outcome::KeptEdited,
            };
            steps.push(Step {
                agents: agents.clone(),
                skill: name,
                path: file,
                outcome,
            });
        }
    }
    Ok(steps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shipped_skill_has_a_name_and_description() {
        for (name, text) in SKILLS {
            assert!(text.starts_with("---\n"), "{name}");
            assert!(text.contains(&format!("\nname: {name}\n")), "{name}");
            assert!(text.contains("\ndescription: "), "{name}");
        }
    }

    #[test]
    fn codex_and_antigravity_share_a_project_folder() {
        let dir = Path::new("/repo");
        let targets = targets(&[Agent::Codex, Agent::Antigravity, Agent::Claude], Some(dir)).unwrap();
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].1, [Agent::Codex, Agent::Antigravity]);
    }
}
