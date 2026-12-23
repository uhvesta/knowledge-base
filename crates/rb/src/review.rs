//! What a review is made of: checking a pull request out, working out
//! which files it changed, and marking files as seen.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::Error;
use crate::git;
use crate::github;
use crate::store::{Review, State, Store, canonical};

/// How a file differs from the base.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Modified,
    Added,
    Deleted,
    Renamed,
}

impl Kind {
    pub fn letter(self) -> char {
        match self {
            Kind::Modified => 'M',
            Kind::Added => 'A',
            Kind::Deleted => 'D',
            Kind::Renamed => 'R',
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Change {
    /// Relative to the checkout, with `/` between folders.
    pub path: String,
    pub status: Kind,
    /// A renamed file's old path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// A deleted file that rb wrote back, read-only, so it can be opened.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ghost: bool,
    /// Marked as seen with `rb clear`, and unchanged since.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub seen: bool,
    /// What the file holds now, to tell when it changes after being seen.
    #[serde(skip)]
    pub hash: String,
}

/// What `rb pr` was asked to check out.
pub struct Wanted {
    pub target: String,
    pub repo: Option<String>,
    pub remote: Option<String>,
    pub base: Option<String>,
    pub kb: Option<String>,
    pub show_deleted: bool,
    /// Which list it goes in; external unless said.
    pub kind: Option<crate::store::ReviewKind>,
}

/// Checks a pull request out in its own worktree, or brings an existing
/// one up to date, and returns its index in the state.
pub fn checkout(store: &Store, state: &mut State, wanted: Wanted) -> Result<usize, Error> {
    let here = std::env::current_dir().map_err(|e| Error::new(e.to_string()))?;
    let (repo, number) = parse_target(&wanted.target, wanted.repo.as_deref(), &here)?;
    let mirror = store.mirror(&repo);
    let remote = match wanted.remote {
        Some(remote) => remote,
        None => origin_here(&here)
            .filter(|(r, _)| r.eq_ignore_ascii_case(&repo))
            .map(|(_, url)| url)
            .or_else(|| {
                git::run(&mirror, &["remote", "get-url", "origin"])
                    .ok()
                    .filter(|_| mirror.exists())
            })
            .unwrap_or_else(|| format!("https://github.com/{repo}.git")),
    };

    if !mirror.exists() {
        std::fs::create_dir_all(mirror.parent().expect("a mirror has a parent"))
            .map_err(|e| Error::new(format!("Couldn't make {}: {e}", mirror.display())))?;
        eprintln!("rb: cloning {repo}: its history, without file contents; each checkout downloads only its own files");
        let to = mirror.to_string_lossy().to_string();
        git::loud(
            &store.home,
            &["clone", "--bare", "--filter=blob:none", "--no-tags", &remote, &to],
        )?;
    } else {
        git::run(&mirror, &["remote", "set-url", "origin", &remote])?;
    }

    let info = github::pull(&repo, number);
    let base_branch = match (&wanted.base, &info) {
        (Some(base), _) => base.clone(),
        (None, Some(info)) => info.base.clone(),
        (None, None) => default_branch(&mirror).unwrap_or_else(|| "main".into()),
    };
    let pr_ref = format!("refs/rb/pr/{number}");
    let base_ref = format!("refs/rb/base/{base_branch}");
    eprintln!("rb: fetching pull request {number} and {base_branch}");
    git::loud(
        &mirror,
        &[
            "fetch",
            "--no-tags",
            "--force",
            "origin",
            &format!("+refs/pull/{number}/head:{pr_ref}"),
            &format!("+refs/heads/{base_branch}:{base_ref}"),
        ],
    )?;

    let path = store.worktree(&repo, number);
    let name = format!("{repo}#{number}");
    let existing = state.reviews.iter().position(|r| r.name == name);
    match existing {
        Some(i) if path.exists() => {
            let review = state.reviews[i].clone();
            drop_ghosts(state, i, &review.ghosts.clone())?;
            git::run(&path, &["checkout", "--detach", &pr_ref])
                .map_err(|e| Error::new(format!("{name} has changes of its own, so rb left it as it was. {e}")))?;
        }
        _ => {
            if path.exists() {
                git::run(&mirror, &["worktree", "prune"])?;
            }
            std::fs::create_dir_all(path.parent().expect("a checkout has a parent"))
                .map_err(|e| Error::new(e.to_string()))?;
            let to = path.to_string_lossy().to_string();
            eprintln!("rb: checking out {name}");
            git::loud(&mirror, &["worktree", "add", "--detach", &to, &pr_ref])?;
        }
    }

    let kb_before = existing.and_then(|i| state.reviews[i].kb.clone());
    let stack = info.as_ref().and_then(|i| github::stack(&repo, &i.head, &i.base));
    let closed = info
        .as_ref()
        .filter(|i| i.state == "closed")
        .map(|i| crate::store::Closed {
            at: crate::store::now(),
            by: "GitHub".into(),
            github: true,
            merged: i.merged,
        });
    let mut review = Review {
        name: name.clone(),
        number: 0,
        opened_by: info.as_ref().and_then(|i| i.author.clone()),
        opened_at: 0,
        path: canonical(&path),
        repo: Some(repo.clone()),
        pr: Some(number),
        title: info.as_ref().map(|i| i.title.clone()),
        url: Some(
            info.as_ref()
                .map(|i| i.url.clone())
                .unwrap_or_else(|| format!("https://github.com/{repo}/pull/{number}")),
        ),
        base: base_ref,
        branch: info.as_ref().map(|i| i.head.clone()),
        kb: wanted.kb.clone().or(kb_before.clone()),
        seen: Default::default(),
        ghosts: Vec::new(),
        show_deleted: wanted.show_deleted,
        local: false,
        comments: Vec::new(),
        context: Vec::new(),
        opened_meta: None,
        pushes: Vec::new(),
        kind: wanted.kind,
        stack,
        closed: closed.clone(),
        ..Review::default()
    };
    let i = match existing {
        Some(i) => {
            // GitHub says whether it's closed; open again there, it's open here.
            if info.is_some() && closed.is_none() && state.reviews[i].closed.as_ref().is_some_and(|c| c.github) {
                state.reviews[i].closed = None;
            }
            review.seen = std::mem::take(&mut state.reviews[i].seen);
            review.number = state.reviews[i].number;
            review.opened_by = review.opened_by.take().or(state.reviews[i].opened_by.take());
            review.opened_at = state.reviews[i].opened_at;
            review.comments = std::mem::take(&mut state.reviews[i].comments);
            review.context = std::mem::take(&mut state.reviews[i].context);
            review.opened_meta = state.reviews[i].opened_meta.take();
            review.pushes = std::mem::take(&mut state.reviews[i].pushes);
            keep_marks(&state.reviews[i], &mut review);
            state.reviews[i] = review;
            i
        }
        None => {
            state.reviews.push(review);
            state.reviews.len() - 1
        }
    };
    if let Some(info) = &info {
        crate::context::set_description(&mut state.reviews[i], info.body.as_deref());
    }
    state.number();
    write_ghosts(state, i)?;
    if let Some(note) = &wanted.kb
        && kb_before.as_deref() != Some(note)
    {
        link_kb(note, state.reviews[i].url.as_deref().unwrap_or_default());
        let attached = state.reviews[i]
            .context
            .iter()
            .any(|c| c.kind == crate::store::ContextKind::Kb && c.target.as_deref() == Some(note.as_str()));
        if !attached {
            let _ = crate::context::add(
                state,
                i,
                crate::context::New {
                    kind: crate::store::ContextKind::Kb,
                    target: Some(note.clone()),
                    title: None,
                    body: None,
                    author: "rb".into(),
                },
            );
        }
    }
    Ok(i)
}

/// What rb keeps about a review across a refresh, which the refresh
/// itself doesn't know: its list, tags, and whether it's put away.
fn keep_marks(old: &Review, new: &mut Review) {
    new.kind = new.kind.or(old.kind);
    if new.tags.is_empty() {
        new.tags = old.tags.clone();
    }
    new.archived = new.archived.or(old.archived);
    if new.closed.is_none() {
        new.closed = old.closed.clone();
    }
    if new.stack.is_none() {
        new.stack = old.stack.clone();
    }
}

/// A branch a remote computer pushed and sent with `rb submit`: where its
/// repository is, the branch, the commit and what it merges into.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Branch {
    /// The repository's address, as the remote computer's origin has it.
    pub url: String,
    pub branch: String,
    pub sha: String,
    /// The branch it merges into; the repository's default when not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

/// `owner/name` for a repository's address, for any host: the last two
/// parts of its path, or `local/name` with one.
pub fn repo_name(url: &str) -> String {
    let url = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let path = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/').map_or("", |(_, path)| path),
        // git@host:owner/name
        None => url.rsplit_once(':').map_or(url, |(_, path)| path),
    };
    let parts: Vec<&str> = path
        .split('/')
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .collect();
    let clean = |p: &str| -> String {
        p.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                    c
                } else {
                    '-'
                }
            })
            .collect()
    };
    match parts.as_slice() {
        [] => "local/repository".into(),
        [name] => format!("local/{}", clean(name)),
        [.., owner, name] => format!("{}/{}", clean(owner), clean(name)),
    }
}

