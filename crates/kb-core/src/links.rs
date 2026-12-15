//! Finding the links in a note's body: `[[wikilinks]]` and markdown links to
//! other `.md` files. Links inside code blocks and inline code don't count.
//! A line written `blocked by:: [[Other note]]` gives its links a label, as
//! Obsidian's inline fields do.

use serde::Serialize;

/// A link written in a note's body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BodyLink {
    /// What the link points at, as written: a title, a file name or a path.
    pub target: String,
    /// The heading after `#`, if any.
    pub heading: Option<String>,
    /// 1-based line in the body.
    pub line: usize,
    /// What the link means, from a `label:: [[Note]]` line.
    pub label: Option<String>,
}

/// Every link in `body`, in order.
pub fn body_links(body: &str) -> Vec<BodyLink> {
    let mut links = Vec::new();
    let mut fence: Option<String> = None;
    for (index, line) in body.lines().enumerate() {
        let trimmed = line.trim_start();
        if let Some(open) = &fence {
            if trimmed.starts_with(open.as_str()) {
                fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker: String = trimmed.chars().take_while(|c| *c == '`' || *c == '~').collect();
            fence = Some(marker);
            continue;
        }
        let first = links.len();
        scan_line(line, index + 1, &mut links);
        if let Some(label) = line_label(line) {
            for link in &mut links[first..] {
                link.label = Some(label.clone());
            }
        }
    }
    links
}

/// The label a line gives its links: the words before `::` on a line such
/// as `- blocked by:: [[Other note]]`.
pub fn line_label(line: &str) -> Option<String> {
    let text = list_item_text(line);
    let (key, _) = text.split_once("::")?;
    let key = key.trim();
    (!key.is_empty() && !key.contains('[') && !key.contains('`')).then(|| key.to_string())
}

/// A line's text without the list marker or task box in front of it.
pub fn list_item_text(line: &str) -> &str {
    let mut text = line.trim_start();
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = text.strip_prefix(marker) {
            text = rest.trim_start();
            break;
        }
    }
    for task in ["[ ] ", "[x] ", "[X] "] {
        if let Some(rest) = text.strip_prefix(task) {
            text = rest.trim_start();
            break;
        }
    }
    text
}

/// The line that writes a link in a note's Links section.
pub fn link_line(title: &str, label: Option<&str>) -> String {
    match label {
        Some(label) => format!("- {label}:: [[{title}]]"),
        None => format!("- [[{title}]]"),
    }
}

fn scan_line(line: &str, number: usize, links: &mut Vec<BodyLink>) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'`' => {
                // Skip inline code up to the matching run of backticks.
                let run = bytes[i..].iter().take_while(|b| **b == b'`').count();
                let ticks = &line[i..i + run];
                match line[i + run..].find(ticks) {
                    Some(end) => i += run + end + run,
                    None => i += run,
                }
            }
            b'[' if bytes.get(i + 1) == Some(&b'[') => {
                let start = i + 2;
                match line[start..].find("]]") {
                    Some(end) => {
                        let inner = &line[start..start + end];
                        if let Some(link) = wikilink(inner, number) {
                            links.push(link);
                        }
                        i = start + end + 2;
                    }
                    None => i += 2,
                }
            }
            b'[' => match markdown_link(&line[i..], number) {
                Some((link, consumed)) => {
                    if let Some(link) = link {
                        links.push(link);
                    }
                    i += consumed;
                }
                None => i += 1,
            },
            _ => i += 1,
        }
    }
}

fn wikilink(inner: &str, line: usize) -> Option<BodyLink> {
    let without_alias = inner.split('|').next().unwrap_or_default();
    let (target, heading) = split_heading(without_alias);
    let target = target.trim();
    if target.is_empty() {
        return None;
    }
    Some(BodyLink {
        target: target.to_string(),
        heading,
        line,
        label: None,
    })
}

