use kb_core::layers::Layer;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use kb_core::Status;
use serde::{Deserialize, Serialize};

use crate::skills::Agent;

/// Knowledge Base: markdown notes with status, links, a tree and full history.
///
/// Every command takes `--json` for output that scripts and agents can parse,
/// and never prompts. Exit codes: 0 ok, 1 other error, 2 not found,
/// 3 ambiguous, 4 invalid input, 5 refused.
#[derive(Debug, Clone, Parser, Serialize, Deserialize)]
#[command(name = "kb", version, propagate_version = true)]
pub(crate) struct Cli {
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    pub(crate) json: bool,

    /// Record changes as this agent, as `agent:<name> via cli:<machine>`.
    #[arg(long, global = true, env = "KB_AGENT", value_name = "NAME")]
    pub(crate) agent: Option<String>,

    /// The vault to use: a folder, or a vault's name from `kb vaults`.
    /// Defaults to the vault containing the current folder, else the
    /// default vault.
    #[arg(long, global = true, env = "KB_VAULT", value_name = "VAULT")]
    pub(crate) vault: Option<String>,

    /// Show what would change, as a diff, and change nothing.
    #[arg(long, global = true)]
    pub(crate) dry_run: bool,

    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Debug, Clone, Subcommand, Serialize, Deserialize)]
