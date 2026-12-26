//! review-base: pull requests checked out in the editor you already use.
//!
//! rb keeps one partial clone per repository and a git worktree per pull
//! request, so many reviews sit side by side and cost little. Each
//! checkout knows which files changed since its base; the VS Code and
//! Neovim plugins colour those files in the editor's own file tree.

mod annotations;
mod calls;
mod comments;
mod config;
mod context;
mod conversations;
mod description;
mod findings;
mod full;
mod git;
mod github;
mod install;
mod lists;
mod mcp;
mod names;
mod remote;
mod review;
mod sessions;
mod store;
mod symbols;
mod terminal;
mod web;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use serde_json::json;

use review::Wanted;
use store::Store;

#[derive(Debug)]
pub struct Error(String);

impl Error {
    pub fn new(message: impl Into<String>) -> Error {
        Error(message.into())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Parser, Debug)]
#[command(
    name = "rb",
    version,
    about = "Review pull requests in the editor you already use",
    long_about = "Review pull requests in the editor you already use.\n\n\
        rb checks each pull request out in its own folder, all from one clone \
        per repository that fetches file contents only as they're opened. The \
        VS Code extension and the Neovim plugin colour the changed files in the \
        editor's file tree: changed yellow, new green, deleted red. `rb clear` \
        marks files as seen."
)]
struct Cli {
    /// Answer in JSON, for editors and scripts.
    #[arg(long, global = true)]
    json: bool,
    /// Recommended for agents: tag what you write with your agent session,
    /// so the person can trace it back and resume it: session=<id>, then
    /// tool, model, link, resume or any key=value. Repeat for each.
    #[arg(long = "meta", global = true, value_name = "KEY=VALUE")]
    meta: Vec<String>,
    #[command(subcommand)]
    command: Command,
}

/// The sections of a pull request's description, as `rb submit` takes them.
#[derive(clap::Args, Debug, Default)]
struct Sections {
    #[arg(long, value_name = "TEXT", allow_hyphen_values = true, help = description::WHAT)]
    what: Option<String>,
    #[arg(long, value_name = "TEXT", allow_hyphen_values = true, help = description::WHY)]
    why: Option<String>,
    #[arg(long, value_name = "TEXT", allow_hyphen_values = true, help = description::APPROACH)]
    approach: Option<String>,
    #[arg(long, value_name = "TEXT", allow_hyphen_values = true, help = description::FAILS)]
    when_it_fails: Option<String>,
    #[arg(long, value_name = "TEXT", allow_hyphen_values = true, help = description::TRADEOFFS)]
    tradeoffs: Option<String>,
    #[arg(long, value_name = "TEXT", allow_hyphen_values = true, help = description::GOTCHAS)]
    gotchas: Option<String>,
    #[arg(long, value_name = "TEXT", allow_hyphen_values = true, help = description::TESTED)]
    tested: Option<String>,
}

impl Sections {
    fn given(self) -> description::Given {
        [
            self.what,
            self.why,
            self.approach,
            self.when_it_fails,
            self.tradeoffs,
            self.gotchas,
            self.tested,
        ]
    }
}

#[derive(Subcommand, Debug)]
enum ContextAction {
    /// Attach something: a Knowledge Base note, a link, a file in the
    /// review, or a note in Markdown.
    Add {
        /// A Knowledge Base note, by its title or id. rb keeps a copy of its
        /// text.
        #[arg(long, value_name = "NOTE", group = "what")]
        kb: Option<String>,
        #[arg(long, value_name = "URL", group = "what")]
        url: Option<String>,
        /// A file in the review's checkout.
        #[arg(long, value_name = "PATH", group = "what")]
        file: Option<String>,
        /// A note in Markdown, or - to read it from stdin.
        #[arg(long, value_name = "MARKDOWN", group = "what")]
        text: Option<String>,
        #[arg(long)]
        title: Option<String>,
        /// A few words about a link or file, in Markdown.
        #[arg(long, value_name = "MARKDOWN")]
        about: Option<String>,
        #[arg(long = "as", value_name = "NAME")]
        author: Option<String>,
    },
    /// Take something off, by its id from `rb context`.
    Rm { id: u64 },
}

/// What rb ls, rb link --filter and rb web's search bar take.
pub(crate) const FILTER_HELP: &str = "Filters, as GitHub's search bar takes them:
  is:open, is:closed, is:archived   where the review is
  is:self, is:external              which list it's in
  is:pending                        comments not yet posted to GitHub
  repo:acme/api  number:11,12  author:ada  session:a1f4
  key:value                         a tag, such as jira:SYNC-412; jira: is any jira tag
  a word                            in titles, branches and tag values
  -word                             leave out what it matches
Keys and values ignore case.";

