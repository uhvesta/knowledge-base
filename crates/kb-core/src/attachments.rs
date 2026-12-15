//! Files attached to a note, such as a diff, a screenshot or a log. They
//! live beside the vault's other data, in `.kb/attachments/<note id>/`, so
//! git versions them with the note. The note's body shows one with
//! `![[name]]` (a preview in the note) or `[[name]]` (a chip that links to
//! it); a file attached with neither is still listed with the note.
//!
//! A web link, such as a pull request, attaches the same way, as a small
//! `.url` file (an Internet Shortcut) that holds the address, so history
//! versions it and undoes its removal like any other file.

use serde::{Deserialize, Serialize};

pub mod code;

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
    /// A web link, kept as a `.url` file.
    Link,
}

impl Kind {
    pub fn of(name: &str) -> Kind {
        match extension(name).as_deref() {
            Some("diff" | "patch") => Kind::Diff,
            Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp") => Kind::Image,
            Some("url") => Kind::Link,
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
    /// A link's address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl Attachment {
    /// The short type label the app shows on the file's badge: DIFF, PNG,
    /// LOG, FILE, and PR or LINK for a link.
    pub fn badge(&self) -> String {
        match &self.url {
            Some(url) => LinkInfo::of(url).badge.to_string(),
            None => badge(&self.name),
        }
    }

    /// What to call it: a link by what it points at, such as
    /// `uhvesta/knowledge-base #12`, anything else by its name.
    pub fn label(&self) -> String {
        match &self.url {
            Some(url) => LinkInfo::of(url).label,
            None => self.name.clone(),
        }
    }
}

/// The longest address a link takes.
pub const MAX_URL: usize = 2048;

/// How a link reads, worked out from its address alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkInfo {
    /// `uhvesta/knowledge-base #12`, or the host and path.
    pub label: String,
    /// `Pull request on GitHub`, or the host.
    pub detail: String,
    /// PR, ISSUE, MR or LINK.
    pub badge: &'static str,
    /// The file name it attaches under: `uhvesta-knowledge-base-pr-12.url`.
    pub name: String,
}

impl LinkInfo {
    pub fn of(url: &str) -> LinkInfo {
        let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
        let rest = rest.split(['?', '#']).next().unwrap_or(rest);
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = host.rsplit('@').next().unwrap_or(host).to_ascii_lowercase();
        let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        let number = |s: &str| (!s.is_empty() && s.chars().all(|c| c.is_ascii_digit())).then(|| s.to_string());
        if host == "github.com"
            && let [owner, repo, what, n, ..] = parts[..]
            && let Some(n) = number(n)
        {
            let (badge, detail, word) = match what {
                "pull" => ("PR", "Pull request on GitHub", "pr"),
                "issues" => ("ISSUE", "Issue on GitHub", "issue"),
                _ => ("", "", ""),
            };
            if !badge.is_empty() {
                return LinkInfo {
                    label: format!("{owner}/{repo} #{n}"),
                    detail: detail.into(),
                    badge,
                    name: format!("{}.url", slug(&format!("{owner}-{repo}-{word}-{n}"))),
                };
            }
        }
        if let Some(at) = parts.iter().position(|p| *p == "-")
            && parts.get(at + 1) == Some(&"merge_requests")
            && at > 0
            && let Some(n) = parts.get(at + 2).and_then(|n| number(n))
        {
            let project = parts[..at].join("/");
            return LinkInfo {
                label: format!("{project} !{n}"),
                detail: format!("Merge request on {host}"),
                badge: "MR",
                name: format!("{}.url", slug(&format!("{}-mr-{n}", parts[..at].join("-")))),
            };
        }
        let shown = if parts.is_empty() {
            host.clone()
        } else {
            format!("{host}/{}", parts.join("/"))
        };
        LinkInfo {
            label: shorten(&shown, 60),
            detail: host.clone(),
            badge: "LINK",
            name: format!("{}.url", slug(&shown)),
        }
    }
}

/// Lowercase letters, digits and single dashes, at most 60 bytes.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(60);
    let out = out.trim_matches('-').to_string();
    if out.is_empty() { "link".into() } else { out }
}

