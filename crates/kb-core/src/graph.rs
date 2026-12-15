//! The links between notes. There are two kinds of relationship: any note
//! can link to any other (the graph), and each note can sit under one parent
//! (the tree shown in the sidebar).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::note::NoteSummary;
use crate::vault::StoredNote;

/// Where an edge was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgeSource {
    /// A link in the note's body.
    Body,
    /// An entry in the frontmatter `links:` list.
    Frontmatter,
}

/// A free edge between two notes, drawn in the graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub label: Option<String>,
    pub source: EdgeSource,
}

/// A link, or a parent, naming a note that doesn't exist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrokenLink {
    pub from: String,
    pub target: String,
    /// True when the missing note is the parent.
    pub parent: bool,
}

/// A note in the tree, with the notes under it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeNode {
    #[serde(flatten)]
    pub note: NoteSummary,
    pub children: Vec<TreeNode>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Graph {
    pub nodes: Vec<NoteSummary>,
    pub edges: Vec<Edge>,
    /// Each note's parent in the tree, by id.
    pub parents: BTreeMap<String, String>,
    pub broken: Vec<BrokenLink>,
}

/// Finds notes by the ways a link can name them: id, title, file name or
/// path, ignoring case.
pub(crate) struct Lookup {
    by_key: HashMap<String, Vec<usize>>,
}

impl Lookup {
    pub(crate) fn new(notes: &[StoredNote]) -> Lookup {
        let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, stored) in notes.iter().enumerate() {
            let path = stored.summary.path.to_lowercase();
            let stem = path
                .rsplit('/')
                .next()
                .unwrap_or(&path)
                .trim_end_matches(".md")
                .to_string();
            let keys = [
                stored.summary.id.to_lowercase(),
                stored.summary.title.to_lowercase(),
                path.trim_end_matches(".md").to_string(),
                path.clone(),
                stem,
            ];
            let mut seen = HashSet::new();
            for key in keys {
                if seen.insert(key.clone()) {
                    by_key.entry(key).or_default().push(i);
                }
            }
        }
        Lookup { by_key }
    }

    /// The notes a link target names. Usually one.
    pub(crate) fn find(&self, target: &str) -> &[usize] {
        let key = target.trim().trim_start_matches("./").to_lowercase();
        self.by_key.get(&key).map(Vec::as_slice).unwrap_or(&[])
    }
}

impl Graph {
    pub(crate) fn build(notes: &[StoredNote]) -> Graph {
        let lookup = Lookup::new(notes);
        let mut graph = Graph {
            nodes: notes.iter().map(|n| n.summary.clone()).collect(),
            ..Graph::default()
        };
        let mut seen = HashSet::new();
        for stored in notes {
            let from = &stored.summary.id;
            let written = stored
                .note
                .body_links()
                .into_iter()
                .map(|l| (l.target, l.label, EdgeSource::Body))
                .chain(
                    stored
                        .note
                        .links()
                        .into_iter()
                        .map(|l| (l.target, l.label, EdgeSource::Frontmatter)),
                );
            for (target, label, source) in written {
                match lookup.find(&target).first() {
                    Some(&i) => {
                        let to = notes[i].summary.id.clone();
                        if &to != from && seen.insert((from.clone(), to.clone(), label.clone())) {
                            graph.edges.push(Edge {
                                from: from.clone(),
                                to,
                                label,
                                source,
                            });
                        }
                    }
                    // `[[trace.log]]` names an attached file, not a note.
                    None if crate::attachments::is_file_name(&target) => {}
                    None => graph.broken.push(BrokenLink {
                        from: from.clone(),
                        target,
                        parent: false,
                    }),
                }
            }
            if let Some(parent) = stored.note.parent() {
                match lookup.find(&parent).first() {
                    Some(&i) if notes[i].summary.id != *from => {
                        graph.parents.insert(from.clone(), notes[i].summary.id.clone());
                    }
                    Some(_) => {}
                    None => graph.broken.push(BrokenLink {
                        from: from.clone(),
                        target: parent,
                        parent: true,
                    }),
                }
            }
        }
        graph
    }

