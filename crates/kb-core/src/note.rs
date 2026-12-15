//! A note: a markdown file with YAML frontmatter.

use serde::{Deserialize, Serialize};
use serde_yaml_ng::{Mapping, Value};

use crate::links::{self, BodyLink};
use crate::status::Status;

/// The frontmatter field that places a note under another in the tree.
pub const PARENT_FIELD: &str = "parent";

/// The frontmatter field that lists a note's edges to other notes.
pub const LINKS_FIELD: &str = "links";
/// The body section `kb link` writes links in.
pub const LINKS_HEADING: &str = "Links";
/// The body section that holds a note's to-do list.
pub const TODO_HEADING: &str = "Todo";

/// One item of a note's to-do list: a `- [ ] text` line under `## Todo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Todo {
    pub text: String,
    pub done: bool,
}

/// Where the section under `## heading` is in `lines`: the heading's line
/// and the line after the section's last, before the next `#` or `##`
/// heading.
pub fn section(lines: &[&str], heading: &str) -> Option<(usize, usize)> {
    let marker = format!("## {heading}");
    let start = lines.iter().position(|l| l.trim().eq_ignore_ascii_case(&marker))?;
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.starts_with("# ") || l.starts_with("## "))
        .map(|p| start + 1 + p)
        .unwrap_or(lines.len());
    Some((start, end))
}

/// Fields kb manages itself. Everything else is free metadata.
/// The frontmatter field that lists the headings whose sections are
/// compacted: drawn closed, with their text kept in the note.
pub const COMPACTED_FIELD: &str = "compacted";

pub const RESERVED_FIELDS: [&str; 9] = [
    "id",
    "title",
    "type",
    "status",
    "tags",
    "created",
    PARENT_FIELD,
    LINKS_FIELD,
    COMPACTED_FIELD,
];

/// An edge written in the frontmatter `links:` list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontmatterLink {
    pub target: String,
    pub label: Option<String>,
}

fn read_link(item: &Value) -> Option<FrontmatterLink> {
    match item {
        Value::String(s) => Some(FrontmatterLink {
            target: links::frontmatter_link_target(s)?,
            label: None,
        }),
        Value::Mapping(map) => Some(FrontmatterLink {
            target: links::frontmatter_link_target(map.get("to")?.as_str()?)?,
            label: map
                .get("label")
                .and_then(Value::as_str)
                .map(str::to_string)
                .filter(|l| !l.is_empty()),
        }),
        _ => None,
    }
}

/// A frontmatter block that isn't valid YAML, or isn't a mapping.
#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("the frontmatter isn't valid YAML ({source}). Fix the YAML between the `---` lines.")]
    Yaml {
        #[source]
        source: serde_yaml_ng::Error,
    },
    #[error("the frontmatter must be a list of `key: value` fields, not a single value.")]
    NotAMapping,
    #[error("the frontmatter starts with `---` but has no closing `---` line. Add one after the last field.")]
    Unclosed,
}

/// A note's file contents, split into frontmatter and body. Unknown fields
/// and their order are kept when the note is written back.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    frontmatter: Mapping,
    body: String,
}

impl Note {
    /// A new note with an id, title, status and creation date.
    pub fn new(id: &str, title: &str, status: Status, created: &str) -> Note {
        let mut note = Note {
            frontmatter: Mapping::new(),
            body: format!("# {title}\n"),
        };
        note.set("id", Value::from(id));
        note.set("title", Value::from(title));
        note.set("status", Value::from(status.as_str()));
        note.set("created", Value::from(created));
        note
    }

