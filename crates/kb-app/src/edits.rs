//! The short-term undo tree: every edit made in the app to a note's text,
//! kept in memory for this session. Undoing and then editing again starts
//! a branch rather than throwing the undone edits away, and going back to
//! any edit writes its text as the note's newest version, so nothing is
//! lost either way. The note's git history keeps the long term.

use jiff::Timestamp;

/// What made an edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    /// The note as it was when it was first opened this session.
    Opened,
    /// Typed in the Source view.
    Source,
    /// A block edited in place in Source preview.
    Block,
    /// A task ticked or unticked.
    Task,
    /// Changed outside the editor: another app, an agent, the status menu,
    /// an undo of the vault's history.
    Outside,
}

impl EditKind {
    /// One word for it, before the line it changed.
    pub fn word(self) -> &'static str {
        match self {
            EditKind::Opened => "Opened",
            EditKind::Source => "Source",
            EditKind::Block => "Block",
            EditKind::Task => "Task",
            EditKind::Outside => "Outside",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            EditKind::Opened => "Opened",
            EditKind::Source => "Edited the source",
            EditKind::Block => "Edited a block",
            EditKind::Task => "Ticked a task",
            EditKind::Outside => "Changed outside the editor",
        }
    }
}

/// One state of the note's file.
#[derive(Debug, Clone, PartialEq)]
pub struct EditNode {
    pub parent: Option<usize>,
    /// The note's whole file.
    pub text: String,
    pub kind: EditKind,
    pub at: Timestamp,
    /// Lines added and removed since its parent.
    pub added: usize,
    pub removed: usize,
    /// The first line it changed, as words.
    pub line: String,
    /// The child a redo goes to: the newest one made or gone back to.
    redo: Option<usize>,
}

/// What the tree waits to read back from the vault.
#[derive(Debug, Clone, PartialEq)]
enum Waiting {
    Nothing,
    /// Edits made in the app, oldest first: each new text read back is
    /// the next one's node.
    Edit(Vec<EditKind>),
    /// A jump back to a node, which wrote this text; reads of anything
    /// else started before it landed.
    Jump {
        text: String,
        from: usize,
    },
}

/// A note's edits this session, oldest first: a node's parent always comes
/// before it.
#[derive(Debug, Clone, PartialEq)]
pub struct EditTree {
    pub nodes: Vec<EditNode>,
    /// The node the note's file holds now.
    pub current: usize,
    /// Whether the undo keys walk this tree: after an edit in the app or a
    /// step through the tree, until the note changes some other way.
    pub active: bool,
    /// How many times the tree has gone back to a node, so a text field
    /// showing the note knows to take the node's text.
    pub jumps: u64,
    waiting: Waiting,
}

impl EditTree {
    /// A tree whose root is the note as it was opened.
    pub fn new(text: &str) -> EditTree {
        EditTree {
            nodes: vec![EditNode {
                parent: None,
                text: text.to_string(),
                kind: EditKind::Opened,
                at: kb_core::clock::now(),
                added: 0,
                removed: 0,
                line: String::new(),
                redo: None,
            }],
            current: 0,
            active: false,
            jumps: 0,
            waiting: Waiting::Nothing,
        }
    }

    /// Whether any edit was made in the app.
    pub fn has_edits(&self) -> bool {
        self.nodes
            .iter()
            .any(|n| !matches!(n.kind, EditKind::Opened | EditKind::Outside))
    }

    /// An edit of this kind was sent to the vault.
    pub fn edited(&mut self, kind: EditKind) {
        match &mut self.waiting {
            Waiting::Edit(kinds) => kinds.push(kind),
            _ => self.waiting = Waiting::Edit(vec![kind]),
        }
    }

