//! The two lists of reviews, self and external, and what puts a review in
//! one place or another: its tags, archiving and closing, the stack it's
//! in, and posting an external review's comments to GitHub.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::Error;
use crate::github;
use crate::review;
use crate::store::{Closed, Layer, Meta, Review, ReviewKind, Stack, State, Tag, now};

/// What filters read about a review, owned so an [`rb_query::Item`] can
/// borrow it.
pub struct Facts {
    number: u64,
    title: String,
    words: Vec<String>,
    repo: String,
    kind: rb_query::Kind,
    status: rb_query::Status,
    tags: Vec<(String, String)>,
    sessions: Vec<String>,
    author: String,
    pending: bool,
}

impl Facts {
    pub fn of(review: &Review) -> Facts {
        Facts {
            number: review.number,
            title: review.title.clone().unwrap_or_else(|| review.name.clone()),
            words: [Some(review.name.clone()), review.branch.clone()]
                .into_iter()
                .flatten()
                .collect(),
            repo: review.slug(),
            kind: match review.kind() {
                ReviewKind::Own => rb_query::Kind::Own,
                ReviewKind::External => rb_query::Kind::External,
            },
            status: review.status(),
            tags: review.tags.iter().map(|t| (t.key.clone(), t.value.clone())).collect(),
            sessions: crate::sessions::list(review)
                .iter()
                .filter_map(|s| s["id"].as_str().map(String::from))
                .collect(),
            author: review.opened_by.clone().unwrap_or_default(),
            pending: review.pending() > 0,
        }
    }

    pub fn item(&self) -> rb_query::Item<'_> {
        rb_query::Item {
            number: self.number,
            title: &self.title,
            words: self.words.iter().map(String::as_str).collect(),
            repo: &self.repo,
            kind: self.kind,
            status: self.status,
            tags: self.tags.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect(),
            sessions: self.sessions.iter().map(String::as_str).collect(),
            author: &self.author,
            pending: self.pending,
        }
    }
}

/// The reviews a filter keeps, by index, in list order.
pub fn filter(state: &State, query: &str) -> Vec<usize> {
    let query = rb_query::Query::parse(query);
    state
        .reviews
        .iter()
        .enumerate()
        .filter(|(_, r)| query.matches(&Facts::of(r).item()))
        .map(|(i, _)| i)
        .collect()
}

/// An order of reviews as their numbers: each word a review's number or
/// name. Words that name no review come back apart, since an order only
/// sorts and a list's page skips them too.
pub fn order_numbers(state: &State, words: &[String]) -> (Vec<u64>, Vec<String>) {
    let mut out = Vec::new();
    let mut unknown = Vec::new();
    for word in words
        .iter()
        .flat_map(|w| w.split([',', ' ']))
        .map(str::trim)
        .filter(|w| !w.is_empty())
    {
        match state.find(word.trim_start_matches('#')) {
            Ok(i) if !out.contains(&state.reviews[i].number) => out.push(state.reviews[i].number),
            Ok(_) => {}
            Err(_) => unknown.push(word.to_string()),
        }
    }
    (out, unknown)
}

/// Adds and takes off tags. A tag it has already, in any case, isn't added
/// twice. Returns its tags after.
pub fn tag(
    state: &mut State,
    i: usize,
    add: &[String],
    remove: &[String],
    by: &str,
    meta: Option<Meta>,
) -> Result<Vec<Tag>, Error> {
    let add: Vec<(String, String)> = add
        .iter()
        .map(|t| rb_query::parse_tag(t).map_err(Error::new))
        .collect::<Result<_, _>>()?;
    let review = &mut state.reviews[i];
    for word in remove {
        // `jira:` alone takes off every jira tag.
        let (key, value) = match rb_query::split_tag(word.trim()) {
            Some((k, v)) => (k.to_lowercase(), v.trim().trim_matches('"').to_string()),
            None => {
                return Err(Error::new(format!(
                    "Say which tag to take off as key:value, like jira:SYNC-412, not {word:?}."
                )));
            }
        };
        let before = review.tags.len();
        review.tags.retain(|t| {
            !(t.key.eq_ignore_ascii_case(&key)
                && (value.is_empty() || rb_query::same_tag((&t.key, &t.value), (&key, &value))))
        });
        if review.tags.len() == before {
            return Err(Error::new(format!("#{} has no tag {word}.", review.number)));
        }
    }
    for (key, value) in add {
        if review
            .tags
            .iter()
            .any(|t| rb_query::same_tag((&t.key, &t.value), (&key, &value)))
        {
            continue;
        }
        review.tags.push(Tag {
            key,
            value,
            by: by.to_string(),
            at: now(),
            meta: meta.clone(),
        });
    }
    Ok(review.tags.clone())
}

