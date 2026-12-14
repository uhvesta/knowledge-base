//! Files attached to a note, such as a diff, a screenshot or a log. They
//! live beside the vault's other data, in `.kb/attachments/<note id>/`, so
//! git versions them with the note. The note's body shows one with
//! `![[name]]` (a preview in the note) or `[[name]]` (a chip that links to
//! it); a file attached with neither is still listed with the note.

use serde::{Deserialize, Serialize};

/// Where attachments live, relative to the vault root.
pub const ATTACHMENTS_DIR: &str = ".kb/attachments";

/// The largest file a note takes, so the vault's history stays small
/// enough to clone.
pub const MAX_SIZE: u64 = 25 * 1024 * 1024;

/// Text under this size comes with the attachment, so a diff or a log can
/// show without a second read.
pub const PREVIEW_LIMIT: u64 = 256 * 1024;

/// What sort of file an attachment is, from its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Diff,
    Image,
    Text,
    File,
}

impl Kind {
    pub fn of(name: &str) -> Kind {
        match extension(name).as_deref() {
            Some("diff" | "patch") => Kind::Diff,
            Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp") => Kind::Image,
            Some(
                "txt" | "log" | "md" | "json" | "jsonl" | "yaml" | "yml" | "toml" | "csv" | "tsv" | "xml" | "html"
                | "css" | "js" | "ts" | "tsx" | "rs" | "py" | "go" | "rb" | "sh" | "sql" | "swift" | "kt" | "java"
                | "c" | "h" | "cpp" | "out" | "ini" | "env",
            ) => Kind::Text,
            _ => Kind::File,
        }
    }

    /// Whether the app can show the file's text.
    pub fn is_text(self) -> bool {
        matches!(self, Kind::Diff | Kind::Text)
    }
}

/// How the note's body shows an attachment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    /// `![[name]]`: the file's preview sits in the note.
    Embedded,
    /// `[[name]]`: a chip in the note links to the file.
    Linked,
    /// Only listed with the note.
    Listed,
}

/// How `kb attach` should mention the file in the note's body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// Add `![[name]]` to the end of the body.
    #[default]
    Embed,
    /// Add `[[name]]` to the end of the body.
    Link,
    /// Leave the body as it is.
    None,
}

/// One attached file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub name: String,
    /// Bytes.
    pub size: u64,
    pub kind: Kind,
    pub placement: Placement,
    /// The vault-relative path of the file.
    pub path: String,
    /// An image's size in pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// A diff's added and removed lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<usize>,
    /// The text of a diff or a text file under [`PREVIEW_LIMIT`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl Attachment {
    /// The short type label the app shows on the file's badge: DIFF, PNG,
    /// LOG, FILE.
    pub fn badge(&self) -> String {
        badge(&self.name)
    }
}

/// The short type label for a file name.
pub fn badge(name: &str) -> String {
    match extension(name) {
        Some(ext) if ext == "patch" => "DIFF".into(),
        Some(ext) if ext == "jpeg" => "JPG".into(),
        Some(ext) if !ext.is_empty() && ext.len() <= 4 => ext.to_ascii_uppercase(),
        _ => "FILE".into(),
    }
}

fn extension(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty()).then(|| ext.to_ascii_lowercase())
}

/// Whether a link's target reads as a file name, such as `trace.log`,
/// rather than a note: it ends in a short extension other than `.md`.
pub fn is_file_name(target: &str) -> bool {
    match extension(target) {
        Some(ext) => {
            ext != "md"
                && (1..=5).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
                && ext.chars().any(|c| c.is_ascii_alphabetic())
        }
        None => false,
    }
}

