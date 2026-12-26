//! `rb mcp`: rb's commands as Model Context Protocol tools, so an agent
//! can check a pull request out, read what changed against the base, and
//! mark files as seen, in the same reviews the editors show.

use std::io::{BufRead, Write};
use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use crate::comments;
use crate::description;
use crate::review::{self, Wanted};
use crate::store::{Meta, Side, Store};
use crate::{Error, git};

const PROTOCOL: &str = "2025-06-18";
const PROTOCOLS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];

const INSTRUCTIONS: &str = "review-base checks pull requests out, each in its own folder, and knows which files each one changed against the branch it merges into. `checkout_pr` fetches one and returns its folder and changed files; read the files there with your own tools, and `base_file` for what a file held before. `add_comment` leaves a comment on a line, which the person sees on that line in their editor and in rb web; `list_comments` reads the comments and replies. When the person asks you to pull or address their comments or feedback, call `pull_comments` and reply on each one; some are questions to answer, not changes to make. Resolve a thread with `resolve_comment` only once it's fully handled, with a short reason saying why; leave questions and anything open to the person. On every call that writes (submit_pull_request, add_comment, resolve_comment), pass meta with your session id: it's optional, but strongly encouraged, so the person can trace your work back to your session and resume it. `mark_seen` marks files as reviewed, which takes their colour off in the person's editor, so only mark what you actually reviewed when they asked you to. On a computer set up for remote mode, these tools work on the reviews of the person's main computer: commit your work before `submit_pull_request`, which pushes the branch for you.";

