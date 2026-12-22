//! Where the app reads and writes a vault. The desktop app reads the files
//! directly; the web app goes through `kb serve`.

use std::future::Future;
use std::pin::Pin;

use kb_core::layers::{Setup, SetupChange};
use kb_core::ops::Op;
use kb_core::{Commit, SearchHit};

/// A reply from the backend. Errors are messages for the person, written
/// to say what failed and what to do.
pub type Reply<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

pub use kb_core::attachments::code::AttachmentDiff;
pub use kb_core::screens::{Detail, Handoff, Library, NoteRow, Revision, Version, actor_name, snippet};

pub trait Backend: Send + Sync + 'static {
    fn library(&self) -> Reply<Library>;
    fn detail(&self, note: String) -> Reply<Detail>;
    fn search(&self, query: String) -> Reply<Vec<SearchHit>>;
    fn apply(&self, op: Op) -> Reply<()>;
    /// Undoes this person's last change that isn't undone yet, or, given
    /// the commit an undo made, redoes that change; either way, the commit
    /// it made.
    fn undo(&self, redo: Option<String>) -> Reply<Commit>;
    /// A note's commits, newest first, with what each changed.
    fn revisions(&self, note: String) -> Reply<Vec<Revision>>;
    /// A note at one of its commits, beside the version before it.
    fn version(&self, note: String, commit: String) -> Reply<Version>;
    /// Attaches a file to a note.
    fn attach(&self, note: String, name: String, bytes: Vec<u8>, place: kb_core::Place) -> Reply<()>;
    /// The bytes of a file attached to a note.
    fn attachment(&self, note: String, name: String) -> Reply<Vec<u8>>;
    /// An attachment as a diff: a patch as it is, a code file's last change,
    /// or a pull request's diff, fetched once and read from the vault's
    /// cache after, unless `refresh`.
    fn attachment_diff(&self, note: String, name: String, refresh: bool) -> Reply<AttachmentDiff>;
    /// The window's layout as it was last left, if it was kept. Read once,
    /// as the window opens, so it opens as it was.
    fn layout(&self) -> Option<crate::model::Layout> {
        None
    }
    /// Keeps the window's layout for the next time it opens.
    fn keep_layout(&self, _layout: crate::model::Layout) -> Reply<()> {
        Box::pin(async { Ok(()) })
    }
    /// Whether this backend can set memory up on this computer: the desktop
    /// app can, the web app can't.
    fn can_set_memory(&self) -> bool {
        false
    }
    /// How memory is set up on this computer.
    fn memory(&self) -> Reply<Setup> {
        Box::pin(async { Err("Memory is set up in the desktop app or with `kb memory`.".into()) })
    }
    /// Changes how memory is set up, and says how it is then.
    fn change_memory(&self, _change: SetupChange) -> Reply<Setup> {
        self.memory()
    }
    /// Whether this backend can install kb for the coding agents on this
    /// computer: the desktop app can, the web app can't.
    fn can_install_skills(&self) -> bool {
        false
    }
    /// Installs or updates kb for the coding agents set up on this
    /// computer, as `kb install-skills` does, and says what it did.
    fn install_skills(&self) -> Reply<String> {
        Box::pin(async { Err("Installing agent skills works in the desktop app or with `kb install-skills`.".into()) })
    }
}
