//! Sets kb and rb up in the coding agents on this computer: their MCP
//! servers and their skills, for Claude Code, Codex, Copilot (the CLI and
//! VS Code's chat) and Antigravity.
//!
//! An agent gets a tool one of two ways, or both: as an MCP server, or as
//! skills that teach it the tool's CLI. [`Mode`] picks which, and setting
//! one up takes the other out, so an agent never has both by accident.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub mod plugin;

/// How agents use the tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Skills that teach the agent the CLI, and no MCP server.
    Skills,
    /// The MCP server, and no skills.
    Mcp,
    /// Both.
    Both,
}

impl Mode {
    pub fn skills(self) -> bool {
        matches!(self, Mode::Skills | Mode::Both)
    }

    pub fn mcp(self) -> bool {
        matches!(self, Mode::Mcp | Mode::Both)
    }

    pub fn id(self) -> &'static str {
        match self {
            Mode::Skills => "skills",
            Mode::Mcp => "mcp",
            Mode::Both => "both",
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl FromStr for Mode {
    type Err = String;

    fn from_str(s: &str) -> Result<Mode, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "skills" | "skill" | "cli" => Ok(Mode::Skills),
            "mcp" => Ok(Mode::Mcp),
            "both" => Ok(Mode::Both),
            other => Err(format!("{other:?} isn't a mode: skills, mcp or both")),
        }
    }
}

/// Where a tool keeps the mode it was last set up with, so a later install
/// keeps it.
pub fn mode_file(tool: &str) -> Option<PathBuf> {
    let config = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => home()?.join(".config"),
    };
    Some(config.join(tool).join("agent-mode"))
}

/// The mode the tool was last set up with, if any.
pub fn remembered(tool: &str) -> Option<Mode> {
    std::fs::read_to_string(mode_file(tool)?).ok()?.parse().ok()
}

pub fn remember(tool: &str, mode: Mode) {
    if let Some(file) = mode_file(tool) {
        let _ = std::fs::create_dir_all(file.parent().expect("a file has a folder"));
        let _ = std::fs::write(file, format!("{mode}\n"));
    }
}

/// An agent that can take an MCP server or skills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
    /// GitHub Copilot's CLI.
    Copilot,
    /// GitHub Copilot's chat in VS Code.
    Vscode,
    Antigravity,
}

impl fmt::Display for Agent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Copilot => "Copilot CLI",
            Agent::Vscode => "Copilot in VS Code",
            Agent::Antigravity => "Antigravity",
        })
    }
}

/// What one step did.
#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub agent: Agent,
    pub outcome: Outcome,
    pub what: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Done,
    /// Nothing to do, or a note on doing it by hand.
    Skipped,
    Failed,
}

fn step(agent: Agent, outcome: Outcome, what: impl Into<String>) -> Step {
    Step {
        agent,
        outcome,
        what: what.into(),
    }
}

/// An MCP server on stdin and stdout.
#[derive(Debug, Clone)]
pub struct Server {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
}

impl Server {
    /// The tool's server, `<name> <args>`: the name on PATH, which outlives
    /// an upgrade, or this program's own path when it isn't on PATH.
    pub fn of(name: &str, args: &[&str]) -> Server {
        let command = if found(name) {
            name.to_string()
        } else {
            std::env::current_exe().map_or(name.into(), |p| p.to_string_lossy().to_string())
        };
        Server {
            name: name.to_string(),
            command,
            args: args.iter().map(|a| a.to_string()).collect(),
        }
    }