    pub fn parse(text: &str) -> Result<Note, ParseError> {
        let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else {
            return Ok(Note {
                frontmatter: Mapping::new(),
                body: text.to_string(),
            });
        };
        let mut offset = 0;
        let mut yaml_end = None;
        for line in rest.split_inclusive('\n') {
            let bare = line.trim_end_matches(['\n', '\r']);
            if bare == "---" || bare == "..." {
                yaml_end = Some((offset, offset + line.len()));
                break;
            }
            offset += line.len();
        }
        let (yaml_len, body_start) = yaml_end.ok_or(ParseError::Unclosed)?;
        let yaml = &rest[..yaml_len];
        let frontmatter = if yaml.trim().is_empty() {
            Mapping::new()
        } else {
            match serde_yaml_ng::from_str::<Value>(yaml).map_err(|source| ParseError::Yaml { source })? {
                Value::Mapping(mapping) => mapping,
                Value::Null => Mapping::new(),
                _ => return Err(ParseError::NotAMapping),
            }
        };
        Ok(Note {
            frontmatter,
            body: rest[body_start..].to_string(),
        })
    }

    /// The file contents: frontmatter, then the body.
    pub fn to_markdown(&self) -> String {
        if self.frontmatter.is_empty() {
            return self.body.clone();
        }
        let yaml = serde_yaml_ng::to_string(&self.frontmatter).unwrap_or_default();
        format!("---\n{yaml}---\n{}", self.body)
    }

    pub fn frontmatter(&self) -> &Mapping {
        &self.frontmatter
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn set_body(&mut self, body: impl Into<String>) {
        self.body = body.into();
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.frontmatter.get(key).and_then(Value::as_str)
    }

    /// Sets a frontmatter field, keeping its place if it exists.
    pub fn set(&mut self, key: &str, value: Value) {
        if let Some(slot) = self.frontmatter.get_mut(key) {
            *slot = value;
        } else {
            self.frontmatter.insert(Value::from(key), value);
        }
    }

    /// Removes a frontmatter field. Returns false if it wasn't there.
    pub fn remove(&mut self, key: &str) -> bool {
        self.frontmatter.remove(key).is_some()
    }

    pub fn id(&self) -> Option<&str> {
        self.get_str("id")
    }

    /// The `title` field, else the first `# ` heading, else `fallback`
    /// (usually the file name).
    pub fn title_or(&self, fallback: &str) -> String {
        if let Some(title) = self.get_str("title") {
            return title.to_string();
        }
        self.body
            .lines()
            .find_map(|line| line.strip_prefix("# "))
            .map(|title| title.trim().to_string())
            .unwrap_or_else(|| fallback.to_string())
    }

    pub fn kind(&self) -> Option<&str> {
        self.get_str("type")
    }

    /// The status, or `None` when it's missing. A status that isn't one of
    /// the five is an error the caller can show.
    pub fn status(&self) -> Result<Option<Status>, crate::status::UnknownStatus> {
        match self.frontmatter.get("status") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => s.parse().map(Some),
            Some(other) => Err(crate::status::UnknownStatus(
                serde_yaml_ng::to_string(other).unwrap_or_default().trim().to_string(),
            )),
        }
    }

    pub fn set_status(&mut self, status: Status) {
        self.set("status", Value::from(status.as_str()));
    }

    pub fn tags(&self) -> Vec<String> {
        string_list(self.frontmatter.get("tags"))
    }

    /// The headings whose sections are compacted, from the frontmatter
    /// `compacted:` list. The text stays in the file; compacting only draws
    /// the section closed until it's opened again.
    pub fn compacted(&self) -> Vec<String> {
        string_list(self.frontmatter.get(COMPACTED_FIELD))
    }

