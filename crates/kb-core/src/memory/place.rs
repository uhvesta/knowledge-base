//! Which repository someone is working in.

use std::path::{Path, PathBuf};

use git2::Repository;

use crate::KB_DIR;

/// A repository checked out on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub root: PathBuf,
    /// `owner/repo` on GitHub, `host/path` elsewhere, or `local/<folder>`
    /// without a remote.
    pub repo: String,
    /// The commit checked out, shortened.
    pub commit: Option<String>,
}

impl Place {
    /// The repository `folder` is in. A vault is a repository too, but
    /// nobody's code, so it doesn't count.
    pub fn of(folder: &Path) -> Option<Place> {
        let repo = Repository::discover(folder).ok()?;
        let root = repo.workdir()?.to_path_buf();
        if root.join(KB_DIR).is_dir() {
            return None;
        }
        let name = repo
            .find_remote("origin")
            .ok()
            .and_then(|r| r.url().and_then(repo_name))
            .or_else(|| {
                // A worktree's own folder is often named after a branch.
                let folder = repo.commondir().parent()?.file_name()?;
                Some(format!("local/{}", folder.to_string_lossy().to_lowercase()))
            })?;
        let commit = repo
            .head()
            .ok()
            .and_then(|h| h.peel_to_commit().ok())
            .map(|c| c.id().to_string()[..7].to_string());
        Some(Place {
            root,
            repo: name,
            commit,
        })
    }
}

/// A repository's name from its address, however the address is written.
pub fn repo_name(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let (host, path) = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?,
        // git@github.com:owner/repo
        None => url.split_once(':').filter(|(host, _)| host.len() > 1)?,
    };
    let host = host.rsplit('@').next()?.split(':').next()?.to_lowercase();
    let path = path.trim_matches('/').to_lowercase();
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some(if host == "github.com" || host == "ssh.github.com" {
        path
    } else {
        format!("{host}/{path}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_repository_has_one_name() {
        for url in [
            "https://github.com/uhvesta/knowledge-base",
            "https://github.com/uhvesta/Knowledge-Base.git",
            "https://token@github.com/uhvesta/knowledge-base/",
            "git@github.com:uhvesta/knowledge-base.git",
            "ssh://git@github.com:22/uhvesta/knowledge-base.git",
        ] {
            assert_eq!(repo_name(url).as_deref(), Some("uhvesta/knowledge-base"), "{url}");
        }
        assert_eq!(
            repo_name("https://gitlab.com/group/sub/app.git").as_deref(),
            Some("gitlab.com/group/sub/app")
        );
        assert_eq!(repo_name("/srv/git/app.git"), None);
        assert_eq!(repo_name("C:/code/app"), None);
    }

    #[test]
    fn finds_the_repository_around_a_folder_but_not_a_vault() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Place::of(dir.path()), None);
        let app = dir.path().join("App");
        let repo = Repository::init(&app).unwrap();
        std::fs::create_dir_all(app.join("src")).unwrap();
        assert_eq!(Place::of(&app.join("src")).unwrap().repo, "local/app");
        repo.remote("origin", "git@github.com:o/app.git").unwrap();
        assert_eq!(Place::of(&app.join("src")).unwrap().repo, "o/app");
        std::fs::create_dir(app.join(KB_DIR)).unwrap();
        assert_eq!(Place::of(&app.join("src")), None);
    }
}
