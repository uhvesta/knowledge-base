//! The desktop backend: the vault's files, read and written in place.

use std::path::PathBuf;
use std::sync::Arc;

use kb_core::ops::{Op, apply};
use kb_core::{Actor, SearchHit, Vault, screens};

use crate::backend::{Backend, Detail, Library, Reply, Revision, Version};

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
        self.run(screens::library)
    }

    fn detail(&self, note: String) -> Reply<Detail> {
        self.run(move |vault| screens::detail(vault, &note))
    }

    fn search(&self, query: String) -> Reply<Vec<SearchHit>> {
        self.run(move |vault| vault.search(&query))
    }

    fn apply(&self, op: Op) -> Reply<()> {
        self.run(move |vault| apply(vault, op).map(|_| ()))
    }

    fn revisions(&self, note: String) -> Reply<Vec<Revision>> {
        self.run(move |vault| screens::revisions(vault, &note))
    }

    fn version(&self, note: String, commit: String) -> Reply<Version> {
        self.run(move |vault| screens::version(vault, &note, &commit))
    }

    fn attach(&self, note: String, name: String, bytes: Vec<u8>, place: kb_core::Place) -> Reply<()> {
        self.run(move |vault| vault.attach(&note, &name, &bytes, place).map(|_| ()))
    }

    fn attachment(&self, note: String, name: String) -> Reply<Vec<u8>> {
        self.run(move |vault| vault.read_attachment(&note, &name))
    }
}
