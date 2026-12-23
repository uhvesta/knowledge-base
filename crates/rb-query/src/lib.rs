//! rb's filter words, as GitHub's search bar takes them, shared by the rb
//! command, its MCP server and rb web's page so all three read
//! `is:open is:external jira:SYNC-412` the same way.
//!
//! - `is:open`, `is:closed`, `is:archived`: where the review is.
//! - `is:self`, `is:external`: which list it's in.
//! - `is:pending`: it has comments not posted to GitHub yet.
//! - `repo:acme/api`, `number:11,12`, `author:ada`, `session:a1f4`.
//! - `key:value`: a tag, such as `jira:SYNC-412`. `jira:` alone is any
//!   jira tag.
//! - A bare word matches titles, names, branches and tag values.
//! - `-` before a word leaves out what it matches.
//!
//! The comments view reads a few more, about conversations rather than
//! reviews: `is:unresolved` (its default), `is:resolved`, `is:pending`,
//! `is:posted`, `is:self-review`, `is:note` (an agent's hunk notes),
//! `author:`, `session:` and `path:`.
//!
//! A list's `order=` puts reviews in an order an agent chose, by their
//! numbers. It only sorts, so nothing in it can hide a review: numbers it
//! can't use are skipped and named, and reviews it leaves out follow.
//!
//! Keys and values ignore case everywhere: `Jira:sync-412` is
//! `jira:SYNC-412`.

use std::collections::BTreeMap;

/// Which list a review is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Kind {
    /// rb reviewing your own change: `rb submit`, `rb local`.
    #[default]
    Own,
    /// Someone asked you to review it: `rb pr`.
    External,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Own => "self",
            Kind::External => "external",
        }
    }

    pub fn from_word(word: &str) -> Option<Kind> {
        match word.to_ascii_lowercase().as_str() {
            "self" | "own" => Some(Kind::Own),
            "external" => Some(Kind::External),
            _ => None,
        }
    }
}

/// Where a review is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Status {
    #[default]
    Open,
    /// Closed or merged, in rb or on GitHub.
    Closed,
    /// Put away in rb only.
    Archived,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Open => "open",
            Status::Closed => "closed",
            Status::Archived => "archived",
        }
    }

    pub fn from_word(word: &str) -> Option<Status> {
        match word.to_ascii_lowercase().as_str() {
            "open" => Some(Status::Open),
            "closed" | "merged" => Some(Status::Closed),
            "archived" => Some(Status::Archived),
            _ => None,
        }
    }
}

/// Keys rb reads itself, which a tag can't use.
pub const RESERVED: [&str; 7] = ["is", "repo", "number", "author", "session", "sort", "path"];

/// What filters look at in a review.
#[derive(Debug, Clone, Default)]
pub struct Item<'a> {
    pub number: u64,
    pub title: &'a str,
    /// Other words a bare word may match: the review's name, its branch.
    pub words: Vec<&'a str>,
    /// `owner/name`, or `local/folder`.
    pub repo: &'a str,
    pub kind: Kind,
    pub status: Status,
    pub tags: Vec<(&'a str, &'a str)>,
    pub sessions: Vec<&'a str>,
    pub author: &'a str,
    /// Comments waiting to be posted to GitHub.
    pub pending: bool,
}

/// One word of a filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Term {
    Status(Status),
    Kind(Kind),
    Pending,
    Repo(String),
    Number(Vec<u64>),
    Author(String),
    Session(String),
    /// A tag: its key, and its value, empty for any value.
    Tag(String, String),
    /// A bare word.
    Text(String),
}

/// A filter: its words, each maybe negated.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Query {
    pub terms: Vec<(bool, Term)>,
}

impl Query {
    /// Reads a filter. Words it doesn't know as `key:value` are tags, so
    /// nothing typed is ever an error.
    pub fn parse(text: &str) -> Query {
        let mut terms = Vec::new();
        for word in words(text) {
            let (negated, word) = match word.strip_prefix('-') {
                Some(rest) if !rest.is_empty() => (true, rest.to_string()),
                _ => (false, word),
            };
            if let Some(term) = term(&word) {
                terms.push((negated, term));
            }
        }
        Query { terms }
    }

