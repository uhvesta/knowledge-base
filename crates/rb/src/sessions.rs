//! Agent sessions: what an agent says about the session it works in, kept on
//! each thing it does in a review, so the person can trace a comment, commit
//! or review back to it and resume it. All optional, and kept only on this
//! computer with the review.
//!
//! An agent passes it three ways, the first found winning per field:
//! `--meta key=value` on a command, `RB_AGENT_SESSION` and `RB_AGENT_META`
//! in its environment, or a `meta` object on an MCP tool.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::Error;
use crate::store::{Meta, Push, Review};

/// The environment variable that holds the agent's session id.
pub const SESSION_VAR: &str = "RB_AGENT_SESSION";
/// The environment variable that holds more tags, as `key=value,key=value`.
pub const META_VAR: &str = "RB_AGENT_META";

/// The help's footer for every command that writes, and what the skill and
/// MCP descriptions say, so an agent reads the same thing everywhere.
pub const HELP: &str = "Agent session (optional, strongly encouraged):\n  \
    RB_AGENT_SESSION  Your session id. Set it once and every rb command is tagged with it\n  \
    RB_AGENT_META     More tags as key=value,key=value: tool, model, link, resume\n  \
    e.g. export RB_AGENT_SESSION=cse_01AbCdEf9Kq2RtUv7Wx\n\n\
    The person sees the session on what you did, copies its id and resumes it.";

impl Meta {
    pub fn is_empty(&self) -> bool {
        *self == Meta::default()
    }

    /// Sets one tag: a known field, or an extra one.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), Error> {
        let key = key.trim().to_lowercase();
        let value = value.trim().to_string();
        if key.is_empty() {
            return Err(Error::new("A tag needs a name before its =, like session=ID."));
        }
        if value.is_empty() {
            return Ok(());
        }
        if value.chars().count() > 500 {
            return Err(Error::new(format!("The {key} tag is longer than 500 characters.")));
        }
        let slot = match key.as_str() {
            "session" | "id" => &mut self.session,
            "tool" | "agent" => &mut self.tool,
            "model" => &mut self.model,
            "cwd" | "folder" => &mut self.cwd,
            "branch" => &mut self.branch,
            "link" | "url" => &mut self.link,
            "resume" => &mut self.resume,
            _ => {
                if self.extra.len() >= 20 && !self.extra.contains_key(&key) {
                    return Err(Error::new("At most 20 extra tags."));
                }
                self.extra.insert(key, value);
                return Ok(());
            }
        };
        *slot = Some(value);
        Ok(())
    }

    /// Fills in what this has nothing for from another.
    fn or(mut self, other: &Meta) -> Meta {
        let fill = |a: &mut Option<String>, b: &Option<String>| {
            if a.is_none() {
                a.clone_from(b);
            }
        };
        fill(&mut self.session, &other.session);
        fill(&mut self.tool, &other.tool);
        fill(&mut self.model, &other.model);
        fill(&mut self.cwd, &other.cwd);
        fill(&mut self.branch, &other.branch);
        fill(&mut self.link, &other.link);
        fill(&mut self.resume, &other.resume);
        for (k, v) in &other.extra {
            self.extra.entry(k.clone()).or_insert_with(|| v.clone());
        }
        self
    }

    /// The tags from `--meta key=value` flags, then the environment. None
    /// when nothing was given, so nothing is stored.
    pub fn from_cli(flags: &[String]) -> Result<Option<Meta>, Error> {
        let mut given = Meta::default();
        for flag in flags {
            let (key, value) = flag
                .split_once('=')
                .ok_or_else(|| Error::new(format!("--meta {flag} isn't key=value, like session=ID.")))?;
            given.set(key, value)?;
        }
        let mut env = Meta::default();
        if let Ok(session) = std::env::var(SESSION_VAR) {
            env.set("session", &session)?;
        }
        if let Ok(more) = std::env::var(META_VAR) {
            for pair in more.split(',').filter(|p| !p.trim().is_empty()) {
                let (key, value) = pair
                    .split_once('=')
                    .ok_or_else(|| Error::new(format!("{META_VAR} has {pair}, which isn't key=value.")))?;
                env.set(key, value)?;
            }
        }
        let meta = given.or(&env);
        Ok(meta.finish())
    }

    /// The tags in an MCP tool's or the page's `meta` object.
    pub fn from_json(value: Option<&Value>) -> Result<Option<Meta>, Error> {
        let Some(value) = value.filter(|v| !v.is_null()) else {
            return Ok(None);
        };
        let Some(object) = value.as_object() else {
            return Err(Error::new("meta is an object of strings, like {\"session\": \"ID\"}."));
        };
        let mut meta = Meta::default();
        for (key, value) in object {
            let text = match value {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                Value::Null => continue,
                _ => return Err(Error::new(format!("meta.{key} should be a string."))),
            };
            meta.set(key, &text)?;
        }
        Ok(meta.finish())
    }

    /// With the folder filled in when a session is named, since resuming a
    /// session usually starts in its folder.
    fn finish(mut self) -> Option<Meta> {
        if self.is_empty() {
            return None;
        }
        if self.session.is_some()
            && self.cwd.is_none()
            && let Ok(here) = std::env::current_dir()
        {
            self.cwd = Some(here.display().to_string());
        }
        Some(self)
    }
}

