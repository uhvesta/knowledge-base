//! What a vault remembers. See `crate::memory`.

use std::fs;

use super::{Vault, write_file};
use crate::actor::Actor;
use crate::error::Error;
use crate::memory::{
    Fact, Front, Index, Kind, MAX_FACT, MEMORY_DIR, NewFact, Query, Recalled, Remembered, State, one_line, secret_in,
};

impl Vault {
    /// The facts that bear on a question, best first. Most often none.
    pub fn recall(&self, query: &Query) -> Result<Vec<Recalled>, Error> {
        self.settings.check_memory()?;
        Index::open(&self.root)?.recall(query)
    }

    /// Every fact, newest first.
    pub fn facts(&self) -> Result<Vec<Fact>, Error> {
        self.settings.check_memory()?;
        Index::open(&self.root)?.all()
    }

    /// Files in the memory folder that couldn't be read as facts.
    pub fn unreadable_facts(&self) -> Result<Vec<String>, Error> {
        self.settings.check_memory()?;
        Index::open(&self.root)?.unreadable()
    }

    /// One fact, by its id.
    pub fn fact(&self, id: &str) -> Result<Fact, Error> {
        self.settings.check_memory()?;
        let id = id.trim().to_lowercase();
        let id = if id.starts_with("m_") { id } else { format!("m_{id}") };
        let missing = || Error::Invalid(format!("there's no fact called {id}. `kb memory ls` lists them."));
        if !id[2..].chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(missing());
        }
        let text = fs::read_to_string(self.root.join(fact_path(&id))).map_err(|_| missing())?;
        Fact::parse(&id, &text).map_err(|why| Error::Invalid(format!("{} can't be read: {why}.", fact_path(&id))))
    }

    /// Saves a fact, unless one that says much the same is there. A rule
    /// from an agent is only a suggestion until a person confirms it.
    pub fn remember(&self, new: NewFact) -> Result<Remembered, Error> {
        self.settings.check_memory()?;
        let fact = one_line(&new.fact);
        let length = fact.chars().count();
        if length == 0 {
            return Err(Error::Invalid("there's nothing to remember.".into()));
        }
        if length > MAX_FACT {
            return Err(Error::Invalid(format!(
                "that's {length} characters, and a fact is one statement of up to {MAX_FACT}. Put the rest in a note and point to it with --note."
            )));
        }
        let words: Vec<String> = new
            .about
            .iter()
            .map(|w| one_line(w))
            .filter(|w| !w.is_empty())
            .collect();
        for text in words.iter().chain([&fact]) {
            refuse_secret(text)?;
        }
        let note = match &new.note {
            Some(note) => Some(self.resolve(note)?.summary.id),
            None => None,
        };
        let _lock = self.lock()?;
        let old = match &new.replaces {
            Some(id) => {
                let old = self.fact(id)?;
                self.check_change(&old)?;
                Some(old)
            }
            None => None,
        };
        if old.is_none()
            && !new.keep_both
            && let Some(close) = Index::open(&self.root)?.close_to(&fact, new.repo.as_deref())?
        {
            return Ok(Remembered::Close(Box::new(close)));
        }
        let suggested = new.kind == Kind::Rule && self.is_agent();
        let fact = Fact {
            id: self.free_id(),
            fact,
            about: Front {
                kind: new.kind,
                repo: new.repo,
                by: self.actor.clone(),
                at: crate::clock::now(),
                state: if suggested { State::Suggested } else { State::Current },
                words,
                note,
                commit: new.commit,
                code: new.code,
                // What a suggestion replaces stays until it's confirmed.
                replaces: old.as_ref().filter(|_| suggested).map(|o| o.id.clone()),
                replaced_by: None,
                reason: None,
                other: Default::default(),
            },
        };
        let mut changed = vec![fact.clone()];
        if let Some(old) = old.filter(|_| !suggested) {
            changed.push(replaced(old, &fact.id));
        }
        let verb = if suggested { "suggest" } else { "remember" };
        let commit = self.save_facts(&changed, &format!("memory: {verb} {}", quoted(&fact.fact)))?;
        Ok(Remembered::Saved {
            fact: Box::new(fact),
            commit,
        })
    }

    /// Makes a suggested rule a rule, or a wrong fact right again. Only a
    /// person can.
    pub fn confirm_fact(&self, id: &str) -> Result<(Fact, Option<String>), Error> {
        self.settings.check_memory()?;
        self.check_person("confirm a fact")?;
        let _lock = self.lock()?;
        let mut fact = self.fact(id)?;
        match fact.state {
            State::Current => return Ok((fact, None)),
            State::Replaced => {
                let by = fact.replaced_by.clone().unwrap_or_default();
                return Err(Error::Invalid(format!("{} was replaced by {by}.", fact.id)));
            }
            State::Suggested | State::Wrong => {}
        }
        fact.about.state = State::Current;
        fact.about.reason = None;
        let mut changed = Vec::new();
        if let Some(old) = fact.about.replaces.take()
            && let Ok(old) = self.fact(&old)
        {
            changed.push(replaced(old, &fact.id));
        }
        changed.push(fact.clone());
        let commit = self.save_facts(&changed, &format!("memory: confirm {}", quoted(&fact.fact)))?;
        Ok((fact, commit))
    }

    /// Marks a fact wrong, so it's no longer recalled. It stays, so the
    /// same mistake isn't saved again.
    pub fn mark_wrong(&self, id: &str, reason: Option<&str>) -> Result<(Fact, Option<String>), Error> {
        self.settings.check_memory()?;
        let _lock = self.lock()?;
        let mut fact = self.fact(id)?;
        self.check_change(&fact)?;
        let reason = reason.map(one_line).filter(|r| !r.is_empty());
        if let Some(reason) = &reason {
            refuse_secret(reason)?;
        }
        fact.about.state = State::Wrong;
        fact.about.reason = reason;
        let commit = self.save_facts(
            std::slice::from_ref(&fact),
            &format!("memory: wrong {}", quoted(&fact.fact)),
        )?;
        Ok((fact, commit))
    }

    /// Deletes every fact, as one commit that `kb undo` takes back. Only a
    /// person can. Says how many there were.
    pub fn clear_memory(&self) -> Result<(usize, Option<String>), Error> {
        self.settings.check_memory()?;
        self.check_person("clear memory")?;
        let _lock = self.lock()?;
        let index = Index::open(&self.root)?;
        let mut paths: Vec<String> = index.all()?.iter().map(|f| fact_path(&f.id)).collect();
        let count = paths.len();
        paths.extend(index.unreadable()?.iter().map(|id| fact_path(id)));
        if self.dry_run || paths.is_empty() {
            return Ok((count, None));
        }
        for path in &paths {
            let full = self.root.join(path);
            fs::remove_file(&full).map_err(|source| Error::Io { path: full, source })?;
        }
        let commit = self.history.commit(&paths, "memory: clear", &self.actor)?;
        Ok((count, commit))
    }

    fn save_facts(&self, facts: &[Fact], message: &str) -> Result<Option<String>, Error> {
        if self.dry_run {
            return Ok(None);
        }
        let folder = self.root.join(MEMORY_DIR);
        fs::create_dir_all(&folder).map_err(|source| Error::Io { path: folder, source })?;
        let mut paths = Vec::new();
        for fact in facts {
            let path = fact_path(&fact.id);
            write_file(&self.root.join(&path), fact.to_markdown().as_bytes())?;
            paths.push(path);
        }
        self.history.commit(&paths, message, &self.actor)
    }

    fn free_id(&self) -> String {
        loop {
            // The end of a ULID is its random part.
            let new = crate::clock::new_id().to_lowercase();
            let id = format!("m_{}", &new[new.len() - 6..]);
            if !self.root.join(fact_path(&id)).exists() {
                return id;
            }
        }
    }

    fn is_agent(&self) -> bool {
        matches!(self.actor, Actor::Agent { .. })
    }

    pub(super) fn check_person(&self, what: &str) -> Result<(), Error> {
        if self.is_agent() {
            return Err(Error::Refused(format!("an agent can't {what}. Only a person can.")));
        }
        Ok(())
    }

    /// An agent can correct what agents said, not what a person did.
    fn check_change(&self, fact: &Fact) -> Result<(), Error> {
        if self.is_agent() && (fact.from_person() || fact.kind == Kind::Rule && fact.state == State::Current) {
            return Err(Error::Refused(format!(
                "a person said {}, so an agent can't change it. Ask them.",
                fact.id
            )));
        }
        Ok(())
    }
}

fn fact_path(id: &str) -> String {
    format!("{MEMORY_DIR}/{id}.md")
}

fn replaced(mut old: Fact, by: &str) -> Fact {
    old.about.state = State::Replaced;
    old.about.replaced_by = Some(by.to_string());
    old
}

fn refuse_secret(text: &str) -> Result<(), Error> {
    match secret_in(text) {
        Some(what) => Err(Error::Refused(format!(
            "that looks like it has {what} in it, and memory is kept in git. Leave it out and try again."
        ))),
        None => Ok(()),
    }
}

/// A fact's start, for a commit's summary.
fn quoted(fact: &str) -> String {
    const MOST: usize = 60;
    if fact.chars().count() <= MOST {
        return format!("\"{fact}\"");
    }
    let start: String = fact.chars().take(MOST - 1).collect();
    format!("\"{}…\"", start.trim_end())
}

#[cfg(test)]
mod tests;
