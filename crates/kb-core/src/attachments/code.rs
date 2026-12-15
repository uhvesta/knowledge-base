//! Code attached to a note, read as a diff: a `.diff` or `.patch` file as
//! it is, a code file's change between two of its versions, or a pull
//! request's diff fetched from GitHub and kept in the vault's cache so it
//! reads offline. Comments on its lines anchor to a file, a side and a
//! line range (see [`crate::CodeAnchor`]).

use serde::{Deserialize, Serialize};

use crate::comments::Side;

/// Where the vault keeps fetched pull requests, relative to its root.
/// `.kb/cache/` isn't committed.
pub const PULLS_DIR: &str = ".kb/cache/pulls";

/// The largest pull request diff kept.
pub const MAX_PULL: usize = 20 * 1024 * 1024;

/// Where an attachment's diff came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// A `.diff` or `.patch` file, as it is.
    Patch,
    /// A code file: what its newest version changed, or what changed since
    /// a commit.
    Versions,
    /// A pull request's diff, fetched and cached.
    Pull,
}

/// An attachment read as a diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentDiff {
    /// The attachment's name.
    pub name: String,
    pub source: Source,
    /// The diff, in unified format; empty when nothing changed.
    pub text: String,
    /// What to call it: the file's name, or `owner/repo #12`.
    pub title: String,
    /// What it's compared with, or where it came from.
    pub detail: String,
    /// A pull request's address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Fetches a web page's bytes. The real one is [`Web`]; tests use their
/// own, so nothing reaches the network.
pub trait Fetch: Send + Sync {
    /// GETs `url` with `headers`; its body, or why it failed, in words for
    /// a person.
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>, String>;
}

/// A pull request on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub owner: String,
    pub repo: String,
    pub number: u64,
}

impl PullRequest {
    /// The pull request a GitHub address points at, such as
    /// `https://github.com/owner/repo/pull/12/files`.
    pub fn of(url: &str) -> Option<PullRequest> {
        let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
        let rest = rest.split(['?', '#']).next().unwrap_or(rest);
        let (host, path) = rest.split_once('/')?;
        let host = host.rsplit('@').next().unwrap_or(host).to_ascii_lowercase();
        if host != "github.com" && host != "www.github.com" {
            return None;
        }
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        match parts[..] {
            [owner, repo, "pull", number, ..] => Some(PullRequest {
                owner: owner.to_string(),
                repo: repo.to_string(),
                number: number.parse().ok()?,
            }),
            _ => None,
        }
    }

    /// `owner/repo #12`.
    pub fn label(&self) -> String {
        format!("{}/{} #{}", self.owner, self.repo, self.number)
    }

    /// The cached diff's file, relative to the vault root.
    pub fn cache_file(&self) -> String {
        let clean = |s: &str| -> String {
            s.chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
                        c
                    } else {
                        '-'
                    }
                })
                .collect::<String>()
                .trim_matches('.')
                .to_string()
        };
        format!(
            "{PULLS_DIR}/{}-{}-{}.diff",
            clean(&self.owner),
            clean(&self.repo),
            self.number
        )
    }

    /// Fetches the pull request's diff: through GitHub's API with a token,
    /// which reads private repositories too, or as anyone can without one.
    pub fn fetch(&self, fetch: &dyn Fetch, token: Option<&str>) -> Result<String, String> {
        let (owner, repo, n) = (&self.owner, &self.repo, self.number);
        let bytes = match token.map(str::trim).filter(|t| !t.is_empty()) {
            Some(token) => {
                let auth = format!("Bearer {token}");
                fetch.get(
                    &format!("https://api.github.com/repos/{owner}/{repo}/pulls/{n}"),
                    &[
                        ("Accept", "application/vnd.github.diff"),
                        ("Authorization", &auth),
                        ("User-Agent", "knowledge-base"),
                        ("X-GitHub-Api-Version", "2022-11-28"),
                    ],
                )
            }
            None => fetch
                .get(
                    &format!("https://patch-diff.githubusercontent.com/raw/{owner}/{repo}/pull/{n}.diff"),
                    &[("User-Agent", "knowledge-base")],
                )
                .or_else(|_| {
                    fetch.get(
                        &format!("https://github.com/{owner}/{repo}/pull/{n}.diff"),
                        &[("User-Agent", "knowledge-base")],
                    )
                }),
        }
        .map_err(|why| {
            let hint = if token.is_none() {
                " If the repository is private, set GH_TOKEN or GITHUB_TOKEN to a token that can read it."
            } else {
                ""
            };
            format!("couldn't fetch {}: {why}.{hint}", self.label())
        })?;
        if bytes.len() > MAX_PULL {
            return Err(format!(
                "{} is too big to keep: its diff is over {}.",
                self.label(),
                super::human_size(MAX_PULL as u64)
            ));
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if !text.trim().is_empty() && !looks_like_diff(&text) {
            return Err(format!("what came back for {} isn't a diff.", self.label()));
        }
        Ok(text)
    }
}