/// A session id short enough for a chip: its first 9 and last 3
/// characters.
pub fn short(id: &str) -> String {
    let chars: Vec<char> = id.chars().collect();
    if chars.len() <= 14 {
        return id.to_string();
    }
    let head: String = chars[..9].iter().collect();
    let tail: String = chars[chars.len() - 3..].iter().collect();
    format!("{head}…{tail}")
}

/// Notes what a `rb submit` brought: the session that opened the review, or
/// the commits a later submit added.
pub fn record_submit(review: &mut Review, author: &str, meta: Option<Meta>, commits: &[String]) {
    let Some(meta) = meta else {
        return;
    };
    let first = review.opened_meta.is_none() && review.pushes.is_empty();
    if first {
        review.opened_meta = Some(meta.clone());
    }
    let known: std::collections::HashSet<&String> = review.pushes.iter().flat_map(|p| &p.commits).collect();
    let fresh: Vec<String> = commits.iter().filter(|c| !known.contains(c)).cloned().collect();
    if fresh.is_empty() && !first {
        return;
    }
    review.pushes.push(Push {
        author: author.to_string(),
        at: crate::comments::now(),
        commits: fresh,
        meta,
    });
}

/// One thing a session did in a review.
struct Event {
    kind: &'static str,
    at: u64,
    author: String,
    what: Value,
}

/// The sessions that touched a review, each with what it did, oldest first.
pub fn list(review: &Review) -> Vec<Value> {
    let mut by: BTreeMap<String, (Meta, Vec<Event>)> = BTreeMap::new();
    let mut add = |meta: &Option<Meta>, event: Event| {
        let Some(meta) = meta else { return };
        let Some(id) = meta.session.clone() else { return };
        let entry = by.entry(id).or_insert_with(|| (Meta::default(), Vec::new()));
        // Later tags win, as the agent may learn more as it goes.
        entry.0 = meta.clone().or(&entry.0);
        entry.1.push(event);
    };
    add(
        &review.opened_meta,
        Event {
            kind: "open",
            at: review.opened_at,
            author: review.opened_by.clone().unwrap_or_default(),
            what: json!({}),
        },
    );
    for push in &review.pushes {
        if push.commits.is_empty() {
            continue;
        }
        add(
            &Some(push.meta.clone()),
            Event {
                kind: "push",
                at: push.at,
                author: push.author.clone(),
                what: json!({ "commits": push.commits }),
            },
        );
    }
    for c in &review.comments {
        add(
            &c.meta,
            Event {
                kind: "comment",
                at: c.at,
                author: c.author.clone(),
                what: json!({ "comment": c.id, "path": c.path, "line": c.line }),
            },
        );
        for (n, r) in c.replies.iter().enumerate() {
            add(
                &r.meta,
                Event {
                    kind: if r.resolves { "resolve" } else { "reply" },
                    at: r.at,
                    author: r.author.clone(),
                    what: json!({ "comment": c.id, "reply": n, "body": r.resolves.then_some(&r.body) }),
                },
            );
        }
    }
    let mut out: Vec<Value> = by
        .into_iter()
        .map(|(id, (meta, mut events))| {
            events.sort_by_key(|e| e.at);
            let count = |kind: &str| events.iter().filter(|e| e.kind == kind).count();
            let commits: Vec<&Value> = events
                .iter()
                .filter(|e| e.kind == "push")
                .flat_map(|e| e.what["commits"].as_array().into_iter().flatten())
                .collect();
            let agent = events
                .iter()
                .rev()
                .map(|e| e.author.as_str())
                .find(|a| !a.is_empty())
                .unwrap_or_default();
            json!({
                "id": id,
                "short": short(&id),
                "agent": agent,
                "meta": meta,
                "first_seen": events.first().map(|e| e.at),
                "last_seen": events.last().map(|e| e.at),
                "opened": count("open") > 0,
                "commits": commits,
                "comments": count("comment"),
                "replies": count("reply"),
                "resolved": count("resolve"),
                "events": events.iter().map(|e| {
                    let mut v = e.what.clone();
                    v["kind"] = json!(e.kind);
                    v["at"] = json!(e.at);
                    v["author"] = json!(e.author);
                    v
                }).collect::<Vec<_>>(),
            })
        })
        .collect();
    out.sort_by_key(|s| s["first_seen"].as_u64().unwrap_or(0));
    out
}

