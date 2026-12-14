//! Plain full-text search over titles, tags and bodies.

use serde::{Deserialize, Serialize};

use crate::note::NoteSummary;
use crate::vault::StoredNote;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    #[serde(flatten)]
    pub note: NoteSummary,
    pub score: u32,
    /// The first body line that matches, trimmed.
    pub snippet: Option<String>,
}

/// Notes that contain every word of `query`, best first. A word in the
/// title counts most, then a tag, then each time it appears in the body.
pub(crate) fn search(notes: &[StoredNote], query: &str) -> Vec<SearchHit> {
    let words: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<SearchHit> = notes
        .iter()
        .filter_map(|stored| {
            let title = stored.summary.title.to_lowercase();
            let body = stored.note.body().to_lowercase();
            let tags: Vec<String> = stored.summary.tags.iter().map(|t| t.to_lowercase()).collect();
            let mut score = 0;
            for word in &words {
                let in_title = title.contains(word.as_str());
                let in_tags = tags.iter().any(|t| t.contains(word.as_str()));
                let in_body = body.matches(word.as_str()).count() as u32;
                if !in_title && !in_tags && in_body == 0 {
                    return None;
                }
                score += u32::from(in_title) * 10 + u32::from(in_tags) * 5 + in_body.min(20);
            }
            let snippet = stored
                .note
                .body()
                .lines()
                .find(|line| {
                    let line = line.to_lowercase();
                    words.iter().any(|w| line.contains(w.as_str()))
                })
                .map(|line| line.trim().chars().take(160).collect());
            Some(SearchHit {
                note: stored.summary.clone(),
                score,
                snippet,
            })
        })
        .collect();
    hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.note.title.cmp(&b.note.title)));
    hits
}
