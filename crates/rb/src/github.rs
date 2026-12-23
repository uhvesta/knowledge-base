//! Everything rb asks of or does on GitHub goes through the GitHub CLI,
//! `gh`, on PATH and signed in as you: reading a pull request and the
//! stack it's in, posting a review, closing, and `gh stack` for rebasing
//! and merging your own stacks. rb works without it for everything else.
//! `RB_GH` names another program, for tests; `RB_GITHUB_API=off` skips the
//! reads.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::Error;
use crate::store::{Layer, Stack};

pub struct Pull {
    pub title: String,
    /// The branch it would merge into.
    pub base: String,
    /// Its own branch.
    pub head: String,
    pub url: String,
    /// The description, in Markdown.
    pub body: Option<String>,
    /// Who opened it, by GitHub login.
    pub author: Option<String>,
    /// open or closed.
    pub state: String,
    pub merged: bool,
}

fn program() -> String {
    std::env::var("RB_GH")
        .ok()
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| "gh".into())
}

fn reads_off() -> bool {
    matches!(std::env::var("RB_GITHUB_API").as_deref(), Ok("off") | Ok(""))
}

/// Runs gh, in `dir` if given, with `input` on stdin, and returns what it
/// printed. Its errors say what to do: install gh, or sign in.
pub fn run(args: &[&str], input: Option<&str>, dir: Option<&Path>) -> Result<String, Error> {
    let mut command = Command::new(program());
    command
        .args(args)
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let mut child = command.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::new(
                "rb uses the GitHub CLI for GitHub, and gh isn't on PATH. Install it from https://cli.github.com, then run gh auth login.",
            )
        } else {
            Error::new(format!("Couldn't run gh: {e}"))
        }
    })?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        let _ = stdin.write_all(text.as_bytes());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| Error::new(format!("gh stopped: {e}")))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    if out.status.success() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let lower = stderr.to_lowercase();
    if lower.contains("gh auth login") || lower.contains("not logged in") || lower.contains("authentication required") {
        return Err(Error::new(
            "gh isn't signed in to GitHub. Run gh auth login, then try again.",
        ));
    }
    if args.first() == Some(&"stack") && lower.contains("unknown command") {
        return Err(Error::new(
            "Rebasing and merging a stack use the gh stack extension, which isn't installed. Install it with gh extension install github/gh-stack (it needs gh 2.90 or later).",
        ));
    }
    let what = args.iter().take(2).copied().collect::<Vec<_>>().join(" ");
    let message = if stderr.is_empty() {
        stdout.trim().to_string()
    } else {
        stderr
    };
    Err(Error::new(format!("gh {what} failed: {message}")))
}

