//! The global store: one SQLite database per computer that the CLI, the
//! desktop app and the server share. It holds thin pointers to where each
//! vault is, by name, so any of them can open a vault from anywhere, and
//! the settings that hold for every vault (see `settings`).
//!
//! The vaults themselves stay the source of truth. The store only says
//! where they are: deleting it loses names and settings, never notes.
//!
//! It lives in the app's folder: `~/Library/Application Support/Knowledge
//! Base` on macOS, `%APPDATA%\Knowledge Base` on Windows and
//! `~/.config/knowledge-base` elsewhere. `KB_HOME` moves it.

mod layers;
#[cfg(all(feature = "git", not(target_family = "wasm")))]
mod setup;

use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::settings::Settings;
use crate::{Error, KB_DIR};

pub use layers::{Saves, place, settings_at};

/// The store's file, in `dir()`.
pub const FILE: &str = "global.sqlite";

/// What the app wrote before the store, read once to carry it over.
const OLD_LAST_VAULT: &str = "last-vault";

const SCHEMA: i64 = 1;

/// The folder the store is in: `KB_HOME`, else the app's own folder.
pub fn dir() -> Option<PathBuf> {
    for key in ["KB_HOME", "KB_APP_CONFIG"] {
        if let Some(dir) = std::env::var_os(key).filter(|d| !d.is_empty()) {
            return Some(PathBuf::from(dir));
        }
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

/// Where a vault is: which provider serves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "provider", rename_all = "lowercase")]
pub enum Location {
    /// A folder on this computer, read and written directly.
    Folder { root: PathBuf },
    /// Another computer's vault, through its `kb serve` over HTTP.
    Http {
        url: String,
        /// The server's access token. Never printed.
        #[serde(skip)]
        token: Option<String>,
    },
}

impl Location {
    /// How the store keys it: the folder's path or the server's address.
    fn key(&self) -> String {
        match self {
            Location::Folder { root } => root.to_string_lossy().into_owned(),
            Location::Http { url, .. } => url.clone(),
        }
    }

    /// Reads a stored key back.
    fn from_key(key: String, token: Option<String>) -> Location {
        if is_url(&key) {
            Location::Http { url: key, token }
        } else {
            Location::Folder {
                root: PathBuf::from(key),
            }
        }
    }

    /// The folder, for a vault on this computer.
    pub fn root(&self) -> Option<&Path> {
        match self {
            Location::Folder { root } => Some(root),
            Location::Http { .. } => None,
        }
    }
}

impl std::fmt::Display for Location {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Location::Folder { root } => write!(f, "{}", root.display()),
            Location::Http { url, .. } => f.write_str(url),
        }
    }
}

/// `text` is a server's address rather than a folder.
pub fn is_url(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// A server's address as the store keeps it: no trailing slash.
fn clean_url(url: &str) -> Result<String, Error> {
    let url = url.trim().trim_end_matches('/');
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or_default();
    if !is_url(url) || rest.is_empty() || url.contains(char::is_whitespace) || url.contains(['?', '#']) {
        return Err(Error::Invalid(format!(
            "`{url}` isn't a server's address. Write it as http://host:port, without a token in it."
        )));
    }
    Ok(url.to_string())
}

/// A vault the store knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KnownVault {
    /// Its name, unique on this computer: the folder's name unless renamed.
    pub name: String,
    #[serde(flatten)]
    pub location: Location,
    /// Opened when no vault is named and the current folder isn't in one.
    pub default: bool,
    /// The folder is gone or no longer a vault.
    pub missing: bool,
    pub added: Timestamp,
    /// When the CLI, the app or the server last opened it.
    pub used: Timestamp,
}

pub struct Global {
    conn: Connection,
    path: PathBuf,
}

impl Global {
    /// Opens this computer's store, making it if it isn't there.
    pub fn open() -> Result<Global, Error> {
        let dir = dir().ok_or_else(|| {
            Error::Invalid("couldn't find a home folder for the global store. Set KB_HOME to a folder.".into())
        })?;
        Global::in_dir(&dir)
    }

