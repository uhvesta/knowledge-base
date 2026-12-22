//! The desktop backend: the vault's files, read and written in place.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use kb_core::global::Location;
use kb_core::layers::{Setup, SetupChange};
use kb_core::ops::{Op, apply};
use kb_core::{Actor, SearchHit, Vault, screens};

use crate::backend::{AttachmentDiff, Backend, Detail, Library, Reply, Revision, Version};
use crate::model::Layout;

#[derive(Clone)]
pub struct LocalBackend {
    root: Arc<PathBuf>,
    actor: Actor,
    /// Where "Install agent skills" installs; this user's home folder
    /// unless set.
    skills_home: Option<kb_core::skills::Home>,
    /// What fetches a pull request's diff: the web, unless set.
    fetch: Arc<dyn kb_core::attachments::code::Fetch>,
    /// The store of vaults and settings this computer shares with the
    /// CLI, opened on first use and kept, so each change doesn't open it
    /// again.
    store: Arc<Store>,
}

/// Where the store is (its usual place unless set) and its connection once
/// opened.
struct Store {
    dir: Option<PathBuf>,
    open: Mutex<Option<kb_core::global::Global>>,
}

impl Store {
    fn new(dir: Option<PathBuf>) -> Store {
        Store {
            dir,
            open: Mutex::new(None),
        }
    }

    /// Runs `work` with the store, opening it if it isn't open yet.
    fn with<T>(
        &self,
        work: impl FnOnce(&kb_core::global::Global) -> Result<T, kb_core::Error>,
    ) -> Result<T, kb_core::Error> {
        let mut open = self.open.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if open.is_none() {
            *open = Some(match &self.dir {
                Some(dir) => kb_core::global::Global::in_dir(dir)?,
                None => kb_core::global::Global::open()?,
            });
        }
        work(open.as_ref().expect("opened above"))
    }
}

impl LocalBackend {
    pub fn new(root: PathBuf, actor: Actor) -> LocalBackend {
        LocalBackend {
            root: Arc::new(root),
            actor,
            skills_home: None,
            fetch: Arc::new(kb_core::attachments::code::Web),
            store: Arc::new(Store::new(None)),
        }
    }

    /// Keeps the store of vaults and settings in `dir` rather than its
    /// usual place.
    pub fn with_store(self, dir: PathBuf) -> LocalBackend {
        LocalBackend {
            store: Arc::new(Store::new(Some(dir))),
            ..self
        }
    }

    /// Fetches pull requests' diffs with `fetch` rather than from the web.
    pub fn with_fetch(self, fetch: impl kb_core::attachments::code::Fetch + 'static) -> LocalBackend {
        LocalBackend {
            fetch: Arc::new(fetch),
            ..self
        }
    }

    /// Installs the agent skills into this home folder rather than the user's.
    pub fn with_skills_home(self, home: kb_core::skills::Home) -> LocalBackend {
        LocalBackend {
            skills_home: Some(home),
            ..self
        }
    }

    fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Vault) -> Result<T, kb_core::Error> + Send + 'static,
    ) -> Reply<T> {
        let root = self.root.clone();
        let actor = self.actor.clone();
        let store = self.store.clone();
        Box::pin(async move {
            let result = tokio::task::spawn_blocking(move || {
                let mut vault = Vault::open(&root, actor)?;
                // Settings such as to-do lists hold for every vault here. A
                // store that can't be read leaves the defaults.
                let settings = store
                    .with(|global| {
                        global.settings_for(&Location::Folder {
                            root: root.to_path_buf(),
                        })
                    })
                    .unwrap_or_default();
                vault.set_settings(settings);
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

impl LocalBackend {
    /// Makes a change to how memory is set up, if there is one, and reads
    /// how it is.
    fn set_memory(&self, change: Option<SetupChange>) -> Reply<Setup> {
        let (root, store, home) = (self.root.clone(), self.store.clone(), self.skills_home.clone());
        Box::pin(async move {
            let work = move || {
                let home = match home {
                    Some(home) => home,
                    None => kb_core::skills::Home::here().map_err(|e| e.to_string())?,
                };
                let done = store.with(|global| {
                    // The open vault is always one of those to pick from.
                    let here = global.add(&root, None)?.location;
                    if let Some(mut change) = change {
                        if let SetupChange::Turn { vault, .. } = &mut change
                            && vault.is_empty()
                        {
                            *vault = kb_core::global::place(&here);
                        }
                        global.change_memory(&change, &home)?;
                    }
                    global.memory_setup(Some(&root), &home)
                });
                done.map_err(|e| e.to_string())
            };
            tokio::task::spawn_blocking(work)
                .await
                .map_err(|e| format!("reading how memory is set up stopped unexpectedly: {e}"))?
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
        let store = self.store.clone();
        self.run(move |vault| match op {
            // In this computer's store, the CLI's too.
            Op::Setting { key, value } => store.with(|global| global.set(&key, &value).map(|_| ())),
            op => apply(vault, op).map(|_| ()),
        })
    }

    fn undo(&self, redo: Option<String>) -> Reply<kb_core::Commit> {
        self.run(move |vault| match redo {
            Some(undo) => vault.redo(&undo),
            None => vault.undo(),
        })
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

    fn attachment_diff(&self, note: String, name: String, refresh: bool) -> Reply<AttachmentDiff> {
        let fetch = self.fetch.clone();
        self.run(move |vault| vault.attachment_diff(&note, &name, None, Some(fetch.as_ref()), refresh))
    }

    fn layout(&self) -> Option<Layout> {
        let text = std::fs::read(self.layout_file()).ok()?;
        serde_json::from_slice(&text).ok()
    }

    fn can_set_memory(&self) -> bool {
        true
    }

    fn memory(&self) -> Reply<Setup> {
        self.set_memory(None)
    }

    fn change_memory(&self, change: SetupChange) -> Reply<Setup> {
        self.set_memory(Some(change))
    }

    fn can_install_skills(&self) -> bool {
        true
    }

    fn install_skills(&self) -> Reply<String> {
        let home = self.skills_home.clone();
        Box::pin(async move {
            let steps = tokio::task::spawn_blocking(move || {
                let home = match home {
                    Some(home) => home,
                    None => kb_core::skills::Home::here()?,
                };
                kb_core::skills::install_at(&home, &[], false, false)
            })
            .await
            .map_err(|e| format!("installing the skills stopped unexpectedly: {e}"))?
            .map_err(|e| format!("Couldn't install the agent skills: {e}"))?;
            Ok(kb_core::skills::summary(&steps))
        })
    }

    fn keep_layout(&self, layout: Layout) -> Reply<()> {
        let path = self.layout_file();
        // Writes run on other threads and may start out of order, so each
        // takes a number now, and one that finds a newer layout written
        // first leaves it.
        static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let number = ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let text = serde_json::to_vec_pretty(&layout).map_err(|e| e.to_string())?;
                if let Some(folder) = path.parent() {
                    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
                }
                // One write at a time: they share the partial file. It
                // holds the number of the last layout written to each file.
                static WRITING: std::sync::Mutex<Option<std::collections::HashMap<std::path::PathBuf, u64>>> =
                    std::sync::Mutex::new(None);
                let mut writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
                let written = writing.get_or_insert_default().entry(path.clone()).or_default();
                if *written > number {
                    return Ok(());
                }
                *written = number;
                // Written beside and moved over, so a reader never sees half.
                let partial = path.with_extension("json.partial");
                std::fs::write(&partial, text).map_err(|e| e.to_string())?;
                // Windows refuses to replace a file while something reads
                // it, so try again for a moment rather than lose the layout.
                let mut tries = 0;
                loop {
                    match std::fs::rename(&partial, &path) {
                        Ok(()) => return Ok(()),
                        Err(_) if tries < 50 => {
                            tries += 1;
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        Err(e) => return Err(e.to_string()),
                    }
                }
            })
            .await
            .map_err(|e| e.to_string())?
        })
    }
}

impl LocalBackend {
    /// Where the window's layout is kept: in the vault's cache, which git
    /// and the file watch both pass over.
    fn layout_file(&self) -> PathBuf {
        self.root.join(".kb").join("cache").join("layout.json")
    }
}
