//! The search table: which facts have which words. A cache of the fact
//! files, in the vault's `.kb/cache/`, made when it's first needed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

use super::fact::{Fact, State};
use super::words::{Class, Terms, terms};
use super::{INDEX_FILE, MEMORY_DIR, Query, Recalled};
use crate::KB_DIR;
use crate::error::Error;

/// Goes up when the table or the way words are read changes, so an older
/// table is made again.
const VERSION: i64 = 2;

pub(crate) struct Index {
    /// The folder the facts are in.
    folder: PathBuf,
    db: Connection,
}

/// A fact file as it was last read.
type Stamp = (i64, i64);

impl Index {
    /// Opens the table of the vault at `root`, up to date with its files.
    pub(crate) fn open(root: &Path) -> Result<Index, Error> {
        let folder = root.join(MEMORY_DIR);
        let path = root.join(KB_DIR).join("cache").join(INDEX_FILE);
        // The table is only a cache. When it can't be used, one in memory
        // does the same, slower.
        let on_disk = || -> rusqlite::Result<Index> {
            let _ = fs::create_dir_all(path.parent().unwrap_or(root));
            let db = Connection::open(&path)?;
            db.busy_timeout(Duration::from_secs(5))?;
            db.pragma_update(None, "journal_mode", "wal")?;
            db.pragma_update(None, "synchronous", "off")?;
            let index = Index {
                folder: folder.clone(),
                db,
            };
            index.refresh()?;
            Ok(index)
        };
        if let Ok(index) = on_disk() {
            return Ok(index);
        }
        let in_memory = || -> rusqlite::Result<Index> {
            let index = Index {
                folder: folder.clone(),
                db: Connection::open_in_memory()?,
            };
            index.refresh()?;
            Ok(index)
        };
        in_memory().map_err(|e| broken(&path, e))
    }

