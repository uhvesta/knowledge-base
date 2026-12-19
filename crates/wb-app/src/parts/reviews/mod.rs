//! rb's reviews as a part: rb web's editor, the same window rb web draws in
//! a browser, talking to an `rb web` over its JSON API, and tools that let
//! the agent read reviews and leave comments as itself.
//!
//! Where the reviews come from is a [`Transport`]: [`http::Http`] to a
//! running `rb web` (one Workbase starts, [`host::Host`], or one at an
//! address), or rb-app's in-memory fake for tests and the demo.

pub mod host;
pub mod http;

use std::sync::Arc;

use gpui_kit::{AnyView, App, Entity, SharedString};
use kb_app::remote::Transport;
use rb_app::api::{Api, Side};
use rb_app::model::Tab;
use rb_app::ui::Workbench;
use serde_json::{Value, json};
use wb_core::tool::{optional, text};
use wb_core::{BoxFuture, FnTool, Tool};

use crate::part::Part;

pub struct Reviews {
    workbench: Entity<Workbench>,
    transport: Arc<dyn Transport>,
    /// Who the agent's comments are from: the agent's name.
    author: String,
}

/// rb web's editor over `transport`. `changes`, when there are any, names
/// each review that changed, and `keep` is held for as long as the window
/// listens to them.
pub fn open(
    transport: Arc<dyn Transport>,
    changes: Option<(Box<dyn std::any::Any>, tokio::sync::mpsc::UnboundedReceiver<String>)>,
    author: String,
    spawn: kb_app::Spawner,
    window: &mut gpui_kit::Window,
    cx: &mut App,
) -> Reviews {
    use gpui_kit::AppContext as _;
    let workbench = cx.new(|cx| {
        let editor = rb_app::model::Editor::new(Api::new(Shared(transport.clone())));
        let mut workbench = Workbench::new(editor, rb_app::model::State::new(kb_app::mac_keys()), spawn, window, cx);
        if let Some((keep, changes)) = changes {
            workbench.listen(keep, changes, cx);
        }
        workbench
    });
    Reviews::new(workbench, transport, author)
}

impl Reviews {
    pub fn new(workbench: Entity<Workbench>, transport: Arc<dyn Transport>, author: String) -> Reviews {
        Reviews {
            workbench,
            transport,
            author,
        }
    }

    pub fn workbench(&self) -> &Entity<Workbench> {
        &self.workbench
    }
}

impl Part for Reviews {
    fn id(&self) -> &'static str {
        "reviews"
    }

    fn name(&self) -> SharedString {
        "Reviews".into()
    }

    fn icon(&self) -> SharedString {
        "kb/octicon/git-pull-request.svg".into()
    }

    fn view(&self) -> AnyView {
        self.workbench.clone().into()
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        tools(self.transport.clone(), self.author.clone())
    }

    fn instructions(&self) -> String {
        "Reviews are rb's code reviews: pull requests and local branches checked out on this computer, each with \
         its changed files, comment threads on lines and context such as the pull request's description. Use the \
         review_ tools to read a review, its files and its open comments, and to leave comments or replies when \
         the person asks for a review. A review can be named by its number or its name."
            .into()
    }

    fn context(&self, cx: &App) -> Option<String> {
        self.workbench.read(cx).read(|state| {
            let review = state.review.clone()?;
            let mut line = format!("Open review: {review}.");
            let file = state
                .panes
                .get(state.focused)
                .and_then(|pane| match pane.tabs.get(pane.active) {
                    Some(Tab::File(path)) => Some(path.clone()),
                    _ => None,
                });
            if let Some(file) = file {
                line.push_str(&format!(" Open file in it: {file}."));
            }
            Some(line)
        })
    }
}

