//! What a review is about, beyond its code: the pull request's
//! description, and whatever people or agents attach to it, such as a
//! Knowledge Base note, a link, a file or a note in Markdown. rb web shows
//! it in "About this review", and `rb pull` puts it in the agent's prompt.

use serde_json::{Value, json};

use crate::Error;
use crate::comments::now;
use crate::store::{Context, ContextKind, Review, State};

/// The most of one item's text a prompt carries, so a long note doesn't
/// crowd out the comments.
const PROMPT_LIMIT: usize = 6000;

/// What is being attached.
pub struct New {
    pub kind: ContextKind,
    /// A Knowledge Base note, a URL or a file, for those kinds.
    pub target: Option<String>,
    pub title: Option<String>,
    /// Markdown: the note itself, or a few words about a link or file.
    pub body: Option<String>,
    pub author: String,
}

/// Attaches something to a review and returns its id.
pub fn add(state: &mut State, i: usize, new: New) -> Result<u64, Error> {
    let review = &state.reviews[i];
    let target = new.target.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let mut body = new.body.map(|b| b.trim().to_string()).filter(|b| !b.is_empty());
    let mut title = new.title.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    match new.kind {
        ContextKind::Description => {
            return Err(Error::new(
                "The description comes from the pull request. Attach a note with --text instead.",
            ));
        }
        ContextKind::Note => {
            if body.is_none() {
                return Err(Error::new("The note is empty."));
            }
        }
        ContextKind::Url => {
            let url = target.as_deref().ok_or_else(|| Error::new("Which link?"))?;
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err(Error::new(format!(
                    "{url} isn't a web address, like https://example.com."
                )));
            }
        }
        ContextKind::File => {
            let path = target.as_deref().ok_or_else(|| Error::new("Which file?"))?;
            let relative = crate::review::relative(&review.path, path)?;
            if !review.path.join(&relative).is_file() {
                return Err(Error::new(format!("{relative} isn't a file in {}.", review.name)));
            }
            title.get_or_insert_with(|| relative.clone());
            let id = next_id(review);
            state.reviews[i].context.push(Context {
                id,
                kind: ContextKind::File,
                title,
                target: Some(relative),
                body,
                author: new.author,
                at: now(),
            });
            return Ok(id);
        }
        ContextKind::Kb => {
            let note = target
                .as_deref()
                .ok_or_else(|| Error::new("Which Knowledge Base note?"))?;
            // A copy of the note as it is now, so agents and rb web can read
            // it without kb, and over SSH.
            if body.is_none()
                && let Some((note_title, text)) = kb_note(note)
            {
                title.get_or_insert(note_title);
                body = Some(text);
            }
            title.get_or_insert_with(|| note.to_string());
        }
    }
    let id = next_id(review);
    state.reviews[i].context.push(Context {
        id,
        kind: new.kind,
        title,
        target,
        body,
        author: new.author,
        at: now(),
    });
    Ok(id)
}

/// Takes something off a review.
pub fn remove(state: &mut State, i: usize, id: u64) -> Result<(), Error> {
    let review = &mut state.reviews[i];
    let before = review.context.len();
    review.context.retain(|c| c.id != id);
    if review.context.len() == before {
        return Err(Error::new(format!(
            "{} has nothing attached with id {id}. `rb context` lists what is.",
            review.name
        )));
    }
    Ok(())
}

/// The review's description, if it has one.
pub fn description(review: &Review) -> Option<&str> {
    let mut all = review.context.iter();
    all.find(|c| c.kind == ContextKind::Description)?.body.as_deref()
}

/// Keeps the pull request's description as the review's first item,
/// replacing the one before; an empty description takes it away.
pub fn set_description(review: &mut Review, text: Option<&str>) {
    let text = text.map(str::trim).filter(|t| !t.is_empty());
    let at = review.context.iter().position(|c| c.kind == ContextKind::Description);
    match (at, text) {
        (Some(at), Some(text)) => {
            if review.context[at].body.as_deref() != Some(text) {
                review.context[at].body = Some(text.to_string());
                review.context[at].at = now();
            }
        }
        (Some(at), None) => {
            review.context.remove(at);
        }
        (None, Some(text)) => {
            let id = next_id(review);
            review.context.insert(
                0,
                Context {
                    id,
                    kind: ContextKind::Description,
                    title: Some("Description".into()),
                    target: review.url.clone(),
                    body: Some(text.to_string()),
                    author: "GitHub".into(),
                    at: now(),
                },
            );
        }
        (None, None) => {}
    }
}

fn next_id(review: &Review) -> u64 {
    review.context.iter().map(|c| c.id).max().unwrap_or(0) + 1
}

/// The review's context as the editors and agents read it, a file's text
/// read fresh from the checkout.
pub fn list(review: &Review) -> Vec<Value> {
    review
        .context
        .iter()
        .map(|c| {
            let mut value = serde_json::to_value(c).unwrap_or(Value::Null);
            if c.kind == ContextKind::File
                && let Some(path) = &c.target
                && let Ok(text) = std::fs::read_to_string(review.path.join(path))
            {
                value["text"] = json!(text);
            }
            value
        })
        .collect()
}

/// The context as a section of `rb pull`'s prompt, or nothing when there
/// is none.
pub fn prompt(review: &Review) -> String {
    if review.context.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n# About this review\n");
    for c in list(review) {
        let kind = c["kind"].as_str().unwrap_or_default();
        let title = c["title"].as_str().unwrap_or(kind);
        let what = match kind {
            "description" => "the pull request's description".to_string(),
            "kb" => format!("Knowledge Base note {}", c["target"].as_str().unwrap_or(title)),
            "url" => format!("link {}", c["target"].as_str().unwrap_or_default()),
            "file" => format!("file {}", c["target"].as_str().unwrap_or_default()),
            _ => "note".to_string(),
        };
        out.push_str(&format!(
            "\n## {title}\n\n{what}, attached by {}.\n",
            c["author"].as_str().unwrap_or_default()
        ));
        let text = c["body"]
            .as_str()
            .into_iter()
            .chain(c["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        if !text.trim().is_empty() {
            out.push('\n');
            out.push_str(&clip(text.trim(), PROMPT_LIMIT));
            out.push('\n');
        }
    }
    out
}

fn clip(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n\n[cut short: {} more characters]", &text[..end], text.len() - end)
}

/// A Knowledge Base note's title and text, from the kb command.
fn kb_note(note: &str) -> Option<(String, String)> {
    let out = std::process::Command::new("kb")
        .args(["show", note])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let title = text
        .lines()
        .take_while(|l| !l.is_empty())
        .find_map(|l| l.strip_prefix("title:"))
        .map(|t| t.trim().trim_matches('"').to_string())
        .unwrap_or_else(|| note.to_string());
    Some((title, text))
}

/// What a person or agent asked for, as the kind and target `add` takes.
pub fn kind(word: &str) -> Result<ContextKind, Error> {
    Ok(match word {
        "kb" | "note-kb" | "knowledge-base" => ContextKind::Kb,
        "url" | "link" => ContextKind::Url,
        "file" => ContextKind::File,
        "note" | "text" | "markdown" => ContextKind::Note,
        other => {
            return Err(Error::new(format!(
                "{other} isn't something rb attaches: kb, url, file or note."
            )));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_note_is_cut_on_a_character() {
        let text = "é".repeat(10);
        let clipped = clip(&text, 5);
        assert!(clipped.starts_with("éé"));
        assert!(clipped.contains("more characters"));
        assert_eq!(clip("short", 10), "short");
    }
}
