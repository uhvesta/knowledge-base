//! Installs kb's agent skills, as a plugin where the agent has plugins.
//!
//! Claude Code, Copilot CLI and Antigravity each get a `kb` plugin folder
//! holding the skills and the agent's own manifest:
//!
//! - Claude Code: `~/.claude/plugins/kb`, registered with `claude plugin`
//!   as `kb@kb` when the `claude` command is found.
//! - Copilot CLI: `~/.copilot/installed-plugins/kb`, handed to `copilot
//!   plugin install` when the `copilot` command is found.
//! - Antigravity: `~/.gemini/config/plugins/kb`.
//!
//! Codex has no plugins, so it gets the skills in `~/.agents/skills`, and
//! `--project` puts the skills in a repository's skill folders as before.
//!
//! A plugin folder lists the files kb wrote in `.kb-manifest`. Installing
//! again replaces only those, and keeps anything else you put there; the
//! new folder is built beside the old one and swapped in, so a failure
//! leaves the old one as it was.

use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde::Serialize;
use serde_json::json;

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

/// The plugin's name in every agent, and in Claude Code its marketplace's.
pub const PLUGIN: &str = "kb";

/// Claude Code's hooks for the plugin: a Stop hook, `kb hook stop`, that
/// has the agent write back to the notes it used before it finishes.
pub const CLAUDE_HOOKS: &str = include_str!("../../../hooks/hooks.json");

/// The files kb wrote in a plugin folder, one relative path a line.
const MANIFEST: &str = ".kb-manifest";

/// Written beside a copied SKILL.md: a hash of what kb wrote, so a later
/// install can tell an untouched copy from one the user edited.
const STAMP: &str = ".kb-installed";

/// Where to look for an agent's command besides PATH. Set it to a list of
/// folders to look only there (tests do, to use stand-ins).
const CLI_PATH: &str = "KB_AGENT_CLI_PATH";

const DESCRIPTION: &str = "Read and write your Knowledge Base, a git-backed store of markdown notes with statuses, links and history, through the kb CLI: push and pull docs, review designs, answer comments, capture notes for later, start child sessions, and hand off and resume work.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
    Antigravity,
    Copilot,
}

impl Agent {
    pub const ALL: [Agent; 4] = [Agent::Claude, Agent::Codex, Agent::Antigravity, Agent::Copilot];

    /// The name `--for` takes.
    pub fn id(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Antigravity => "antigravity",
            Agent::Copilot => "copilot",
        }
    }

    /// The agent's plugin folder under the home folder, if it has plugins.
    fn plugin_dir(self) -> Option<&'static str> {
        match self {
            Agent::Claude => Some(".claude/plugins/kb"),
            Agent::Copilot => Some(".copilot/installed-plugins/kb"),
            Agent::Antigravity => Some(".gemini/config/plugins/kb"),
            Agent::Codex => None,
        }
    }

    /// Where the agent reads personal skills. Codex's skills go here; for the
    /// others it's where kb put them before it made plugins.
    fn user_skills(self) -> &'static str {
        match self {
            Agent::Claude => ".claude/skills",
            Agent::Codex => ".agents/skills",
            Agent::Antigravity => ".gemini/config/skills",
            Agent::Copilot => ".copilot/skills",
        }
    }

    /// Where the agent reads a repository's skills, under its root.
    fn project_skills(self) -> &'static str {
        match self {
            Agent::Claude => ".claude/skills",
            Agent::Codex | Agent::Antigravity => ".agents/skills",
            Agent::Copilot => ".github/skills",
        }
    }

    /// Whether the agent is set up for the user with this home folder.
    #[cfg(all(feature = "git", not(target_arch = "wasm32")))]
    pub(crate) fn is_here(self, home: &Path) -> bool {
        home.join(self.marker()).is_dir()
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

impl std::str::FromStr for Agent {
    type Err = String;

    fn from_str(s: &str) -> Result<Agent, String> {
        Agent::ALL
            .into_iter()
            .find(|a| a.id().eq_ignore_ascii_case(s.trim()))
            .ok_or_else(|| format!("`{s}` isn't an agent kb knows. Use claude, codex, antigravity or copilot."))
    }
}

/// What a step installed: a plugin folder, or one skill's folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Plugin,
    Skill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Installed,
    Updated,
    UpToDate,
    /// Installed, but from an older kb.
    Outdated,
    /// The installed copy was edited; it was left alone.
    KeptEdited,
    Removed,
    NotInstalled,
}

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub agents: Vec<Agent>,
    pub kind: Kind,
    /// The plugin's name, or the skill's.
    pub skill: &'static str,
    pub path: PathBuf,
    pub outcome: Outcome,
    /// Anything else to know: the agent's own command registered the
    /// plugin, or what to run to finish.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum SkillError {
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

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> SkillError + '_ {
    move |source| SkillError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// The home folder to install into, and where to look for the agents'