/// Whether an attachment reads as a diff: a diff or text file, or a link
/// to a GitHub pull request.
pub fn has_diff(file: &super::Attachment) -> bool {
    match file.kind {
        super::Kind::Diff | super::Kind::Text => true,
        super::Kind::Link => file.url.as_deref().and_then(PullRequest::of).is_some(),
        _ => false,
    }
}

/// A GitHub token from the environment, if one is set: `GH_TOKEN` (as the
/// `gh` CLI reads it) or `GITHUB_TOKEN`.
pub fn github_token() -> Option<String> {
    ["GH_TOKEN", "GITHUB_TOKEN"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .map(|t| t.trim().to_string())
        .find(|t| !t.is_empty())
}

fn looks_like_diff(text: &str) -> bool {
    text.lines()
        .take(50)
        .any(|l| l.starts_with("diff --git ") || l.starts_with("--- ") || l.starts_with("@@ "))
}

/// One file of a unified diff, with each line it shows by number on its
/// side.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiffedFile {
    /// The file's path: its new one, or its old one if it was deleted.
    pub path: String,
    /// Old-side lines the diff shows, as (number, text).
    pub old: Vec<(usize, String)>,
    /// New-side lines the diff shows, as (number, text).
    pub new: Vec<(usize, String)>,
}

impl DiffedFile {
    /// The text of lines `start..=end` on `side`, as far as the diff shows
    /// them.
    pub fn lines(&self, side: Side, start: usize, end: usize) -> Option<String> {
        let (start, end) = (start.min(end), start.max(end));
        let lines = match side {
            Side::Old => &self.old,
            Side::New => &self.new,
        };
        let shown: Vec<&str> = lines
            .iter()
            .filter(|(n, _)| (start..=end).contains(n))
            .map(|(_, text)| text.as_str())
            .collect();
        (!shown.is_empty()).then(|| shown.join("\n"))
    }
}

/// The path a `---` or `+++` header names, without its `a/` or `b/`;
/// `None` for `/dev/null`.
fn header_path(rest: &str) -> Option<String> {
    let rest = rest.split('\t').next().unwrap_or(rest).trim();
    let rest = rest.trim_matches('"');
    if rest == "/dev/null" {
        return None;
    }
    Some(
        rest.strip_prefix("a/")
            .or_else(|| rest.strip_prefix("b/"))
            .unwrap_or(rest)
            .to_string(),
    )
}

