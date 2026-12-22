//! History through git: every change is a commit.

#[cfg(feature = "git")]
use std::collections::HashSet;
#[cfg(feature = "git")]
use std::path::Path;

#[cfg(feature = "git")]
use git2::{IndexAddOption, Oid, Repository, Signature, Sort};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::actor::Actor;
use crate::error::Error;

/// How a commit that only holds records of sessions starts.
#[cfg(feature = "git")]
pub(crate) const RECORDS: &str = "history: ";

/// One commit in a vault's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    pub id: String,
    pub short_id: String,
    pub at: Timestamp,
    pub author: String,
    pub summary: String,
    /// The actor from the commit's `Actor:` trailer, if it has one.
    pub actor: Option<String>,
}

#[cfg(feature = "git")]
pub(crate) struct History {
    repo: Repository,
}

#[cfg(feature = "git")]
impl History {
    pub(crate) fn open_or_init(root: &Path) -> Result<History, Error> {
        let repo = match Repository::open(root) {
            Ok(repo) => repo,
            Err(_) => Repository::init(root).map_err(Error::git("create a repository"))?,
        };
        Ok(History { repo })
    }

    fn signature(&self, actor: &Actor) -> Result<Signature<'static>, Error> {
        let email = self
            .repo
            .config()
            .ok()
            .and_then(|c| c.get_string("user.email").ok())
            .unwrap_or_else(|| "kb@localhost".to_string());
        let now = crate::clock::now();
        let offset = crate::clock::zoned_now().offset().seconds() / 60;
        let time = git2::Time::new(now.as_second(), offset);
        Signature::new(&actor.author_name(), &email, &time).map_err(Error::git("sign the commit"))
    }

    /// The index as it is on disk now. The repository keeps one in memory,
    /// and another process (the CLI beside the app, say) may have committed
    /// since: staging on the stale copy would undo that commit's files.
    fn index(&self) -> Result<git2::Index, Error> {
        let mut index = self.repo.index().map_err(Error::git("read the index"))?;
        index.read(true).map_err(Error::git("read the index"))?;
        Ok(index)
    }

    /// Commits the given paths (relative to the root), whether they were
    /// changed, added or deleted. Returns the new commit's id, or `None`
    /// when nothing changed.
    pub(crate) fn commit(&self, paths: &[String], message: &str, actor: &Actor) -> Result<Option<String>, Error> {
        let mut index = self.index()?;
        let root = self.repo.workdir().unwrap_or_else(|| Path::new("."));
        for path in paths {
            if root.join(path).exists() {
                index.add_path(Path::new(path)).map_err(Error::git("stage a file"))?;
            } else {
                let _ = index.remove_path(Path::new(path));
            }
        }
        self.write_commit(&mut index, message, actor)
    }

    /// Commits everything in the working folder that git doesn't ignore.
    pub(crate) fn commit_all(&self, message: &str, actor: &Actor) -> Result<Option<String>, Error> {
        let mut index = self.index()?;
        index
            .add_all(["*"], IndexAddOption::DEFAULT, None)
            .map_err(Error::git("stage files"))?;
        index
            .update_all(["*"], None)
            .map_err(Error::git("stage deleted files"))?;
        self.write_commit(&mut index, message, actor)
    }

    fn write_commit(&self, index: &mut git2::Index, message: &str, actor: &Actor) -> Result<Option<String>, Error> {
        index.write().map_err(Error::git("write the index"))?;
        let tree_id = index.write_tree().map_err(Error::git("write a tree"))?;
        let tree = self.repo.find_tree(tree_id).map_err(Error::git("read a tree"))?;
        let parent = self.head_commit()?;
        if let Some(parent) = &parent
            && parent.tree_id() == tree_id
        {
            return Ok(None);
        }
        let signature = self.signature(actor)?;
        let message = format!("{message}\n\nActor: {actor}\n");
        let parents: Vec<&git2::Commit> = parent.iter().collect();
        let id = self
            .repo
            .commit(Some("HEAD"), &signature, &signature, &message, &tree, &parents)
            .map_err(Error::git("commit"))?;
        Ok(Some(id.to_string()))
    }

    fn head_commit(&self) -> Result<Option<git2::Commit<'_>>, Error> {
        match self.repo.head() {
            Ok(head) => Ok(Some(head.peel_to_commit().map_err(Error::git("read HEAD"))?)),
            Err(e) if e.code() == git2::ErrorCode::UnbornBranch || e.code() == git2::ErrorCode::NotFound => Ok(None),
            Err(source) => Err(Error::Git {
                action: "read HEAD",
                source,
            }),
        }
    }

    /// Reverts a commit on top of HEAD, in the files and as a new commit.
    pub(crate) fn revert(&self, id: &str, message: &str, actor: &Actor) -> Result<Option<String>, Error> {
        let oid = Oid::from_str(id).map_err(Error::git("find that commit"))?;
        let commit = self.repo.find_commit(oid).map_err(Error::git("find that commit"))?;
        let head = self
            .head_commit()?
            .ok_or_else(|| Error::Invalid("there's nothing to undo.".into()))?;
        let mut index = self
            .repo
            .revert_commit(&commit, &head, 0, None)
            .map_err(Error::git("work out the undo"))?;
        keep_logs(&mut index, &head)?;
        if index.has_conflicts() {
            return Err(Error::Invalid(
                "that change can't be undone cleanly, because later changes touch the same lines. Restore the note to an earlier version with kb restore instead.".into(),
            ));
        }
        let tree_id = index.write_tree_to(&self.repo).map_err(Error::git("write a tree"))?;
        let tree = self.repo.find_tree(tree_id).map_err(Error::git("read a tree"))?;
        self.write_changes(&head, &tree)?;
        let mut repo_index = self.index()?;
        repo_index.read_tree(&tree).map_err(Error::git("update the index"))?;
        self.write_commit(&mut repo_index, message, actor)
    }

    /// Puts the files that differ between `head` and `tree` as `tree` has
    /// them. The blobs are written byte for byte, so git's line-ending
    /// settings on the machine don't turn a note's lines into CRLF.
    fn write_changes(&self, head: &git2::Commit<'_>, tree: &git2::Tree<'_>) -> Result<(), Error> {
        let root = self
            .repo
            .workdir()
            .ok_or_else(|| Error::Invalid("the vault's repository has no working folder.".into()))?;
        let old = head.tree().map_err(Error::git("read a tree"))?;
        let diff = self
            .repo
            .diff_tree_to_tree(Some(&old), Some(tree), None)
            .map_err(Error::git("compare two versions"))?;
        for delta in diff.deltas() {
            let new = delta.new_file();
            let Some(path) = new.path().or_else(|| delta.old_file().path()) else {
                continue;
            };
            let path = root.join(path);
            if delta.status() == git2::Delta::Deleted {
                match std::fs::remove_file(&path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        return Err(Error::Io { path, source: e });
                    }
                    _ => {}
                }
                continue;
            }
            let blob = self
                .repo
                .find_blob(new.id())
                .map_err(Error::git("read a file's version"))?;
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder).map_err(|source| Error::Io {
                    path: folder.to_path_buf(),
                    source,
                })?;
            }
            crate::vault::write_file(&path, blob.content())?;
        }
        Ok(())
    }

    /// Commits newest first; with a path, only those that changed it.
    /// The checked-out branch, if HEAD is on one.
    pub(crate) fn branch(&self) -> Option<String> {
        let head = self.repo.head().ok()?;
        head.is_branch().then(|| head.shorthand().map(str::to_string)).flatten()
    }

    /// How many files differ from the last commit, ignored ones aside.
    pub(crate) fn uncommitted(&self) -> Result<usize, Error> {
        let mut options = git2::StatusOptions::new();
        options
            .include_untracked(true)
            .recurse_untracked_dirs(true)
            .include_ignored(false);
        let statuses = self
            .repo
            .statuses(Some(&mut options))
            .map_err(Error::git("read the working tree status"))?;
        Ok(statuses.len())
    }

    pub(crate) fn log(&self, path: Option<&str>, limit: usize) -> Result<Vec<Commit>, Error> {
        self.log_any(path.as_slice(), limit)
    }

    /// Commits newest first that changed any of `paths` (files or
    /// folders), or every commit if `paths` is empty. Those that only hold
    /// records of sessions are left out: nobody made them by hand, and there
    /// can be many.
    pub(crate) fn log_any(&self, paths: &[&str], limit: usize) -> Result<Vec<Commit>, Error> {
        if self.head_commit()?.is_none() {
            return Ok(Vec::new());
        }
        let mut walk = self.repo.revwalk().map_err(Error::git("walk history"))?;
        walk.push_head().map_err(Error::git("walk history"))?;
        walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)
            .map_err(Error::git("walk history"))?;
        let mut commits = Vec::new();
        for oid in walk {
            if commits.len() >= limit {
                break;
            }
            let oid = oid.map_err(Error::git("walk history"))?;
            let commit = self.repo.find_commit(oid).map_err(Error::git("read a commit"))?;
            if !paths.is_empty() {
                let parent = commit.parent(0).ok();
                let changed = paths
                    .iter()
                    .any(|path| blob_id(&commit, path) != parent.as_ref().and_then(|p| blob_id(p, path)));
                if !changed {
                    continue;
                }
            }
            if paths.is_empty() && commit.summary().is_some_and(|s| s.starts_with(RECORDS)) {
                continue;
            }
            commits.push(to_commit(&commit));
        }
        Ok(commits)
    }

    /// The ids of the commits that the newest `limit` commits revert, by
    /// the `This reverts commit <id>.` line an undo writes.
    pub(crate) fn reverted(&self, limit: usize) -> Result<HashSet<String>, Error> {
        let mut out = HashSet::new();
        if self.head_commit()?.is_none() {
            return Ok(out);
        }
        let mut walk = self.repo.revwalk().map_err(Error::git("walk history"))?;
        walk.push_head().map_err(Error::git("walk history"))?;
        walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)
            .map_err(Error::git("walk history"))?;
        for oid in walk.take(limit) {
            let oid = oid.map_err(Error::git("walk history"))?;
            let commit = self.repo.find_commit(oid).map_err(Error::git("read a commit"))?;
            out.extend(reverts(commit.message().unwrap_or_default()));
        }
        Ok(out)
    }

    /// A file's contents at a commit (any prefix of its id, or a ref).
    pub(crate) fn file_at(&self, rev: &str, path: &str) -> Result<Option<String>, Error> {
        let object = self
            .repo
            .revparse_single(rev)
            .map_err(Error::git("find that version"))?;
        let commit = object.peel_to_commit().map_err(Error::git("find that version"))?;
        let Some(id) = blob_id(&commit, path) else {
            return Ok(None);
        };
        let blob = self.repo.find_blob(id).map_err(Error::git("read a file"))?;
        Ok(Some(String::from_utf8_lossy(blob.content()).into_owned()))
    }

    /// The files under a folder at a commit, with their paths from the
    /// root and their bytes.
    pub(crate) fn files_under(&self, rev: &str, folder: &str) -> Result<Vec<(String, Vec<u8>)>, Error> {
        let object = self
            .repo
            .revparse_single(rev)
            .map_err(Error::git("find that version"))?;
        let commit = object.peel_to_commit().map_err(Error::git("find that version"))?;
        let tree = commit.tree().map_err(Error::git("read a tree"))?;
        let Ok(entry) = tree.get_path(Path::new(folder)) else {
            return Ok(Vec::new());
        };
        let Ok(sub) = self.repo.find_tree(entry.id()) else {
            return Ok(Vec::new());
        };
        let mut found = Vec::new();
        sub.walk(git2::TreeWalkMode::PreOrder, |dir, entry| {
            if entry.kind() == Some(git2::ObjectType::Blob) {
                found.push((
                    format!("{folder}/{dir}{}", entry.name().unwrap_or_default()),
                    entry.id(),
                ));
            }
            git2::TreeWalkResult::Ok
        })
        .map_err(Error::git("read a tree"))?;
        let mut files = Vec::new();
        for (path, id) in found {
            let blob = self.repo.find_blob(id).map_err(Error::git("read a file"))?;
            files.push((path, blob.content().to_vec()));
        }
        Ok(files)
    }

    /// The full id of a revision.
    pub(crate) fn resolve(&self, rev: &str) -> Result<String, Error> {
        let object = self
            .repo
            .revparse_single(rev)
            .map_err(Error::git("find that version"))?;
        let commit = object.peel_to_commit().map_err(Error::git("find that version"))?;
        Ok(commit.id().to_string())
    }
}

