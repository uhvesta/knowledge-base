//! `kb mcp`: the vault as a Model Context Protocol server on stdin and
//! stdout, so an agent can read the tree and change it with tools.
//!
//! Agents don't ask before they edit. Every change is its own commit under
//! `agent:<name>`, so the person sees it in History and can undo it there.

use std::io::{BufRead, Write};

use kb_core::ops::{self, Op};
use kb_core::{Error, Filter, NewNote, Place, Status, TreeNode, Vault};
use serde_json::{Value, json};

use crate::cli::Cli;
use crate::run::{CliError, actor};

/// The newest protocol version this server speaks.
const PROTOCOL: &str = "2025-06-18";
/// Versions a client may ask for, oldest first.
const PROTOCOLS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];

const INSTRUCTIONS: &str = "Knowledge Base is a tree of markdown notes. Each note is an item with a status (todo, active, shelved, blocked, done, archived), tags, an optional due date, a to-do list, attachments and a parent. Start with `tree` to see where things stand, `read` a note before you change it, and `expand` a compacted pill when you need the text behind it. Your changes are saved at once, each as its own commit under your name, and the person can undo any of them from History, so there's no need to ask before an edit.";

/// Runs the server until stdin closes.
pub(crate) fn command(cli: &Cli) -> Result<(), CliError> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    let mut server = Server::new(cli.clone());
    for line in stdin.lock().lines() {
        let line = line.map_err(CliError::Stdin)?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(answer) = server.handle(&line) {
            let text = serde_json::to_string(&answer).unwrap_or_default();
            if writeln!(stdout, "{text}").and_then(|()| stdout.flush()).is_err() {
                break;
            }
        }
    }
    Ok(())
}

pub(crate) struct Server {
    cli: Cli,
    /// The client's name from `initialize`, used as the agent's name when
    /// neither `--agent` nor `KB_AGENT` gives one.
    client: Option<String>,
    vault: Option<Vault>,
}

impl Server {
    pub(crate) fn new(cli: Cli) -> Server {
        Server {
            cli,
            client: None,
            vault: None,
        }
    }

