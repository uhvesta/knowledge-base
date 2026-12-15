//! A SQLite index of a vault, kept in `.kb/cache/index.sqlite`.
//!
//! The markdown files and git stay the source of truth; the index is a cache
//! that can be deleted at any time. It holds each note's summary for fast
//! lists, a full-text index for search, and the note's text compressed with
//! zstd. Text is also kept, compressed and content-addressed, for versions
//! read from history, so the history view doesn't go back to git each time.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use kb_core::{Filter, NoteSummary, Status, Vault};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

/// The zstd level for stored text: fast, and about 3–4× smaller for prose.
const LEVEL: i32 = 3;

/// Bumped when the schema changes; an older index is rebuilt.
const SCHEMA: i64 = 2;

#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("the index at {path} couldn't be opened or updated: {source}. Delete it and it will be rebuilt.")]
    Sqlite {
        path: PathBuf,
        #[source]
        source: rusqlite::Error,
    },

    #[error("couldn't compress or decompress note text: {0}")]
    Compression(#[source] std::io::Error),

    #[error(transparent)]
    Vault(#[from] kb_core::Error),
}

/// What a sync changed.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct SyncStats {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    /// Files that couldn't be read as notes, with why.
    pub skipped: Vec<(String, String)>,
}

impl SyncStats {
    pub fn changed(&self) -> bool {
        self.added + self.updated + self.removed > 0
    }
}

/// How much space the index uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Stats {
    pub notes: u64,
    /// The notes' text, uncompressed.
    pub text_bytes: u64,
    /// The same text as stored.
    pub stored_bytes: u64,
    pub history_blobs: u64,
}

/// A search result from the index.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hit {
    #[serde(flatten)]
    pub note: NoteSummary,
    pub snippet: Option<String>,
}

pub struct Index {
    path: PathBuf,
    conn: Connection,
}

impl Index {
    /// Opens the index for a vault, creating it if needed.
    pub fn open(vault_root: &Path) -> Result<Index, IndexError> {
        let dir = vault_root.join(".kb").join("cache");
        std::fs::create_dir_all(&dir).map_err(|e| IndexError::Sqlite {
            path: dir.clone(),
            source: rusqlite::Error::ToSqlConversionFailure(Box::new(e)),
        })?;
        Index::open_at(&dir.join("index.sqlite"))
    }

    pub fn open_at(path: &Path) -> Result<Index, IndexError> {
        let conn = Connection::open(path).map_err(|source| IndexError::Sqlite {
            path: path.into(),
            source,
        })?;
        let index = Index {
            path: path.into(),
            conn,
        };
        // Another process can hold the cache for a moment (a server that
        // is shutting down as the next starts), so wait rather than fail.
        index.sql(index.conn.busy_timeout(std::time::Duration::from_secs(5)))?;
        index.migrate()?;
        Ok(index)
    }

    fn sql<T>(&self, result: rusqlite::Result<T>) -> Result<T, IndexError> {
        result.map_err(|source| IndexError::Sqlite {
            path: self.path.clone(),
            source,
        })
    }