    /// Whether a review passes: every word holds, but words of one kind
    /// (`is:open is:closed`) are alternatives.
    pub fn matches(&self, item: &Item) -> bool {
        let statuses: Vec<Status> = self
            .terms
            .iter()
            .filter_map(|(n, t)| match (n, t) {
                (false, Term::Status(s)) => Some(*s),
                _ => None,
            })
            .collect();
        if !statuses.is_empty() && !statuses.contains(&item.status) {
            return false;
        }
        let kinds: Vec<Kind> = self
            .terms
            .iter()
            .filter_map(|(n, t)| match (n, t) {
                (false, Term::Kind(k)) => Some(*k),
                _ => None,
            })
            .collect();
        if !kinds.is_empty() && !kinds.contains(&item.kind) {
            return false;
        }
        self.terms.iter().all(|(negated, term)| {
            let holds = match term {
                // Already weighed together above.
                Term::Status(_) | Term::Kind(_) if !negated => return true,
                Term::Status(s) => item.status == *s,
                Term::Kind(k) => item.kind == *k,
                Term::Pending => item.pending,
                Term::Repo(r) => same(item.repo, r) || item.repo.rsplit('/').next().is_some_and(|n| same(n, r)),
                Term::Number(ns) => ns.contains(&item.number),
                Term::Author(a) => contains(item.author, a),
                Term::Session(s) => item.sessions.iter().any(|x| starts(x, s)),
                Term::Tag(k, v) => item
                    .tags
                    .iter()
                    .any(|(tk, tv)| same(tk, k) && (v.is_empty() || same(tv, v))),
                Term::Text(w) => {
                    contains(item.title, w)
                        || item.words.iter().any(|x| contains(x, w))
                        || item.tags.iter().any(|(_, v)| contains(v, w))
                        || w.trim_start_matches('#').parse::<u64>().ok() == Some(item.number)
                }
            };
            holds != *negated
        })
    }

    /// The list a filter shows, if it names one.
    pub fn kind(&self) -> Option<Kind> {
        self.terms.iter().find_map(|(n, t)| match (n, t) {
            (false, Term::Kind(k)) => Some(*k),
            _ => None,
        })
    }

    pub fn status(&self) -> Option<Status> {
        self.terms.iter().find_map(|(n, t)| match (n, t) {
            (false, Term::Status(s)) => Some(*s),
            _ => None,
        })
    }

    /// The same filter showing one list, or both with `None`.
    pub fn with_kind(&self, kind: Option<Kind>) -> Query {
        let mut q = self.without(|t| matches!(t, Term::Kind(_)));
        if let Some(kind) = kind {
            let at = q.terms.iter().take_while(|(_, t)| matches!(t, Term::Status(_))).count();
            q.terms.insert(at, (false, Term::Kind(kind)));
        }
        q
    }

    /// The same filter at one status.
    pub fn with_status(&self, status: Status) -> Query {
        let mut q = self.without(|t| matches!(t, Term::Status(_)));
        q.terms.insert(0, (false, Term::Status(status)));
        q
    }

    /// The same filter with a tag added, unless it has it already.
    pub fn with_tag(&self, key: &str, value: &str) -> Query {
        let mut q = self.clone();
        let has = q
            .terms
            .iter()
            .any(|(n, t)| !n && matches!(t, Term::Tag(k, v) if same(k, key) && same(v, value)));
        if !has {
            q.terms.push((false, Term::Tag(key.to_string(), value.to_string())));
        }
        q
    }

    fn without(&self, drop: impl Fn(&Term) -> bool) -> Query {
        Query {
            terms: self.terms.iter().filter(|(_, t)| !drop(t)).cloned().collect(),
        }
    }

    /// The repository the filter keeps to, if one: what the address's
    /// `/owner/name/pulls` says.
    pub fn repo(&self) -> Option<&str> {
        self.terms.iter().find_map(|(n, t)| match (n, t) {
            (false, Term::Repo(r)) => Some(r.as_str()),
            _ => None,
        })
    }
}