/// The review's name for a branch from a remote computer.
pub fn branch_name(url: &str, branch: &str) -> String {
    format!("{}:{branch}", repo_name(url))
}

/// Checks out a branch a remote computer pushed, at the commit it sent,
/// from rb's partial clone of the repository, and returns its index in the
/// state. The review is named `owner/name:branch`, and a later submit of
/// the same branch updates it.
pub fn branch(store: &Store, state: &mut State, wanted: Branch) -> Result<usize, Error> {
    let Branch { url, branch, sha, base } = wanted;
    let refname = |name: &str| git::ok(&store.home, &["check-ref-format", "--branch", name]);
    if !refname(&branch) || branch.starts_with('-') {
        return Err(Error::new(format!("{branch} isn't a branch name.")));
    }
    if sha.len() < 7 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::new(format!("{sha} isn't a commit id.")));
    }
    if url.starts_with('-') || url.trim().is_empty() {
        return Err(Error::new(format!("{url} isn't a repository's address.")));
    }
    let repo = repo_name(&url);
    let mirror = store.mirror(&repo);
    if !mirror.exists() {
        std::fs::create_dir_all(mirror.parent().expect("a mirror has a parent"))
            .map_err(|e| Error::new(format!("Couldn't make {}: {e}", mirror.display())))?;
        let to = mirror.to_string_lossy().to_string();
        git::run(
            &store.home,
            &["clone", "--bare", "--filter=blob:none", "--no-tags", "--", &url, &to],
        )
        .map_err(|e| Error::new(format!("The host couldn't clone {url}: {e}")))?;
    } else {
        git::run(&mirror, &["remote", "set-url", "origin", &url])?;
    }
    let base_branch = match base.filter(|b| !b.trim().is_empty()) {
        Some(base) if refname(&base) && !base.starts_with('-') => base,
        Some(base) => return Err(Error::new(format!("{base} isn't a branch name."))),
        None => default_branch(&mirror).unwrap_or_else(|| "main".into()),
    };
    let branch_ref = format!("refs/rb/branch/{branch}");
    let base_ref = format!("refs/rb/base/{base_branch}");
    git::run(
        &mirror,
        &[
            "fetch",
            "--no-tags",
            "--force",
            "origin",
            &format!("+refs/heads/{branch}:{branch_ref}"),
            &format!("+refs/heads/{base_branch}:{base_ref}"),
        ],
    )
    .map_err(|e| {
        Error::new(format!(
            "The host couldn't fetch {branch} and {base_branch} from {url}. Was the branch pushed? {e}"
        ))
    })?;
    let commit = format!("{sha}^{{commit}}");
    if !git::ok(&mirror, &["cat-file", "-e", &commit]) {
        // Pushed again since: fetch the very commit.
        let _ = git::run(&mirror, &["fetch", "--no-tags", "origin", &sha]);
        if !git::ok(&mirror, &["cat-file", "-e", &commit]) {
            return Err(Error::new(format!(
                "The host fetched {branch} from {url}, but {sha} isn't on it. Push it, then submit again."
            )));
        }
    }
    let name = format!("{repo}:{branch}");
    let path = store
        .home
        .join("checkouts")
        .join(repo.replace('/', "-"))
        .join(format!("branch-{}", branch.replace(['/', '\\'], "-")));
    let existing = state.reviews.iter().position(|r| r.name == name);
    match existing {
        Some(i) if path.exists() => {
            let review = state.reviews[i].clone();
            drop_ghosts(state, i, &review.ghosts.clone())?;
            git::run(&path, &["checkout", "--detach", &sha]).map_err(|e| {
                Error::new(format!(
                    "{name} has changes of its own on the host, so rb left it as it was. {e}"
                ))
            })?;
        }
        _ => {
            if path.exists() {
                git::run(&mirror, &["worktree", "prune"])?;
            }
            std::fs::create_dir_all(path.parent().expect("a checkout has a parent"))
                .map_err(|e| Error::new(e.to_string()))?;
            let to = path.to_string_lossy().to_string();
            git::run(&mirror, &["worktree", "add", "--detach", &to, &sha])?;
        }
    }
    let review = Review {
        name: name.clone(),
        number: 0,
        opened_by: None,
        opened_at: 0,
        path: canonical(&path),
        repo: Some(repo),
        pr: None,
        title: None,
        url: None,
        base: base_ref,
        branch: Some(branch),
        kb: None,
        seen: Default::default(),
        ghosts: Vec::new(),
        show_deleted: true,
        local: false,
        comments: Vec::new(),
        context: Vec::new(),
        opened_meta: None,
        pushes: Vec::new(),
        ..Review::default()
    };
    let i = match existing {
        Some(i) => {
            let old = std::mem::replace(&mut state.reviews[i], review);
            keep_marks(&old, &mut state.reviews[i]);
            let r = &mut state.reviews[i];
            r.number = old.number;
            r.opened_by = old.opened_by;
            r.opened_at = old.opened_at;
            r.title = old.title;
            r.kb = old.kb;
            r.seen = old.seen;
            r.comments = old.comments;
            r.context = old.context;
            r.opened_meta = old.opened_meta;
            r.pushes = old.pushes;
            i
        }
        None => {
            state.reviews.push(review);
            state.reviews.len() - 1
        }
    };
    state.number();
    write_ghosts(state, i)?;
    Ok(i)
}