fn shorten(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    let cut: String = text.chars().take(most - 1).collect();
    format!("{cut}…")
}

/// Checks a link's address: http or https, with a host and no spaces.
pub fn check_url(url: &str) -> Result<&str, String> {
    let url = url.trim();
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| format!("`{url}` isn't a web link. A link starts with https:// or http://."))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty() {
        return Err(format!("`{url}` has no host."));
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("`{url}` has a space in it; a link can't."));
    }
    if url.len() > MAX_URL {
        return Err(format!("a link can be {MAX_URL} bytes at most."));
    }
    Ok(url)
}

/// Whether some text reads as a web link rather than a file.
pub fn is_url(text: &str) -> bool {
    let text = text.trim();
    text.starts_with("https://") || text.starts_with("http://")
}

/// The `.url` file that holds a link.
pub fn link_file(url: &str) -> Vec<u8> {
    format!("[InternetShortcut]\r\nURL={url}\r\n").into_bytes()
}

/// The address in a `.url` file.
pub fn read_link(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    text.lines()
        .find_map(|line| line.trim().strip_prefix("URL="))
        .map(|url| url.trim().to_string())
        .filter(|url| check_url(url).is_ok())
}

/// The short type label for a file name.
pub fn badge(name: &str) -> String {
    if Kind::of(name) == Kind::Link {
        // A link named for what it points at says so: ...-pr-12.url.
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        let mut words = stem.rsplit('-');
        let numbered = words
            .next()
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        return match words.next() {
            Some("pr") if numbered => "PR",
            Some("issue") if numbered => "ISSUE",
            Some("mr") if numbered => "MR",
            _ => "LINK",
        }
        .into();
    }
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
        url: None,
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
        Kind::Link => attachment.url = read_link(bytes),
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
    fn links_read_by_what_they_point_at() {
        let pr = LinkInfo::of("https://github.com/uhvesta/knowledge-base/pull/12/files?w=1");
        assert_eq!(pr.label, "uhvesta/knowledge-base #12");
        assert_eq!(pr.badge, "PR");
        assert_eq!(pr.detail, "Pull request on GitHub");
        assert_eq!(pr.name, "uhvesta-knowledge-base-pr-12.url");
        assert_eq!(badge(&pr.name), "PR");
        let issue = LinkInfo::of("https://www.github.com/rust-lang/rust/issues/4");
        assert_eq!((issue.label.as_str(), issue.badge), ("rust-lang/rust #4", "ISSUE"));
        let mr = LinkInfo::of("https://gitlab.com/group/sub/project/-/merge_requests/7");
        assert_eq!((mr.label.as_str(), mr.badge), ("group/sub/project !7", "MR"));
        assert_eq!(mr.name, "group-sub-project-mr-7.url");
        let page = LinkInfo::of("https://docs.rs/git2/latest/git2/");
        assert_eq!(page.label, "docs.rs/git2/latest/git2");
        assert_eq!(page.badge, "LINK");
        assert_eq!(page.detail, "docs.rs");
        assert_eq!(page.name, "docs-rs-git2-latest-git2.url");
        assert_eq!(badge(&page.name), "LINK");
        assert_eq!(LinkInfo::of("https://github.com/uhvesta").badge, "LINK");
        assert_eq!(Kind::of(&page.name), Kind::Link);
        assert!(check_name(&pr.name).is_ok());
        assert!(is_file_name(&pr.name));
    }

    #[test]
    fn a_link_file_holds_its_address() {
        let url = "https://github.com/uhvesta/knowledge-base/pull/12";
        let bytes = link_file(url);
        assert_eq!(read_link(&bytes).as_deref(), Some(url));
        let file = describe("pr.url", "x/pr.url".into(), bytes.len() as u64, Some(&bytes), "");
        assert_eq!(file.kind, Kind::Link);
        assert_eq!(file.url.as_deref(), Some(url));
        assert_eq!(file.badge(), "PR");
        assert_eq!(file.label(), "uhvesta/knowledge-base #12");
        assert!(check_url("ftp://x").is_err());
        assert!(check_url("https://").is_err());
        assert!(check_url("https://a b").is_err());
        assert_eq!(check_url("  https://x.dev/a  "), Ok("https://x.dev/a"));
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