    fn migrate(&self) -> Result<(), IndexError> {
        let version: i64 = self.sql(self.conn.query_row("PRAGMA user_version", [], |r| r.get(0)))?;
        if version == SCHEMA {
            return Ok(());
        }
        self.sql(self.conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             DROP TABLE IF EXISTS notes;
             DROP TABLE IF EXISTS notes_fts;
             DROP TABLE IF EXISTS blobs;
             DROP TABLE IF EXISTS fts_rows;
             CREATE TABLE notes (
                 path TEXT PRIMARY KEY,
                 id TEXT NOT NULL,
                 title TEXT NOT NULL,
                 kind TEXT,
                 status TEXT NOT NULL,
                 tags TEXT NOT NULL,
                 created TEXT,
                 due TEXT,
                 mtime INTEGER NOT NULL,
                 size INTEGER NOT NULL,
                 text_len INTEGER NOT NULL,
                 text BLOB NOT NULL
             );
             CREATE INDEX notes_id ON notes(id);
             CREATE INDEX notes_status ON notes(status);
             CREATE VIRTUAL TABLE notes_fts USING fts5(
                 title, tags, body, content = '', contentless_delete = 1, tokenize = 'unicode61 remove_diacritics 2'
             );
             CREATE TABLE fts_rows (path TEXT PRIMARY KEY, rowid INTEGER NOT NULL);
             CREATE TABLE blobs (
                 key TEXT PRIMARY KEY,
                 len INTEGER NOT NULL,
                 data BLOB NOT NULL
             );",
        ))?;
        self.sql(self.conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA};")))?;
        Ok(())
    }

    /// Brings the index up to date with the files: re-reads files whose
    /// size or modification time changed and drops ones that are gone.
    pub fn sync(&mut self, vault: &Vault) -> Result<SyncStats, IndexError> {
        let mut known: HashMap<String, (i64, i64)> = HashMap::new();
        {
            let mut stmt = self.sql(self.conn.prepare("SELECT path, mtime, size FROM notes"))?;
            let rows = self.sql(stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?)))))?;
            for row in rows {
                let (path, stamp) = self.sql(row)?;
                known.insert(path, stamp);
            }
        }
        let mut stats = SyncStats::default();
        let paths = vault.note_paths()?;
        let index_path = self.path.clone();
        let fail = |source| IndexError::Sqlite {
            path: index_path.clone(),
            source,
        };
        let tx = self.conn.transaction().map_err(fail)?;
        for path in &paths {
            let stamp = file_stamp(&vault.root().join(path));
            let previous = known.remove(path);
            if previous == Some(stamp) {
                continue;
            }
            match vault.read(path) {
                Ok(stored) => {
                    let text = stored.note.to_markdown();
                    write_note(&tx, path, &stored.summary, stamp, &text, stored.note.body()).map_err(fail)?;
                    if previous.is_some() {
                        stats.updated += 1
                    } else {
                        stats.added += 1
                    }
                }
                Err(err) => {
                    remove_note(&tx, path).map_err(fail)?;
                    stats.skipped.push((path.clone(), err.to_string()));
                }
            }
        }
        for path in known.keys() {
            remove_note(&tx, path).map_err(fail)?;
            stats.removed += 1;
        }
        tx.commit().map_err(fail)?;
        Ok(stats)
    }

    pub fn list(&self, filter: &Filter) -> Result<Vec<NoteSummary>, IndexError> {
        let mut stmt = self.sql(self.conn.prepare(
            "SELECT id, title, path, kind, status, tags, created, due FROM notes
             WHERE (?1 IS NULL OR status = ?1) AND (?2 IS NULL OR kind = ?2)
             ORDER BY title COLLATE NOCASE",
        ))?;
        let status = filter.status.map(|s| s.to_string());
        let rows = self.sql(stmt.query_map(params![status, filter.kind], summary_row))?;
        let mut out = Vec::new();
        for row in rows {
            let note = self.sql(row)?;
            if filter
                .tag
                .as_ref()
                .is_none_or(|t| note.tags.iter().any(|x| x.eq_ignore_ascii_case(t)))
            {
                out.push(note);
            }
        }
        Ok(out)
    }

    /// How many notes have each status.
    pub fn counts(&self) -> Result<Vec<(Status, u64)>, IndexError> {
        let mut out: Vec<(Status, u64)> = Status::ALL.iter().map(|s| (*s, 0)).collect();
        let mut stmt = self.sql(self.conn.prepare("SELECT status, count(*) FROM notes GROUP BY status"))?;
        let rows = self.sql(stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))))?;
        for row in rows {
            let (status, n) = self.sql(row)?;
            if let Some(slot) = out.iter_mut().find(|(s, _)| s.as_str() == status) {
                slot.1 = n as u64;
            }
        }
        Ok(out)
    }

    /// Full-text search over titles, tags and bodies. Every word must
    /// match, as a prefix; titles weigh most.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>, IndexError> {
        let words: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(|w| format!("\"{}\"*", w.to_lowercase()))
            .collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.sql(self.conn.prepare(
            "SELECT n.id, n.title, n.path, n.kind, n.status, n.tags, n.created, n.due, n.text
             FROM notes_fts f JOIN fts_rows r ON r.rowid = f.rowid JOIN notes n ON n.path = r.path
             WHERE notes_fts MATCH ?1
             ORDER BY bm25(notes_fts, 10.0, 5.0, 1.0)
             LIMIT ?2",
        ))?;
        let rows = self.sql(stmt.query_map(params![words.join(" AND "), limit as i64], |r| {
            Ok((summary_row(r)?, r.get::<_, Vec<u8>>(8)?))
        }))?;
        let mut hits = Vec::new();
        for row in rows {
            let (note, text) = self.sql(row)?;
            let text = decompress(&text)?;
            hits.push(Hit {
                snippet: snippet(&text, &query.to_lowercase()),
                note,
            });
        }
        Ok(hits)
    }

    /// A note's whole markdown text, as last indexed.
    pub fn text(&self, path: &str) -> Result<Option<String>, IndexError> {
        let data: Option<Vec<u8>> = self.sql(
            self.conn
                .query_row("SELECT text FROM notes WHERE path = ?1", [path], |r| r.get(0))
                .optional(),
        )?;
        data.map(|d| decompress(&d)).transpose()
    }

    /// Text kept under a key, such as `<commit>:<path>` for a version from
    /// history.
    pub fn blob(&self, key: &str) -> Result<Option<String>, IndexError> {
        let data: Option<Vec<u8>> = self.sql(
            self.conn
                .query_row("SELECT data FROM blobs WHERE key = ?1", [key], |r| r.get(0))
                .optional(),
        )?;
        data.map(|d| decompress(&d)).transpose()
    }

    pub fn put_blob(&self, key: &str, text: &str) -> Result<(), IndexError> {
        let data = compress(text)?;
        self.sql(self.conn.execute(
            "INSERT OR REPLACE INTO blobs (key, len, data) VALUES (?1, ?2, ?3)",
            params![key, text.len() as i64, data],
        ))?;
        Ok(())
    }

    pub fn stats(&self) -> Result<Stats, IndexError> {
        self.sql(self.conn.query_row(
            "SELECT count(*), coalesce(sum(text_len), 0), coalesce(sum(length(text)), 0),
                    (SELECT count(*) FROM blobs) FROM notes",
            [],
            |r| {
                let n = |i: usize| r.get::<_, i64>(i).map(|v| v as u64);
                Ok(Stats {
                    notes: n(0)?,
                    text_bytes: n(1)?,
                    stored_bytes: n(2)?,
                    history_blobs: n(3)?,
                })
            },
        ))
    }
}