/// Starts a review of a repository the person already has, against a
/// branch: what HEAD and the working tree changed since they left it.
pub fn local(state: &mut State, dir: &Path, base: Option<String>, show_deleted: bool) -> Result<usize, Error> {
    let root = PathBuf::from(
        git::run(dir, &["rev-parse", "--show-toplevel"])
            .map_err(|_| Error::new(format!("{} isn't in a git repository.", dir.display())))?,
    );
    let root = canonical(&root);
    let base = match base {
        Some(base) => base,
        None => [
            "origin/HEAD",
            "@{upstream}",
            "origin/main",
            "origin/master",
            "main",
            "master",
        ]
        .into_iter()
        .find(|r| git::ok(&root, &["rev-parse", "--verify", "--quiet", &format!("{r}^{{commit}}")]))
        .map(str::to_string)
        .ok_or_else(|| Error::new("rb couldn't find a branch to compare with. Name one with --base."))?,
    };
    if !git::ok(
        &root,
        &["rev-parse", "--verify", "--quiet", &format!("{base}^{{commit}}")],
    ) {
        return Err(Error::new(format!("{base} isn't a commit in {}.", root.display())));
    }
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| root.display().to_string());
    let review = Review {
        name: name.clone(),
        number: 0,
        opened_by: None,
        opened_at: 0,
        path: root.clone(),
        repo: origin_here(&root).map(|(repo, _)| repo),
        pr: None,
        title: None,
        url: None,
        base,
        branch: git::run(&root, &["branch", "--show-current"])
            .ok()
            .filter(|b| !b.is_empty()),
        kb: None,
        seen: Default::default(),
        ghosts: Vec::new(),
        show_deleted,
        local: true,
        comments: Vec::new(),
        context: Vec::new(),
        opened_meta: None,
        pushes: Vec::new(),
        ..Review::default()
    };
    let i = match state.reviews.iter().position(|r| canonical(&r.path) == root) {
        Some(i) => {
            let ghosts = state.reviews[i].ghosts.clone();
            drop_ghosts(state, i, &ghosts)?;
            let seen = std::mem::take(&mut state.reviews[i].seen);
            let comments = std::mem::take(&mut state.reviews[i].comments);
            let context = std::mem::take(&mut state.reviews[i].context);
            let opened_meta = state.reviews[i].opened_meta.take();
            let pushes = std::mem::take(&mut state.reviews[i].pushes);
            state.reviews[i] = Review {
                seen,
                comments,
                context,
                opened_meta,
                pushes,
                name: state.reviews[i].name.clone(),
                number: state.reviews[i].number,
                opened_by: state.reviews[i].opened_by.clone(),
                opened_at: state.reviews[i].opened_at,
                title: state.reviews[i].title.clone(),
                kind: state.reviews[i].kind,
                tags: std::mem::take(&mut state.reviews[i].tags),
                archived: state.reviews[i].archived,
                closed: state.reviews[i].closed.take(),
                stack: state.reviews[i].stack.take(),
                annotations: std::mem::take(&mut state.reviews[i].annotations),
                ..review
            };
            i
        }
        None => {
            let taken = state.reviews.iter().any(|r| r.name == name);
            let name = if taken { root.display().to_string() } else { name };
            state.reviews.push(Review { name, ..review });
            state.reviews.len() - 1
        }
    };
    state.number();
    write_ghosts(state, i)?;
    Ok(i)
}