/// own commands.
#[derive(Debug, Clone)]
pub struct Home {
    pub dir: PathBuf,
    /// The only folders to look in for `claude` and `copilot`. None looks
    /// on PATH and where their installers put them.
    pub commands: Option<Vec<PathBuf>>,
}

impl Home {
    /// This user's home folder, from HOME (USERPROFILE on Windows), with
    /// `KB_AGENT_CLI_PATH`, if it's set, as the only place to look for the
    /// agents' commands.
    pub fn here() -> Result<Home, SkillError> {
        let dir = ["HOME", "USERPROFILE"]
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .find(|p| !p.as_os_str().is_empty())
            .ok_or(SkillError::NoHome)?;
        let commands = std::env::var_os(CLI_PATH).map(|p| std::env::split_paths(&p).collect());
        Ok(Home { dir, commands })
    }
}

/// The agents to install for: the ones named, or every one set up here.
fn chosen(agents: &[Agent], home: &Path) -> Result<Vec<Agent>, SkillError> {
    if !agents.is_empty() {
        let mut out = Vec::new();
        for &a in agents {
            if !out.contains(&a) {
                out.push(a);
            }
        }
        return Ok(out);
    }
    let found: Vec<Agent> = Agent::ALL
        .into_iter()
        .filter(|a| home.join(a.marker()).is_dir())
        .collect();
    if found.is_empty() {
        return Err(SkillError::NoAgents {
            home: home.to_path_buf(),
        });
    }
    Ok(found)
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

// Installing

/// Installs or updates kb for each agent. Without `project`, that's a plugin
/// for Claude Code, Copilot CLI and Antigravity and the skills for Codex;
/// with it, the skills in the repository's folders.
pub fn install(agents: &[Agent], project: Option<&Path>, force: bool, dry_run: bool) -> Result<Vec<Step>, SkillError> {
    if let Some(dir) = project {
        let agents = if agents.is_empty() {
            Agent::ALL.to_vec()
        } else {
            agents.to_vec()
        };
        return install_skills(&skill_dirs(&agents, dir, Agent::project_skills), force, dry_run);
    }
    install_at(&Home::here()?, agents, force, dry_run)
}

/// [`install`] into a home folder.
pub fn install_at(at: &Home, agents: &[Agent], force: bool, dry_run: bool) -> Result<Vec<Step>, SkillError> {
    let home = &at.dir;
    let mut steps = Vec::new();
    for agent in chosen(agents, home)? {
        match agent.plugin_dir() {
            Some(dir) => steps.push(install_plugin(agent, at, &home.join(dir), force, dry_run)?),
            None => steps.extend(install_skills(
                &[(home.join(agent.user_skills()), vec![agent])],
                force,
                dry_run,
            )?),
        }
    }
    Ok(steps)
}

/// The skill folders to write, one per distinct folder, with the agents
/// that read each (Codex and Antigravity share `.agents/skills` in a repo).
fn skill_dirs(agents: &[Agent], base: &Path, dir: fn(Agent) -> &'static str) -> Vec<(PathBuf, Vec<Agent>)> {
    let mut out: Vec<(PathBuf, Vec<Agent>)> = Vec::new();
    for &agent in agents {
        let path = base.join(dir(agent));
        match out.iter_mut().find(|(d, _)| *d == path) {
            Some((_, list)) => list.push(agent),
            None => out.push((path, vec![agent])),
        }
    }
    out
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
                std::fs::create_dir_all(&folder).map_err(io(&folder))?;
                std::fs::write(&file, text).map_err(io(&file))?;
                let stamp = folder.join(STAMP);
                std::fs::write(&stamp, hash(text)).map_err(io(&stamp))?;
            }
            steps.push(Step {
                agents: agents.clone(),
                kind: Kind::Skill,
                skill: name,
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

/// The files of an agent's plugin, relative to its folder.
pub fn plugin_files(agent: Agent) -> Vec<(PathBuf, String)> {
    let version = env!("CARGO_PKG_VERSION");
    let author = json!({ "name": "Knowledge Base contributors" });
    let keywords = json!(["notes", "knowledge-base", "markdown", "handoff", "status"]);
    let skills: Vec<String> = SKILLS.iter().map(|(name, _)| format!("./skills/{name}")).collect();
    let pretty = |value: serde_json::Value| serde_json::to_string_pretty(&value).unwrap_or_default() + "\n";
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    match agent {
        Agent::Claude => {
            files.push((
                PathBuf::from(".claude-plugin/plugin.json"),
                pretty(json!({
                    "name": PLUGIN,
                    "displayName": "Knowledge Base",
                    "version": version,
                    "description": DESCRIPTION,
                    "author": author,
                    "keywords": keywords,
                    "skills": skills,
                })),
            ));
            files.push((
                PathBuf::from(".claude-plugin/marketplace.json"),
                pretty(json!({
                    "$schema": "https://anthropic.com/claude-code/marketplace.schema.json",
                    "name": PLUGIN,
                    "description": "The kb plugin, installed by `kb install-skills`.",
                    "owner": author,
                    "plugins": [{
                        "name": PLUGIN,
                        "description": DESCRIPTION,
                        "category": "productivity",
                        "source": "./",
                    }],
                })),
            ));
            files.push((PathBuf::from("hooks/hooks.json"), CLAUDE_HOOKS.to_string()));
        }
        Agent::Copilot => {
            files.push((
                PathBuf::from("plugin.json"),
                pretty(json!({
                    "$schema": "https://agent-plugins.org/v1.0/schema.json",
                    "name": PLUGIN,
                    "version": version,
                    "description": DESCRIPTION,
                    "author": author,
                    "keywords": keywords,
                })),
            ));
            files.push((
                PathBuf::from("com.github.copilot/agents/kb.agent.md"),
                COPILOT_AGENT.to_string(),
            ));
        }
        Agent::Antigravity => {
            files.push((
                PathBuf::from("plugin.json"),
                pretty(json!({
                    "$schema": "https://antigravity.google/schemas/v1/plugin.json",
                    "name": PLUGIN,
                    "displayName": "Knowledge Base",
                    "version": version,
                    "description": DESCRIPTION,
                    "author": author,
                    "keywords": keywords,
                    "suggestedPrompts": [
                        "Check kb for notes on what I'm about to work on.",
                        "Save a note in kb about what we just decided.",
                        "Hand this work off in kb so I can pick it up later.",
                    ],
                })),
            ));
            files.push((PathBuf::from("rules/AGENTS.md"), RULES.to_string()));
        }
        Agent::Codex => return Vec::new(),
    }
    for (name, text) in SKILLS {
        files.push((PathBuf::from(format!("skills/{name}/SKILL.md")), text.to_string()));
    }
    files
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

/// Root-relative path with only normal parts (no `..`, no absolute start).
fn safe_rel(raw: &str) -> Option<PathBuf> {
    let p = PathBuf::from(raw.trim());
    let ok = !p.as_os_str().is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)));
    ok.then_some(p)
}

/// The files kb wrote in a plugin folder.
fn owned(root: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(root.join(MANIFEST))
        .map(|text| text.lines().filter_map(safe_rel).collect())
        .unwrap_or_default()
}

/// Every file under `dir`, relative to it. Links aren't followed.
fn files_in(dir: &Path) -> Vec<PathBuf> {
    fn walk(base: &Path, rel: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(base.join(rel)) else {
            return;
        };
        for entry in entries.flatten() {
            let child = rel.join(entry.file_name());
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                walk(base, &child, out);
            } else {
                out.push(child);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, Path::new(""), &mut out);
    out
}

/// Removes empty folders under and including `dir`; true if `dir` went.
fn prune(dir: &Path) -> bool {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                prune(&entry.path());
            }
        }
    }
    std::fs::remove_dir(dir).is_ok()
}