    /// The vault's copy of the note, read back.
    pub fn observe(&mut self, text: &str) {
        if text == self.nodes[self.current].text {
            if matches!(&self.waiting, Waiting::Jump { text: t, .. } if t == text) {
                self.waiting = Waiting::Nothing;
            }
            return;
        }
        match std::mem::replace(&mut self.waiting, Waiting::Nothing) {
            // Read before the jump's write landed.
            waiting @ Waiting::Jump { .. } => self.waiting = waiting,
            Waiting::Edit(mut kinds) => {
                let kind = kinds.remove(0);
                if !kinds.is_empty() {
                    self.waiting = Waiting::Edit(kinds);
                }
                self.push(text, kind);
                self.active = true;
            }
            Waiting::Nothing => {
                let node = &self.nodes[self.current];
                // A run of outside changes is one node.
                if node.kind == EditKind::Outside && !self.nodes.iter().any(|n| n.parent == Some(self.current)) {
                    let parent = node.parent.map(|p| self.nodes[p].text.clone()).unwrap_or_default();
                    let (added, removed, line) = count(&parent, text);
                    let node = &mut self.nodes[self.current];
                    node.text = text.to_string();
                    node.at = kb_core::clock::now();
                    (node.added, node.removed, node.line) = (added, removed, line);
                } else {
                    self.push(text, EditKind::Outside);
                }
                self.active = false;
            }
        }
    }

    /// A write the tree waited on failed: it puts back where it was.
    pub fn failed(&mut self) {
        if let Waiting::Jump { from, .. } = self.waiting {
            self.current = from;
        }
        self.waiting = Waiting::Nothing;
    }

    fn push(&mut self, text: &str, kind: EditKind) {
        let parent = self.current;
        let (added, removed, line) = count(&self.nodes[parent].text, text);
        self.nodes.push(EditNode {
            parent: Some(parent),
            text: text.to_string(),
            kind,
            at: kb_core::clock::now(),
            added,
            removed,
            line,
            redo: None,
        });
        self.current = self.nodes.len() - 1;
        self.nodes[parent].redo = Some(self.current);
    }

    /// Goes to a node: the text to write, if it isn't the current one.
    /// Redo from each node above it then leads back down to it.
    pub fn jump(&mut self, to: usize) -> Option<String> {
        if to == self.current || to >= self.nodes.len() {
            return None;
        }
        let mut at = to;
        while let Some(parent) = self.nodes[at].parent {
            self.nodes[parent].redo = Some(at);
            at = parent;
        }
        let from = std::mem::replace(&mut self.current, to);
        self.active = true;
        self.jumps += 1;
        let text = self.nodes[to].text.clone();
        self.waiting = Waiting::Jump {
            text: text.clone(),
            from,
        };
        Some(text)
    }

    /// Where an undo goes: the current node's parent.
    pub fn undo_target(&self) -> Option<usize> {
        self.nodes[self.current].parent
    }

    /// Where a redo goes: the child last made or gone back to.
    pub fn redo_target(&self) -> Option<usize> {
        self.nodes[self.current]
            .redo
            .or_else(|| (0..self.nodes.len()).rfind(|&n| self.nodes[n].parent == Some(self.current)))
    }

    /// The rows to draw, newest first, each with where its line runs.
    pub fn rows(&self) -> Vec<Row> {
        // Each lane holds the node its line runs down to.
        let mut lanes: Vec<Option<usize>> = Vec::new();
        let mut rows = Vec::with_capacity(self.nodes.len());
        for node in (0..self.nodes.len()).rev() {
            let into: Vec<usize> = (0..lanes.len()).filter(|&l| lanes[l] == Some(node)).collect();
            let lane = match into.first() {
                Some(&lane) => lane,
                None => match lanes.iter().position(Option::is_none) {
                    Some(free) => free,
                    None => {
                        lanes.push(None);
                        lanes.len() - 1
                    }
                },
            };
            let through: Vec<usize> = (0..lanes.len())
                .filter(|&l| lanes[l].is_some() && lanes[l] != Some(node))
                .collect();
            for &l in &into {
                lanes[l] = None;
            }
            let parent = self.nodes[node].parent;
            lanes[lane] = parent;
            while lanes.last() == Some(&None) {
                lanes.pop();
            }
            rows.push(Row {
                node,
                lane,
                into,
                through,
                down: parent.is_some(),
                width: lanes.len().max(lane + 1),
            });
        }
        rows
    }
}

/// One row of the drawn tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub node: usize,
    /// The column its dot is in.
    pub lane: usize,
    /// The lanes whose lines come down into its dot from above.
    pub into: Vec<usize>,
    /// The lanes whose lines run past it.
    pub through: Vec<usize>,
    /// Whether a line leaves its dot downward, to its parent.
    pub down: bool,
    /// How many lanes are in use below it.
    pub width: usize,
}