/// Who comments over MCP are from: the agent's own name, from initialize.
static CLIENT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn client_name(params: &Value) -> Option<String> {
    let info = params.get("clientInfo")?;
    if let Some(title) = info
        .get("title")
        .and_then(Value::as_str)
        .filter(|t| !t.trim().is_empty())
    {
        return Some(title.trim().to_string());
    }
    let name = info.get("name").and_then(Value::as_str)?.trim();
    if name.is_empty() {
        return None;
    }
    // claude-code reads better as Claude Code.
    Some(
        name.split(['-', '_', ' '])
            .filter(|w| !w.is_empty())
            .map(|w| {
                let mut chars = w.chars();
                chars
                    .next()
                    .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(" "),
    )
}

thread_local! {
    /// On the host, the remote agent's name, for its tool call.
    static AS: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn author() -> String {
    if let Some(name) = AS.with(|a| a.borrow().clone()) {
        return name;
    }
    CLIENT
        .lock()
        .ok()
        .and_then(|c| c.clone())
        .unwrap_or_else(|| "Agent".into())
}

pub fn serve() -> Result<(), Error> {
    serve_with(&call)
}

/// Serves MCP on stdin and stdout, with `call` running each tool: rb's own
/// tools, or on a remote computer, the host's.
pub fn serve_with(call: &dyn Fn(&Value) -> Value) -> Result<(), Error> {
    git::NO_PROMPT.store(true, Ordering::Relaxed);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| Error::new(e.to_string()))?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(answer) = handle(&line, call) {
            let text = serde_json::to_string(&answer).unwrap_or_default();
            if writeln!(stdout, "{text}").and_then(|()| stdout.flush()).is_err() {
                break;
            }
        }
    }
    Ok(())
}

fn handle(line: &str, call: &dyn Fn(&Value) -> Value) -> Option<Value> {
    let message: Value = match serde_json::from_str(line) {
        Ok(message) => message,
        Err(err) => return Some(failure(Value::Null, -32700, &format!("That isn't JSON: {err}"))),
    };
    if let Value::Array(batch) = message {
        let answers: Vec<Value> = batch.into_iter().filter_map(|m| one(m, call)).collect();
        return (!answers.is_empty()).then_some(Value::Array(answers));
    }
    one(message, call)
}

fn one(message: Value, call: &dyn Fn(&Value) -> Value) -> Option<Value> {
    let id = message.get("id").cloned()?;
    let method = message.get("method").and_then(Value::as_str).unwrap_or_default();
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let answer = match method {
        "initialize" => {
            if let (Ok(mut client), Some(name)) = (CLIENT.lock(), client_name(&params)) {
                *client = Some(name);
            }
            let asked = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(PROTOCOL);
            Ok(json!({
                "protocolVersion": if PROTOCOLS.contains(&asked) { asked } else { PROTOCOL },
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "rb", "title": "review-base", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => Ok(call(&params)),
        "resources/list" => Ok(json!({ "resources": [] })),
        "prompts/list" => Ok(json!({ "prompts": [] })),
        "" => Err((-32600, "The message has no method.".to_string())),
        other => Err((-32601, format!("rb mcp doesn't know the method {other}."))),
    };
    Some(match answer {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => failure(id, code, &message),
    })
}

fn failure(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn call(params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    answer(run_tool(name, &args))
}

/// A tool's result as MCP sends it.
pub(crate) fn answer(result: Result<Value, Error>) -> Value {
    match result {
        Ok(value) => json!({
            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&value).unwrap_or_default() }],
            "structuredContent": value,
        }),
        Err(err) => json!({ "content": [{ "type": "text", "text": err.to_string() }], "isError": true }),
    }
}

fn strings(args: &Value, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).map(String::from).collect(),
        Some(Value::String(one)) => vec![one.clone()],
        _ => Vec::new(),
    }
}

fn kind_arg(args: &Value) -> Result<Option<crate::store::ReviewKind>, Error> {
    match text(args, "kind").as_deref() {
        None => Ok(None),
        Some(word) => match rb_query::Kind::from_word(word) {
            Some(rb_query::Kind::Own) => Ok(Some(crate::store::ReviewKind::Own)),
            Some(rb_query::Kind::External) => Ok(Some(crate::store::ReviewKind::External)),
            None => Err(Error::new(format!("kind is self or external, not {word}."))),
        },
    }
}

fn text(args: &Value, key: &str) -> Option<String> {
    match args.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn need(args: &Value, key: &str) -> Result<String, Error> {
    text(args, key).ok_or_else(|| Error::new(format!("Give {key}.")))
}

/// Runs a tool for a remote computer's agent, as `author`.
pub(crate) fn run_tool_as(name: &str, args: &Value, author: Option<String>) -> Result<Value, Error> {
    AS.with(|a| *a.borrow_mut() = author);
    let result = run_tool(name, args);
    AS.with(|a| *a.borrow_mut() = None);
    result
}

/// The tools that change the state and return quickly: they hold it from
/// load to save, so agents running side by side keep each other's work.
const QUICK_WRITES: &[&str] = &[
    "annotate",
    "remove_annotations",
    "add_comment",
    "add_findings",
    "resolve_comment",
    "add_context",
    "remove_context",
    "mark_seen",
];

fn run_tool(name: &str, args: &Value) -> Result<Value, Error> {
    let store = Store::open()?;
    let _locked = QUICK_WRITES.contains(&name).then(|| store.lock()).transpose()?;
    let mut state = store.load()?;
    match name {
        "checkout_pr" => {
            let wanted = Wanted {
                target: need(args, "pr")?,
                repo: text(args, "repo"),
                remote: text(args, "remote"),
                base: text(args, "base"),
                kb: text(args, "kb"),
                show_deleted: args.get("show_deleted").and_then(Value::as_bool).unwrap_or(true),
                kind: kind_arg(args)?,
            };
            let i = review::checkout(&store, &mut state, wanted)?;
            let tags = strings(args, "tags");
            if !tags.is_empty() {
                crate::lists::tag(&mut state, i, &tags, &[], &author(), meta(args)?)?;
            }
            store.save(&state)?;
            let changes = review::changes(&state.reviews[i])?;
            Ok(review::status_json(&state.reviews[i], &changes, false))
        }
        "review_local" => {
            let path = need(args, "path")?;
            let i = review::local(&mut state, std::path::Path::new(&path), text(args, "base"), false)?;
            store.save(&state)?;
            let changes = review::changes(&state.reviews[i])?;
            Ok(review::status_json(&state.reviews[i], &changes, false))
        }
        "submit_pull_request" => {
            let i = match args.get("branch").filter(|b| b.is_object()) {
                // From a remote computer: the branch it pushed.
                Some(branch) => {
                    let branch = serde_json::from_value(branch.clone())
                        .map_err(|e| Error::new(format!("branch isn't readable: {e}")))?;
                    review::branch(&store, &mut state, branch)?
                }
                None => {
                    let path = need(args, "path")?;
                    review::local(&mut state, std::path::Path::new(&path), text(args, "base"), false)?
                }
            };
            let review = &mut state.reviews[i];
            let open = review.title.is_some();
            if let Some(title) = text(args, "title") {
                review.title = Some(title);
            }
            if review.title.is_none() {
                review.title = review.branch.clone();
            }
            let who = text(args, "author").unwrap_or_else(author);
            review.opened_by = Some(who.clone());
            let words = description::Words {
                sections: std::array::from_fn(|i| text(args, description::SECTIONS[i].field)),
                body: text(args, "body"),
            };
            if let Some(body) = words.onto(crate::context::description(review), open)? {
                crate::context::set_description(review, Some(&body));
            }
            let commits: Vec<String> = review::merge_base(review)
                .map(|b| review::commits(review, &b).into_iter().map(|c| c.sha).collect())
                .unwrap_or_default();
            crate::sessions::record_submit(review, &who, meta(args)?, &commits);
            if let Some(kind) = kind_arg(args)? {
                review.kind = Some(kind);
            }
            let tags = strings(args, "tags");
            if !tags.is_empty() {
                crate::lists::tag(&mut state, i, &tags, &[], &who, meta(args)?)?;
            }
            store.save(&state)?;
            let changes = review::changes(&state.reviews[i])?;
            Ok(review::status_json(&state.reviews[i], &changes, false))
        }
        "review_link" => {
            let several: Vec<String> = match args.get("reviews") {
                Some(Value::Array(list)) => list
                    .iter()
                    .map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))
                    .collect(),
                _ => Vec::new(),
            };
            let filter = text(args, "filter");
            let repo = text(args, "repo");
            let comments = args.get("comments").and_then(Value::as_bool).unwrap_or(false);
            let (order, unknown) = crate::lists::order_numbers(&state, &order_words(args));
            if filter.is_some()
                || !several.is_empty()
                || (repo.is_some() && text(args, "review").is_none())
                || comments
                || !order.is_empty()
            {
                let mut query = filter.unwrap_or_default();
                if !several.is_empty() {
                    let numbers: Vec<String> = several
                        .iter()
                        .map(|r| state.find(r).map(|i| state.reviews[i].number.to_string()))
                        .collect::<Result<_, _>>()?;
                    query = format!("number:{} {query}", numbers.join(","));
                }
                if comments {
                    let said = query.split_whitespace().any(|w| {
                        let w = w.to_ascii_lowercase();
                        w == "is:resolved" || w == "is:unresolved"
                    });
                    if !said {
                        query = format!("{} is:unresolved", query.trim());
                    }
                    let query = query.trim().to_string();
                    let page = crate::conversations::page(&state, &query, "");
                    let count: usize = page["reviews"]
                        .as_array()
                        .map(|r| {
                            r.iter()
                                .map(|r| r["conversations"].as_array().map_or(0, Vec::len))
                                .sum()
                        })
                        .unwrap_or(0);
                    return Ok(json!({
                        "link": review::order_link(repo.as_deref(), &query, &order, true),
                        "filter": query,
                        "repo": repo,
                        "conversations": count,
                        "left_out_of_order": unknown,
                    }));
                }
                if rb_query::Query::parse(&query).status().is_none() {
                    query = format!("is:open {query}");
                }
                let query = rb_query::Query::parse(&query).to_string();
                let count = crate::lists::filter(&state, &query)
                    .into_iter()
                    .filter(|i| {
                        repo.as_deref()
                            .is_none_or(|r| state.reviews[*i].slug().eq_ignore_ascii_case(r))
                    })
                    .count();
                return Ok(json!({
                    "link": review::order_link(repo.as_deref(), &query, &order, false),
                    "filter": query,
                    "repo": repo,
                    "reviews": count,
                    "left_out_of_order": unknown,
                }));
            }
            let i = state.find(&need(args, "review")?)?;
            let r = &state.reviews[i];
            let path = text(args, "path");
            let line = args.get("line").and_then(Value::as_u64).map(|l| l as u32);
            Ok(
                json!({ "review": r.name, "number": r.number, "link": review::link_for(r, path.as_deref().map(|p| (p, line))) }),
            )
        }
        "list_reviews" => {
            let query = text(args, "filter").unwrap_or_default();
            let kept = crate::lists::filter(&state, &query);
            let list: Vec<Value> = kept
                .iter()
                .map(|i| {
                    let r = &state.reviews[*i];
                    let mut about = review::about(r);
                    crate::lists::describe(&state, *i, &mut about);
                    about["open"] = json!(review::changes(r).ok().map(|c| c.iter().filter(|c| !c.seen).count()));
                    about
                })
                .collect();
            Ok(json!({ "reviews": list }))
        }
        "tag_review" => {
            let i = state.find(&need(args, "review")?)?;
            let add = strings(args, "tags");
            let remove = strings(args, "remove");
            if add.is_empty() && remove.is_empty() {
                return Err(Error::new(
                    "Give tags to add, or remove to take some off, as key:value.",
                ));
            }
            let who = text(args, "author").unwrap_or_else(author);
            let tags = crate::lists::tag(&mut state, i, &add, &remove, &who, meta(args)?)?;
            store.save(&state)?;
            Ok(json!({ "review": state.reviews[i].name, "number": state.reviews[i].number, "tags": tags }))
        }
        "archive_review" => {
            let i = state.find(&need(args, "review")?)?;
            let undo = args.get("undo").and_then(Value::as_bool).unwrap_or(false);
            crate::lists::archive(&mut state, i, !undo);
            store.save(&state)?;
            Ok(json!({ "review": state.reviews[i].name, "number": state.reviews[i].number, "archived": !undo }))
        }
        "review_status" => {
            let i = state.find(&need(args, "review")?)?;
            let all = args.get("all").and_then(Value::as_bool).unwrap_or(false);
            let changes = review::changes(&state.reviews[i])?;
            Ok(review::status_json(&state.reviews[i], &changes, all))
        }
        "base_file" => {
            let i = state.find(&need(args, "review")?)?;
            let path = need(args, "path")?;
            let bytes = review::base_file(&state.reviews[i], &path)?;
            Ok(json!({ "path": path, "text": String::from_utf8_lossy(&bytes) }))
        }
        "mark_seen" => {
            let i = state.find(&need(args, "review")?)?;
            let paths: Vec<String> = match args.get("paths") {
                Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).map(String::from).collect(),
                Some(Value::String(one)) => vec![one.clone()],
                _ => Vec::new(),
            };
            let undo = args.get("undo").and_then(Value::as_bool).unwrap_or(false);
            let count = review::clear(&mut state, i, &paths, undo)?;
            store.save(&state)?;
            Ok(json!({ "marked": count, "undo": undo }))
        }
        "remove_review" => {
            let i = state.find(&need(args, "review")?)?;
            let name = state.reviews[i].name.clone();
            review::remove(&store, &mut state, i)?;
            store.save(&state)?;
            Ok(json!({ "removed": name }))
        }
        "add_findings" => {
            let found = match (args.get("findings"), text(args, "text")) {
                (Some(list), _) if list.is_array() => crate::findings::parse(&list.to_string())?,
                (_, Some(text)) => crate::findings::parse(&text)?,
                _ => return Err(Error::new("Give findings, a list, or text, the review's own words.")),
            };
            let i = match (text(args, "review"), text(args, "folder")) {
                (Some(r), _) => state.find(&r)?,
                (None, Some(folder)) => match state.containing(std::path::Path::new(&folder)) {
                    Some(i) => i,
                    None => {
                        let i = review::local(&mut state, std::path::Path::new(&folder), None, false)?;
                        let review = &mut state.reviews[i];
                        if review.title.is_none() {
                            review.title = review.branch.clone();
                        }
                        i
                    }
                },
                (None, None) => return Err(Error::new("Name the review, or give the folder of the repository.")),
            };
            let report = crate::findings::add(&mut state, i, found, &author(), meta(args)?)?;
            store.save(&state)?;
            Ok(report)
        }
        "add_comment" => {
            let i = state.find(&need(args, "review")?)?;
            let root = state.reviews[i].path.clone();
            let line = args.get("line").and_then(Value::as_u64).unwrap_or(0) as u32;
            let end = args.get("end_line").and_then(Value::as_u64).unwrap_or(0) as u32;
            let side = if text(args, "side").as_deref() == Some("base") {
                Side::Base
            } else {
                Side::Head
            };
            let body = need(args, "body")?;
            let id = match args.get("reply_to").and_then(Value::as_u64) {
                Some(id) => {
                    comments::reply(&mut state, i, id, author(), body, meta(args)?)?;
                    id
                }
                None => {
                    let path = need(args, "path")?;
                    comments::add(
                        &mut state,
                        i,
                        comments::New {
                            // Relative to the review, whatever folder rb runs in.
                            path: if std::path::Path::new(&path).is_absolute() {
                                path
                            } else {
                                root.join(&path).to_string_lossy().into_owned()
                            },
                            line: end.max(line),
                            from: (end > line).then_some(line),
                            side,
                            author: author(),
                            body,
                            suggested: args.get("self_review").and_then(Value::as_bool).unwrap_or(false),
                            note: false,
                            meta: meta(args)?,
                        },
                    )?
                }
            };
            store.save(&state)?;
            Ok(json!({ "id": id }))
        }
        "list_context" => {
            let i = state.find(&need(args, "review")?)?;
            Ok(json!({ "review": state.reviews[i].name, "context": crate::context::list(&state.reviews[i]) }))
        }
        "add_context" => {
            let i = state.find(&need(args, "review")?)?;
            let kind = crate::context::kind(&need(args, "kind")?)?;
            let id = crate::context::add(
                &mut state,
                i,
                crate::context::New {
                    kind,
                    target: text(args, "target"),
                    title: text(args, "title"),
                    body: text(args, "body"),
                    author: author(),
                },
            )?;
            store.save(&state)?;
            Ok(json!({ "id": id }))
        }
        "remove_context" => {
            let i = state.find(&need(args, "review")?)?;
            let id = args
                .get("id")
                .and_then(Value::as_u64)
                .ok_or_else(|| Error::new("Which item? list_context gives ids."))?;
            crate::context::remove(&mut state, i, id)?;
            store.save(&state)?;
            Ok(json!({ "removed": id }))
        }
        "list_comments"
            if text(args, "review").is_none() && (text(args, "filter").is_some() || args.get("order").is_some()) =>
        {
            let query = text(args, "filter").unwrap_or_default();
            let (order, _) = crate::lists::order_numbers(&state, &order_words(args));
            let order: Vec<String> = order.iter().map(u64::to_string).collect();
            Ok(crate::conversations::page(&state, &query, &order.join(",")))
        }
        "list_comments" => {
            let i = state.find(&need(args, "review")?)?;
            let all = args.get("all").and_then(Value::as_bool).unwrap_or(false);
            Ok(json!({ "review": state.reviews[i].name, "comments": comments::list(&state.reviews[i], all) }))
        }
        "pull_comments" => {
            let i = state.find(&need(args, "review")?)?;
            let review = &state.reviews[i];
            Ok(json!({
                "review": review.name,
                "folder": review.path,
                "prompt": comments::prompt(review),
                "comments": comments::pulled(review),
            }))
        }
        "self_review" => {
            let i = state.find(&need(args, "review")?)?;
            let review = &state.reviews[i];
            Ok(json!({
                "review": review.name,
                "folder": review.path,
                "prompt": comments::self_review_prompt(review),
            }))
        }
        "resolve_comment" => {
            let i = state.find(&need(args, "review")?)?;
            let id = args
                .get("id")
                .and_then(Value::as_u64)
                .ok_or_else(|| Error::new("Give id."))?;
            let resolved = args.get("resolved").and_then(Value::as_bool).unwrap_or(true);
            let reason = match (resolved, text(args, "reason")) {
                (false, _) => None,
                (true, Some(body)) => Some(comments::Reason {
                    author: author(),
                    body,
                    meta: meta(args)?,
                }),
                (true, None) => {
                    return Err(Error::new(
                        "Give reason: a sentence saying why it's resolved, what you changed or why it no longer applies. It goes on the thread for the person.",
                    ));
                }
            };
            comments::resolve(&mut state, i, &[id], resolved, reason)?;
            store.save(&state)?;
            Ok(json!({ "id": id, "resolved": resolved }))
        }
        "list_hunks" => {
            let i = state.find(&need(args, "review")?)?;
            let missing = args.get("missing").and_then(Value::as_bool).unwrap_or(false);
            crate::annotations::list(&state.reviews[i], missing)
        }
        "annotate" => {
            let i = state.find(&need(args, "review")?)?;
            let root = state.reviews[i].path.clone();
            let path = need(args, "path")?;
            let line = args.get("line").and_then(Value::as_u64).unwrap_or(0) as u32;
            let end = args.get("end_line").and_then(Value::as_u64).unwrap_or(line as u64) as u32;
            let side = match text(args, "side").as_deref() {
                Some("base") => Side::Base,
                Some("head") | None => Side::Head,
                Some(other) => return Err(Error::new(format!("side is head or base, not {other}."))),
            };
            let (id, outcome) = crate::annotations::add(
                &mut state,
                i,
                crate::annotations::New {
                    path: if std::path::Path::new(&path).is_absolute() {
                        path
                    } else {
                        root.join(&path).to_string_lossy().into_owned()
                    },
                    side,
                    from: line,
                    line: end,
                    what: need(args, "what")?,
                    why: text(args, "why").unwrap_or_default(),
                    source: text(args, "source"),
                    author: author(),
                    meta: meta(args)?,
                },
            )?;
            store.save(&state)?;
            Ok(json!({ "id": id, "outcome": outcome.word() }))
        }
        "remove_annotations" => {
            let i = state.find(&need(args, "review")?)?;
            let ids: Option<Vec<u64>> = args
                .get("ids")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_u64).collect());
            if ids.is_none() && args.get("all").and_then(Value::as_bool) != Some(true) {
                return Err(Error::new(
                    "Give ids, or all: true to take every unanswered hunk note off.",
                ));
            }
            let removed = crate::annotations::remove(&mut state, i, ids.as_deref());
            store.save(&state)?;
            Ok(json!({ "removed": removed }))
        }
        "list_sessions" => {
            let i = state.find(&need(args, "review")?)?;
            let r = &state.reviews[i];
            Ok(json!({ "review": r.name, "number": r.number, "sessions": crate::sessions::list(r) }))
        }
        other => Err(Error::new(format!("rb has no tool called {other}."))),
    }
}

