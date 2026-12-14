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
