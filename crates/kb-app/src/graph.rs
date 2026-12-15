//! What the graph screen draws: which notes and lines its filters keep, and
//! where each note sits. Nothing here knows about GPUI.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use crate::backend::{Library, NoteRow};
use crate::model::{GraphScope, GraphView};

/// Whether a line is a link between notes or a note's line to its parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EdgeKind {
    Link,
    Tree,
}

/// A line between two shown notes, by their places in [`Shown::ids`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Line {
    pub from: usize,
    pub to: usize,
    pub label: Option<String>,
    pub kind: EdgeKind,
}

/// The notes and lines the graph shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shown {
    pub ids: Vec<String>,
    pub lines: Vec<Line>,
    /// How many links each shown note has in the whole vault, either way.
    pub degree: Vec<usize>,
    /// How many notes the vault has.
    pub total: usize,
}

impl Shown {
    pub fn index(&self, id: &str) -> Option<usize> {
        self.ids.iter().position(|i| i == id)
    }

    /// The notes one line from `at`.
    pub fn neighbours(&self, at: usize) -> HashSet<usize> {
        self.lines
            .iter()
            .filter_map(|l| match (l.from == at, l.to == at) {
                (true, _) => Some(l.to),
                (_, true) => Some(l.from),
                _ => None,
            })
            .collect()
    }
}

/// The notes and lines the graph shows for `view`.
///
/// A global graph shows every note its filters keep. With a tag, it starts
/// from the tagged notes and reaches `depth` links out to notes the other
/// filters keep. A local graph starts from its focus and reaches `depth`
/// links out to notes every filter keeps.
pub fn visible(library: &Library, view: &GraphView) -> Shown {
    // Archived notes stay out unless the graph is filtered to them.
    let kept = |note: &NoteRow| {
        view.status
            .map_or(note.summary.status != kb_core::Status::Archived, |s| {
                note.summary.status == s
            })
            && (view.kinds.is_empty()
                || note
                    .summary
                    .kind
                    .as_ref()
                    .is_some_and(|k| view.kinds.contains(&k.to_lowercase())))
    };
    let tagged = |note: &NoteRow| {
        view.tag
            .as_ref()
            .is_none_or(|tag| note.summary.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)))
    };

    let mut around: HashMap<&str, Vec<&str>> = HashMap::new();
    for edge in &library.links {
        around.entry(&edge.from).or_default().push(&edge.to);
        around.entry(&edge.to).or_default().push(&edge.from);
    }
    if view.tree_lines {
        for (child, parent) in &library.parents {
            around.entry(child).or_default().push(parent);
            around.entry(parent).or_default().push(child);
        }
    }
    let note = |id: &str| library.note(id);

    let keep = match (view.scope, view.focus.as_deref().and_then(note)) {
        (GraphScope::Local, Some(focus)) => reach(vec![focus.summary.id.as_str()], &around, view.depth, &|id| {
            note(id).is_some_and(|n| kept(n) && tagged(n))
        }),
        _ if view.tag.is_some() => {
            let start = library
                .notes
                .iter()
                .filter(|n| kept(n) && tagged(n))
                .map(|n| n.summary.id.as_str())
                .collect();
            reach(start, &around, view.depth, &|id| note(id).is_some_and(kept))
        }
        _ => library
            .notes
            .iter()
            .filter(|n| kept(n))
            .map(|n| n.summary.id.as_str())
            .collect(),
    };

    // Notes in vault order, so the same filters always give the same list.
    let ids: Vec<String> = library
        .notes
        .iter()
        .filter(|n| keep.contains(n.summary.id.as_str()))
        .map(|n| n.summary.id.clone())
        .collect();
    let at: HashMap<&str, usize> = ids.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
    let mut seen = HashSet::new();
    let mut lines = Vec::new();
    for edge in &library.links {
        if let (Some(&from), Some(&to)) = (at.get(edge.from.as_str()), at.get(edge.to.as_str()))
            && seen.insert((from, to, edge.label.clone()))
        {
            lines.push(Line {
                from,
                to,
                label: edge.label.clone(),
                kind: EdgeKind::Link,
            });
        }
    }
    if view.tree_lines {
        for (child, parent) in &library.parents {
            if let (Some(&from), Some(&to)) = (at.get(child.as_str()), at.get(parent.as_str())) {
                lines.push(Line {
                    from,
                    to,
                    label: None,
                    kind: EdgeKind::Tree,
                });
            }
        }
    }
    let mut linked: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for edge in &library.links {
        linked.entry(&edge.from).or_default().insert(&edge.to);
        linked.entry(&edge.to).or_default().insert(&edge.from);
    }
    let degree = ids
        .iter()
        .map(|id| linked.get(id.as_str()).map_or(0, BTreeSet::len))
        .collect();
    Shown {
        ids,
        lines,
        degree,
        total: library
            .notes
            .iter()
            .filter(|n| n.summary.status != kb_core::Status::Archived)
            .count(),
    }
}