    fn shown(&self) -> String {
        std::iter::once(self.command.as_str())
            .chain(self.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The `mcpServers` entry most agents take.
    pub fn json(&self) -> String {
        json!({ "mcpServers": { &self.name: { "command": self.command, "args": self.args } } }).to_string()
    }
}

/// Adds the server to every agent on this computer, replacing an older
/// entry of the same name.
pub fn add_mcp(server: &Server) -> Vec<Step> {
    let name = server.name.as_str();
    let mut steps = Vec::new();
    let mut tail: Vec<&str> = vec!["--", &server.command];
    tail.extend(server.args.iter().map(String::as_str));
    if found("claude") {
        let _ = quiet("claude", &["mcp", "remove", "--scope", "user", name]);
        let mut args = vec!["mcp", "add", "--scope", "user", name];
        args.extend(&tail);
        let ok = quiet("claude", &args);
        steps.push(if ok {
            step(
                Agent::Claude,
                Outcome::Done,
                format!("Added {name}'s MCP server to Claude Code, for every project."),
            )
        } else {
            step(
                Agent::Claude,
                Outcome::Failed,
                format!(
                    "Claude Code didn't take it. Run: claude mcp add --scope user {name} -- {}",
                    server.shown()
                ),
            )
        });
    }
    if found("codex") {
        let _ = quiet("codex", &["mcp", "remove", name]);
        let mut args = vec!["mcp", "add", name];
        args.extend(&tail);
        let ok = quiet("codex", &args);
        steps.push(if ok {
            step(
                Agent::Codex,
                Outcome::Done,
                format!("Added {name}'s MCP server to Codex."),
            )
        } else {
            step(
                Agent::Codex,
                Outcome::Failed,
                format!("Codex didn't take it. Run: codex mcp add {name} -- {}", server.shown()),
            )
        });
    }
    if let Some(file) = copilot_file() {
        let entry = json!({ "type": "local", "command": server.command, "args": server.args, "tools": ["*"] });
        steps.push(match set_entry(&file, "mcpServers", name, Some(entry)) {
            Ok(_) => step(
                Agent::Copilot,
                Outcome::Done,
                format!("Added {name}'s MCP server to Copilot CLI, in {}.", file.display()),
            ),
            Err(e) => step(Agent::Copilot, Outcome::Failed, e),
        });
    }
    for (code, file) in vscode_files() {
        let entry = json!({ "type": "stdio", "command": server.command, "args": server.args });
        let done = set_entry(&file, "servers", name, Some(entry)).or_else(|e| {
            // A settings file with comments: VS Code itself can add it.
            let add = json!({ "name": name, "type": "stdio", "command": server.command, "args": server.args });
            if found(code) && quiet(code, &["--add-mcp", &add.to_string()]) {
                Ok(true)
            } else {
                Err(e)
            }
        });
        steps.push(match done {
            Ok(_) => step(
                Agent::Vscode,
                Outcome::Done,
                format!(
                    "Added {name}'s MCP server to Copilot in VS Code, in {}. Its chat lists it under Tools.",
                    file.display()
                ),
            ),
            Err(e) => step(Agent::Vscode, Outcome::Failed, e),
        });
    }
    if let Some(file) = antigravity_file() {
        let entry = json!({ "command": server.command, "args": server.args });
        steps.push(match set_entry(&file, "mcpServers", name, Some(entry)) {
            Ok(_) => step(
                Agent::Antigravity,
                Outcome::Done,
                format!("Added {name}'s MCP server to Antigravity, in {}.", file.display()),
            ),
            Err(e) => step(Agent::Antigravity, Outcome::Failed, e),
        });
    }
    steps
}

/// Takes the server out of every agent that has it.
pub fn remove_mcp(name: &str) -> Vec<Step> {
    let mut steps = Vec::new();
    let removed = |agent: Agent, ok: bool| {
        if ok {
            step(
                agent,
                Outcome::Done,
                format!("Took {name}'s MCP server out of {agent}."),
            )
        } else {
            step(
                agent,
                Outcome::Skipped,
                format!("{agent} didn't have {name}'s MCP server."),
            )
        }
    };
    if found("claude") {
        steps.push(removed(
            Agent::Claude,
            quiet("claude", &["mcp", "remove", "--scope", "user", name]),
        ));
    }
    if found("codex") {
        steps.push(removed(Agent::Codex, quiet("codex", &["mcp", "remove", name])));
    }
    let files = copilot_file()
        .map(|f| (Agent::Copilot, f, "mcpServers"))
        .into_iter()
        .chain(vscode_files().into_iter().map(|(_, f)| (Agent::Vscode, f, "servers")))
        .chain(antigravity_file().map(|f| (Agent::Antigravity, f, "mcpServers")));
    for (agent, file, key) in files {
        if !file.exists() {
            continue;
        }
        steps.push(match set_entry(&file, key, name, None) {
            Ok(had) => removed(agent, had),
            Err(e) => step(agent, Outcome::Failed, e),
        });
    }
    steps
}

/// Puts the skill in every agent's own skills folder, as
/// `<folder>/<name>/SKILL.md`.
pub fn add_skill(name: &str, text: &str) -> Vec<Step> {
    skill_dirs()
        .into_iter()
        .map(|(agent, dir)| {
            let file = dir.join(name).join("SKILL.md");
            let written = std::fs::create_dir_all(file.parent().expect("a file has a folder"))
                .and_then(|()| std::fs::write(&file, text));
            match written {
                Ok(()) => step(
                    agent,
                    Outcome::Done,
                    format!("Added the {name} skill to {agent}, in {}.", file.display()),
                ),
                Err(e) => step(
                    agent,
                    Outcome::Failed,
                    format!("Couldn't write {}: {e}", file.display()),
                ),
            }
        })
        .collect()
}

/// Takes the skill out of every agent's skills folder.
pub fn remove_skill(name: &str) -> Vec<Step> {
    remove_skill_unless(name, None)
}

/// Takes the skill out of every agent's skills folder, except where its
/// folder holds `keep`: a file another tool that shares the skill leaves
/// there, so uninstalling one tool doesn't take the skill from the other.
pub fn remove_skill_unless(name: &str, keep: Option<&str>) -> Vec<Step> {
    skill_dirs()
        .into_iter()
        .filter_map(|(agent, dir)| {
            let folder = dir.join(name);
            let kept = keep.is_some_and(|keep| folder.join(keep).exists());
            (folder.join("SKILL.md").exists() && !kept).then(|| match std::fs::remove_dir_all(&folder) {
                Ok(()) => step(agent, Outcome::Done, format!("Took the {name} skill out of {agent}.")),
                Err(e) => step(
                    agent,
                    Outcome::Failed,
                    format!("Couldn't remove {}: {e}", folder.display()),
                ),
            })
        })
        .collect()
}

/// A helper agent the main agent hands work to, written in each agent's
/// own format: Claude Code's `~/.claude/agents/<name>.md`, Codex's
/// `~/.codex/agents/<name>.toml` and Copilot CLI's
/// `~/.copilot/agents/<name>.agent.md`.
#[derive(Debug, Clone)]
pub struct Subagent {
    pub name: String,
    /// When the main agent should hand it work.
    pub description: String,
    /// What it's told, in Markdown.
    pub instructions: String,
    /// The model for every agent, when the person named one.
    pub model: Option<String>,
    /// Claude Code's model when none was named, such as haiku.
    pub claude_model: Option<String>,
    /// Codex's reasoning effort, such as low.
    pub codex_effort: Option<String>,
}

impl Subagent {
    pub(crate) fn claude(&self) -> String {
        let mut out = format!("---\nname: {}\ndescription: {}\n", self.name, yaml(&self.description));
        if let Some(model) = self.model.as_ref().or(self.claude_model.as_ref()) {
            out.push_str(&format!("model: {}\n", yaml(model)));
        }
        out.push_str("---\n\n");
        out.push_str(self.instructions.trim());
        out.push('\n');
        out
    }

    pub(crate) fn codex(&self) -> String {
        let mut out = format!(
            "name = {}\ndescription = {}\n",
            toml_string(&self.name),
            toml_string(&self.description)
        );
        if let Some(model) = &self.model {
            out.push_str(&format!("model = {}\n", toml_string(model)));
        }
        if let Some(effort) = &self.codex_effort {
            out.push_str(&format!("model_reasoning_effort = {}\n", toml_string(effort)));
        }
        out.push_str(&format!(
            "developer_instructions = {}\n",
            toml_string(self.instructions.trim())
        ));
        out
    }

    pub(crate) fn copilot(&self) -> String {
        let mut out = format!("---\nname: {}\ndescription: {}\n", self.name, yaml(&self.description));
        if let Some(model) = &self.model {
            out.push_str(&format!("model: {}\n", yaml(model)));
        }
        out.push_str("---\n\n");
        out.push_str(self.instructions.trim());
        out.push('\n');
        out
    }
}

/// A YAML scalar, quoted so any text reads back as itself.
fn yaml(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

/// A TOML basic string: JSON's escapes are TOML's.
fn toml_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

/// Each agent here that takes helper agents, the file its definition goes
/// in and what's written there.
fn subagent_files(agent: &Subagent) -> Vec<(Agent, PathBuf, String)> {
    let Some(home) = home() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if found("claude") || home.join(".claude").is_dir() {
        out.push((
            Agent::Claude,
            home.join(".claude/agents").join(format!("{}.md", agent.name)),
            agent.claude(),
        ));
    }
    if found("codex") || home.join(".codex").is_dir() {
        out.push((
            Agent::Codex,
            home.join(".codex/agents").join(format!("{}.toml", agent.name)),
            agent.codex(),
        ));
    }
    if found("copilot") || home.join(".copilot").is_dir() {
        out.push((
            Agent::Copilot,
            home.join(".copilot/agents").join(format!("{}.agent.md", agent.name)),
            agent.copilot(),
        ));
    }
    out
}

/// Writes the helper agent for every agent here that takes them.
pub fn add_subagent(agent: &Subagent) -> Vec<Step> {
    add_subagent_to(agent, &[Agent::Claude, Agent::Codex, Agent::Copilot])
}

/// Writes the helper agent for those of these agents that are here.
pub fn add_subagent_to(agent: &Subagent, only: &[Agent]) -> Vec<Step> {
    subagent_files(agent)
        .into_iter()
        .filter(|(who, _, _)| only.contains(who))
        .map(|(who, file, text)| {
            let written = std::fs::create_dir_all(file.parent().expect("a file has a folder"))
                .and_then(|()| std::fs::write(&file, text));
            match written {
                Ok(()) => step(
                    who,
                    Outcome::Done,
                    format!("Added the {} helper agent to {who}, in {}.", agent.name, file.display()),
                ),
                Err(e) => step(who, Outcome::Failed, format!("Couldn't write {}: {e}", file.display())),
            }
        })
        .collect()
}

/// Takes the helper agent out of every agent that has it.
pub fn remove_subagent(name: &str) -> Vec<Step> {
    remove_subagent_from(name, &[Agent::Claude, Agent::Codex, Agent::Copilot])
}

/// Takes the helper agent out of those of these agents that have it.
pub fn remove_subagent_from(name: &str, only: &[Agent]) -> Vec<Step> {
    let probe = Subagent {
        name: name.to_string(),
        description: String::new(),
        instructions: String::new(),
        model: None,
        claude_model: None,
        codex_effort: None,
    };
    subagent_files(&probe)
        .into_iter()
        .filter(|(who, file, _)| only.contains(who) && file.exists())
        .map(|(who, file, _)| match std::fs::remove_file(&file) {
            Ok(()) => step(
                who,
                Outcome::Done,
                format!("Took the {name} helper agent out of {who}."),
            ),
            Err(e) => step(who, Outcome::Failed, format!("Couldn't remove {}: {e}", file.display())),
        })
        .collect()
}

/// Each agent here and the folder it reads personal skills from.
fn skill_dirs() -> Vec<(Agent, PathBuf)> {
    let Some(home) = home() else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    if found("claude") || home.join(".claude").is_dir() {
        dirs.push((Agent::Claude, home.join(".claude/skills")));
    }
    if found("codex") || home.join(".codex").is_dir() {
        dirs.push((Agent::Codex, home.join(".agents/skills")));
    }
    if found("copilot") || home.join(".copilot").is_dir() {
        dirs.push((Agent::Copilot, home.join(".copilot/skills")));
    }
    if antigravity_here(&home) {
        dirs.push((Agent::Antigravity, home.join(".gemini/config/skills")));
    }
    dirs
}

/// Copilot CLI's MCP settings, when Copilot CLI is here.
fn copilot_file() -> Option<PathBuf> {
    let home = home()?;
    (found("copilot") || home.join(".copilot").is_dir()).then(|| home.join(".copilot/mcp-config.json"))
}

/// Antigravity's MCP settings, which its editor and its CLI share.
fn antigravity_file() -> Option<PathBuf> {
    let home = home()?;
    antigravity_here(&home).then(|| home.join(".gemini/config/mcp_config.json"))
}

fn antigravity_here(home: &Path) -> bool {
    found("agy")
        || found("antigravity")
        || home.join(".gemini/antigravity").is_dir()
        || home.join(".gemini/config").is_dir()
}

/// VS Code's user MCP settings, for each VS Code here: its command and its
/// `mcp.json`.
fn vscode_files() -> Vec<(&'static str, PathBuf)> {
    let Some(base) = vscode_config() else {
        return Vec::new();
    };
    [("code", "Code"), ("code-insiders", "Code - Insiders")]
        .into_iter()
        .filter_map(|(command, folder)| {
            let user = base.join(folder).join("User");
            (user.is_dir() || found(command)).then(|| (command, user.join("mcp.json")))
        })
        .collect()
}

fn vscode_config() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("AGENT_SETUP_VSCODE_CONFIG") {
        return Some(PathBuf::from(dir));
    }
    if cfg!(target_os = "macos") {
        return Some(home()?.join("Library/Application Support"));
    }
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(PathBuf::from);
    }
    match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
        _ => Some(home()?.join(".config")),
    }
}

