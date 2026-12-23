//! Comments on the lines of a review's files. They live in rb's state with
//! the review, so the editors, rb web and agents over MCP all see the same
//! ones, and resolving one in any of them folds it away in the rest.

use serde_json::{Value, json};

use crate::Error;
use crate::review;
use crate::store::{Comment, Meta, Reply, Review, Side, State, Verdict};

/// Seconds since 1970.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

/// Who a comment from the command line is by: the name git would put
/// on a commit in the review, or the account's name.
pub fn default_author(review: &Review) -> String {
    std::env::var("GIT_AUTHOR_NAME")
        .ok()
        .filter(|n| !n.trim().is_empty())
        .or_else(|| crate::git::run(&review.path, &["config", "user.name"]).ok())
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .or_else(|| std::env::var("USER").ok())
        .or_else(|| std::env::var("USERNAME").ok())
        .unwrap_or_else(|| "you".into())
}

/// What a comment is being made on.
pub struct New {
    pub path: String,
    /// The line, or the last of several.
    pub line: u32,
    /// The first line, for a comment on several lines.
    pub from: Option<u32>,
    pub side: Side,
    pub author: String,
    pub body: String,
    /// An agent's comment on its own change, for the reviewer to accept or
    /// dismiss.
    pub suggested: bool,
    /// The agent session making it, when it said.
    pub meta: Option<Meta>,
    /// A hunk note from `rb annotate`.
    pub note: bool,
}

/// Adds a comment on a line and returns its id.
pub fn add(state: &mut State, i: usize, new: New) -> Result<u64, Error> {
    let body = new.body.trim().to_string();
    if body.is_empty() {
        return Err(Error::new("The comment is empty."));
    }
    if new.line == 0 || new.from == Some(0) {
        return Err(Error::new("Lines are counted from 1."));
    }
    let from = new.from.filter(|f| *f != new.line);
    if from.is_some_and(|f| f > new.line) {
        return Err(Error::new("The first line comes before the last, like 14-20."));
    }
    let review = &state.reviews[i];
    let path = review::relative(&review.path, &new.path)?;
    let lines = file_lines(review, &path, new.side)?;
    let Some(text) = lines.get(new.line as usize - 1) else {
        return Err(Error::new(format!(
            "{path} has {} lines, so there's no line {}.",
            lines.len(),
            new.line
        )));
    };
    let text = text.clone();
    let id = state.reviews[i].comments.iter().map(|c| c.id).max().unwrap_or(0) + 1;
    state.reviews[i].comments.push(Comment {
        id,
        path,
        line: new.line,
        from,
        side: new.side,
        text: Some(text),
        author: new.author,
        body,
        at: now(),
        resolved: false,
        replies: Vec::new(),
        suggested: new.suggested,
        verdict: None,
        acked: None,
        meta: new.meta,
        posted: None,
        note: new.note,
    });
    Ok(id)
}

/// Adds a reply to a comment, and opens it again if it was resolved.
pub fn reply(
    state: &mut State,
    i: usize,
    id: u64,
    author: String,
    body: String,
    meta: Option<Meta>,
) -> Result<(), Error> {
    let body = body.trim().to_string();
    if body.is_empty() {
        return Err(Error::new("The reply is empty."));
    }
    let comment = find(&mut state.reviews[i], id)?;
    comment.replies.push(Reply {
        author,
        body,
        at: now(),
        resolves: false,
        meta,
    });
    comment.resolved = false;
    Ok(())
}

/// The longest reason for resolving a thread: a sentence or two.
pub const REASON_LIMIT: usize = 280;

/// Why a thread was resolved, and who said so. It goes on the thread as its
/// last message.
pub struct Reason {
    pub author: String,
    pub body: String,
    pub meta: Option<Meta>,
}

/// Checks a reason for resolving: there, and short enough to read at a
/// glance.
pub fn check_reason(body: &str) -> Result<String, Error> {
    let body = body.trim();
    if body.is_empty() {
        return Err(Error::new(
            "Say why it's resolved, in a sentence: what you changed, or why it no longer applies.",
        ));
    }
    let length = body.chars().count();
    if length > REASON_LIMIT {
        return Err(Error::new(format!(
            "Keep the reason to {REASON_LIMIT} characters; this one has {length}. Say what changed or why it no longer applies, and put the rest in a reply."
        )));
    }
    Ok(body.to_string())
}