    /// Answers one JSON-RPC message, or nothing for a notification.
    pub(crate) fn handle(&mut self, line: &str) -> Option<Value> {
        let message: Value = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(err) => return Some(failure(Value::Null, -32700, &format!("That isn't JSON: {err}"))),
        };
        if let Value::Array(batch) = message {
            let answers: Vec<Value> = batch.into_iter().filter_map(|m| self.one(m)).collect();
            return (!answers.is_empty()).then_some(Value::Array(answers));
        }
        self.one(message)
    }

    fn one(&mut self, message: Value) -> Option<Value> {
        let id = message.get("id").cloned();
        let method = message.get("method").and_then(Value::as_str).unwrap_or_default();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        // A response to something we never asked, or a notification.
        let id = id?;
        let answer = match method {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": self.listed() })),
            "tools/call" => Ok(self.call(&params)),
            "resources/list" => Ok(json!({ "resources": [] })),
            "prompts/list" => Ok(json!({ "prompts": [] })),
            "" => Err((-32600, "The message has no method.".to_string())),
            other => Err((-32601, format!("kb mcp doesn't know the method {other}."))),
        };
        Some(match answer {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => failure(id, code, &message),
        })
    }

    fn initialize(&mut self, params: &Value) -> Value {
        self.client = params
            .pointer("/clientInfo/name")
            .and_then(Value::as_str)
            .map(agent_name)
            .filter(|n| !n.is_empty());
        let asked = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or(PROTOCOL);
        let version = if PROTOCOLS.contains(&asked) { asked } else { PROTOCOL };
        let mut instructions = INSTRUCTIONS.to_string();
        let on = self.memory(&json!({})).map(|k| k.settings).unwrap_or_default();
        if on.memory {
            instructions.push_str(crate::memory::INSTRUCTIONS);
        }
        if on.history {
            instructions.push_str(crate::history::INSTRUCTIONS);
        }
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "kb", "title": "Knowledge Base", "version": env!("CARGO_PKG_VERSION") },
            "instructions": instructions,
        })
    }

    /// The vault that memory is kept in for the folder a tool names, or the
    /// one kb mcp was started in. Only one in a folder here: a server's has
    /// `kb recall` and `kb history`.
    fn memory(&self, args: &Value) -> Option<crate::memory::Kept> {
        let folder = crate::memory::tool_folder(args).ok()?;
        crate::memory::kept(&self.cli, &folder).filter(|k| k.location.root().is_some())
    }

    /// The tools there are now: those for memory only while it's on.
    fn listed(&self) -> Value {
        let on = self.memory(&json!({})).map(|k| k.settings).unwrap_or_default();
        let mut tools = tools();
        if let Value::Array(tools) = &mut tools {
            if on.memory {
                tools.extend(crate::memory::tools());
            }
            if on.history {
                tools.extend(crate::history::tools());
            }
        }
        tools
    }

    /// Runs one of memory's tools on the vault it's kept in.
    fn remembered(&self, name: &str, args: &Value) -> Result<Value, CliError> {
        let kept = self
            .memory(args)
            .ok_or_else(|| bad("Agents in this folder save nothing, so there's no memory here."))?;
        let global = kb_core::global::Global::open()?;
        let actor = actor(Some(&self.name()));
        let crate::run::Target::Folder(vault) = crate::run::open_at(kept.location, Some(&global), false, actor)? else {
            return Err(bad("This memory is behind a server. Use kb recall and kb history."));
        };
        match name {
            "recall" => crate::memory::recall_tool(&vault, args),
            "remember" => crate::memory::remember_tool(&vault, args),
            _ => crate::history::tool(&vault, args),
        }
    }

    /// The agent's name.
    fn name(&self) -> String {
        let name = self.cli.agent.clone().or_else(|| self.client.clone());
        name.unwrap_or_else(|| "mcp".into())
    }

    fn vault(&mut self) -> Result<&Vault, CliError> {
        if self.vault.is_none() {
            let name = self.name();
            let vault = crate::run::open_folder(&self.cli, actor(Some(&name)), "kb mcp")?;
            self.vault = Some(vault);
        }
        let vault = self.vault.as_mut().expect("opened above");
        // A setting can change while a session runs.
        let settings = kb_core::global::settings_at(vault.root());
        vault.set_settings(settings);
        Ok(vault)
    }

    fn call(&mut self, params: &Value) -> Value {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
        let memory = matches!(name.as_str(), "recall" | "remember" | "past_sessions");
        let result = if memory {
            self.remembered(&name, &args)
        } else {
            self.vault().and_then(|vault| {
                let mut value = run_tool(vault, &name, &args)?;
                // The tools that list notes say which files they left out.
                let unreadable = vault.unreadable();
                if matches!(name.as_str(), "tree" | "list" | "search") && !unreadable.is_empty() {
                    value["unreadable"] = json!(unreadable);
                }
                Ok(value)
            })
        };
        match result {
            Ok(value) => json!({
                "content": [{ "type": "text", "text": serde_json::to_string_pretty(&value).unwrap_or_default() }],
                "structuredContent": if value.is_object() { value } else { json!({ "result": value }) },
            }),
            Err(err) => json!({
                "content": [{ "type": "text", "text": err.to_string() }],
                "isError": true,
            }),
        }
    }
}

/// A client's name as an agent's: `Claude Code` reads as `claude-code`.
fn agent_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

fn failure(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn bad(message: impl Into<String>) -> CliError {
    Error::Invalid(message.into()).into()
}

pub(crate) fn string(args: &Value, key: &str) -> Result<String, CliError> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| bad(format!("`{key}` is needed, as text.")))
}

pub(crate) fn optional(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::to_string)
}

pub(crate) fn strings(args: &Value, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        Some(Value::String(one)) => vec![one.clone()],
        _ => Vec::new(),
    }
}

fn index(args: &Value, key: &str) -> Result<Option<usize>, CliError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(|n| Some(n as usize))
            .ok_or_else(|| bad(format!("`{key}` is a to-do's place in the list, from 0."))),
    }
}

fn status(text: &str) -> Result<Status, CliError> {
    serde_json::from_value(json!(text)).map_err(|_| {
        bad(format!(
            "`{text}` isn't a status. Use todo, active, shelved, blocked, done or archived."
        ))
    })
}