/// How the plugin folder compares with what this kb would write.
fn compare(root: &Path, files: &[(PathBuf, String)]) -> Outcome {
    if !root.join(MANIFEST).is_file() {
        return Outcome::NotInstalled;
    }
    let owned = owned(root);
    let same = owned.len() == files.len()
        && files.iter().all(|(rel, text)| {
            owned.contains(rel) && std::fs::read_to_string(root.join(rel)).is_ok_and(|now| now == *text)
        });
    if same { Outcome::UpToDate } else { Outcome::Outdated }
}

fn install_plugin(agent: Agent, at: &Home, root: &Path, force: bool, dry_run: bool) -> Result<Step, SkillError> {
    let files = plugin_files(agent);
    let outcome = match compare(root, &files) {
        Outcome::NotInstalled => Outcome::Installed,
        Outcome::Outdated => Outcome::Updated,
        other => other,
    };
    let mut notes = Vec::new();
    if !dry_run && outcome != Outcome::UpToDate {
        write_plugin(root, &files)?;
    }
    notes.extend(retire_old_copies(agent, &at.dir, force, dry_run)?);
    if !dry_run {
        notes.extend(register(agent, at, root));
    }
    Ok(Step {
        agents: vec![agent],
        kind: Kind::Plugin,
        skill: PLUGIN,
        path: root.to_path_buf(),
        outcome,
        notes,
    })
}