    /// Opens the store in `dir`.
    pub fn in_dir(dir: &Path) -> Result<Global, Error> {
        std::fs::create_dir_all(dir).map_err(|source| Error::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let path = dir.join(FILE);
        let conn = Connection::open(&path).map_err(sql(&path))?;
        let global = Global { conn, path };
        global.setup()?;
        global.carry_over(dir);
        Ok(global)
    }

    /// Where the store's file is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn setup(&self) -> Result<(), Error> {
        // The CLI, the app and the server may all write at once.
        self.conn
            .busy_timeout(Duration::from_secs(5))
            .map_err(sql(&self.path))?;
        let _ = self.conn.pragma_update(None, "journal_mode", "WAL");
        self.conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS vaults (
                    root TEXT PRIMARY KEY,
                    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
                    token TEXT,
                    is_default INTEGER NOT NULL DEFAULT 0,
                    added INTEGER NOT NULL,
                    used INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS settings (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );",
            )
            .map_err(sql(&self.path))?;
        self.conn.execute_batch(layers::TABLES).map_err(sql(&self.path))?;
        self.conn
            .pragma_update(None, "user_version", SCHEMA)
            .map_err(sql(&self.path))?;
        self.carry_over_memory()
    }

    /// Brings in the vault the app remembered before the store, once.
    fn carry_over(&self, dir: &Path) {
        let old = dir.join(OLD_LAST_VAULT);
        let Ok(text) = std::fs::read_to_string(&old) else {
            return;
        };
        let root = PathBuf::from(text.trim());
        if root.join(KB_DIR).is_dir() {
            let _ = self.add(&root, None);
        }
        let _ = std::fs::remove_file(old);
    }

    // Vaults.