fn summary_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<NoteSummary> {
    let status: String = r.get(4)?;
    let tags: String = r.get(5)?;
    Ok(NoteSummary {
        id: r.get(0)?,
        title: r.get(1)?,
        path: r.get(2)?,
        kind: r.get(3)?,
        status: status.parse().unwrap_or_default(),
        tags: serde_json::from_str(&tags).unwrap_or_default(),
        created: r.get(6)?,
        due: r.get::<_, Option<String>>(7)?.and_then(|d| d.parse().ok()),
    })
}

fn write_note(
    tx: &rusqlite::Transaction<'_>,
    path: &str,
    note: &NoteSummary,
    (mtime, size): (i64, i64),
    text: &str,
    body: &str,
) -> rusqlite::Result<()> {
    let data = compress(text).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    let tags = serde_json::to_string(&note.tags).unwrap_or_else(|_| "[]".into());
    tx.execute(
        "INSERT OR REPLACE INTO notes (path, id, title, kind, status, tags, created, due, mtime, size, text_len, text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            path,
            note.id,
            note.title,
            note.kind,
            note.status.as_str(),
            tags,
            note.created,
            note.due.map(|d| d.to_string()),
            mtime,
            size,
            text.len() as i64,
            data
        ],
    )?;
    remove_fts(tx, path)?;
    tx.execute(
        "INSERT INTO notes_fts (title, tags, body) VALUES (?1, ?2, ?3)",
        params![note.title, note.tags.join(" "), body],
    )?;
    tx.execute(
        "INSERT INTO fts_rows (path, rowid) VALUES (?1, last_insert_rowid())",
        [path],
    )?;
    Ok(())
}

fn remove_fts(tx: &rusqlite::Transaction<'_>, path: &str) -> rusqlite::Result<()> {
    let row: Option<i64> = tx
        .query_row("SELECT rowid FROM fts_rows WHERE path = ?1", [path], |r| r.get(0))
        .optional()?;
    if let Some(rowid) = row {
        tx.execute("DELETE FROM notes_fts WHERE rowid = ?1", [rowid])?;
        tx.execute("DELETE FROM fts_rows WHERE path = ?1", [path])?;
    }
    Ok(())
}

fn remove_note(tx: &rusqlite::Transaction<'_>, path: &str) -> rusqlite::Result<()> {
    remove_fts(tx, path)?;
    tx.execute("DELETE FROM notes WHERE path = ?1", [path])?;
    Ok(())
}

fn file_stamp(path: &Path) -> (i64, i64) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (0, -1);
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    (mtime, meta.len() as i64)
}

fn compress(text: &str) -> Result<Vec<u8>, IndexError> {
    zstd::encode_all(text.as_bytes(), LEVEL).map_err(IndexError::Compression)
}

