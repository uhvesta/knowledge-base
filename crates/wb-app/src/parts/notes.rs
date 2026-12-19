//! Knowledge Base's notes as a part: the Knowledge Base window itself, over
//! the same `Backend` it always uses, and tools that let the agent search,
//! read and write the vault as an agent, so each change it makes is a
//! commit with its name on it, and the vault's agent limits apply.

use std::sync::Arc;

use gpui_kit::{AnyView, App, Entity, SharedString};
use kb_app::backend::Backend;
use kb_app::ui::{Shell, Workspace};
use kb_core::ops::Op;
use serde_json::{Value, json};
use wb_core::tool::{optional, text};
use wb_core::{BoxFuture, FnTool, Tool};

use crate::part::Part;

pub struct Notes {
    shell: Entity<Shell>,
    /// The vault as the agent reaches it: its own backend, acting as the
    /// agent.
    agent: Arc<dyn Backend>,
}

/// Knowledge Base's window over the vault at `root`, which the person
/// writes as `person`, and the agent as an agent called `agent`.
pub fn open(
    root: std::path::PathBuf,
    person: kb_core::Actor,
    agent: &str,
    runtime: &tokio::runtime::Handle,
    spawn: kb_app::Spawner,
    window: &mut gpui_kit::Window,
    cx: &mut App,
) -> Notes {
    use gpui_kit::AppContext as _;
    let backend: Arc<dyn Backend> = Arc::new(kb_app::local::LocalBackend::new(root.clone(), person));
    let tools: Arc<dyn Backend> = Arc::new(kb_app::local::LocalBackend::new(
        root.clone(),
        kb_core::Actor::Agent {
            name: agent.to_lowercase(),
            machine: machine(),
        },
    ));
    let watch = kb_app::watch::watch(&root, runtime).ok();
    let workspace = cx.new(|cx| {
        let mut workspace = Workspace::new(backend, spawn, window, cx);
        if let Some((watch, changes)) = watch {
            workspace.listen(Box::new(watch), changes, cx);
        }
        workspace
    });
    let shell = cx.new(|cx| Shell::new(workspace, cx));
    Notes::new(shell, tools)
}

/// This computer's short name, as kb's commits record it.
fn machine() -> String {
    let name = std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .or_else(|| {
            std::process::Command::new("hostname")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        })
        .unwrap_or_default();
    let name: String = name
        .trim()
        .split('.')
        .next()
        .unwrap_or_default()
        .replace(char::is_whitespace, "-");
    if name.is_empty() { "local".into() } else { name }
}

impl Notes {
    /// `shell` is the Knowledge Base window, `agent` the backend the agent's
    /// tools write through.
    pub fn new(shell: Entity<Shell>, agent: Arc<dyn Backend>) -> Notes {
        Notes { shell, agent }
    }

    pub fn workspace(&self, cx: &App) -> Entity<Workspace> {
        self.shell.read(cx).workspace().clone()
    }
}

impl Part for Notes {
    fn id(&self) -> &'static str {
        "notes"
    }

    fn name(&self) -> SharedString {
        "Notes".into()
    }

    fn icon(&self) -> SharedString {
        "kb/note.svg".into()
    }

    fn view(&self) -> AnyView {
        self.shell.clone().into()
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        tools(self.agent.clone())
    }

    fn instructions(&self) -> String {
        "Notes is the person's Knowledge Base: markdown notes with a status (todo, active, shelved, blocked, done, \
         archived), a parent, tags, links, to-dos and comment threads. Use the notes_ tools to look things up \
         before answering from memory, and to write down decisions, findings and follow-ups when the person asks. \
         A note can be named by its id or its title."
            .into()
    }

    fn context(&self, cx: &App) -> Option<String> {
        let workspace = self.workspace(cx);
        workspace.read(cx).read(|state| {
            let detail = state.detail.as_ref()?;
            let note = &detail.view.note;
            Some(format!(
                "Open note: \"{}\" (id {}, status {}).",
                note.title,
                note.id,
                note.status.as_str()
            ))
        })
    }
}