/// Where a repository is pushed, such as `github.com/you/notes`: its branch's
/// own remote, else `origin`, else the first. `None` when it has none.
#[cfg(feature = "git")]
pub(crate) fn remote_of(root: &Path) -> Option<String> {
    let repo = Repository::open(root).ok()?;
    let names = repo.remotes().ok()?;
    let names: Vec<&str> = names.iter().flatten().collect();
    let own = repo.head().ok().and_then(|head| {
        let name = repo.branch_upstream_remote(head.name()?).ok()?;
        name.as_str().map(str::to_string)
    });
    let name = own
        .as_deref()
        .or(names.iter().copied().find(|n| *n == "origin"))
        .or(names.first().copied())?;
    let remote = repo.find_remote(name).ok()?;
    Some(shown(remote.url()?))
}

/// An address as a person knows it, without who signs in or how.
#[cfg(feature = "git")]
fn shown(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let without_login = |rest: &str| {
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = host.rsplit('@').next().unwrap_or(host);
        if path.is_empty() {
            host.to_string()
        } else {
            format!("{host}/{path}")
        }
    };
    match url.split_once("://") {
        Some((_, rest)) => without_login(rest),
        // git@github.com:you/notes
        None => match url.split_once(':') {
            Some((host, path)) if host.len() > 1 && !host.contains('/') => without_login(&format!("{host}/{path}")),
            _ => url.to_string(),
        },
    }
}