impl std::fmt::Display for Query {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let words: Vec<String> = self
            .terms
            .iter()
            .map(|(negated, term)| {
                let word = match term {
                    Term::Status(s) => format!("is:{}", s.word()),
                    Term::Kind(k) => format!("is:{}", k.word()),
                    Term::Pending => "is:pending".to_string(),
                    Term::Repo(r) => format!("repo:{}", quoted(r)),
                    Term::Number(ns) => {
                        format!("number:{}", ns.iter().map(u64::to_string).collect::<Vec<_>>().join(","))
                    }
                    Term::Author(a) => format!("author:{}", quoted(a)),
                    Term::Session(s) => format!("session:{}", quoted(s)),
                    Term::Tag(k, v) => format!("{k}:{}", quoted(v)),
                    Term::Text(w) => quoted(w),
                };
                if *negated { format!("-{word}") } else { word }
            })
            .collect();
        f.write_str(&words.join(" "))
    }
}

fn term(word: &str) -> Option<Term> {
    let Some((key, value)) = split_tag(word) else {
        let word = unquote(word);
        return (!word.is_empty()).then_some(Term::Text(word));
    };
    let value = unquote(value);
    Some(match key.to_ascii_lowercase().as_str() {
        "is" => match (Status::from_word(&value), Kind::from_word(&value)) {
            (Some(s), _) => Term::Status(s),
            (_, Some(k)) => Term::Kind(k),
            _ if value.eq_ignore_ascii_case("pending") => Term::Pending,
            // An is: rb doesn't know, such as GitHub's is:pr, holds for all.
            _ => return None,
        },
        "repo" => Term::Repo(value),
        "number" => Term::Number(
            value
                .split(',')
                .filter_map(|n| n.trim().trim_start_matches('#').parse().ok())
                .collect(),
        ),
        "author" => Term::Author(value),
        "session" => Term::Session(value),
        // Conversations' words: the comments view reads them.
        "sort" | "path" => return None,
        _ => Term::Tag(key.to_string(), value),
    })
}

/// `key:value` split at its first colon, when what's before it can be a
/// key: letters, digits, `-`, `_` and `.`.
pub fn split_tag(word: &str) -> Option<(&str, &str)> {
    let (key, value) = word.split_once(':')?;
    let ok = !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
    ok.then_some((key, value))
}

/// A tag as `rb tag` and the page take it: `jira:SYNC-412`, with the key
/// in lower case and the value trimmed. Errors say what's wrong.
pub fn parse_tag(text: &str) -> Result<(String, String), String> {
    let text = text.trim();
    let Some((key, value)) = split_tag(text) else {
        return Err(format!(
            "A tag is key:value, like jira:SYNC-412; {text:?} has no key before a colon."
        ));
    };
    let key = key.to_lowercase();
    let value = unquote(value.trim());
    if value.is_empty() {
        return Err(format!("{key}: needs a value after the colon, like {key}:SYNC-412."));
    }
    if RESERVED.contains(&key.as_str()) {
        return Err(format!(
            "{key}: is one of rb's own filter words, so a tag can't use it. Try another key."
        ));
    }
    Ok((key, value))
}

/// Whether two tags are the same: case never matters.
pub fn same_tag(a: (&str, &str), b: (&str, &str)) -> bool {
    same(a.0, b.0) && same(a.1, b.1)
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn contains(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

fn starts(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().starts_with(&needle.to_lowercase())
}

/// The words of a filter, with `key:"two words"` and `"two words"` kept
/// whole.
pub fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                word.push(c);
            }
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

fn unquote(text: &str) -> String {
    text.trim_matches('"').to_string()
}

fn quoted(text: &str) -> String {
    if text.chars().any(char::is_whitespace) {
        format!("\"{text}\"")
    } else {
        text.to_string()
    }
}

/// A tag as written in a filter: `kb:"Rate limiting"`.
pub fn tag_word(key: &str, value: &str) -> String {
    format!("{key}:{}", quoted(value))
}

/// Something the search bar offers for what's being typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Suggestion {
    /// A key to type a value for: `jira:`.
    Key { key: String, count: usize },
    /// A whole word: a tag, `is:open`, `repo:acme/api`.
    Word { key: String, value: String, count: usize },
    /// A review whose title has the word in it.
    Review { number: u64, title: String, repo: String },
}