/// Builds the plugin beside `root`, with any files of the user's carried
/// over, checks it, and swaps it in. On any failure the old one stays.
fn write_plugin(root: &Path, files: &[(PathBuf, String)]) -> Result<(), SkillError> {
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let pid = std::process::id();
    let staging = root.with_file_name(format!(".{name}.staging-{pid}"));
    let old = root.with_file_name(format!(".{name}.old-{pid}"));
    let _ = std::fs::remove_dir_all(&staging);
    let built = (|| {
        std::fs::create_dir_all(&staging).map_err(io(&staging))?;
        if root.is_dir() {
            let ours = owned(root);
            for rel in files_in(root) {
                if rel != Path::new(MANIFEST) && !ours.contains(&rel) {
                    let to = staging.join(&rel);
                    if let Some(parent) = to.parent() {
                        std::fs::create_dir_all(parent).map_err(io(parent))?;
                    }
                    std::fs::copy(root.join(&rel), &to).map_err(io(&to))?;
                }
            }
        }
        let mut manifest = String::new();
        for (rel, text) in files {
            let to = staging.join(rel);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(io(parent))?;
            }
            std::fs::write(&to, text).map_err(io(&to))?;
            manifest.push_str(&rel.to_string_lossy().replace('\\', "/"));
            manifest.push('\n');
        }
        let path = staging.join(MANIFEST);
        std::fs::write(&path, manifest).map_err(io(&path))?;
        for (rel, text) in files {
            let path = staging.join(rel);
            if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
                return Err(SkillError::Io {
                    path,
                    source: std::io::Error::other("what was written didn't read back the same"),
                });
            }
        }
        Ok(())
    })();
    if let Err(e) = built {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    let had_old = root.exists();
    if had_old {
        let _ = std::fs::remove_dir_all(&old);
        if let Err(e) = std::fs::rename(root, &old) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(io(root)(e));
        }
    }
    if let Err(e) = std::fs::rename(&staging, root) {
        if had_old {
            let _ = std::fs::rename(&old, root);
        }
        let _ = std::fs::remove_dir_all(&staging);
        return Err(io(root)(e));
    }
    if had_old {
        let _ = std::fs::remove_dir_all(&old);
    }
    Ok(())
}

