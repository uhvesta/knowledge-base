//! review-base: pull requests checked out in the editor you already use.
//!
//! rb keeps one partial clone per repository and a git worktree per pull
//! request, so many reviews sit side by side and cost little. Each
//! checkout knows which files changed since its base; the VS Code and
//! Neovim plugins colour those files in the editor's own file tree.

mod git;
mod github;
mod install;
mod mcp;
mod review;
mod store;

use std::io::Write as _;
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
    #[command(subcommand)]
    command: Command,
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
    /// List the reviews.
    Ls,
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
    },
    /// Take out what `rb install` set up.
    Uninstall {
        #[arg(value_enum)]
        parts: Vec<install::Part>,
        #[arg(long = "editor", value_name = "COMMAND")]
        editors: Vec<String>,
    },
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
        Command::Mcp => return mcp::serve(),
        Command::Install {
            parts,
            editors,
            vsix,
            mode,
        } => {
            let options = install::Options {
                editors: editors.clone(),
                vsix: vsix.clone(),
                mode: *mode,
            };
            return report(cli.json, install::install(parts, &options)?);
        }
        Command::Uninstall { parts, editors } => {
            let options = install::Options {
                editors: editors.clone(),
                vsix: None,
                mode: None,
            };
            return report(cli.json, install::uninstall(parts, &options)?);
        }
        _ => {}
    }
    let store = Store::open()?;
    let mut state = store.load()?;
    let here = std::env::current_dir().map_err(|e| Error::new(e.to_string()))?;
    let mut out = std::io::stdout().lock();
    let mut say = |text: String| {
        let _ = writeln!(out, "{text}");
    };
    match cli.command {
        Command::Pr {
            pr,
            repo,
            remote,
            base,
            kb,
            no_deleted,
            code,
        } => {
            let wanted = Wanted {
                target: pr,
                repo,
                remote,
                base,
                kb,
                show_deleted: !no_deleted,
            };
            let i = review::checkout(&store, &mut state, wanted)?;
            store.save(&state)?;
            let review = &state.reviews[i];
            if code {
                open_in_code(&review.path);
            }
            if cli.json {
                let changes = review::changes(review)?;
                say(pretty(&review::status_json(review, &changes, false)));
            } else {
                if let Some(title) = &review.title {
                    eprintln!("rb: {}: {title}", review.name);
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
            if cli.json {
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
        Command::Status { path, all } => {
            let dir = path.unwrap_or_else(|| here.clone());
            let Some(i) = state.containing(&dir) else {
                if cli.json {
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
            if cli.json {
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
            if cli.json {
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
            let mut stdout = std::io::stdout().lock();
            stdout.write_all(&bytes).map_err(|e| Error::new(e.to_string()))?;
        }
        Command::Ls => {
            let mut rows = Vec::new();
            for review in &state.reviews {
                let open = review::changes(review)
                    .map(|c| c.iter().filter(|c| !c.seen).count())
                    .ok();
                rows.push((review, open));
            }
            if cli.json {
                let list: Vec<_> = rows
                    .iter()
                    .map(|(review, open)| {
                        let mut about = review::about(review);
                        about["open"] = json!(open);
                        about
                    })
                    .collect();
                say(pretty(&json!({ "reviews": list })));
            } else if rows.is_empty() {
                say("No reviews. `rb pr 12` checks pull request 12 out.".into());
            } else {
                for (review, open) in rows {
                    let title = review.title.as_deref().map(|t| format!("  {t}")).unwrap_or_default();
                    let open = open.map_or("gone".to_string(), files);
                    say(format!(
                        "{}{title}\n  {} to review, in {}",
                        review.name,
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
            if cli.json {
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
        Command::Mcp | Command::Install { .. } | Command::Uninstall { .. } => {
            unreachable!("handled above")
        }
    }
    Ok(())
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