/// What GitHub says about a pull request, or nothing when gh can't say.
pub fn pull(repo: &str, number: u64) -> Option<Pull> {
    if reads_off() {
        return None;
    }
    let text = run(&["api", &format!("repos/{repo}/pulls/{number}")], None, None).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let field = |pointer: &str| value.pointer(pointer).and_then(Value::as_str).map(str::to_string);
    Some(Pull {
        title: field("/title")?,
        base: field("/base/ref")?,
        head: field("/head/ref").unwrap_or_default(),
        url: field("/html_url").unwrap_or_else(|| format!("https://github.com/{repo}/pull/{number}")),
        body: field("/body"),
        author: field("/user/login"),
        state: field("/state").unwrap_or_else(|| "open".into()),
        merged: value.pointer("/merged").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// The stack a pull request is in: each one whose branch the next merges
/// into, worked out from the repository's pull requests, so it needs no
/// gh extension. `None` for a pull request on its own.
pub fn stack(repo: &str, head: &str, base: &str) -> Option<Stack> {
    if reads_off() || head.is_empty() {
        return None;
    }
    let text = run(
        &[
            "pr",
            "list",
            "--repo",
            repo,
            "--state",
            "all",
            "--limit",
            "300",
            "--json",
            "number,title,headRefName,baseRefName,state,reviewDecision",
        ],
        None,
        None,
    )
    .ok()?;
    let list: Vec<Value> = serde_json::from_str(&text).ok()?;
    Some(chain(&list, head, base)).filter(|s| s.layers.len() > 1)
}

/// The chain through `head`: down while a branch is another open pull
/// request's, and up while an open one merges into the top.
pub fn chain(list: &[Value], head: &str, base: &str) -> Stack {
    let layer = |v: &Value| Layer {
        pr: v["number"].as_u64().unwrap_or(0),
        title: v["title"].as_str().unwrap_or_default().to_string(),
        branch: v["headRefName"].as_str().unwrap_or_default().to_string(),
        state: v["state"].as_str().unwrap_or("OPEN").to_lowercase(),
        decision: v["reviewDecision"]
            .as_str()
            .filter(|d| !d.is_empty())
            .map(str::to_string),
    };
    let open = |v: &&Value| v["state"].as_str().is_none_or(|s| s.eq_ignore_ascii_case("open"));
    let this = list
        .iter()
        .filter(open)
        .find(|v| v["headRefName"].as_str() == Some(head))
        .or_else(|| list.iter().find(|v| v["headRefName"].as_str() == Some(head)));
    let mut layers = vec![this.map(layer).unwrap_or(Layer {
        branch: head.to_string(),
        state: "open".into(),
        ..Layer::default()
    })];
    let mut seen = vec![head.to_string()];
    // Down to the trunk.
    let mut below = base.to_string();
    while let Some(v) = list
        .iter()
        .filter(open)
        .find(|v| v["headRefName"].as_str() == Some(below.as_str()))
    {
        if seen.contains(&below) {
            break;
        }
        seen.push(below.clone());
        layers.insert(0, layer(v));
        below = v["baseRefName"].as_str().unwrap_or_default().to_string();
    }
    // Up while one merges into the top.
    let mut top = head.to_string();
    loop {
        let mut above: Vec<&Value> = list
            .iter()
            .filter(open)
            .filter(|v| v["baseRefName"].as_str() == Some(top.as_str()))
            .collect();
        above.sort_by_key(|v| v["number"].as_u64().unwrap_or(0));
        let Some(v) = above.first() else { break };
        let next = v["headRefName"].as_str().unwrap_or_default().to_string();
        if seen.contains(&next) {
            break;
        }
        seen.push(next.clone());
        layers.push(layer(v));
        top = next;
    }
    Stack { trunk: below, layers }
}

/// Closes a pull request on GitHub.
pub fn close(repo: &str, number: u64) -> Result<(), Error> {
    run(&["pr", "close", &number.to_string(), "--repo", repo], None, None).map(|_| ())
}

/// Posts a review: its summary, its verdict and its comments.
pub fn post_review(repo: &str, number: u64, review: &Value) -> Result<Value, Error> {
    let text = run(
        &[
            "api",
            "--method",
            "POST",
            &format!("repos/{repo}/pulls/{number}/reviews"),
            "--input",
            "-",
        ],
        Some(&review.to_string()),
        None,
    )?;
    Ok(serde_json::from_str(&text).unwrap_or(json!({})))
}

/// Rebases the stack the checkout's branch is in, and pushes it.
pub fn stack_rebase(dir: &Path) -> Result<String, Error> {
    let mut out = run(&["stack", "rebase"], None, Some(dir))?;
    out.push_str(&run(&["stack", "push"], None, Some(dir))?);
    Ok(out)
}

/// Merges one pull request on GitHub, the way its repository allows:
/// squash when it can, else a merge commit, else a rebase.
pub fn merge_pull(repo: &str, number: u64) -> Result<String, Error> {
    let about: Value = run(&["api", &format!("repos/{repo}")], None, None)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let allowed = |key: &str| about[key].as_bool().unwrap_or(true);
    let how = if allowed("allow_squash_merge") {
        "--squash"
    } else if allowed("allow_merge_commit") {
        "--merge"
    } else {
        "--rebase"
    };
    run(&["pr", "merge", &number.to_string(), "--repo", repo, how], None, None)
}

/// Merges the stack up to and including pull request `top`.
pub fn stack_merge(dir: &Path, top: u64) -> Result<String, Error> {
    run(&["stack", "merge", &top.to_string(), "--yes"], None, Some(dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stack_is_the_chain_of_branches() {
        let list: Vec<Value> = serde_json::from_value(json!([
            {"number": 117, "title": "Config", "headRefName": "rate-config", "baseRefName": "main", "state": "OPEN", "reviewDecision": "APPROVED"},
            {"number": 118, "title": "Limiter", "headRefName": "rate-limiter", "baseRefName": "rate-config", "state": "OPEN"},
            {"number": 119, "title": "Dashboard", "headRefName": "rate-dash", "baseRefName": "rate-limiter", "state": "OPEN"},
            {"number": 90, "title": "Elsewhere", "headRefName": "x", "baseRefName": "main", "state": "OPEN"},
            {"number": 80, "title": "Old", "headRefName": "rate-old", "baseRefName": "rate-limiter", "state": "MERGED"}
        ]))
        .unwrap();
        let s = chain(&list, "rate-limiter", "rate-config");
        assert_eq!(s.trunk, "main");
        assert_eq!(s.layers.iter().map(|l| l.pr).collect::<Vec<_>>(), [117, 118, 119]);
        assert_eq!(s.layers[0].decision.as_deref(), Some("APPROVED"));
        assert_eq!(chain(&list, "x", "main").layers.len(), 1);
    }
}