fn decompress(data: &[u8]) -> Result<String, IndexError> {
    let bytes = zstd::decode_all(data).map_err(IndexError::Compression)?;
    String::from_utf8(bytes)
        .map_err(|e| IndexError::Compression(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))
}

/// About 120 characters of the body around the first query word.
fn snippet(text: &str, query: &str) -> Option<String> {
    let body = text
        .strip_prefix("---")
        .and_then(|rest| rest.find("\n---").map(|end| &rest[end + 4..]))
        .unwrap_or(text);
    let lower = body.to_lowercase();
    let word = query.split_whitespace().find(|w| lower.contains(*w))?;
    let at = lower.find(word)?;
    // Lowercasing can change byte offsets outside ASCII; fall back to the start.
    let at = if body.is_char_boundary(at) { at } else { 0 };
    let start = body[..at].char_indices().rev().nth(50).map(|(i, _)| i).unwrap_or(0);
    let end = body[at..]
        .char_indices()
        .nth(70)
        .map(|(i, _)| at + i)
        .unwrap_or(body.len());
    let text = body[start..end].split_whitespace().collect::<Vec<_>>().join(" ");
    Some(format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        text,
        if end < body.len() { "…" } else { "" }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kb_core::{Actor, NewNote};

    fn vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::init(dir.path(), Actor::Cli { machine: "test".into() }).unwrap();
        (dir, vault)
    }

    fn new(vault: &Vault, title: &str, body: &str) {
        vault
            .create(NewNote {
                title: title.into(),
                body: Some(body.into()),
                ..NewNote::default()
            })
            .unwrap();
    }

    #[test]
    fn sync_adds_updates_and_removes() {
        let (dir, vault) = vault();
        new(&vault, "Sync engine", "How sync works.");
        let mut index = Index::open(dir.path()).unwrap();
        let stats = index.sync(&vault).unwrap();
        assert_eq!(stats.added, 1);
        assert!(!index.sync(&vault).unwrap().changed());

        vault.set_status("Sync engine", Status::Active, None).unwrap();
        new(&vault, "Git primer", "Basics.");
        let stats = index.sync(&vault).unwrap();
        assert_eq!((stats.added, stats.updated), (1, 1));
        assert_eq!(index.counts().unwrap()[1], (Status::Active, 1));

        std::fs::remove_file(dir.path().join("git-primer.md")).unwrap();
        assert_eq!(index.sync(&vault).unwrap().removed, 1);
        assert_eq!(index.list(&Filter::default()).unwrap().len(), 1);
    }

    #[test]
    fn search_matches_prefixes_and_ranks_titles_first() {
        let (dir, vault) = vault();
        new(&vault, "Notes", "The sync engine runs often.");
        new(&vault, "Sync engine design", "Design.");
        let mut index = Index::open(dir.path()).unwrap();
        index.sync(&vault).unwrap();
        let hits = index.search("syn", 10).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].note.title, "Sync engine design");
        assert!(hits[1].snippet.as_deref().unwrap().contains("sync engine runs"));
        assert!(index.search("sync zebra", 10).unwrap().is_empty());
        assert!(index.search("\"; DROP TABLE notes; --", 10).unwrap().is_empty());
    }

    #[test]
    fn text_is_stored_compressed_and_read_back_whole() {
        let (dir, vault) = vault();
        let body = "Each vault is a git repository with markdown notes. ".repeat(200);
        new(&vault, "Long", &body);
        let mut index = Index::open(dir.path()).unwrap();
        index.sync(&vault).unwrap();
        let text = index.text("long.md").unwrap().unwrap();
        assert!(text.contains(body.trim()));
        let stats = index.stats().unwrap();
        assert!(stats.stored_bytes * 10 < stats.text_bytes, "{stats:?}");

        index.put_blob("abc:long.md", &text).unwrap();
        assert_eq!(index.blob("abc:long.md").unwrap().as_deref(), Some(text.as_str()));
    }

    #[test]
    fn a_broken_note_is_skipped_not_fatal() {
        let (dir, vault) = vault();
        new(&vault, "Fine", "ok");
        std::fs::write(dir.path().join("bad.md"), "---\nstatus: nonsense\n---\n").unwrap();
        let mut index = Index::open(dir.path()).unwrap();
        let stats = index.sync(&vault).unwrap();
        assert_eq!(stats.added, 1);
        assert_eq!(stats.skipped.len(), 1);
    }
}