/// Checks a name for an attachment: a plain file name, with no folders.
pub fn check_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("an attachment needs a file name.".into());
    }
    if name.contains(['/', '\\']) || name.starts_with('.') || name.chars().any(char::is_control) {
        return Err(format!(
            "`{name}` can't be an attachment's name. Use a plain file name, like screenshot.png."
        ));
    }
    if name.contains("[[") || name.contains("]]") || name.contains('|') || name.contains('#') {
        return Err(format!(
            "`{name}` can't be an attachment's name, since a note links to it as [[{name}]]."
        ));
    }
    if name.len() > 128 {
        return Err("an attachment's name can be 128 bytes at most.".into());
    }
    Ok(name)
}

/// How the body shows a file: embedded, linked or neither.
pub fn placement(body: &str, name: &str) -> Placement {
    let refs = references(body, name);
    if refs.iter().any(|r| r.embedded) {
        Placement::Embedded
    } else if refs.is_empty() {
        Placement::Listed
    } else {
        Placement::Linked
    }
}

/// Where the body first mentions the file, as `[[name]]`, `![[name]]` or
/// either with a `|caption`.
pub fn first_mention(body: &str, name: &str) -> Option<usize> {
    references(body, name).first().map(|r| r.range.start)
}

/// One `[[name]]` or `![[name|caption]]` in a body.
struct Reference {
    range: std::ops::Range<usize>,
    embedded: bool,
}

fn references(body: &str, name: &str) -> Vec<Reference> {
    let open = format!("[[{name}");
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = body[from..].find(&open).map(|i| i + from) {
        let after = at + open.len();
        from = after;
        let rest = &body[after..];
        let end = if rest.starts_with("]]") {
            Some(after + 2)
        } else if rest.starts_with('|') {
            rest.find("]]")
                .filter(|close| !rest[..*close].contains('\n'))
                .map(|close| after + close + 2)
        } else {
            None
        };
        let Some(end) = end else { continue };
        let embedded = at > 0 && body.as_bytes()[at - 1] == b'!';
        let start = if embedded { at - 1 } else { at };
        out.push(Reference {
            range: start..end,
            embedded,
        });
        from = end;
    }
    out
}

/// The body with a reference to the file added at its end, unless it
/// already has one.
pub fn with_reference(body: &str, name: &str, place: Place) -> String {
    let reference = match place {
        Place::Embed => format!("![[{name}]]"),
        Place::Link => format!("[[{name}]]"),
        Place::None => return body.to_string(),
    };
    if placement(body, name) != Placement::Listed {
        return body.to_string();
    }
    let mut out = body.trim_end().to_string();
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(&reference);
    out.push('\n');
    out
}