/// Sets `file[key][name]` to the entry, or takes it out with `None`,
/// keeping the rest of the file. Says whether there was an entry before.
/// A file that isn't plain JSON is left alone.
fn set_entry(file: &Path, key: &str, name: &str, entry: Option<Value>) -> Result<bool, String> {
    let mut root = match std::fs::read_to_string(file) {
        Ok(text) if text.trim().is_empty() => Value::Object(Map::new()),
        Ok(text) => serde_json::from_str::<Value>(&text).map_err(|_| {
            format!(
                "{} isn't plain JSON (comments?), so it was left alone. Add {name} to its \"{key}\" by hand.",
                file.display()
            )
        })?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Object(Map::new()),
        Err(e) => return Err(format!("Couldn't read {}: {e}", file.display())),
    };
    let Some(object) = root.as_object_mut() else {
        return Err(format!("{} isn't a JSON object, so it was left alone.", file.display()));
    };
    let servers = object.entry(key).or_insert_with(|| Value::Object(Map::new()));
    let Some(servers) = servers.as_object_mut() else {
        return Err(format!(
            "\"{key}\" in {} isn't an object, so it was left alone.",
            file.display()
        ));
    };
    let had = match entry {
        Some(entry) => servers.insert(name.to_string(), entry).is_some(),
        None => servers.remove(name).is_some(),
    };
    std::fs::create_dir_all(file.parent().expect("a file has a folder"))
        .and_then(|()| std::fs::write(file, serde_json::to_string_pretty(&root).unwrap_or_default() + "\n"))
        .map_err(|e| format!("Couldn't write {}: {e}", file.display()))?;
    Ok(had)
}

pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// Where a command is: on `AGENT_SETUP_PATH` when that's set (for
/// tests, as kb's `KB_AGENT_CLI_PATH` is), or else on PATH.
pub fn which(command: &str) -> Option<PathBuf> {
    let path = std::env::var_os("AGENT_SETUP_PATH")
        .or_else(|| std::env::var_os("KB_AGENT_CLI_PATH"))
        .or_else(|| std::env::var_os("PATH"))?;
    std::env::split_paths(&path).find_map(|dir| {
        let file = dir.join(command);
        if file.is_file() {
            return Some(file);
        }
        cfg!(windows)
            .then(|| {
                ["exe", "cmd", "bat"]
                    .iter()
                    .map(|ext| file.with_extension(ext))
                    .find(|f| f.is_file())
            })
            .flatten()
    })
}

/// Whether a command is there.
pub fn found(command: &str) -> bool {
    which(command).is_some()
}

fn quiet(command: &str, args: &[&str]) -> bool {
    let Some(program) = which(command) else {
        return false;
    };
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_goes_in_beside_the_rest_and_comes_out_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a/mcp.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"servers":{"other":{"command":"x"}},"inputs":[]}"#).unwrap();
        assert_eq!(
            set_entry(&file, "servers", "rb", Some(json!({"command": "rb"}))),
            Ok(false)
        );
        let back: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(back["servers"]["rb"]["command"], "rb");
        assert_eq!(back["servers"]["other"]["command"], "x");
        assert_eq!(back["inputs"], json!([]));
        assert_eq!(set_entry(&file, "servers", "rb", None), Ok(true));
        assert_eq!(set_entry(&file, "servers", "rb", None), Ok(false));

        // Comments: left as they are.
        std::fs::write(&file, "// mine\n{}").unwrap();
        assert!(set_entry(&file, "servers", "rb", Some(json!({}))).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "// mine\n{}");
    }

    #[test]
    fn modes_read_as_people_write_them() {
        assert_eq!("skills".parse(), Ok(Mode::Skills));
        assert_eq!("CLI".parse(), Ok(Mode::Skills));
        assert_eq!("mcp".parse(), Ok(Mode::Mcp));
        assert!("both".parse::<Mode>().is_ok_and(|m| m.skills() && m.mcp()));
        assert!("nope".parse::<Mode>().is_err());
    }
}