/// The notes tools, over any backend: the vault on disk, or `kb serve`.
pub fn tools(backend: Arc<dyn Backend>) -> Vec<Arc<dyn Tool>> {
    let b = || backend.clone();
    vec![
        tool(
            "notes_list",
            "Lists notes, newest change first, with id, title, status, due date and tags. Optionally only one status.",
            json!({"type": "object", "properties": {
                "status": {"type": "string", "enum": ["todo", "active", "shelved", "blocked", "done"]},
                "limit": {"type": "integer", "description": "At most this many; 50 if left out."}
            }}),
            b(),
            |backend, args| {
                Box::pin(async move {
                    let library = backend.library().await?;
                    let wanted = optional(&args, "status");
                    let limit = args["limit"].as_u64().unwrap_or(50) as usize;
                    let mut notes: Vec<_> = library
                        .notes
                        .iter()
                        .filter(|n| wanted.as_deref().is_none_or(|s| n.summary.status.as_str() == s))
                        .collect();
                    notes.sort_by_key(|n| std::cmp::Reverse(n.updated));
                    let rows: Vec<Value> = notes
                        .into_iter()
                        .take(limit)
                        .map(|n| {
                            json!({
                                "id": n.summary.id, "title": n.summary.title, "status": n.summary.status.as_str(),
                                "due": n.summary.due.map(|d| d.to_string()), "tags": n.summary.tags,
                                "parent": library.parents.get(&n.summary.id),
                                "open_comments": n.open_comments,
                            })
                        })
                        .collect();
                    Ok(Value::Array(rows).to_string())
                })
            },
        ),
        tool(
            "notes_search",
            "Finds notes that contain every word of the query, best first, with the line that matched.",
            json!({"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"]}),
            b(),
            |backend, args| {
                Box::pin(async move {
                    let hits = backend.search(text(&args, "query")?).await?;
                    let rows: Vec<Value> = hits
                        .iter()
                        .take(25)
                        .map(|h| json!({"id": h.note.id, "title": h.note.title, "status": h.note.status.as_str(), "snippet": h.snippet}))
                        .collect();
                    Ok(Value::Array(rows).to_string())
                })
            },
        ),
        tool(
            "notes_read",
            "Reads one note: its whole markdown file with frontmatter, its links and backlinks, to-dos and open \
             comment threads. Compacted parts show as {{compacted:id|label}} pills and stay closed.",
            json!({"type": "object", "properties": {"note": {"type": "string", "description": "Its id or title."}}, "required": ["note"]}),
            b(),
            |backend, args| {
                Box::pin(async move {
                    let detail = backend.detail(text(&args, "note")?).await?;
                    let view = &detail.view;
                    let titles = |links: &[kb_core::LinkView]| -> Vec<Value> {
                        links
                            .iter()
                            .map(|l| json!({"title": l.note.title, "label": l.label}))
                            .collect()
                    };
                    let threads: Vec<Value> = detail
                        .threads
                        .iter()
                        .filter(|t| t.state == kb_core::ThreadState::Open)
                        .map(|t| {
                            json!({"id": t.id, "quote": t.quote, "comments": t.comments.iter()
                                .map(|c| json!({"by": c.actor.to_string(), "body": c.body})).collect::<Vec<_>>()})
                        })
                        .collect();
                    Ok(json!({
                        "id": view.note.id, "title": view.note.title, "status": view.note.status.as_str(),
                        "file": detail.source,
                        "links": titles(&view.links), "backlinks": titles(&view.backlinks),
                        "children": view.children.iter().map(|c| c.title.clone()).collect::<Vec<_>>(),
                        "todos": detail.todos.iter().map(|t| json!({"text": t.text, "done": t.done})).collect::<Vec<_>>(),
                        "open_threads": threads,
                    })
                    .to_string())
                })
            },
        ),
        tool(
            "notes_create",
            "Makes a note. The body is markdown; leave out the title heading, the title is kept apart.",
            json!({"type": "object", "properties": {
                "title": {"type": "string"},
                "body": {"type": "string"},
                "status": {"type": "string", "enum": ["todo", "active", "shelved", "blocked", "done"]},
                "parent": {"type": "string", "description": "The parent note's id or title."},
                "tags": {"type": "array", "items": {"type": "string"}}
            }, "required": ["title"]}),
            b(),
            |backend, args| {
                Box::pin(async move {
                    let title = text(&args, "title")?;
                    let status = optional(&args, "status")
                        .map(|s| s.parse())
                        .transpose()
                        .map_err(|_| "`status` is one of todo, active, shelved, blocked, done.".to_string())?;
                    let tags = args["tags"]
                        .as_array()
                        .map(|t| t.iter().filter_map(Value::as_str).map(String::from).collect())
                        .unwrap_or_default();
                    backend
                        .apply(Op::Create {
                            title: title.clone(),
                            kind: None,
                            status,
                            tags,
                            folder: None,
                            parent: optional(&args, "parent"),
                            body: optional(&args, "body"),
                            links: vec![],
                            due: None,
                        })
                        .await?;
                    Ok(format!("Made the note \"{title}\"."))
                })
            },
        ),
        tool(
            "notes_append",
            "Adds markdown to the end of a section of a note, under its heading; the heading is made if it isn't there.",
            json!({"type": "object", "properties": {
                "note": {"type": "string"}, "section": {"type": "string", "description": "The heading, such as Notes or Findings."},
                "text": {"type": "string"}
            }, "required": ["note", "section", "text"]}),
            b(),
            |backend, args| {
                Box::pin(async move {
                    let note = text(&args, "note")?;
                    let section = text(&args, "section")?;
                    backend
                        .apply(Op::Append {
                            note: note.clone(),
                            section: section.clone(),
                            text: text(&args, "text")?,
                        })
                        .await?;
                    Ok(format!("Added it to \"{note}\" under {section}."))
                })
            },
        ),
        tool(
            "notes_set_status",
            "Sets a note's status, with a reason when there is one.",
            json!({"type": "object", "properties": {
                "note": {"type": "string"},
                "status": {"type": "string", "enum": ["todo", "active", "shelved", "blocked", "done"]},
                "reason": {"type": "string"}
            }, "required": ["note", "status"]}),
            b(),
            |backend, args| {
                Box::pin(async move {
                    let note = text(&args, "note")?;
                    let status: kb_core::Status = text(&args, "status")?
                        .parse()
                        .map_err(|_| "`status` is one of todo, active, shelved, blocked, done.".to_string())?;
                    backend
                        .apply(Op::SetStatus {
                            note: note.clone(),
                            status,
                            reason: optional(&args, "reason"),
                        })
                        .await?;
                    Ok(format!("\"{note}\" is {} now.", status.as_str()))
                })
            },
        ),
        tool(
            "notes_comment",
            "Starts a comment thread on a passage of a note. `quote` is the passage's exact words.",
            json!({"type": "object", "properties": {
                "note": {"type": "string"}, "quote": {"type": "string"}, "body": {"type": "string"}
            }, "required": ["note", "quote", "body"]}),
            b(),
            |backend, args| {
                Box::pin(async move {
                    backend
                        .apply(Op::Comment {
                            note: text(&args, "note")?,
                            quote: text(&args, "quote")?,
                            body: text(&args, "body")?,
                        })
                        .await?;
                    Ok("Left the comment.".into())
                })
            },
        ),
        tool(
            "notes_add_todo",
            "Adds an item to a note's to-do list.",
            json!({"type": "object", "properties": {"note": {"type": "string"}, "text": {"type": "string"}}, "required": ["note", "text"]}),
            b(),
            |backend, args| {
                Box::pin(async move {
                    backend
                        .apply(Op::AddTodo {
                            note: text(&args, "note")?,
                            text: text(&args, "text")?,
                        })
                        .await?;
                    Ok("Added the to-do.".into())
                })
            },
        ),
    ]
}

/// A tool's work: given the backend and the arguments, the answer.
type Work = fn(Arc<dyn Backend>, Value) -> BoxFuture<Result<String, String>>;

/// A tool whose work gets the backend and the arguments.
fn tool(name: &str, description: &str, parameters: Value, backend: Arc<dyn Backend>, run: Work) -> Arc<dyn Tool> {
    FnTool::shared(name, description, parameters, move |args| run(backend.clone(), args))
}
