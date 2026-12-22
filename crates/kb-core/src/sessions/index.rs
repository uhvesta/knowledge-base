//! The records read once: a cache of the record files, in the vault's
//! `.kb/cache/`, so a question doesn't read thousands of files.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use rusqlite::{Connection, params};

use super::SESSIONS_DIR;
use super::record::Session;
use crate::KB_DIR;
use crate::error::Error;
use crate::memory::terms;

/// Goes up when what's in the table changes.
const VERSION: i64 = 1;

pub(crate) struct Index {
    folder: PathBuf,
    db: Connection,
}

/// A record in the vault.
pub(crate) struct Found {
    /// Its file's name.
    pub(crate) id: String,
    pub(crate) session: Session,
    words: String,
}

impl Found {
    #[cfg(test)]
    pub(super) fn new(id: String, session: Session) -> Found {
        let words = words(&session);
        Found { id, session, words }
    }

    pub(crate) fn has(&self, word: &str) -> bool {
        self.words.contains(&format!(" {word} "))
    }
}

/// When a file changed, and its size.
type Stamp = (i64, i64);

impl Index {
    pub(crate) fn open(root: &Path) -> Result<Index, Error> {
        let folder = root.join(SESSIONS_DIR);
        let path = root.join(KB_DIR).join("cache").join("sessions.sqlite");
        let ready = |db: Connection| -> rusqlite::Result<Index> {
            db.busy_timeout(Duration::from_secs(5))?;
            let index = Index {
                folder: folder.clone(),
                db,
            };
            index.refresh()?;
            Ok(index)
        };
        let _ = fs::create_dir_all(path.parent().unwrap_or(root));
        // It's only a cache. When it can't be used, one in memory does the
        // same, slower.
        Connection::open(&path)
            .and_then(&ready)
            .or_else(|_| Connection::open_in_memory().and_then(&ready))
            .map_err(|e| broken(&path, e))
    }

    fn refresh(&self) -> rusqlite::Result<()> {
        let mut now: BTreeMap<String, Stamp> = BTreeMap::new();
        for entry in fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".md")) else {
                continue;
            };
            let Ok(meta) = entry.metadata() else { continue };
            let changed = meta.modified().ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok());
            let changed = changed.map_or(0, |d| d.as_nanos() as i64);
            now.insert(id.to_string(), (changed, meta.len() as i64));
        }
        if self.version()? == VERSION && self.stamps()? == now {
            return Ok(());
        }
        self.db.execute_batch("BEGIN IMMEDIATE")?;
        let done = self.catch_up(&now);
        self.db
            .execute_batch(if done.is_ok() { "COMMIT" } else { "ROLLBACK" })
            .and(done)
    }

    fn catch_up(&self, now: &BTreeMap<String, Stamp>) -> rusqlite::Result<()> {
        if self.version()? != VERSION {
            self.db.execute_batch(
                "DROP TABLE IF EXISTS sessions;
                 CREATE TABLE sessions (
                    id TEXT PRIMARY KEY, changed INTEGER NOT NULL, size INTEGER NOT NULL, json TEXT, words TEXT
                 ) WITHOUT ROWID;",
            )?;
            self.db.pragma_update(None, "user_version", VERSION)?;
        }
        let before = self.stamps()?;
        for id in before.keys().filter(|id| now.get(*id) != before.get(*id)) {
            self.db
                .prepare_cached("DELETE FROM sessions WHERE id = ?1")?
                .execute([id])?;
        }
        for (id, (changed, size)) in now.iter().filter(|(id, stamp)| before.get(*id) != Some(stamp)) {
            // A file that isn't a record has a row with none in it, so it
            // isn't read again until it changes.
            let read = fs::read_to_string(self.folder.join(format!("{id}.md")));
            let session = read.ok().and_then(|text| Session::parse(&text).ok());
            let words = session.as_ref().map(words);
            let json = session.and_then(|s| serde_json::to_string(&s).ok());
            self.db
                .prepare_cached("INSERT INTO sessions VALUES (?1, ?2, ?3, ?4, ?5)")?
                .execute(params![id, changed, size, json, words])?;
        }
        Ok(())
    }

    fn version(&self) -> rusqlite::Result<i64> {
        self.db.query_row("PRAGMA user_version", [], |r| r.get(0))
    }

    fn stamps(&self) -> rusqlite::Result<BTreeMap<String, Stamp>> {
        self.db
            .prepare_cached("SELECT id, changed, size FROM sessions")?
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect()
    }

    /// Every record, newest first.
    pub(crate) fn all(&self) -> Result<Vec<Found>, Error> {
        let read = || -> rusqlite::Result<Vec<(String, String, String)>> {
            self.db
                .prepare_cached("SELECT id, json, words FROM sessions WHERE json IS NOT NULL")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
        };
        let mut all: Vec<Found> = read()
            .map_err(|e| broken(&self.folder, e))?
            .into_iter()
            .filter_map(|(id, json, words)| {
                let session = serde_json::from_str(&json).ok()?;
                Some(Found { id, session, words })
            })
            .collect();
        all.sort_by(|a, b| (b.session.ended, &b.id).cmp(&(a.session.ended, &a.id)));
        Ok(all)
    }

    /// Files in the folder that couldn't be read as records.
    pub(crate) fn unreadable(&self) -> Result<Vec<String>, Error> {
        self.db
            .prepare_cached("SELECT id FROM sessions WHERE json IS NULL ORDER BY id")
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .map_err(|e| broken(&self.folder, e))
    }
}

/// The words a record can be found by, as recall matches them.
fn words(session: &Session) -> String {
    let asked = session.asked.iter().map(|a| a.text.as_str());
    let commits = session.commits.iter().map(|c| c.summary.as_str());
    let failures = session.failures.iter();
    let failures = failures.flat_map(|f| f.more.iter().chain([&f.error, &f.command]).map(String::as_str));
    let lists = [&session.files, &session.tickets, &session.pulls].into_iter().flatten();
    let rest = [&session.said, &session.repo, &session.branch].into_iter().flatten();
    let all = asked
        .chain(commits)
        .chain(failures)
        .chain(lists.chain(rest).map(String::as_str))
        .chain([session.agent.as_str()]);
    let mut found = String::from(" ");
    for part in all {
        for word in terms(part).keys() {
            if !found.contains(&format!(" {word} ")) {
                found.push_str(word);
                found.push(' ');
            }
        }
    }
    found
}

fn broken(path: &Path, source: rusqlite::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source: std::io::Error::other(source),
    }
}