/// Parses `[text](dest)` at the start of `text`. Returns the link, if it is
/// one to a local markdown file, and how many bytes the construct took.
fn markdown_link(text: &str, line: usize) -> Option<(Option<BodyLink>, usize)> {
    let close = text.find("](")?;
    let rest = &text[close + 2..];
    let end = rest.find(')')?;
    let consumed = close + 2 + end + 1;
    let dest = rest[..end].trim();
    let dest = dest.split_whitespace().next().unwrap_or_default();
    let dest = dest.trim_start_matches('<').trim_end_matches('>');
    if dest.contains("://") || dest.starts_with("mailto:") || dest.starts_with('#') {
        return Some((None, consumed));
    }
    let (path, heading) = split_heading(dest);
    if !path.to_ascii_lowercase().ends_with(".md") {
        return Some((None, consumed));
    }
    let path = path.replace("%20", " ");
    let path = path.trim_start_matches("./").to_string();
    Some((
        Some(BodyLink {
            target: path,
            heading,
            line,
            label: None,
        }),
        consumed,
    ))
}

fn split_heading(text: &str) -> (&str, Option<String>) {
    match text.split_once('#') {
        Some((target, heading)) if !heading.trim().is_empty() => (target, Some(heading.trim().to_string())),
        Some((target, _)) => (target, None),
        None => (text, None),
    }
}

/// Strips `[[` and `]]` from a link written in frontmatter, such as
/// `parent: "[[Knowledge base app]]"`. Plain text is returned as is.
pub fn frontmatter_link_target(value: &str) -> Option<String> {
    let value = value.trim();
    let inner = value
        .strip_prefix("[[")
        .and_then(|v| v.strip_suffix("]]"))
        .unwrap_or(value);
    let target = inner.split('|').next().unwrap_or_default();
    let target = split_heading(target).0.trim();
    (!target.is_empty()).then(|| target.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn targets(body: &str) -> Vec<String> {
        body_links(body).into_iter().map(|l| l.target).collect()
    }

    #[test]
    fn finds_wikilinks_with_headings_and_aliases() {
        let links = body_links("See [[Git primer]] and [[Sync engine#Conflicts|the conflicts part]].");
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].target, "Git primer");
        assert_eq!(links[1].target, "Sync engine");
        assert_eq!(links[1].heading.as_deref(), Some("Conflicts"));
    }

    #[test]
    fn finds_markdown_links_to_local_notes_only() {
        let body = "[a](notes/a.md) [b](https://example.com/b.md) [c](image.png) [d](./my%20note.md#top)";
        assert_eq!(targets(body), ["notes/a.md", "my note.md"]);
    }

    #[test]
    fn ignores_links_in_code() {
        let body = "`[[not a link]]`\n```\n[[also not]]\n```\n[[real]]";
        assert_eq!(targets(body), ["real"]);
    }

    #[test]
    fn counts_embeds_as_links() {
        assert_eq!(targets("![[Diagram]]"), ["Diagram"]);
    }

    #[test]
    fn records_the_line_of_each_link() {
        let links = body_links("one\n\n[[three]]");
        assert_eq!(links[0].line, 3);
    }

    #[test]
    fn labels_links_on_a_field_line() {
        let links = body_links("- blocked by:: [[Spike]]\n- [[Plain]]\nA note:: with no link\nSee [[Prose]].");
        let labels: Vec<_> = links.iter().map(|l| (l.target.as_str(), l.label.as_deref())).collect();
        assert_eq!(
            labels,
            [("Spike", Some("blocked by")), ("Plain", None), ("Prose", None)]
        );
    }

    #[test]
    fn reads_links_written_in_frontmatter() {
        assert_eq!(
            frontmatter_link_target("[[Parent note]]").as_deref(),
            Some("Parent note")
        );
        assert_eq!(frontmatter_link_target("Plain title").as_deref(), Some("Plain title"));
        assert_eq!(frontmatter_link_target("[[]]"), None);
    }
}