/// Puts a review away in rb, or brings it back. Nothing on GitHub.
pub fn archive(state: &mut State, i: usize, on: bool) {
    state.reviews[i].archived = on.then(now);
}

/// Closes a review, or opens it again. A pull request on GitHub is closed
/// there too, through gh, as you; anything else only in rb.
pub fn close(state: &mut State, i: usize, by: &str, reopen: bool) -> Result<String, Error> {
    let review = &state.reviews[i];
    let github = match (&review.repo, review.pr) {
        (Some(repo), Some(pr)) if !review.local => Some((repo.clone(), pr)),
        _ => None,
    };
    if reopen {
        if let Some((repo, pr)) = &github
            && review.closed.as_ref().is_some_and(|c| c.github && !c.merged)
        {
            github::run(&["pr", "reopen", &pr.to_string(), "--repo", repo], None, None)?;
        }
        state.reviews[i].closed = None;
        return Ok(format!("Opened #{} again.", state.reviews[i].number));
    }
    if let Some((repo, pr)) = &github {
        github::close(repo, *pr)?;
    }
    state.reviews[i].closed = Some(Closed {
        at: now(),
        by: by.to_string(),
        github: github.is_some(),
        merged: false,
    });
    Ok(match github {
        Some((repo, pr)) => format!("Closed {repo}#{pr} on GitHub, and #{} here.", state.reviews[i].number),
        None => format!("Closed #{} in rb.", state.reviews[i].number),
    })
}

/// The branch a review compares with, by name: `main` for
/// `refs/rb/base/main` or `origin/main`.
pub fn base_name(review: &Review) -> String {
    let base = review.base.as_str();
    for prefix in ["refs/rb/base/", "refs/remotes/origin/", "refs/heads/", "origin/"] {
        if let Some(rest) = base.strip_prefix(prefix) {
            return rest.to_string();
        }
    }
    base.to_string()
}

/// The stack a review is in, as the page and `rb stack view` show it:
/// GitHub's, for a pull request in one, or else your own reviews whose
/// branches merge into each other. Each layer names its review in rb when
/// there is one.
pub fn stack(state: &State, i: usize) -> Option<Value> {
    let review = &state.reviews[i];
    let (stack, github) = match &review.stack {
        Some(s) => (s.clone(), true),
        None => (own_stack(state, i)?, false),
    };
    let this = review.branch.clone().unwrap_or_default();
    let position = stack.layers.iter().position(|l| l.branch == this).map_or(0, |p| p + 1);
    let layers: Vec<Value> = stack
        .layers
        .iter()
        .enumerate()
        .map(|(n, l)| {
            let rb = if github {
                state
                    .reviews
                    .iter()
                    .find(|r| r.repo == review.repo && r.pr == Some(l.pr) && l.pr > 0)
            } else {
                state.reviews.iter().find(|r| r.number == l.pr)
            };
            json!({
                "position": n + 1,
                "pr": if github { Some(l.pr) } else { None },
                "title": if l.title.is_empty() { rb.and_then(|r| r.title.clone()).unwrap_or_else(|| l.branch.clone()) } else { l.title.clone() },
                "branch": l.branch,
                "state": l.state,
                "decision": l.decision,
                "review": rb.map(|r| r.number),
                "pending": rb.map(Review::pending).unwrap_or(0),
                "url": match (&review.repo, github) {
                    (Some(repo), true) => Some(format!("https://github.com/{repo}/pull/{}", l.pr)),
                    _ => None,
                },
            })
        })
        .collect();
    Some(json!({
        "trunk": stack.trunk,
        "position": position,
        "size": layers.len(),
        "github": github,
        "layers": layers,
    }))
}

/// Your own reviews in one repository whose branches merge into each
/// other, worked out from their branches and bases.
fn own_stack(state: &State, i: usize) -> Option<Stack> {
    let review = &state.reviews[i];
    let head = review.branch.clone()?;
    let slug = review.slug();
    let list: Vec<Value> = state
        .reviews
        .iter()
        .filter(|r| r.slug() == slug && r.status() == rb_query::Status::Open && r.stack.is_none())
        .filter_map(|r| {
            Some(json!({
                "number": r.number,
                "title": r.title.clone().unwrap_or_default(),
                "headRefName": r.branch.clone()?,
                "baseRefName": base_name(r),
                "state": "OPEN",
            }))
        })
        .collect();
    let stack = github::chain(&list, &head, &base_name(review));
    (stack.layers.len() > 1).then_some(stack)
}

