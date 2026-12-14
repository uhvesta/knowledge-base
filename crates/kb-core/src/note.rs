//! A note: a markdown file with YAML frontmatter.

use serde::{Deserialize, Serialize};
use serde_yaml_ng::{Mapping, Value};

use crate::links::{self, BodyLink};
use crate::status::Status;

/// The frontmatter field that places a note under another in the tree.
pub const PARENT_FIELD: &str = "parent";

/// The frontmatter field that lists a note's edges to other notes.
pub const LINKS_FIELD: &str = "links";

/// Fields kb manages itself. Everything else is free metadata.
pub const RESERVED_FIELDS: [&str; 8] = [
    "id",
    "title",
    "type",
    "status",
    "tags",
    "created",
    PARENT_FIELD,
    LINKS_FIELD,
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

    /// The edges written in the frontmatter `links:` list. Each entry is
    /// either `"[[Note]]"` or `{ to: "[[Note]]", label: blocked by }`.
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

    /// Adds an edge to the `links:` list. Returns false if the same edge,
    /// with the same label, is already there.
    pub fn add_link(&mut self, title: &str, label: Option<&str>) -> bool {
        let label = label.map(str::trim).filter(|l| !l.is_empty());
        if self
            .links()
            .iter()
            .any(|l| l.target == title && l.label.as_deref() == label)
        {
            return false;
        }
        let mut items = match self.frontmatter.get(LINKS_FIELD) {
            Some(Value::Sequence(items)) => items.clone(),
            Some(Value::String(s)) => vec![Value::from(s.clone())],
            _ => Vec::new(),
        };
        let target = Value::from(format!("[[{title}]]"));
        items.push(match label {
            None => target,
            Some(label) => {
                let mut map = Mapping::new();
                map.insert(Value::from("to"), target);
                map.insert(Value::from("label"), Value::from(label));
                Value::Mapping(map)
            }
        });
        self.set(LINKS_FIELD, Value::Sequence(items));
        true
    }

    /// Removes edges to `title` from the `links:` list, every one of them,
    /// or only the one with `label`. Returns how many went.
    pub fn remove_link(&mut self, title: &str, label: Option<&str>) -> usize {
        let Some(Value::Sequence(items)) = self.frontmatter.get(LINKS_FIELD).cloned() else {
            if self.links().iter().any(|l| l.target == title) {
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
                !(link.target == title && label.is_none_or(|l| link.label.as_deref() == Some(l)))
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
        let mut note = Note::new("1", "A", Status::Inbox, "2026-12-14");
        assert!(note.add_link("B", None));
        assert!(!note.add_link("B", None));
        assert!(note.add_link("B", Some("blocked by")));
        assert!(note.add_link("C", Some("inspired")));
        assert_eq!(note.links().len(), 3);
        assert_eq!(note.remove_link("B", Some("blocked by")), 1);
        assert_eq!(note.remove_link("B", None), 1);
        assert_eq!(note.remove_link("C", None), 1);
        assert!(note.frontmatter().get("links").is_none());
    }

    #[test]
    fn sets_and_clears_the_parent() {
        let mut note = Note::new("1", "A", Status::Inbox, "2026-12-14");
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
