//! The core of Knowledge Base: a vault of markdown notes with frontmatter
//! metadata and a status, links between them (a graph, plus a parent-child
//! tree), history through git and an event log. The CLI, the server and the
//! apps all go through this crate.

mod actor;
mod comments;
pub mod compact;
mod error;
mod events;
mod graph;
mod history;
mod links;
mod lock;
mod note;
mod search;
mod status;
mod vault;
mod view;

pub mod attachments;
pub mod clock;
pub mod due;
#[cfg(feature = "global")]
pub mod global;
pub mod layers;
#[cfg(all(feature = "git", feature = "global"))]
pub mod memory;
#[cfg(feature = "net")]
pub mod net;
pub mod ops;
pub mod screens;
#[cfg(all(feature = "git", feature = "global"))]
pub mod sessions;
pub mod settings;
pub mod share;
#[cfg(not(target_family = "wasm"))]
pub mod skills;

pub use actor::Actor;
pub use attachments::{Attachment, Kind as AttachmentKind, LinkInfo, Place, Placement};
pub use comments::{CodeAnchor, Side};
pub use comments::{Comment, CommentEvent, CommentEventKind, Thread, ThreadState};
pub use compact::{CompactError, Pill};
pub use error::Error;
pub use events::{Event, EventKind};
pub use graph::{BrokenLink, Edge, EdgeSource, Graph, TreeNode};
pub use history::{Commit, unified_diff};
pub use links::{BodyLink, body_links};
pub use note::{
    FrontmatterLink, LINKS_FIELD, LINKS_HEADING, Note, NoteSummary, PARENT_FIELD, ParseError, RESERVED_FIELDS,
    TODO_HEADING, Todo, heading_key,
};
pub use search::SearchHit;
pub use settings::Settings;
pub use status::{Status, UnknownStatus};
pub use vault::{
    AGENTS_FILE, Change, Filter, HANDOFF_SECTION, Handoff, KB_DIR, LinkedNote, NewNote, ResumePack, StoredNote,
    UnreadableNote, Vault, find_root, latest_handoff, slug,
};
pub use view::{LinkView, NoteView};