/// Each review's tags, list, place and stack for the page and `--json`,
/// added to what [`review::about_at`] says.
pub fn describe(state: &State, i: usize, about: &mut Value) {
    let review = &state.reviews[i];
    about["kind"] = json!(match review.kind() {
        ReviewKind::Own => "self",
        ReviewKind::External => "external",
    });
    about["slug"] = json!(review.slug());
    about["status"] = json!(review.status().word());
    about["tags"] = json!(review.tags);
    about["archived"] = json!(review.archived);
    about["closed"] = json!(review.closed);
    about["pending"] = json!(review.pending());
    about["stack"] = stack(state, i).unwrap_or(Value::Null);
    about["link"] = json!(review::link_for(review, None));
}

/// Line ranges in a file, on its old side and its new side.
type Hunks = (Vec<(u32, u32)>, Vec<(u32, u32)>);

/// The lines a review comment can go on in each file: those in the diff's
/// hunks, on each side, as GitHub allows.
fn commentable(review: &Review) -> BTreeMap<String, Hunks> {
    let mut out: BTreeMap<String, Hunks> = BTreeMap::new();
    let Ok(base) = review::merge_base(review) else {
        return out;
    };
    let Ok(text) = crate::git::run(&review.path, &["diff", "--no-color", "-U3", &base, "HEAD"]) else {
        return out;
    };
    let mut file = String::new();
    for line in text.lines() {
        if let Some(path) = line.strip_prefix("+++ b/") {
            file = path.to_string();
        } else if line.starts_with("+++ /dev/null") {
            file.clear();
        } else if let Some(rest) = line.strip_prefix("--- a/") {
            if file.is_empty() {
                file = rest.to_string();
            }
        } else if let Some(hunk) = line.strip_prefix("@@ ") {
            // @@ -a,b +c,d @@
            let mut parts = hunk.split_whitespace();
            let old = parts.next().unwrap_or_default().trim_start_matches('-');
            let new = parts.next().unwrap_or_default().trim_start_matches('+');
            let range = |s: &str| {
                let (start, len) = s.split_once(',').unwrap_or((s, "1"));
                let start: u32 = start.parse().unwrap_or(0);
                let len: u32 = len.parse().unwrap_or(1);
                (start, start + len.max(1) - 1)
            };
            let entry = out.entry(file.clone()).or_default();
            entry.0.push(range(old));
            entry.1.push(range(new));
        } else if line.starts_with("diff --git") {
            file.clear();
        }
    }
    out
}

/// Posts an external review's pending comments to its pull request on
/// GitHub, with a summary and a verdict: COMMENT, APPROVE or
/// REQUEST_CHANGES. Comments on lines outside the diff, which GitHub
/// won't take on a line, go in the summary. Hunk notes stay behind unless
/// `notes` asks for them. Returns what was posted.
pub fn post(state: &mut State, i: usize, body: &str, event: &str, notes: bool) -> Result<Value, Error> {
    let review = &state.reviews[i];
    let (Some(repo), Some(pr)) = (review.repo.clone(), review.pr) else {
        return Err(Error::new(format!(
            "#{} isn't a pull request on GitHub, so there's nowhere to post it.",
            review.number
        )));
    };
    if review.kind() != ReviewKind::External {
        return Err(Error::new(format!(
            "#{} is a self review. Posting is for external reviews; `rb kind {} external` moves it.",
            review.number, review.number
        )));
    }
    let event = match event.to_ascii_uppercase().replace('-', "_").as_str() {
        "" | "COMMENT" => "COMMENT",
        "APPROVE" => "APPROVE",
        "REQUEST_CHANGES" | "CHANGES" => "REQUEST_CHANGES",
        other => {
            return Err(Error::new(format!(
                "{other} isn't a verdict: say comment, approve or request-changes."
            )));
        }
    };
    let lines = commentable(review);
    let within = |path: &str, side: crate::store::Side, line: u32| {
        lines.get(path).is_some_and(|(old, new)| {
            let ranges = if side == crate::store::Side::Base { old } else { new };
            ranges.iter().any(|(a, b)| (*a..=*b).contains(&line))
        })
    };
    let mut comments = Vec::new();
    let mut outside = Vec::new();
    let mut ids = Vec::new();
    for c in review
        .comments
        .iter()
        .filter(|c| c.posted.is_none() && !c.resolved && (notes || !c.note))
    {
        let mut text = c.body.clone();
        for r in &c.replies {
            text.push_str(&format!("\n\n**{}:** {}", r.author, r.body));
        }
        let from = c.from.filter(|f| *f < c.line);
        let fits = within(&c.path, c.side, c.line) && from.is_none_or(|f| within(&c.path, c.side, f));
        let side = if c.side == crate::store::Side::Base {
            "LEFT"
        } else {
            "RIGHT"
        };
        if fits {
            let mut one = json!({ "path": c.path, "line": c.line, "side": side, "body": text });
            if let Some(f) = from {
                one["start_line"] = json!(f);
                one["start_side"] = json!(side);
            }
            comments.push(one);
        } else {
            let at = match from {
                Some(f) => format!("{}:{f}-{}", c.path, c.line),
                None => format!("{}:{}", c.path, c.line),
            };
            outside.push(format!("- `{at}`: {}", text.replace('\n', "\n  ")));
        }
        ids.push(c.id);
    }
    let mut summary = body.trim().to_string();
    if !outside.is_empty() {
        if !summary.is_empty() {
            summary.push_str("\n\n");
        }
        summary.push_str("On lines outside the diff:\n\n");
        summary.push_str(&outside.join("\n"));
    }
    if comments.is_empty() && summary.is_empty() && event == "COMMENT" {
        return Err(Error::new(format!(
            "#{} has nothing to post: no pending comments and no summary.",
            review.number
        )));
    }
    let mut request = json!({ "event": event, "comments": comments });
    if !summary.is_empty() {
        request["body"] = json!(summary);
    }
    if let Ok(sha) = crate::git::run(&review.path, &["rev-parse", "HEAD"]) {
        request["commit_id"] = json!(sha.trim());
    }
    let answer = github::post_review(&repo, pr, &request)?;
    let at = now();
    for c in state.reviews[i].comments.iter_mut().filter(|c| ids.contains(&c.id)) {
        c.posted = Some(at);
    }
    Ok(json!({
        "repo": repo,
        "pr": pr,
        "event": event,
        "comments": comments.len(),
        "in_summary": outside.len(),
        "url": answer["html_url"],
    }))
}

