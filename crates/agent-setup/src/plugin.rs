//! Installs a tool's skills as a plugin in each coding agent that has
//! plugins: Claude Code, Copilot CLI, Codex and Antigravity. kb's is
//! `knowledge-base` and rb's is `review-base`.
//!
//! Each agent gets a folder holding the plugin, its skills and helper
//! agents, and a one-plugin marketplace where the agent's own command
//! installs from one:
//!
//! - Claude Code: `~/.claude/plugins/<name>`, turned on as `<name>@<name>`
//!   with `claude plugin`.
//! - Copilot CLI: `~/.copilot/local-plugins/<name>`, added as a local
//!   marketplace and installed as `<name>@<name>`. Copilot reads it where
//!   it is, so later installs reach it without another step.
//! - Codex: `~/.codex/local-plugins/<name>`, added and installed with
//!   `codex plugin`, which keeps a copy of each version.
//! - Antigravity: `~/.gemini/config/plugins/<name>`, which it reads itself.
//!
//! A plugin folder lists the files written there in `.<tool>-manifest`.
//! Installing again replaces only those and keeps anything else you put
//! there; the new folder is built beside the old one and swapped in, so a
//! failure leaves the old one as it was.
//!
//! Installing also takes out what older installs left: skill copies in the
//! agents' own skill folders, helper agents beside them, and plugins under
//! older names. A copy that isn't one this tool shipped, so likely one you
//! edited, is saved aside first and the note says where.

use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde::Serialize;
use serde_json::{Value, json};

use crate::Subagent;

