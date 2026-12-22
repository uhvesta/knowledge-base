//! Code a fact is about: which lines, and whether they're still the same.

use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

use crate::error::Error;

/// Files bigger than this aren't read to check a fact.
const MAX_FILE: u64 = 2 * 1024 * 1024;

/// Lines of a file in the fact's repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cite {
    /// Relative to the repository, with `/`.
    pub path: String,
    /// The first and last line, from 1; the whole file without them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<(usize, usize)>,
    /// What the lines were, as a hash.
    pub hash: String,
}

/// How cited code compares with what's there now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodeState {
    /// The same, perhaps on other lines.
    Same,
    Changed,
    /// The file is gone.
    Gone,
}

impl std::fmt::Display for Cite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.lines {
            None => f.write_str(&self.path),
            Some((a, b)) if a == b => write!(f, "{}:{a}", self.path),
            Some((a, b)) => write!(f, "{}:{a}-{b}", self.path),
        }
    }
}

impl Cite {
    /// Cites `spec`, a `path`, `path:7` or `path:7-12`, in the repository
    /// at `root`. The path is read from `folder`, else from the root.
    pub fn new(root: &Path, folder: &Path, spec: &str) -> Result<Cite, Error> {
        let (path, lines) = split(spec);
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let full = [folder.join(path), root.join(path)]
            .into_iter()
            .find_map(|p| p.canonicalize().ok().filter(|p| p.is_file()))
            .ok_or_else(|| Error::Invalid(format!("there's no file {path} here to cite.")))?;
        let relative = full
            .strip_prefix(&root)
            .map_err(|_| Error::Invalid(format!("{path} isn't in this repository, so it can't be cited.")))?;
        let relative: Vec<String> = relative
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let text = std::fs::read_to_string(&full).map_err(|source| Error::Io { path: full, source })?;
        let all: Vec<&str> = text.lines().collect();
        let cited = match lines {
            None => &all[..],
            Some((a, b)) if a >= 1 && a <= b && b <= all.len() => &all[a - 1..b],
            Some(_) => {
                return Err(Error::Invalid(format!(
                    "{path} has {} lines, so {spec} can't be cited.",
                    all.len()
                )));
            }
        };
        Ok(Cite {
            path: relative.join("/"),
            lines,
            hash: hash(cited),
        })
    }

    /// Compares the code in the repository at `root` with what was cited.
    /// `None` when that can't be told.
    pub fn check(&self, root: &Path) -> Option<CodeState> {
        let path = Path::new(&self.path);
        // A fact's file can say anything; only look inside the repository.
        if !path.components().all(|c| matches!(c, Component::Normal(_))) {
            return None;
        }
        let full = root.join(path);
        match std::fs::metadata(&full) {
            Ok(meta) if meta.is_file() && meta.len() <= MAX_FILE => {}
            Ok(_) => return None,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(CodeState::Gone),
            Err(_) => return None,
        }
        let text = std::fs::read_to_string(&full).ok()?;
        let all: Vec<&str> = text.lines().collect();
        let same = match self.lines {
            None => hash(&all) == self.hash,
            Some((a, b)) if a >= 1 && a <= b => {
                let count = b - a + 1;
                let there = all.get(a - 1..b).is_some_and(|l| hash(l) == self.hash);
                // Code moves when lines above it change. A line on its own
                // could turn up anywhere, so only a block is looked for.
                there || (count > 1 && all.windows(count).any(|l| hash(l) == self.hash))
            }
            Some(_) => return None,
        };
        Some(if same { CodeState::Same } else { CodeState::Changed })
    }
}

/// `path:7-12` as the path and its lines.
fn split(spec: &str) -> (&str, Option<(usize, usize)>) {
    let Some((path, range)) = spec.rsplit_once(':') else {
        return (spec, None);
    };
    let lines = match range.split_once('-') {
        Some((a, b)) => a.parse().ok().zip(b.parse().ok()),
        None => range.parse().ok().map(|a| (a, a)),
    };
    match lines {
        Some(lines) => (path, Some(lines)),
        None => (spec, None),
    }
}

/// FNV-1a over the lines, without the spaces at their ends. It only has to
/// tell an edit from none.
fn hash(lines: &[&str]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut add = |byte: u8| {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for line in lines {
        line.trim_end().bytes().for_each(&mut add);
        add(b'\n');
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_moved_code_from_changed_code() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("src/term.rs");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "a\nlet x = 1;\nlet y = 2;\nz\n").unwrap();
        let cite = Cite::new(dir.path(), dir.path(), "src/term.rs:2-3").unwrap();
        assert_eq!(cite.to_string(), "src/term.rs:2-3");
        assert_eq!(cite.check(dir.path()), Some(CodeState::Same));
        std::fs::write(&file, "new\nlines\na\nlet x = 1;  \r\nlet y = 2;\nz\n").unwrap();
        assert_eq!(cite.check(dir.path()), Some(CodeState::Same), "moved down");
        std::fs::write(&file, "a\nlet x = 1;\nlet y = 3;\nz\n").unwrap();
        assert_eq!(cite.check(dir.path()), Some(CodeState::Changed));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(cite.check(dir.path()), Some(CodeState::Gone));
    }

    #[test]
    fn cites_from_a_folder_inside_the_repository_and_never_outside_it() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/a.rs"), "one\n").unwrap();
        std::fs::write(dir.path().join("secret"), "s\n").unwrap();
        assert_eq!(Cite::new(&repo, &repo.join("src"), "a.rs").unwrap().path, "src/a.rs");
        assert!(Cite::new(&repo, &repo, "../secret").is_err());
        assert!(Cite::new(&repo, &repo, "src/a.rs:5").is_err());
        assert!(Cite::new(&repo, &repo, "src/none.rs").is_err());
        let outside = Cite {
            path: "../secret".into(),
            lines: None,
            hash: String::new(),
        };
        assert_eq!(outside.check(&repo), None);
    }
}