/// The notes up to `depth` lines from `start`, through notes `joins`
/// keeps.
fn reach<'a>(
    start: Vec<&'a str>,
    around: &HashMap<&'a str, Vec<&'a str>>,
    depth: usize,
    joins: &dyn Fn(&str) -> bool,
) -> HashSet<&'a str> {
    let mut keep: HashSet<&str> = start.iter().copied().collect();
    let mut queue: VecDeque<(&str, usize)> = start.into_iter().map(|id| (id, 0)).collect();
    while let Some((id, d)) = queue.pop_front() {
        if d == depth {
            continue;
        }
        for &other in around.get(id).into_iter().flatten() {
            if !keep.contains(other) && joins(other) {
                keep.insert(other);
                queue.push_back((other, d + 1));
            }
        }
    }
    keep
}

/// The ideal distance between two linked notes, in pixels at zoom 1.
const SPACING: f32 = 130.;

/// The most room a layout takes at zoom 1, in pixels: what's left of a
/// laptop's window beside the sidebar, less room for labels.
const FIT: (f32, f32) = (760., 470.);

/// Places the shown notes with a force layout: every pair pushes apart,
/// each line pulls its ends together, and a weak pull to the centre keeps
/// unlinked notes near the rest. The same notes and lines always land in
/// the same places, centred on (0, 0).
pub fn layout(shown: &Shown) -> Vec<(f32, f32)> {
    let n = shown.ids.len();
    if n == 0 {
        return Vec::new();
    }
    // Start on a sunflower spiral, the most linked notes in the middle.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(shown.degree[i]), i));
    let mut at = vec![(0f32, 0f32); n];
    for (rank, &i) in order.iter().enumerate() {
        let r = SPACING * 0.6 * (rank as f32).sqrt();
        let a = rank as f32 * 2.399_963;
        at[i] = (r * a.cos(), r * a.sin());
    }
    let k = SPACING;
    let pairs: Vec<(usize, usize)> = shown
        .lines
        .iter()
        .filter(|l| l.from != l.to)
        .map(|l| (l.from, l.to))
        .collect();
    const ROUNDS: usize = 300;
    // Notes further apart than this don't push each other; past 400 notes,
    // only notes in nearby cells are compared.
    let cell = 3. * k;
    for round in 0..ROUNDS {
        let heat = k * 0.5 * (1. - round as f32 / ROUNDS as f32) + 1.;
        let mut push = vec![(0f32, 0f32); n];
        let apart = |i: usize, j: usize, push: &mut Vec<(f32, f32)>| {
            let (dx, dy) = (at[i].0 - at[j].0, at[i].1 - at[j].1);
            // Labels are wide, so notes side by side push harder than
            // notes above each other.
            let d2 = ((dx / 1.6).powi(2) + dy * dy).max(1.);
            // Far apart, notes stop pushing, so lone notes stay near.
            if d2 > cell * cell {
                return;
            }
            let f = k * k / d2;
            push[i].0 += dx * f;
            push[i].1 += dy * f;
            push[j].0 -= dx * f;
            push[j].1 -= dy * f;
        };
        if n <= 400 {
            for i in 0..n {
                for j in i + 1..n {
                    apart(i, j, &mut push);
                }
            }
        } else {
            let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
            for (i, p) in at.iter().enumerate() {
                grid.entry(((p.0 / cell).floor() as i32, (p.1 / cell).floor() as i32))
                    .or_default()
                    .push(i);
            }
            for (&(cx, cy), members) in &grid {
                for &i in members {
                    for ox in -1..=1 {
                        for oy in -1..=1 {
                            for &j in grid.get(&(cx + ox, cy + oy)).into_iter().flatten() {
                                if j > i {
                                    apart(i, j, &mut push);
                                }
                            }
                        }
                    }
                }
            }
        }
        for &(i, j) in &pairs {
            let (dx, dy) = (at[i].0 - at[j].0, at[i].1 - at[j].1);
            let d = (dx * dx + dy * dy).sqrt().max(1.);
            let f = d / k;
            push[i].0 -= dx * f;
            push[i].1 -= dy * f;
            push[j].0 += dx * f;
            push[j].1 += dy * f;
        }
        for (i, p) in at.iter_mut().enumerate() {
            let pull = 0.15 * p.0.hypot(p.1) / k;
            push[i].0 -= p.0 * pull;
            push[i].1 -= p.1 * pull;
            let len = (push[i].0 * push[i].0 + push[i].1 * push[i].1).sqrt();
            if len > 0. {
                let step = len.min(heat) / len;
                p.0 += push[i].0 * step;
                p.1 += push[i].1 * step;
            }
        }
    }
    // Centre the notes, and shrink them to fit a window if they spread
    // wider; zooming brings them back.
    let (min, max) = at
        .iter()
        .fold(((f32::MAX, f32::MAX), (f32::MIN, f32::MIN)), |(lo, hi), p| {
            ((lo.0.min(p.0), lo.1.min(p.1)), (hi.0.max(p.0), hi.1.max(p.1)))
        });
    let centre = ((min.0 + max.0) / 2., (min.1 + max.1) / 2.);
    let scale = (FIT.0 / (max.0 - min.0).max(1.))
        .min(FIT.1 / (max.1 - min.1).max(1.))
        .min(1.);
    at.into_iter()
        .map(|p| ((p.0 - centre.0) * scale, (p.1 - centre.1) * scale))
        .collect()
}