#[cfg(feature = "git")]
/// Keeps `.kb/` (the event and comment logs, which only grow) as `head`
/// has it, so undoing a change never takes lines out of a log or trips on
/// lines appended since. Attachments, compacted text and what's remembered,
/// which live in `.kb/` too, undo like notes, so undoing a removal brings the
/// file back.
fn keep_logs(index: &mut git2::Index, head: &git2::Commit<'_>) -> Result<(), Error> {
    let fail = Error::git("work out the undo");
    let undone = [&b".kb/attachments/"[..], b".kb/compacted/", b".kb/memory/"];
    let in_logs = |path: &[u8]| path.starts_with(b".kb/") && !undone.iter().any(|u| path.starts_with(u));
    let conflicted: Vec<Vec<u8>> = index
        .conflicts()
        .map_err(fail)?
        .filter_map(Result::ok)
        .filter_map(|c| c.our.or(c.their).or(c.ancestor).map(|e| e.path))
        .filter(|p| in_logs(p))
        .collect();
    for path in conflicted {
        let path = String::from_utf8_lossy(&path).into_owned();
        index
            .conflict_remove(Path::new(&path))
            .map_err(Error::git("work out the undo"))?;
    }
    let stale: Vec<String> = index
        .iter()
        .filter(|e| in_logs(&e.path))
        .map(|e| String::from_utf8_lossy(&e.path).into_owned())
        .collect();
    for path in stale {
        index
            .remove_path(Path::new(&path))
            .map_err(Error::git("work out the undo"))?;
    }
    let tree = head.tree().map_err(Error::git("read a tree"))?;
    let mut entries = Vec::new();
    tree.walk(git2::TreeWalkMode::PreOrder, |dir, entry| {
        if entry.kind() == Some(git2::ObjectType::Blob) {
            let path = format!("{dir}{}", entry.name().unwrap_or_default());
            if in_logs(path.as_bytes()) {
                entries.push((path, entry.id(), entry.filemode()));
            }
        }
        git2::TreeWalkResult::Ok
    })
    .map_err(Error::git("read a tree"))?;
    for (path, id, mode) in entries {
        index
            .add(&git2::IndexEntry {
                ctime: git2::IndexTime::new(0, 0),
                mtime: git2::IndexTime::new(0, 0),
                dev: 0,
                ino: 0,
                mode: mode as u32,
                uid: 0,
                gid: 0,
                file_size: 0,
                id,
                flags: 0,
                flags_extended: 0,
                path: path.into_bytes(),
            })
            .map_err(Error::git("work out the undo"))?;
    }
    Ok(())
}