pub(crate) enum Command {
    /// Make a folder a vault (a `.kb/` folder and a git repository).
    Init {
        /// The folder. Defaults to the current folder.
        path: Option<PathBuf>,
    },
    /// Show who changes are recorded as, and which vault is in use.
    Whoami,
    /// Create a note.
    New(NewArgs),
    /// Show a note: its frontmatter, body, links and backlinks.
    Show {
        note: String,
        /// Show the note as it was at this commit.
        #[arg(long, value_name = "COMMIT")]
        at: Option<String>,
    },
    /// List notes, optionally filtered. Archived notes show only with
    /// --status archived.
    Ls {
        #[arg(long)]
        status: Option<Status>,
        #[arg(long = "type", value_name = "TYPE")]
        kind: Option<String>,
        #[arg(long)]
        tag: Option<String>,
        /// Only notes with a due date, soonest first.
        #[arg(long)]
        due: bool,
    },
    /// Search titles, tags and bodies. Every word must match.
    Find {
        #[arg(required = true)]
        words: Vec<String>,
    },
    /// Change a note's body.
    #[command(subcommand)]
    Note(NoteCommand),
    /// Set a note's status.
    #[command(subcommand)]
    Status(StatusCommand),
    /// Show, set or clear the day a note is due.
    ///
    /// The date can be YYYY-MM-DD, today, tomorrow, a weekday like fri (the
    /// next one), or +3d or +2w from today. A due date is optional.
    Due {
        note: String,
        /// The day it's due. Leave it out to see the date the note has.
        #[arg(conflicts_with = "clear")]
        date: Option<String>,
        /// Take the due date away.
        #[arg(long)]
        clear: bool,
    },
    /// Archive a note: it leaves the tree, the board and the graph, and
    /// can't be changed until it's unarchived. Every note under it has to
    /// be archived first.
    Archive { note: String },
    /// Take a note out of the archive, back to the status it had before.
    Unarchive { note: String },
    /// Compact part of a note into a pill: with `--text` or `--lines`, any
    /// run of text, a few words or whole lines, moves out of the note and
    /// is kept aside, and a pill like `{{compacted:a3f9c2|summary}}` takes
    /// its place, inside the sentence or on a line of its own. With
    /// neither, everything so far is compacted into a pill at the bottom
    /// of the note. `kb expand` reads what's behind a pill, and
    /// `kb uncompact` puts it back exactly.
    #[command(alias = "fold")]
    Compact {
        note: String,
        /// What the pill says: what the compacted text held, such as
        /// decisions, numbers and open questions. `-` reads it from stdin.
        /// Without it the pill says the text's first words.
        #[arg(long, short)]
        summary: Option<String>,
        /// Compact this exact text of the body where it is. It has to be
        /// in the note once, or say which time with `--occurrence`.
        #[arg(long, conflicts_with = "lines")]
        text: Option<String>,
        /// Which time `--text` is in the note, from 1.
        #[arg(long, value_name = "N", requires = "text")]
        occurrence: Option<usize>,
        /// Compact whole lines of the body where they are, like `4-9` or
        /// `7`, counting from 1 at the body's first line after the
        /// frontmatter.
        #[arg(long, value_name = "A-B", value_parser = parse_lines)]
        lines: Option<(usize, usize)>,
    },
    /// Print the text behind a pill, by its id or its label. Pills inside
    /// it stay closed: expand them one at a time.
    #[command(alias = "open")]
    Expand {
        note: String,
        #[arg(value_name = "PILL")]
        pill: String,
    },
    /// Put a pill's text back where the pill is, by its id or its label.
    #[command(alias = "unfold")]
    Uncompact {
        note: String,
        #[arg(value_name = "PILL")]
        pill: String,
    },
    /// Add or remove tags.
    #[command(subcommand)]
    Tag(TagCommand),
    /// A note's optional to-do list, kept as `- [ ]` lines under `## Todo`
    /// in its text. Items are numbered from 1.
    #[command(subcommand)]
    Todo(TodoCommand),
    /// Link one note to another: an edge in the graph, written in the
    /// note's text as `- [[Other]]` (or `- label:: [[Other]]`) under
    /// `## Links`. Any `[[wikilink]]` in a note's text is a link too.
    Link {
        from: String,
        to: String,
        /// What the edge means, such as "blocked by".
        #[arg(long)]
        label: Option<String>,
    },
    /// Move the links older vaults keep in each note's frontmatter `links:`
    /// list into the note's text, as `[[wikilinks]]` under `## Links`.
    MoveLinks,
    /// Remove links from one note to another. With --label, only that one.
    Unlink {
        from: String,
        to: String,
        #[arg(long)]
        label: Option<String>,
    },
    /// Attach files or web links to a note, such as a diff, a screenshot,
    /// a log or a pull request. The note shows each one: a preview for a
    /// diff or an image, a chip for anything else. A link (anything that
    /// starts with https:// or http://) is only listed with the note unless
    /// you add --link.
    Attach {
        note: String,
        /// The files or links, or `-` to read one file from stdin (with
        /// --name).
        #[arg(required = true, value_name = "FILE_OR_URL")]
        files: Vec<PathBuf>,
        /// Attach it under this name instead of the file's own.
        #[arg(long)]
        name: Option<String>,
        /// Mention it in the note as a chip, `[[name]]`, instead of a preview.
        #[arg(long, conflicts_with = "no_mention")]
        link: bool,
        /// Leave the note's text as it is; only list the file with the note.
        #[arg(long)]
        no_mention: bool,
    },
    /// Remove attached files or links, and the note's mentions of them, in
    /// one change. It asks nothing first: history keeps every file, so
    /// `kb undo` or `kb restore` brings them back.
    Detach {
        note: String,
        /// The attachments' names, or a link's address.
        #[arg(required_unless_present_any = ["all", "links"], value_name = "NAME_OR_URL")]
        names: Vec<String>,
        /// Remove every attachment.
        #[arg(long, conflicts_with = "links")]
        all: bool,
        /// Remove every link, and keep the files.
        #[arg(long)]
        links: bool,
    },
    /// List a note's attached files, or write one out with its name.
    Attachments {
        note: String,
        /// The file to write out, to stdout or --out.
        name: Option<String>,
        #[arg(long, short, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Put a note under a parent in the tree.
    Move {
        note: String,
        /// The parent note, or `none` for the top level.
        #[arg(long, required = true)]
        parent: String,
    },
    /// Set or remove metadata fields.
    #[command(subcommand)]
    Meta(MetaCommand),
    /// Move a note's file to another path in the vault.
    Rename {
        note: String,
        /// The new path, such as `archive/old-plan.md`.
        path: String,
    },
    /// Delete a note. It stays in history. Agents can't delete.
    Delete { note: String },
    /// List commits, for the vault or one note.
    Log {
        note: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Show what changed in a note since a commit, or in its last commit.
    /// With --attachment, an attached file as a diff: a .diff or .patch as
    /// it is, a code file's change, or a GitHub pull request's diff
    /// (fetched once, with GH_TOKEN or GITHUB_TOKEN for a private one, and
    /// read from the vault's cache after).
    Diff {
        note: String,
        #[arg(long, value_name = "COMMIT")]
        at: Option<String>,
        /// An attachment's name, or a pull request as `owner/repo #12`.
        #[arg(long, value_name = "NAME")]
        attachment: Option<String>,
        /// Fetch a pull request's diff again rather than read the cache.
        #[arg(long, requires = "attachment")]
        refresh: bool,
    },
    /// Bring back a note as it was at a commit, as a new commit.
    Restore {
        note: String,
        #[arg(long, required = true, value_name = "COMMIT")]
        at: String,
    },
    /// Revert your most recent change, or the commit you name, as a new
    /// commit.
    Undo {
        /// A commit to revert, whoever made it.
        #[arg(value_name = "COMMIT")]
        commit: Option<String>,
    },
    /// The vault's link graph, or the part around one note.
    Graph {
        note: Option<String>,
        /// How many links away from the note to include.
        #[arg(long, default_value_t = 1)]
        depth: usize,
    },
    /// The parent tree shown in the sidebar.
    Tree,
    /// The event log, for the vault or one note.
    Events { note: Option<String> },
    /// Hand work off: a dated "Where I left off" entry on its note, made in
    /// work/ if there's none yet.
    ///
    /// Active work goes back to todo so someone picks it up, and a note in
    /// any other status keeps it, unless --status says otherwise. `kb
    /// shelve` is its older name.
    #[command(alias = "shelve")]
    Handoff(HandoffArgs),
    /// Pick up handed-off work: the note, its newest handoff, links and open comments. Sets it active.
    Resume { note: String },
    /// Comment threads on notes.
    #[command(subcommand)]
    Comments(CommentsCommand),
    /// Commit edits made to the vault outside kb.
    Sync,
    /// Install kb for your coding agents: a plugin for Claude Code, Copilot CLI and Antigravity, skills for Codex.
    ///
    /// Without --for, installs for every agent set up on this computer.
    /// Running it again updates what it installed and keeps your edits.
    InstallSkills(InstallSkillsArgs),
    /// The vaults this computer knows, by name: the global store the app
    /// and the CLI share. Every vault kb opens is added.
    Vaults {
        #[command(subcommand)]
        command: Option<VaultsCommand>,
    },
    /// Settings for every vault on this computer: `kb config` lists them,
    /// `kb config todos off` switches to-do lists off.
    Config {
        /// The setting: todos or plugin.
        key: Option<String>,
        /// on or off.
        value: Option<String>,
    },
    /// Turn the kb plugin off or on for every coding agent on this
    /// computer, in one step: `kb plugin off`. Off takes its skills out of
    /// the agents and stops its hook; on puts them back. With no word, says
    /// which it is. On another computer: `kb ssh <host> plugin off`.
    Plugin {
        /// on, off, or nothing to see which.
        state: Option<PluginState>,
    },
    /// Memory: facts that you and your agents can recall, and a history of
    /// what agents did. Each is off until you turn it on for a vault, with
    /// `kb memory on` and `kb memory on history`.
    ///
    /// With no word, says what's on in the vault that agents here save to.
    /// The facts are files in the vault's `.kb/memory/`, so they have
    /// history and `kb undo` works.
    Memory {
        #[command(subcommand)]
        command: Option<MemoryCommand>,
    },
    /// Save a fact: a rule, a decision, a fix, a dead end or a gotcha.
    Remember(RememberArgs),
    /// Find the facts that bear on some words, an error or a question.
    ///
    /// Looks at the facts about the repository you're in and those that
    /// apply everywhere, and says nothing when none fits.
    Recall(RecallArgs),
    /// What your agents did: `kb history infra bugs last week`. Off until
    /// you turn it on with `kb memory on history`.
    ///
    /// Give it words, a day, a ticket or a topic. Asked for bugs, errors or
    /// failures it lists those, the same one on different days as one;
    /// asked for tickets it lists tickets. Answers come only from the
    /// records in the vault's `.kb/sessions/`, which kb writes from each
    /// session's own file: no model sums anything up.
    ///
    /// `kb history import` records the sessions already on this computer.
    History(HistoryArgs),
    /// Use this computer's vault from another one over SSH.
    ///
    /// Puts a kb that fits the other computer there (in ~/.local/bin),
    /// shares this vault's server with it through the SSH connection, and
    /// makes it the default vault there. Then every kb command and agent on
    /// that computer reads and writes this vault, as many sessions as you
    /// like. With a command after the host, runs that kb command there
    /// instead of opening a shell: `kb ssh devbox plugin off`.
    Ssh(SshArgs),
    /// The kb skills: install, uninstall, status, show.
    #[command(subcommand)]
    Skill(SkillCommand),
    /// Open the vault in a browser: the web app and its JSON API.
    ///
    /// Prints a link with a one-time access token. The server listens on
    /// this computer only unless you pass --host. `kb serve start` (or
    /// --background) keeps it running after you close the terminal; `kb
    /// serve status`, `logs` and `stop` look after it.
    Serve(ServeCmd),
    /// Serve the vault to agents over the Model Context Protocol, on stdin
    /// and stdout. Agents read the tree and change it with tools, and each
    /// change is a commit under their name that History can undo.
    Mcp,
    /// Hooks for coding agents, which the kb plugin sets up.
    #[command(subcommand)]
    Hook(HookCommand),
}

#[derive(Debug, Clone, Subcommand, Serialize, Deserialize)]
pub(crate) enum HookCommand {
    /// Claude Code's Stop hook. Reads the hook's JSON on stdin; if the agent
    /// read a note this turn and wrote nothing back, prints a decision that
    /// has it update the notes before it finishes. Asks once per turn. With
    /// history on, brings the session's record up to date too.
    Stop,
    /// Claude Code's SessionStart hook: tells the agent which parts of
    /// memory are on and how to use them. Says nothing when none is.
    Start,
    /// Claude Code's SessionEnd hook: with history on, saves the session's
    /// record.
    End,
    /// Claude Code's UserPromptSubmit hook: with history and speak on, tells
    /// the agent of an earlier session that the prompt picks up.
    Prompt,
}

#[derive(Debug, Clone, Args, Serialize, Deserialize)]
pub(crate) struct InstallSkillsArgs {
    /// The agents to install for. Repeat for more than one.
    #[arg(long = "for", value_name = "AGENT")]
    pub(crate) agents: Vec<Agent>,
    /// Put the skills in this repository's skill folders instead of a plugin in your home folder.
    #[arg(long, value_name = "DIR")]
    pub(crate) project: Option<PathBuf>,
    /// With --project, replace copies you've edited.
    #[arg(long)]
    pub(crate) force: bool,
    /// How agents use kb: skills (the knowledge-base plugin and its skills, which use
    /// the kb CLI), mcp (kb's MCP server, and no plugin) or both. The other
    /// way is taken out, and later installs keep it. skills by default.
    #[arg(long, value_name = "MODE")]
    pub(crate) mode: Option<agent_setup::Mode>,
}

#[derive(Debug, Clone, Subcommand, Serialize, Deserialize)]
pub(crate) enum SkillCommand {
    /// Install or update kb for your coding agents; the same as `kb install-skills`.
    Install(InstallSkillsArgs),
    /// Remove the skills kb installed. Without --for, from every agent.
    Uninstall {
        #[arg(long = "for", value_name = "AGENT")]
        agents: Vec<Agent>,
        #[arg(long, value_name = "DIR")]
        project: Option<PathBuf>,
    },
    /// Show where kb is installed, and whether it's up to date.
    Status {
        #[arg(long, value_name = "DIR")]
        project: Option<PathBuf>,
    },
    /// Print a skill's SKILL.md.
    Show {
        /// kb, kb-push, kb-pull, kb-design-review, kb-comments, kb-capture,
        /// kb-goal, kb-child, kb-handoff or kb-compact.
        name: String,
    },
}

#[derive(Debug, Clone, Args, Serialize, Deserialize)]
pub(crate) struct NewArgs {
    pub(crate) title: String,
    #[arg(long = "type", value_name = "TYPE")]
    pub(crate) kind: Option<String>,
    #[arg(long)]
    pub(crate) status: Option<Status>,
    #[arg(long = "tag")]
    pub(crate) tags: Vec<String>,
    /// Folder for the file, such as `work`.
    #[arg(long)]
    pub(crate) folder: Option<String>,
    #[arg(long)]
    pub(crate) parent: Option<String>,
    #[arg(long = "link")]
    pub(crate) links: Vec<String>,
    /// The body, or `-` to read it from stdin.
    #[arg(long)]
    pub(crate) body: Option<String>,
    /// The day it's due: YYYY-MM-DD, today, tomorrow, a weekday, or +3d.
    #[arg(long)]
    pub(crate) due: Option<String>,
}

#[derive(Debug, Clone, Subcommand, Serialize, Deserialize)]
pub(crate) enum NoteCommand {
    /// Add text under a `##` section, creating the section if needed.
    Append {
        note: String,
        #[arg(long, required = true)]
        section: String,
        /// The text, or `-` to read it from stdin.
        #[arg(long, required = true)]
        body: String,
    },
    /// Replace the whole file, frontmatter included. The note keeps its id.
    Write {
        note: String,
        /// The new markdown, or `-` to read it from stdin.
        #[arg(long, required = true)]
        body: String,
    },
}

#[derive(Debug, Clone, Subcommand, Serialize, Deserialize)]
pub(crate) enum StatusCommand {
    /// Set the status: todo, active, shelved, blocked, done or archived.
    Set {
        note: String,
        status: Status,
        #[arg(long)]
        reason: Option<String>,
    },
}

#[derive(Debug, Clone, Subcommand, Serialize, Deserialize)]
pub(crate) enum TodoCommand {
    /// List a note's to-dos.
    #[command(alias = "list")]
    Ls { note: String },
    /// Add a to-do to the end of the list.
    Add {
        note: String,
        #[arg(required = true)]
        text: Vec<String>,
    },
    /// Tick a to-do.
    Done { note: String, number: usize },
    /// Untick a to-do.
    Undo { note: String, number: usize },
    /// Take a to-do off the list.
    #[command(alias = "remove")]
    Rm { note: String, number: usize },
    /// Squash the ticked to-dos into one pill at the top of the list, with
    /// any compacted before; `kb expand` reads them.
    Compact { note: String },
}

#[derive(Debug, Clone, Subcommand, Serialize, Deserialize)]
pub(crate) enum VaultsCommand {
    /// List the known vaults, the one used last first.
    #[command(alias = "list")]
    Ls,
    /// Add a vault: a folder (made a vault if it isn't one), or another
    /// computer's `kb serve` by its address, such as http://devbox:7777.
    Add {
        /// A folder, or a server's address.
        location: String,
        /// Its name. Defaults to the folder's name or the server's host.
        #[arg(long)]
        name: Option<String>,
        /// A server's access token. `-` reads it from stdin, which keeps it
        /// out of the shell's history.
        #[arg(long, value_name = "TOKEN")]
        token: Option<String>,
        /// Make it the vault kb opens when none is named.
        #[arg(long)]
        default: bool,
    },
    /// Forget a vault. Its folder and notes stay.
    #[command(alias = "remove")]
    Rm { name: String },
    /// Give a vault another name.
    Rename { name: String, new_name: String },
    /// Set the vault kb opens outside any vault's folder. With no name,
    /// shows it.
    Default {
        name: Option<String>,
        /// Have no default: outside a vault's folder kb then needs --vault,
        /// and the app opens the vault used last.
        #[arg(long, conflicts_with = "name")]
        clear: bool,
    },
    /// Forget the vaults whose folders are gone.
    Prune,
}

#[derive(Debug, Clone, Subcommand, Serialize, Deserialize)]
pub(crate) enum TagCommand {
    Add {
        note: String,
        #[arg(required = true)]
        tags: Vec<String>,
    },
    #[command(alias = "remove")]
    Rm {
        note: String,
        #[arg(required = true)]
        tags: Vec<String>,
    },
}

#[derive(Debug, Clone, Subcommand, Serialize, Deserialize)]
pub(crate) enum MetaCommand {
    /// Set fields as `key=value`. An empty value removes the field.
    Set {
        note: String,
        #[arg(required = true, value_name = "KEY=VALUE")]
        fields: Vec<String>,
    },
    /// Remove fields.
    Unset {
        note: String,
        #[arg(required = true, value_name = "KEY")]
        keys: Vec<String>,
    },
}

#[derive(Debug, Clone, Args, Serialize, Deserialize)]
pub(crate) struct HandoffArgs {
    pub(crate) title: String,
    /// Two or three sentences: the goal and where it stands.
    #[arg(long, required = true)]
    pub(crate) summary: String,
    /// The one next step, as an instruction.
    #[arg(long)]
    pub(crate) next: Option<String>,
    #[arg(long = "tag")]
    pub(crate) tags: Vec<String>,
    #[arg(long)]
    pub(crate) parent: Option<String>,
    #[arg(long = "link")]
    pub(crate) links: Vec<String>,
    #[arg(long = "meta", value_name = "KEY=VALUE")]
    pub(crate) meta: Vec<String>,
    /// The type for a new note. Defaults to `work`.
    #[arg(long = "type", value_name = "TYPE")]
    pub(crate) kind: Option<String>,
    /// Details for the handoff, or `-` to read them from stdin.
    #[arg(long)]
    pub(crate) body: Option<String>,
    /// The status to leave the note in: todo, active, shelved, blocked or done.
    #[arg(long)]
    pub(crate) status: Option<Status>,
}

#[derive(Debug, Clone, Subcommand, Serialize, Deserialize)]
pub(crate) enum CommentsCommand {
    /// The threads on a note.
    List {
        note: String,
        /// Only threads that aren't resolved.
        #[arg(long)]
        open: bool,
    },
    /// One thread with its quote and replies.
    Show { thread: String },
    /// Start a thread on a passage of a note, or with --file and --line on
    /// lines of code in one of its attached diffs (see `kb diff --attachment`).
    Add {
        note: String,
        /// The exact text the comment is about.
        #[arg(long, required_unless_present = "file", conflicts_with = "file")]
        quote: Option<String>,
        /// A file in an attached diff, by its path or the end of it.
        #[arg(long, requires = "line")]
        file: Option<String>,
        /// The line, or lines as N-M, numbered as on --side.
        #[arg(long, value_name = "N[-M]", requires = "file")]
        line: Option<String>,
        /// Which side of the diff the lines are numbered on.
        #[arg(long, value_name = "old|new", default_value = "new", requires = "file")]
        side: String,
        /// The attachment the diff is in, when more than one shows the file.
        #[arg(long, value_name = "NAME", requires = "file")]
        attachment: Option<String>,
        /// The comment, or `-` to read it from stdin.
        #[arg(long, required = true)]
        body: String,
    },
    /// Reply to a thread.
    Reply {
        thread: String,
        #[arg(long, required = true)]
        body: String,
        /// Resolve the thread too.
        #[arg(long)]
        resolve: bool,
    },
    /// Resolve a thread.
    Resolve {
        thread: String,
        #[arg(long)]
        note: Option<String>,
    },
    /// Reopen a resolved thread.
    Reopen { thread: String },
    /// Everything that happened in a thread, oldest first.
    Log { thread: String },
}

#[derive(Debug, Clone, Args, Serialize, Deserialize)]
#[command(args_conflicts_with_subcommands = true)]
pub(crate) struct ServeCmd {
    #[command(subcommand)]
    pub(crate) command: Option<ServeCommand>,
    #[command(flatten)]
    pub(crate) args: ServeArgs,
}

#[derive(Debug, Clone, Subcommand, Serialize, Deserialize)]
pub(crate) enum ServeCommand {
    /// Start the server in the background, print its link and return. It
    /// keeps running after you close the terminal, until `kb serve stop`.
    Start(ServeArgs),
    /// Stop the vault's server, in the background or in another terminal.
    Stop,
    /// Whether the vault's server is running, and its link.
    Status,
    /// Print the background server's log.
    Logs {
        /// How many of the last lines to print.
        #[arg(long, short = 'n', default_value_t = 40)]
        lines: usize,
        /// Keep printing new lines as they're written, until Ctrl+C.
        #[arg(long, short)]
        follow: bool,
    },
}

#[derive(Debug, Clone, Args, Serialize, Deserialize)]
pub(crate) struct ServeArgs {
    /// Run in the background, as `kb serve start` does.
    #[arg(long, short = 'd')]
    pub(crate) background: bool,
    /// Set by `kb serve start` on the server it starts.
    #[arg(long, hide = true)]
    pub(crate) detached: bool,
    #[arg(long, default_value_t = 7420)]
    pub(crate) port: u16,
    /// Listen on this address instead of 127.0.0.1. Anyone who can reach
    /// it and has the token can read and change the vault.
    #[arg(long, value_name = "ADDRESS")]
    pub(crate) host: Option<String>,
    /// Use this access token instead of a random one.
    #[arg(long, env = "KB_SERVE_TOKEN", hide_env_values = true)]
    pub(crate) token: Option<String>,
    /// Record web edits as `human:<user>`. Defaults to your login name.
    #[arg(long)]
    pub(crate) user: Option<String>,
    /// Serve the web app from this folder instead of the built-in copy.
    #[arg(long, value_name = "DIR")]
    pub(crate) web_dir: Option<PathBuf>,
    /// Open the link in your browser.
    #[arg(long)]
    pub(crate) open: bool,
}

/// `A-B` or `A`, lines from 1.
fn parse_lines(value: &str) -> Result<(usize, usize), String> {
    let number = |s: &str| {
        s.trim()
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("\"{value}\" isn't lines like 4-9 or 7, counted from 1."))
    };
    let (first, last) = match value.split_once('-') {
        Some((a, b)) => (number(a)?, number(b)?),
        None => (number(value)?, number(value)?),
    };
    if first > last {
        return Err(format!("\"{value}\" ends before it starts."));
    }
    Ok((first, last))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum, Serialize, Deserialize)]
