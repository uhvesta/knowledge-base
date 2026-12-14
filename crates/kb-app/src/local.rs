//! The desktop backend: the vault's files, read and written in place.

use std::path::PathBuf;
use std::sync::Arc;

use kb_core::ops::{Op, apply};
use kb_core::{Actor, SearchHit, Vault};

use crate::backend::{Backend, Detail, Handoff, Library, NoteRow, Reply, snippet};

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
                branch: vault.branch(),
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
            Ok(Detail {
                view,
                history,
                snippets,
            })
        })
    }

    fn search(&self, query: String) -> Reply<Vec<SearchHit>> {
        self.run(move |vault| vault.search(&query))
    }

    fn apply(&self, op: Op) -> Reply<()> {
        self.run(move |vault| apply(vault, op).map(|_| ()))
    }
}