fn date(text: &str) -> Result<kb_core::due::Date, CliError> {
    kb_core::due::parse(text, kb_core::clock::zoned_now().date()).map_err(bad)
}

/// What a change did, for the agent: the note and the commit it made.
fn changed(change: kb_core::Change) -> Value {
    json!({ "note": change.note.summary, "commit": change.commit })
}

/// A tree node with how far along the items under it are.
fn outline(node: &TreeNode, depth: Option<usize>) -> Value {
    let (done, total) = progress(node);
    let mut value = serde_json::to_value(&node.note).unwrap_or_default();
    if total > 0 {
        value["progress"] = json!({ "done": done, "total": total });
    }
    match depth {
        Some(0) if !node.children.is_empty() => value["more"] = json!(node.children.len()),
        _ if !node.children.is_empty() => {
            value["children"] = node
                .children
                .iter()
                .map(|child| outline(child, depth.map(|d| d - 1)))
                .collect();
        }
        _ => {}
    }
    value
}

/// Items under a node that are done, and all of them, archived left out.
fn progress(node: &TreeNode) -> (usize, usize) {
    node.children.iter().fold((0, 0), |(done, total), child| {
        let (d, t) = progress(child);
        let me = usize::from(child.note.status == Status::Done);
        (done + d + me, total + t + 1)
    })
}

fn find<'a>(nodes: &'a [TreeNode], id: &str) -> Option<&'a TreeNode> {
    nodes.iter().find_map(|n| {
        if n.note.id == id {
            Some(n)
        } else {
            find(&n.children, id)
        }
    })
}