/// Removes the skill copies an older kb put where the agent reads personal
/// skills, so they don't show twice beside the plugin's. Copies you edited
/// stay unless `force`.
fn retire_old_copies(agent: Agent, home: &Path, force: bool, dry_run: bool) -> Result<Vec<String>, SkillError> {
    let dir = home.join(agent.user_skills());
    let mut removed = 0;
    let mut notes = Vec::new();
    for &(name, _) in SKILLS {
        let folder = dir.join(name);
        // Only folders kb made carry its stamp.
        if !folder.join(STAMP).is_file() {
            continue;
        }
        let text = std::fs::read_to_string(folder.join("SKILL.md")).unwrap_or_default();
        if force || untouched(&folder, &text) {
            if !dry_run {
                std::fs::remove_dir_all(&folder).map_err(io(&folder))?;
            }
            removed += 1;
        } else {
            notes.push(format!(
                "Your edited copy of the {name} skill in {} is still there, so {agent} sees it twice. Delete it, or pass --force to.",
                folder.display()
            ));
        }
    }
    if removed > 0 {
        notes.push(format!("Removed the older copies kb put in {}.", dir.display()));
    }
    Ok(notes)
}

/// Turns the plugin on with the agent's own command, where it has one, and
/// says how to finish where it isn't installed here.
fn register(agent: Agent, at: &Home, root: &Path) -> Vec<String> {
    let home = &at.dir;
    let shown = root.display();
    match agent {
        Agent::Claude => {
            let Some(claude) = find_cli("claude", at) else {
                return vec![format!(
                    "Claude Code's `claude` command isn't on this computer's PATH. To turn the plugin on, run `claude plugin marketplace add {shown}` and then `claude plugin install kb@kb`."
                )];
            };
            if claude_registered(home) {
                return vec!["Claude Code reads the plugin from this folder; new sessions pick up the change.".into()];
            }
            let added = run(&claude, &["plugin", "marketplace", "add"], Some(root), at);
            let installed = added.and_then(|_| run(&claude, &["plugin", "install", "kb@kb"], None, at));
            match installed {
                Ok(_) => vec!["Turned on in Claude Code as kb@kb. New sessions have it.".into()],
                Err(e) => vec![format!(
                    "Couldn't turn it on in Claude Code ({e}). Run `claude plugin marketplace add {shown}` and then `claude plugin install kb@kb`."
                )],
            }
        }
        Agent::Copilot => {
            let Some(copilot) = find_cli("copilot", at) else {
                return vec![format!(
                    "Copilot CLI's `copilot` command isn't on this computer's PATH. Once it is, run `copilot plugin install {shown}`, or `kb install-skills` again."
                )];
            };
            // Copilot keeps its own copy, so the old one goes first.
            let _ = run(&copilot, &["plugin", "uninstall", PLUGIN], None, at);
            match run(&copilot, &["plugin", "install"], Some(root), at) {
                Ok(_) => {
                    // Copilot copied it; this folder would only be a stale duplicate.
                    let _ = std::fs::remove_dir_all(root);
                    vec!["Installed in Copilot CLI with `copilot plugin install`.".into()]
                }
                Err(e) => vec![format!(
                    "Couldn't install it in Copilot CLI ({e}). Run `copilot plugin install {shown}`."
                )],
            }
        }
        Agent::Antigravity | Agent::Codex => Vec::new(),
    }
}

