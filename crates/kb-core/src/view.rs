//! What readers of a note see: the CLI's `show --json`, the server and the app.

use serde::{Deserialize, Serialize};
use serde_yaml_ng::Mapping;

use crate::graph::{BrokenLink, Edge, EdgeSource, Graph};
use crate::note::NoteSummary;
use crate::vault::StoredNote;

/// A note on the other end of an edge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkView {
    pub note: NoteSummary,
    pub label: Option<String>,
    pub source: EdgeSource,
}

/// One note with its frontmatter, body, place in the tree, links and
/// backlinks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteView {
    pub note: NoteSummary,
    pub frontmatter: Mapping,
    /// The frontmatter fields kb doesn't manage.
    pub meta: Mapping,
    pub body: String,
    pub parent: Option<NoteSummary>,
    pub children: Vec<NoteSummary>,
    pub links: Vec<LinkView>,
    pub backlinks: Vec<LinkView>,
    pub broken_links: Vec<BrokenLink>,
}

impl NoteView {
    pub(crate) fn build(stored: &StoredNote, graph: &Graph) -> NoteView {
        let id = stored.summary.id.as_str();
        let find = |id: &str| graph.nodes.iter().find(|n| n.id == id).cloned();
        let link = |edge: &Edge, other: &str| {
            find(other).map(|note| LinkView {
                note,
                label: edge.label.clone(),
                source: edge.source,
            })
        };
        let mut children: Vec<NoteSummary> = graph
            .parents
            .iter()
            .filter(|(_, parent)| parent.as_str() == id)
            .filter_map(|(child, _)| find(child))
            .collect();
        children.sort_by_key(|n| n.title.to_lowercase());
        NoteView {
            note: stored.summary.clone(),
            frontmatter: stored.note.frontmatter().clone(),
            meta: stored.note.meta(),
            body: stored.note.body().to_string(),
            parent: graph.parents.get(id).and_then(|p| find(p)),
            children,
            links: graph.outgoing(id).filter_map(|e| link(e, &e.to)).collect(),
            backlinks: graph.backlinks(id).filter_map(|e| link(e, &e.from)).collect(),
            broken_links: graph.broken.iter().filter(|b| b.from == id).cloned().collect(),
        }
    }
}