    /// Reads the fact files that are new or changed since last time.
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
        let version: i64 = self.db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version == VERSION && self.stamps()? == now {
            return Ok(());
        }
        // Other processes may be doing the same: one goes first, and the
        // next finds the work done.
        self.db.execute_batch("BEGIN IMMEDIATE")?;
        let done = self.catch_up(&now);
        self.db
            .execute_batch(if done.is_ok() { "COMMIT" } else { "ROLLBACK" })
            .and(done)
    }

    fn catch_up(&self, now: &BTreeMap<String, Stamp>) -> rusqlite::Result<()> {
        let version: i64 = self.db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version != VERSION {
            self.db.execute_batch(
                "DROP TABLE IF EXISTS words;
                 DROP TABLE IF EXISTS facts;
                 CREATE TABLE facts (
                    id TEXT PRIMARY KEY, changed INTEGER NOT NULL, size INTEGER NOT NULL,
                    state TEXT, repo TEXT, length INTEGER NOT NULL, json TEXT
                 ) WITHOUT ROWID;
                 CREATE TABLE words (
                    word TEXT NOT NULL, id TEXT NOT NULL, extra INTEGER NOT NULL, PRIMARY KEY (word, id)
                 ) WITHOUT ROWID;
                 CREATE INDEX words_by_id ON words (id);",
            )?;
            self.db.pragma_update(None, "user_version", VERSION)?;
        }
        let before = self.stamps()?;
        for id in before.keys().filter(|id| now.get(*id) != before.get(*id)) {
            self.db
                .prepare_cached("DELETE FROM words WHERE id = ?1")?
                .execute([id])?;
            self.db
                .prepare_cached("DELETE FROM facts WHERE id = ?1")?
                .execute([id])?;
        }
        for (id, (changed, size)) in now.iter().filter(|(id, stamp)| before.get(*id) != Some(stamp)) {
            // A file that isn't a fact has a row with no fact in it, so it
            // isn't read again until it changes.
            let read = fs::read_to_string(self.folder.join(format!("{id}.md")));
            let fact = read.ok().and_then(|text| Fact::parse(id, &text).ok());
            let words = fact.as_ref().map(fact_terms).unwrap_or_default();
            let json = fact.as_ref().and_then(|f| serde_json::to_string(f).ok());
            self.db
                .prepare_cached("INSERT INTO facts VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?
                .execute(params![
                    id,
                    changed,
                    size,
                    fact.as_ref().map(|f| f.state.label()),
                    fact.as_ref().and_then(|f| f.repo.as_deref()),
                    words.len() as i64,
                    json,
                ])?;
            let mut add = self.db.prepare_cached("INSERT INTO words VALUES (?1, ?2, ?3)")?;
            for (word, extra) in &words {
                add.execute(params![word, id, extra])?;
            }
        }
        Ok(())
    }

    fn stamps(&self) -> rusqlite::Result<BTreeMap<String, Stamp>> {
        self.db
            .prepare_cached("SELECT id, changed, size FROM facts")?
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect()
    }

    /// The facts that bear on a question, best first, or none.
    pub(crate) fn recall(&self, query: &Query) -> Result<Vec<Recalled>, Error> {
        let asked = terms(&query.text);
        let found = self
            .candidates(&asked, query.repo.as_deref(), &[State::Current])
            .map_err(|e| broken(&self.folder, e))?;
        let need = needed(&asked, &found);
        let mut hits: Vec<(f64, Candidate)> = found
            .shared
            .into_iter()
            .filter(|(_, c)| c.points(&asked, &found.common) >= need)
            .map(|(id, c)| {
                let score = c.score(&asked, &found.counts, found.total);
                (score, Candidate { id, ..c })
            })
            .collect();
        hits.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
        let mut out = Vec::new();
        for (_, hit) in hits {
            if out.len() >= query.limit {
                break;
            }
            let Some(fact) = self.get(&hit.id)? else { continue };
            if query.kind.is_some_and(|k| k != fact.kind) {
                continue;
            }
            out.push(Recalled {
                matched: hit.written(&asked),
                fact,
            });
        }
        Ok(out)
    }

    /// A fact that says much the same as `text`, whether it's current, a
    /// suggestion, or was found to be wrong.
    pub(crate) fn close_to(&self, text: &str, repo: Option<&str>) -> Result<Option<Fact>, Error> {
        let new = terms(text);
        let states = [State::Current, State::Suggested, State::Wrong];
        let found = self
            .candidates(&new, repo, &states)
            .map_err(|e| broken(&self.folder, e))?;
        let best = found
            .shared
            .iter()
            .filter(|(_, c)| c.words.len() >= 3)
            .map(|(id, c)| {
                let shorter = new.len().min(c.length).max(1);
                (c.words.len() as f64 / shorter as f64, id)
            })
            .filter(|(alike, _)| *alike >= 0.6)
            .max_by(|a, b| a.0.total_cmp(&b.0));
        match best {
            Some((_, id)) => self.get(id),
            None => Ok(None),
        }
    }

    fn get(&self, id: &str) -> Result<Option<Fact>, Error> {
        let json: Option<Option<String>> = self
            .db
            .prepare_cached("SELECT json FROM facts WHERE id = ?1")
            .and_then(|mut s| s.query_row([id], |r| r.get(0)).optional())
            .map_err(|e| broken(&self.folder, e))?;
        Ok(json.flatten().and_then(|j| serde_json::from_str(&j).ok()))
    }

    /// Every fact, newest first.
    pub(crate) fn all(&self) -> Result<Vec<Fact>, Error> {
        let read = || -> rusqlite::Result<Vec<String>> {
            self.db
                .prepare_cached("SELECT json FROM facts WHERE json IS NOT NULL")?
                .query_map([], |r| r.get(0))?
                .collect()
        };
        let mut facts: Vec<Fact> = read()
            .map_err(|e| broken(&self.folder, e))?
            .iter()
            .filter_map(|j| serde_json::from_str(j).ok())
            .collect();
        facts.sort_by_key(|f| std::cmp::Reverse((f.at, f.id.clone())));
        Ok(facts)
    }

    /// Files in the folder that couldn't be read as facts.
    pub(crate) fn unreadable(&self) -> Result<Vec<String>, Error> {
        self.db
            .prepare_cached("SELECT id FROM facts WHERE json IS NULL ORDER BY id")
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .map_err(|e| broken(&self.folder, e))
    }

    /// The facts that share a word with `asked`, of the repository asked
    /// for and of everywhere.
    fn candidates(&self, asked: &Terms, repo: Option<&str>, states: &[State]) -> rusqlite::Result<Found> {
        let states: Vec<&str> = states.iter().map(|s| s.label()).collect();
        let total: i64 = self
            .db
            .prepare_cached("SELECT count(*) FROM facts WHERE state = 'current'")?
            .query_row([], |r| r.get(0))?;
        let mut found = Found {
            total: total as f64,
            ..Found::default()
        };
        let mut look_up = self.db.prepare_cached(
            "SELECT f.id, f.repo, f.state, f.length, w.extra FROM words w JOIN facts f ON f.id = w.id WHERE w.word = ?1",
        )?;
        for word in asked.keys() {
            let mut count = 0.0;
            let mut rows = look_up.query([word])?;
            while let Some(row) = rows.next()? {
                count += 1.0;
                let theirs = row.get_ref(1)?.as_str_or_null()?;
                if theirs.is_some() && repo.is_some() && theirs != repo {
                    continue;
                }
                if !states.contains(&row.get_ref(2)?.as_str()?) {
                    continue;
                }
                let id = row.get_ref(0)?.as_str()?;
                if !found.shared.contains_key(id) {
                    let candidate = Candidate {
                        length: row.get::<_, i64>(3)? as usize,
                        ..Candidate::default()
                    };
                    found.shared.insert(id.to_string(), candidate);
                }
                if let Some(candidate) = found.shared.get_mut(id) {
                    candidate.words.push((word.clone(), row.get(4)?));
                }
            }
            // With enough facts to tell, a word in many of them is common
            // here, whatever it is elsewhere.
            if count >= 5.0 && count > found.total * 0.1 {
                found.common.insert(word.clone());
            }
            found.counts.insert(word.clone(), count);
        }
        Ok(found)
    }
}