#[derive(Subcommand, Debug)]
pub(crate) enum StackAction {
    /// Show the stack, bottom to top, down to its trunk.
    View { review: String },
    /// Rebase your stack onto its trunk and push it: gh stack rebase, then
    /// gh stack push, in the review's folder.
    Rebase { review: String },
    /// Merge your stack up to and including this review's pull request on
    /// GitHub: gh stack merge. A stack across repositories merges in order,
    /// the lowest repository first, and stops at the first that can't go.
    Merge { review: String },
    /// Say that a review waits on a pull request in another repository,
    /// such as acme/api#41, so they show as one stack. A "Depends on
    /// acme/api#41" line in its description does the same.
    Link { review: String, on: String },
    /// Take a link off, or all of them.
    Unlink { review: String, on: Option<String> },
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Check a pull request out in its own folder, or bring it up to date,
    /// and print the folder.
    Pr {
        /// Its number, owner/repo#number or its address.
        pr: String,
        /// The repository, when it isn't the one you're in.
        #[arg(long, value_name = "OWNER/NAME")]
        repo: Option<String>,
        /// Clone from this address instead, such as an SSH one.
        #[arg(long, value_name = "URL")]
        remote: Option<String>,
        /// Compare with this branch, instead of the one it merges into.
        #[arg(long, value_name = "BRANCH")]
        base: Option<String>,
        /// Attach it to this Knowledge Base note, when kb is installed.
        #[arg(long, value_name = "NOTE")]
        kb: Option<String>,
        /// Leave deleted files out of the folder. Without this, rb writes
        /// each one back, read-only, so the editor's tree shows it.
        #[arg(long)]
        no_deleted: bool,
        /// Open it in VS Code.
        #[arg(long)]
        code: bool,
        /// Put it in Self reviews: a pull request of your own.
        #[arg(long = "self", conflicts_with = "external")]
        own: bool,
        /// Put it in External reviews, where a pull request rb checks out
        /// goes anyway: someone asked you to review it.
        #[arg(long)]
        external: bool,
        /// Tag it, as key:value, such as jira:SYNC-412. Repeat for more.
        #[arg(long = "tag", value_name = "KEY:VALUE")]
        tags: Vec<String>,
        /// Only this pull request, not the others in its stack.
        #[arg(long)]
        no_stack: bool,
    },
    /// Review a repository you already have against a branch: what your
    /// commits and your working tree changed since it.
    Local {
        /// A folder in the repository; the current one by default.
        path: Option<PathBuf>,
        /// The branch or commit to compare with: origin's default branch,
        /// your upstream, main or master, whichever is there first.
        #[arg(long)]
        base: Option<String>,
        /// Write deleted files back, read-only, so the editor's tree shows
        /// them. Off for your own repositories, since a build could pick
        /// them up.
        #[arg(long)]
        show_deleted: bool,
    },
    /// Open a pull request in rb from the repository you're in: what your
    /// branch changed since its base, with a title and a description, as a
    /// review numbered like a pull request. rb web lists it under Pull
    /// requests, and this prints its link. Run it again to update it.
    ///
    /// The description has sections, each with an option here. What, why,
    /// approach and tested are needed to open one; an update changes only
    /// those it names.
    #[command(after_help = format!("The sections: {}\n\n{}", description::RULES, sessions::HELP))]
    Submit {
        /// A folder in the repository; the current one by default.
        path: Option<PathBuf>,
        /// What is true once this is merged, in under 70 characters.
        #[arg(long, short)]
        title: Option<String>,
        /// The whole description instead, in Markdown, or - to read it from
        /// stdin: the same sections, each starting like **What:**.
        #[arg(long, short, conflicts_with = "Sections")]
        body: Option<String>,
        #[command(flatten)]
        sections: Sections,
        /// Open it without a description, for your own eyes.
        #[arg(long, conflicts_with_all = ["body", "Sections"])]
        no_description: bool,
        /// The branch or commit it would merge into; as for `rb local`.
        #[arg(long)]
        base: Option<String>,
        /// Who's opening it, such as Claude; git's user.name by default.
        #[arg(long = "as", value_name = "NAME")]
        author: Option<String>,
        /// Put it in External reviews: code someone else asked you to
        /// review. It goes in Self reviews otherwise.
        #[arg(long)]
        external: bool,
        /// Tag it, as key:value, such as jira:SYNC-412. Repeat for more.
        #[arg(long = "tag", value_name = "KEY:VALUE")]
        tags: Vec<String>,
    },
    /// Print the link to a review in rb web, such as
    /// http://localhost:7420/pull/7, for an agent to hand you. With a file,
    /// the link opens it in Files changed, at the line if one is given.
    Link {
        /// The review: its number, its name or a folder in it. The one the
        /// current folder is in by default. Several give one link to a list
        /// of them all.
        reviews: Vec<String>,
        /// A link to a list instead: every review the filter keeps, such as
        /// "is:external jira:SYNC-412".
        #[arg(long, value_name = "FILTER", conflicts_with = "file")]
        filter: Option<String>,
        /// With --filter, keep to one repository: owner/name, or local/folder.
        #[arg(long, value_name = "OWNER/NAME")]
        repo: Option<String>,
        /// A link to every conversation in those reviews, as one list,
        /// instead of the reviews.
        #[arg(long, conflicts_with = "file")]
        comments: bool,
        /// Put the list's reviews in this order: their numbers or names,
        /// such as 12,11,9. Reviews it leaves out follow in the usual order.
        #[arg(long, value_name = "REVIEWS", conflicts_with = "file")]
        order: Option<String>,
        /// A file in the review.
        #[arg(long)]
        file: Option<String>,
        /// A line in that file.
        #[arg(long, requires = "file")]
        line: Option<u32>,
    },
    /// The files that changed and aren't marked as seen.
    Status {
        /// A folder in the review; the current one by default.
        path: Option<PathBuf>,
        /// Include files marked as seen.
        #[arg(long)]
        all: bool,
    },
    /// Mark files as seen, so the editor stops colouring them. With no
    /// files, every file. A file that changes again is marked again.
    Clear {
        files: Vec<String>,
        /// Mark them as not seen again.
        #[arg(long)]
        undo: bool,
        /// The review, when you're not in its folder.
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// Print what a file held at the base, for a diff or a deleted file.
    Base {
        file: String,
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// Comment on a line of a file in the review, or on several. The
    /// editors and rb web show it on its line. Markdown works; give - as
    /// the text to read it from stdin, line breaks and all.
    #[command(after_help = sessions::HELP)]
    Comment {
        /// The file and line, as path:line, or path:first-last for several.
        #[arg(value_name = "FILE:LINE")]
        at: String,
        /// What to say, or - to read it from stdin.
        #[arg(required = true, value_name = "TEXT")]
        text: Vec<String>,
        /// The line is in the file as it was at the base: a removed line.
        #[arg(long)]
        base: bool,
        /// Who it's from; git's user.name by default.
        #[arg(long = "as", value_name = "NAME")]
        author: Option<String>,
        /// It's an agent's comment on its own change. The reviewer accepts
        /// or dismisses it, and `rb pull` gives it back only once they
        /// accept it or answer it.
        #[arg(long)]
        self_review: bool,
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// Put another review's findings on their lines in rb, as comments from
    /// a self-review that you accept, dismiss or answer. Reads JSON (a list,
    /// or an object holding one, of file, line and body), one JSON object a
    /// line, or plain `src/main.rs:12: text` lines. A finding with no line
    /// goes on the review itself. Running it again adds only what's new.
    /// Without --in, it's the review for the folder you're in, made like
    /// `rb local` when there's none yet. Nothing goes to GitHub.
    #[command(after_help = sessions::HELP)]
    Findings {
        /// The findings, from a file, or - or nothing for stdin.
        #[arg(value_name = "FILE")]
        file: Option<PathBuf>,
        /// Who found them, such as the review's name; Claude by default.
        #[arg(long = "as", value_name = "NAME")]
        author: Option<String>,
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// List every hunk of a review, with the lines each side covers and the
    /// annotation on it, or that it still needs one, as `rb annotate`
    /// writes them.
    Hunks {
        /// Only hunks with a side still missing an annotation.
        #[arg(long)]
        missing: bool,
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// Note what one side of a hunk does and why: its added lines, or with
    /// --base its removed ones. Annotations are for reading the change:
    /// nobody answers them, `rb pull` leaves them out and they're never
    /// posted. A new one on the same lines replaces the old.
    Annotate {
        /// The file and lines, as path:line or path:first-last.
        #[arg(value_name = "FILE:LINES")]
        at: String,
        /// What's true once this part of the change is in.
        #[arg(long, required = true)]
        what: String,
        /// Why, from what the change records; leave it out when nothing does.
        #[arg(long)]
        why: Option<String>,
        /// Where the why comes from, such as the description or a commit.
        #[arg(long)]
        source: Option<String>,
        /// The lines are the removed ones, numbered as in the base.
        #[arg(long)]
        base: bool,
        /// Who it's from; git's user.name by default.
        #[arg(long = "as", value_name = "NAME")]
        author: Option<String>,
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// List a review's annotations, or take them off.
    Annotations {
        /// Take these off, by id.
        #[arg(long, value_name = "ID", num_args = 1.., conflicts_with = "clear")]
        remove: Vec<u64>,
        /// Take them all off.
        #[arg(long)]
        clear: bool,
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// Print a prompt that asks an agent to review its own change and leave
    /// what it finds as comments, for you to accept or dismiss.
    Review {
        /// The agent reviews its own change: the only kind there is so far.
        #[arg(long = "self", required = true)]
        own: bool,
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// Accept comments an agent left in a self-review, so `rb pull` gives
    /// them back to it to act on.
    Accept {
        #[arg(required = true)]
        ids: Vec<u64>,
        /// Take the call back.
        #[arg(long)]
        undo: bool,
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// Dismiss comments an agent left in a self-review: they fold away and
    /// stay out of `rb pull`.
    Dismiss {
        #[arg(required = true)]
        ids: Vec<u64>,
        /// Take the call back.
        #[arg(long)]
        undo: bool,
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// Reply to a comment.
    #[command(after_help = sessions::HELP)]
    Reply {
        id: u64,
        /// What to say, or - to read it from stdin.
        #[arg(required = true, value_name = "TEXT")]
        text: Vec<String>,
        #[arg(long = "as", value_name = "NAME")]
        author: Option<String>,
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// What the review is about: the pull request's description, and the
    /// Knowledge Base notes, links, files and notes attached to it. rb web
    /// shows them in About this review, and `rb pull` gives them to the
    /// agent with the comments.
    Context {
        #[command(subcommand)]
        action: Option<ContextAction>,
        #[arg(long, value_name = "REVIEW", global = true)]
        r#in: Option<String>,
    },
    /// List the review's comments that aren't resolved. With a filter,
    /// every conversation in the reviews it keeps instead, as one list
    /// grouped by review: it takes rb ls's words, and is:resolved,
    /// is:pending, is:posted, is:self-review, author:, session: and path:
    /// for the conversations themselves.
    Comments {
        /// A filter, such as jira:SYNC-412 or is:external is:pending.
        filter: Vec<String>,
        /// With a filter, put the reviews in this order: their numbers or
        /// names, such as 12,11,9. Ones it leaves out follow.
        #[arg(long, value_name = "REVIEWS")]
        order: Option<String>,
        /// Include resolved ones.
        #[arg(long)]
        all: bool,
        /// Print them as a prompt for an agent, as `rb pull` does.
        #[arg(long, conflicts_with = "all")]
        prompt: bool,
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// Pull the open comments as one prompt for an agent: each with the code
    /// around it and the replies so far, and asking it to answer questions,
    /// make the changes asked for and reply on every comment, resolving
    /// only what's fully handled, with a reason. Paste it into any agent,
    /// or let the agent run it.
    Pull {
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// Mark threads as read, so they stop counting as new in the editors
    /// and rb web until someone else answers them.
    Ack {
        #[arg(required = true)]
        ids: Vec<u64>,
        /// Count them as new again.
        #[arg(long)]
        undo: bool,
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// Resolve comments, which folds them away in the editors and rb web.
    /// Say why with --reason: it goes on each thread as its last message.
    #[command(after_help = sessions::HELP)]
    Resolve {
        #[arg(required = true)]
        ids: Vec<u64>,
        /// Why it's resolved, in a sentence or two: what you changed, or why
        /// it no longer applies. Needed to resolve; at most 280 characters.
        #[arg(long, short, value_name = "TEXT")]
        reason: Option<String>,
        /// Who's resolving it, such as Claude; git's user.name by default.
        #[arg(long = "as", value_name = "NAME")]
        author: Option<String>,
        /// Open them again.
        #[arg(long)]
        undo: bool,
        /// The reviewer resolving from an editor, who needn't say why.
        #[arg(long, hide = true)]
        reviewer: bool,
        #[arg(long, value_name = "REVIEW")]
        r#in: Option<String>,
    },
    /// The agent sessions that worked on a review: who, which model, what
    /// they did, and the id to resume each.
    Sessions {
        /// The review: its number, its name or a folder in it. The one the
        /// current folder is in by default.
        review: Option<String>,
    },
    /// Take the agent session tags off a review: one session's, or all.
    Untag {
        /// The review: its number, its name or a folder in it.
        review: String,
        /// Only this session's tags.
        #[arg(long, value_name = "ID")]
        session: Option<String>,
    },
    /// Read your reviews in a browser: Monaco with file tabs and diffs, and
    /// the folder tree coloured as in your editor, at localhost:7420. It
    /// listens on 127.0.0.1 only and turns other sites away. Over SSH, run
    /// `rb web --ssh HOST` on your own computer: it starts rb web there and
    /// forwards it here. In cmux it opens in a browser split; with one
    /// running already, it opens that one's page.
    Web {
        /// The port, on 127.0.0.1: 7420, or 7421 with --full. With --ssh,
        /// the port on this computer.
        #[arg(long)]
        port: Option<u16>,
        /// The whole of VS Code in the browser, with rb's extension, instead
        /// of rb web's light page. rb downloads VS Code's server once:
        /// openvscode-server on Linux, code-server on a Mac.
        #[arg(long, conflicts_with = "token")]
        full: bool,
        /// rb web's earlier page, built on Monaco, instead of the editor
        /// drawn with GPUI. Scripts in ~/.rb/web/plugins load only there.
        #[arg(long, conflicts_with = "full")]
        classic: bool,
        /// The editor drawn with GPUI, which is now the default.
        #[arg(long, hide = true, conflicts_with_all = ["full", "classic"])]
        next: bool,
        /// A terminal on the right that opens a shell in the review's
        /// folder (⌃`). The shell runs where rb web runs, as you, so this
        /// also turns --token on: only the browser rb opens gets in.
        #[arg(long, conflicts_with_all = ["full", "classic"])]
        terminal: bool,
        /// Ask uh where things are defined, so go to definition goes where
        /// each name really points. Off unless asked for: go to definition
        /// then guesses by name. The editor's status bar turns it on and off
        /// for a review too.
        #[arg(long, conflicts_with = "full")]
        uh: bool,
        /// Off is now the default; kept so older commands still run.
        #[arg(long, hide = true, conflicts_with = "uh")]
        no_uh: bool,
        /// Start it on this SSH host and forward it to this computer.
        #[arg(long, value_name = "HOST")]
        ssh: Option<String>,
        /// With --ssh, the command that runs rb on the host, when it isn't
        /// on PATH there.
        #[arg(long, value_name = "COMMAND", requires = "ssh")]
        remote_rb: Option<String>,
        /// Don't open a browser.
        #[arg(long)]
        no_open: bool,
        /// Only answer a browser that opens the address with a token, which
        /// it prints. For a computer other people log in to.
        #[arg(long)]
        token: bool,
        #[arg(long, hide = true)]
        lifeline: bool,
        #[arg(long, hide = true)]
        token_stdin: bool,
        /// A file or folder in a review to open the page at. With none, the
        /// review this folder is in.
        #[arg(conflicts_with = "ssh")]
        path: Option<PathBuf>,
    },
    /// List the reviews.
    #[command(after_help = FILTER_HELP)]
    Ls {
        /// Keep only what this filter matches, as rb web's search bar takes
        /// it: is:external jira:SYNC-412, or a word.
        filter: Vec<String>,
        /// Only the reviews an agent session worked on; the start of its id
        /// is enough.
        #[arg(long, value_name = "ID")]
        session: Option<String>,
    },
    /// Tag a review, as key:value, such as jira:SYNC-412 or kb:"Rate
    /// limiting", or take tags off with --rm. Keys and values ignore case.
    /// rb web's search bar and `rb ls` filter by them. Tags stay in rb.
    #[command(after_help = sessions::HELP)]
    Tag {
        /// The review: its number, its name or a folder in it.
        review: String,
        #[arg(value_name = "KEY:VALUE")]
        tags: Vec<String>,
        /// Take these tags off instead; key: alone takes off every one with
        /// that key.
        #[arg(long)]
        rm: bool,
        #[arg(long = "as", value_name = "NAME")]
        author: Option<String>,
    },
    /// The tags in use, with how many reviews have each: every key, or one
    /// key's values.
    Tags { key: Option<String> },
    /// Move a review between Self reviews and External reviews.
    Kind {
        review: String,
        /// self or external.
        kind: String,
    },
    /// Put reviews away in rb's Archived, or bring them back with --undo.
    /// Nothing changes on GitHub.
    Archive {
        #[arg(required = true)]
        reviews: Vec<String>,
        #[arg(long)]
        undo: bool,
    },
    /// Close a review. A pull request on GitHub is closed there too, through
    /// gh, as you: everyone on it sees that. --reopen opens it again.
    Close {
        review: String,
        #[arg(long)]
        reopen: bool,
    },
    /// Post an external review's pending comments to its pull request on
    /// GitHub, through gh, as you, with a summary: GitHub's Finish your
    /// review. Comments stay pending in rb until this.
    Post {
        review: String,
        /// The review's summary, in Markdown, or - to read it from stdin.
        #[arg(long, short)]
        body: Option<String>,
        #[arg(long, conflicts_with = "request_changes")]
        approve: bool,
        #[arg(long)]
        request_changes: bool,
        /// Post the agent's hunk notes too, which stay in rb otherwise.
        #[arg(long)]
        notes: bool,
    },
    /// The stack a review is in: view it, or for your own stack on GitHub,
    /// rebase it or merge it up to the review, through the gh stack
    /// extension (gh extension install github/gh-stack).
    Stack {
        #[command(subcommand)]
        action: StackAction,
    },
    /// Print a review's folder, as in `cd $(rb path 12)`.
    Path { review: String },
    /// Remove reviews: a pull request's folder and what rb fetched for it,
    /// or only rb's marks for a repository of your own.
    Rm {
        #[arg(required_unless_present = "all")]
        reviews: Vec<String>,
        /// Every review.
        #[arg(long)]
        all: bool,
    },
    /// Serve rb's tools over the Model Context Protocol on stdin and stdout,
    /// so an agent can check pull requests out and review them.
    Mcp,
    /// Set rb up in your editors and agents: the VS Code extension, the
    /// Neovim plugin and rb's MCP server. With none named, everything this
    /// computer has. Over SSH, run it on the remote computer.
    Install {
        #[arg(value_enum)]
        parts: Vec<install::Part>,
        /// The editor command to install the extension with, such as
        /// code, code-insiders or cursor; every one found by default.
        #[arg(long = "editor", value_name = "COMMAND")]
        editors: Vec<String>,
        /// Install this .vsix instead of downloading the one that matches rb.
        #[arg(long, value_name = "FILE")]
        vsix: Option<PathBuf>,
        /// How agents use rb: mcp (its MCP server), skills (a skill that
        /// teaches them the rb CLI, with no MCP server) or both. The other
        /// way is taken out, and later installs keep it. mcp by default.
        #[arg(long, value_name = "MODE")]
        mode: Option<agent_setup::Mode>,
        /// The helper agent the rb-annotate skill hands hunk annotations
        /// to when the person names none, such as one of your own. rb
        /// writes rb-annotator, a cheap one, and uses it by default.
        #[arg(long, value_name = "AGENT")]
        annotator: Option<String>,
        /// The model rb-annotator runs on, in place of each agent's cheap
        /// default (Haiku in Claude Code, low reasoning effort in Codex).
        #[arg(long, value_name = "MODEL")]
        annotator_model: Option<String>,
    },
    /// uh's definitions of a folder, as JSON, for rb web, which runs this as
    /// a process of its own.
    #[command(hide = true, name = symbols::apart::COMMAND)]
    UhIndex { folder: PathBuf },
    /// Where each name in the files listed on its input is defined, as JSON,
    /// for rb web, which runs this as a process of its own.
    #[command(hide = true, name = names::COMMAND)]
    Names,
    /// List rb's settings, or change one: `rb config uh-extras off` takes
    /// what uh adds out of rb web (the Calls panel, peek, go to definition
    /// and the uh button), and `rb config calls-panel off` only the Calls
    /// panel. Both are on until you turn them off. They're kept in
    /// ~/.config/rb/config.toml, which you can edit instead. Run it on the
    /// computer that runs rb web.
    Config {
        /// uh-extras or calls-panel. Without on or off, prints it.
        setting: Option<String>,
        #[arg(value_enum, requires = "setting")]
        value: Option<Switch>,
    },
    /// Use rb from another computer against the reviews on your main one:
    /// `rb remote set URL --token -` points this computer at the host, whose
    /// `rb web` keeps the reviews. Then rb's review commands and its MCP
    /// server run there: `rb submit` pushes your branch and the host shows
    /// it. `rb remote token` on the host prints its token; `rb ssh HOST`
    /// on the host sets a computer up in one go.
    Remote {
        #[command(subcommand)]
        action: Option<remote::Action>,
    },
    /// Set another computer up to use this one's reviews: put rb there,
    /// point it here, and forward rb web's port over SSH. Then rb on that
    /// computer, and its agents, submit and pull here. Opens a shell there,
    /// runs one rb command there, or with --detach stays in the background.
    Ssh(remote::SshArgs),
    /// Take out what `rb install` set up.
    Uninstall {
        #[arg(value_enum)]
        parts: Vec<install::Part>,
        #[arg(long = "editor", value_name = "COMMAND")]
        editors: Vec<String>,
    },
}

#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
enum Switch {
    #[value(alias = "true")]
    On,
    #[value(alias = "false")]
    Off,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("rb: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), Error> {
    match &cli.command {
        Command::Mcp => {
            return match remote::client()? {
                Some(client) => remote::mcp(client),
                None => mcp::serve(),
            };
        }
        Command::Remote { action } => return remote::command(action.as_ref(), cli.json),
        Command::Ssh(args) => return remote::ssh(args, cli.json),
        Command::Names => return names::run().map_err(|e| Error::new(e.to_string())),
        Command::UhIndex { folder } => {
            return symbols::apart::index(folder).map_err(|e| Error::new(e.to_string()));
        }
        Command::Config { setting, value } => {
            let (text, answer) = config::run(setting.as_deref(), value.map(|v| v == Switch::On))?;
            if cli.json {
                println!("{answer}");
            } else {
                println!("{text}");
            }
            return Ok(());
        }
        Command::Web {
            port,
            full,
            classic,
            next,
            terminal,
            uh,
            no_uh: _,
            ssh,
            remote_rb,
            no_open,
            token,
            lifeline,
            token_stdin,
            path,
        } => {
            return web::run(web::Options {
                port: port.unwrap_or(if *full { full::DEFAULT_PORT } else { web::DEFAULT_PORT }),
                full: *full,
                // The new editor, unless this rb was built without it.
                next: !*full && !*classic && (*next || *terminal || web::has_next()),
                classic: *classic,
                terminal: *terminal,
                uh: *uh,
                open: !no_open,
                ssh: ssh.clone(),
                remote_rb: remote_rb.clone(),
                token: *token,
                lifeline: *lifeline,
                token_stdin: *token_stdin,
                json: cli.json,
                path: path.clone(),
            });
        }
        Command::Install {
            parts,
            editors,
            vsix,
            mode,
            annotator,
            annotator_model,
        } => {
            let options = install::Options {
                editors: editors.clone(),
                vsix: vsix.clone(),
                mode: *mode,
                annotator: annotator.clone(),
                annotator_model: annotator_model.clone(),
            };
            return report(cli.json, install::install(parts, &options)?);
        }
        Command::Uninstall { parts, editors } => {
            let options = install::Options {
                editors: editors.clone(),
                vsix: None,
                mode: None,
                annotator: None,
                annotator_model: None,
            };
            return report(cli.json, install::uninstall(parts, &options)?);
        }
        _ => {}
    }
    let meta = store::Meta::from_cli(&cli.meta)?;
    if remote::routed(&cli.command)
        && let Some(client) = remote::client()?
    {
        return remote::run(&client, &cli, meta);
    }
    let here = std::env::current_dir().map_err(|e| Error::new(e.to_string()))?;
    let mut out = std::io::stdout().lock();
    let mut err = std::io::stderr().lock();
    exec(
        cli.command,
        cli.json,
        meta,
        Io {
            out: &mut out,
            err: &mut err,
            here,
            stdin: None,
            branch: None,
        },
    )
}

/// Where a command's output goes and what it reads: this terminal, or, on
/// the host, a remote computer's command.
pub(crate) struct Io<'a> {
    pub out: &'a mut dyn std::io::Write,
    pub err: &'a mut dyn std::io::Write,
    /// The folder the command runs in. On the host, the review's folder for
    /// the remote computer's branch.
    pub here: PathBuf,
    /// What `-` reads, sent along by a remote computer; stdin otherwise.
    pub stdin: Option<String>,
    /// For `rb submit` from a remote computer: the branch it pushed.
    pub branch: Option<review::Branch>,
}

/// Runs a review command, writing what it says to `io`.
pub(crate) fn exec(command: Command, json: bool, meta: Option<store::Meta>, io: Io<'_>) -> Result<(), Error> {
    let Io {
        out,
        err,
        here,
        stdin,
        branch,
    } = io;
    let store = Store::open()?;
    // Commands that change the state quickly hold it from load to save, so
    // agents running them side by side keep each other's work.
    let quick = matches!(
        command,
        Command::Annotate { .. }
            | Command::Annotations { .. }
            | Command::Comment { .. }
            | Command::Findings { .. }
            | Command::Reply { .. }
            | Command::Resolve { .. }
            | Command::Ack { .. }
            | Command::Accept { .. }
            | Command::Dismiss { .. }
            | Command::Context { .. }
            | Command::Tag { .. }
            | Command::Untag { .. }
            | Command::Kind { .. }
            | Command::Archive { .. }
            | Command::Close { .. }
            | Command::Clear { .. }
    );
    let _locked = quick.then(|| store.lock()).transpose()?;
    let mut state = store.load()?;
    let mut say = |text: String| {
        let _ = writeln!(out, "{text}");
    };
    let words = |text: Vec<String>| words(text, stdin.as_deref());
    // Accept and dismiss differ only in the call they make.
    let accepting = matches!(command, Command::Accept { .. });
    match command {
        Command::Pr {
            pr,
            repo,
            remote,
            base,
            kb,
            no_deleted,
            code,
            own,
            external,
            tags,
            no_stack,
        } => {
            let kind = if own {
                Some(store::ReviewKind::Own)
            } else if external {
                Some(store::ReviewKind::External)
            } else {
                None
            };
            let wanted = Wanted {
                target: pr,
                repo,
                remote: remote.clone(),
                base,
                kb,
                show_deleted: !no_deleted,
                kind,
            };
            let i = review::checkout(&store, &mut state, wanted)?;
            if !tags.is_empty() {
                let who = comments::default_author(&state.reviews[i]);
                lists::tag(&mut state, i, &tags, &[], &who, meta.clone())?;
            }
            store.save(&state)?;
            // The rest of its stack, so each layer is a review too.
            if !no_stack && let Some(stack) = state.reviews[i].stack.clone() {
                let repo = state.reviews[i].repo.clone().unwrap_or_default();
                let mine = state.reviews[i].pr;
                for layer in stack
                    .layers
                    .iter()
                    .filter(|l| l.pr > 0 && Some(l.pr) != mine && l.state == "open")
                {
                    let wanted = Wanted {
                        target: format!("{repo}#{}", layer.pr),
                        repo: None,
                        remote: remote.clone(),
                        base: None,
                        kb: None,
                        show_deleted: !no_deleted,
                        kind,
                    };
                    match review::checkout(&store, &mut state, wanted) {
                        Ok(j) => {
                            if !tags.is_empty() {
                                let who = comments::default_author(&state.reviews[j]);
                                let _ = lists::tag(&mut state, j, &tags, &[], &who, meta.clone());
                            }
                            store.save(&state)?;
                            let _ = writeln!(
                                err,
                                "rb: {}/{} in its stack: #{} {repo}#{}",
                                layer_position(&stack, layer.pr),
                                stack.layers.len(),
                                state.reviews[j].number,
                                layer.pr
                            );
                        }
                        Err(e) => {
                            let _ = writeln!(err, "rb: couldn't check out {repo}#{} from its stack: {e}", layer.pr);
                        }
                    }
                }
            }
            // What it waits on in other repositories, so the stack across
            // them can be shown.
            if !no_stack {
                for (repo, pr, _) in lists::depends_on(&state.reviews[i]) {
                    if state
                        .reviews
                        .iter()
                        .any(|r| r.repo.as_deref() == Some(repo.as_str()) && r.pr == Some(pr))
                    {
                        continue;
                    }
                    let wanted = Wanted {
                        target: format!("{repo}#{pr}"),
                        repo: None,
                        remote: None,
                        base: None,
                        kb: None,
                        show_deleted: !no_deleted,
                        kind,
                    };
                    match review::checkout(&store, &mut state, wanted) {
                        Ok(j) => {
                            store.save(&state)?;
                            let _ = writeln!(err, "rb: waits on {repo}#{pr}: #{}", state.reviews[j].number);
                        }
                        Err(e) => {
                            let _ = writeln!(err, "rb: couldn't check out {repo}#{pr}, which it waits on: {e}");
                        }
                    }
                }
            }
            let review = &state.reviews[i];
            if code {
                open_in_code(&review.path);
            }
            if json {
                let changes = review::changes(review)?;
                say(pretty(&review::status_json(review, &changes, false)));
            } else {
                if let Some(title) = &review.title {
                    let _ = writeln!(err, "rb: {}: {title}", review.name);
                }
                say(review.path.display().to_string());
            }
        }
        Command::Local {
            path,
            base,
            show_deleted,
        } => {
            let dir = path.unwrap_or_else(|| here.clone());
            let i = review::local(&mut state, &dir, base, show_deleted)?;
            store.save(&state)?;
            let review = &state.reviews[i];
            let changes = review::changes(review)?;
            if json {
                say(pretty(&review::status_json(review, &changes, false)));
            } else {
                say(format!(
                    "Reviewing {} against {}: {} changed.",
                    review.path.display(),
                    review.base,
                    files(changes.iter().filter(|c| !c.seen).count())
                ));
            }
        }
        Command::Submit {
            path,
            title,
            body,
            sections,
            no_description,
            base,
            author,
            external,
            tags,
        } => {
            let i = match branch {
                // From a remote computer: the branch it pushed.
                Some(branch) => review::branch(&store, &mut state, branch)?,
                None => review::local(&mut state, &path.unwrap_or_else(|| here.clone()), base, false)?,
            };
            let body = match body {
                Some(text) => Some(words(vec![text])?),
                None => None,
            };
            let words = description::Words {
                sections: sections.given(),
                body,
            };
            // Its first submit gives it a title.
            let open = no_description || state.reviews[i].title.is_some();
            let body = words.onto(context::description(&state.reviews[i]), open)?;
            let who = author
                .or_else(|| state.reviews[i].opened_by.clone())
                .unwrap_or_else(|| comments::default_author(&state.reviews[i]));
            let review = &mut state.reviews[i];
            if let Some(title) = title.filter(|t| !t.trim().is_empty()) {
                review.title = Some(title.trim().to_string());
            }
            if review.title.is_none() {
                review.title = review.branch.clone();
            }
            review.opened_by = Some(who.clone());
            if body.is_some() {
                crate::context::set_description(review, body.as_deref());
            }
            let commits: Vec<String> = review::merge_base(review)
                .map(|b| review::commits(review, &b).into_iter().map(|c| c.sha).collect())
                .unwrap_or_default();
            sessions::record_submit(review, &who, meta.clone(), &commits);
            if external {
                review.kind = Some(store::ReviewKind::External);
            }
            // Its stack on GitHub, if its branch has pull requests there.
            if let (Some(repo), Some(head)) = (review.repo.clone(), review.branch.clone()) {
                review.stack = github::stack(&repo, &head, &lists::base_name(review));
            }
            if !tags.is_empty() {
                lists::tag(&mut state, i, &tags, &[], &who, meta.clone())?;
            }
            store.save(&state)?;
            let review = &state.reviews[i];
            let link = review::link_for(review, None);
            if json {
                let mut about = review::about(review);
                about["link"] = json!(link);
                about["meta"] = json!(meta);
                say(pretty(&about));
            } else {
                say(format!(
                    "#{} {}\n{link}",
                    review.number,
                    review.title.as_deref().unwrap_or(&review.name)
                ));
                match meta.as_ref().and_then(|m| m.session.as_deref()) {
                    Some(id) => say(format!(
                        "Tagged with session {}. `rb untag {}` takes it off.",
                        sessions::short(id),
                        review.number
                    )),
                    None => {
                        let _ = writeln!(
                            err,
                            "rb: tip: set {} to your agent session id, so the person can trace this back and resume it.",
                            sessions::SESSION_VAR
                        );
                    }
                }
            }
        }
        Command::Link {
            reviews,
            filter,
            repo,
            comments,
            order,
            file,
            line,
        } => {
            let (order, unknown) = lists::order_numbers(&state, &order.into_iter().collect::<Vec<_>>());
            for word in unknown {
                eprintln!("rb: left {word} out of the order: there's no such review.");
            }
            if filter.is_some()
                || reviews.len() > 1
                || (repo.is_some() && reviews.is_empty())
                || comments
                || !order.is_empty()
            {
                let mut query = filter.unwrap_or_default();
                if reviews.len() > 1 {
                    let numbers: Vec<String> = reviews
                        .iter()
                        .map(|r| state.find(r).map(|i| state.reviews[i].number.to_string()))
                        .collect::<Result<_, _>>()?;
                    query = format!("number:{} {query}", numbers.join(","));
                }
                let query = if comments {
                    let mut query = query.trim().to_string();
                    if !query.split_whitespace().any(|w| {
                        let w = w.to_ascii_lowercase();
                        w == "is:resolved" || w == "is:unresolved"
                    }) {
                        query = format!("{query} is:unresolved");
                    }
                    query.trim().to_string()
                } else {
                    let parsed = rb_query::Query::parse(&query);
                    if parsed.status().is_none() {
                        query = format!("is:open {query}");
                    }
                    rb_query::Query::parse(&query).to_string()
                };
                let link = review::order_link(repo.as_deref(), &query, &order, comments);
                let count = lists::filter(&state, &query)
                    .into_iter()
                    .filter(|i| {
                        repo.as_deref()
                            .is_none_or(|r| state.reviews[*i].slug().eq_ignore_ascii_case(r))
                    })
                    .count();
                if json {
                    say(pretty(
                        &json!({ "link": link, "filter": query, "repo": repo, "reviews": count }),
                    ));
                } else {
                    say(link);
                }
                return Ok(());
            }
            let i = match reviews.first() {
                Some(name) => state.find(name)?,
                None => pick(&state, None, &here)?,
            };
            let r = &state.reviews[i];
            let file = file.map(|f| review::relative(&r.path, &here.join(&f).to_string_lossy()).unwrap_or(f));
            let link = review::link_for(r, file.as_deref().map(|f| (f, line)));
            if json {
                say(pretty(&json!({ "review": r.name, "number": r.number, "link": link })));
            } else {
                say(link);
            }
        }
        Command::Status { path, all } => {
            let dir = path.unwrap_or_else(|| here.clone());
            let Some(i) = state.containing(&dir) else {
                if json {
                    say(pretty(&json!({ "review": null, "files": [], "seen": 0 })));
                    return Ok(());
                }
                return Err(Error::new(format!(
                    "{} isn't in a review. `rb pr` checks a pull request out; `rb local` reviews this repository.",
                    dir.display()
                )));
            };
            let review = &state.reviews[i];
            let changes = review::changes(review)?;
            if json {
                say(pretty(&review::status_json(review, &changes, all)));
            } else {
                let seen = changes.iter().filter(|c| c.seen).count();
                let title = review.title.as_deref().map(|t| format!(": {t}")).unwrap_or_default();
                say(format!("{}{title}", review.name));
                for change in changes.iter().filter(|c| all || !c.seen) {
                    let from = change.from.as_deref().map(|f| format!("{f} -> ")).unwrap_or_default();
                    let mark = if change.seen { " (seen)" } else { "" };
                    say(format!("{} {from}{}{mark}", change.status.letter(), change.path));
                }
                if seen > 0 && !all {
                    say(format!("{} marked as seen; --all shows them.", files(seen)));
                }
            }
        }
        Command::Clear {
            files: paths,
            undo,
            r#in,
        } => {
            let i = pick(&state, r#in.as_deref(), &here)?;
            let count = review::clear(&mut state, i, &paths, undo)?;
            store.save(&state)?;
            if json {
                say(pretty(&json!({ "cleared": count, "undo": undo })));
            } else if undo {
                say(format!("{} marked as not seen.", files(count)));
            } else {
                say(format!("{} marked as seen.", files(count)));
            }
        }
        Command::Base { file, r#in } => {
            let i = pick(&state, r#in.as_deref(), &here)?;
            let bytes = review::base_file(&state.reviews[i], &file)?;
            drop(say);
            out.write_all(&bytes).map_err(|e| Error::new(e.to_string()))?;
        }
        Command::Hunks { missing, r#in } => {
            let i = pick(&state, r#in.as_deref(), &here)?;
            let listed = annotations::list(&state.reviews[i], missing)?;
            if json {
                say(pretty(&listed));
            } else {
                say(annotations::hunks_text(&listed).trim_end().to_string());
            }
        }
        Command::Annotate {
            at,
            what,
            why,
            source,
            base,
            author,
            r#in,
        } => {
            let (path, from, line) = lines_at(&at)?;
            let i = match r#in.as_deref() {
                Some(name) => state.find(name)?,
                None => pick_for(&state, &path, &here)?,
            };
            let author = author.unwrap_or_else(|| comments::default_author(&state.reviews[i]));
            let (id, outcome) = annotations::add(
                &mut state,
                i,
                annotations::New {
                    path,
                    side: if base { store::Side::Base } else { store::Side::Head },
                    from: from.unwrap_or(line),
                    line,
                    what,
                    why: why.unwrap_or_default(),
                    source,
                    author,
                    meta: meta.clone(),
                },
            )?;
            store.save(&state)?;
            if json {
                say(pretty(&json!({ "id": id, "outcome": outcome.word() })));
            } else {
                say(match outcome {
                    annotations::Outcome::Added => format!("Note #{id} added."),
                    annotations::Outcome::Updated => format!("Note #{id} updated."),
                    annotations::Outcome::Kept => {
                        format!("Note #{id} kept as it is: it's resolved or someone answered it.")
                    }
                });
            }
        }
        Command::Annotations { remove, clear, r#in } => {
            let i = pick(&state, r#in.as_deref(), &here)?;
            if clear || !remove.is_empty() {
                let removed = annotations::remove(&mut state, i, (!clear).then_some(remove.as_slice()));
                store.save(&state)?;
                if json {
                    say(pretty(&json!({ "removed": removed })));
                } else {
                    say(format!(
                        "Took {removed} note{} off.",
                        if removed == 1 { "" } else { "s" }
                    ));
                }
            } else if json {
                say(pretty(
                    &json!({ "review": state.reviews[i].name, "annotations": state.reviews[i].annotations }),
                ));
            } else {
                say(annotations::text(&state.reviews[i]).trim_end().to_string());
            }
        }
        Command::Comment {
            at,
            text,
            base,
            author,
            self_review,
            r#in,
        } => {
            let (path, from, line) = lines_at(&at)?;
            let i = match r#in.as_deref() {
                Some(name) => state.find(name)?,
                None => pick_for(&state, &path, &here)?,
            };
            let author = author.unwrap_or_else(|| comments::default_author(&state.reviews[i]));
            let id = comments::add(
                &mut state,
                i,
                comments::New {
                    path,
                    line,
                    from,
                    side: if base { store::Side::Base } else { store::Side::Head },
                    author,
                    body: words(text)?,
                    suggested: self_review,
                    note: false,
                    meta: meta.clone(),
                },
            )?;
            store.save(&state)?;
            if json {
                say(pretty(&json!({ "id": id })));
            } else {
                say(format!("Comment {id} added."));
            }
        }
        Command::Findings { file, author, r#in } => {
            let text = match (&stdin, file.as_deref()) {
                (Some(given), _) => given.clone(),
                (None, Some(path)) if path != std::path::Path::new("-") => std::fs::read_to_string(path)
                    .map_err(|e| Error::new(format!("Couldn't read {}: {e}", path.display())))?,
                _ => words(vec!["-".into()])?,
            };
            let found = findings::parse(&text)?;
            let i = match r#in.as_deref() {
                Some(name) => state.find(name)?,
                None => match state.containing(&here) {
                    Some(i) => i,
                    // No review here yet: one for what this branch changed.
                    None => {
                        let i = review::local(&mut state, &here, None, false)?;
                        let review = &mut state.reviews[i];
                        if review.title.is_none() {
                            review.title = review.branch.clone();
                        }
                        i
                    }
                },
            };
            let author = author.unwrap_or_else(|| "Claude".into());
            let report = findings::add(&mut state, i, found, &author, meta.clone())?;
            store.save(&state)?;
            say(if json { pretty(&report) } else { findings::said(&report) });
        }
        Command::Context { action, r#in } => {
            let i = pick(&state, r#in.as_deref(), &here)?;
            match action {
                None => {
                    let list = context::list(&state.reviews[i]);
                    if json {
                        say(pretty(&json!({ "review": state.reviews[i].name, "context": list })));
                    } else if list.is_empty() {
                        say(format!(
                            "Nothing is attached to {}. `rb context add` attaches a note, link or file.",
                            state.reviews[i].name
                        ));
                    } else {
                        for c in &list {
                            let target = c["target"].as_str().map(|t| format!(" ({t})")).unwrap_or_default();
                            say(format!(
                                "{} {}: {}{target}, from {}",
                                c["id"],
                                c["kind"].as_str().unwrap_or_default(),
                                c["title"].as_str().unwrap_or_default(),
                                c["author"].as_str().unwrap_or_default()
                            ));
                        }
                    }
                }
                Some(ContextAction::Add {
                    kb,
                    url,
                    file,
                    text,
                    title,
                    about,
                    author,
                }) => {
                    let author = author.unwrap_or_else(|| comments::default_author(&state.reviews[i]));
                    let (kind, target, body) = if let Some(note) = kb {
                        (store::ContextKind::Kb, Some(note), about)
                    } else if let Some(url) = url {
                        (store::ContextKind::Url, Some(url), about)
                    } else if let Some(file) = file {
                        (store::ContextKind::File, Some(file), about)
                    } else if let Some(text) = text {
                        (store::ContextKind::Note, None, Some(words(vec![text])?))
                    } else {
                        return Err(Error::new(
                            "Say what to attach: --kb NOTE, --url URL, --file PATH or --text MARKDOWN.",
                        ));
                    };
                    let id = context::add(
                        &mut state,
                        i,
                        context::New {
                            kind,
                            target,
                            title,
                            body,
                            author,
                        },
                    )?;
                    store.save(&state)?;
                    if json {
                        say(pretty(&json!({ "id": id })));
                    } else {
                        say(format!("Attached as {id} to {}.", state.reviews[i].name));
                    }
                }
                Some(ContextAction::Rm { id }) => {
                    context::remove(&mut state, i, id)?;
                    store.save(&state)?;
                    if json {
                        say(pretty(&json!({ "removed": id })));
                    } else {
                        say(format!("Took {id} off {}.", state.reviews[i].name));
                    }
                }
            }
        }
        Command::Reply { id, text, author, r#in } => {
            let i = pick(&state, r#in.as_deref(), &here)?;
            let author = author.unwrap_or_else(|| comments::default_author(&state.reviews[i]));
            comments::reply(&mut state, i, id, author, words(text)?, meta.clone())?;
            store.save(&state)?;
            if json {
                say(pretty(&json!({ "id": id })));
            } else {
                say(format!("Replied to comment {id}."));
            }
        }
        Command::Comments { filter, order, .. } if !filter.is_empty() || order.is_some() => {
            let page = conversations::page(&state, &filter.join(" "), order.as_deref().unwrap_or(""));
            if json {
                say(pretty(&page));
            } else {
                say(conversations::text(&page).trim_end().to_string());
            }
        }
        Command::Comments { prompt: true, r#in, .. } | Command::Pull { r#in } => {
            let i = pick(&state, r#in.as_deref(), &here)?;
            let review = &state.reviews[i];
            let text = comments::prompt(review);
            if json {
                say(pretty(&json!({
                    "review": review.name,
                    "folder": review.path,
                    "prompt": text,
                    "comments": comments::pulled(review),
                })));
            } else {
                say(text.trim_end().to_string());
            }
        }
        Command::Comments { all, r#in, .. } => {
            let i = pick(&state, r#in.as_deref(), &here)?;
            let list = comments::list(&state.reviews[i], all);
            if json {
                say(pretty(&json!({ "review": state.reviews[i].name, "comments": list })));
            } else if list.is_empty() {
                say(format!("{} has no open comments.", state.reviews[i].name));
            } else {
                for c in &list {
                    let side = if c["side"] == "base" { " (base)" } else { "" };
                    let mut marks = Vec::new();
                    if c["new"] == true {
                        marks.push("new");
                    }
                    if c["resolved"] == true {
                        marks.push("resolved");
                    }
                    if c["outdated"] == true {
                        marks.push("its line changed");
                    }
                    match c["verdict"].as_str() {
                        Some("accepted") => marks.push("self-review, accepted"),
                        Some("dismissed") => marks.push("self-review, dismissed"),
                        _ if c["suggested"] == true => marks.push("self-review, waiting for you"),
                        _ => {}
                    }
                    let marks = if marks.is_empty() {
                        String::new()
                    } else {
                        format!(" [{}]", marks.join(", "))
                    };
                    let lines = match c["from"].as_u64() {
                        Some(from) => format!("{from}-{}", c["line"]),
                        None => c["line"].to_string(),
                    };
                    say(format!(
                        "{} {}:{lines}{side}{marks}\n  {}: {}",
                        c["id"],
                        c["path"].as_str().unwrap_or_default(),
                        c["author"].as_str().unwrap_or_default(),
                        c["body"].as_str().unwrap_or_default()
                    ));
                    for r in c["replies"].as_array().into_iter().flatten() {
                        say(format!(
                            "  {}: {}",
                            r["author"].as_str().unwrap_or_default(),
                            r["body"].as_str().unwrap_or_default()
                        ));
                    }
                }
            }
        }
        Command::Review { own: _, r#in } => {
            let i = pick(&state, r#in.as_deref(), &here)?;
            let review = &state.reviews[i];
            let text = comments::self_review_prompt(review);
            if json {
                say(pretty(
                    &json!({ "review": review.name, "folder": review.path, "prompt": text }),
                ));
            } else {
                say(text.trim_end().to_string());
            }
        }
        Command::Accept { ids, undo, r#in } | Command::Dismiss { ids, undo, r#in } => {
            let i = pick(&state, r#in.as_deref(), &here)?;
            let verdict = match (undo, accepting) {
                (true, _) => None,
                (false, true) => Some(store::Verdict::Accepted),
                (false, false) => Some(store::Verdict::Dismissed),
            };
            let count = comments::judge(&mut state, i, &ids, verdict)?;
            store.save(&state)?;
            if json {
                say(pretty(&json!({ "verdict": verdict, "count": count })));
            } else {
                let what = plural_comments(count);
                say(match verdict {
                    None => format!("Took back the call on {what}."),
                    Some(store::Verdict::Accepted) => format!("Accepted {what}. `rb pull` gives them to the agent."),
                    Some(store::Verdict::Dismissed) => format!("Dismissed {what}."),
                });
            }
        }
        Command::Ack { ids, undo, r#in } => {
            let i = pick(&state, r#in.as_deref(), &here)?;
            let count = comments::ack(&mut state, i, &ids, undo)?;
            store.save(&state)?;
            if json {
                say(pretty(&json!({ "acked": !undo, "count": count })));
            } else if undo {
                say(format!("Marked {} as new again.", plural_comments(count)));
            } else {
                say(format!("Marked {} as read.", plural_comments(count)));
            }
        }
        Command::Resolve {
            ids,
            reason,
            author,
            undo,
            reviewer,
            r#in,
        } => {
            let i = pick(&state, r#in.as_deref(), &here)?;
            let reason = match (undo, reason) {
                (true, _) => None,
                (false, Some(text)) => Some(comments::Reason {
                    author: author.unwrap_or_else(|| comments::default_author(&state.reviews[i])),
                    body: words(vec![text])?,
                    meta: meta.clone(),
                }),
                (false, None) if reviewer => None,
                (false, None) => {
                    return Err(Error::new(
                        "Say why with --reason, in a sentence: what you changed, or why it no longer applies. It goes on the thread for the reviewer.",
                    ));
                }
            };
            let count = comments::resolve(&mut state, i, &ids, !undo, reason)?;
            store.save(&state)?;
            if json {
                say(pretty(&json!({ "resolved": !undo, "count": count })));
            } else if undo {
                say(format!("Opened {} again.", plural_comments(count)));
            } else {
                say(format!("Resolved {}.", plural_comments(count)));
            }
        }
        Command::Sessions { review } => {
            let i = match review {
                Some(name) => state.find(&name)?,
                None => pick(&state, None, &here)?,
            };
            let r = &state.reviews[i];
            let list = sessions::list(r);
            if json {
                say(pretty(
                    &json!({ "review": r.name, "number": r.number, "sessions": list }),
                ));
            } else if list.is_empty() {
                say(format!(
                    "No agent session has tagged #{} yet. Agents tag their work with {} or --meta session=ID.",
                    r.number,
                    sessions::SESSION_VAR
                ));
            } else {
                for s in &list {
                    let meta = &s["meta"];
                    let mut about: Vec<String> = Vec::new();
                    for key in ["tool", "model"] {
                        if let Some(v) = meta[key].as_str().filter(|v| Some(*v) != s["agent"].as_str()) {
                            about.push(v.to_string());
                        }
                    }
                    let about = if about.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", about.join(", "))
                    };
                    say(format!(
                        "{}  {}{about}\n  {}",
                        s["id"].as_str().unwrap_or_default(),
                        s["agent"].as_str().unwrap_or_default(),
                        sessions::summary(s)
                    ));
                    for key in ["cwd", "link", "resume"] {
                        if let Some(v) = meta[key].as_str() {
                            say(format!("  {key}: {v}"));
                        }
                    }
                }
            }
        }
        Command::Untag { review, session } => {
            let i = state.find(&review)?;
            let count = sessions::untag(&mut state.reviews[i], session.as_deref());
            store.save(&state)?;
            if json {
                say(pretty(&json!({ "untagged": count })));
            } else {
                say(format!(
                    "Took the session tag off {count} {} in #{}.",
                    if count == 1 { "thing" } else { "things" },
                    state.reviews[i].number
                ));
            }
        }
        Command::Tag {
            review,
            tags,
            rm,
            author,
        } => {
            let i = state.find(&review)?;
            if tags.is_empty() {
                return Err(Error::new("Name a tag, as key:value, like jira:SYNC-412."));
            }
            let who = author.unwrap_or_else(|| comments::default_author(&state.reviews[i]));
            let after = if rm {
                lists::tag(&mut state, i, &[], &tags, &who, meta.clone())?
            } else {
                lists::tag(&mut state, i, &tags, &[], &who, meta.clone())?
            };
            store.save(&state)?;
            if json {
                say(pretty(
                    &json!({ "review": state.reviews[i].name, "number": state.reviews[i].number, "tags": after }),
                ));
            } else {
                let words: Vec<String> = after.iter().map(|t| rb_query::tag_word(&t.key, &t.value)).collect();
                say(format!(
                    "#{} {}",
                    state.reviews[i].number,
                    if words.is_empty() {
                        "has no tags".to_string()
                    } else {
                        words.join("  ")
                    }
                ));
            }
        }
        Command::Tags { key } => {
            let mut counts: std::collections::BTreeMap<(String, String), (String, usize)> = Default::default();
            for r in &state.reviews {
                for t in &r.tags {
                    if key.as_deref().is_some_and(|k| !k.eq_ignore_ascii_case(&t.key)) {
                        continue;
                    }
                    counts
                        .entry((t.key.to_lowercase(), t.value.to_lowercase()))
                        .or_insert_with(|| (t.value.clone(), 0))
                        .1 += 1;
                }
            }
            if json {
                let list: Vec<_> = counts
                    .iter()
                    .map(|((k, _), (v, n))| json!({ "key": k, "value": v, "reviews": n }))
                    .collect();
                say(pretty(&json!({ "tags": list })));
            } else if counts.is_empty() {
                say(match key {
                    Some(k) => format!("No review has a {k}: tag."),
                    None => "No review has tags yet. `rb tag 12 jira:SYNC-412` adds one.".to_string(),
                });
            } else {
                for ((k, _), (v, n)) in &counts {
                    let what = if key.is_some() {
                        v.clone()
                    } else {
                        rb_query::tag_word(k, v)
                    };
                    say(format!(
                        "  {what}  {}",
                        if *n == 1 {
                            "1 review".to_string()
                        } else {
                            format!("{n} reviews")
                        }
                    ));
                }
            }
        }
        Command::Kind { review, kind } => {
            let i = state.find(&review)?;
            let kind = match rb_query::Kind::from_word(&kind) {
                Some(rb_query::Kind::Own) => store::ReviewKind::Own,
                Some(rb_query::Kind::External) => store::ReviewKind::External,
                None => return Err(Error::new(format!("{kind} isn't a list: say self or external."))),
            };
            state.reviews[i].kind = Some(kind);
            store.save(&state)?;
            say(format!(
                "#{} is in {} now.",
                state.reviews[i].number,
                if kind == store::ReviewKind::Own {
                    "Self reviews"
                } else {
                    "External reviews"
                }
            ));
        }
        Command::Archive { reviews, undo } => {
            let mut done = Vec::new();
            for name in &reviews {
                let i = state.find(name)?;
                lists::archive(&mut state, i, !undo);
                done.push(format!("#{}", state.reviews[i].number));
            }
            store.save(&state)?;
            say(format!(
                "{} {}.",
                if undo { "Brought back" } else { "Archived" },
                done.join(", ")
            ));
        }
        Command::Close { review, reopen } => {
            let i = state.find(&review)?;
            let who = comments::default_author(&state.reviews[i]);
            let said = lists::close(&mut state, i, &who, reopen)?;
            store.save(&state)?;
            say(said);
        }
        Command::Post {
            review,
            body,
            approve,
            request_changes,
            notes,
        } => {
            let i = state.find(&review)?;
            let body = match body {
                Some(text) => words(vec![text])?,
                None => String::new(),
            };
            let event = if approve {
                "APPROVE"
            } else if request_changes {
                "REQUEST_CHANGES"
            } else {
                "COMMENT"
            };
            let posted = lists::post(&mut state, i, &body, event, notes)?;
            store.save(&state)?;
            if json {
                say(pretty(&posted));
            } else {
                let what = match event {
                    "APPROVE" => "an approving review",
                    "REQUEST_CHANGES" => "a review asking for changes",
                    _ => "a review",
                };
                say(format!(
                    "Posted {what} with {} to {}#{}.{}",
                    if posted["comments"] == 1 {
                        "1 comment".to_string()
                    } else {
                        format!("{} comments", posted["comments"])
                    },
                    posted["repo"].as_str().unwrap_or_default(),
                    posted["pr"],
                    match posted["in_summary"].as_u64() {
                        Some(n) if n > 0 => format!(" {n} on lines outside the diff went in the summary."),
                        _ => String::new(),
                    }
                ));
            }
        }
        Command::Stack { action } => {
            match action {
                StackAction::View { review } => {
                    let i = state.find(&review)?;
                    let Some(stack) = lists::stack(&state, i) else {
                        say(format!("#{} isn't in a stack.", state.reviews[i].number));
                        return Ok(());
                    };
                    if json {
                        say(pretty(&stack));
                    } else {
                        let here_at = stack["position"].as_u64().unwrap_or(0);
                        let mut repo_was: Option<&str> = None;
                        for layer in stack["layers"].as_array().into_iter().flatten().rev() {
                            // A stack across repositories: each one's name over
                            // its part, with what that part waits on.
                            if let Some(repo) = layer["repo"].as_str()
                                && repo_was != Some(repo)
                            {
                                repo_was = Some(repo);
                                let waits = layer["waits_on"]
                                    .as_str()
                                    .map(|w| format!(", waits on {w}"))
                                    .unwrap_or_default();
                                say(format!("  {repo}{waits}"));
                            }
                            let at = layer["position"].as_u64().unwrap_or(0);
                            let number = layer["review"]
                                .as_u64()
                                .map(|n| format!("#{n}"))
                                .unwrap_or_else(|| "  ".into());
                            let github = layer["pr"].as_u64().map(|n| format!("  PR {n}")).unwrap_or_default();
                            let status = match (layer["decision"].as_str(), layer["pending"].as_u64()) {
                                (_, Some(n)) if n > 0 => format!("{n} pending"),
                                (Some("APPROVED"), _) => "Approved".into(),
                                (Some("CHANGES_REQUESTED"), _) => "Changes requested".into(),
                                (Some(_), _) => "Review required".into(),
                                _ => String::new(),
                            };
                            say(format!(
                                "{} {at}  {number:<4} {}{github}  {status}",
                                if at == here_at { ">" } else { " " },
                                layer["title"].as_str().unwrap_or_default(),
                            ));
                        }
                        say(format!("      {}", stack["trunk"].as_str().unwrap_or_default()));
                        if stack["repos"].as_u64().unwrap_or(1) > 1 {
                            say("Merge in order merges the lowest repository first and stops at the first that can't go.".to_string());
                        }
                    }
                }
                StackAction::Link { review, on } => {
                    let i = state.find(&review)?;
                    let (repo, pr) = lists::parse_ref(&on).ok_or_else(|| {
                        Error::new(format!(
                            "{on} isn't a pull request. Name it as owner/repo#12 or by its link on GitHub."
                        ))
                    })?;
                    let at = format!("{repo}#{pr}");
                    let r = &mut state.reviews[i];
                    if r.slug() == repo {
                        return Err(Error::new(format!(
                            "{at} is in #{}'s own repository, where its stack comes from its branches.",
                            r.number
                        )));
                    }
                    if !r.depends_on.contains(&at) {
                        r.depends_on.push(at.clone());
                    }
                    let number = r.number;
                    store.save(&state)?;
                    say(format!(
                        "#{number} waits on {at}. `rb stack view {number}` shows the stack."
                    ));
                }
                StackAction::Unlink { review, on } => {
                    let i = state.find(&review)?;
                    let r = &mut state.reviews[i];
                    let before = r.depends_on.len();
                    match on.as_deref().and_then(lists::parse_ref) {
                        Some((repo, pr)) => r.depends_on.retain(|d| *d != format!("{repo}#{pr}")),
                        None if on.is_none() => r.depends_on.clear(),
                        None => return Err(Error::new("Name the pull request as owner/repo#12.")),
                    }
                    let (number, gone) = (r.number, before - r.depends_on.len());
                    store.save(&state)?;
                    say(format!(
                        "Took {gone} link{} off #{number}. A Depends on line in its description still counts.",
                        if gone == 1 { "" } else { "s" }
                    ));
                }
                StackAction::Rebase { review } => {
                    let i = state.find(&review)?;
                    let out = lists::stack_action(&state, i, false)?;
                    say(format!(
                        "Rebased and pushed #{}'s stack.\n{}",
                        state.reviews[i].number,
                        out.trim()
                    ));
                }
                StackAction::Merge { review } => {
                    let i = state.find(&review)?;
                    let out = lists::stack_action(&state, i, true)?;
                    say(format!(
                        "Merged #{}'s stack up to it.\n{}",
                        state.reviews[i].number,
                        out.trim()
                    ));
                }
            }
        }
        Command::Ls { filter, session } => {
            let query = filter.join(" ");
            let kept = lists::filter(&state, &query);
            let mut rows = Vec::new();
            for (i, review) in state
                .reviews
                .iter()
                .enumerate()
                .filter(|(i, _)| kept.contains(i))
                .filter(|(_, r)| session.as_deref().is_none_or(|s| sessions::touched(r, s)))
            {
                let open = review::changes(review)
                    .map(|c| c.iter().filter(|c| !c.seen).count())
                    .ok();
                rows.push((i, review, open));
            }
            if json {
                let list: Vec<_> = rows
                    .iter()
                    .map(|(i, review, open)| {
                        let mut about = review::about(review);
                        lists::describe(&state, *i, &mut about);
                        about["open"] = json!(open);
                        about
                    })
                    .collect();
                say(pretty(&json!({ "reviews": list })));
            } else if rows.is_empty() && !query.trim().is_empty() {
                say(format!("No reviews match {query}."));
            } else if rows.is_empty() {
                say("No reviews. `rb pr owner/repo#12` checks a pull request out; `rb submit` opens one from this branch.".into());
            } else {
                for (_, review, open) in rows {
                    let title = review.title.as_deref().map(|t| format!("  {t}")).unwrap_or_default();
                    let open = open.map_or("gone".to_string(), files);
                    let mut marks = vec![match review.kind() {
                        store::ReviewKind::Own => "self".to_string(),
                        store::ReviewKind::External => "external".to_string(),
                    }];
                    if review.status() != rb_query::Status::Open {
                        marks.push(review.status().word().to_string());
                    }
                    if review.pending() > 0 {
                        marks.push(format!("{} pending", review.pending()));
                    }
                    marks.extend(review.tags.iter().map(|t| rb_query::tag_word(&t.key, &t.value)));
                    say(format!(
                        "#{} {}{title}\n  {}\n  {} to review, in {}",
                        review.number,
                        review.name,
                        marks.join("  "),
                        open,
                        review.path.display()
                    ));
                    if let Some(note) = &review.kb {
                        say(format!("  Knowledge Base note: {note}"));
                    }
                }
            }
        }
        Command::Path { review } => {
            let i = state.find(&review)?;
            say(state.reviews[i].path.display().to_string());
        }
        Command::Rm { reviews, all } => {
            let names: Vec<String> = if all {
                state.reviews.iter().map(|r| r.name.clone()).collect()
            } else {
                let picked: Result<Vec<usize>, Error> = reviews.iter().map(|r| state.find(r)).collect();
                picked?.into_iter().map(|i| state.reviews[i].name.clone()).collect()
            };
            for name in &names {
                if let Some(i) = state.reviews.iter().position(|r| &r.name == name) {
                    review::remove(&store, &mut state, i)?;
                    store.save(&state)?;
                }
            }
            if json {
                say(pretty(&json!({ "removed": names })));
            } else {
                say(format!(
                    "Removed {}.",
                    if names.is_empty() {
                        "nothing".into()
                    } else {
                        names.join(", ")
                    }
                ));
            }
        }
        Command::Mcp
        | Command::Names
        | Command::UhIndex { .. }
        | Command::Web { .. }
        | Command::Install { .. }
        | Command::Uninstall { .. }
        | Command::Remote { .. }
        | Command::Config { .. }
        | Command::Ssh(_) => {
            unreachable!("handled above")
        }
    }
    Ok(())
}

/// A file and line, as src/main.rs:12, or lines, as src/main.rs:12-18.
fn lines_at(at: &str) -> Result<(String, Option<u32>, u32), Error> {
    at.rsplit_once(':')
        .and_then(|(p, l)| {
            let (from, line) = match l.split_once('-') {
                Some((a, b)) => (Some(a.trim().parse::<u32>().ok()?), b.trim().parse::<u32>().ok()?),
                None => (None, l.parse::<u32>().ok()?),
            };
            Some((p.to_string(), from, line))
        })
        .ok_or_else(|| {
            Error::new(format!(
                "{at} isn't a file and line, like src/main.rs:12, or lines, like src/main.rs:12-18."
            ))
        })
}

/// What `rb install` did, a line each; fails when nothing it was asked
/// for could be done.
fn report(json: bool, steps: Vec<install::Step>) -> Result<(), Error> {
    if json {
        println!("{}", pretty(&json!({ "steps": steps })));
    } else {
        for step in &steps {
            let mark = match step.outcome {
                install::Outcome::Done => "✓",
                install::Outcome::Skipped => "-",
                install::Outcome::Failed => "✗",
            };
            println!("{mark} {}", step.what);
        }
    }
    let failed = steps.iter().any(|s| s.outcome == install::Outcome::Failed);
    if failed {
        return Err(Error::new("some of it didn't install; see above"));
    }
    Ok(())
}

/// The review `--in` names, or the one the current folder is in.
fn pick(state: &store::State, named: Option<&str>, here: &std::path::Path) -> Result<usize, Error> {
    match named {
        Some(name) => state.find(name),
        None => state.containing(here).ok_or_else(|| {
            Error::new(format!(
                "{} isn't in a review. Name one with --in, or see `rb ls`.",
                here.display()
            ))
        }),
    }
}

/// The review a file named on the command line is in: the one the file
/// is in, or the one the current folder is in.
fn pick_for(state: &store::State, file: &str, here: &std::path::Path) -> Result<usize, Error> {
    let full = here.join(file);
    if let Some(i) = full.parent().and_then(|p| state.containing(p)) {
        return Ok(i);
    }
    pick(state, None, here)
}

fn plural_comments(n: usize) -> String {
    if n == 1 {
        "1 comment".into()
    } else {
        format!("{n} comments")
    }
}

/// Where a pull request sits in its stack, from 1 at the bottom.
fn layer_position(stack: &store::Stack, pr: u64) -> usize {
    stack.layers.iter().position(|l| l.pr == pr).map_or(0, |p| p + 1)
}

fn files(n: usize) -> String {
    if n == 1 { "1 file".into() } else { format!("{n} files") }
}

fn pretty(value: &serde_json::Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

fn open_in_code(path: &std::path::Path) {
    let opened = std::process::Command::new("code")
        .arg("--new-window")
        .arg(path)
        .status();
    if !opened.is_ok_and(|s| s.success()) {
        eprintln!("rb: couldn't run `code`; open {} yourself", path.display());
    }
}

/// A comment's text from the command line: its words, or stdin when it's
/// `-`, so Markdown with line breaks and code blocks comes through whole.
fn words(text: Vec<String>, given: Option<&str>) -> Result<String, Error> {
    if text.len() == 1 && text[0] == "-" {
        if let Some(given) = given {
            return Ok(given.to_string());
        }
        let mut read = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut read)
            .map_err(|e| Error::new(format!("Couldn't read stdin: {e}")))?;
        return Ok(read);
    }
    Ok(text.join(" "))
}
