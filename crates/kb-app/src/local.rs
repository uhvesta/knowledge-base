//! The desktop backend: the vault's files, read and written in place.

use std::path::PathBuf;
use std::sync::Arc;

use kb_core::ops::{Op, apply};
use kb_core::{Actor, SearchHit, ThreadState, Vault};

use crate::backend::{Backend, Detail, Handoff, Library, NoteRow, Reply, Revision, Version, snippet};
use crate::diff;

/// How many of a note's commits the inspector lists.
const HISTORY: usize = 200;

#[derive(Clone)]
pub struct LocalBackend {
    root: Arc<PathBuf>,
    actor: Actor,
}

impl LocalBackend {
    pub fn new(root: PathBuf, actor: Actor) -> LocalBackend {
        LocalBackend {
            root: Arc::new(root),
            actor,
        }
    }

    fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Vault) -> Result<T, kb_core::Error> + Send + 'static,
    ) -> Reply<T> {
        let root = self.root.clone();
        let actor = self.actor.clone();
        Box::pin(async move {
            let result = tokio::task::spawn_blocking(move || {
                let vault = Vault::open(&root, actor)?;
                work(&vault)
            })
            .await;
            match result {
                Ok(result) => result.map_err(|e| e.to_string()),
                Err(e) => Err(format!("reading the vault stopped unexpectedly: {e}")),
            }
        })
    }
}

impl Backend for LocalBackend {
    fn library(&self) -> Reply<Library> {
        self.run(|vault| {
            let graph = vault.graph()?;
            let notes = vault
                .notes()?
                .into_iter()
                .map(|stored| {
                    let updated = std::fs::metadata(vault.root().join(&stored.summary.path))
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| jiff::Timestamp::try_from(t).ok());
                    let pinned = stored.note.get_str("pinned").is_some_and(|v| v == "true")
                        || stored
                            .note
                            .frontmatter()
                            .get("pinned")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                    let open_comments = vault
                        .comments(&stored.summary.id)
                        .map(|threads| threads.iter().filter(|t| t.state == kb_core::ThreadState::Open).count())
                        .unwrap_or(0);
                    let handoff = (stored.summary.status == kb_core::Status::Shelved)
                        .then(|| kb_core::latest_handoff(stored.note.body()))
                        .flatten()
                        .and_then(|entry| Handoff::parse(&entry));
                    NoteRow {
                        summary: stored.summary,
                        updated,
                        pinned,
                        open_comments,
                        handoff,
                    }
                })
                .collect();
            Ok(Library {
                name: vault
                    .root()
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                notes,
                tree: graph.tree(),
                links: graph.edges,
                parents: graph.parents,
                branch: vault.branch(),
                actor: vault.actor().to_string(),
                uncommitted: vault.uncommitted()?,
            })
        })
    }

    fn detail(&self, note: String) -> Reply<Detail> {
        self.run(move |vault| {
            let stored = vault.resolve(&note)?;
            let history = vault.log(Some(&stored), HISTORY)?;
            let view = vault.view(&note)?;
            let snippets = view
                .backlinks
                .iter()
                .filter_map(|link| {
                    let other = vault.resolve(&link.note.id).ok()?;
                    let text = snippet(other.note.body(), &view.note.title)?;
                    Some((link.note.id.clone(), text))
                })
                .collect();
            let mut threads = vault.comments(&view.note.id)?;
            threads.sort_by_key(|t| (t.state == ThreadState::Resolved, t.position.unwrap_or(usize::MAX)));
            Ok(Detail {
                view,
                history,
                snippets,
                threads,
                source: stored.note.to_markdown(),
            })
        })
    }

    fn search(&self, query: String) -> Reply<Vec<SearchHit>> {
        self.run(move |vault| vault.search(&query))
    }

    fn apply(&self, op: Op) -> Reply<()> {
        self.run(move |vault| apply(vault, op).map(|_| ()))
    }

    fn revisions(&self, note: String) -> Reply<Vec<Revision>> {
        self.run(move |vault| {
            let stored = vault.resolve(&note)?;
            let commits = vault.log(Some(&stored), HISTORY)?;
            let texts = commits
                .iter()
                .map(|c| Ok(vault.note_at(&stored, &c.id)?.unwrap_or_default()))
                .collect::<Result<Vec<String>, kb_core::Error>>()?;
            Ok(commits
                .into_iter()
                .enumerate()
                .map(|(i, commit)| {
                    let before = texts.get(i + 1).map_or("", String::as_str);
                    let (added, removed) = diff::stat(before, &texts[i]);
                    Revision { commit, added, removed }
                })
                .collect())
        })
    }

    fn version(&self, note: String, commit: String) -> Reply<Version> {
        self.run(move |vault| {
            let stored = vault.resolve(&note)?;
            let commits = vault.log(Some(&stored), HISTORY)?;
            let at = commits
                .iter()
                .position(|c| c.id == commit || c.short_id == commit)
                .ok_or_else(|| kb_core::Error::NotFound {
                    query: format!("version {commit} of {}", stored.summary.title),
                })?;
            let after = vault.note_at(&stored, &commits[at].id)?.unwrap_or_default();
            let before = match commits.get(at + 1) {
                Some(older) => vault.note_at(&stored, &older.id)?.unwrap_or_default(),
                None => String::new(),
            };
            Ok(Version {
                commit: commits[at].id.clone(),
                before,
                after,
            })
        })
    }
}