#[derive(Default)]
struct Found {
    /// How many facts there are.
    total: f64,
    /// How many facts have each word.
    counts: HashMap<String, f64>,
    /// Words too many facts have.
    common: BTreeSet<String>,
    shared: HashMap<String, Candidate>,
}

/// A fact that has words in common with a question.
#[derive(Default)]
struct Candidate {
    id: String,
    /// The words it has in common, and whether each is one it's only filed
    /// under rather than one it says.
    words: Vec<(String, bool)>,
    /// How many words the fact has.
    length: usize,
}

/// What a word a fact is only filed under counts for, next to one it says.
/// Such words are often picked wide.
const FILED_UNDER: f64 = 0.7;

/// What sharing a word says, in points: a name settles it.
fn worth(word: &str, class: Class, common: &BTreeSet<String>) -> f64 {
    match class {
        Class::Common => 0.5,
        _ if common.contains(word) => 0.5,
        Class::Word => 1.0,
        Class::Name => 3.0,
    }
}

/// How many points a fact needs to be recalled. A long text has more words
/// to match by chance, so it needs more.
fn needed(asked: &Terms, found: &Found) -> f64 {
    let there: f64 = asked
        .iter()
        .map(|(w, (class, _))| worth(w, *class, &found.common).min(1.0))
        .sum();
    if there <= 1.5 {
        // A few everyday words: most of them, since that's all there is.
        (there * 2.0 / 3.0).max(0.5)
    } else if there <= 5.0 {
        1.5
    } else if there <= 10.0 {
        2.0
    } else if there <= 20.0 {
        2.5
    } else {
        3.5
    }
}

impl Candidate {
    fn points(&self, asked: &Terms, common: &BTreeSet<String>) -> f64 {
        self.words
            .iter()
            .map(|(w, extra)| {
                let worth = worth(w, asked[w].0, common);
                if *extra { worth * FILED_UNDER } else { worth }
            })
            .sum()
    }

    /// How well it fits: rare words count for more than frequent ones, and
    /// a short fact that's all about them for more than a long one.
    fn score(&self, asked: &Terms, counts: &HashMap<String, f64>, total: f64) -> f64 {
        let sum: f64 = self
            .words
            .iter()
            .map(|(w, _)| {
                let count = counts.get(w).copied().unwrap_or(1.0).max(1.0);
                let rare = (1.0 + total / count).ln();
                rare * match asked[w].0 {
                    Class::Common => 0.5,
                    Class::Word => 1.0,
                    Class::Name => 1.5,
                }
            })
            .sum();
        sum / (1.0 + self.length as f64 / 40.0)
    }

    /// The words that matched as they were asked, the telling ones first.
    fn written(&self, asked: &Terms) -> Vec<String> {
        let mut words: Vec<&(Class, String)> = self.words.iter().map(|(w, _)| &asked[w]).collect();
        words.sort_by_key(|(class, _)| std::cmp::Reverse(*class));
        let mut out: Vec<String> = Vec::new();
        for (_, word) in words {
            let word = word.to_lowercase();
            // Part of a name that's already there.
            if !out.iter().any(|w| w.contains(&word)) {
                out.push(word);
            }
        }
        out
    }
}

/// Everything a fact can be found by: the words it says and the code it
/// cites, and those it's only filed under, which are marked.
fn fact_terms(fact: &Fact) -> BTreeMap<String, bool> {
    let mut said = fact.fact.clone();
    for cite in &fact.code {
        said.push('\n');
        said.push_str(&cite.path);
    }
    let extra = terms(&fact.words.join("\n")).into_keys().map(|w| (w, true));
    let said = terms(&said).into_keys().map(|w| (w, false));
    extra.chain(said).collect()
}

fn broken(path: &Path, e: rusqlite::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source: std::io::Error::other(e),
    }
}