pub(crate) enum PluginState {
    On,
    Off,
}

#[derive(Debug, Clone, Subcommand, Serialize, Deserialize)]
pub(crate) enum MemoryCommand {
    /// Turn a part of memory on for one vault, on this computer: `lessons`
    /// (what `kb memory on` alone turns on), `history` or `speak`.
    ///
    /// Lessons are the facts you and your agents save. History is a short
    /// record of each agent session. Speak lets kb point an agent to an
    /// earlier session when your prompt picks one up. The vault is the one
    /// agents in this folder save to, or the one --vault names.
    On {
        layer: Option<Layer>,
        /// Turn history on though its records leave this computer.
        #[arg(long)]
        yes: bool,
    },
    /// Turn a part of memory off for a vault, or with no word, all of it.
    /// What's saved stays in the vault.
    Off { layer: Option<Layer> },
    /// Choose the vault that agents working in this folder save to, or
    /// `none` for them to save nothing.
    SaveTo {
        /// The vault's name, its folder or its server's address, or `none`.
        #[arg(required_unless_present = "forget")]
        vault: Option<String>,
        /// Another folder than this one.
        #[arg(long, value_name = "FOLDER", conflicts_with = "any")]
        folder: Option<PathBuf>,
        /// For every folder without a vault of its own.
        #[arg(long)]
        any: bool,
        /// Take the folder's choice away again.
        #[arg(long, conflicts_with = "vault")]
        forget: bool,
    },
    /// List what's remembered, newest first. Replaced facts show only with
    /// --state replaced.
    Ls {
        /// current, suggested, replaced or wrong.
        #[arg(long)]
        state: Option<kb_core::memory::State>,
        /// Only facts about this repository and those about everywhere.
        #[arg(long, value_name = "REPO")]
        repo: Option<String>,
    },
    /// Make a rule that an agent suggested a rule. Agents can't.
    Confirm { id: String },
    /// Mark a fact wrong: it's no longer recalled.
    Wrong {
        id: String,
        /// Why it's wrong.
        #[arg(long)]
        reason: Option<String>,
    },
    /// Delete every fact in this vault, as one change that `kb undo` takes
    /// back. Agents can't.
    Clear,
}