impl Suggestion {
    /// What the bar holds once this is picked, from what it held.
    pub fn apply(&self, input: &str) -> String {
        let keep = &input[..last_word_start(input)];
        match self {
            Suggestion::Key { key, .. } => format!("{keep}{key}:"),
            Suggestion::Word { key, value, .. } => format!("{keep}{} ", tag_word(key, value)),
            Suggestion::Review { .. } => input.to_string(),
        }
    }
}

fn last_word_start(input: &str) -> usize {
    let mut quoted = false;
    let mut start = 0;
    for (i, c) in input.char_indices() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => start = i + c.len_utf8(),
            _ => {}
        }
    }
    start
}

/// What to offer for the word being typed, the last one: values for its
/// key after a colon; before one, keys, then tag values and titles that
/// have it in them, as a bare word matches them.
pub fn suggest(input: &str, items: &[Item], limit: usize) -> Vec<Suggestion> {
    let word = &input[last_word_start(input)..];
    let word = word.strip_prefix('-').unwrap_or(word);
    let mut out = Vec::new();
    if let Some((key, partial)) = split_tag(word) {
        let partial = unquote(partial);
        let values: Vec<(String, String, usize)> = match key.to_ascii_lowercase().as_str() {
            "is" => ["open", "closed", "archived", "self", "external", "pending"]
                .iter()
                .map(|w| {
                    let n = items
                        .iter()
                        .filter(|i| Query::parse(&format!("is:{w}")).matches(i))
                        .count();
                    ("is".to_string(), w.to_string(), n)
                })
                .collect(),
            "repo" => count(items.iter().map(|i| i.repo.to_string()))
                .into_iter()
                .map(|(v, n)| ("repo".to_string(), v, n))
                .collect(),
            "session" => count(items.iter().flat_map(|i| i.sessions.iter().map(|s| s.to_string())))
                .into_iter()
                .map(|(v, n)| ("session".to_string(), v, n))
                .collect(),
            "author" => count(items.iter().map(|i| i.author.to_string()).filter(|a| !a.is_empty()))
                .into_iter()
                .map(|(v, n)| ("author".to_string(), v, n))
                .collect(),
            _ => tag_values(items).into_iter().filter(|(k, _, _)| same(k, key)).collect(),
        };
        let mut picked: Vec<(String, String, usize)> =
            values.into_iter().filter(|(_, v, _)| contains(v, &partial)).collect();
        // Values that start with what's typed first, then the most used.
        picked.sort_by_key(|(_, v, n)| (!starts(v, &partial), std::cmp::Reverse(*n), v.to_lowercase()));
        out.extend(
            picked
                .into_iter()
                .map(|(key, value, count)| Suggestion::Word { key, value, count }),
        );
    } else {
        let partial = unquote(word);
        let mut keys = count(items.iter().flat_map(|i| i.tags.iter().map(|(k, _)| k.to_lowercase())));
        for builtin in ["is", "repo", "session", "author"] {
            keys.entry(builtin.to_string()).or_insert(0);
        }
        let mut keys: Vec<(String, usize)> = keys.into_iter().filter(|(k, _)| starts(k, &partial)).collect();
        keys.sort_by_key(|(k, n)| (std::cmp::Reverse(*n), k.clone()));
        if partial.is_empty() {
            out.extend(keys.into_iter().map(|(key, count)| Suggestion::Key { key, count }));
        } else {
            out.extend(keys.into_iter().map(|(key, count)| Suggestion::Key { key, count }));
            let mut values: Vec<(String, String, usize)> = tag_values(items)
                .into_iter()
                .filter(|(_, v, _)| contains(v, &partial))
                .collect();
            values.sort_by_key(|(_, v, n)| (!starts(v, &partial), std::cmp::Reverse(*n), v.to_lowercase()));
            out.extend(
                values
                    .into_iter()
                    .map(|(key, value, count)| Suggestion::Word { key, value, count }),
            );
            out.extend(
                items
                    .iter()
                    .filter(|i| contains(i.title, &partial))
                    .map(|i| Suggestion::Review {
                        number: i.number,
                        title: i.title.to_string(),
                        repo: i.repo.to_string(),
                    }),
            );
        }
    }
    out.truncate(limit);
    out
}

