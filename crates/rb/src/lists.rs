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
/// branches merge into each other, and below and above it the stacks in
/// other repositories it waits on or that wait on it. Each layer names its
/// review in rb when there is one.
pub fn stack(state: &State, i: usize) -> Option<Value> {
    let mut here = repo_part(state, i);
    let mut visited = vec![here.repo.clone()];
    let mut below = Vec::new();
    here.waits_on = down(state, &here, &mut visited, &mut below, 0);
    let mut above = Vec::new();
    up(state, &here, &mut visited, &mut above, 0);
    below.reverse();
    let offset: usize = below.iter().map(|p: &Part| p.layers.len()).sum();
    let position = here.current.map(|c| offset + c + 1).unwrap_or(0);
    let github = here.github;
    let parts: Vec<Part> = below.into_iter().chain([here]).chain(above).collect();
    let repos = parts.len();
    let size: usize = parts.iter().map(|p| p.layers.len()).sum();
    if size < 2 {
        return None;
    }
    let trunk = parts[0].trunk.clone();
    let mut layers = Vec::new();
    for part in parts {
        for (n, mut layer) in part.layers.into_iter().enumerate() {
            if repos > 1 {
                layer["repo"] = json!(part.repo);
                if n == 0 {
                    layer["trunk"] = json!(part.trunk);
                }
                if let Some((on, how)) = &part.waits_on {
                    layer["waits_on"] = json!(on);
                    if n == 0 {
                        layer["linked"] = json!(how);
                    }
                }
            }
            layer["position"] = json!(layers.len() + 1);
            layers.push(layer);
        }
    }
    Some(json!({
        "trunk": trunk,
        "position": position,
        "size": size,
        "github": github,
        "repos": repos,
        "layers": layers,
    }))
}

/// One repository's part of a stack, bottom first.
struct Part {
    repo: String,
    trunk: String,
    github: bool,
    layers: Vec<Value>,
    /// Where the review it was made for is in it.
    current: Option<usize>,
    /// The pull request below it, in another repository, that has to merge
    /// first, and what says so.
    waits_on: Option<(String, String)>,
}