/// The body without any reference to the file. A line that held only the
/// reference goes too.
pub fn without_reference(body: &str, name: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    // A reference on a line of its own leaves the blank lines around it;
    // one of them goes with it.
    let mut skip_blank = false;
    for line in body.lines() {
        let refs = references(line, name);
        if refs.is_empty() {
            if !(skip_blank && line.trim().is_empty()) {
                lines.push(line.to_string());
            }
            skip_blank = false;
            continue;
        }
        let mut rest = line.to_string();
        for r in refs.iter().rev() {
            rest.replace_range(r.range.clone(), "");
        }
        if rest.trim().is_empty() {
            skip_blank = lines.last().is_none_or(|l| l.trim().is_empty());
        } else {
            lines.push(rest.trim_end().to_string());
        }
    }
    // Drop a blank line the reference leaves at the end.
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Lines a unified diff adds and removes, not counting its headers.
pub fn diff_stat(text: &str) -> (usize, usize) {
    let mut added = 0;
    let mut removed = 0;
    for line in text.lines() {
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if line.starts_with('+') {
            added += 1;
        } else if line.starts_with('-') {
            removed += 1;
        }
    }
    (added, removed)
}

/// Describes a file from its name, size and, when it is small enough to
/// read, its bytes.
pub fn describe(name: &str, path: String, size: u64, bytes: Option<&[u8]>, body: &str) -> Attachment {
    let kind = Kind::of(name);
    let mut attachment = Attachment {
        name: name.to_string(),
        size,
        kind,
        placement: placement(body, name),
        path,
        width: None,
        height: None,
        added: None,
        removed: None,
        text: None,
    };
    let Some(bytes) = bytes else {
        return attachment;
    };
    match kind {
        Kind::Image => {
            if let Ok(size) = imagesize::blob_size(bytes) {
                attachment.width = u32::try_from(size.width).ok();
                attachment.height = u32::try_from(size.height).ok();
            }
        }
        Kind::Diff | Kind::Text if size <= PREVIEW_LIMIT => {
            let text = String::from_utf8_lossy(bytes).into_owned();
            if kind == Kind::Diff {
                let (added, removed) = diff_stat(&text);
                attachment.added = Some(added);
                attachment.removed = Some(removed);
            }
            attachment.text = Some(text);
        }
        _ => {}
    }
    attachment
}

/// A size for people: 880 B, 2 KB, 412 KB, 3.4 MB.
pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{} KB", (b / KB).round().max(1.0))
    } else {
        let mb = b / KB / KB;
        if mb < 10.0 {
            format!("{mb:.1} MB")
        } else {
            format!("{} MB", mb.round())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_and_badges_come_from_the_name() {
        assert_eq!(Kind::of("frontmatter-merge.diff"), Kind::Diff);
        assert_eq!(Kind::of("conflict-banner.PNG"), Kind::Image);
        assert_eq!(Kind::of("sync-trace.log"), Kind::Text);
        assert_eq!(Kind::of("archive.zip"), Kind::File);
        assert_eq!(badge("fix.patch"), "DIFF");
        assert_eq!(badge("shot.png"), "PNG");
        assert_eq!(badge("README"), "FILE");
    }

    #[test]
    fn names_are_plain_file_names() {
        assert!(check_name("trace.log").is_ok());
        assert!(check_name("../etc/passwd").is_err());
        assert!(check_name(".hidden").is_err());
        assert!(check_name("a]]b").is_err());
        assert!(check_name("").is_err());
    }

    #[test]
    fn references_are_added_once_and_removed_cleanly() {
        let body = "Some text.\n";
        let with = with_reference(body, "a.diff", Place::Embed);
        assert_eq!(with, "Some text.\n\n![[a.diff]]\n");
        assert_eq!(with_reference(&with, "a.diff", Place::Link), with);
        assert_eq!(placement(&with, "a.diff"), Placement::Embedded);
        assert_eq!(without_reference(&with, "a.diff"), "Some text.\n");
        let inline = "See [[log.txt]] for more.\n";
        assert_eq!(placement(inline, "log.txt"), Placement::Linked);
        assert_eq!(without_reference(inline, "log.txt"), "See  for more.\n");
    }

    #[test]
    fn a_diff_counts_its_lines() {
        let diff = "--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n a\n-b\n+c\n+d\n";
        assert_eq!(diff_stat(diff), (2, 1));
    }

    #[test]
    fn sizes_read_like_the_finder() {
        assert_eq!(human_size(880), "880 B");
        assert_eq!(human_size(2048), "2 KB");
        assert_eq!(human_size(412 * 1024), "412 KB");
        assert_eq!(human_size(3_565_158), "3.4 MB");
    }

    #[test]
    fn a_caption_still_counts_as_a_reference() {
        let body = "Intro.\n\n![[shot.png|The banner]]\n\nSee [[trace.log]] and [[trace.logs]].\n";
        assert_eq!(placement(body, "shot.png"), Placement::Embedded);
        assert_eq!(placement(body, "trace.log"), Placement::Linked);
        assert_eq!(placement(body, "other.txt"), Placement::Listed);
        assert!(first_mention(body, "shot.png") < first_mention(body, "trace.log"));
        assert_eq!(
            without_reference(body, "shot.png"),
            "Intro.\n\nSee [[trace.log]] and [[trace.logs]].\n"
        );
    }
}