/// The commit the review's changes are measured from.
pub fn merge_base(review: &Review) -> Result<String, Error> {
    git::run(&review.path, &["merge-base", &review.base, "HEAD"])
        .or_else(|_| git::run(&review.path, &["rev-parse", &format!("{}^{{commit}}", review.base)]))
        .map_err(|_| {
            Error::new(format!(
                "{} isn't there any more. Run `rb pr` again to fetch it.",
                review.base
            ))
        })
}

/// Every file that differs from the base, in the working tree as it is.
pub fn changes(review: &Review) -> Result<Vec<Change>, Error> {
    changes_from(review, &merge_base(review)?)
}

/// Every file that differs from `base`, a commit [`merge_base`] gave.
pub fn changes_from(review: &Review, base: &str) -> Result<Vec<Change>, Error> {
    let root = &review.path;
    let diff = git::output(
        root,
        &[
            "diff",
            "--name-status",
            "-z",
            "-M",
            "--no-ext-diff",
            "--no-textconv",
            base,
            "--",
        ],
    )?;
    let ghosts: BTreeSet<&str> = review.ghosts.iter().map(String::as_str).collect();
    let mut out = Vec::new();
    let mut fields = git::fields(&diff).into_iter();
    while let Some(code) = fields.next() {
        let Some(path) = fields.next() else { break };
        let (status, from, path) = match code.chars().next() {
            Some('A') => (Kind::Added, None, path),
            Some('D') => (Kind::Deleted, None, path),
            Some('R') => match fields.next() {
                Some(to) => (Kind::Renamed, Some(path), to),
                None => break,
            },
            Some('C') => match fields.next() {
                Some(to) => (Kind::Added, None, to),
                None => break,
            },
            _ => (Kind::Modified, None, path),
        };
        out.push(Change {
            ghost: ghosts.contains(path.as_str()),
            path,
            status,
            from,
            seen: false,
            hash: String::new(),
        });
    }
    // Files git doesn't track yet are new too, apart from rb's own ghosts,
    // which info/exclude keeps out of this list.
    let untracked = git::output(root, &["ls-files", "-z", "--others", "--exclude-standard"])?;
    for path in git::fields(&untracked) {
        if !ghosts.contains(path.as_str()) {
            out.push(Change {
                path,
                status: Kind::Added,
                from: None,
                ghost: false,
                seen: false,
                hash: String::new(),
            });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    for change in &mut out {
        change.hash = if change.status == Kind::Deleted {
            "deleted".into()
        } else {
            match std::fs::read(root.join(&change.path)) {
                Ok(bytes) => {
                    let digest = Sha256::digest(&bytes);
                    digest.iter().take(10).map(|b| format!("{b:02x}")).collect()
                }
                Err(_) => "missing".into(),
            }
        };
        change.seen = review.seen.get(&change.path) == Some(&change.hash);
    }
    Ok(out)
}

/// A review and its files, as `rb status --json` and the editors read it.
pub fn status_json(review: &Review, changes: &[Change], all: bool) -> Value {
    let seen = changes.iter().filter(|c| c.seen).count();
    let files: Vec<&Change> = changes.iter().filter(|c| all || !c.seen).collect();
    json!({
        "review": about(review),
        "files": files,
        "seen": seen,
    })
}

pub fn about(review: &Review) -> Value {
    about_at(review, merge_base(review).ok().as_deref())
}

/// [`about`], with the merge base already worked out.
pub fn about_at(review: &Review, merge_base: Option<&str>) -> Value {
    json!({
        "name": review.name,
        "number": review.number,
        "link": link_for(review, None),
        "opened_by": review.opened_by,
        "opened_at": review.opened_at,
        "path": review.path,
        "repo": review.repo,
        "pr": review.pr,
        "title": review.title,
        "url": review.url,
        "branch": review.branch,
        "base": review.base.strip_prefix("refs/rb/base/").unwrap_or(&review.base),
        "merge_base": merge_base,
        "kb": review.kb,
        "local": review.local,
        "opened_meta": review.opened_meta,
        "sessions": crate::sessions::list(review).len(),
    })
}

/// One commit on the review's branch since its base.
#[derive(Debug, Clone, Serialize)]
pub struct Commit {
    pub sha: String,
    pub author: String,
    /// When it was made, in seconds since 1970.
    pub at: u64,
    pub subject: String,
}

/// The commits since the merge base, oldest first, at most 250.
pub fn commits(review: &Review, merge_base: &str) -> Vec<Commit> {
    let range = format!("{merge_base}..HEAD");
    let Ok(text) = git::run(
        &review.path,
        &[
            "log",
            "--reverse",
            "--max-count=250",
            "--format=%H%x1f%an%x1f%at%x1f%s",
            &range,
        ],
    ) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\u{1f}');
            Some(Commit {
                sha: parts.next()?.to_string(),
                author: parts.next()?.to_string(),
                at: parts.next()?.parse().unwrap_or(0),
                subject: parts.next().unwrap_or_default().to_string(),
            })
        })
        .collect()
}