/// The tool call's `meta`, or the agent's environment when it gave none.
fn meta(args: &Value) -> Result<Option<Meta>, Error> {
    match Meta::from_json(args.get("meta"))? {
        Some(meta) => Ok(Some(meta)),
        None => Meta::from_cli(&[]),
    }
}

fn tools() -> Value {
    let meta = json!({
        "type": "object",
        "description": "Optional, but strongly encouraged. Your agent session, so the person can trace this back to it and resume it: session (your session id), and tool, model, cwd, branch, link, resume (the command that resumes the session) or any other key, as strings. Pass the same session on every call.",
        "properties": {
            "session": { "type": "string" },
            "tool": { "type": "string" },
            "model": { "type": "string" },
            "cwd": { "type": "string" },
            "branch": { "type": "string" },
            "link": { "type": "string" },
            "resume": { "type": "string" }
        },
        "additionalProperties": { "type": "string" }
    });
    let filter_help = "Filter words, as rb web's search bar takes them: is:open, is:closed, is:archived, is:self, is:external, is:pending, repo:owner/name, number:11,12, session:ID, a tag as key:value such as jira:SYNC-412, or a bare word. Keys and values ignore case.";
    let kind_schema = json!({ "type": "string", "enum": ["self", "external"], "description": "Which list it goes in: self for the person's own change, external for one someone asked them to review. A pull request checked out is external, and a submitted change self, unless said." });
    let tags_schema = json!({ "type": "array", "items": { "type": "string" }, "description": "Tags as key:value, such as jira:SYNC-412." });
    let mut submit = json!({
        "path": { "type": "string", "description": "A folder in the repository." },
        "title": { "type": "string", "description": "What is true once this is merged, in under 70 characters." },
        "base": { "type": "string", "description": "The branch it would merge into. Default: origin's default branch." },
        "author": { "type": "string", "description": "Who's opening it, such as Claude." },
        "kind": kind_schema,
        "tags": tags_schema,
        "meta": meta
    });
    for s in &description::SECTIONS {
        submit[s.field] = json!({ "type": "string", "description": s.help });
    }
    let review = json!({ "type": "string", "description": "The review: rb's number for it (7 or #7, as in its link localhost:7420/pull/7), owner/repo#12 for a GitHub pull request, a local review's name, or a path in its folder." });
    json!([
        {
            "name": "checkout_pr",
            "title": "Check a pull request out",
            "description": "Fetch a pull request into its own folder, or bring it up to date, and list the files it changed. Returns the folder's path.",
            "inputSchema": { "type": "object", "required": ["pr"], "properties": {
                "pr": { "type": "string", "description": "Its number, owner/repo#number or its address." },
                "repo": { "type": "string", "description": "owner/name, when pr is only a number." },
                "remote": { "type": "string", "description": "Clone from this address instead of GitHub's HTTPS one." },
                "base": { "type": "string", "description": "Compare with this branch instead of the one it merges into." },
                "kb": { "type": "string", "description": "A Knowledge Base note to attach the pull request to, when kb is installed." },
                "show_deleted": { "type": "boolean", "description": "Write deleted files back read-only so editors show them. Default true." },
                "kind": kind_schema,
                "tags": tags_schema
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": true }
        },
        {
            "name": "review_local",
            "title": "Review a local repository",
            "description": "Review a repository already on this computer against a branch: what its commits and working tree changed since.",
            "inputSchema": { "type": "object", "required": ["path"], "properties": {
                "path": { "type": "string", "description": "A folder in the repository." },
                "base": { "type": "string", "description": "The branch or commit to compare with. Default: origin's default branch." }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "submit_pull_request",
            "title": "Open a pull request in rb",
            "description": format!("Open your change for review in rb, like a pull request: what the repository's branch changed since its base, with a title and a description in sections, each a field in Markdown. To open one, what, why, approach and tested are needed. It gets a number and shows in rb web under Pull requests. Call it again to update it: sections you leave out stay as they are. Returns its link, such as http://localhost:7420/pull/7: give that link to the person so they can open it. Pass meta with your session id: optional, but strongly encouraged, so the person can trace this back to your session. {}", description::RULES),
            "inputSchema": { "type": "object", "required": ["path", "title"], "properties": submit },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "review_link",
            "title": "Link to a review or a list",
            "description": "The link that opens a review in rb web, or one file of it at a line, for you to give the person whenever you mention the review or a comment. With reviews (several) or filter, one link to a list of them, such as every review you just added: give that link to the person so they can see them together.",
            "inputSchema": { "type": "object", "properties": {
                "review": review,
                "path": { "type": "string", "description": "A file in the review, relative to its folder." },
                "line": { "type": "integer", "description": "A line in that file." },
                "reviews": { "type": "array", "items": { "type": "string" }, "description": "Several reviews, for one link to a list of them." },
                "filter": { "type": "string", "description": filter_help },
                "repo": { "type": "string", "description": "Keep the list to one repository: owner/name, or local/folder." },
                "comments": { "type": "boolean", "description": "A link to every conversation in those reviews as one list, grouped by review with each diff hunk, instead of the reviews." },
                "order": { "type": "array", "items": { "type": ["integer", "string"] }, "description": "Put the list's reviews in this order, by number or name. Ones it leaves out follow in the usual order, and ones that aren't there are skipped, so a wrong entry never hides a review." }
            }},
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "list_reviews",
            "title": "List reviews",
            "description": "Reviews with their folder, list (self or external), tags, stack and how many files are left to review: every one, or those a filter keeps.",
            "inputSchema": { "type": "object", "properties": {
                "filter": { "type": "string", "description": filter_help }
            }},
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "tag_review",
            "title": "Tag a review",
            "description": "Add tags to a review as key:value, such as jira:SYNC-412 or kb:Rate limiting, or take them off with remove. Use them to say what the review is about, so the person can filter by ticket, note or anything else. Keys and values ignore case, and a tag it has already isn't added again. Pass meta with your session id, so the person sees which session added it.",
            "inputSchema": { "type": "object", "required": ["review"], "properties": {
                "review": review,
                "tags": { "type": "array", "items": { "type": "string" }, "description": "Tags to add, as key:value." },
                "remove": { "type": "array", "items": { "type": "string" }, "description": "Tags to take off, as key:value; key: alone takes every one with that key." },
                "author": { "type": "string", "description": "Who's tagging, such as Claude." },
                "meta": meta
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "archive_review",
            "title": "Archive a review",
            "description": "Put a review away in rb's Archived, or bring it back with undo. Nothing changes on GitHub.",
            "inputSchema": { "type": "object", "required": ["review"], "properties": {
                "review": review,
                "undo": { "type": "boolean", "description": "Bring it back instead." }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "review_status",
            "title": "Changed files",
            "description": "The files a review changed: modified, added, deleted or renamed, and whether each is marked as seen.",
            "inputSchema": { "type": "object", "required": ["review"], "properties": {
                "review": review,
                "all": { "type": "boolean", "description": "Include files marked as seen." }
            }},
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "base_file",
            "title": "A file at the base",
            "description": "What a file held at the base, before the changes: compare it with the file in the review's folder, or read a deleted file.",
            "inputSchema": { "type": "object", "required": ["review", "path"], "properties": {
                "review": review,
                "path": { "type": "string", "description": "The file, relative to the review's folder." }
            }},
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "mark_seen",
            "title": "Mark files as seen",
            "description": "Mark files as reviewed, which takes their colour off in the editor. With no paths, every file. A folder marks what's in it.",
            "inputSchema": { "type": "object", "required": ["review"], "properties": {
                "review": review,
                "paths": { "type": "array", "items": { "type": "string" } },
                "undo": { "type": "boolean", "description": "Mark them as not seen again." }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "add_comment",
            "title": "Comment on a line",
            "description": "Leave a comment on a line of a changed file, or on several with end_line, or reply to a comment. The person sees it on that line in their editor and in rb web, with your name. Pass meta with your session id: optional, but strongly encouraged, so the person can trace this back to your session.",
            "inputSchema": { "type": "object", "required": ["review", "body"], "properties": {
                "review": review,
                "path": { "type": "string", "description": "The file, relative to the review's folder. Not needed for a reply." },
                "line": { "type": "integer", "minimum": 1, "description": "The line, counted from 1, in the file as it is now; the first line for a comment on several. Not needed for a reply." },
                "end_line": { "type": "integer", "minimum": 1, "description": "The last line, for a comment on several lines." },
                "side": { "type": "string", "enum": ["head", "base"], "description": "base for a line the change removed, counted in base_file's text. Default head." },
                "body": { "type": "string", "description": "The comment, in Markdown." },
                "reply_to": { "type": "integer", "description": "A comment's id, to reply to it instead." },
                "self_review": { "type": "boolean", "description": "true when you're reviewing your own change: the person accepts or dismisses the comment, and pull_comments gives it back once they accept or answer it." },
                "meta": meta
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false }
        },
        {
            "name": "add_findings",
            "title": "Put a review's findings on their lines",
            "description": "Put what another review found on its lines in rb, all at once, as comments from a self-review: the person accepts, dismisses or answers each. Use it after any review, yours or another tool's, without reviewing again. A finding with no file or line, or one whose line isn't there, goes on the review itself. Calling it again adds only what's new, so it's safe to repeat. Nothing goes to GitHub. Pass meta with your session id: optional, but strongly encouraged.",
            "inputSchema": { "type": "object", "properties": {
                "review": { "type": "string", "description": "The review, by number or name. Or give folder instead." },
                "folder": { "type": "string", "description": "The repository's folder, when you don't know the review: rb uses its review, or makes one for what its branch changed." },
                "findings": { "type": "array", "description": "The findings.", "items": { "type": "object", "properties": {
                    "file": { "type": "string", "description": "Relative to the repository's top." },
                    "line": { "type": "integer", "minimum": 1, "description": "The line in the file as it is now; the last line for several." },
                    "start_line": { "type": "integer", "minimum": 1, "description": "The first line, for several." },
                    "side": { "type": "string", "enum": ["head", "base"], "description": "base for a line the change removed." },
                    "severity": { "type": "string" },
                    "title": { "type": "string" },
                    "body": { "type": "string", "description": "What was found, in Markdown." },
                    "suggestion": { "type": "string" }
                }}},
                "text": { "type": "string", "description": "Instead of findings: the review's own words, with lines like src/main.rs:12: text." },
                "meta": meta
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "list_context",
            "title": "What the review is about",
            "description": "The pull request's description and the Knowledge Base notes, links, files and notes attached to the review, with ids. pull_comments includes them too.",
            "inputSchema": { "type": "object", "required": ["review"], "properties": { "review": review }},
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "add_context",
            "title": "Attach context to a review",
            "description": "Attach something the reviewer should read with the code: a Knowledge Base note, a link, a file in the review, or a note in Markdown you write, such as a summary of the change. The person sees it in About this review in rb web, with your name.",
            "inputSchema": { "type": "object", "required": ["review", "kind"], "properties": {
                "review": review,
                "kind": { "type": "string", "enum": ["kb", "url", "file", "note"] },
                "target": { "type": "string", "description": "The Knowledge Base note's title or id, the URL, or the file relative to the review's folder. Not for a note." },
                "title": { "type": "string" },
                "body": { "type": "string", "description": "Markdown: the note itself, or a few words about a link or file." }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false }
        },
        {
            "name": "remove_context",
            "title": "Take context off a review",
            "description": "Take an attached item off a review, by its id from list_context.",
            "inputSchema": { "type": "object", "required": ["review", "id"], "properties": {
                "review": review,
                "id": { "type": "integer" }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": true }
        },
        {
            "name": "list_comments",
            "title": "Comments",
            "description": "The review's comments with their replies, each on the line it's on now; resolved ones only with all. Or, with filter instead of review, every conversation in the reviews the filter keeps, such as jira:SYNC-412, grouped by review with each one's diff hunk: unresolved ones unless the filter says is:resolved. With a filter it also takes is:pending, is:posted, is:self-review, author:, session: and path: for the conversations. review_link with comments: true gives the person the same list.",
            "inputSchema": { "type": "object", "properties": {
                "review": review,
                "all": { "type": "boolean", "description": "Include resolved comments." },
                "filter": { "type": "string", "description": filter_help },
                "order": { "type": "array", "items": { "type": ["integer", "string"] }, "description": "With filter, put the reviews in this order, by number or name. Ones it leaves out follow." }
            }},
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "pull_comments",
            "title": "Pull the comments to answer",
            "description": "Use this when the person asks you to pull, fetch or address their review comments or feedback. Returns the open comments with the code around each and what to do: answer the questions, make the changes asked for, and reply on every comment with add_comment and reply_to. Resolve one with resolve_comment only once it's fully handled, with a short reason; leave questions and anything open for the person.",
            "inputSchema": { "type": "object", "required": ["review"], "properties": {
                "review": review
            }},
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "self_review",
            "title": "Review your own change",
            "description": "Use this when the person asks you to review your own work, self-review, or check your change before they read it. Returns what to look for and how to leave each finding as a comment with add_comment and self_review set to true. Don't change code during a self-review.",
            "inputSchema": { "type": "object", "required": ["review"], "properties": {
                "review": review
            }},
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "resolve_comment",
            "title": "Resolve a comment",
            "description": "Resolve a thread once it's fully handled, which marks it resolved where the person sees it, or open it again with resolved false. Give reason: one or two sentences, at most 280 characters, saying clearly why it's resolved, such as what you changed or why it no longer applies. It shows as the thread's last message. Leave questions, disagreements and anything you're unsure of open for the person. Pass meta with your session id: optional, but strongly encouraged.",
            "inputSchema": { "type": "object", "required": ["review", "id"], "properties": {
                "review": review,
                "id": { "type": "integer" },
                "reason": { "type": "string", "maxLength": 280, "description": "Why it's resolved, concisely and clearly. Needed to resolve; not to open it again." },
                "resolved": { "type": "boolean", "description": "false opens it again. Default true." },
                "meta": meta
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "list_hunks",
            "title": "Every hunk, and which still need a note",
            "description": "Every hunk of the review, file by file, as rb web shows them: its lines, the lines its removed side covers on the base and its added side on the head, and the note on each side (its comment id, body, whether it's resolved and how many replies) or null. counts says how many sides are still missing one. why_from has what the change records about why: the title, the description and notes attached to it, and every commit message. annotator names the helper agent and model the person set for writing annotations. Use it before annotating, and again after, to check none is missing.",
            "inputSchema": { "type": "object", "required": ["review"], "properties": {
                "review": review,
                "missing": { "type": "boolean", "description": "Only the hunks that still lack a note on a side." }
            }},
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "annotate",
            "title": "Note what a hunk does and why",
            "description": "Put a note on one side of a hunk: on its removed lines (side base) or its added lines (side head). what says what is true once this part is in, as an outcome, not a retelling of the code. why says why, only from what the change records (its description, a commit message, an attached note or the code's own comments); leave it empty when nothing records it, and rb says so. The note is a comment marked as a note, which the person can answer and resolve; until someone answers it, it needs nobody, pull_comments leaves it out and posting to GitHub leaves it behind. Where that side has a note already, an unanswered one is rewritten and a resolved or answered one is kept (outcome added, updated or kept), so running again adds none twice.",
            "inputSchema": { "type": "object", "required": ["review", "path", "line", "what"], "properties": {
                "review": review,
                "path": { "type": "string", "description": "The file, relative to the review's folder." },
                "side": { "type": "string", "enum": ["head", "base"], "description": "head for the added lines, base for the removed ones. Default head." },
                "line": { "type": "integer", "minimum": 1, "description": "The first line of that side, as list_hunks gives it." },
                "end_line": { "type": "integer", "minimum": 1, "description": "The last line of that side." },
                "what": { "type": "string", "description": "What is true after this part of the change, in a sentence or two." },
                "why": { "type": "string", "description": "Why, from what the change records. Empty when nothing records it." },
                "source": { "type": "string", "description": "Where the why comes from, such as the description, commit 1a2b3c4 or the note Sync retries." },
                "meta": meta
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "remove_annotations",
            "title": "Take annotations off",
            "description": "Take hunk notes nobody has answered off a review: the ids given, such as list_hunks' stale ones, or all of them with all: true. Answered notes are conversations and stay.",
            "inputSchema": { "type": "object", "required": ["review"], "properties": {
                "review": review,
                "ids": { "type": "array", "items": { "type": "integer" } },
                "all": { "type": "boolean" }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": true }
        },
        {
            "name": "list_sessions",
            "title": "Agent sessions on a review",
            "description": "The agent sessions that worked on a review, from the meta they passed: each session's id, agent, tool, model, folder, link and what it did.",
            "inputSchema": { "type": "object", "required": ["review"], "properties": {
                "review": review
            }},
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "remove_review",
            "title": "Remove a review",
            "description": "Delete a pull request's folder and what rb fetched for it, or only rb's marks for a local repository. Changes made in a pull request's folder are lost.",
            "inputSchema": { "type": "object", "required": ["review"], "properties": { "review": review } },
            "annotations": { "readOnlyHint": false, "destructiveHint": true }
        }
    ])
}

/// An order's words, from a list of numbers or names, or one string.
fn order_words(args: &Value) -> Vec<String> {
    match args.get("order") {
        Some(Value::Array(list)) => list
            .iter()
            .map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))
            .collect(),
        Some(Value::String(one)) => vec![one.clone()],
        _ => Vec::new(),
    }
}