/// Lines added and removed between two texts, and the first line changed,
/// as words: the newer side's when it has one.
fn count(old: &str, new: &str) -> (usize, usize, String) {
    let diff = similar::TextDiff::from_lines(old, new);
    let mut added = 0;
    let mut removed = 0;
    let (mut first_added, mut first_removed) = (None, None);
    for change in diff.iter_all_changes() {
        let words = || words(change.value());
        match change.tag() {
            similar::ChangeTag::Insert => {
                added += 1;
                if first_added.is_none() {
                    first_added = words();
                }
            }
            similar::ChangeTag::Delete => {
                removed += 1;
                if first_removed.is_none() {
                    first_removed = words();
                }
            }
            similar::ChangeTag::Equal => {}
        }
    }
    (added, removed, first_added.or(first_removed).unwrap_or_default())
}

/// A line of markdown without its list, task or heading marks, if it has
/// any words.
fn words(line: &str) -> Option<String> {
    let mut text = line.trim();
    for mark in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "> "] {
        if let Some(rest) = text.strip_prefix(mark) {
            text = rest;
            break;
        }
    }
    let text = text.trim_start_matches('#').trim();
    (!text.is_empty()).then(|| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(tree: &mut EditTree, text: &str) {
        tree.edited(EditKind::Source);
        tree.observe(text);
    }

    #[test]
    fn edits_after_an_undo_start_a_branch() {
        let mut tree = EditTree::new("a\n");
        edit(&mut tree, "a\nb\n");
        edit(&mut tree, "a\nb\nc\n");
        assert_eq!(tree.current, 2);
        assert!(tree.active);
        // Undo: back to the first edit, written as the newest text.
        let to = tree.undo_target().unwrap();
        assert_eq!(tree.jump(to).as_deref(), Some("a\nb\n"));
        // A read from before the write lands changes nothing.
        tree.observe("a\nb\nc\n");
        assert_eq!(tree.current, 1);
        tree.observe("a\nb\n");
        edit(&mut tree, "a\nb\nd\n");
        assert_eq!(tree.nodes.len(), 4);
        assert_eq!(tree.nodes[3].parent, Some(1));
        assert_eq!((tree.nodes[3].added, tree.nodes[3].removed), (1, 0));
        assert_eq!(tree.nodes[3].line, "d");
        // Redo from the fork goes down the newest branch.
        tree.jump(1);
        tree.observe("a\nb\n");
        assert_eq!(tree.redo_target(), Some(3));
        // Going back to the old branch makes it the one redo follows.
        tree.jump(2);
        tree.observe("a\nb\nc\n");
        tree.jump(0);
        tree.observe("a\n");
        assert_eq!(tree.redo_target(), Some(1));
        tree.jump(1);
        tree.observe("a\nb\n");
        assert_eq!(tree.redo_target(), Some(2));
    }

    #[test]
    fn outside_changes_are_kept_as_one_node_and_stop_the_keys() {
        let mut tree = EditTree::new("a\n");
        edit(&mut tree, "b\n");
        tree.observe("c\n");
        tree.observe("d\n");
        assert_eq!(tree.nodes.len(), 3);
        assert_eq!(tree.nodes[2].kind, EditKind::Outside);
        assert_eq!(tree.nodes[2].text, "d\n");
        assert!(!tree.active);
        assert!(tree.has_edits());
    }

    #[test]
    fn a_failed_jump_puts_the_current_node_back() {
        let mut tree = EditTree::new("a\n");
        edit(&mut tree, "b\n");
        tree.jump(0);
        tree.failed();
        assert_eq!(tree.current, 1);
    }

    #[test]
    fn rows_put_branches_in_lanes_newest_first() {
        let mut tree = EditTree::new("a\n");
        edit(&mut tree, "b\n");
        edit(&mut tree, "c\n");
        tree.jump(1);
        tree.observe("b\n");
        edit(&mut tree, "d\n");
        let rows = tree.rows();
        let order: Vec<usize> = rows.iter().map(|r| r.node).collect();
        assert_eq!(order, [3, 2, 1, 0]);
        assert_eq!(rows[0].lane, 0);
        assert_eq!(rows[1].lane, 1);
        assert_eq!(rows[1].through, [0]);
        // Both branches join at their fork.
        assert_eq!(rows[2].node, 1);
        assert_eq!(rows[2].into, [0, 1]);
        assert_eq!(rows[3].into, [0]);
        assert!(!rows[3].down);
    }
}