/// Each tag value in use, spelt as it was first, with how many reviews
/// have it.
fn tag_values(items: &[Item]) -> Vec<(String, String, usize)> {
    let mut seen: BTreeMap<(String, String), (String, String, usize)> = BTreeMap::new();
    for item in items {
        let mut mine: Vec<(String, String)> = Vec::new();
        for (k, v) in &item.tags {
            let id = (k.to_lowercase(), v.to_lowercase());
            if mine.contains(&id) {
                continue;
            }
            mine.push(id.clone());
            seen.entry(id).or_insert_with(|| (k.to_lowercase(), v.to_string(), 0)).2 += 1;
        }
    }
    seen.into_values().collect()
}

fn count(values: impl Iterator<Item = String>) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for v in values {
        *out.entry(v).or_insert(0) += 1;
    }
    out
}

/// A review's repository as addresses name it: `owner/name`, or
/// `local/folder` for a folder with no GitHub remote.
pub fn slug(repo: Option<&str>, folder: &str) -> String {
    match repo {
        Some(r) if r.contains('/') => r.to_string(),
        _ => {
            let name = folder
                .trim_end_matches(['/', '\\'])
                .rsplit(['/', '\\'])
                .next()
                .filter(|n| !n.is_empty())
                .unwrap_or("folder");
            format!("local/{name}")
        }
    }
}

/// A list's address: `/pulls`, or `/owner/name/pulls`, with its filter.
pub fn list_address(repo: Option<&str>, query: &str) -> String {
    let path = match repo {
        Some(r) => format!("/{r}/pulls"),
        None => "/pulls".to_string(),
    };
    let query = query.trim();
    if query.is_empty() {
        path
    } else {
        format!("{path}?q={}", encode(query))
    }
}

/// A filter for an address: spaces as `+`, and only what would break the
/// address escaped, so `is:open+jira:SYNC-412` stays readable.
pub fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b' ' => out.push('+'),
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b':' | b',' | b'/' | b'@' | b'*' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The other way: `+` as a space and `%XX` as its byte.
pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if text
                .get(i + 1..i + 3)
                .is_some_and(|h| u8::from_str_radix(h, 16).is_ok()) =>
            {
                out.push(u8::from_str_radix(&text[i + 1..i + 3], 16).unwrap_or(b'%'));
                i += 3;
                continue;
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The filter in an address's `?…`: its `q`.
pub fn query_of(search: &str) -> Option<String> {
    search
        .trim_start_matches('?')
        .split('&')
        .find_map(|pair| pair.strip_prefix("q="))
        .map(decode)
}

/// A list's address with its filter and an order: `?q=…&order=12,11,9`.
pub fn address(repo: Option<&str>, query: &str, order: &[u64], comments: bool) -> String {
    let mut path = match repo {
        Some(r) => format!("/{r}/pulls"),
        None => "/pulls".to_string(),
    };
    if comments {
        path.push_str("/comments");
    }
    let mut params = Vec::new();
    let query = query.trim();
    if !query.is_empty() {
        params.push(format!("q={}", encode(query)));
    }
    if !order.is_empty() {
        let numbers: Vec<String> = order.iter().map(u64::to_string).collect();
        params.push(format!("order={}", numbers.join(",")));
    }
    if params.is_empty() {
        path
    } else {
        format!("{path}?{}", params.join("&"))
    }
}

/// An address's `order=`, as written.
pub fn order_of(search: &str) -> Option<String> {
    search
        .trim_start_matches('?')
        .split('&')
        .find_map(|pair| pair.strip_prefix("order="))
        .map(decode)
}

/// The most numbers an order reads; the rest of its reviews follow in the
/// usual order.
pub const ORDER_LIMIT: usize = 500;

/// An order as numbers, failing open: words that aren't review numbers are
/// counted and dropped, a number written twice keeps its first place, and
/// only the first [`ORDER_LIMIT`] count.
pub fn parse_order(text: &str) -> (Vec<u64>, usize) {
    let mut numbers = Vec::new();
    let mut junk = 0;
    for word in text
        .split([',', ' ', '+', ';', '\n'])
        .map(str::trim)
        .filter(|w| !w.is_empty())
    {
        match word.trim_start_matches('#').parse::<u64>() {
            Ok(n) if !numbers.contains(&n) => numbers.push(n),
            Ok(_) => {}
            Err(_) => junk += 1,
        }
    }
    if numbers.len() > ORDER_LIMIT {
        junk += numbers.len() - ORDER_LIMIT;
        numbers.truncate(ORDER_LIMIT);
    }
    (numbers, junk)
}

/// What an order did to a list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Arranged {
    /// Indexes into the list, in their new order.
    pub order: Vec<usize>,
    /// Numbers the order named that the list doesn't have.
    pub skipped: Vec<u64>,
    /// How many of the list's reviews the order placed.
    pub placed: usize,
}

