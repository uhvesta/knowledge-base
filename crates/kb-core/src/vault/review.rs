//! Reading a note's attached code as a diff, and comments on its lines.

use std::fs;

use super::{Vault, attachments_dir};
use crate::attachments::code::{self, AttachmentDiff, Fetch, PullRequest, Source};
use crate::attachments::{Attachment, Kind};
use crate::comments::{CodeAnchor, CommentEvent, CommentEventKind, Thread};
use crate::error::Error;
use crate::events::EventKind;
use crate::history::unified_diff;
use crate::vault::StoredNote;

impl Vault {
    /// One of a note's attachments read as a diff: a `.diff` or `.patch`
    /// file as it is; a text file's change since `rev`, or by default what
    /// its newest version changed; or a GitHub pull request's diff, read
    /// from the vault's cache or, when it isn't there or `refresh` asks,
    /// with `fetch` (and then kept in the cache).
    pub fn attachment_diff(
        &self,
        query: &str,
        name: &str,
        rev: Option<&str>,
        fetch: Option<&dyn Fetch>,
        refresh: bool,
    ) -> Result<AttachmentDiff, Error> {
        let stored = self.resolve(query)?;
        let file = self.find_attachment(&stored, name)?;
        let relative = format!("{}/{}", attachments_dir(&stored.summary.id), file.name);
        let read = |relative: &str| {
            let path = self.root.join(relative);
            fs::read(&path)
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .map_err(|source| Error::Io { path, source })
        };
        match file.kind {
            Kind::Diff => Ok(AttachmentDiff {
                name: file.name.clone(),
                source: Source::Patch,
                text: read(&relative)?,
                title: file.name.clone(),
                detail: "attached diff".into(),
                url: None,
            }),
            Kind::Text => {
                let (old, detail) = match rev {
                    Some(rev) => (
                        self.history.file_at(rev, &relative)?.unwrap_or_default(),
                        format!("compared with {rev}"),
                    ),
                    None => match self.history.log(Some(&relative), 2)?.get(1) {
                        Some(before) => (
                            self.history.file_at(&before.id, &relative)?.unwrap_or_default(),
                            format!("compared with {}", before.short_id),
                        ),
                        None => (String::new(), "its first version".into()),
                    },
                };
                let new = read(&relative)?;
                Ok(AttachmentDiff {
                    name: file.name.clone(),
                    source: Source::Versions,
                    text: unified_diff(&old, &new, &format!("a/{}", file.name), &format!("b/{}", file.name)),
                    title: file.name.clone(),
                    detail,
                    url: None,
                })
            }
            Kind::Link => {
                let url = file.url.clone().unwrap_or_default();
                let pr = PullRequest::of(&url).ok_or_else(|| {
                    Error::Invalid(format!(
                        "{} isn't a GitHub pull request, so it has no diff to show.",
                        file.label()
                    ))
                })?;
                let cache = self.root.join(pr.cache_file());
                let cached = fs::read(&cache).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
                let text = match (cached, fetch) {
                    (Some(text), _) if !refresh => text,
                    (cached, Some(fetch)) => match pr.fetch(fetch, code::github_token().as_deref()) {
                        Ok(text) => {
                            if let Some(dir) = cache.parent() {
                                fs::create_dir_all(dir).map_err(|source| Error::Io {
                                    path: dir.to_path_buf(),
                                    source,
                                })?;
                            }
                            super::write_file(&cache, text.as_bytes())?;
                            text
                        }
                        // Offline, the copy kept last time still reads.
                        Err(_) if cached.is_some() && !refresh => cached.unwrap_or_default(),
                        Err(why) => return Err(Error::Invalid(why)),
                    },
                    (Some(text), None) => text,
                    (None, None) => {
                        return Err(Error::Invalid(format!(
                            "{} hasn't been fetched yet. Run `kb diff \"{}\" --attachment {}` to fetch it.",
                            pr.label(),
                            stored.summary.title,
                            file.name
                        )));
                    }
                };
                Ok(AttachmentDiff {
                    name: file.name.clone(),
                    source: Source::Pull,
                    text,
                    title: pr.label(),
                    detail: "Pull request on GitHub".into(),
                    url: Some(url),
                })
            }
            Kind::Image | Kind::File => Err(Error::Invalid(format!(
                "{} isn't text, so it has no diff to show.",
                file.name
            ))),
        }
    }