/// Lines added and removed in each changed file, as `git diff --numstat`
/// counts them against the merge base; a new file git doesn't track yet
/// counts all its lines. Binary files are left out.
pub fn line_counts(review: &Review, merge_base: &str, changes: &[Change]) -> BTreeMap<String, (u64, u64)> {
    let mut counts = BTreeMap::new();
    if let Ok(bytes) = git::output(&review.path, &["diff", "--numstat", "-z", "-M", merge_base]) {
        // Each entry is `added\tremoved\tpath\0`, or for a rename
        // `added\tremoved\t\0from\0to\0`.
        let fields: Vec<String> = bytes
            .split(|b| *b == 0)
            .map(|f| String::from_utf8_lossy(f).into_owned())
            .collect();
        let mut i = 0;
        while i < fields.len() {
            let mut parts = fields[i].splitn(3, '\t');
            let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
                i += 1;
                continue;
            };
            let path = if path.is_empty() {
                i += 2;
                fields.get(i).cloned().unwrap_or_default()
            } else {
                path.to_string()
            };
            if let (Ok(a), Ok(r)) = (added.parse(), removed.parse()) {
                counts.insert(path, (a, r));
            }
            i += 1;
        }
    }
    for change in changes {
        if counts.contains_key(&change.path) || change.status != Kind::Added {
            continue;
        }
        if let Ok(text) = std::fs::read(review.path.join(&change.path))
            && text.len() < 8 << 20
            && !text.contains(&0)
        {
            let lines = text.iter().filter(|b| **b == b'\n').count() as u64
                + u64::from(!text.is_empty() && !text.ends_with(b"\n"));
            counts.insert(change.path.clone(), (lines, 0));
        }
    }
    counts
}