    /// Every known vault, the one used last first.
    pub fn vaults(&self) -> Result<Vec<KnownVault>, Error> {
        let mut statement = self
            .conn
            .prepare("SELECT name, root, is_default, added, used, token FROM vaults ORDER BY used DESC, name")
            .map_err(sql(&self.path))?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, bool>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            })
            .map_err(sql(&self.path))?;
        let mut vaults = Vec::new();
        for row in rows {
            let (name, key, default, added, used, token) = row.map_err(sql(&self.path))?;
            let location = Location::from_key(key, token);
            vaults.push(KnownVault {
                name,
                missing: location.root().is_some_and(|root| !root.join(KB_DIR).is_dir()),
                location,
                default,
                added: stamp(added),
                used: stamp(used),
            });
        }
        Ok(vaults)
    }

    /// The vault named `name`, or whose folder is `name`.
    pub fn find(&self, name: &str) -> Result<Option<KnownVault>, Error> {
        let key = if is_url(name) {
            name.trim().trim_end_matches('/').to_string()
        } else {
            let root = Path::new(name);
            root.canonicalize()
                .unwrap_or_else(|_| root.to_path_buf())
                .to_string_lossy()
                .into_owned()
        };
        Ok(self
            .vaults()?
            .into_iter()
            .find(|v| v.name.eq_ignore_ascii_case(name.trim()) || v.location.key() == key))
    }

    /// The vault `name` names, or an error that lists the known ones.
    pub fn get(&self, name: &str) -> Result<KnownVault, Error> {
        self.find(name)?.ok_or_else(|| Error::UnknownVault {
            name: name.to_string(),
            known: self.vaults().unwrap_or_default().into_iter().map(|v| v.name).collect(),
        })
    }

    /// Notes the vault at `root`, or that it was just used: added with the
    /// folder's name (or `name`) if the store didn't know it.
    pub fn add(&self, root: &Path, name: Option<&str>) -> Result<KnownVault, Error> {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        self.add_location(Location::Folder { root }, name)
    }

    /// Notes a vault served by another computer's `kb serve` at `url`, or
    /// that it was just used. A token given replaces the one kept.
    pub fn add_http(&self, url: &str, token: Option<&str>, name: Option<&str>) -> Result<KnownVault, Error> {
        let url = clean_url(url)?;
        let token = token.map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
        self.add_location(Location::Http { url, token }, name)
    }

    fn add_location(&self, location: Location, name: Option<&str>) -> Result<KnownVault, Error> {
        let key = location.key();
        let token = match &location {
            Location::Http { token, .. } => token.clone(),
            Location::Folder { .. } => None,
        };
        // Strictly after the last use, so two uses in one millisecond
        // still come out in order.
        let last: Option<i64> = self
            .conn
            .query_row("SELECT MAX(used) FROM vaults", [], |row| row.get(0))
            .map_err(sql(&self.path))?;
        let now = Timestamp::now().as_millisecond().max(last.map_or(0, |l| l + 1));
        let known: Option<String> = self
            .conn
            .query_row("SELECT name FROM vaults WHERE root = ?1", [&key], |row| row.get(0))
            .optional()
            .map_err(sql(&self.path))?;
        match known {
            Some(current) => {
                self.conn
                    .execute("UPDATE vaults SET used = ?1 WHERE root = ?2", params![now, key])
                    .map_err(sql(&self.path))?;
                if token.is_some() {
                    self.conn
                        .execute("UPDATE vaults SET token = ?1 WHERE root = ?2", params![token, key])
                        .map_err(sql(&self.path))?;
                }
                if let Some(name) = name.filter(|n| !n.trim().eq_ignore_ascii_case(&current)) {
                    return self.rename(&current, name);
                }
            }
            None => {
                let name = match name {
                    Some(name) => {
                        let name = check_name(name)?;
                        if self.find_name(&name)? {
                            return Err(Error::Invalid(format!(
                                "there's a vault called {name} already. Pick another name with --name."
                            )));
                        }
                        name
                    }
                    None => self.free_name(&location)?,
                };
                self.conn
                    .execute(
                        "INSERT INTO vaults (root, name, token, is_default, added, used) VALUES (?1, ?2, ?3, 0, ?4, ?4)",
                        params![key, name, token, now],
                    )
                    .map_err(sql(&self.path))?;
            }
        }
        self.get(&key)
    }

    /// Forgets a vault. Its folder and notes stay as they are.
    pub fn remove(&self, name: &str) -> Result<KnownVault, Error> {
        let vault = self.get(name)?;
        self.conn
            .execute("DELETE FROM vaults WHERE root = ?1", [vault.location.key()])
            .map_err(sql(&self.path))?;
        Ok(vault)
    }

    /// Gives a vault another name.
    pub fn rename(&self, name: &str, new: &str) -> Result<KnownVault, Error> {
        let vault = self.get(name)?;
        let new = check_name(new)?;
        if !new.eq_ignore_ascii_case(&vault.name) && self.find_name(&new)? {
            return Err(Error::Invalid(format!("there's a vault called {new} already.")));
        }
        self.conn
            .execute(
                "UPDATE vaults SET name = ?1 WHERE root = ?2",
                params![new, vault.location.key()],
            )
            .map_err(sql(&self.path))?;
        self.get(&new)
    }

    /// Makes `name` the vault opened when none is named, or with `None`
    /// goes back to the one used last.
    pub fn set_default(&self, name: Option<&str>) -> Result<Option<KnownVault>, Error> {
        let vault = name.map(|name| self.get(name)).transpose()?;
        self.conn
            .execute("UPDATE vaults SET is_default = 0", [])
            .map_err(sql(&self.path))?;
        if let Some(vault) = &vault {
            self.conn
                .execute(
                    "UPDATE vaults SET is_default = 1 WHERE root = ?1",
                    [vault.location.key()],
                )
                .map_err(sql(&self.path))?;
        }
        Ok(vault.map(|v| KnownVault { default: true, ..v }))
    }

    /// The vault to open when none is named: the default if it's still
    /// there, else the one used last that is.
    pub fn default_vault(&self) -> Result<Option<KnownVault>, Error> {
        let vaults: Vec<KnownVault> = self.vaults()?.into_iter().filter(|v| !v.missing).collect();
        Ok(vaults.iter().find(|v| v.default).or_else(|| vaults.first()).cloned())
    }

    /// The vault set with `set_default`, if it's still there. The CLI
    /// opens only this one outside a vault's folder, so an agent never
    /// writes to a vault just because it was used last.
    pub fn chosen_default(&self) -> Result<Option<KnownVault>, Error> {
        Ok(self.vaults()?.into_iter().find(|v| v.default && !v.missing))
    }

    /// Forgets the vaults whose folders are gone, and returns them.
    pub fn prune(&self) -> Result<Vec<KnownVault>, Error> {
        let gone: Vec<KnownVault> = self.vaults()?.into_iter().filter(|v| v.missing).collect();
        for vault in &gone {
            self.conn
                .execute("DELETE FROM vaults WHERE root = ?1", [vault.location.key()])
                .map_err(sql(&self.path))?;
        }
        Ok(gone)
    }

    fn find_name(&self, name: &str) -> Result<bool, Error> {
        self.conn
            .query_row("SELECT 1 FROM vaults WHERE name = ?1", [name], |_| Ok(()))
            .optional()
            .map(|found| found.is_some())
            .map_err(sql(&self.path))
    }

    /// The folder's name, or with a number after it if that's taken.
    fn free_name(&self, location: &Location) -> Result<String, Error> {
        let base = match location {
            Location::Folder { root } => root.file_name().map(|n| n.to_string_lossy().trim().to_string()),
            // The host, such as `devbox` for http://devbox:7777.
            Location::Http { url, .. } => url
                .split_once("://")
                .and_then(|(_, rest)| rest.split(['/', ':']).next())
                .map(str::to_string),
        }
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "vault".into());
        let mut name = base.clone();
        let mut n = 2;
        while self.find_name(&name)? {
            name = format!("{base}-{n}");
            n += 1;
        }
        Ok(name)
    }

    // Settings.

    /// The settings, with defaults for any never set.
    pub fn settings(&self) -> Result<Settings, Error> {
        let mut statement = self
            .conn
            .prepare("SELECT key, value FROM settings")
            .map_err(sql(&self.path))?;
        let rows = statement
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .map_err(sql(&self.path))?;
        let mut settings = Settings::default();
        for row in rows {
            let (key, value) = row.map_err(sql(&self.path))?;
            // A setting a newer kb wrote, or a bad value, keeps its default.
            let _ = settings.set(&key, &value);
        }
        Ok(settings)
    }

    /// Changes one setting, and returns them all.
    pub fn set(&self, key: &str, value: &str) -> Result<Settings, Error> {
        let mut settings = self.settings()?;
        settings.set(key, value)?;
        let entries = settings.entries();
        let key = crate::settings::canonical(key);
        let (name, value) = entries
            .iter()
            .find(|(name, _)| Some(*name) == key)
            .expect("a setting that was set");
        self.conn
            .execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![name, value],
            )
            .map_err(sql(&self.path))?;
        Ok(settings)
    }
}