pub(crate) fn run_tool(vault: &Vault, name: &str, args: &Value) -> Result<Value, CliError> {
    Ok(match name {
        "tree" => {
            let depth = args.get("depth").and_then(Value::as_u64).map(|d| d as usize);
            let graph = vault.graph()?;
            let tree = graph.tree();
            match optional(args, "root") {
                Some(root) => {
                    let id = vault.resolve(&root)?.summary.id;
                    let node =
                        find(&tree, &id).ok_or_else(|| bad(format!("{root} is archived, so it isn't in the tree.")))?;
                    json!({ "tree": [outline(node, depth)] })
                }
                None => json!({ "tree": tree.iter().map(|n| outline(n, depth)).collect::<Vec<_>>() }),
            }
        }
        "read" => {
            let note = string(args, "note")?;
            let view = vault.view(&note)?;
            let stored = vault.resolve(&note)?;
            let attachments = vault.attachments_of(&stored)?;
            let mut value = serde_json::to_value(view).unwrap_or_default();
            value["attachments"] = serde_json::to_value(attachments).unwrap_or_default();
            value
        }
        "list" => {
            let filter = Filter {
                status: optional(args, "status").as_deref().map(status).transpose()?,
                kind: optional(args, "type"),
                tag: optional(args, "tag"),
            };
            let mut notes = vault.list(&filter)?;
            if args.get("due").and_then(Value::as_bool) == Some(true) {
                notes.retain(|n| n.due.is_some());
                notes.sort_by_key(|n| n.due);
            }
            json!({ "notes": notes })
        }
        "search" => json!({ "hits": vault.search(&string(args, "query")?)? }),
        "expand" => {
            let (pill, text) = vault.expand(&string(args, "note")?, &string(args, "pill")?)?;
            json!({ "pill": pill, "text": text })
        }
        "history" => {
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
            let note = optional(args, "note").map(|n| vault.resolve(&n)).transpose()?;
            json!({ "commits": vault.log(note.as_ref(), limit)? })
        }
        "create" => changed(vault.create(NewNote {
            title: string(args, "title")?,
            kind: optional(args, "type"),
            status: optional(args, "status").as_deref().map(status).transpose()?,
            tags: strings(args, "tags"),
            folder: optional(args, "folder"),
            parent: optional(args, "parent"),
            body: optional(args, "body"),
            links: strings(args, "links"),
            due: optional(args, "due").as_deref().map(date).transpose()?,
        })?),
        "update" => update(vault, args)?,
        "todo" => {
            let note = string(args, "note")?;
            let mut last = None;
            if let Some(text) = optional(args, "add") {
                last = Some(vault.add_todo(&note, &text)?);
            }
            if let Some(i) = index(args, "tick")? {
                last = Some(vault.set_todo(&note, i, true)?);
            }
            if let Some(i) = index(args, "untick")? {
                last = Some(vault.set_todo(&note, i, false)?);
            }
            if let Some(i) = index(args, "remove")? {
                last = Some(vault.remove_todo(&note, i)?);
            }
            if args.get("compact_done").and_then(Value::as_bool) == Some(true) {
                last = Some(vault.compact_todos(&note)?);
            }
            match last {
                Some(change) => changed(change),
                None => return Err(bad("Give add, tick, untick, remove or compact_done.")),
            }
        }
        "delete" => changed(vault.delete(&string(args, "note")?)?),
        "compact" => {
            let lines = match args.get("lines") {
                Some(Value::Array(pair)) if pair.len() == 2 => match (pair[0].as_u64(), pair[1].as_u64()) {
                    (Some(a), Some(b)) => Some((a as usize, b as usize)),
                    _ => return Err(bad("`lines` is [first, last], counted from 1.")),
                },
                None | Some(Value::Null) => None,
                _ => return Err(bad("`lines` is [first, last], counted from 1.")),
            };
            ops::apply(
                vault,
                Op::Compact {
                    note: string(args, "note")?,
                    summary: optional(args, "summary"),
                    text: optional(args, "text"),
                    occurrence: args.get("occurrence").and_then(Value::as_u64).map(|n| n as usize),
                    lines,
                    span: None,
                    body: None,
                },
            )?
        }
        "attach" => {
            let note = string(args, "note")?;
            let place = match optional(args, "place").as_deref() {
                None | Some("list") | Some("none") => Place::None,
                Some("embed") => Place::Embed,
                Some("link") => Place::Link,
                Some(other) => return Err(bad(format!("`{other}` isn't a place. Use embed, link or list."))),
            };
            match (optional(args, "url"), optional(args, "path")) {
                (Some(url), None) => {
                    let (change, name) = vault.attach_link(&note, &url, optional(args, "name").as_deref(), place)?;
                    let mut value = changed(change);
                    value["attachment"] = json!(name);
                    value
                }
                (None, Some(path)) => {
                    let bytes = std::fs::read(&path).map_err(|source| Error::Io {
                        path: path.clone().into(),
                        source,
                    })?;
                    let name = optional(args, "name").unwrap_or_else(|| {
                        std::path::Path::new(&path)
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "file".into())
                    });
                    let mut value = changed(vault.attach(&note, &name, &bytes, place)?);
                    value["attachment"] = json!(name);
                    value
                }
                _ => return Err(bad("Give a `url` or a file's `path`, one of them.")),
            }
        }
        "op" => {
            let op: Op = serde_json::from_value(args.get("op").cloned().unwrap_or(Value::Null))
                .map_err(|e| bad(format!("That isn't an op: {e}")))?;
            ops::apply(vault, op)?
        }
        other => return Err(bad(format!("There's no tool called {other}."))),
    })
}