/// Where rb web shows review `number`, or one file and line of it:
/// `http://localhost:7420/pull/7`, `.../pull/7/files#src/sync.rs:9`. The
/// port is rb web's own, so links stay good from one run to the next;
/// `RB_WEB_URL` names another address, such as one forwarded over SSH.
/// A review's link with its repository in it, as
/// `http://localhost:7420/acme/api/pull/12`.
pub fn link_for(review: &Review, file: Option<(&str, Option<u32>)>) -> String {
    page(&format!("/{}/pull/{}", review.slug(), review.number), file)
}

/// The link to a list, or to its comments, with the reviews in an order.
pub fn order_link(repo: Option<&str>, query: &str, order: &[u64], comments: bool) -> String {
    format!("{}{}", web_base(), rb_query::address(repo, query, order, comments))
}

/// Where rb web is, as the person opens it: `RB_WEB_URL`, or
/// localhost at rb web's port.
fn web_base() -> String {
    let base = std::env::var("RB_WEB_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| format!("http://localhost:{}", crate::web::DEFAULT_PORT));
    base.trim_end_matches('/').to_string()
}

fn page(path: &str, file: Option<(&str, Option<u32>)>) -> String {
    let base = web_base();
    match file {
        None => format!("{base}{path}"),
        Some((file, None)) => format!("{base}{path}/files#{file}"),
        Some((file, Some(line))) => format!("{base}{path}/files#{file}:{line}"),
    }
}

/// Marks files as seen, or with `undo` as not seen again. With no paths,
/// every file; a folder means everything in it.
pub fn clear(state: &mut State, i: usize, paths: &[String], undo: bool) -> Result<usize, Error> {
    let review = state.reviews[i].clone();
    let changes = changes(&review)?;
    let wanted = relative_all(&review.path, paths)?;
    let picked: Vec<&Change> = changes
        .iter()
        .filter(|c| wanted.is_empty() || wanted.iter().any(|w| under(&c.path, w)))
        .collect();
    if picked.is_empty() && !wanted.is_empty() {
        return Err(Error::new(format!(
            "Nothing under {} changed in {}.",
            paths.join(", "),
            review.name
        )));
    }
    let count = picked.len();
    if undo {
        for change in &picked {
            state.reviews[i].seen.remove(&change.path);
        }
        write_ghosts(state, i)?;
    } else {
        let gone: Vec<String> = picked.iter().filter(|c| c.ghost).map(|c| c.path.clone()).collect();
        for change in &picked {
            state.reviews[i].seen.insert(change.path.clone(), change.hash.clone());
        }
        drop_ghosts(state, i, &gone)?;
    }
    Ok(count)
}

/// Takes a review away: its worktree and fetched refs for a pull request,
/// only rb's marks and ghosts for a local one.
pub fn remove(store: &Store, state: &mut State, i: usize) -> Result<(), Error> {
    let review = state.reviews[i].clone();
    drop_ghosts(state, i, &review.ghosts)?;
    if !review.local
        && let (Some(repo), Some(pr)) = (&review.repo, review.pr)
    {
        let mirror = store.mirror(repo);
        if mirror.exists() {
            let path = review.path.to_string_lossy().to_string();
            if review.path.exists() {
                git::run(&mirror, &["worktree", "remove", "--force", &path])?;
            } else {
                git::run(&mirror, &["worktree", "prune"])?;
            }
            let _ = git::run(&mirror, &["update-ref", "-d", &format!("refs/rb/pr/{pr}")]);
        }
    }
    state.reviews.remove(i);
    Ok(())
}

/// What a file held at the base, for an editor's diff or a deleted file.
/// A renamed file's base is its old path's.
pub fn base_file(review: &Review, path: &str) -> Result<Vec<u8>, Error> {
    let path = relative(&review.path, path)?;
    let base = merge_base(review)?;
    let old = changes(review)?
        .into_iter()
        .find(|c| c.path == path && c.status == Kind::Renamed)
        .and_then(|c| c.from)
        .unwrap_or(path.clone());
    git::output(&review.path, &["cat-file", "blob", &format!("{base}:{old}")])
        .map_err(|_| Error::new(format!("{path} isn't in {}'s base: it's new.", review.name)))
}

/// Writes each deleted file back, read-only, where the tree would show it,
/// unless it's been seen. git ignores them through info/exclude, so the
/// checkout's own status stays clean.
fn write_ghosts(state: &mut State, i: usize) -> Result<(), Error> {
    let review = state.reviews[i].clone();
    if !review.show_deleted {
        return Ok(());
    }
    let base = merge_base(&review)?;
    let tracked: BTreeSet<String> = git::fields(&git::output(&review.path, &["ls-files", "-z"])?)
        .into_iter()
        .collect();
    let mut written = Vec::new();
    for change in changes(&review)? {
        if change.status != Kind::Deleted || change.seen || change.ghost || tracked.contains(&change.path) {
            continue;
        }
        let file = review.path.join(&change.path);
        if file.exists() {
            continue;
        }
        let Ok(bytes) = git::output(&review.path, &["cat-file", "blob", &format!("{base}:{}", change.path)]) else {
            continue;
        };
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::new(e.to_string()))?;
        }
        std::fs::write(&file, bytes).map_err(|e| Error::new(format!("Couldn't write {}: {e}", file.display())))?;
        read_only(&file, true);
        written.push(change.path);
    }
    if written.is_empty() {
        return Ok(());
    }
    let exclude = exclude_file(&review.path)?;
    let mut lines: Vec<String> = std::fs::read_to_string(&exclude)
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect();
    for path in &written {
        let line = format!("/{path}");
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    write_lines(&exclude, &lines)?;
    state.reviews[i].ghosts.extend(written);
    Ok(())
}