    pub fn outgoing<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Edge> + 'a {
        self.edges.iter().filter(move |e| e.from == id)
    }

    pub fn backlinks<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Edge> + 'a {
        self.edges.iter().filter(move |e| e.to == id)
    }

    /// The notes within `depth` links of `id`, either direction, and the
    /// edges between them.
    pub fn local(&self, id: &str, depth: usize) -> Graph {
        let mut keep: HashSet<&str> = HashSet::from([id]);
        let mut queue = VecDeque::from([(id, 0)]);
        while let Some((current, d)) = queue.pop_front() {
            if d == depth {
                continue;
            }
            for edge in &self.edges {
                let other = if edge.from == current {
                    edge.to.as_str()
                } else if edge.to == current {
                    edge.from.as_str()
                } else {
                    continue;
                };
                if keep.insert(other) {
                    queue.push_back((other, d + 1));
                }
            }
        }
        Graph {
            nodes: self
                .nodes
                .iter()
                .filter(|n| keep.contains(n.id.as_str()))
                .cloned()
                .collect(),
            edges: self
                .edges
                .iter()
                .filter(|e| keep.contains(e.from.as_str()) && keep.contains(e.to.as_str()))
                .cloned()
                .collect(),
            parents: BTreeMap::new(),
            broken: Vec::new(),
        }
    }

    /// The ids of the notes under `id`, and under those, and so on.
    pub fn descendants(&self, id: &str) -> HashSet<String> {
        let mut found = HashSet::new();
        let mut frontier = vec![id.to_string()];
        while let Some(current) = frontier.pop() {
            for (child, parent) in &self.parents {
                if *parent == current && found.insert(child.clone()) {
                    frontier.push(child.clone());
                }
            }
        }
        found
    }

    /// Notes with no links in or out.
    pub fn orphans(&self) -> Vec<&NoteSummary> {
        let linked: HashSet<&str> = self
            .edges
            .iter()
            .flat_map(|e| [e.from.as_str(), e.to.as_str()])
            .collect();
        self.nodes.iter().filter(|n| !linked.contains(n.id.as_str())).collect()
    }

    /// The parent-child tree. Notes without a parent, or whose parent is
    /// missing or loops back to them, are at the top. Siblings are sorted
    /// by title. Archived notes are left out, and any notes under one that
    /// aren't archived take its place.
    pub fn tree(&self) -> Vec<TreeNode> {
        fn open(nodes: Vec<TreeNode>) -> Vec<TreeNode> {
            let mut out = Vec::new();
            for mut node in nodes {
                let children = open(std::mem::take(&mut node.children));
                if node.note.status == crate::Status::Archived {
                    out.extend(children);
                } else {
                    node.children = children;
                    out.push(node);
                }
            }
            out.sort_by_key(|k| k.note.title.to_lowercase());
            out
        }
        open(self.full_tree())
    }

    /// [`Graph::tree`] with the archived notes in it.
    pub fn full_tree(&self) -> Vec<TreeNode> {
        let parent_of: HashMap<&str, &str> = self
            .parents
            .iter()
            .map(|(child, parent)| (child.as_str(), parent.as_str()))
            .collect();
        let in_loop = |id: &str| {
            let mut seen = HashSet::new();
            let mut current = id;
            while let Some(parent) = parent_of.get(current) {
                if !seen.insert(current) {
                    return true;
                }
                if *parent == id {
                    return true;
                }
                current = parent;
            }
            false
        };
        let mut children: BTreeMap<&str, Vec<&NoteSummary>> = BTreeMap::new();
        let mut roots = Vec::new();
        for node in &self.nodes {
            match parent_of.get(node.id.as_str()) {
                Some(parent) if !in_loop(&node.id) => children.entry(parent).or_default().push(node),
                _ => roots.push(node),
            }
        }
        fn build(node: &NoteSummary, children: &BTreeMap<&str, Vec<&NoteSummary>>) -> TreeNode {
            let mut kids: Vec<TreeNode> = children
                .get(node.id.as_str())
                .map(|list| list.iter().map(|c| build(c, children)).collect())
                .unwrap_or_default();
            kids.sort_by_key(|k| k.note.title.to_lowercase());
            TreeNode {
                note: node.clone(),
                children: kids,
            }
        }
        let mut tree: Vec<TreeNode> = roots.into_iter().map(|r| build(r, &children)).collect();
        tree.sort_by_key(|k| k.note.title.to_lowercase());
        tree
    }
}
