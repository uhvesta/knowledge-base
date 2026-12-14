//! Watches the vault's files, so edits made outside the app (another
//! editor, `kb` in a terminal, a `git pull`) show in the window.

use std::path::{Path, PathBuf};
use std::time::Duration;

use notify::Watcher as _;
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

/// How long a burst of writes (a save, a commit) gets to settle before the
/// app reads the vault again.
const SETTLE: Duration = Duration::from_millis(150);

#[derive(Debug, thiserror::Error)]
#[error("couldn't watch {path} for changes: {source}. Check that the folder exists and that you can read it")]
pub struct WatchError {
    path: PathBuf,
    source: notify::Error,
}

/// Keeps the watch running while it's alive.
pub struct Watch {
    _watcher: notify::RecommendedWatcher,
}

/// Starts watching `root`. The receiver gets one message per settled burst
/// of changes, ignoring git's own files and kb's cache.
pub fn watch(root: &Path, runtime: &Handle) -> Result<(Watch, UnboundedReceiver<()>), WatchError> {
    let (raw_tx, mut raw_rx) = unbounded_channel::<()>();
    let (tx, rx) = unbounded_channel::<()>();
    let cache = root.join(".kb").join("cache");
    let git = root.join(".git");
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event
            && event
                .paths
                .iter()
                .any(|p| !p.starts_with(&cache) && !p.starts_with(&git))
        {
            let _ = raw_tx.send(());
        }
    })
    .map_err(|source| WatchError {
        path: root.to_path_buf(),
        source,
    })?;
    watcher
        .watch(root, notify::RecursiveMode::Recursive)
        .map_err(|source| WatchError {
            path: root.to_path_buf(),
            source,
        })?;
    runtime.spawn(async move {
        while raw_rx.recv().await.is_some() {
            tokio::time::sleep(SETTLE).await;
            while raw_rx.try_recv().is_ok() {}
            if tx.send(()).is_err() {
                break;
            }
        }
    });
    Ok((Watch { _watcher: watcher }, rx))
}