/// Deletes ghosts rb wrote and their info/exclude lines.
fn drop_ghosts(state: &mut State, i: usize, paths: &[String]) -> Result<(), Error> {
    if paths.is_empty() {
        return Ok(());
    }
    let review = state.reviews[i].clone();
    for path in paths {
        let file = review.path.join(path);
        if file.is_file() {
            read_only(&file, false);
            let _ = std::fs::remove_file(&file);
            // Folders rb made for the file alone go with it.
            let mut dir = file.parent();
            while let Some(d) = dir {
                if d == review.path || std::fs::remove_dir(d).is_err() {
                    break;
                }
                dir = d.parent();
            }
        }
    }
    state.reviews[i].ghosts.retain(|g| !paths.contains(g));
    if let Ok(exclude) = exclude_file(&review.path) {
        // Pull request checkouts of one repository share info/exclude, so a
        // line stays while another review's ghost needs it.
        let kept: BTreeSet<String> = state
            .reviews
            .iter()
            .filter(|r| exclude_file(&r.path).ok().as_ref() == Some(&exclude))
            .flat_map(|r| r.ghosts.iter().map(|g| format!("/{g}")))
            .collect();
        let gone: BTreeSet<String> = paths.iter().map(|p| format!("/{p}")).collect();
        let lines: Vec<String> = std::fs::read_to_string(&exclude)
            .unwrap_or_default()
            .lines()
            .filter(|l| !gone.contains(*l) || kept.contains(*l))
            .map(String::from)
            .collect();
        write_lines(&exclude, &lines)?;
    }
    Ok(())
}

fn exclude_file(root: &Path) -> Result<PathBuf, Error> {
    let path = PathBuf::from(git::run(root, &["rev-parse", "--git-path", "info/exclude"])?);
    Ok(canonical_parent(&if path.is_absolute() {
        path
    } else {
        root.join(path)
    }))
}

fn canonical_parent(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => {
            let _ = std::fs::create_dir_all(parent);
            canonical(parent).join(name)
        }
        _ => path.to_path_buf(),
    }
}

fn write_lines(file: &Path, lines: &[String]) -> Result<(), Error> {
    let mut text = lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    std::fs::write(file, text).map_err(|e| Error::new(format!("Couldn't write {}: {e}", file.display())))
}