/// Whether Claude Code lists `kb@kb` among its installed plugins.
fn claude_registered(home: &Path) -> bool {
    std::fs::read_to_string(home.join(".claude/plugins/installed_plugins.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .is_some_and(|v| v["plugins"].get("kb@kb").is_some())
}

/// Where to look for an agent's command: PATH, then the places installers
/// put them, since an app opened from the Dock or Start gets a short PATH.
fn cli_dirs(at: &Home) -> Vec<PathBuf> {
    if let Some(only) = &at.commands {
        return only.clone();
    }
    let home = &at.dir;
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for rel in [
        ".local/bin",
        ".claude/local",
        ".npm-global/bin",
        ".bun/bin",
        ".volta/bin",
    ] {
        dirs.push(home.join(rel));
    }
    if cfg!(windows) {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(appdata).join("npm"));
        }
    } else {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    dirs
}

fn find_cli(name: &str, at: &Home) -> Option<PathBuf> {
    let names: Vec<String> = if cfg!(windows) {
        ["exe", "cmd", "bat"]
            .iter()
            .map(|ext| format!("{name}.{ext}"))
            .collect()
    } else {
        vec![name.to_string()]
    };
    cli_dirs(at)
        .into_iter()
        .flat_map(|dir| names.iter().map(move |n| dir.join(n)).collect::<Vec<_>>())
        .find(|p| p.is_file())
}

/// Runs an agent's command, with its folder and the usual places on PATH
/// so a script that starts with `env node` finds node.
fn run(cli: &Path, args: &[&str], path_arg: Option<&Path>, at: &Home) -> Result<String, String> {
    let mut command = if cfg!(windows) && cli.extension().is_some_and(|e| e == "cmd" || e == "bat") {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(cli);
        c
    } else {
        Command::new(cli)
    };
    command.args(args);
    if let Some(p) = path_arg {
        command.arg(p);
    }
    let mut dirs = cli_dirs(at);
    if let Some(parent) = cli.parent() {
        dirs.insert(0, parent.to_path_buf());
    }
    if let Ok(path) = std::env::join_paths(dirs) {
        command.env("PATH", path);
    }
    let out = command
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let said = if stderr.is_empty() { stdout } else { stderr };
        let first = said.lines().last().unwrap_or("").trim().to_string();
        Err(if first.is_empty() {
            format!("it exited with {}", out.status)
        } else {
            first
        })
    }
}

// Removing

/// Removes what kb installed: the plugin (and the agent's registration of
/// it), Codex's skills, and any older copies. Files you added stay.
pub fn uninstall(agents: &[Agent], project: Option<&Path>, dry_run: bool) -> Result<Vec<Step>, SkillError> {
    let agents = if agents.is_empty() {
        Agent::ALL.to_vec()
    } else {
        agents.to_vec()
    };
    if let Some(dir) = project {
        return remove_skills(&skill_dirs(&agents, dir, Agent::project_skills), dry_run);
    }
    let at = Home::here()?;
    let home = &at.dir;
    let mut steps = Vec::new();
    for agent in agents {
        let Some(dir) = agent.plugin_dir() else {
            steps.extend(remove_skills(
                &[(home.join(agent.user_skills()), vec![agent])],
                dry_run,
            )?);
            continue;
        };
        let root = home.join(dir);
        let mut notes = Vec::new();
        let mut removed = false;
        if !dry_run {
            match agent {
                Agent::Claude => {
                    if let Some(claude) = find_cli("claude", &at)
                        && claude_registered(home)
                    {
                        let _ = run(&claude, &["plugin", "uninstall", "kb@kb"], None, &at);
                        let _ = run(&claude, &["plugin", "marketplace", "remove", PLUGIN], None, &at);
                        notes.push("Turned off in Claude Code.".into());
                        removed = true;
                    }
                }
                Agent::Copilot => {
                    if let Some(copilot) = find_cli("copilot", &at)
                        && run(&copilot, &["plugin", "uninstall", PLUGIN], None, &at).is_ok()
                    {
                        notes.push("Uninstalled from Copilot CLI.".into());
                        removed = true;
                    }
                }
                _ => {}
            }
        }
        if root.join(MANIFEST).is_file() {
            removed = true;
            if !dry_run {
                let mut ours = owned(&root);
                ours.push(PathBuf::from(MANIFEST));
                for rel in ours {
                    let path = root.join(rel);
                    if path.is_file() {
                        std::fs::remove_file(&path).map_err(io(&path))?;
                    }
                }
                if !prune(&root) {
                    notes.push(format!("Kept the files you added in {}.", root.display()));
                }
            }
        }
        let old = remove_skills(&[(home.join(agent.user_skills()), vec![agent])], dry_run)?;
        if old.iter().any(|s| s.outcome == Outcome::Removed) {
            notes.push(format!(
                "Removed the older copies kb put in {}.",
                home.join(agent.user_skills()).display()
            ));
            removed = true;
        }
        steps.push(Step {
            agents: vec![agent],
            kind: Kind::Plugin,
            skill: PLUGIN,
            path: root,
            outcome: if removed {
                Outcome::Removed
            } else {
                Outcome::NotInstalled
            },
            notes,
        });
    }
    Ok(steps)
}