/// Resolves comments, or opens them again. A reason goes on each thread as
/// its last message, marked as the one that resolved it.
pub fn resolve(
    state: &mut State,
    i: usize,
    ids: &[u64],
    resolved: bool,
    reason: Option<Reason>,
) -> Result<usize, Error> {
    let reason = match reason {
        Some(r) => Some(Reason {
            body: check_reason(&r.body)?,
            ..r
        }),
        None => None,
    };
    for id in ids {
        find(&mut state.reviews[i], *id)?;
    }
    for id in ids {
        let comment = find(&mut state.reviews[i], *id)?;
        if let (true, Some(r)) = (resolved, &reason) {
            comment.replies.push(Reply {
                author: r.author.clone(),
                body: r.body.clone(),
                at: now(),
                resolves: true,
                meta: r.meta.clone(),
            });
        }
        comment.resolved = resolved;
    }
    Ok(ids.len())
}

/// Accepts or dismisses comments an agent left in a self-review, or with
/// None takes the call back.
pub fn judge(state: &mut State, i: usize, ids: &[u64], verdict: Option<Verdict>) -> Result<usize, Error> {
    for id in ids {
        let comment = find(&mut state.reviews[i], *id)?;
        if !comment.suggested {
            return Err(Error::new(format!(
                "Comment {id} isn't from a self-review, so there's nothing to accept or dismiss."
            )));
        }
        comment.verdict = verdict;
        // Accepting or dismissing it answers it, as an ack does.
        comment.acked = verdict.map(|_| messages(comment));
        // A dismissed comment folds away like a resolved one.
        comment.resolved = verdict == Some(Verdict::Dismissed);
    }
    Ok(ids.len())
}

/// Marks threads as read, so they stop counting as new until someone else
/// answers them, or with `undo` counts them again.
pub fn ack(state: &mut State, i: usize, ids: &[u64], undo: bool) -> Result<usize, Error> {
    for id in ids {
        let comment = find(&mut state.reviews[i], *id)?;
        comment.acked = if undo { None } else { Some(messages(comment)) };
    }
    Ok(ids.len())
}

/// The comment and its replies.
fn messages(c: &Comment) -> usize {
    1 + c.replies.len()
}

/// Whether a thread is new to the reviewer, `me`: it's open, someone else
/// said the last word, and the reviewer hasn't acked it since. Their own
/// reply or an ack takes it off; an agent's reply or question puts it back.
pub fn needs_you(c: &Comment, me: &str) -> bool {
    if c.untouched_note() {
        return false;
    }
    let last = c.replies.last().map_or(&c.author, |r| &r.author);
    !c.resolved && last != me && c.acked.is_none_or(|n| n < messages(c))
}

/// How many of a review's threads are new to its reviewer.
pub fn new_count(review: &Review) -> usize {
    let me = default_author(review);
    review.comments.iter().filter(|c| needs_you(c, &me)).count()
}

/// Whether a comment goes to the agent with `rb pull`: the reviewer's own
/// comments always, and a self-review comment once the reviewer accepted
/// it or answered it, unless they dismissed it.
pub fn wanted(c: &Comment) -> bool {
    if c.note {
        return !c.untouched_note();
    }
    !c.suggested
        || match c.verdict {
            Some(Verdict::Accepted) => true,
            Some(Verdict::Dismissed) => false,
            None => c.replies.iter().any(|r| r.author != c.author),
        }
}

/// Self-review comments the reviewer hasn't got to yet.
pub fn waiting(review: &Review) -> usize {
    review
        .comments
        .iter()
        .filter(|c| !c.resolved && c.suggested && c.verdict.is_none() && !wanted(c))
        .count()
}

fn find(review: &mut Review, id: u64) -> Result<&mut Comment, Error> {
    let name = review.name.clone();
    review
        .comments
        .iter_mut()
        .find(|c| c.id == id)
        .ok_or_else(|| Error::new(format!("{name} has no comment {id}. `rb comments` lists them.")))
}

/// The review's comments as the editors read them, each on the line it
/// belongs to now: when lines above it moved, it follows its line, and
/// when its line is gone it stays where it was, marked outdated.
pub fn list(review: &Review, all: bool) -> Vec<Value> {
    values(review, |c| all || !c.resolved)
}

/// The comments `rb pull` gives the agent: open, and not waiting for the
/// reviewer's call.
pub fn pulled(review: &Review) -> Vec<Value> {
    values(review, |c| !c.resolved && wanted(c))
}