/// A note's width on the graph: the more links, the bigger.
pub fn diameter(degree: usize) -> f32 {
    (12. + 2. * degree as f32).min(28.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_the_same_each_time_and_keeps_notes_apart() {
        let shown = Shown {
            ids: (0..12).map(|i| i.to_string()).collect(),
            lines: (1..12)
                .map(|i| Line {
                    from: 0,
                    to: i,
                    label: None,
                    kind: EdgeKind::Link,
                })
                .collect(),
            degree: std::iter::once(11).chain(std::iter::repeat_n(1, 11)).collect(),
            total: 12,
        };
        let first = layout(&shown);
        assert_eq!(first, layout(&shown));
        for i in 0..12 {
            for j in i + 1..12 {
                let d = ((first[i].0 - first[j].0).powi(2) + (first[i].1 - first[j].1).powi(2)).sqrt();
                assert!(d > 40., "{i} and {j} are {d} apart");
            }
        }
        // The hub ends up in the middle, and everything fits.
        let hub = first[0].0.hypot(first[0].1);
        assert!(first[1..].iter().all(|p| p.0.hypot(p.1) > hub), "{first:?}");
        assert!(
            first
                .iter()
                .all(|p| p.0.abs() <= FIT.0 / 2. + 0.1 && p.1.abs() <= FIT.1 / 2. + 0.1)
        );
    }

    #[test]
    fn notes_grow_with_their_links() {
        assert_eq!(diameter(0), 12.);
        assert_eq!(diameter(3), 18.);
        assert_eq!(diameter(20), 28.);
    }
}