/// A coding agent that can take a plugin.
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

    /// The folder, under the home folder, that holds its plugins.
    fn plugins_dir(self) -> &'static str {
        match self {
            Agent::Claude => ".claude/plugins",
            Agent::Copilot => ".copilot/local-plugins",
            Agent::Codex => ".codex/local-plugins",
            Agent::Antigravity => ".gemini/config/plugins",
        }
    }

    /// Where an older install put a plugin of this name, if anywhere.
    fn old_plugin_dir(self, name: &str) -> Option<String> {
        match self {
            Agent::Claude => Some(format!(".claude/plugins/{name}")),
            Agent::Copilot => Some(format!(".copilot/installed-plugins/{name}")),
            Agent::Antigravity => Some(format!(".gemini/config/plugins/{name}")),
            Agent::Codex => None,
        }
    }

    /// Where the agent reads personal skills, where older installs put
    /// copies. Copilot CLI also reads Codex's.
    fn user_skills(self) -> &'static str {
        match self {
            Agent::Claude => ".claude/skills",
            Agent::Codex => ".agents/skills",
            Agent::Antigravity => ".gemini/config/skills",
            Agent::Copilot => ".copilot/skills",
        }
    }

    /// Where the agent reads a repository's skills, under its root.
    pub fn project_skills(self) -> &'static str {
        match self {
            Agent::Claude => ".claude/skills",
            Agent::Codex | Agent::Antigravity => ".agents/skills",
            Agent::Copilot => ".github/skills",
        }
    }

    /// Where an older install put a helper agent, and its file name's end.
    fn old_helper(self) -> Option<(&'static str, &'static str)> {
        match self {
            Agent::Claude => Some((".claude/agents", ".md")),
            Agent::Copilot => Some((".copilot/agents", ".agent.md")),
            Agent::Codex | Agent::Antigravity => None,
        }
    }

    /// Whether the agent is set up for the user with this home folder.
    pub fn is_here(self, home: &Path) -> bool {
        home.join(self.marker()).is_dir()
    }

    /// The agent's own commands.
    fn commands(self) -> &'static [&'static str] {
        match self {
            Agent::Claude => &["claude"],
            Agent::Codex => &["codex"],
            Agent::Antigravity => &["agy", "antigravity"],
            Agent::Copilot => &["copilot"],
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

impl std::str::FromStr for Agent {
    type Err = String;

    fn from_str(s: &str) -> Result<Agent, String> {
        Agent::ALL
            .into_iter()
            .find(|a| a.id().eq_ignore_ascii_case(s.trim()))
            .ok_or_else(|| format!("`{s}` isn't an agent this knows. Use claude, codex, antigravity or copilot."))
    }
}

/// A tool's plugin, the same in every agent but for the files only one
/// agent reads.
#[derive(Debug, Clone)]
pub struct Plugin {
    /// Its name in every agent, and its marketplace's: `knowledge-base`.
    pub name: String,
    pub display: String,
    pub description: String,
    pub keywords: Vec<String>,
    pub version: String,
    /// The tool's command, `kb` or `rb`: it names the manifest.
    pub tool: String,
    /// What to run to install it again, for the notes.
    pub reinstall: String,
    /// (folder name, SKILL.md).
    pub skills: Vec<(String, String)>,
    /// Helper agents, in the plugin for Claude Code and Copilot CLI.
    pub helpers: Vec<Subagent>,
    /// Claude Code's hooks.json.
    pub claude_hooks: Option<String>,
    /// Copilot CLI's own agent: (file name, text).
    pub copilot_agent: Option<(String, String)>,
    /// Antigravity's rules/AGENTS.md.
    pub antigravity_rules: Option<String>,
    pub prompts: Vec<String>,
    pub retired: Retired,
}

/// What older installs left that the plugin replaces.
#[derive(Debug, Clone, Default)]
pub struct Retired {
    /// Older names of the plugin.
    pub plugins: Vec<String>,
    /// Skills older installs copied into the agents' skill folders.
    pub skills: Vec<String>,
    /// Helper agents older installs wrote beside them.
    pub helpers: Vec<String>,
    /// [`hash`]es of every copy an older install wrote, for copies that
    /// carry no stamp: one that matches is the tool's, untouched.
    pub shipped: Vec<String>,
    /// The file an older install left beside a copy with its [`hash`].
    pub stamp: Option<String>,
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
    /// Installed, but from an older version.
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
    pub skill: String,
    pub path: PathBuf,
    pub outcome: Outcome,
    /// Anything else to know: the agent's own command turned the plugin
    /// on, an older copy was taken out, or what to run to finish.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

#[derive(Debug)]
pub enum Error {
    NoHome,
    NoAgents { home: PathBuf },
    Io { path: PathBuf, source: std::io::Error },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoHome => {
                f.write_str("couldn't find your home folder. Set HOME, or pass --project to install into a repository.")
            }
            Error::NoAgents { home } => write!(
                f,
                "no coding agent found in {}. Pass --for claude, codex, antigravity or copilot.",
                home.display()
            ),
            Error::Io { path, source } => write!(f, "couldn't write {}: {source}", path.display()),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
    move |source| Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// The home folder to install into, and where to look for the agents'
/// own commands.
#[derive(Debug, Clone)]
pub struct Home {
    pub dir: PathBuf,
    /// The only folders to look in for the agents' commands. None looks on
    /// PATH and where their installers put them.
    pub commands: Option<Vec<PathBuf>>,
    /// Where copies that were taken out are saved first.
    pub saved: PathBuf,
}

impl Home {
    /// This user's home folder, from HOME (USERPROFILE on Windows), with
    /// `AGENT_SETUP_PATH` or `KB_AGENT_CLI_PATH`, if set, as the only
    /// place to look for the agents' commands.
    pub fn here(tool: &str) -> Result<Home, Error> {
        let dir = ["HOME", "USERPROFILE"]
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .find(|p| !p.as_os_str().is_empty())
            .ok_or(Error::NoHome)?;
        let commands = std::env::var_os("AGENT_SETUP_PATH")
            .or_else(|| std::env::var_os("KB_AGENT_CLI_PATH"))
            .map(|p| std::env::split_paths(&p).collect());
        let saved = crate::mode_file(tool)
            .and_then(|f| f.parent().map(|p| p.join("replaced")))
            .unwrap_or_else(|| dir.join(".config").join(tool).join("replaced"));
        Ok(Home { dir, commands, saved })
    }
}

/// The agents to install for: the ones named, or every one set up here,
/// by its folder in the home folder or its command.
pub fn chosen(agents: &[Agent], at: &Home) -> Result<Vec<Agent>, Error> {
    let home = &at.dir;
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
        .filter(|a| a.is_here(home) || a.commands().iter().any(|c| find_cli(c, at).is_some()))
        .collect();
    if found.is_empty() {
        return Err(Error::NoAgents {
            home: home.to_path_buf(),
        });
    }
    Ok(found)
}

/// FNV-1a: stable across Rust versions, unlike the std hasher.
pub fn hash(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        h ^= u64::from(byte);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

impl Plugin {
    fn manifest(&self) -> String {
        format!(".{}-manifest", self.tool)
    }

    pub fn root(&self, agent: Agent, home: &Path) -> PathBuf {
        home.join(agent.plugins_dir()).join(&self.name)
    }

    /// `<name>@<name>`: the plugin in its own marketplace.
    fn id(&self) -> String {
        format!("{0}@{0}", self.name)
    }

    /// The files of an agent's plugin, relative to its folder.
    pub fn files(&self, agent: Agent) -> Vec<(PathBuf, String)> {
        let author = json!({ "name": format!("{} contributors", self.display) });
        let pretty = |value: Value| serde_json::to_string_pretty(&value).unwrap_or_default() + "\n";
        let skills: Vec<String> = self.skills.iter().map(|(name, _)| format!("./skills/{name}")).collect();
        let mut files: Vec<(PathBuf, String)> = Vec::new();
        match agent {
            Agent::Claude => {
                files.push((
                    ".claude-plugin/plugin.json".into(),
                    pretty(json!({
                        "name": self.name,
                        "displayName": self.display,
                        "version": self.version,
                        "description": self.description,
                        "author": author,
                        "keywords": self.keywords,
                        "skills": skills,
                    })),
                ));
                files.push((
                    ".claude-plugin/marketplace.json".into(),
                    pretty(json!({
                        "$schema": "https://anthropic.com/claude-code/marketplace.schema.json",
                        "name": self.name,
                        "description": format!("The {} plugin, installed by `{}`.", self.name, self.reinstall),
                        "owner": author,
                        "plugins": [{
                            "name": self.name,
                            "description": self.description,
                            "category": "productivity",
                            "source": "./",
                        }],
                    })),
                ));
                if let Some(hooks) = &self.claude_hooks {
                    files.push(("hooks/hooks.json".into(), hooks.clone()));
                }
                for helper in &self.helpers {
                    files.push((format!("agents/{}.md", helper.name).into(), helper.claude()));
                }
            }
            Agent::Copilot => {
                files.push((
                    "plugin.json".into(),
                    pretty(json!({
                        "$schema": "https://agent-plugins.org/v1.0/schema.json",
                        "name": self.name,
                        "version": self.version,
                        "description": self.description,
                        "author": author,
                        "keywords": self.keywords,
                    })),
                ));
                files.push((
                    ".github/plugin/marketplace.json".into(),
                    pretty(json!({
                        "name": self.name,
                        "owner": author,
                        "plugins": [{
                            "name": self.name,
                            "description": self.description,
                            "version": self.version,
                            "source": "./",
                        }],
                    })),
                ));
                if let Some((file, text)) = &self.copilot_agent {
                    files.push((format!("com.github.copilot/agents/{file}").into(), text.clone()));
                }
                for helper in &self.helpers {
                    files.push((
                        format!("com.github.copilot/agents/{}.agent.md", helper.name).into(),
                        helper.copilot(),
                    ));
                }
            }
            Agent::Codex => {
                files.push((
                    ".codex-plugin/plugin.json".into(),
                    pretty(json!({
                        "name": self.name,
                        "version": self.version,
                        "description": self.description,
                        "author": author,
                        "keywords": self.keywords,
                        "skills": "./skills/",
                    })),
                ));
                files.push((
                    ".agents/plugins/marketplace.json".into(),
                    pretty(json!({
                        "name": self.name,
                        "plugins": [{
                            "name": self.name,
                            "source": { "source": "local", "path": "./" },
                        }],
                    })),
                ));
            }
            Agent::Antigravity => {
                files.push((
                    "plugin.json".into(),
                    pretty(json!({
                        "$schema": "https://antigravity.google/schemas/v1/plugin.json",
                        "name": self.name,
                        "displayName": self.display,
                        "version": self.version,
                        "description": self.description,
                        "author": author,
                        "keywords": self.keywords,
                        "suggestedPrompts": self.prompts,
                    })),
                ));
                if let Some(rules) = &self.antigravity_rules {
                    files.push(("rules/AGENTS.md".into(), rules.clone()));
                }
            }
        }
        for (name, text) in &self.skills {
            files.push((format!("skills/{name}/SKILL.md").into(), text.clone()));
        }
        files
    }
}

// Installing

/// Installs or updates the plugin for each agent: the ones named, or every
/// one set up here.
pub fn install(plugin: &Plugin, at: &Home, agents: &[Agent], dry_run: bool) -> Result<Vec<Step>, Error> {
    let mut steps = Vec::new();
    for agent in chosen(agents, at)? {
        steps.push(install_one(plugin, agent, at, dry_run)?);
    }
    Ok(steps)
}

fn install_one(plugin: &Plugin, agent: Agent, at: &Home, dry_run: bool) -> Result<Step, Error> {
    let root = plugin.root(agent, &at.dir);
    let files = plugin.files(agent);
    let outcome = match compare(&root, &plugin.manifest(), &files) {
        Outcome::NotInstalled => Outcome::Installed,
        Outcome::Outdated => Outcome::Updated,
        other => other,
    };
    let mut notes = Vec::new();
    if !dry_run && outcome != Outcome::UpToDate {
        write_plugin(&root, &plugin.manifest(), &files)?;
    }
    notes.extend(retire(plugin, agent, at, dry_run)?);
    if !dry_run {
        notes.extend(register(plugin, agent, at, &root, outcome != Outcome::UpToDate));
    }
    Ok(Step {
        agents: vec![agent],
        kind: Kind::Plugin,
        skill: plugin.name.clone(),
        path: root,
        outcome,
        notes,
    })
}

/// Root-relative path with only normal parts (no `..`, no absolute start).
pub fn safe_rel(raw: &str) -> Option<PathBuf> {
    let p = PathBuf::from(raw.trim());
    let ok = !p.as_os_str().is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)));
    ok.then_some(p)
}

/// The files written in a plugin folder, as its manifest lists them.
fn owned(root: &Path, manifest: &str) -> Vec<PathBuf> {
    std::fs::read_to_string(root.join(manifest))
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

/// How the plugin folder compares with what would be written.
fn compare(root: &Path, manifest: &str, files: &[(PathBuf, String)]) -> Outcome {
    if !root.join(manifest).is_file() {
        return Outcome::NotInstalled;
    }
    let owned = owned(root, manifest);
    let same = owned.len() == files.len()
        && files.iter().all(|(rel, text)| {
            owned.contains(rel) && std::fs::read_to_string(root.join(rel)).is_ok_and(|now| now == *text)
        });
    if same { Outcome::UpToDate } else { Outcome::Outdated }
}

/// Builds the plugin beside `root`, with any files of the user's carried
/// over, checks it, and swaps it in. On any failure the old one stays.
fn write_plugin(root: &Path, manifest: &str, files: &[(PathBuf, String)]) -> Result<(), Error> {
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
            let ours = owned(root, manifest);
            for rel in files_in(root) {
                if rel != Path::new(manifest) && !ours.contains(&rel) {
                    let to = staging.join(&rel);
                    if let Some(parent) = to.parent() {
                        std::fs::create_dir_all(parent).map_err(io(parent))?;
                    }
                    std::fs::copy(root.join(&rel), &to).map_err(io(&to))?;
                }
            }
        }
        let mut list = String::new();
        for (rel, text) in files {
            let to = staging.join(rel);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(io(parent))?;
            }
            std::fs::write(&to, text).map_err(io(&to))?;
            list.push_str(&rel.to_string_lossy().replace('\\', "/"));
            list.push('\n');
        }
        let path = staging.join(manifest);
        std::fs::write(&path, list).map_err(io(&path))?;
        for (rel, text) in files {
            let path = staging.join(rel);
            if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
                return Err(Error::Io {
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

/// Removes the files a manifest lists, and the folder if nothing else is
/// left. Says whether anything was there, and whether files of yours stay.
fn remove_owned(root: &Path, manifest: &str, dry_run: bool) -> Result<(bool, bool), Error> {
    if !root.join(manifest).is_file() {
        return Ok((false, false));
    }
    if dry_run {
        return Ok((true, false));
    }
    let mut ours = owned(root, manifest);
    ours.push(PathBuf::from(manifest));
    for rel in ours {
        let path = root.join(rel);
        if path.is_file() {
            std::fs::remove_file(&path).map_err(io(&path))?;
        }
    }
    Ok((true, !prune(root)))
}

/// Takes out what older installs left for this agent: plugins under older
/// names, skill copies and helper agents. A copy that isn't one the tool
/// shipped is saved aside first.
fn retire(plugin: &Plugin, agent: Agent, at: &Home, dry_run: bool) -> Result<Vec<String>, Error> {
    let home = &at.dir;
    let mut notes = Vec::new();
    for old in &plugin.retired.plugins {
        let mut gone = false;
        if !dry_run {
            gone = unregister(old, agent, at);
        }
        if let Some(dir) = agent.old_plugin_dir(old) {
            // The old folder's manifest is named for the same tool.
            let (had, kept) = remove_owned(&home.join(&dir), &plugin.manifest(), dry_run)?;
            gone |= had;
            if kept {
                notes.push(format!("Kept the files you added in {}.", home.join(&dir).display()));
            }
        }
        if gone {
            notes.push(format!(
                "Took out the older {old} plugin, which {} replaces.",
                plugin.name
            ));
        }
    }
    let dir = home.join(agent.user_skills());
    let mut removed = 0;
    for name in &plugin.retired.skills {
        let folder = dir.join(name);
        let Ok(text) = std::fs::read_to_string(folder.join("SKILL.md")) else {
            continue;
        };
        if let Some(saved) = take_out(plugin, agent, at, &folder, name, &text, dry_run)? {
            notes.push(format!(
                "Your edited {name} skill in {} was saved to {} before it was taken out.",
                dir.display(),
                saved.display()
            ));
        }
        removed += 1;
    }
    if removed > 0 {
        notes.push(format!(
            "Took out the skill copies an older {} put in {}, so {agent} doesn't see them twice.",
            plugin.tool,
            dir.display()
        ));
    }
    if let Some((agents_dir, end)) = agent.old_helper() {
        for name in &plugin.retired.helpers {
            let file = home.join(agents_dir).join(format!("{name}{end}"));
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            // Ours if it's what this install would write for it now.
            let now = plugin.helpers.iter().find(|h| &h.name == name).map(|h| match agent {
                Agent::Claude => h.claude(),
                _ => h.copilot(),
            });
            let mut saved = None;
            if now.as_deref() != Some(text.as_str()) && !plugin.retired.shipped.contains(&hash(&text)) {
                let to = at.saved.join(agent.id()).join("agents").join(format!("{name}{end}"));
                if !dry_run {
                    std::fs::create_dir_all(to.parent().expect("a file has a folder")).map_err(io(&to))?;
                    std::fs::copy(&file, &to).map_err(io(&to))?;
                }
                saved = Some(to);
            }
            if !dry_run {
                std::fs::remove_file(&file).map_err(io(&file))?;
            }
            notes.push(match saved {
                Some(to) => format!(
                    "Moved the {name} helper agent into the plugin; your edited copy was saved to {}.",
                    to.display()
                ),
                None => format!("Moved the {name} helper agent from {} into the plugin.", file.display()),
            });
        }
    }
    Ok(notes)
}

/// Removes one older skill copy, saving it first unless it's one the tool
/// shipped. Says where it was saved.
fn take_out(
    plugin: &Plugin,
    agent: Agent,
    at: &Home,
    folder: &Path,
    name: &str,
    text: &str,
    dry_run: bool,
) -> Result<Option<PathBuf>, Error> {
    let stamped = plugin
        .retired
        .stamp
        .as_ref()
        .and_then(|s| std::fs::read_to_string(folder.join(s)).ok())
        .is_some_and(|stamp| stamp.trim() == hash(text));
    let shipped = stamped || plugin.retired.shipped.contains(&hash(text));
    let mut saved = None;
    if !shipped {
        let to = at.saved.join(agent.id()).join("skills").join(name);
        if !dry_run {
            copy_dir(folder, &to)?;
        }
        saved = Some(to);
    }
    if !dry_run {
        std::fs::remove_dir_all(folder).map_err(io(folder))?;
    }
    Ok(saved)
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), Error> {
    for rel in files_in(from) {
        let dest = to.join(&rel);
        std::fs::create_dir_all(dest.parent().expect("a file has a folder")).map_err(io(&dest))?;
        std::fs::copy(from.join(&rel), &dest).map_err(io(&dest))?;
    }
    Ok(())
}

/// Turns the plugin on with the agent's own command, where it has one, and
/// says how to finish where that isn't here. `changed`: the files changed,
/// so an agent that keeps its own copy needs it again.
fn register(plugin: &Plugin, agent: Agent, at: &Home, root: &Path, changed: bool) -> Vec<String> {
    let home = &at.dir;
    let shown = root.display();
    let name = &plugin.name;
    let id = plugin.id();
    match agent {
        Agent::Claude => {
            let Some(claude) = find_cli("claude", at) else {
                return vec![format!(
                    "Claude Code's `claude` command isn't on this computer's PATH. To turn the plugin on, run `claude plugin marketplace add {shown}` and then `claude plugin install {id}`."
                )];
            };
            if claude_has(home, &id) {
                return vec!["Claude Code reads the plugin from this folder; new sessions pick up the change.".into()];
            }
            let added = run(&claude, &["plugin", "marketplace", "add"], Some(root), at);
            let installed = added.and_then(|_| run(&claude, &["plugin", "install", &id], None, at));
            match installed {
                Ok(_) => vec![format!("Turned on in Claude Code as {id}. New sessions have it.")],
                Err(e) => vec![format!(
                    "Couldn't turn it on in Claude Code ({e}). Run `claude plugin marketplace add {shown}` and then `claude plugin install {id}`."
                )],
            }
        }
        Agent::Copilot => {
            let Some(copilot) = find_cli("copilot", at) else {
                return vec![format!(
                    "Copilot CLI's `copilot` command isn't on this computer's PATH. Once it is, run `copilot plugin marketplace add {shown}` and then `copilot plugin install {id}`, or `{}` again.",
                    plugin.reinstall
                )];
            };
            if copilot_has(home, name, root) {
                return vec!["Copilot CLI reads the plugin from this folder; new sessions pick up the change.".into()];
            }
            // A marketplace of the same name elsewhere goes first.
            let _ = run(&copilot, &["plugin", "marketplace", "remove", name], None, at);
            let added = run(&copilot, &["plugin", "marketplace", "add"], Some(root), at);
            match added.and_then(|_| run(&copilot, &["plugin", "install", &id], None, at)) {
                Ok(_) => vec![format!(
                    "Installed in Copilot CLI as {id}. It reads the plugin from this folder, so new sessions have it."
                )],
                Err(e) => vec![format!(
                    "Couldn't install it in Copilot CLI ({e}). Run `copilot plugin marketplace add {shown}` and then `copilot plugin install {id}`."
                )],
            }
        }
        Agent::Codex => {
            let Some(codex) = find_cli("codex", at) else {
                return vec![format!(
                    "Codex's `codex` command isn't on this computer's PATH. Once it is, run `codex plugin marketplace add {shown}` and then `codex plugin add {id}`, or `{}` again.",
                    plugin.reinstall
                )];
            };
            let has = codex_has(home, &id);
            if has && !changed {
                return vec!["Codex has this version.".into()];
            }
            let mut ok = Ok(String::new());
            if !codex_knows(home, name, root) {
                let _ = run(&codex, &["plugin", "marketplace", "remove", name], None, at);
                ok = run(&codex, &["plugin", "marketplace", "add"], Some(root), at);
            }
            // Codex keeps a copy of each version, so a change is added again.
            match ok.and_then(|_| run(&codex, &["plugin", "add", &id], None, at)) {
                Ok(_) if has => vec![format!("Updated in Codex as {id}. New sessions have it.")],
                Ok(_) => vec![format!("Installed in Codex as {id}. New sessions have it.")],
                Err(e) => vec![format!(
                    "Couldn't install it in Codex ({e}). Run `codex plugin marketplace add {shown}` and then `codex plugin add {id}`."
                )],
            }
        }
        Agent::Antigravity => Vec::new(),
    }
}

/// Turns a plugin of this name off with the agent's own command. Says
/// whether the agent had it.
fn unregister(name: &str, agent: Agent, at: &Home) -> bool {
    let home = &at.dir;
    let id = format!("{name}@{name}");
    match agent {
        Agent::Claude => {
            let Some(claude) = find_cli("claude", at) else {
                return false;
            };
            if !claude_has(home, &id) {
                return false;
            }
            let _ = run(&claude, &["plugin", "uninstall", &id], None, at);
            let _ = run(&claude, &["plugin", "marketplace", "remove", name], None, at);
            true
        }
        Agent::Copilot => {
            let Some(copilot) = find_cli("copilot", at) else {
                return false;
            };
            let mut had = false;
            if copilot_direct(home, name) {
                had |= run(&copilot, &["plugin", "uninstall", name], None, at).is_ok();
            }
            if copilot_enabled(home, &id) {
                had |= run(&copilot, &["plugin", "uninstall", &id], None, at).is_ok();
            }
            if copilot_marketplace(home, name).is_some() {
                had |= run(&copilot, &["plugin", "marketplace", "remove", name], None, at).is_ok();
            }
            had
        }
        Agent::Codex => {
            let Some(codex) = find_cli("codex", at) else {
                return false;
            };
            let mut had = false;
            if codex_has(home, &id) {
                had |= run(&codex, &["plugin", "remove", &id], None, at).is_ok();
            }
            if codex_marketplace(home, name).is_some() {
                had |= run(&codex, &["plugin", "marketplace", "remove", name], None, at).is_ok();
            }
            had
        }
        Agent::Antigravity => false,
    }
}

/// Reads a JSON file that may have `//` comment lines, as Copilot's do.
fn json_file(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    let plain: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    serde_json::from_str(&plain).ok()
}

/// Whether Claude Code lists the plugin among its installed ones.
fn claude_has(home: &Path, id: &str) -> bool {
    json_file(&home.join(".claude/plugins/installed_plugins.json")).is_some_and(|v| v["plugins"].get(id).is_some())
}

/// The folder Copilot CLI has for a local marketplace of this name.
fn copilot_marketplace(home: &Path, name: &str) -> Option<PathBuf> {
    let settings = json_file(&home.join(".copilot/settings.json"))?;
    let path = settings["extraKnownMarketplaces"][name]["source"]["path"].as_str()?;
    Some(PathBuf::from(path))
}

fn copilot_enabled(home: &Path, id: &str) -> bool {
    json_file(&home.join(".copilot/settings.json")).is_some_and(|v| v["enabledPlugins"][id] == true)
}

/// Whether Copilot CLI reads the plugin from this folder.
fn copilot_has(home: &Path, name: &str, root: &Path) -> bool {
    copilot_marketplace(home, name).is_some_and(|p| same_dir(&p, root))
        && copilot_enabled(home, &format!("{name}@{name}"))
}

/// Whether Copilot CLI has a copy of a plugin installed straight from a
/// folder, as older installs did.
fn copilot_direct(home: &Path, name: &str) -> bool {
    let listed = json_file(&home.join(".copilot/config.json")).is_some_and(|v| {
        v["installedPlugins"].as_array().is_some_and(|list| {
            list.iter()
                .any(|p| p["name"] == name && p["marketplace"].as_str().unwrap_or("").is_empty())
        })
    });
    let copied = std::fs::read_dir(home.join(".copilot/installed-plugins/_direct"))
        .map(|entries| {
            entries
                .flatten()
                .any(|e| e.file_name().to_string_lossy().rsplit_once('-').map(|(n, _)| n) == Some(name))
        })
        .unwrap_or(false);
    listed || copied
}

fn codex_config(home: &Path) -> String {
    let dir = std::env::var_os("CODEX_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    std::fs::read_to_string(dir.join("config.toml")).unwrap_or_default()
}

/// The folder Codex has for a local marketplace of this name.
fn codex_marketplace(home: &Path, name: &str) -> Option<PathBuf> {
    let config = codex_config(home);
    let start = config
        .find(&format!("[marketplaces.{name}]"))
        .or_else(|| config.find(&format!("[marketplaces.\"{name}\"]")))?;
    let section = &config[start..];
    let body = section[1..].split("\n[").next().unwrap_or("");
    body.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "source").then(|| PathBuf::from(value.trim().trim_matches('"')))
    })
}

fn codex_knows(home: &Path, name: &str, root: &Path) -> bool {
    codex_marketplace(home, name).is_some_and(|p| same_dir(&p, root))
}

/// Whether Codex has the plugin installed.
fn codex_has(home: &Path, id: &str) -> bool {
    codex_config(home).contains(&format!("[plugins.\"{id}\"]"))
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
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

/// Removes the plugin (and the agent's registration of it), plugins under
/// older names and older copies. Files you added stay.
pub fn uninstall(plugin: &Plugin, at: &Home, agents: &[Agent], dry_run: bool) -> Result<Vec<Step>, Error> {
    let agents = if agents.is_empty() {
        Agent::ALL.to_vec()
    } else {
        agents.to_vec()
    };
    let home = &at.dir;
    let mut steps = Vec::new();
    for agent in agents {
        let root = plugin.root(agent, home);
        let mut notes = Vec::new();
        let mut removed = false;
        if !dry_run && unregister(&plugin.name, agent, at) {
            notes.push(format!("Turned off in {agent}."));
            removed = true;
        }
        let (had, kept) = remove_owned(&root, &plugin.manifest(), dry_run)?;
        removed |= had;
        if kept {
            notes.push(format!("Kept the files you added in {}.", root.display()));
        }
        let old = retire(plugin, agent, at, dry_run)?;
        removed |= !old.is_empty();
        notes.extend(old);
        steps.push(Step {
            agents: vec![agent],
            kind: Kind::Plugin,
            skill: plugin.name.clone(),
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

// Status

/// Where the plugin is installed under a home folder, for every agent.
pub fn status(plugin: &Plugin, home: &Path) -> Vec<Step> {
    let mut steps = Vec::new();
    for agent in Agent::ALL {
        let root = plugin.root(agent, home);
        let id = plugin.id();
        let mut notes = Vec::new();
        let outcome = compare(&root, &plugin.manifest(), &plugin.files(agent));
        let on = match agent {
            Agent::Claude => claude_has(home, &id),
            Agent::Copilot => copilot_has(home, &plugin.name, &root),
            Agent::Codex => codex_has(home, &id),
            Agent::Antigravity => true,
        };
        if outcome != Outcome::NotInstalled && !on {
            notes.push(format!(
                "Not turned on in {agent} yet. `{} --for {}` turns it on.",
                plugin.reinstall,
                agent.id()
            ));
        }
        let leftovers: Vec<&String> = plugin
            .retired
            .skills
            .iter()
            .filter(|s| home.join(agent.user_skills()).join(s).join("SKILL.md").is_file())
            .collect();
        if !leftovers.is_empty() {
            notes.push(format!(
                "Older copies of {} are still in {}; `{}` takes them out.",
                leftovers.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
                home.join(agent.user_skills()).display(),
                plugin.reinstall
            ));
        }
        steps.push(Step {
            agents: vec![agent],
            kind: Kind::Plugin,
            skill: plugin.name.clone(),
            path: root,
            outcome,
            notes,
        });
    }
    steps
}

// A repository's skill folders

/// The skill folders to write, one per distinct folder, with the agents
/// that read each (Codex and Antigravity share `.agents/skills` in a repo).
pub fn skill_dirs(agents: &[Agent], base: &Path) -> Vec<(PathBuf, Vec<Agent>)> {
    let mut out: Vec<(PathBuf, Vec<Agent>)> = Vec::new();
    for &agent in agents {
        let path = base.join(agent.project_skills());
        match out.iter_mut().find(|(d, _)| *d == path) {
            Some((_, list)) => list.push(agent),
            None => out.push((path, vec![agent])),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin() -> Plugin {
        Plugin {
            name: "demo".into(),
            display: "Demo".into(),
            description: "d".into(),
            keywords: vec![],
            version: "1.0.0".into(),
            tool: "dm".into(),
            reinstall: "dm install".into(),
            skills: vec![("dm".into(), "---\nname: dm\ndescription: x\n---\n".into())],
            helpers: vec![],
            claude_hooks: None,
            copilot_agent: None,
            antigravity_rules: None,
            prompts: vec![],
            retired: Retired::default(),
        }
    }

    #[test]
    fn every_agent_gets_its_manifests_and_the_skills() {
        let p = plugin();
        for agent in Agent::ALL {
            let files = p.files(agent);
            for (rel, text) in &files {
                if rel.extension().is_some_and(|e| e == "json") {
                    let value: Value = serde_json::from_str(text).unwrap();
                    assert_eq!(value["name"], "demo", "{agent} {rel:?}");
                }
            }
            assert!(
                files.iter().any(|(r, _)| r == Path::new("skills/dm/SKILL.md")),
                "{agent}"
            );
        }
    }

    #[test]
    fn codex_marketplaces_read_from_its_config() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".codex")).unwrap();
        std::fs::write(
            dir.path().join(".codex/config.toml"),
            "[marketplaces.demo]\nsource_type = \"local\"\nsource = \"/x/demo\"\n\n[plugins.\"demo@demo\"]\nenabled = true\n",
        )
        .unwrap();
        // CODEX_HOME would win; tests run without it.
        if std::env::var_os("CODEX_HOME").is_none() {
            assert_eq!(codex_marketplace(dir.path(), "demo"), Some(PathBuf::from("/x/demo")));
            assert!(codex_has(dir.path(), "demo@demo"));
            assert!(!codex_has(dir.path(), "other@other"));
        }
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