/// Puts a list's reviews, by number, in an order: the ones it names first,
/// in its order, then the rest as they were. Never drops one.
pub fn arrange(numbers: &[u64], order: &[u64]) -> Arranged {
    let mut out = Arranged::default();
    for n in order {
        match numbers.iter().position(|m| m == n) {
            Some(i) if !out.order.contains(&i) => out.order.push(i),
            Some(_) => {}
            None => out.skipped.push(*n),
        }
    }
    out.placed = out.order.len();
    for i in 0..numbers.len() {
        if !out.order.contains(&i) {
            out.order.push(i);
        }
    }
    out
}

/// What the comments view's filters look at in a conversation.
#[derive(Debug, Clone, Default)]
pub struct Note<'a> {
    pub path: &'a str,
    /// Who started it and who answered.
    pub people: Vec<&'a str>,
    pub sessions: Vec<&'a str>,
    pub resolved: bool,
    pub posted: bool,
    /// Waiting to be posted with an external review.
    pub pending: bool,
    /// An agent's note on its own change.
    pub self_review: bool,
    /// An agent's note on what a hunk does and why.
    pub hunk_note: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum NoteTerm {
    Resolved(bool),
    Pending,
    Posted,
    SelfReview,
    HunkNote,
    Author(String),
    Session(String),
    Path(String),
}

/// The comments view's filter: which reviews, and which of their
/// conversations.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Conversations {
    pub reviews: Query,
    terms: Vec<(bool, NoteTerm)>,
}

impl Conversations {
    pub fn parse(text: &str) -> Conversations {
        let mut rest = Vec::new();
        let mut terms = Vec::new();
        for word in words(text) {
            let (negated, bare) = match word.strip_prefix('-') {
                Some(r) if !r.is_empty() => (true, r.to_string()),
                _ => (false, word.clone()),
            };
            let term = split_tag(&bare).and_then(|(key, value)| {
                let value = unquote(value);
                match (key.to_ascii_lowercase().as_str(), value.to_ascii_lowercase().as_str()) {
                    ("is", "resolved") => Some(NoteTerm::Resolved(true)),
                    ("is", "unresolved") => Some(NoteTerm::Resolved(false)),
                    ("is", "pending") => Some(NoteTerm::Pending),
                    ("is", "posted") => Some(NoteTerm::Posted),
                    ("is", "self-review") => Some(NoteTerm::SelfReview),
                    ("is", "note") => Some(NoteTerm::HunkNote),
                    ("author", _) if !value.is_empty() => Some(NoteTerm::Author(value)),
                    ("session", _) if !value.is_empty() => Some(NoteTerm::Session(value)),
                    ("path", _) if !value.is_empty() => Some(NoteTerm::Path(value)),
                    _ => None,
                }
            });
            match term {
                Some(t) => terms.push((negated, t)),
                None => rest.push(word),
            }
        }
        Conversations {
            reviews: Query::parse(&rest.join(" ")),
            terms,
        }
    }