/// The review tools, over any transport to `rb web`.
pub fn tools(transport: Arc<dyn Transport>, author: String) -> Vec<Arc<dyn Tool>> {
    let api = Api::new(Shared(transport.clone()));
    let a = || api.clone();
    let t = || (transport.clone(), author.clone());
    vec![
        FnTool::shared(
            "reviews_list",
            "Lists the reviews on this computer: number, name, title, branch, base, files still to look at, \
             open comments and new replies.",
            json!({"type": "object", "properties": {}}),
            {
                let api = a();
                move |_| -> BoxFuture<Result<String, String>> {
                    let reply = api.reviews();
                    Box::pin(async move {
                        let reviews = reply.await?;
                        let rows: Vec<Value> = reviews
                            .reviews
                            .iter()
                            .map(|r| {
                                json!({"number": r.number, "name": r.name, "title": r.title, "branch": r.branch,
                                    "base": r.base, "repo": r.repo, "pull_request": r.pr, "files_to_look_at": r.open,
                                    "open_comments": r.comments, "new_replies": r.new})
                            })
                            .collect();
                        Ok(Value::Array(rows).to_string())
                    })
                }
            },
        ),
        FnTool::shared(
            "review_read",
            "Reads a review: its changed files with lines added and removed, its comment threads with replies, \
             and its context (the pull request's description, attached notes).",
            json!({"type": "object", "properties": {"review": {"type": "string", "description": "Its number or name."}}, "required": ["review"]}),
            {
                let api = a();
                move |args: Value| -> BoxFuture<Result<String, String>> {
                    let api = api.clone();
                    Box::pin(async move {
                        let name = resolve(&api, &text(&args, "review")?).await?;
                        let detail = api.review(&name).await?;
                        let files: Vec<Value> = detail
                            .files
                            .iter()
                            .map(|f| {
                                json!({"path": f.path, "status": f.status.letter(), "added": f.added,
                                "removed": f.removed, "seen": f.seen})
                            })
                            .collect();
                        let comments: Vec<Value> = detail
                            .comments
                            .iter()
                            .map(|c| {
                                json!({"id": c.id, "path": c.path, "line": c.line, "from": c.from,
                                    "side": if c.side == Side::Base { "base" } else { "head" },
                                    "author": c.author, "body": c.body, "resolved": c.resolved, "outdated": c.outdated,
                                    "replies": c.replies.iter().map(|r| json!({"author": r.author, "body": r.body})).collect::<Vec<_>>()})
                            })
                            .collect();
                        let context: Vec<Value> = detail
                            .context
                            .iter()
                            .map(|c| json!({"heading": c.heading(), "text": c.text()}))
                            .collect();
                        let r = &detail.review;
                        Ok(
                            json!({"name": r.name, "number": r.number, "title": r.title, "branch": r.branch,
                            "base": r.base, "folder": r.path, "files": files, "comments": comments, "context": context})
                            .to_string(),
                        )
                    })
                }
            },
        ),
        FnTool::shared(
            "review_file",
            "Reads a file in a review's checkout as it is now, or with side \"base\" as it was at the base.",
            json!({"type": "object", "properties": {
                "review": {"type": "string"}, "path": {"type": "string"},
                "side": {"type": "string", "enum": ["head", "base"]}
            }, "required": ["review", "path"]}),
            {
                let api = a();
                move |args: Value| -> BoxFuture<Result<String, String>> {
                    let api = api.clone();
                    Box::pin(async move {
                        let name = resolve(&api, &text(&args, "review")?).await?;
                        let side = if optional(&args, "side").as_deref() == Some("base") {
                            Side::Base
                        } else {
                            Side::Head
                        };
                        api.file(&name, &text(&args, "path")?, side).await
                    })
                }
            },
        ),
        FnTool::shared(
            "review_comment",
            "Leaves a comment on lines of a file in a review, from `from` to `line` (or just `line`), on the new \
             side unless side is \"base\". Markdown works.",
            json!({"type": "object", "properties": {
                "review": {"type": "string"}, "path": {"type": "string"},
                "line": {"type": "integer"}, "from": {"type": "integer"},
                "side": {"type": "string", "enum": ["head", "base"]}, "body": {"type": "string"}
            }, "required": ["review", "path", "line", "body"]}),
            {
                let (transport, author) = t();
                move |args: Value| -> BoxFuture<Result<String, String>> {
                    let (transport, author) = (transport.clone(), author.clone());
                    Box::pin(async move {
                        let api = Api::new(Shared(transport.clone()));
                        let name = resolve(&api, &text(&args, "review")?).await?;
                        let line = args["line"].as_u64().ok_or("`line` is needed, as a number.")?;
                        let body = json!({"review": name, "path": text(&args, "path")?, "line": line,
                            "from": args["from"].as_u64().filter(|f| *f < line),
                            "side": optional(&args, "side").unwrap_or_else(|| "head".into()),
                            "body": text(&args, "body")?, "author": author});
                        let reply = post(&transport, "/api/comment", body).await?;
                        Ok(format!("Left comment {} on the review.", reply["id"]))
                    })
                }
            },
        ),
        FnTool::shared(
            "review_reply",
            "Replies to a comment thread on a review, by the comment's id.",
            json!({"type": "object", "properties": {
                "review": {"type": "string"}, "id": {"type": "integer"}, "body": {"type": "string"}
            }, "required": ["review", "id", "body"]}),
            {
                let (transport, author) = t();
                move |args: Value| -> BoxFuture<Result<String, String>> {
                    let (transport, author) = (transport.clone(), author.clone());
                    Box::pin(async move {
                        let api = Api::new(Shared(transport.clone()));
                        let name = resolve(&api, &text(&args, "review")?).await?;
                        let id = args["id"].as_u64().ok_or("`id` is needed, as a number.")?;
                        post(
                            &transport,
                            "/api/reply",
                            json!({"review": name, "id": id, "body": text(&args, "body")?, "author": author}),
                        )
                        .await?;
                        Ok("Replied.".into())
                    })
                }
            },
        ),
    ]
}

/// A review's name, from its number or its name.
async fn resolve(api: &Api, given: &str) -> Result<String, String> {
    let given = given.trim().trim_start_matches('#');
    let reviews = api.reviews().await?;
    reviews
        .reviews
        .iter()
        .find(|r| r.name == given || r.number.to_string() == given)
        .or_else(|| {
            let matching: Vec<_> = reviews.reviews.iter().filter(|r| r.name.contains(given)).collect();
            (matching.len() == 1).then(|| matching[0])
        })
        .map(|r| r.name.clone())
        .ok_or_else(|| {
            let names: Vec<String> = reviews
                .reviews
                .iter()
                .map(|r| format!("#{} {}", r.number, r.name))
                .collect();
            format!("No review is called {given}. These are here: {}.", names.join(", "))
        })
}

async fn post(transport: &Arc<dyn Transport>, path: &str, body: Value) -> Result<Value, String> {
    let response = transport
        .post(path.into(), body.to_string().into_bytes(), "application/json")
        .await?;
    let value: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
    if response.status != 200 {
        return Err(value["error"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| format!("rb web answered {}.", response.status)));
    }
    Ok(value)
}

/// One transport for both the window and the tools.
#[derive(Clone)]
pub struct Shared(pub Arc<dyn Transport>);

impl Transport for Shared {
    fn get(&self, path: String) -> kb_app::backend::Reply<kb_app::remote::Response> {
        self.0.get(path)
    }

    fn post(
        &self,
        path: String,
        body: Vec<u8>,
        content_type: &'static str,
    ) -> kb_app::backend::Reply<kb_app::remote::Response> {
        self.0.post(path, body, content_type)
    }
}