/// A review's own repository's stack, or the review alone.
fn repo_part(state: &State, i: usize) -> Part {
    let review = &state.reviews[i];
    let (stack, github) = match &review.stack {
        Some(s) => (s.clone(), true),
        None => match own_stack(state, i) {
            Some(s) => (s, false),
            None => (
                Stack {
                    trunk: base_name(review),
                    layers: vec![Layer {
                        // By pull request on GitHub, by review number in rb.
                        pr: review.pr.unwrap_or(review.number),
                        title: review.title.clone().unwrap_or_default(),
                        branch: review.branch.clone().unwrap_or_default(),
                        state: "open".into(),
                        decision: None,
                    }],
                },
                review.pr.is_some(),
            ),
        },
    };
    let this = review.branch.clone().unwrap_or_default();
    let current = stack.layers.iter().position(|l| l.branch == this);
    let layers = stack
        .layers
        .iter()
        .map(|l| {
            let rb = if github {
                state
                    .reviews
                    .iter()
                    .find(|r| r.repo == review.repo && r.pr == Some(l.pr) && l.pr > 0)
            } else {
                state.reviews.iter().find(|r| r.number == l.pr)
            };
            json!({
                "pr": if github { Some(l.pr) } else { rb.and_then(|r| r.pr) },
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
    Part {
        repo: review.slug(),
        trunk: stack.trunk,
        github,
        layers,
        current,
        waits_on: None,
    }
}

/// The pull requests in other repositories a review says it depends on, as
/// (`owner/repo`, number, what says so): those linked with `rb stack link`,
/// then "Depends on owner/repo#12" lines in its description.
pub fn depends_on(review: &Review) -> Vec<(String, u64, String)> {
    let mut out: Vec<(String, u64, String)> = review
        .depends_on
        .iter()
        .filter_map(|d| parse_ref(d))
        .map(|(repo, n)| (repo, n, "linked in rb".to_string()))
        .collect();
    let description = review
        .context
        .iter()
        .find(|c| c.kind == crate::store::ContextKind::Description)
        .and_then(|c| c.body.as_deref())
        .unwrap_or_default();
    for line in description.lines() {
        let line = line.trim().trim_start_matches(['-', '*', '>', ' ']);
        let Some(rest) = line
            .get(..10)
            .filter(|p| p.eq_ignore_ascii_case("depends on"))
            .map(|_| &line[10..])
        else {
            continue;
        };
        for word in rest
            .split([' ', ',', ';'])
            .map(|w| w.trim_matches([':', '.', '(', ')', '`']))
        {
            if let Some((repo, n)) = parse_ref(word)
                && !out.iter().any(|(r, m, _)| *r == repo && *m == n)
            {
                let at = review.pr.map(|p| format!("#{p}'s")).unwrap_or_else(|| "its".into());
                out.push((repo.clone(), n, format!("Depends on {repo}#{n}, in {at} description")));
            }
        }
    }
    out
}

/// `owner/repo#12`, or a link to the pull request on GitHub.
pub fn parse_ref(text: &str) -> Option<(String, u64)> {
    let text = text.trim();
    let text = text
        .strip_prefix("https://github.com/")
        .map(|t| t.replacen("/pull/", "#", 1))
        .unwrap_or_else(|| text.to_string());
    let (repo, n) = text.split_once('#')?;
    let n: u64 = n.trim_end_matches('/').parse().ok()?;
    let (owner, name) = repo.split_once('/')?;
    let fine = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (fine(owner) && fine(name)).then(|| (repo.to_string(), n))
}

/// The parts below `part`, nearest first: the pull request in another
/// repository its reviews wait on, the layers under that one in its own
/// stack, and so on down. Returns what `part` waits on, and what says so.
fn down(
    state: &State,
    part: &Part,
    visited: &mut Vec<String>,
    out: &mut Vec<Part>,
    depth: usize,
) -> Option<(String, String)> {
    if depth > 4 {
        return None;
    }
    let (repo, pr, how) = part
        .layers
        .iter()
        .filter_map(|l| l["review"].as_u64())
        .filter_map(|n| state.reviews.iter().find(|r| r.number == n))
        .flat_map(depends_on)
        .find(|(repo, _, _)| !visited.contains(repo))?;
    visited.push(repo.clone());
    let at = format!("{repo}#{pr}");
    let mut below = match state.reviews.iter().position(|r| r.slug() == repo && r.pr == Some(pr)) {
        Some(j) => {
            let mut p = repo_part(state, j);
            // Only what it waits on: up to that pull request.
            if let Some(cut) = p.layers.iter().position(|l| l["pr"].as_u64() == Some(pr)) {
                p.layers.truncate(cut + 1);
            }
            p.current = None;
            p
        }
        // Not checked out in rb: only what the link says.
        None => Part {
            repo: repo.clone(),
            trunk: String::new(),
            github: true,
            layers: vec![json!({
                "pr": pr,
                "title": at,
                "branch": "",
                "state": "",
                "decision": null,
                "review": null,
                "pending": 0,
                "url": format!("https://github.com/{repo}/pull/{pr}"),
            })],
            current: None,
            waits_on: None,
        },
    };
    let mut next = Vec::new();
    below.waits_on = down(state, &below, visited, &mut next, depth + 1);
    out.push(below);
    out.extend(next);
    Some((at, how))
}

/// The parts above `part`, nearest first: reviews in other repositories
/// that wait on one of its pull requests, and what waits on those.
fn up(state: &State, part: &Part, visited: &mut Vec<String>, out: &mut Vec<Part>, depth: usize) {
    if depth > 4 {
        return;
    }
    let prs: Vec<u64> = part.layers.iter().filter_map(|l| l["pr"].as_u64()).collect();
    let found = state.reviews.iter().enumerate().find_map(|(k, r)| {
        if visited.contains(&r.slug()) {
            return None;
        }
        depends_on(r)
            .into_iter()
            .find(|(on, n, _)| *on == part.repo && prs.contains(n))
            .map(|(on, n, how)| (k, format!("{on}#{n}"), how))
    });
    let Some((k, at, how)) = found else {
        return;
    };
    let mut above = repo_part(state, k);
    visited.push(above.repo.clone());
    above.current = None;
    above.waits_on = Some((at, how));
    let mut next = Vec::new();
    up(state, &above, visited, &mut next, depth + 1);
    out.push(above);
    out.extend(next);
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
pub(crate) type Hunks = (Vec<(u32, u32)>, Vec<(u32, u32)>);

/// The lines a review comment can go on in each file: those in the diff's
/// hunks, on each side, as GitHub allows.
pub(crate) fn commentable(review: &Review) -> BTreeMap<String, Hunks> {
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
    if merge
        && let Some(across) = stack(state, i)
        && across["repos"].as_u64().unwrap_or(1) > 1
    {
        return merge_in_order(state, &across);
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

/// Merges a stack across repositories up to the review it was made for:
/// each repository's part in turn, the lowest first, through gh stack where
/// a part has more than one pull request, and stops at the first that
/// doesn't merge, so nothing merges before what it waits on.
fn merge_in_order(state: &State, across: &Value) -> Result<String, Error> {
    let upto = across["position"].as_u64().unwrap_or(0) as usize;
    if upto == 0 {
        return Err(Error::new(
            "This review's branch isn't in the stack, so rb can't tell what to merge up to.",
        ));
    }
    let mut parts: Vec<(String, Vec<&Value>)> = Vec::new();
    for layer in across["layers"].as_array().into_iter().flatten().take(upto) {
        let repo = layer["repo"].as_str().unwrap_or_default().to_string();
        match parts.last_mut() {
            Some((r, layers)) if *r == repo => layers.push(layer),
            _ => parts.push((repo, vec![layer])),
        }
    }
    let merged = |l: &&Value| l["state"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("merged"));
    let mut said = String::new();
    for (repo, layers) in parts {
        if layers.iter().all(merged) {
            said.push_str(&format!("{repo}: already merged.\n"));
            continue;
        }
        let top = layers.last().and_then(|l| l["pr"].as_u64()).filter(|n| *n > 0);
        let stop = |why: String| Error::new(format!("{said}Stopped at {repo}, and merged nothing above it: {why}"));
        let Some(top) = top else {
            return Err(stop("it has no pull request on GitHub.".into()));
        };
        let out = if layers.len() > 1 {
            let folder = layers
                .iter()
                .filter_map(|l| l["review"].as_u64())
                .filter_map(|n| state.reviews.iter().find(|r| r.number == n))
                .find(|r| r.stack.is_some())
                .map(|r| r.path.clone());
            match folder {
                Some(folder) => github::stack_merge(&folder, top),
                None => Err(Error::new(format!(
                    "its {} pull requests merge with gh stack, from a review of them in rb, and none is checked out.",
                    layers.len()
                ))),
            }
        } else {
            github::merge_pull(&repo, top)
        };
        if let Err(e) = out {
            return Err(stop(e.to_string()));
        }
        match github::pull(&repo, top) {
            Some(p) if p.merged => said.push_str(&format!("Merged {repo} up to #{top}.\n")),
            _ => {
                return Err(stop(format!(
                    "GitHub hasn't merged #{top} yet, as with a merge queue or checks still running. Merge in order again once it has."
                )));
            }
        }
    }
    Ok(said)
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
    fn depends_on_lines_name_pull_requests_in_other_repositories() {
        let mut r = review(9, "nine", "main");
        r.pr = Some(9);
        crate::context::set_description(
            &mut r,
            Some(
                "İstanbul first.\n- DEPENDS ON acme/api#41, İ and https://github.com/acme/web/pull/3\nDepends onİ x/y#1\nDépends on a/b#2",
            ),
        );
        r.depends_on = vec!["acme/api#41".into()];
        let found = depends_on(&r);
        assert_eq!(
            found
                .iter()
                .map(|(repo, n, _)| format!("{repo}#{n}"))
                .collect::<Vec<_>>(),
            ["acme/api#41", "acme/web#3", "x/y#1"]
        );
        assert_eq!(found[0].2, "linked in rb");
        assert!(found[1].2.contains("in #9's description"));
        assert_eq!(parse_ref("acme/api#x"), None);
        assert_eq!(parse_ref("not a ref"), None);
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