    /// The text of each `#` heading in the body, outside code blocks.
    pub fn headings(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut fence = false;
        for line in self.body.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                fence = !fence;
                continue;
            }
            if fence {
                continue;
            }
            let hashes = trimmed.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&hashes)
                && let Some(text) = trimmed[hashes..].strip_prefix(' ')
            {
                out.push(text.trim().trim_end_matches('#').trim().to_string());
            }
        }
        out
    }

    /// The body with each compacted section's text swapped for one line,
    /// made by `placeholder` from the heading and how many lines it hides.
    /// A section runs from its heading to the next heading of the same or a
    /// higher level.
    pub fn compact_body(&self, placeholder: impl Fn(&str, usize) -> String) -> String {
        let keys: Vec<String> = self.compacted().iter().map(|h| heading_key(h)).collect();
        if keys.is_empty() {
            return self.body.clone();
        }
        let mut out: Vec<String> = Vec::new();
        let mut fence = false;
        // The level of the compacted section we're inside, and the lines it hid.
        let mut hiding: Option<(usize, String, usize)> = None;
        for line in self.body.lines() {
            let trimmed = line.trim_start();
            let is_fence = trimmed.starts_with("```") || trimmed.starts_with("~~~");
            let heading = if fence || is_fence { None } else { heading_level(line) };
            if is_fence {
                fence = !fence;
            }
            if let Some((at, ref title, count)) = hiding {
                if heading.is_some_and(|(l, _)| l <= at) {
                    out.push(placeholder(title, count));
                    out.push(String::new());
                    hiding = None;
                } else {
                    if !line.trim().is_empty() {
                        hiding = Some((at, title.clone(), count + 1));
                    }
                    continue;
                }
            }
            out.push(line.to_string());
            if let Some((l, text)) = heading
                && keys.contains(&heading_key(text))
            {
                out.push(String::new());
                hiding = Some((l, text.trim().to_string(), 0));
            }
        }
        if let Some((_, title, count)) = hiding {
            out.push(placeholder(&title, count));
        }
        let mut text = out.join("\n");
        if self.body.ends_with('\n') {
            text.push('\n');
        }
        text
    }

    /// Compacts or opens the section under `heading`. Returns the heading
    /// as the note writes it, and whether anything changed, or None if the
    /// note has no such heading.
    pub fn set_compacted(&mut self, heading: &str, compacted: bool) -> Option<(String, bool)> {
        let wanted = heading_key(heading);
        let found = self.headings().into_iter().find(|h| heading_key(h) == wanted)?;
        let mut current = self.compacted();
        let had = current.iter().any(|h| heading_key(h) == wanted);
        if had == compacted {
            return Some((found, false));
        }
        if compacted {
            current.push(found.clone());
        } else {
            current.retain(|h| heading_key(h) != wanted);
        }
        if current.is_empty() {
            self.remove(COMPACTED_FIELD);
        } else {
            self.set(
                COMPACTED_FIELD,
                Value::Sequence(current.into_iter().map(Value::from).collect()),
            );
        }
        Some((found, true))
    }

    /// Adds tags that aren't there yet. Returns the ones added.
    pub fn add_tags<'a>(&mut self, tags: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let mut current = self.tags();
        let mut added = Vec::new();
        for tag in tags {
            let tag = tag.trim().trim_start_matches('#');
            if !tag.is_empty() && !current.iter().any(|t| t == tag) {
                current.push(tag.to_string());
                added.push(tag.to_string());
            }
        }
        if !added.is_empty() {
            self.set("tags", Value::Sequence(current.into_iter().map(Value::from).collect()));
        }
        added
    }

    /// Removes tags. Returns the ones that were there.
    pub fn remove_tags<'a>(&mut self, tags: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let remove: Vec<&str> = tags.into_iter().map(|t| t.trim_start_matches('#')).collect();
        let (removed, kept): (Vec<String>, Vec<String>) =
            self.tags().into_iter().partition(|t| remove.contains(&t.as_str()));
        if !removed.is_empty() {
            self.set("tags", Value::Sequence(kept.into_iter().map(Value::from).collect()));
        }
        removed
    }

    pub fn created(&self) -> Option<String> {
        match self.frontmatter.get("created")? {
            Value::String(s) => Some(s.clone()),
            other => Some(serde_yaml_ng::to_string(other).ok()?.trim().to_string()),
        }
    }

    /// The edges written in the frontmatter `links:` list, as older vaults
    /// have them. Each entry is either `"[[Note]]"` or
    /// `{ to: "[[Note]]", label: blocked by }`. New links go in the body.
    pub fn links(&self) -> Vec<FrontmatterLink> {
        let Some(Value::Sequence(items)) = self.frontmatter.get(LINKS_FIELD) else {
            return match self.frontmatter.get(LINKS_FIELD) {
                Some(Value::String(s)) => links::frontmatter_link_target(s)
                    .map(|target| vec![FrontmatterLink { target, label: None }])
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
        };
        items.iter().filter_map(read_link).collect()
    }

    /// The links that `remove_link` can take out: the old frontmatter
    /// list and the lines of the `## Links` section that hold one link
    /// each, as `(target, label)`. Links in the note's own sentences aren't
    /// here; they go when the sentence is edited.
    pub fn listed_links(&self) -> Vec<(String, Option<String>)> {
        let mut out: Vec<(String, Option<String>)> = self.links().into_iter().map(|l| (l.target, l.label)).collect();
        let lines: Vec<&str> = self.body.lines().collect();
        if let Some((start, end)) = section(&lines, LINKS_HEADING) {
            for line in &lines[start + 1..end] {
                if let [link] = links::body_links(line).as_slice() {
                    out.push((link.target.clone(), link.label.clone()));
                }
            }
        }
        out
    }

    /// Adds a link to `title` as a line of the body's `## Links` section,
    /// `- [[Note]]` or `- blocked by:: [[Note]]`, so it's in the markdown
    /// as Obsidian keeps it. Returns false if the body already has that
    /// link with that label. The same link in the old frontmatter list
    /// moves into the body.
    pub fn add_link(&mut self, title: &str, label: Option<&str>) -> bool {
        let label = label.map(str::trim).filter(|l| !l.is_empty());
        if self
            .body_links()
            .iter()
            .any(|l| l.target.eq_ignore_ascii_case(title) && l.label.as_deref() == label)
        {
            return false;
        }
        self.remove_frontmatter_link(title, label);
        self.add_to_list(LINKS_HEADING, &links::link_line(title, label));
        true
    }

    /// Removes links to `title`, every one or only the one with `label`:
    /// the lines of the `## Links` section that hold only that link, and
    /// entries in the old frontmatter list. Links in the rest of the text
    /// stay, since they're part of what it says. Returns how many went.
    pub fn remove_link(&mut self, title: &str, label: Option<&str>) -> usize {
        let mut removed = self.remove_frontmatter_link(title, label);
        let lines: Vec<&str> = self.body.lines().collect();
        let Some((start, end)) = section(&lines, LINKS_HEADING) else {
            return removed;
        };
        let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
        for (i, line) in lines.iter().enumerate() {
            if i > start && i < end {
                let found = links::body_links(line);
                if let [link] = found.as_slice()
                    && link.target.eq_ignore_ascii_case(title)
                    && label.is_none_or(|l| link.label.as_deref() == Some(l))
                {
                    removed += 1;
                    continue;
                }
            }
            kept.push(line);
        }
        if removed > 0 {
            // A Links section left with nothing in it goes too.
            let lines = kept;
            let (start, end) = section(&lines, LINKS_HEADING).unwrap_or((start, start + 1));
            let empty = lines[start + 1..end].iter().all(|l| l.trim().is_empty());
            let mut out: Vec<&str> = if empty {
                lines[..start].iter().chain(lines[end..].iter()).copied().collect()
            } else {
                lines
            };
            while out.last().is_some_and(|l| l.trim().is_empty()) {
                out.pop();
            }
            self.body = if out.is_empty() {
                String::new()
            } else {
                out.join("\n") + "\n"
            };
        }
        removed
    }

    /// The note's to-do list: the task lines under `## Todo`, in order.
    pub fn todos(&self) -> Vec<Todo> {
        self.todo_lines().into_iter().map(|(_, todo)| todo).collect()
    }

    /// The to-do items with the index of the body line each is on.
    fn todo_lines(&self) -> Vec<(usize, Todo)> {
        let lines: Vec<&str> = self.body.lines().collect();
        let Some((start, end)) = section(&lines, TODO_HEADING) else {
            return Vec::new();
        };
        lines[start + 1..end]
            .iter()
            .enumerate()
            .filter_map(|(i, line)| {
                let item = line.trim_start().strip_prefix(['-', '*', '+'])?.trim_start();
                let (done, text) = match item.strip_prefix("[ ]") {
                    Some(rest) => (false, rest),
                    None => (true, item.strip_prefix("[x]").or_else(|| item.strip_prefix("[X]"))?),
                };
                Some((
                    start + 1 + i,
                    Todo {
                        text: text.trim().to_string(),
                        done,
                    },
                ))
            })
            .collect()
    }

    /// Adds an item to the end of the to-do list, starting the list if the
    /// note has none.
    pub fn add_todo(&mut self, text: &str) {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.add_to_list(TODO_HEADING, &format!("- [ ] {text}"));
    }

    /// Ticks or unticks item `index` of the to-do list. False if there's no
    /// such item or it's already that way.
    pub fn set_todo(&mut self, index: usize, done: bool) -> bool {
        let Some((line, todo)) = self.todo_lines().into_iter().nth(index) else {
            return false;
        };
        if todo.done == done {
            return false;
        }
        let mut lines: Vec<String> = self.body.lines().map(str::to_string).collect();
        let (from, to) = if done { ("[ ]", "[x]") } else { ("[x]", "[ ]") };
        let current = &lines[line];
        let at = current
            .find(from)
            .or_else(|| (!done).then(|| current.find("[X]")).flatten())
            .unwrap_or(0);
        lines[line].replace_range(at..at + 3, to);
        self.body = lines.join("\n") + "\n";
        true
    }

    /// Takes item `index` off the to-do list, and the Todo heading with the
    /// last one. False if there's no such item.
    pub fn remove_todo(&mut self, index: usize) -> bool {
        let Some((line, _)) = self.todo_lines().into_iter().nth(index) else {
            return false;
        };
        let mut lines: Vec<&str> = self.body.lines().collect();
        lines.remove(line);
        if let Some((start, end)) = section(&lines, TODO_HEADING)
            && lines[start + 1..end].iter().all(|l| l.trim().is_empty())
        {
            lines.drain(start..end);
        }
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        self.body = if lines.is_empty() {
            String::new()
        } else {
            lines.join("\n") + "\n"
        };
        true
    }

    /// Moves every link in the old frontmatter list into the body's Links
    /// section. Returns how many moved.
    pub fn move_links_to_body(&mut self) -> usize {
        let old = self.links();
        for link in &old {
            self.add_link(&link.target, link.label.as_deref());
        }
        self.frontmatter.remove(LINKS_FIELD);
        old.len()
    }

    fn remove_frontmatter_link(&mut self, title: &str, label: Option<&str>) -> usize {
        let Some(Value::Sequence(items)) = self.frontmatter.get(LINKS_FIELD).cloned() else {
            if self.links().iter().any(|l| l.target.eq_ignore_ascii_case(title)) {
                self.frontmatter.remove(LINKS_FIELD);
                return 1;
            }
            return 0;
        };
        let before = items.len();
        let kept: Vec<Value> = items
            .into_iter()
            .filter(|item| {
                let Some(link) = read_link(item) else { return true };
                !(link.target.eq_ignore_ascii_case(title) && label.is_none_or(|l| link.label.as_deref() == Some(l)))
            })
            .collect();
        let removed = before - kept.len();
        if kept.is_empty() {
            self.frontmatter.remove(LINKS_FIELD);
        } else if removed > 0 {
            self.set(LINKS_FIELD, Value::Sequence(kept));
        }
        removed
    }

    /// Adds `line` to the list under `## heading`, right after its last
    /// line, adding the heading at the end if the note doesn't have it.
    pub fn add_to_list(&mut self, heading: &str, line: &str) {
        let lines: Vec<&str> = self.body.lines().collect();
        match section(&lines, heading) {
            Some((start, end)) => {
                let mut at = end;
                while at > start + 1 && lines[at - 1].trim().is_empty() {
                    at -= 1;
                }
                let mut out: Vec<&str> = lines[..at].to_vec();
                if at == start + 1 {
                    out.push("");
                }
                out.push(line);
                if end < lines.len() {
                    out.push("");
                }
                out.extend(&lines[end..]);
                self.body = out.join("\n") + "\n";
            }
            None => {
                let mut body = self.body.trim_end().to_string();
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                body.push_str(&format!("## {heading}\n\n{line}\n"));
                self.body = body;
            }
        }
    }

    /// The note this one sits under in the tree, if any.
    pub fn parent(&self) -> Option<String> {
        self.get_str(PARENT_FIELD).and_then(links::frontmatter_link_target)
    }

    pub fn set_parent(&mut self, title: &str) {
        self.set(PARENT_FIELD, Value::from(format!("[[{title}]]")));
    }

    /// Moves the note to the top of the tree. Returns false if it was there.
    pub fn clear_parent(&mut self) -> bool {
        self.frontmatter.remove(PARENT_FIELD).is_some()
    }

    /// Fields other than the ones kb manages, such as `repo` or `due`.
    pub fn meta(&self) -> Mapping {
        self.frontmatter
            .iter()
            .filter(|(k, _)| k.as_str().is_none_or(|k| !RESERVED_FIELDS.contains(&k)))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    pub fn body_links(&self) -> Vec<BodyLink> {
        links::body_links(&self.body)
    }

    /// Appends text under a `## heading`, adding the heading at the end if
    /// the note doesn't have it.
    pub fn append_to_section(&mut self, heading: &str, text: &str) {
        let marker = format!("## {heading}");
        let text = text.trim_end();
        let lines: Vec<&str> = self.body.lines().collect();
        if let Some(start) = lines.iter().position(|l| l.trim() == marker) {
            let end = lines[start + 1..]
                .iter()
                .position(|l| l.starts_with("# ") || l.starts_with("## "))
                .map(|p| start + 1 + p)
                .unwrap_or(lines.len());
            let mut insert_at = end;
            while insert_at > start + 1 && lines[insert_at - 1].trim().is_empty() {
                insert_at -= 1;
            }
            let mut out: Vec<String> = lines[..insert_at].iter().map(|s| s.to_string()).collect();
            out.push(String::new());
            out.push(text.to_string());
            if end < lines.len() {
                out.push(String::new());
            }
            out.extend(lines[end..].iter().map(|s| s.to_string()));
            self.body = out.join("\n") + "\n";
        } else {
            let mut body = self.body.trim_end().to_string();
            if !body.is_empty() {
                body.push_str("\n\n");
            }
            body.push_str(&format!("{marker}\n\n{text}\n"));
            self.body = body;
        }
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Sequence(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                Value::Bool(b) => Some(b.to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// What lists and search results show of a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteSummary {
    pub id: String,
    pub title: String,
    pub path: String,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub status: Status,
    pub tags: Vec<String>,
    pub created: Option<String>,
}

/// A `#` heading line's level and text.
fn heading_level(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    let text = trimmed.get(hashes..)?.strip_prefix(' ')?;
    (1..=6).contains(&hashes).then_some((hashes, text))
}

/// A heading's words with markup and case set aside, so `## Data **run**`
/// and the drawn text "Data run" name the same section.
pub fn heading_key(heading: &str) -> String {
    heading
        .trim()
        .trim_start_matches('#')
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = "---\nid: 01JF8Q3T7M2Z9W4K6R5N1BXC2D\ntitle: Sync engine design\ntype: project\nstatus: active\ntags: [architecture, sync]\ncreated: 2026-12-14\nparent: \"[[Knowledge base app]]\"\nlinks:\n  - \"[[Git primer]]\"\n  - { to: \"[[Conflict resolution spike]]\", label: blocked by }\nreviewer: jeff\n---\n\n# Sync engine design\n\nSee [[Git primer]].\n";

    #[test]
    fn reads_the_fields_of_the_design_example() {
        let note = Note::parse(EXAMPLE).unwrap();
        assert_eq!(note.id(), Some("01JF8Q3T7M2Z9W4K6R5N1BXC2D"));
        assert_eq!(note.title_or("x"), "Sync engine design");
        assert_eq!(note.kind(), Some("project"));
        assert_eq!(note.status().unwrap(), Some(Status::Active));
        assert_eq!(note.tags(), ["architecture", "sync"]);
        assert_eq!(note.created().as_deref(), Some("2026-12-14"));
        assert_eq!(note.parent().as_deref(), Some("Knowledge base app"));
        assert_eq!(
            note.links(),
            [
                FrontmatterLink {
                    target: "Git primer".into(),
                    label: None
                },
                FrontmatterLink {
                    target: "Conflict resolution spike".into(),
                    label: Some("blocked by".into())
                },
            ]
        );
        assert_eq!(note.meta().len(), 1);
        assert_eq!(note.body_links()[0].target, "Git primer");
    }

    #[test]
    fn keeps_unknown_fields_and_the_body_when_written_back() {
        let mut note = Note::parse(EXAMPLE).unwrap();
        note.set_status(Status::Done);
        let again = Note::parse(&note.to_markdown()).unwrap();
        assert_eq!(again.get_str("reviewer"), Some("jeff"));
        assert_eq!(again.status().unwrap(), Some(Status::Done));
        assert_eq!(again.body(), note.body());
        let keys: Vec<_> = again.frontmatter().keys().filter_map(Value::as_str).collect();
        assert_eq!(keys[..4], ["id", "title", "type", "status"]);
    }

    #[test]
    fn a_file_without_frontmatter_is_all_body() {
        let note = Note::parse("# Just a heading\n\ntext").unwrap();
        assert_eq!(note.id(), None);
        assert_eq!(note.title_or("file"), "Just a heading");
        assert_eq!(note.status().unwrap(), None);
    }

    #[test]
    fn falls_back_to_the_file_name_for_a_title() {
        assert_eq!(Note::parse("no heading").unwrap().title_or("notes"), "notes");
    }

    #[test]
    fn rejects_frontmatter_without_a_closing_line() {
        assert!(matches!(Note::parse("---\nid: x\n"), Err(ParseError::Unclosed)));
    }

    #[test]
    fn rejects_frontmatter_that_is_not_a_mapping() {
        assert!(matches!(Note::parse("---\n- a\n---\n"), Err(ParseError::NotAMapping)));
    }

    #[test]
    fn reports_a_status_outside_the_list() {
        let note = Note::parse("---\nstatus: someday\n---\n").unwrap();
        assert!(note.status().is_err());
    }

    #[test]
    fn adds_and_removes_tags_without_duplicates() {
        let mut note = Note::parse(EXAMPLE).unwrap();
        assert_eq!(note.add_tags(["sync", "#bug"]), ["bug"]);
        assert_eq!(note.tags(), ["architecture", "sync", "bug"]);
        assert_eq!(note.remove_tags(["sync", "nope"]), ["sync"]);
        assert_eq!(note.tags(), ["architecture", "bug"]);
    }

    #[test]
    fn adds_and_removes_links_with_labels() {
        let mut note = Note::new("1", "A", Status::Todo, "2026-12-14");
        note.set_body("# A\n\nSee [[C]] for more.\n");
        assert!(note.add_link("B", None));
        assert!(!note.add_link("B", None));
        assert!(note.add_link("B", Some("blocked by")));
        assert!(note.add_link("C", Some("inspired")));
        assert_eq!(
            note.body(),
            "# A\n\nSee [[C]] for more.\n\n## Links\n\n- [[B]]\n- blocked by:: [[B]]\n- inspired:: [[C]]\n"
        );
        assert!(note.links().is_empty());
        assert_eq!(note.remove_link("B", Some("blocked by")), 1);
        assert_eq!(note.remove_link("B", None), 1);
        assert_eq!(note.remove_link("C", None), 1);
        // The link in the text stays; the emptied section goes.
        assert_eq!(note.body(), "# A\n\nSee [[C]] for more.\n");
    }

    #[test]
    fn compacts_sections_by_heading_in_the_frontmatter() {
        let mut note =
            Note::parse("---\ntitle: A\n---\n# A\n\n## Data **run**\n\nrows\n\n```\n# not a heading\n```\n").unwrap();
        assert_eq!(note.headings(), ["A", "Data **run**"]);
        assert_eq!(
            note.set_compacted("data RUN", true),
            Some(("Data **run**".into(), true))
        );
        assert_eq!(note.compacted(), ["Data **run**"]);
        assert!(note.to_markdown().contains("compacted:\n- Data **run**\n"));
        assert_eq!(
            note.set_compacted("Data run", true),
            Some(("Data **run**".into(), false))
        );
        assert_eq!(note.set_compacted("not a heading", true), None);
        assert_eq!(
            note.set_compacted("## Data run", false),
            Some(("Data **run**".into(), true))
        );
        assert!(!note.to_markdown().contains("compacted"));
    }

    #[test]
    fn a_compacted_section_leaves_one_line_in_its_place() {
        let mut note = Note::parse("---\ntitle: A\n---\n## Run\n\na\n\n### Detail\n\nb\n\n## Next\n\nc\n").unwrap();
        note.set_compacted("Run", true);
        let body = note.compact_body(|heading, lines| format!("({heading}: {lines} lines)"));
        assert_eq!(body, "## Run\n\n(Run: 3 lines)\n\n## Next\n\nc\n");
    }

    #[test]
    fn keeps_a_todo_list_under_its_own_heading() {
        let mut note = Note::new("1", "A", Status::Todo, "2026-12-14");
        note.set_body("# A\n\nSome text.\n\n- [ ] not a todo, it's in the text\n");
        assert!(note.todos().is_empty());
        note.add_todo("Write the  intro");
        note.add_todo("Ask Dana");
        assert_eq!(
            note.body(),
            "# A\n\nSome text.\n\n- [ ] not a todo, it's in the text\n\n## Todo\n\n- [ ] Write the intro\n- [ ] Ask Dana\n"
        );
        assert!(note.set_todo(1, true));
        assert!(!note.set_todo(1, true));
        assert!(!note.set_todo(5, true));
        assert_eq!(
            note.todos(),
            [
                Todo {
                    text: "Write the intro".into(),
                    done: false
                },
                Todo {
                    text: "Ask Dana".into(),
                    done: true
                }
            ]
        );
        assert!(note.remove_todo(0));
        assert!(note.remove_todo(0));
        assert_eq!(note.body(), "# A\n\nSome text.\n\n- [ ] not a todo, it's in the text\n");
    }

    #[test]
    fn moves_old_frontmatter_links_into_the_body() {
        let mut note = Note::parse(EXAMPLE).unwrap();
        assert_eq!(note.move_links_to_body(), 2);
        assert!(note.frontmatter().get("links").is_none());
        // Git primer is linked in the text already, so only the other moves.
        assert!(
            note.body()
                .ends_with("See [[Git primer]].\n\n## Links\n\n- blocked by:: [[Conflict resolution spike]]\n")
        );
    }

    #[test]
    fn sets_and_clears_the_parent() {
        let mut note = Note::new("1", "A", Status::Todo, "2026-12-14");
        note.set_parent("Home");
        assert_eq!(note.parent().as_deref(), Some("Home"));
        assert!(note.clear_parent());
        assert!(!note.clear_parent());
    }

    #[test]
    fn entries_that_are_not_wikilinks_are_still_read_as_titles() {
        let note = Note::parse("---\nlinks: [Plain title, 3]\n---\n").unwrap();
        assert_eq!(note.links()[0].target, "Plain title");
    }

    #[test]
    fn appends_under_an_existing_section_or_a_new_one() {
        let mut note = Note::parse("# T\n\n## Log\n\nfirst\n\n## Other\n\nx\n").unwrap();
        note.append_to_section("Log", "second");
        assert_eq!(note.body(), "# T\n\n## Log\n\nfirst\n\nsecond\n\n## Other\n\nx\n");
        note.append_to_section("New", "hello");
        assert!(note.body().ends_with("## New\n\nhello\n"));
    }
}