/// Applies each field given, in a fixed order, each as its own commit.
fn update(vault: &Vault, args: &Value) -> Result<Value, CliError> {
    let mut note = string(args, "note")?;
    let mut changes = Vec::new();
    if let Some(title) = optional(args, "title") {
        changes.push(vault.set_meta(&note, &[("title".into(), title)])?);
    }
    if let Some(text) = optional(args, "status") {
        let change = match status(&text)? {
            Status::Archived => vault.archive(&note)?,
            status => {
                let current = vault.resolve(&note)?.summary.status;
                if current == Status::Archived {
                    vault.unarchive(&note)?;
                }
                vault.set_status(&note, status, optional(args, "reason").as_deref())?
            }
        };
        changes.push(change);
    }
    match args.get("due") {
        Some(Value::Null) => changes.push(vault.set_due(&note, None)?),
        Some(Value::String(text)) if text.is_empty() => changes.push(vault.set_due(&note, None)?),
        Some(Value::String(text)) => changes.push(vault.set_due(&note, Some(date(text)?))?),
        _ => {}
    }
    let add = strings(args, "add_tags");
    if !add.is_empty() {
        changes.push(vault.add_tags(&note, &add)?);
    }
    let remove = strings(args, "remove_tags");
    if !remove.is_empty() {
        changes.push(vault.remove_tags(&note, &remove)?);
    }
    match args.get("parent") {
        Some(Value::Null) => changes.push(vault.move_to(&note, None)?),
        Some(Value::String(p)) if p.is_empty() => changes.push(vault.move_to(&note, None)?),
        Some(Value::String(p)) => changes.push(vault.move_to(&note, Some(p))?),
        _ => {}
    }
    if let Some(Value::Object(meta)) = args.get("meta") {
        let fields: Vec<(String, String)> = meta
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_string)))
            .collect();
        changes.push(vault.set_meta(&note, &fields)?);
    }
    if let Some(body) = optional(args, "body") {
        changes.push(vault.write_body(&note, &body)?);
    }
    if let Some(Value::Object(append)) = args.get("append") {
        let section = append.get("section").and_then(Value::as_str).unwrap_or("Notes");
        let text = append
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| bad("`append` needs `text`."))?;
        changes.push(vault.append(&note, section, text)?);
    }
    if let Some(link) = args.get("link").and_then(Value::as_object) {
        let to = link
            .get("to")
            .and_then(Value::as_str)
            .ok_or_else(|| bad("`link` needs `to`."))?;
        changes.push(vault.link(&note, to, link.get("label").and_then(Value::as_str))?);
    }
    let Some(last) = changes.last() else {
        return Err(bad(
            "Nothing to change: give a field such as status, due, tags, parent, meta, body or append.",
        ));
    };
    note = last.note.summary.id.clone();
    Ok(json!({
        "note": vault.resolve(&note)?.summary,
        "commits": changes.iter().filter_map(|c| c.commit.clone()).collect::<Vec<_>>(),
    }))
}