fn values(review: &Review, keep: impl Fn(&Comment) -> bool) -> Vec<Value> {
    let me = default_author(review);
    let mut cache: std::collections::HashMap<(String, Side), Vec<String>> = Default::default();
    // The base and the renames once, not once a file: a review with a note
    // on every hunk has comments in most of its files.
    let base = OnceBase::new(review);
    review
        .comments
        .iter()
        .filter(|c| keep(c))
        .map(|c| {
            let lines = cache
                .entry((c.path.clone(), c.side))
                .or_insert_with(|| base.lines(review, &c.path, c.side).unwrap_or_default());
            let (line, outdated) = place(c, lines);
            let mut value = serde_json::to_value(c).unwrap_or(Value::Null);
            value["line"] = json!(line);
            if let Some(from) = c.from {
                // The range moves with its last line.
                let span = c.line.saturating_sub(from);
                value["from"] = json!(line.saturating_sub(span).max(1));
            }
            value["side"] = json!(c.side);
            value["new"] = json!(needs_you(c, &me));
            if outdated {
                value["outdated"] = json!(true);
            }
            value
        })
        .collect()
}

/// The open comments as one prompt for an agent: each with its place, the
/// code around it and the thread so far, then how to answer them. Some
/// comments are questions, so it asks for a reply on every one and leaves
/// resolving to the reviewer.
pub fn prompt(review: &Review) -> String {
    let list = pulled(review);
    let name = &review.name;
    let waiting = match waiting(review) {
        0 => String::new(),
        1 => "1 comment from a self-review is still waiting for the reviewer to accept or dismiss it, so it isn't here.\n".into(),
        n => format!("{n} comments from a self-review are still waiting for the reviewer to accept or dismiss them, so they aren't here.\n"),
    };
    if list.is_empty() {
        return format!(
            "{name} has no open review comments.\n{waiting}{}",
            crate::context::prompt(review)
        );
    }
    let mut cache: std::collections::HashMap<(String, Side), Vec<String>> = Default::default();
    let count = if list.len() == 1 {
        "1 open review comment".to_string()
    } else {
        format!("{} open review comments", list.len())
    };
    let mut out = format!(
        "{} the {count} on {name}, whose checkout is {}. Some ask for a change and some are questions.\n\n\
For each comment, in order:\n\
- If it's a question, answer it. Read the code first.\n\
- If it asks for a change, make the change, then say what you changed.\n\
- If you disagree or it's unclear, say so and why rather than guessing.\n\
- A comment marked as from your self-review is one you left on your own change, and the reviewer accepted it or answered it: act on it, and on what they said.\n\
- Reply on the comment itself, so the answer shows on its line in the editor: `rb reply ID --in '{name}' --as YOUR_NAME \"TEXT\"`, or the rb MCP tool add_comment with reply_to.\n\
- Skip a comment whose last reply already answers it.\n\
- Once a comment is fully handled, such as a change made exactly as asked, you may resolve it with a short reason: `rb resolve ID --in '{name}' --as YOUR_NAME --reason \"WHY\"`, or the rb MCP tool resolve_comment. Say in a sentence what you changed or why it no longer applies. Leave questions, disagreements and anything you're unsure of open for the reviewer.\n\
- Tag your work with your agent session id, so the reviewer can trace it back and resume your session: `export RB_AGENT_SESSION=ID` once, or `--meta session=ID` on each command, or meta on the MCP tools. It's optional, but strongly encouraged.\n\n\
When you're done, sum up in a few lines what you changed and what you only answered.\n",
        if list.len() == 1 { "Here is" } else { "Here are" },
        review.path.display()
    );
    out.push_str(&waiting);
    out.push_str(&crate::context::prompt(review));
    if !review.context.is_empty() {
        out.push_str("\n# The comments\n");
    }
    for c in &list {
        let path = c["path"].as_str().unwrap_or_default();
        let line = c["line"].as_u64().unwrap_or(1) as usize;
        let first = c["from"].as_u64().map_or(line, |f| f as usize);
        let side = if c["side"] == "base" { Side::Base } else { Side::Head };
        let mut place = if first < line {
            format!("{path} lines {first} to {line}")
        } else {
            format!("{path} line {line}")
        };
        if side == Side::Base {
            place.push_str(", in the old version of the file");
        }
        if c["outdated"] == true {
            place.push_str(" (its line has since changed)");
        }
        let from_self = match c["verdict"].as_str() {
            Some("accepted") => ", from your self-review, accepted by the reviewer",
            _ if c["suggested"] == true => ", from your self-review, answered by the reviewer",
            _ => "",
        };
        out.push_str(&format!("\n## Comment {} on {place}{from_self}\n\n", c["id"]));
        let lines = cache
            .entry((path.to_string(), side))
            .or_insert_with(|| file_lines(review, path, side).unwrap_or_default());
        if !lines.is_empty() {
            let from = first.saturating_sub(2).max(1);
            let to = (line + 2).min(lines.len());
            let width = to.to_string().len();
            out.push_str("```\n");
            for n in from..=to {
                let mark = if (first..=line).contains(&n) { ">" } else { " " };
                out.push_str(&format!("{mark}{n:>width$} | {}\n", lines[n - 1]));
            }
            out.push_str("```\n\n");
        }
        out.push_str(&quote(
            c["author"].as_str().unwrap_or_default(),
            c["body"].as_str().unwrap_or_default(),
        ));
        for r in c["replies"].as_array().into_iter().flatten() {
            out.push_str(&quote(
                r["author"].as_str().unwrap_or_default(),
                r["body"].as_str().unwrap_or_default(),
            ));
        }
    }
    out
}

