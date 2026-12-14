//! One writer at a time per vault.
//!
//! The CLI, `kb serve` and the desktop app can all have the same vault open
//! at once, each with its own `Vault`. A write reads a note, changes it,
//! saves it and commits it; two writes doing that at the same time could
//! each read the old note, so one change would be lost, or race for git's
//! index lock. So every write holds an exclusive lock on
//! `.kb/cache/write.lock` from its read to its commit. The lock is the
//! operating system's (flock or LockFileEx), so it's released when the
//! process exits, however it exits.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use crate::error::Error;
use crate::vault::KB_DIR;

thread_local! {
    /// How deep this thread is in writes to each vault, so a write that
    /// makes another (a delete that detaches files) doesn't wait on itself.
    static HELD: RefCell<HashMap<PathBuf, usize>> = RefCell::new(HashMap::new());
}

/// Held for the length of a write.
pub(crate) struct WriteLock {
    root: PathBuf,
    _file: Option<File>,
}

impl WriteLock {
    /// Waits until no other write to the vault at `root` is running.
    pub(crate) fn acquire(root: &Path) -> Result<WriteLock, Error> {
        let root = root.to_path_buf();
        let depth = HELD.with(|held| {
            let mut held = held.borrow_mut();
            let depth = held.entry(root.clone()).or_insert(0);
            *depth += 1;
            *depth
        });
        // From here, dropping the lock undoes the count above.
        let mut lock = WriteLock { root, _file: None };
        if depth > 1 {
            return Ok(lock);
        }
        let dir = lock.root.join(KB_DIR).join("cache");
        let io = |source| Error::Io {
            path: dir.join("write.lock"),
            source,
        };
        std::fs::create_dir_all(&dir).map_err(io)?;
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(dir.join("write.lock"))
            .map_err(io)?;
        match file.lock() {
            Ok(()) => lock._file = Some(file),
            // A filesystem without locks still works, one process at a time.
            Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {}
            Err(e) => return Err(io(e)),
        }
        Ok(lock)
    }
}

impl Drop for WriteLock {
    fn drop(&mut self) {
        HELD.with(|held| {
            let mut held = held.borrow_mut();
            if let Some(depth) = held.get_mut(&self.root) {
                *depth -= 1;
                if *depth == 0 {
                    held.remove(&self.root);
                }
            }
        });
        // Closing the file releases the lock.
    }
}