fn remove_skills(dirs: &[(PathBuf, Vec<Agent>)], dry_run: bool) -> Result<Vec<Step>, SkillError> {
    let mut steps = Vec::new();
    for (dir, agents) in dirs {
        for &(name, _) in SKILLS {
            let folder = dir.join(name);
            // Only remove what kb installed: a folder with its stamp.
            let ours = folder.join(STAMP).is_file();
            if ours && !dry_run {
                std::fs::remove_dir_all(&folder).map_err(io(&folder))?;
            }
            steps.push(Step {
                agents: agents.clone(),
                kind: Kind::Skill,
                skill: name,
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
        return Ok(skills_status(&skill_dirs(&Agent::ALL, dir, Agent::project_skills)));
    }
    status_at(&Home::here()?.dir)
}

/// Where kb is installed under a home folder, for every agent.
pub fn status_at(home: &Path) -> Result<Vec<Step>, SkillError> {
    let mut steps = Vec::new();
    for agent in Agent::ALL {
        let Some(dir) = agent.plugin_dir() else {
            steps.extend(skills_status(&[(home.join(agent.user_skills()), vec![agent])]));
            continue;
        };
        let root = home.join(dir);
        let mut notes = Vec::new();
        let mut outcome = compare(&root, &plugin_files(agent));
        match agent {
            Agent::Claude if outcome != Outcome::NotInstalled && !claude_registered(home) => {
                notes.push("Not turned on in Claude Code yet. `kb install-skills --for claude` turns it on.".into());
            }
            // Copilot CLI keeps a copy of its own, and kb's goes once it has it.
            Agent::Copilot if outcome != Outcome::NotInstalled && !copilot_has_it(home) => {
                notes.push("Not turned on in Copilot CLI yet. `kb install-skills --for copilot` turns it on.".into());
            }
            Agent::Copilot if outcome == Outcome::NotInstalled && copilot_has_it(home) => {
                outcome = Outcome::UpToDate;
                notes.push("Installed in Copilot CLI's own plugin folder.".into());
            }
            _ => {}
        }
        steps.push(Step {
            agents: vec![agent],
            kind: Kind::Plugin,
            skill: PLUGIN,
            path: root,
            outcome,
            notes,
        });
    }
    Ok(steps)
}

/// Whether Copilot CLI has its own copy of the plugin, made by `copilot
/// plugin install`.
fn copilot_has_it(home: &Path) -> bool {
    std::fs::read_dir(home.join(".copilot/installed-plugins/_direct"))
        .map(|entries| {
            entries
                .flatten()
                .any(|e| e.file_name().to_string_lossy().split('-').next() == Some(PLUGIN))
        })
        .unwrap_or(false)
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
                skill: name,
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
        }
    }

    #[test]
    fn codex_and_antigravity_share_a_project_folder() {
        let dirs = skill_dirs(
            &[Agent::Codex, Agent::Antigravity, Agent::Claude],
            Path::new("/repo"),
            Agent::project_skills,
        );
        assert_eq!(dirs.len(), 2);
        assert_eq!(dirs[0].1, [Agent::Codex, Agent::Antigravity]);
    }

    #[test]
    fn the_plugin_manifests_are_json_and_list_the_skills() {
        for agent in [Agent::Claude, Agent::Copilot, Agent::Antigravity] {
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
                assert!(files.iter().any(|(r, _)| *r == rel), "{agent}: {name}");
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
        let shipped: Vec<String> = SKILLS.iter().map(|(name, _)| format!("./skills/{name}")).collect();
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

    #[test]
    fn manifest_paths_stay_inside_the_folder() {
        assert_eq!(
            safe_rel("skills/kb/SKILL.md"),
            Some(PathBuf::from("skills/kb/SKILL.md"))
        );
        assert_eq!(safe_rel("../etc/passwd"), None);
        assert_eq!(safe_rel("/etc/passwd"), None);
        assert_eq!(safe_rel(""), None);
    }
}
