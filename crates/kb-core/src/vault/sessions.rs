//! A vault's records of what agents did. See `crate::sessions`.

use std::collections::HashMap;
use std::fs;

use super::{Vault, write_file};
use crate::error::Error;
use crate::history::RECORDS;
use crate::sessions::{Answer, Ask, Index, Problem, Related, SESSIONS_DIR, Session, answer, related, same_errors};

impl Vault {
    /// Answers a question from the records.
    pub fn ask_history(&self, ask: &Ask) -> Result<Answer, Error> {
        self.settings.check_history()?;
        Ok(answer(&Index::open(&self.root)?.all()?, ask))
    }

    /// Errors that came up in recorded sessions, by their `same_as`.
    pub fn same_errors(&self, signatures: &[String]) -> Result<Vec<Problem>, Error> {
        self.settings.check_history()?;
        Ok(same_errors(Index::open(&self.root)?.all()?, signatures))
    }

    /// The session that a prompt typed in session `own` picks up, if any.
    pub fn related_session(&self, prompt: &str, repo: Option<&str>, own: &str) -> Result<Option<Related>, Error> {
        self.settings.check_history()?;
        Ok(related(&Index::open(&self.root)?.all()?, prompt, repo, own))
    }

    /// One record, by its id or the start or end of it.
    pub fn session(&self, id: &str) -> Result<(String, Session), Error> {
        self.settings.check_history()?;
        let id = id.trim().to_lowercase();
        let mut fit = Index::open(&self.root)?.all()?;
        fit.retain(|f| !id.is_empty() && (f.id.starts_with(&id) || f.id.ends_with(&id)));
        match fit.len() {
            1 => {
                let found = fit.remove(0);
                Ok((found.id, found.session))
            }
            0 => Err(Error::Invalid(format!(
                "there's no session called {id}. `kb history` lists them."
            ))),
            n => Err(Error::Invalid(format!(
                "{n} sessions fit {id}. Give the whole name, such as {}.",
                fit[0].id
            ))),
        }
    }

    /// Files in the folder that couldn't be read as records.
    pub fn unreadable_sessions(&self) -> Result<Vec<String>, Error> {
        self.settings.check_history()?;
        Index::open(&self.root)?.unreadable()
    }

    /// Keeps the records, as one commit. A session that's already there is
    /// brought up to date. Says how many were new or changed.
    pub fn record_sessions(&self, sessions: &[Session]) -> Result<usize, Error> {
        self.settings.check_history()?;
        let _lock = self.lock()?;
        let folder = self.root.join(SESSIONS_DIR);
        let mut paths = Vec::new();
        // One that's there keeps its name, whatever the time zone here says.
        let mut names: HashMap<String, String> = HashMap::new();
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            if let Some(name) = entry.file_name().to_str().and_then(|n| n.strip_suffix(".md"))
                && let Some((_, key)) = name.rsplit_once('-')
            {
                names.insert(key.to_string(), name.to_string());
            }
        }
        for session in sessions.iter().filter(|s| !s.is_empty()) {
            let path = format!(
                "{SESSIONS_DIR}/{}.md",
                names.get(&session.key()).cloned().unwrap_or_else(|| session.id())
            );
            let full = self.root.join(&path);
            let text = session.to_markdown();
            if fs::read_to_string(&full).is_ok_and(|old| old == text) {
                continue;
            }
            if !self.dry_run {
                fs::create_dir_all(&folder).map_err(|source| Error::Io {
                    path: folder.clone(),
                    source,
                })?;
                write_file(&full, text.as_bytes())?;
            }
            paths.push(path);
        }
        if !paths.is_empty() && !self.dry_run {
            let what = match paths.len() {
                1 => "1 session".to_string(),
                n => format!("{n} sessions"),
            };
            self.history.commit(&paths, &format!("{RECORDS}{what}"), &self.actor)?;
        }
        Ok(paths.len())
    }

    /// Takes one record out of the vault. Only a person can. Git still has
    /// it in the vault's past.
    pub fn forget_session(&self, id: &str) -> Result<String, Error> {
        self.settings.check_history()?;
        self.check_person("delete history")?;
        let _lock = self.lock()?;
        let (id, _) = self.session(id)?;
        if !self.dry_run {
            let path = format!("{SESSIONS_DIR}/{id}.md");
            let full = self.root.join(&path);
            fs::remove_file(&full).map_err(|source| Error::Io { path: full, source })?;
            self.history
                .commit(&[path], &format!("{RECORDS}delete {id}"), &self.actor)?;
        }
        Ok(id)
    }
}

#[cfg(test)]
mod tests;