/// This computer's settings, or the defaults if the store can't be read.
pub fn settings() -> Settings {
    Global::open().and_then(|g| g.settings()).unwrap_or_default()
}

/// Notes that the vault at `root` was used. Best effort: a store that
/// can't be written only means the vault isn't listed.
pub fn used(root: &Path) {
    if let Ok(global) = Global::open() {
        let _ = global.add(root, None);
    }
}

fn check_name(name: &str) -> Result<String, Error> {
    let name = name.trim();
    if name.is_empty() || name.contains(['/', '\\']) || name.chars().any(char::is_control) {
        return Err(Error::Invalid(format!(
            "`{name}` can't be a vault's name: use letters, numbers, spaces or dashes, and no slashes."
        )));
    }
    Ok(name.to_string())
}

fn stamp(ms: i64) -> Timestamp {
    Timestamp::from_millisecond(ms).unwrap_or(Timestamp::UNIX_EPOCH)
}

fn sql(path: &Path) -> impl Fn(rusqlite::Error) -> Error + '_ {
    move |source| {
        Error::Invalid(format!(
            "the global store at {} couldn't be read or written: {source}",
            path.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Actor, Vault};

    fn vault(parent: &Path, name: &str) -> PathBuf {
        let root = parent.join(name);
        std::fs::create_dir_all(&root).unwrap();
        Vault::init(&root, Actor::Human("me".into())).unwrap();
        root.canonicalize().unwrap()
    }

    #[test]
    fn knows_vaults_by_name_and_opens_the_default() {
        let home = tempfile::tempdir().unwrap();
        let folders = tempfile::tempdir().unwrap();
        let global = Global::in_dir(home.path()).unwrap();
        let work = vault(folders.path(), "work");
        let other = folders.path().join("other");
        let notes = vault(&other, "work");

        assert_eq!(global.add(&work, None).unwrap().name, "work");
        // Same folder name: a number keeps the names apart.
        assert_eq!(global.add(&notes, None).unwrap().name, "work-2");
        // Used last opens when none is named.
        assert_eq!(
            global.default_vault().unwrap().unwrap().location.root(),
            Some(notes.as_path())
        );
        assert!(global.chosen_default().unwrap().is_none());
        global.set_default(Some("WORK")).unwrap();
        assert_eq!(global.chosen_default().unwrap().unwrap().name, "work");
        global.add(&notes, None).unwrap();
        assert_eq!(
            global.default_vault().unwrap().unwrap().location.root(),
            Some(work.as_path())
        );

        assert_eq!(
            global.rename("work-2", "notes").unwrap().location.root(),
            Some(notes.as_path())
        );
        assert!(global.rename("notes", "work").is_err());
        assert_eq!(global.get(notes.to_str().unwrap()).unwrap().name, "notes");
        assert!(matches!(global.get("nope"), Err(Error::UnknownVault { .. })));

        std::fs::remove_dir_all(&notes).unwrap();
        assert!(global.find("notes").unwrap().unwrap().missing);
        assert_eq!(global.prune().unwrap().len(), 1);
        assert_eq!(global.vaults().unwrap().len(), 1);
        global.remove("work").unwrap();
        assert!(global.vaults().unwrap().is_empty());
        assert!(work.join(KB_DIR).is_dir());
    }

    #[test]
    fn keeps_settings_and_carries_over_the_apps_last_vault() {
        let home = tempfile::tempdir().unwrap();
        let folders = tempfile::tempdir().unwrap();
        let root = vault(folders.path(), "notes");
        std::fs::write(home.path().join(OLD_LAST_VAULT), root.to_string_lossy().as_bytes()).unwrap();
        let global = Global::in_dir(home.path()).unwrap();
        assert_eq!(global.vaults().unwrap()[0].location.root(), Some(root.as_path()));
        assert!(!home.path().join(OLD_LAST_VAULT).exists());

        assert!(global.settings().unwrap().todos);
        assert!(!global.set("todos", "off").unwrap().todos);
        // Another program opening the same store sees it.
        assert!(!Global::in_dir(home.path()).unwrap().settings().unwrap().todos);
        assert!(global.set("todos", "on").unwrap().todos);
    }

    #[test]
    fn knows_vaults_on_other_computers_by_address() {
        let home = tempfile::tempdir().unwrap();
        let global = Global::in_dir(home.path()).unwrap();
        let known = global.add_http("http://devbox:7777/", Some("secret"), None).unwrap();
        assert_eq!(known.name, "devbox");
        assert_eq!(
            known.location,
            Location::Http {
                url: "http://devbox:7777".into(),
                token: Some("secret".into())
            }
        );
        assert!(!known.missing);
        // The token isn't printed.
        let json = serde_json::to_string(&known).unwrap();
        assert!(
            json.contains("\"provider\":\"http\"") && !json.contains("secret"),
            "{json}"
        );
        // Found by address, and a new token replaces the old one.
        global.add_http("http://devbox:7777", Some("newer"), None).unwrap();
        let found = global.get("http://devbox:7777/").unwrap();
        assert_eq!(
            found.location,
            Location::Http {
                url: "http://devbox:7777".into(),
                token: Some("newer".into())
            }
        );
        assert!(global.add_http("devbox:7777", None, None).is_err());
        assert!(global.add_http("http://devbox:7777/?token=x", None, None).is_err());
    }
}