/// A prompt that asks an agent to review its own change and leave what it
/// finds as comments for the reviewer to accept or dismiss, as `rb review
/// --self` prints it.
pub fn self_review_prompt(review: &Review) -> String {
    let name = &review.name;
    let mut out = format!(
        "Review your own change in {name} before the reviewer reads it, the way a careful reviewer would. Its checkout is {}, and the change is everything since {}: `git diff {}` in that folder shows it, and `rb status --in '{name}'` lists the files.\n\n\
Look for bugs, missed cases, risks, things that don't match what the change is for, and choices the reviewer should know about or might disagree with. Read the code around each change, not only the diff.\n\n\
For each thing worth the reviewer's attention, leave a comment on its line:\n\
- `rb comment FILE:LINE --self-review --in '{name}' --as YOUR_NAME \"TEXT\"`, or FILE:FIRST-LAST for several lines, or the rb MCP tool add_comment with self_review set to true.\n\
- Say what's wrong or uncertain, why it matters, and what you'd change. Markdown works.\n\
- Leave nothing to praise the code or to restate what it does.\n\n\
Don't change any code during the self-review. The reviewer accepts or dismisses each comment, and can answer it; the ones they accept or answer come back to you with `rb pull`.\n\n\
When you're done, sum up in a few lines how many comments you left and the most important one.\n",
        review.path.display(),
        review.base,
        review.base,
    );
    out.push_str(&crate::context::prompt(review));
    out
}

fn quote(author: &str, body: &str) -> String {
    let mut lines = body.lines();
    let first = lines.next().unwrap_or_default();
    let mut out = format!("> {author}: {first}\n");
    for l in lines {
        out.push_str(&format!("> {l}\n"));
    }
    out
}

/// Where a comment's line is now.
fn place(comment: &Comment, lines: &[String]) -> (u32, bool) {
    let Some(text) = &comment.text else {
        return (comment.line, false);
    };
    let at = comment.line as usize;
    if lines.get(at.wrapping_sub(1)) == Some(text) {
        return (comment.line, false);
    }
    // The nearest line that still holds the same text.
    let found = (1..lines.len().max(at) + 1).find_map(|d| {
        let up = at.checked_sub(d).filter(|n| *n >= 1);
        let down = Some(at + d).filter(|n| *n <= lines.len());
        [up, down]
            .into_iter()
            .flatten()
            .find(|n| lines.get(n - 1) == Some(text))
    });
    match found {
        Some(n) => (n as u32, false),
        None => (comment.line.min(lines.len().max(1) as u32), true),
    }
}

/// The merge base and the renamed files' old paths, read once for many
/// files' base text.
struct OnceBase {
    base: std::cell::OnceCell<Option<(String, std::collections::HashMap<String, String>)>>,
}

impl OnceBase {
    fn new(_: &Review) -> OnceBase {
        OnceBase {
            base: std::cell::OnceCell::new(),
        }
    }

