//! Memory's switches and which vault each folder's agents save to.

use std::path::{Path, PathBuf};

use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};

use super::{Global, Location, is_url, sql};
use crate::Error;
use crate::layers::{Layer, SavesTo, Switches};
use crate::settings::Settings;

/// Any folder without a vault of its own.
const ANY: &str = "";

pub(super) const TABLES: &str = "CREATE TABLE IF NOT EXISTS memory (
        vault TEXT PRIMARY KEY,
        lessons INTEGER NOT NULL DEFAULT 0,
        history INTEGER NOT NULL DEFAULT 0,
        speak INTEGER NOT NULL DEFAULT 0,
        history_since INTEGER
    );
    CREATE TABLE IF NOT EXISTS memory_folders (
        folder TEXT PRIMARY KEY,
        vault TEXT
    );";

/// What a folder's agents save to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saves {
    /// The vault with this place: its folder or its server's address.
    To(String),
    Nothing,
}

impl Global {
    /// Before 0.3.40 one switch turned lessons on for every vault. It's
    /// carried over to the vaults there are, once.
    pub(super) fn carry_over_memory(&self) -> Result<(), Error> {
        let fail = sql(&self.path);
        let was: Option<String> = self
            .conn
            .query_row("SELECT value FROM settings WHERE key = 'memory'", [], |r| r.get(0))
            .optional()
            .map_err(&fail)?;
        let Some(was) = was else { return Ok(()) };
        if was == "on" {
            self.conn
                .execute(
                    "INSERT OR IGNORE INTO memory (vault, lessons) SELECT root, 1 FROM vaults",
                    [],
                )
                .map_err(&fail)?;
        }
        self.conn
            .execute("DELETE FROM settings WHERE key = 'memory'", [])
            .map_err(&fail)?;
        Ok(())
    }

    /// Which parts of memory are on for a vault.
    pub fn switches(&self, vault: &Location) -> Result<Switches, Error> {
        let row = self.conn.query_row(
            "SELECT lessons, history, speak, history_since FROM memory WHERE vault = ?1",
            [place(vault)],
            |r| {
                let since: Option<i64> = r.get(3)?;
                Ok(Switches {
                    lessons: r.get(0)?,
                    history: r.get(1)?,
                    speak: r.get(2)?,
                    history_since: since.and_then(|ms| Timestamp::from_millisecond(ms).ok()),
                })
            },
        );
        Ok(row.optional().map_err(sql(&self.path))?.unwrap_or_default())
    }

    /// Turns a part of memory on or off for a vault. What's saved stays.
    pub fn switch(&self, vault: &Location, layer: Layer, on: bool) -> Result<Switches, Error> {
        let before = self.switches(vault)?;
        let since = match layer {
            Layer::History if on && !before.history => Some(crate::clock::now()),
            _ => before.history_since,
        };
        let now = Switches {
            lessons: if layer == Layer::Lessons { on } else { before.lessons },
            history: if layer == Layer::History { on } else { before.history },
            speak: if layer == Layer::Speak { on } else { before.speak },
            history_since: since,
        };
        self.conn
            .execute(
                "INSERT INTO memory VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(vault) DO UPDATE SET
                 lessons = excluded.lessons, history = excluded.history, speak = excluded.speak,
                 history_since = excluded.history_since",
                params![
                    place(vault),
                    now.lessons,
                    now.history,
                    now.speak,
                    now.history_since.map(Timestamp::as_millisecond)
                ],
            )
            .map_err(sql(&self.path))?;
        self.switches(vault)
    }

    /// The settings as they hold for one vault.
    pub fn settings_for(&self, vault: &Location) -> Result<Settings, Error> {
        let switches = self.switches(vault)?;
        Ok(Settings {
            memory: switches.is_on(Layer::Lessons),
            history: switches.is_on(Layer::History),
            speak: switches.is_on(Layer::Speak),
            ..self.settings()?
        })
    }

    /// The vaults that folders' agents save to: those with a vault of their
    /// own, then any other if that was ever set.
    pub fn save_folders(&self) -> Result<Vec<SavesTo>, Error> {
        let fail = sql(&self.path);
        let mut statement = self
            .conn
            .prepare("SELECT folder, vault FROM memory_folders ORDER BY folder = '', folder")
            .map_err(&fail)?;
        let rows = statement
            .query_map([], |r| {
                let folder: String = r.get(0)?;
                Ok(SavesTo {
                    shown: folder.clone(),
                    folder: Some(folder).filter(|f| f != ANY),
                    vault: r.get(1)?,
                    unset: false,
                })
            })
            .map_err(&fail)?;
        rows.collect::<Result<_, _>>().map_err(&fail)
    }

    /// Has agents in `folder`, or in any without its own, save to `vault`,
    /// or nothing at all.
    pub fn save_to(&self, folder: Option<&Path>, vault: Option<&Location>) -> Result<(), Error> {
        let folder = folder.map_or(ANY.to_string(), key);
        self.conn
            .execute(
                "INSERT INTO memory_folders VALUES (?1, ?2) ON CONFLICT(folder) DO UPDATE SET vault = excluded.vault",
                params![folder, vault.map(place)],
            )
            .map_err(sql(&self.path))?;
        Ok(())
    }

