//! Which vault the desktop app opens: the one named on the command line,
//! else `KB_VAULT`, else the vault the app was started inside, else the
//! default vault, else the one used last, from the store of vaults the CLI
//! shares. With none of those, it asks.

use std::path::{Path, PathBuf};

use kb_core::{Actor, Error, Vault};

/// The vaults this computer knows, in the store the CLI shares: the one
/// used last first, with its name. Folders that are gone are left out.
pub fn known() -> Vec<(String, PathBuf)> {
    let Ok(global) = kb_core::global::Global::open() else {
        return Vec::new();
    };
    global
        .vaults()
        .unwrap_or_default()
        .into_iter()
        .filter(|v| !v.missing)
        .filter_map(|v| Some((v.name.clone(), v.location.root()?.to_path_buf())))
        .collect()
}

/// The vault the app opens when none is named: the default the CLI set,
/// else the one used last, if it's still there.
pub fn remembered() -> Option<PathBuf> {
    let global = kb_core::global::Global::open().ok()?;
    let vault = global.default_vault().ok()??;
    let root = vault.location.root()?.to_path_buf();
    root.join(".kb").is_dir().then_some(root)
}

/// Adds `root` to the store, as the vault used last. Best effort: a
/// failure only means the app asks next time.
pub fn remember(root: &Path) {
    if let Ok(global) = kb_core::global::Global::open() {
        let _ = global.add(root, None);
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