#[derive(Debug, Clone, Default, Args, Serialize, Deserialize)]
pub(crate) struct HistoryArgs {
    /// What to look for, such as `bazel bugs`, `SYNC-412` or `dec 19`. With
    /// nothing, the newest sessions.
    pub(crate) words: Vec<String>,
    /// Only this topic, such as infra, ci or tests. Repeat for more.
    #[arg(long)]
    pub(crate) topic: Vec<String>,
    /// List errors, the same one on different days as one.
    #[arg(long, conflicts_with = "tickets")]
    pub(crate) failures: bool,
    /// List tickets.
    #[arg(long)]
    pub(crate) tickets: bool,
    /// Only this day, or days: `dec 19`, `yesterday`, `last week`.
    #[arg(long)]
    pub(crate) day: Option<String>,
    /// Only from this day on.
    #[arg(long, conflicts_with = "day")]
    pub(crate) since: Option<String>,
    /// Only this agent's sessions, such as claude-code.
    #[arg(long = "by", value_name = "AGENT")]
    pub(crate) by: Option<String>,
    /// Only sessions in this repository, such as owner/name.
    #[arg(long, value_name = "REPO")]
    pub(crate) repo: Option<String>,
    /// The most to list.
    #[arg(long, default_value_t = crate::history::LIMIT)]
    pub(crate) limit: usize,
    /// Show one record whole.
    #[arg(long, value_name = "ID", conflicts_with_all = ["words", "delete"])]
    pub(crate) show: Option<String>,
    /// Take one record out of the vault. Agents can't.
    #[arg(long, value_name = "ID", conflicts_with = "words")]
    pub(crate) delete: Option<String>,
    /// With `import`, record them. Without it, only says what there is.
    #[arg(long)]
    pub(crate) yes: bool,
    /// Records from another computer, to keep.
    #[arg(skip)]
    #[serde(default)]
    pub(crate) keep: Vec<kb_core::sessions::Session>,
    /// Errors another computer asks about, by what makes them the same.
    #[arg(skip)]
    #[serde(default)]
    pub(crate) same: Vec<String>,
    /// A prompt typed on another computer, with its repository and session.
    #[arg(skip)]
    #[serde(default)]
    pub(crate) prompt: Option<(String, Option<String>, String)>,
}