/// The tools, with their input schemas.
pub(crate) fn tools() -> Value {
    let note = json!({ "type": "string", "description": "The note: its id, title, file name or path." });
    let statuses = json!(["todo", "active", "shelved", "blocked", "done", "archived"]);
    let read_only = json!({ "readOnlyHint": true, "openWorldHint": false });
    let edit = json!({ "readOnlyHint": false, "destructiveHint": false, "openWorldHint": false });
    json!([
        {
            "name": "tree",
            "title": "Show the tree",
            "description": "The tree of items: each with its id, title, status, tags, due date, and how many of the items under it are done. Archived items are left out. Give `root` for one branch and `depth` to stop early; a cut branch says how many children it has under `more`.",
            "inputSchema": { "type": "object", "properties": {
                "root": note, "depth": { "type": "integer", "minimum": 0 }
            } },
            "annotations": read_only,
        },
        {
            "name": "read",
            "title": "Read a note",
            "description": "A note's frontmatter, markdown body, parent, children, links, backlinks and attachments. Compacted text shows as a pill; use `expand` to read what it holds.",
            "inputSchema": { "type": "object", "properties": { "note": note }, "required": ["note"] },
            "annotations": read_only,
        },
        {
            "name": "list",
            "title": "List notes",
            "description": "Notes filtered by status, type or tag. Archived notes show only when you ask for status archived. `due` keeps notes with a due date, soonest first.",
            "inputSchema": { "type": "object", "properties": {
                "status": { "enum": statuses }, "type": { "type": "string" }, "tag": { "type": "string" },
                "due": { "type": "boolean" }
            } },
            "annotations": read_only,
        },
        {
            "name": "search",
            "title": "Search",
            "description": "Search titles, tags and bodies. Every word must match.",
            "inputSchema": { "type": "object", "properties": { "query": { "type": "string" } }, "required": ["query"] },
            "annotations": read_only,
        },
        {
            "name": "expand",
            "title": "Expand a pill",
            "description": "The text a compacted pill stands for, one level down, by the pill's id or label. Nothing changes in the note.",
            "inputSchema": { "type": "object", "properties": { "note": note, "pill": { "type": "string" } }, "required": ["note", "pill"] },
            "annotations": read_only,
        },
        {
            "name": "history",
            "title": "History",
            "description": "Recent commits, newest first, for the vault or one note, with who made each.",
            "inputSchema": { "type": "object", "properties": { "note": note, "limit": { "type": "integer", "minimum": 1 } } },
            "annotations": read_only,
        },
        {
            "name": "create",
            "title": "Create an item",
            "description": "Creates a note, under `parent` when given. `due` takes YYYY-MM-DD, today, tomorrow, a weekday, or +3d / +2w.",
            "inputSchema": { "type": "object", "properties": {
                "title": { "type": "string" }, "parent": note, "status": { "enum": statuses },
                "tags": { "type": "array", "items": { "type": "string" } }, "body": { "type": "string" },
                "due": { "type": "string" }, "type": { "type": "string" }, "folder": { "type": "string" },
                "links": { "type": "array", "items": { "type": "string" } }
            }, "required": ["title"] },
            "annotations": edit,
        },
        {
            "name": "update",
            "title": "Update an item",
            "description": "Changes any of a note's fields at once: title, status (with a reason), due (empty or null clears it), tags, parent (empty or null for the top level), other frontmatter in `meta`, the whole `body`, text appended under a section, or a link to another note. Each field is its own commit.",
            "inputSchema": { "type": "object", "properties": {
                "note": note, "title": { "type": "string" }, "status": { "enum": statuses },
                "reason": { "type": "string" }, "due": { "type": ["string", "null"] },
                "add_tags": { "type": "array", "items": { "type": "string" } },
                "remove_tags": { "type": "array", "items": { "type": "string" } },
                "parent": { "type": ["string", "null"] },
                "meta": { "type": "object", "additionalProperties": { "type": "string" } },
                "body": { "type": "string" },
                "append": { "type": "object", "properties": { "section": { "type": "string" }, "text": { "type": "string" } }, "required": ["text"] },
                "link": { "type": "object", "properties": { "to": { "type": "string" }, "label": { "type": "string" } }, "required": ["to"] }
            }, "required": ["note"] },
            "annotations": edit,
        },
        {
            "name": "todo",
            "title": "Change a to-do list",
            "description": "Adds, ticks, unticks or removes an item on a note's to-do list. Items count from 0 in the order `read` shows them. `compact_done` squashes the ticked items into one pill at the top of the list (with any earlier one), after removing and ticking.",
            "inputSchema": { "type": "object", "properties": {
                "note": note, "add": { "type": "string" }, "tick": { "type": "integer", "minimum": 0 },
                "untick": { "type": "integer", "minimum": 0 }, "remove": { "type": "integer", "minimum": 0 },
                "compact_done": { "type": "boolean" }
            }, "required": ["note"] },
            "annotations": edit,
        },
        {
            "name": "compact",
            "title": "Compact text",
            "description": "Folds text of a note into a pill that says `summary`. Give `text` (with `occurrence` if it's there more than once) or `lines` [first, last] for that run in place; with neither, everything so far goes into a pill at the bottom. The text is kept and `expand` reads it.",
            "inputSchema": { "type": "object", "properties": {
                "note": note, "summary": { "type": "string" }, "text": { "type": "string" },
                "occurrence": { "type": "integer", "minimum": 1 },
                "lines": { "type": "array", "items": { "type": "integer", "minimum": 1 }, "minItems": 2, "maxItems": 2 }
            }, "required": ["note"] },
            "annotations": edit,
        },
        {
            "name": "attach",
            "title": "Attach a file or link",
            "description": "Attaches a web link (a pull request, a doc) by `url`, or a file on this computer by `path`. `place` is embed, link or list (the default: listed with the note only).",
            "inputSchema": { "type": "object", "properties": {
                "note": note, "url": { "type": "string" }, "path": { "type": "string" }, "name": { "type": "string" },
                "place": { "enum": ["embed", "link", "list"] }
            }, "required": ["note"] },
            "annotations": edit,
        },
        {
            "name": "delete",
            "title": "Delete an item",
            "description": "Deletes a note. It stays in History, where the person can restore it. Prefer status archived for finished work.",
            "inputSchema": { "type": "object", "properties": { "note": note }, "required": ["note"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "openWorldHint": false },
        },
        {
            "name": "op",
            "title": "Any change",
            "description": "Any write kb knows, as the JSON the web API takes at POST /api/op, such as {\"op\": \"handoff\", ...} or {\"op\": \"comment\", ...}. Use the other tools when one fits.",
            "inputSchema": { "type": "object", "properties": { "op": { "type": "object" } }, "required": ["op"] },
            "annotations": edit,
        },
    ])
}