/// The files of a unified or git diff, in order.
pub fn parse_diff(text: &str) -> Vec<DiffedFile> {
    let mut files: Vec<DiffedFile> = Vec::new();
    let mut old_path: Option<String> = None;
    let (mut old, mut new) = (0usize, 0usize);
    let (mut old_left, mut new_left) = (0usize, 0usize);
    let mut in_hunk = false;
    for line in text.lines() {
        let in_body = in_hunk && (old_left > 0 || new_left > 0);
        if !in_body {
            if let Some(rest) = line.strip_prefix("diff --git ") {
                in_hunk = false;
                // The new path, until the headers say otherwise.
                let path = rest.split(" b/").last().unwrap_or(rest).to_string();
                files.push(DiffedFile {
                    path,
                    ..DiffedFile::default()
                });
                old_path = None;
                continue;
            }
            if let Some(rest) = line.strip_prefix("--- ") {
                in_hunk = false;
                old_path = header_path(rest);
                continue;
            }
            if let Some(rest) = line.strip_prefix("+++ ") {
                in_hunk = false;
                let path = header_path(rest).or_else(|| old_path.clone()).unwrap_or_default();
                // A plain unified diff has no `diff --git` line before it.
                let fresh = files.last().is_none_or(|f| !f.old.is_empty() || !f.new.is_empty());
                if fresh {
                    files.push(DiffedFile::default());
                }
                if let Some(file) = files.last_mut() {
                    file.path = path;
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("@@ ") {
                // @@ -41,9 +41,12 @@ context
                let mut parts = rest.split_whitespace();
                let range = |part: Option<&str>| -> (usize, usize) {
                    let part = part.unwrap_or_default();
                    let mut numbers = part[1.min(part.len())..].split(',');
                    let start = numbers.next().and_then(|n| n.parse().ok()).unwrap_or(1);
                    let count = numbers.next().and_then(|n| n.parse().ok()).unwrap_or(1);
                    (start, count)
                };
                (old, old_left) = range(parts.next());
                (new, new_left) = range(parts.next());
                in_hunk = true;
                if files.is_empty() {
                    files.push(DiffedFile::default());
                }
                continue;
            }
            continue;
        }
        let Some(file) = files.last_mut() else { continue };
        if let Some(text) = line.strip_prefix('-') {
            file.old.push((old, text.to_string()));
            old += 1;
            old_left = old_left.saturating_sub(1);
        } else if let Some(text) = line.strip_prefix('+') {
            file.new.push((new, text.to_string()));
            new += 1;
            new_left = new_left.saturating_sub(1);
        } else if line.starts_with('\\') {
            // "\ No newline at end of file"
        } else {
            let text = line.strip_prefix(' ').unwrap_or(line);
            file.old.push((old, text.to_string()));
            file.new.push((new, text.to_string()));
            old += 1;
            new += 1;
            old_left = old_left.saturating_sub(1);
            new_left = new_left.saturating_sub(1);
        }
    }
    files
}

/// The file of a diff that `path` names: by its whole path, or else by
/// the end of it (`sync.rs` for `src/sync.rs`) if only one file ends so.
pub fn find_file<'a>(files: &'a [DiffedFile], path: &str) -> Result<&'a DiffedFile, String> {
    let path = path.trim().trim_start_matches("./");
    if let Some(file) = files.iter().find(|f| f.path == path) {
        return Ok(file);
    }
    let ends: Vec<&DiffedFile> = files.iter().filter(|f| f.path.ends_with(&format!("/{path}"))).collect();
    match ends[..] {
        [file] => Ok(file),
        [] => Err(format!(
            "the diff has no file {path}. Its files: {}.",
            files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>().join(", ")
        )),
        _ => Err(format!(
            "more than one file in the diff ends with {path}: {}. Give more of the path.",
            ends.iter().map(|f| f.path.as_str()).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// Fetches over HTTPS, honouring the usual proxy variables.
#[cfg(feature = "net")]
pub struct Web;

#[cfg(feature = "net")]
impl Fetch for Web {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>, String> {
        let mut request = crate::net::agent().get(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let mut response = request.call().map_err(|e| match e {
            ureq::Error::StatusCode(404) => {
                "GitHub says there's no such pull request, or it can't be read without a token".to_string()
            }
            ureq::Error::StatusCode(401 | 403) => "GitHub refused the request".to_string(),
            other => other.to_string(),
        })?;
        response
            .body_mut()
            .with_config()
            .limit(MAX_PULL as u64 + 1)
            .read_to_vec()
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const TWO_FILES: &str = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,3 +1,4 @@\n fn a() {\n-    old();\n+    new();\n+    more();\n }\ndiff --git a/docs/b.md b/docs/b.md\nnew file mode 100644\n--- /dev/null\n+++ b/docs/b.md\n@@ -0,0 +1,2 @@\n+# B\n+text\n";

    #[test]
    fn a_diff_reads_as_files_with_numbered_lines() {
        let files = parse_diff(TWO_FILES);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "src/a.rs");
        assert_eq!(
            files[0].lines(Side::New, 2, 3).as_deref(),
            Some("    new();\n    more();")
        );
        assert_eq!(files[0].lines(Side::Old, 2, 2).as_deref(), Some("    old();"));
        assert_eq!(files[0].lines(Side::New, 4, 4).as_deref(), Some("}"));
        assert_eq!(files[1].path, "docs/b.md");
        assert_eq!(files[1].lines(Side::New, 1, 1).as_deref(), Some("# B"));
        assert_eq!(files[1].lines(Side::Old, 1, 1), None);
        assert_eq!(find_file(&files, "b.md").unwrap().path, "docs/b.md");
        assert!(find_file(&files, "c.rs").is_err());
    }

    #[test]
    fn a_plain_unified_diff_has_one_file() {
        let files = parse_diff("--- a/x.txt\n+++ b/x.txt\n@@ -1 +1 @@\n-a\n+b\n");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "x.txt");
        assert_eq!(files[0].lines(Side::New, 1, 1).as_deref(), Some("b"));
    }

    #[test]
    fn a_line_that_looks_like_a_header_inside_a_hunk_is_code() {
        let files = parse_diff("--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n--- not a header\n+++ nor this\n ok\n");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].lines(Side::Old, 1, 1).as_deref(), Some("-- not a header"));
        assert_eq!(files[0].lines(Side::New, 1, 2).as_deref(), Some("++ nor this\nok"));
    }

    #[test]
    fn pull_requests_read_from_their_address() {
        let pr = PullRequest::of("https://github.com/uhvesta/knowledge-base/pull/151/files").unwrap();
        assert_eq!(pr.label(), "uhvesta/knowledge-base #151");
        assert_eq!(pr.cache_file(), ".kb/cache/pulls/uhvesta-knowledge-base-151.diff");
        assert_eq!(PullRequest::of("https://github.com/a/b/issues/3"), None);
        assert_eq!(PullRequest::of("https://gitlab.com/a/b/pull/3"), None);
    }

    struct Fake {
        asked: Mutex<Vec<String>>,
        answer: Result<Vec<u8>, String>,
    }

    impl Fetch for Fake {
        fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>, String> {
            let auth = headers.iter().find(|(n, _)| *n == "Authorization").map(|(_, v)| *v);
            self.asked
                .lock()
                .unwrap()
                .push(format!("{url} {}", auth.unwrap_or("-")));
            self.answer.clone()
        }
    }

    #[test]
    fn a_token_reads_through_the_api_and_none_reads_the_public_diff() {
        let pr = PullRequest::of("https://github.com/o/r/pull/7").unwrap();
        let fake = Fake {
            asked: Mutex::new(Vec::new()),
            answer: Ok(TWO_FILES.as_bytes().to_vec()),
        };
        assert_eq!(pr.fetch(&fake, Some("tok")).unwrap(), TWO_FILES);
        assert_eq!(pr.fetch(&fake, None).unwrap(), TWO_FILES);
        assert_eq!(
            *fake.asked.lock().unwrap(),
            [
                "https://api.github.com/repos/o/r/pulls/7 Bearer tok",
                "https://patch-diff.githubusercontent.com/raw/o/r/pull/7.diff -"
            ]
        );
        let html = Fake {
            asked: Mutex::new(Vec::new()),
            answer: Ok(b"<html>sign in</html>".to_vec()),
        };
        assert!(pr.fetch(&html, None).unwrap_err().contains("isn't a diff"));
        let refused = Fake {
            asked: Mutex::new(Vec::new()),
            answer: Err("GitHub refused the request".into()),
        };
        let why = pr.fetch(&refused, None).unwrap_err();
        assert!(why.contains("GH_TOKEN"), "{why}");
        // Without a token it tries the second address too.
        assert_eq!(refused.asked.lock().unwrap().len(), 2);
    }
}