#[derive(Debug, Clone, Args, Serialize, Deserialize)]
pub(crate) struct RememberArgs {
    /// The fact, in one statement of up to 280 characters. `-` reads stdin.
    pub(crate) fact: String,
    /// rule, decision, fix, dead-end or gotcha.
    #[arg(long)]
    pub(crate) kind: kb_core::memory::Kind,
    /// The repository it applies in, such as owner/name. Defaults to the
    /// one you're in, and without one, to everywhere.
    #[arg(long, value_name = "REPO", conflicts_with = "everywhere")]
    pub(crate) repo: Option<String>,
    /// It applies in every repository.
    #[arg(long)]
    pub(crate) everywhere: bool,
    /// Another word or name to find it by. Repeat for more.
    #[arg(long, value_name = "WORDS", allow_hyphen_values = true)]
    pub(crate) about: Vec<String>,
    /// The note it comes from.
    #[arg(long)]
    pub(crate) note: Option<String>,
    /// The commit it was learned at. Defaults to the one checked out.
    #[arg(long)]
    pub(crate) commit: Option<String>,
    /// The code it's about, so recall can say if that changed: a path,
    /// path:7 or path:7-12. Repeat for more.
    #[arg(long, value_name = "PATH[:LINES]")]
    #[serde(default)]
    pub(crate) code: Vec<String>,
    /// Take the place of this fact.
    #[arg(long, value_name = "ID")]
    pub(crate) replaces: Option<String>,
    /// Save it though one much like it is there.
    #[arg(long)]
    pub(crate) new: bool,
    /// The code in `--code`, once it's been read.
    #[arg(skip)]
    #[serde(default)]
    pub(crate) cites: Vec<kb_core::memory::Cite>,
}

