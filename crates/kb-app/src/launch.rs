//! Which vault the desktop app opens: the one named on the command line,
//! else `KB_VAULT`, else the vault the app was started inside, else the
//! one it had open last. With none of those, it asks.

use std::path::{Path, PathBuf};

use kb_core::{Actor, Error, Vault};

/// Where the app keeps what it remembers between launches. `KB_APP_CONFIG`
/// moves it, for tests.
pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("KB_APP_CONFIG") {
        return Some(PathBuf::from(dir));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        home.map(|h| h.join("Library/Application Support/Knowledge Base"))
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Knowledge Base"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home.map(|h| h.join(".config")))
            .map(|d| d.join("knowledge-base"))
    }
}

const LAST: &str = "last-vault";

/// The vault the app had open last, if it's still there.
pub fn remembered() -> Option<PathBuf> {
    let text = std::fs::read_to_string(config_dir()?.join(LAST)).ok()?;
    let root = PathBuf::from(text.trim());
    root.join(".kb").is_dir().then_some(root)
}

/// Remembers `root` for the next launch. Best effort: a failure only means
/// the app asks next time.
pub fn remember(root: &Path) {
    let Some(dir) = config_dir() else { return };
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join(LAST), root.to_string_lossy().as_bytes());
    }
}

/// The vault to open without asking, from the command line, the
/// environment, the folder the app started in or the last launch.
pub fn pick(arg: Option<PathBuf>, env: Option<PathBuf>, cwd: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(chosen) = arg.or(env) {
        // Named outright: open it even if it isn't a vault yet, so the
        // window says so.
        return Some(root_of(&chosen).unwrap_or(chosen));
    }
    cwd.as_deref().and_then(root_of).or_else(remembered)
}

/// The root of the vault `path` is in.
fn root_of(path: &Path) -> Option<PathBuf> {
    Vault::discover(path, Actor::Human("me".into()))
        .ok()
        .map(|vault| vault.root().to_path_buf())
}

/// Opens the vault `folder` is in, or makes `folder` a vault, with its
/// own git history, if it isn't in one.
pub fn open_or_make(folder: &Path, actor: Actor) -> Result<PathBuf, String> {
    if let Some(root) = root_of(folder) {
        return Ok(root);
    }
    match Vault::init(folder, actor) {
        // Same form as `Vault::discover` gives, so a later open of the
        // same folder names the same root (macOS temp folders sit behind
        // the /var -> /private/var link).
        Ok(vault) => Ok(vault
            .root()
            .canonicalize()
            .unwrap_or_else(|_| vault.root().to_path_buf())),
        Err(Error::AlreadyAVault { path }) => Ok(path),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        Vault::init(dir.path(), Actor::Human("me".into())).unwrap();
        dir
    }

    fn real(path: &Path) -> PathBuf {
        path.canonicalize().unwrap()
    }

    #[test]
    fn the_command_line_comes_first() {
        let a = vault();
        let b = vault();
        let picked = pick(Some(a.path().into()), Some(b.path().into()), Some(b.path().into()));
        assert_eq!(picked.map(|p| real(&p)), Some(real(a.path())));
    }

    #[test]
    fn a_folder_inside_a_vault_opens_the_vault() {
        let a = vault();
        let inside = a.path().join("projects");
        std::fs::create_dir(&inside).unwrap();
        assert_eq!(pick(None, None, Some(inside)).map(|p| real(&p)), Some(real(a.path())));
    }

    #[test]
    fn a_plain_folder_becomes_a_vault() {
        let dir = tempfile::tempdir().unwrap();
        let root = open_or_make(dir.path(), Actor::Human("me".into())).unwrap();
        assert!(root.join(".kb").is_dir());
        assert!(Vault::open(&root, Actor::Human("me".into())).is_ok());
        // Opening it again finds the same vault.
        assert_eq!(open_or_make(dir.path(), Actor::Human("me".into())).unwrap(), root);
    }
}