/// What a session did, in a few words: "opened, 2 commits, 3 comments".
pub fn summary(session: &Value) -> String {
    let mut parts = Vec::new();
    if session["opened"] == true {
        parts.push("opened".to_string());
    }
    let n = |key: &str| match key {
        "commits" => session[key].as_array().map_or(0, Vec::len),
        _ => session[key].as_u64().unwrap_or(0) as usize,
    };
    for (key, one, many) in [
        ("commits", "commit", "commits"),
        ("comments", "comment", "comments"),
        ("replies", "reply", "replies"),
        ("resolved", "resolve", "resolves"),
    ] {
        match n(key) {
            0 => {}
            1 => parts.push(format!("1 {one}")),
            k => parts.push(format!("{k} {many}")),
        }
    }
    parts.join(", ")
}

/// Takes the session tags off a review: one session's, or every one.
/// Returns how many things lost their tag.
pub fn untag(review: &mut Review, session: Option<&str>) -> usize {
    let matches = |meta: &Option<Meta>| match (meta, session) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(m), Some(id)) => m.session.as_deref() == Some(id),
    };
    let mut count = 0;
    if matches(&review.opened_meta) {
        review.opened_meta = None;
        count += 1;
    }
    let before = review.pushes.len();
    review.pushes.retain(|p| !matches(&Some(p.meta.clone())));
    count += before - review.pushes.len();
    for c in &mut review.comments {
        if matches(&c.meta) {
            c.meta = None;
            count += 1;
        }
        for r in &mut c.replies {
            if matches(&r.meta) {
                r.meta = None;
                count += 1;
            }
        }
    }
    count
}

/// Whether a session touched a review, for `rb ls --session`. A prefix
/// of the id is enough.
pub fn touched(review: &Review, session: &str) -> bool {
    list(review)
        .iter()
        .any(|s| s["id"].as_str().is_some_and(|id| id.starts_with(session)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_go_to_their_fields_and_the_rest_are_extra() {
        let mut meta = Meta::default();
        meta.set("session", "abc").unwrap();
        meta.set("Model", "opus").unwrap();
        meta.set("task", "SYNC-118").unwrap();
        meta.set("link", "").unwrap();
        assert_eq!(meta.session.as_deref(), Some("abc"));
        assert_eq!(meta.model.as_deref(), Some("opus"));
        assert_eq!(meta.extra["task"], "SYNC-118");
        assert_eq!(meta.link, None, "an empty value is left out");
        assert!(meta.set("", "x").is_err());
    }

    #[test]
    fn ids_shorten_for_chips() {
        assert_eq!(short("cse_01AbCdEf9Kq2RtUv7Wx"), "cse_01AbC…7Wx");
        assert_eq!(short("bc-4e1f9a2c"), "bc-4e1f9a2c");
    }

    #[test]
    fn json_meta_takes_strings_and_refuses_the_rest() {
        let meta = Meta::from_json(Some(&json!({ "session": "s1", "tool": "Claude Code" })))
            .unwrap()
            .unwrap();
        assert_eq!(meta.tool.as_deref(), Some("Claude Code"));
        assert!(meta.cwd.is_some(), "the folder is filled in");
        assert!(Meta::from_json(Some(&json!({ "session": ["x"] }))).is_err());
        assert!(Meta::from_json(Some(&json!({}))).unwrap().is_none());
        assert!(Meta::from_json(None).unwrap().is_none());
    }
}