    /// Whether it asks for resolved conversations, unresolved ones, or both.
    /// Unresolved unless it says.
    pub fn resolved(&self) -> Option<bool> {
        let wanted: Vec<bool> = self
            .terms
            .iter()
            .filter_map(|(n, t)| match t {
                NoteTerm::Resolved(r) => Some(*r != *n),
                _ => None,
            })
            .collect();
        match wanted.as_slice() {
            [] => Some(false),
            [one] => Some(*one),
            many if many.iter().all(|w| *w == many[0]) => Some(many[0]),
            _ => None,
        }
    }

    pub fn matches(&self, note: &Note) -> bool {
        if let Some(r) = self.resolved()
            && note.resolved != r
        {
            return false;
        }
        self.terms.iter().all(|(negated, term)| {
            let holds = match term {
                NoteTerm::Resolved(_) => return true,
                NoteTerm::Pending => note.pending,
                NoteTerm::Posted => note.posted,
                NoteTerm::SelfReview => note.self_review,
                NoteTerm::HunkNote => note.hunk_note,
                NoteTerm::Author(a) => note.people.iter().any(|p| contains(p, a)),
                NoteTerm::Session(s) => note.sessions.iter().any(|x| starts(x, s)),
                NoteTerm::Path(p) => contains(note.path, p),
            };
            holds != *negated
        })
    }