/// The line an undo writes under its summary, as `git revert` does, naming
/// the commit it reverts.
pub(crate) fn reverts_line(id: &str) -> String {
    format!("This reverts commit {id}.")
}

/// The commit a commit's message says it reverts, if any.
#[cfg_attr(not(feature = "git"), allow(dead_code))]
pub(crate) fn reverts(message: &str) -> Option<String> {
    message.lines().find_map(|line| {
        line.trim()
            .strip_prefix("This reverts commit ")
            .and_then(|rest| rest.strip_suffix('.'))
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit()))
            .map(str::to_string)
    })
}

#[cfg(feature = "git")]
fn blob_id(commit: &git2::Commit<'_>, path: &str) -> Option<Oid> {
    let tree = commit.tree().ok()?;
    let entry = tree.get_path(Path::new(path)).ok()?;
    Some(entry.id())
}

#[cfg(feature = "git")]
fn to_commit(commit: &git2::Commit<'_>) -> Commit {
    let message = commit.message().unwrap_or_default();
    let actor = message
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("Actor: "))
        .map(str::to_string);
    let id = commit.id().to_string();
    Commit {
        short_id: id[..7].to_string(),
        id,
        at: Timestamp::from_second(commit.time().seconds()).unwrap_or(Timestamp::UNIX_EPOCH),
        author: commit.author().name().unwrap_or_default().to_string(),
        summary: commit.summary().unwrap_or_default().to_string(),
        actor,
    }
}