    fn lines(&self, review: &Review, path: &str, side: Side) -> Result<Vec<String>, Error> {
        if side == Side::Head {
            return file_lines(review, path, side);
        }
        let Some((base, renames)) = self.base.get_or_init(|| {
            let base = review::merge_base(review).ok()?;
            let renames = review::changes_from(review, &base)
                .ok()?
                .into_iter()
                .filter_map(|c| Some((c.path, c.from?)))
                .collect();
            Some((base, renames))
        }) else {
            return file_lines(review, path, side);
        };
        let old = renames.get(path).map_or(path, String::as_str);
        let bytes = crate::git::output(&review.path, &["cat-file", "blob", &format!("{base}:{old}")])
            .map_err(|_| Error::new(format!("{path} isn't in {}'s base: it's new.", review.name)))?;
        Ok(String::from_utf8_lossy(&bytes).lines().map(String::from).collect())
    }
}

pub(crate) fn file_lines(review: &Review, path: &str, side: Side) -> Result<Vec<String>, Error> {
    let bytes = match side {
        Side::Base => review::base_file(review, path)?,
        Side::Head => {
            let file = review.path.join(path);
            match std::fs::read(&file) {
                Ok(bytes) => bytes,
                Err(_) => review::base_file(review, path)
                    .map_err(|_| Error::new(format!("{path} isn't in {}.", review.name)))?,
            }
        }
    };
    Ok(String::from_utf8_lossy(&bytes).lines().map(String::from).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(line: u32, text: &str) -> Comment {
        Comment {
            id: 1,
            path: "a".into(),
            line,
            from: None,
            side: Side::Head,
            text: Some(text.into()),
            author: "me".into(),
            body: "b".into(),
            at: 0,
            resolved: false,
            replies: Vec::new(),
            suggested: false,
            verdict: None,
            acked: None,
            meta: None,
            posted: None,
            note: false,
        }
    }

    fn reply(author: &str) -> Reply {
        Reply {
            author: author.into(),
            body: "r".into(),
            at: 0,
            resolves: false,
            meta: None,
        }
    }

    #[test]
    fn rb_pull_takes_self_review_comments_once_the_reviewer_accepts_or_answers_them() {
        let mine = comment(1, "x");
        assert!(wanted(&mine));
        let mut own = Comment {
            author: "Claude".into(),
            suggested: true,
            ..comment(1, "x")
        };
        assert!(!wanted(&own), "waiting for the reviewer");
        own.replies.push(reply("Claude"));
        assert!(!wanted(&own), "the agent answering itself doesn't count");
        own.replies.push(reply("Jeff"));
        assert!(wanted(&own), "the reviewer answered it");
        own.verdict = Some(Verdict::Dismissed);
        assert!(!wanted(&own), "dismissed stays out, replies or not");
        own.verdict = Some(Verdict::Accepted);
        own.replies.clear();
        assert!(wanted(&own));
    }

    #[test]
    fn a_thread_is_new_until_the_reviewer_answers_or_acks_it_and_again_when_someone_else_answers() {
        let mut mine = comment(1, "x");
        assert!(!needs_you(&mine, "me"), "my own comment isn't news to me");
        mine.replies.push(reply("Claude"));
        assert!(needs_you(&mine, "me"), "the agent answered");
        mine.replies.push(reply("me"));
        assert!(!needs_you(&mine, "me"), "I answered back");
        mine.replies.push(reply("Claude"));
        assert!(needs_you(&mine, "me"), "the agent answered my answer");
        mine.acked = Some(messages(&mine));
        assert!(!needs_you(&mine, "me"), "acked");
        mine.replies.push(reply("Claude"));
        assert!(needs_you(&mine, "me"), "a reply after the ack");
        mine.resolved = true;
        assert!(!needs_you(&mine, "me"), "resolved threads never count");

        let mut theirs = Comment {
            author: "Claude".into(),
            suggested: true,
            ..comment(1, "x")
        };
        assert!(needs_you(&theirs, "me"), "a self-review comment waits for me");
        theirs.acked = Some(messages(&theirs));
        assert!(!needs_you(&theirs, "me"));
    }

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(String::from).collect()
    }

    #[test]
    fn a_comment_follows_its_line_when_lines_above_it_move() {
        let c = comment(2, "two");
        assert_eq!(place(&c, &lines("one\ntwo\nthree")), (2, false));
        assert_eq!(place(&c, &lines("zero\nhalf\none\ntwo\nthree")), (4, false));
        assert_eq!(place(&c, &lines("two\nthree")), (1, false));
        assert_eq!(place(&c, &lines("one\nthree")), (2, true));
        assert_eq!(place(&comment(9, "gone"), &lines("one")), (1, true));
    }
}