    /// The filter with its resolved word set: `is:resolved`,
    /// `is:unresolved`, or neither for both.
    pub fn with_resolved(text: &str, resolved: Option<bool>) -> String {
        let mut kept: Vec<String> = words(text)
            .into_iter()
            .filter(|w| {
                let w = w.trim_start_matches('-').to_ascii_lowercase();
                w != "is:resolved" && w != "is:unresolved"
            })
            .collect();
        match resolved {
            Some(true) => kept.push("is:resolved".into()),
            Some(false) => kept.push("is:unresolved".into()),
            None => kept.push("is:resolved".into()),
        }
        if resolved.is_none() {
            // Both: an explicit either-or reads as both.
            kept.push("is:unresolved".into());
        }
        kept.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item<'a>(n: u64, title: &'a str, kind: Kind, tags: Vec<(&'a str, &'a str)>) -> Item<'a> {
        Item {
            number: n,
            title,
            repo: "acme/api",
            kind,
            tags,
            ..Item::default()
        }
    }

    #[test]
    fn keys_and_values_ignore_case() {
        let i = item(12, "Add rate limits", Kind::External, vec![("jira", "SYNC-412")]);
        assert!(Query::parse("Jira:sync-412").matches(&i));
        assert!(Query::parse("JIRA:").matches(&i));
        assert!(!Query::parse("jira:SYNC-41").matches(&i));
        assert!(same_tag(("Jira", "sync-412"), ("jira", "SYNC-412")));
    }

    #[test]
    fn a_bare_word_finds_tag_values_and_titles() {
        let tagged = item(12, "Add rate limits", Kind::External, vec![("jira", "SYNC-412")]);
        let titled = item(9, "Copy sync status", Kind::Own, vec![]);
        let other = item(3, "Docs", Kind::Own, vec![]);
        let q = Query::parse("sync");
        assert!(q.matches(&tagged));
        assert!(q.matches(&titled));
        assert!(!q.matches(&other));
        let s = suggest("is:open sync", &[tagged.clone(), titled.clone(), other], 10);
        assert_eq!(
            s[0],
            Suggestion::Word {
                key: "jira".into(),
                value: "SYNC-412".into(),
                count: 1
            }
        );
        assert!(s.iter().any(|x| matches!(x, Suggestion::Review { number: 9, .. })));
        assert_eq!(s[0].apply("is:open sync"), "is:open jira:SYNC-412 ");
    }

    #[test]
    fn words_of_one_kind_are_alternatives() {
        let mut i = item(1, "x", Kind::Own, vec![]);
        i.status = Status::Closed;
        assert!(Query::parse("is:open is:closed").matches(&i));
        assert!(!Query::parse("is:open").matches(&i));
        assert!(!Query::parse("is:external").matches(&i));
        assert!(Query::parse("-is:external").matches(&i));
        assert!(Query::parse("is:self number:1,2").matches(&i));
    }

    #[test]
    fn filters_go_back_to_the_same_words() {
        let q = Query::parse("is:open is:external kb:\"Rate limiting\" -team:pay");
        assert_eq!(q.to_string(), "is:open is:external kb:\"Rate limiting\" -team:pay");
        assert_eq!(
            q.with_kind(Some(Kind::Own)).to_string(),
            "is:open is:self kb:\"Rate limiting\" -team:pay"
        );
        assert_eq!(q.with_status(Status::Archived).kind(), Some(Kind::External));
        assert_eq!(
            list_address(Some("acme/api"), "is:open jira:SYNC-412"),
            "/acme/api/pulls?q=is:open+jira:SYNC-412"
        );
        assert_eq!(
            query_of("?q=is:open+kb:%22Rate+limiting%22").as_deref(),
            Some("is:open kb:\"Rate limiting\"")
        );
        assert_eq!(decode(&encode("a b&c")), "a b&c");
    }

    #[test]
    fn tags_need_a_key_and_a_value_and_not_rbs_words() {
        assert_eq!(parse_tag("Jira:SYNC-1"), Ok(("jira".into(), "SYNC-1".into())));
        assert!(parse_tag("SYNC-1").is_err());
        assert!(parse_tag("jira:").is_err());
        assert!(parse_tag("is:open").is_err());
        assert_eq!(
            parse_tag("kb:\"Rate limiting\""),
            Ok(("kb".into(), "Rate limiting".into()))
        );
    }

    #[test]
    fn folders_without_github_are_local() {
        assert_eq!(slug(Some("acme/api"), "/x"), "acme/api");
        assert_eq!(slug(None, "/home/j/src/partner-export/"), "local/partner-export");
    }

    #[test]
    fn an_order_fails_open() {
        let (order, junk) = parse_order("12, 11,#9,9, 40, x, ");
        assert_eq!(order, vec![12, 11, 9, 40]);
        assert_eq!(junk, 1);
        let arranged = arrange(&[9, 10, 11, 12], &order);
        assert_eq!(arranged.order, vec![3, 2, 0, 1]);
        assert_eq!(arranged.skipped, vec![40]);
        assert_eq!(arranged.placed, 3);
        // Nothing readable: the usual order.
        assert_eq!(arrange(&[1, 2], &parse_order("nonsense").0).order, vec![0, 1]);
        let long: Vec<String> = (1..=600).map(|n| n.to_string()).collect();
        let (order, junk) = parse_order(&long.join(","));
        assert_eq!((order.len(), junk), (ORDER_LIMIT, 100));
        assert_eq!(order_of("?q=is:open&order=3,1").as_deref(), Some("3,1"));
        assert_eq!(
            address(Some("acme/api"), "jira:SYNC-412", &[12, 11], true),
            "/acme/api/pulls/comments?q=jira:SYNC-412&order=12,11"
        );
    }

    #[test]
    fn conversations_filter_their_own_words() {
        let c = Conversations::parse("jira:SYNC-412 is:pending author:ada path:src/");
        assert_eq!(c.reviews, Query::parse("jira:SYNC-412"));
        let note = Note {
            path: "src/limit.rs",
            people: vec!["Ada"],
            pending: true,
            ..Note::default()
        };
        assert!(c.matches(&note));
        assert!(!c.matches(&Note {
            resolved: true,
            ..note.clone()
        }));
        assert!(Conversations::parse("is:resolved").matches(&Note {
            resolved: true,
            ..note.clone()
        }));
        let both = Conversations::with_resolved("jira:SYNC-412 is:unresolved", None);
        assert_eq!(Conversations::parse(&both).resolved(), None);
        assert!(!Conversations::parse("-path:src").matches(&note));
    }
}