    /// The attachment `name` names: by its file name, or for a link by
    /// what it points at (`owner/repo #12`).
    fn find_attachment(&self, stored: &StoredNote, name: &str) -> Result<Attachment, Error> {
        let files = self.attachments_of(stored)?;
        let wanted = name.trim();
        files
            .iter()
            .find(|f| f.name == wanted)
            .or_else(|| files.iter().find(|f| f.name.eq_ignore_ascii_case(wanted)))
            .or_else(|| files.iter().find(|f| f.label().eq_ignore_ascii_case(wanted)))
            .or_else(|| files.iter().find(|f| f.url.as_deref() == Some(wanted)))
            .cloned()
            .ok_or_else(|| {
                let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
                Error::Invalid(if names.is_empty() {
                    format!("{} has no attachments.", stored.summary.title)
                } else {
                    format!(
                        "{} has no attachment {wanted}. Its attachments: {}.",
                        stored.summary.title,
                        names.join(", ")
                    )
                })
            })
    }

    /// The attachments of a note that read as a diff and show `path`.
    fn diffs_with(&self, stored: &StoredNote, path: &str) -> Result<Vec<(String, AttachmentDiff)>, Error> {
        let mut found = Vec::new();
        for file in self.attachments_of(stored)? {
            if !code::has_diff(&file) {
                continue;
            }
            let Ok(diff) = self.attachment_diff(&stored.summary.id, &file.name, None, None, false) else {
                continue;
            };
            if code::find_file(&code::parse_diff(&diff.text), path).is_ok() {
                found.push((file.name.clone(), diff));
            }
        }
        Ok(found)
    }

    /// Starts a thread on lines of code in one of a note's attached diffs:
    /// `anchor` names the file, the side and the lines, and the attachment
    /// when more than one shows that file. The lines' text is the quote.
    pub fn add_code_comment(&self, query: &str, anchor: CodeAnchor, body: &str) -> Result<Thread, Error> {
        if body.trim().is_empty() {
            return Err(Error::Invalid("a comment needs some text.".into()));
        }
        if anchor.start == 0 || anchor.end == 0 {
            return Err(Error::Invalid("lines are counted from 1.".into()));
        }
        let stored = self.resolve(query)?;
        let (name, diff) = match &anchor.attachment {
            Some(name) => {
                let file = self.find_attachment(&stored, name)?;
                (
                    file.name.clone(),
                    self.attachment_diff(query, &file.name, None, None, false)?,
                )
            }
            None => {
                let mut found = self.diffs_with(&stored, &anchor.path)?;
                match found.len() {
                    1 => found.remove(0),
                    0 => {
                        return Err(Error::Invalid(format!(
                            "none of {}'s attachments has a diff of {}. Name the attachment with --attachment.",
                            stored.summary.title, anchor.path
                        )));
                    }
                    _ => {
                        return Err(Error::Invalid(format!(
                            "more than one of {}'s attachments has a diff of {}: {}. Name one with --attachment.",
                            stored.summary.title,
                            anchor.path,
                            found.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ")
                        )));
                    }
                }
            }
        };
        let files = code::parse_diff(&diff.text);
        let file = code::find_file(&files, &anchor.path).map_err(Error::Invalid)?;
        let (start, end) = (anchor.start.min(anchor.end), anchor.start.max(anchor.end));
        let quote = file.lines(anchor.side, start, end).ok_or_else(|| {
            Error::Invalid(format!(
                "the diff of {} doesn't show line{} {} on the {} side.",
                file.path,
                if start == end { "" } else { "s" },
                if start == end {
                    start.to_string()
                } else {
                    format!("{start}-{end}")
                },
                anchor.side.word()
            ))
        })?;
        let anchor = CodeAnchor {
            attachment: Some(name),
            path: file.path.clone(),
            side: anchor.side,
            start,
            end,
        };
        let _lock = self.lock()?;
        self.check_open(&stored)?;
        let id = crate::clock::new_id();
        let event = CommentEvent {
            at: crate::clock::now(),
            actor: self.actor.clone(),
            kind: CommentEventKind::Created {
                quote,
                prefix: String::new(),
                suffix: String::new(),
                comment: crate::clock::new_id(),
                body: body.trim().to_string(),
                code: Some(anchor.clone()),
            },
        };
        let note_event = self.event(&stored, EventKind::CommentAdded { thread: id.clone() });
        self.comment(
            &stored.summary.id,
            &id,
            &[event],
            note_event,
            &format!("comment: {} on {}", stored.summary.title, anchor.label()),
        )?;
        Ok(self.thread(&id)?.0)
    }
}