    /// Takes a folder's own choice away. Says whether it had one.
    pub fn forget_folder(&self, folder: Option<&Path>) -> Result<bool, Error> {
        let folder = folder.map_or(ANY.to_string(), key);
        let gone = self
            .conn
            .execute("DELETE FROM memory_folders WHERE folder = ?1", [folder])
            .map_err(sql(&self.path))?;
        Ok(gone > 0)
    }

    /// What agents in `folder` save to: the choice made for it or for the
    /// closest folder around it.
    pub fn saves_in(&self, folder: &Path) -> Result<Option<Saves>, Error> {
        let folder = PathBuf::from(key(folder));
        let all = self.save_folders()?;
        let closest = all
            .into_iter()
            .filter(|s| s.folder.as_ref().is_some_and(|f| folder.starts_with(f)))
            .max_by_key(|s| s.folder.as_ref().map_or(0, String::len));
        Ok(closest.map(saves))
    }

    /// What agents save to in a folder that has no choice of its own.
    pub fn saves_elsewhere(&self) -> Result<Option<Saves>, Error> {
        let any = self.save_folders()?.into_iter().find(|s| s.folder.is_none());
        Ok(any.map(saves))
    }

    /// The vault at a place, whether or not it's in the list.
    pub fn at(&self, vault: &str) -> Location {
        match self.find(vault) {
            Ok(Some(known)) => known.location,
            _ if is_url(vault) => Location::Http {
                url: vault.to_string(),
                token: None,
            },
            _ => Location::Folder { root: vault.into() },
        }
    }
}

fn saves(row: SavesTo) -> Saves {
    row.vault.map_or(Saves::Nothing, Saves::To)
}

/// How a vault is kept: its whole folder or its server's address.
pub fn place(vault: &Location) -> String {
    match vault {
        Location::Folder { root } => key(root),
        Location::Http { url, .. } => url.trim_end_matches('/').to_string(),
    }
}

fn key(folder: &Path) -> String {
    let whole = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
    whole.to_string_lossy().into_owned()
}

/// The settings as they hold for the vault in this folder, or the defaults
/// if the store can't be read.
pub fn settings_at(root: &Path) -> Settings {
    let vault = Location::Folder { root: root.into() };
    Global::open().and_then(|g| g.settings_for(&vault)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_vault_has_its_own_switches() {
        let dir = tempfile::tempdir().unwrap();
        let global = Global::in_dir(&dir.path().join("home")).unwrap();
        let at = |name: &str| {
            let root = dir.path().join(name);
            std::fs::create_dir_all(root.join(".kb")).unwrap();
            Location::Folder { root }
        };
        let (notes, work) = (at("notes"), at("work"));
        assert_eq!(global.switches(&notes).unwrap(), Switches::default());
        global.switch(&notes, Layer::Speak, true).unwrap();
        assert!(!global.settings_for(&notes).unwrap().speak, "history is off");
        let on = global.switch(&notes, Layer::History, true).unwrap();
        assert!(on.history && on.history_since.is_some());
        let settings = global.settings_for(&notes).unwrap();
        assert!(settings.speak && settings.history && !settings.memory);
        assert_eq!(global.switches(&work).unwrap(), Switches::default());
        let again = global.switch(&notes, Layer::History, true).unwrap();
        assert_eq!(again.history_since, on.history_since);
    }

    #[test]
    fn a_folder_uses_the_closest_choice() {
        let dir = tempfile::tempdir().unwrap();
        let global = Global::in_dir(&dir.path().join("home")).unwrap();
        let folder = |name: &str| {
            let folder = dir.path().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            folder
        };
        let (work, secret, workshop) = (folder("work"), folder("work/secret/deep"), folder("workshop"));
        let vault = Location::Http {
            url: "http://devbox:7787".into(),
            token: None,
        };
        global.save_to(Some(&work), Some(&vault)).unwrap();
        global.save_to(Some(&dir.path().join("work/secret")), None).unwrap();
        let to = Some(Saves::To("http://devbox:7787".into()));
        assert_eq!(global.saves_in(&work).unwrap(), to);
        assert_eq!(global.saves_in(&secret).unwrap(), Some(Saves::Nothing));
        assert_eq!(global.saves_in(&workshop).unwrap(), None);
        assert_eq!(global.saves_elsewhere().unwrap(), None);
        global.save_to(None, Some(&vault)).unwrap();
        assert_eq!(global.saves_elsewhere().unwrap(), to);
        assert_eq!(global.save_folders().unwrap().last().unwrap().folder, None);
        assert!(global.forget_folder(Some(&work)).unwrap());
        assert_eq!(global.saves_in(&work).unwrap(), None);
    }

    #[test]
    fn the_old_switch_carries_over_once() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let root = dir.path().join("notes");
        std::fs::create_dir_all(root.join(".kb")).unwrap();
        let global = Global::in_dir(&home).unwrap();
        global.add(&root, None).unwrap();
        global
            .conn
            .execute("INSERT INTO settings VALUES ('memory', 'on')", [])
            .unwrap();
        let notes = Location::Folder { root };
        let global = Global::in_dir(&home).unwrap();
        assert!(global.switches(&notes).unwrap().lessons);
        global.switch(&notes, Layer::Lessons, false).unwrap();
        assert!(!Global::in_dir(&home).unwrap().switches(&notes).unwrap().lessons);
    }
}
