//! The JSON API: reads as GETs, every write as one `POST /api/op`.

pub use kb_core::ops::{Op, apply};
use kb_core::{Filter, Status};
use serde::Deserialize;

/// The query string of `GET /api/notes`.
#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    pub status: Option<Status>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub tag: Option<String>,
}

impl From<ListQuery> for Filter {
    fn from(q: ListQuery) -> Filter {
        Filter {
            status: q.status,
            kind: q.kind,
            tag: q.tag,
        }
    }
}

/// A kb command run on this server's vault for a kb on another computer:
/// `POST /api/cli`. This is how `kb --vault http://...` works: the server
/// runs the very command the CLI would have run, so every command works
/// the same against a folder or a server. The request and reply are the
/// ones rb's remote mode uses too.
pub use host_link::protocol::{CliReply, CliRequest, Upload};

/// Runs a [`CliRequest`] on the vault at the given folder.
pub type CliHandler = std::sync::Arc<dyn Fn(&std::path::Path, CliRequest) -> CliReply + Send + Sync>;