#[derive(Debug, Clone, Args, Serialize, Deserialize)]
pub(crate) struct RecallArgs {
    /// What it's about: words, a file's name, an error. `-` reads stdin.
    #[arg(required = true)]
    pub(crate) words: Vec<String>,
    /// The repository to recall for. Defaults to the one you're in, and
    /// without one, to all of them.
    #[arg(long, value_name = "REPO", conflicts_with = "all")]
    pub(crate) repo: Option<String>,
    /// Look at every repository's facts.
    #[arg(long)]
    pub(crate) all: bool,
    /// Only this kind: rule, decision, fix, dead-end or gotcha.
    #[arg(long)]
    pub(crate) kind: Option<kb_core::memory::Kind>,
    /// The most facts to show.
    #[arg(long, default_value_t = crate::memory::LIMIT)]
    pub(crate) limit: usize,
}

#[derive(Debug, Clone, Args, Serialize, Deserialize)]
pub(crate) struct SshArgs {
    /// The other computer, as you'd give it to ssh: a host, user@host or an
    /// alias from ~/.ssh/config.
    pub(crate) host: String,
    /// The kb command to run there, after `--` if it has options.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, value_name = "KB_ARGS")]
    pub(crate) command: Vec<String>,
    /// The port on the other computer that leads back to this vault.
    #[arg(long, default_value_t = 7787)]
    pub(crate) remote_port: u16,
    /// The vault's name there. Defaults to this vault's name.
    #[arg(long, value_name = "NAME")]
    pub(crate) name: Option<String>,
    /// Use this kb binary there instead of downloading the release that
    /// fits the other computer.
    #[arg(long, value_name = "FILE")]
    pub(crate) binary: Option<PathBuf>,
    /// Options for ssh, such as `--ssh-option "-p 2222"`. Split on spaces.
    #[arg(long = "ssh-option", value_name = "OPTIONS", allow_hyphen_values = true)]
    pub(crate) ssh_options: Vec<String>,
    /// Set the other computer up and keep the connection open in the
    /// background with no shell, until `kb ssh <host> --stop`.
    #[arg(long, conflicts_with = "stop")]
    pub(crate) detach: bool,
    /// Close a connection that --detach opened.
    #[arg(long)]
    pub(crate) stop: bool,
}