/// Your own stack, through `gh stack`: rebase it and push it, or merge it
/// up to this review. Only for a review of yours in a stack on GitHub.
pub fn stack_action(state: &State, i: usize, merge: bool) -> Result<String, Error> {
    let review = &state.reviews[i];
    if review.kind() != ReviewKind::Own {
        return Err(Error::new(
            "Rebasing and merging are for your own stacks. An external review's stack is its author's to change.",
        ));
    }
    let Some(stack) = &review.stack else {
        return Err(Error::new(format!(
            "#{} isn't in a stack of pull requests on GitHub, so there's nothing for gh stack to do.",
            review.number
        )));
    };
    let branch = review.branch.clone().unwrap_or_default();
    let layer: Option<&Layer> = stack.layers.iter().find(|l| l.branch == branch);
    if merge {
        let pr = layer.map(|l| l.pr).filter(|p| *p > 0).ok_or_else(|| {
            Error::new(format!(
                "#{}'s branch has no pull request on GitHub to merge.",
                review.number
            ))
        })?;
        github::stack_merge(&review.path, pr)
    } else {
        github::stack_rebase(&review.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn review(n: u64, branch: &str, base: &str) -> Review {
        Review {
            name: format!("r{n}"),
            number: n,
            path: format!("/tmp/acme-{n}").into(),
            repo: Some("acme/sync".into()),
            branch: Some(branch.into()),
            base: format!("refs/rb/base/{base}"),
            title: Some(format!("Change {n}")),
            ..Review::default()
        }
    }

    #[test]
    fn own_reviews_stack_by_their_branches() {
        let state = State {
            reviews: vec![
                review(6, "copy-config", "main"),
                review(7, "copy-retry", "copy-config"),
                review(8, "other", "main"),
            ],
            last_number: 8,
        };
        let s = stack(&state, 1).unwrap();
        assert_eq!(s["position"], 2);
        assert_eq!(s["size"], 2);
        assert_eq!(s["trunk"], "main");
        assert_eq!(s["layers"][0]["review"], 6);
        assert!(stack(&state, 2).is_none());
    }

    #[test]
    fn tags_ignore_case_and_come_off_by_key() {
        let mut state = State {
            reviews: vec![review(1, "a", "main")],
            last_number: 1,
        };
        tag(
            &mut state,
            0,
            &["Jira:SYNC-412".into(), "kb:Rate limiting".into()],
            &[],
            "me",
            None,
        )
        .unwrap();
        tag(&mut state, 0, &["jira:sync-412".into()], &[], "me", None).unwrap();
        assert_eq!(state.reviews[0].tags.len(), 2);
        assert_eq!(state.reviews[0].tags[0].key, "jira");
        assert_eq!(state.reviews[0].tags[0].value, "SYNC-412");
        assert_eq!(filter(&state, "JIRA:Sync-412"), [0]);
        assert_eq!(filter(&state, "rate"), [0]);
        tag(&mut state, 0, &[], &["jira:".into()], "me", None).unwrap();
        assert_eq!(state.reviews[0].tags.len(), 1);
        assert!(tag(&mut state, 0, &["is:open".into()], &[], "me", None).is_err());
    }
}