fn read_only(file: &Path, on: bool) {
    if let Ok(meta) = std::fs::metadata(file) {
        let mut perms = meta.permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            perms.set_mode(if on { 0o444 } else { 0o644 });
        }
        #[cfg(not(unix))]
        perms.set_readonly(on);
        let _ = std::fs::set_permissions(file, perms);
    }
}

/// Whether `path` is `folder` or inside it.
fn under(path: &str, folder: &str) -> bool {
    folder.is_empty() || path == folder || path.starts_with(&format!("{}/", folder.trim_end_matches('/')))
}

fn relative_all(root: &Path, paths: &[String]) -> Result<Vec<String>, Error> {
    paths.iter().map(|p| relative(root, p)).collect()
}

/// A path as the review names it: relative to its checkout, with `/`.
/// Accepts a path relative to the current folder or an absolute one.
pub fn relative(root: &Path, path: &str) -> Result<String, Error> {
    let given = Path::new(path);
    let full = if given.is_absolute() {
        given.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| Error::new(e.to_string()))?
            .join(given)
    };
    // The file may be gone, so resolve its folder.
    let full = normalize(&full);
    let resolved = match (full.parent(), full.file_name()) {
        (Some(parent), Some(name)) if !full.exists() => resolve_existing(parent).join(name),
        _ => canonical(&full),
    };
    let root = canonical(root);
    match resolved.strip_prefix(&root) {
        Ok(rest) => Ok(rest
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")),
        // Named from the checkout's top, as the review names it.
        Err(_) if !given.is_absolute() && !path.starts_with("..") => Ok(path.trim_start_matches("./").to_string()),
        Err(_) => Err(Error::new(format!("{path} isn't in {}.", root.display()))),
    }
}

fn resolve_existing(path: &Path) -> PathBuf {
    if path.exists() {
        return canonical(path);
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => resolve_existing(parent).join(name),
        _ => path.to_path_buf(),
    }
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// `12`, `#12`, `owner/repo#12` or a pull request's address.
fn parse_target(target: &str, repo: Option<&str>, here: &Path) -> Result<(String, u64), Error> {
    let target = target.trim();
    if let Some(rest) = target.split("github.com/").nth(1)
        && target.starts_with("http")
    {
        let parts: Vec<&str> = rest.split('/').collect();
        if let [owner, name, "pull", number, ..] = parts[..]
            && let Ok(number) = number.split(['?', '#']).next().unwrap_or_default().parse()
        {
            return Ok((format!("{owner}/{name}"), number));
        }
        return Err(Error::new(format!("{target} isn't a pull request's address.")));
    }
    let (named, number) = match target.rsplit_once('#') {
        Some((repo, number)) => (Some(repo).filter(|r| !r.is_empty()), number),
        None => (None, target),
    };
    let number: u64 = number.parse().map_err(|_| {
        Error::new(format!(
            "{target} isn't a pull request. Give its number, owner/repo#number or its address."
        ))
    })?;
    let repo = named
        .or(repo)
        .map(str::to_string)
        .or_else(|| origin_here(here).map(|(repo, _)| repo))
        .ok_or_else(|| Error::new("Which repository? Run rb in a checkout of it, or give --repo owner/name."))?;
    if !repo.contains('/') {
        return Err(Error::new(format!("{repo} needs its owner too, like owner/{repo}.")));
    }
    Ok((repo, number))
}

/// The GitHub repository the folder's `origin` points at, and its address.
fn origin_here(dir: &Path) -> Option<(String, String)> {
    let url = git::run(dir, &["remote", "get-url", "origin"]).ok()?;
    let rest = url
        .strip_prefix("git@github.com:")
        .or_else(|| url.split("github.com/").nth(1))
        .or_else(|| url.split("github.com:").nth(1))?;
    let repo = rest.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = repo.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    Some((format!("{owner}/{name}"), url))
}

fn default_branch(mirror: &Path) -> Option<String> {
    let said = git::run(mirror, &["ls-remote", "--symref", "origin", "HEAD"]).ok()?;
    said.lines()
        .find_map(|l| l.strip_prefix("ref: refs/heads/"))
        .and_then(|l| l.split_whitespace().next())
        .map(str::to_string)
}

/// Attaches the pull request to a Knowledge Base note, when kb is
/// installed. rb works the same without it.
fn link_kb(note: &str, url: &str) {
    if url.is_empty() {
        return;
    }
    let ran = std::process::Command::new("kb")
        .args(["attach", note, url])
        .stdout(std::process::Stdio::null())
        .status();
    match ran {
        Ok(status) if status.success() => eprintln!("rb: attached it to {note} in Knowledge Base"),
        Ok(_) => eprintln!("rb: kb couldn't attach it to {note}"),
        Err(_) => eprintln!("rb: kb isn't installed, so it isn't linked to {note}"),
    }
}