/// A line diff between two versions of a text, in unified format.
#[cfg(feature = "git")]
pub fn unified_diff(old: &str, new: &str, old_name: &str, new_name: &str) -> String {
    let mut out = String::new();
    let patch = git2::Patch::from_buffers(
        old.as_bytes(),
        Some(Path::new(old_name)),
        new.as_bytes(),
        Some(Path::new(new_name)),
        None,
    );
    if let Ok(mut patch) = patch
        && let Ok(buf) = patch.to_buf()
    {
        out = String::from_utf8_lossy(&buf).into_owned();
    }
    out
}

/// Without git, as in the browser, there's no history to open: the vault
/// is read through `kb serve`, which has it.
#[cfg(not(feature = "git"))]
pub(crate) struct History;

#[cfg(not(feature = "git"))]
#[allow(clippy::unused_self, clippy::unnecessary_wraps)]
impl History {
    pub(crate) fn open_or_init(_root: &std::path::Path) -> Result<History, Error> {
        Err(Error::NoGit)
    }

    pub(crate) fn commit(&self, _paths: &[String], _message: &str, _actor: &Actor) -> Result<Option<String>, Error> {
        Err(Error::NoGit)
    }

    pub(crate) fn commit_all(&self, _message: &str, _actor: &Actor) -> Result<Option<String>, Error> {
        Err(Error::NoGit)
    }

    pub(crate) fn revert(&self, _id: &str, _message: &str, _actor: &Actor) -> Result<Option<String>, Error> {
        Err(Error::NoGit)
    }

    pub(crate) fn branch(&self) -> Option<String> {
        None
    }

    pub(crate) fn uncommitted(&self) -> Result<usize, Error> {
        Err(Error::NoGit)
    }

    pub(crate) fn log(&self, _path: Option<&str>, _limit: usize) -> Result<Vec<Commit>, Error> {
        Err(Error::NoGit)
    }

    pub(crate) fn log_any(&self, _paths: &[&str], _limit: usize) -> Result<Vec<Commit>, Error> {
        Err(Error::NoGit)
    }

    pub(crate) fn file_at(&self, _rev: &str, _path: &str) -> Result<Option<String>, Error> {
        Err(Error::NoGit)
    }

    pub(crate) fn reverted(&self, _limit: usize) -> Result<std::collections::HashSet<String>, Error> {
        Err(Error::NoGit)
    }

    pub(crate) fn resolve(&self, _rev: &str) -> Result<String, Error> {
        Err(Error::NoGit)
    }

    pub(crate) fn files_under(&self, _rev: &str, _folder: &str) -> Result<Vec<(String, Vec<u8>)>, Error> {
        Err(Error::NoGit)
    }
}

/// Without git there's no diff; only a vault, which needs git, asks.
#[cfg(not(feature = "git"))]
pub fn unified_diff(_old: &str, _new: &str, _old_name: &str, _new_name: &str) -> String {
    String::new()
}

#[cfg(all(test, feature = "git"))]
mod tests {
    use super::*;

    #[test]
    fn says_where_a_repository_is_pushed() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path()).unwrap();
        assert_eq!(remote_of(dir.path()), None);
        repo.remote("backup", "/srv/git/notes.git").unwrap();
        assert_eq!(remote_of(dir.path()).as_deref(), Some("/srv/git/notes"));
        repo.remote("origin", "https://me:token@github.com/you/notes.git")
            .unwrap();
        assert_eq!(remote_of(dir.path()).as_deref(), Some("github.com/you/notes"));
        for url in ["git@github.com:you/notes.git", "ssh://git@github.com/you/notes"] {
            assert_eq!(shown(url), "github.com/you/notes", "{url}");
        }
        assert_eq!(shown("C:\\notes"), "C:\\notes");
    }
}
