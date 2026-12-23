# Knowledge Base

Knowledge Base is an open source, personal knowledge base built on structured markdown files. It is designed to feel like a native app on macOS and iOS, with a web version too, and comes with a command line tool, `kb`.

Design proposal: [Knowledge Base app design](https://claude.ai/artifact/9tsYJ1APVTCLj6Cd6kuVpo)

## What it does

Knowledge Base is a structured markdown store, kept simple on purpose.

- **Markdown with metadata:** notes are plain markdown files with structured front matter, and Mermaid diagrams render inline.
- **Graph:** links between notes form a graph you can browse.
- **Status:** every file carries a status, so work in progress is easy to find.
- **History:** every change and event is recorded and can be looked back on.
- **Command line:** the `kb` CLI works with the same notes from a terminal.
- **Everywhere:** desktop (macOS first), mobile (iOS first) and web, and fast on all of them.

## Install

On macOS or Linux, with Homebrew.

Knowledge Base and its `kb` command:

```sh
brew install uhvesta/tap/kb                      # the CLI, with `kb serve` and `kb mcp`
brew install --cask uhvesta/tap/knowledge-base   # the desktop app, on macOS
kb install-skills                                # kb's plugin and skills for your coding agents
```

Agents use kb one of two ways: skills that teach them the `kb` CLI (the default), or kb's MCP server. `kb install-skills --mode mcp` swaps the plugin for the MCP server, `--mode skills` swaps back, and `--mode both` sets up both. The mode is kept, so later installs stay the same.

review-base, `rb`, for pull requests in VS Code and Neovim:

```sh
brew install uhvesta/tap/rb
rb install        # the VS Code extension, the Neovim plugin and rb's MCP server, for whichever are here
```

`rb install vscode`, `rb install nvim`, `rb install mcp` and `rb install skills` do one each, and `rb uninstall` takes them out. rb's MCP server is the default for agents; `rb install --mode skills` gives them a skill that teaches the `rb` CLI instead and takes the MCP server out, and `--mode both` sets up both. The mode is kept for later installs.

Both installers reach the agents they find: Claude Code, Codex, Copilot (the CLI, and Copilot's chat in VS Code through VS Code's `mcp.json`) and Antigravity (`~/.gemini/config/mcp_config.json`, which its editor and CLI share).

Without Homebrew, this installs `rb` and `kb` in `~/.local/bin` (checked against the release's checksums) and sets them up for your agents, on Linux or macOS. It works on a remote computer over SSH too; `| sh -s -- rb` installs only rb:

```sh
curl -fsSL https://raw.githubusercontent.com/uhvesta/knowledge-base/main/scripts/install.sh | sh
```

Remote mode lets agents on other computers use your main computer's reviews and vault over an SSH port forward: `rb ssh devbox --detach` and `kb ssh devbox --detach` set one up from here. [docs/remote.md](docs/remote.md) is the runbook, and the `remote-setup` skill walks you through it one step at a time.

Only the VS Code extension, with no `rb` yet:

```sh
curl -fsSLo /tmp/review-base.vsix https://github.com/uhvesta/knowledge-base/releases/latest/download/review-base.vsix && code --install-extension /tmp/review-base.vsix
```

Both MCP servers by hand, for Claude Code and Codex. `kb install-skills --mode mcp` and `rb install mcp` add them for you:

```sh
claude mcp add --scope user kb -- kb mcp
claude mcp add --scope user rb -- rb mcp
codex mcp add kb -- kb mcp
codex mcp add rb -- rb mcp
```

Any other agent takes them as stdio servers:

```json
{ "mcpServers": { "kb": { "command": "kb", "args": ["mcp"] }, "rb": { "command": "rb", "args": ["mcp"] } } }
```

The Neovim plugin also installs with lazy.nvim; see [editors/nvim](editors/nvim/README.md). To upgrade: `brew upgrade uhvesta/tap/kb uhvesta/tap/rb && rb install`, and `brew upgrade --cask uhvesta/tap/knowledge-base`. Windows downloads are on each release; see [Downloads](#downloads).

## Stack

- **Language:** Rust.
- **UI:** [gpui-fast](https://crates.io/crates/gpui-fast). The web app is the desktop app's own window, built to WebAssembly and drawn on a canvas.
- **Architecture:** [tca-rs](https://github.com/uhvesta/tca-rs), a Rust implementation of The Composable Architecture (TCA): state, actions, reducers and effects, composed per feature and tested end to end.

## Layout

- `crates/kb-core`: the vault itself (`knowledge-base-core`). Notes with frontmatter, statuses, links and backlinks, the parent tree, comments, handoffs, the git history and the event log.
- `crates/kb`: the `kb` command line tool, published as the `knowledge-base` crate (`cargo install knowledge-base` installs the `kb` binary).
- `crates/kb-app`: the app's window (`knowledge-base-app`), built with GPUI on tca-rust, and the desktop app around it.
- `crates/kb-server`: `kb serve`, the web server and JSON API (`knowledge-base-server`).
- `crates/kb-web`: the same window in the browser (`knowledge-base-web`), reading the vault through `kb serve`.

## How a vault works

A vault is a folder of markdown files in a git repository, with a `.kb/` folder beside them.

- **Notes** have YAML frontmatter (`id`, `title`, `type`, `status`, `tags`, `created`, `parent`, and `due` when the note has a due date) plus any other fields, which are the note's metadata.
- **Due dates** are optional. `kb due <note> <date>` sets one (`2027-01-15`, `today`, `tomorrow`, a weekday like `fri`, or `+3d` and `+2w` from today), `kb due <note> --clear` takes it away, `kb new --due` sets one as the note is made, and `kb ls --due` lists the notes that have one, soonest first.
- **Status** is one of `todo`, `active`, `shelved`, `blocked`, `done` or `archived`. Shelved means neat but not urgent: worth keeping, and nobody is working on it now. Paused work goes back to `todo`. An archived note is put away: it leaves the tree, the board, the graph, search and `kb ls`, shows only in the app's Archive, and can't be changed until `kb unarchive` brings it back to the status it had. A note is archived only after every note under it is archived, so nothing is left under a hidden parent. Notes from older versions that say `inbox` read as `todo`.
- **Links** are free edges between notes, drawn in the graph, and they live in the markdown as Obsidian keeps them: any `[[wikilink]]` or markdown link to a note in the body is a link. `kb link` (and the app's Add link…) writes a line under the note's `## Links` heading, `- [[Spike]]`, or with a label, `- blocked by:: [[Spike]]`. Vaults made before 0.2.9 kept links in a frontmatter `links:` list; those still count, and `kb move-links` moves them into the text.
- **Compacting:** like compacting a chat. Any run of text in a note, a few words inside a sentence, a few lines or a whole part, moves out of the note and is kept aside in the vault, and a pill such as `{{compacted:a3f9c2|Run 1: B was 12% faster}}` takes its place right where the text was. Compacting everything so far puts the pill at the bottom of the note instead, so new writing starts below it. Move a pill anywhere, even into a sentence. Compacting takes the pills inside along, so pills nest. `kb show` never opens a pill: agents run `kb expand <note> <pill>` on purpose, one level at a time. `kb compact <note> --text "<exact text>"` (with `--occurrence N` when it's there more than once) or `--lines A-B` compacts a run of text in place, `kb compact <note> --summary "..."` with neither compacts everything so far, and `kb uncompact <note> <pill>` puts the text back exactly where the pill is.
- **To-dos:** any note can carry an optional checklist, kept as `- [ ]` lines under its `## Todo` heading. `kb todo add`, `done`, `undo` and `rm` change it, and the app ticks it from the inspector. `kb todo compact` squashes the finished ones into one pill, such as `{{compacted:a3f9c2|4 done to-dos}}`, at the top of the list; later to-dos go after it, and compacting again folds the old pill into the new one.
- **The tree** comes from each note's one `parent:` field, and is separate from folders on disk. A parent that would make a loop is refused.
- **History:** every change is a git commit with an `Actor:` trailer (`cli:<machine>`, or `agent:<name> via cli:<machine>`) and a line in `.kb/events/`.
- **Comments** are threads on a quoted passage, kept in `.kb/comments/`. A thread can also sit on lines of code in an attached diff, with the file, the side (old or new) and the lines (`kb comments add <note> --file src/sync.rs --line 10-12 --body …`).
- **Attachments** are files kept with a note in `.kb/attachments/<note id>/`: a diff, a screenshot, a log, or a web link such as a pull request, which is a small `.url` file. A GitHub pull request reads as `owner/repo #142`. `kb diff <note> --attachment <name>` shows a patch, a code file's last change or a pull request's diff; a pull request's diff is fetched once (with `GH_TOKEN` or `GITHUB_TOKEN` for a private repository) and kept in `.kb/cache/pulls/`. Removing one is a commit like any other, so undoing it, or restoring an earlier version, brings the file back.
- **Agent limits** live in `.kb/agents.yaml`. Agents can't delete notes, and can be kept out of folders with `deny_paths`.

## Using `kb`

```sh
kb init                                   # make the current folder a vault
kb new "Sync engine design" --type project --tag sync
kb link "Sync conflict" "Spike" --label "blocked by"   # - blocked by:: [[Spike]] under ## Links
kb todo add "Sync conflict" "Write the merge test"
kb todo done "Sync conflict" 1
kb todo compact "Sync conflict"      # finished to-dos into one pill at the top of the list
kb compact "Sync conflict" --lines 12-30 --summary "Run 1: B was 12% faster; superseded by Run 3."
kb compact "Sync conflict" --text "tried three cache layouts first" --summary "Cache layouts tried"
kb expand "Sync conflict" "B was 12% faster; superseded by Run 3."
kb move "Sync conflict" --parent "Sync engine design"
kb status set "Sync conflict" active
kb due "Sync conflict" fri
kb find sync --json
kb show "Sync engine design" --json      # body, frontmatter, links, backlinks
kb log "Sync engine design"
kb undo                                   # revert your last change
kb undo 4e1c9a2                           # or one commit, whoever made it
```

Every command takes `--json`, `--vault <path or name>` (or `KB_VAULT`), `--agent <name>` (or `KB_AGENT`) and `--dry-run`, and never prompts. A note can be named by its title, a unique part of the title, its path or its id. Exit codes are 0 for success, 2 not found, 3 ambiguous, 4 invalid input, 5 refused, and 1 for anything else. `kb --help` lists every command.

### Your vaults

Every vault `kb` or the app opens is added to a small store this computer keeps (a SQLite file in the app's folder: `~/Library/Application Support/Knowledge Base` on macOS, `~/.config/knowledge-base` on Linux, or `KB_HOME`), which the CLI and the desktop app share. Name a vault with `--vault notes` instead of its folder, and set a default so `kb` works from any folder:

```sh
kb vaults                                 # the vaults this computer knows, the one used last first
kb vaults add ~/notes --name notes --default
kb vaults default work                    # kb opens "work" outside any vault's folder
kb vaults rename notes personal
kb vaults rm old-notes                    # forget it; its folder stays
kb vaults prune                           # forget the ones whose folders are gone
```

Inside a vault's folder `kb` uses that vault. Outside one it uses the default, and with none set it asks for `--vault`; the app opens the default, else the vault used last.

A vault can also be another computer's: `kb vaults add http://devbox:7777 --token -` reads that `kb serve`'s token from stdin, and every command then runs against it over HTTP. Bodies over 1 KiB are compressed both ways, with lz4 up to 256 KiB and zstd above that. Commands about this computer itself, such as `kb init`, `kb serve` and `kb install-skills`, stay local.

### Settings and the plugin switch

`kb config` holds settings for every vault on this computer. `kb config todos off` hides to-do lists everywhere (the CLI, the app and the web app) and refuses `kb todo` changes; the lists stay in the notes, and `kb config todos on` brings them back. The app's palette has the same switch: **Turn off to-do lists**.

`kb plugin off` turns the kb plugin off for every coding agent on this computer in one step: it takes the skills out of the agents and stops the Stop hook. `kb plugin on` puts them back, and `kb plugin` says which it is.

### Memory

Memory is optional. It has three parts, each off until you turn it on, for one vault at a time:

- **Lessons:** short facts that you and your agents can recall later: rules, decisions, fixes, dead ends and gotchas.
- **History:** a short record of each agent session, so you can ask what was done and what broke.
- **Speak up:** kb points the agent to an earlier session when your prompt picks one up.

```bash
kb memory                         # what's on, for the vault agents here save to
kb memory on                      # lessons
kb memory on history              # says where its records will go first
kb memory on speak                # needs history
kb memory off history             # what's saved stays in the vault
```

In the desktop app, **Memory settings…** in the palette has the same switches.

**Where agents save** goes by the folder they work in. In a vault's folder that's the vault, and elsewhere it's your default vault, unless you pick one. A choice holds for the folders inside it too:

```bash
cd ~/work && kb memory save-to Work     # agents in ~/work save to the vault Work
kb memory save-to none                  # agents here save nothing
kb memory save-to --any Notes           # every folder without a choice of its own
kb memory save-to --forget              # take this folder's choice away
```

A vault on another computer has a switch there too, and both have to be on.

#### Lessons

```bash
kb remember "The runner has no keychain, so sign on a Mac." --kind gotcha --code scripts/sign.sh:10-24
kb recall "why does signing fail on the runner"
kb memory ls                                      # what's remembered
kb memory wrong m_k3x9p1 --reason "It has one now."
```

- **A fact** is one statement of up to 280 characters. It applies in the repository you're in, or everywhere with `--everywhere`. Longer explanations stay in notes, which `--note` points to, and `--about` adds other words to find it by.
- **Recall** weighs the words a fact shares with your question, names and rare words most, and how much of the question they cover. It says what matched, and says nothing when nothing fits. It runs on your computer, with no model.
- **Code** that a fact cites with `--code` is checked when it's recalled, so you're told when it has changed since.
- **Agents** on `kb mcp` get `recall` and `remember` as tools while lessons are on, and don't see them while they're off. A rule from an agent is only a suggestion until you run `kb memory confirm <id>`.
- **It's all files:** each fact is a small markdown file in the vault's `.kb/memory/` and each change a commit, so `kb undo` works. Anything that looks like a password or a token is refused. `kb memory off` keeps the facts, and `kb memory clear` deletes them.

#### History

With `kb memory on history`, the kb plugin keeps a short record of each Claude Code session in the vault: what you asked, the commits, tickets and pull requests, and the errors commands gave. Other agents can read history but don't record theirs yet. Then ask:

```sh
kb history what was that infra ci bazel bug
kb history dec 19                 # what was done that day
kb history --failures --topic infra
kb history the jira tickets
kb history import                 # what older sessions there are to record
```

- **Answers come only from the records.** No model writes or sums up anything. When nothing fits, it says so and how far back history goes.
- **Agents** on `kb mcp` get a `past_sessions` tool while history is on, and Claude Code is told of `kb history` when a session starts, so you can ask in your own words.
- **Secrets are taken out** before a record is saved: tokens, keys, passwords after a word like "password". Records hold what you typed, though, so think of who can read the vault.
- **It's all files** in the vault's `.kb/sessions/`, and they go wherever the vault goes, which is why turning it on asks for `--yes` when the vault syncs to a remote. `kb log` and `kb undo` pass over them. `kb history --delete <id>` takes one out, though git keeps what was committed.
- **Errors that come back:** with lessons on too, when an error returns on another day and no fact covers it, the agent shows you a lesson and asks before it saves one.
- **Unasked:** `kb memory on speak` lets kb point the agent to an earlier session when your prompt picks one up, such as "back to the flaky deploy". It's off unless you turn it on, and says nothing most of the time.

### Another computer over SSH

`kb ssh devbox` makes this computer's vault the default vault on `devbox`:

1. It puts a `kb` that fits `devbox` in its `~/.local/bin`: this one if it's the same kind of computer, else the matching release, downloaded and checked against the release's checksums (or `--binary <file>`). A second run doesn't copy it again.
2. It starts this vault's server here, if it isn't running, and shares it with `devbox` through the SSH connection (`ssh -R`), on port 7787 there.
3. It registers it there as the default vault and opens a shell.

Every `kb` command and agent on `devbox` then reads and writes this vault, as many sessions as you like. `--detach` keeps the connection open in the background with no shell, so plain `ssh devbox` sessions can use it, until `kb ssh devbox --stop`. A command after the host runs there instead of a shell: `kb ssh devbox plugin off`, or `kb ssh devbox -- ls --status active`. `--ssh-option "-p 2222"` passes options to ssh. `scripts/ssh-e2e.sh` tests all of this against an OpenSSH server in a container, and CI runs it.

## Agent skills

`kb` ships skills that teach coding agents to use it:

| Skill | For when you |
|---|---|
| `kb` | want something saved, looked up, tagged, linked or given a status. The others build on it. |
| `kb-push` | want a design doc or other document put into kb, or edits pushed back. |
| `kb-pull` | want a note read, what changed in it since a version, or a copy written out to a file. |
| `kb-design-review` | are reviewing a design doc and want the agent's review left as comments on it. |
| `kb-comments` | left comments on a note and want them worked through: fixed, answered or asked about. |
| `kb-capture` | want an idea, a decision, a lesson or a follow-up noted for the future. |
| `kb-goal` | paste a stack trace, a vague bug report or a rough idea and want it condensed into a short goal: the outcome, how to tell it's solved, the evidence and ideas. It investigates first, and asks only what is being solved and why. |
| `kb-child` | want part of the work split off to a child session, with a brief it starts from and a result it writes back. |
| `kb-handoff` | want work handed off for later, or picked back up. It asks where the handoff should go first. |
| `kb-compact` | want part of a note, like an old data run, compacted into a pill the way a chat compacts: kept aside, behind a specific label. It asks what to compact first, expands pills on purpose when it needs the detail, and puts them back with `kb uncompact`. |

`kb install-skills` installs them as the `knowledge-base` plugin in each agent:

```sh
kb install-skills                  # every agent set up on this computer
kb install-skills --for claude     # or name them: claude, codex, antigravity, copilot
kb install-skills --project .      # the skills into this repository instead
kb skill status                    # where kb is installed, and whether it's up to date
kb skill uninstall
```

| Agent | What it gets | Where |
|---|---|---|
| Claude Code | turned on with `claude plugin` as `knowledge-base@knowledge-base` | `~/.claude/plugins/knowledge-base` |
| Copilot CLI | installed with `copilot plugin` as `knowledge-base@knowledge-base`, read where it is | `~/.copilot/local-plugins/knowledge-base` |
| Codex | added with `codex plugin` as `knowledge-base@knowledge-base` | `~/.codex/local-plugins/knowledge-base` |
| Antigravity | read where it is | `~/.gemini/config/plugins/knowledge-base` |

Each folder is also a one-plugin marketplace, which is how the agent's own command installs it. Where `claude`, `copilot` or `codex` isn't on this computer, the plugin is written and kb prints the commands that turn it on. Running it again updates what it installed and keeps files you added to a plugin's folder. It also takes out what older versions of kb left: the plugin named `kb`, and the plain skill copies in `~/.claude/skills`, `~/.copilot/skills`, `~/.agents/skills` and `~/.gemini/config/skills`. A copy you edited is saved to `~/.config/kb/replaced` before it goes. The skills keep their names (`kb`, `kb-push` and the rest); Claude Code shows them as `knowledge-base:kb` and so on. The `remote-setup` skill comes with rb's `review-base` plugin, so the two don't both show it. The desktop app does the same from its palette: **Install agent skills**. `kb skill install` is another name for `kb install-skills`.

The Claude Code plugin also has a Stop hook, `kb hook stop`, that keeps kb current: if the agent read a note in a turn (`kb show` or `kb resume`) and is about to finish without writing anything back, the hook stops it once and asks it to update the notes it used. It asks at most once per turn, and does nothing when `kb` isn't on the PATH.

This repository is a plugin marketplace too, so an agent can install the plugin without `kb` doing it:

```sh
claude plugin marketplace add uhvesta/knowledge-base && claude plugin install knowledge-base@knowledge-base
```

With `--project`, the skills go where each agent reads a repository's skills: `.claude/skills`, `.agents/skills` (Codex and Antigravity) and `.github/skills` (Copilot). The skills' text is in `skills/`.

## Agents over MCP

`kb mcp` serves the vault to agents over the Model Context Protocol, on stdin and stdout. The repository's `knowledge-base` plugin turns it on for Claude Code (or `claude mcp add --scope user kb -- kb mcp`), and any other agent can run it as a stdio server:

```json
{ "mcpServers": { "kb": { "command": "kb", "args": ["mcp"] } } }
```

Its tools: `tree` (the items with their status, due date and how many under each are done), `read`, `list`, `search`, `expand` (the text behind a pill), `history`, `create`, `update` (status, due, tags, parent, fields, body, appended text, links), `todo`, `compact`, `attach` (a link or a file), `delete`, and `op` for any other write the web API takes.

Agents don't ask before they edit. Each change is saved at once as its own commit under `agent:<name>`, named after the agent (or `--agent`), so it shows in History, where you can undo it. `kb mcp` works on a vault in a folder on the computer it runs on; for a vault on another computer, run it there, over SSH if you like (`ssh devbox kb mcp`).

## Code review: review-base

`rb`, in this repository too, checks pull requests out in the editor you
already use, many at once from one clone per repository, and colours the
changed files in VS Code's Explorer and in Neovim's file tree. It works on
its own; with kb installed, `rb pr 12 --kb "Note"` attaches the pull
request to a note. Install it with `brew install uhvesta/tap/rb && rb install`
([more ways](#install)). See [crates/rb](crates/rb/README.md).

## The web app

```sh
kb serve            # prints http://127.0.0.1:7420/?token=…
kb serve --open     # and opens it in your browser
```

To keep it running after you close the terminal, start it in the background. One server runs per vault, and a second start says where the first one is:

```sh
kb serve start      # or `kb serve --background`; prints the link
kb serve status     # its link, process and log
kb serve logs -f    # follow what it prints
kb serve stop
```

The link's token is kept in `.kb/cache/server.json`, readable only by you, so `kb serve status` can print the link again later.

`kb serve` runs the web app and a JSON API for the vault. The web app is the desktop app's window, with the same screens and shortcuts (⌘ on a Mac, Ctrl elsewhere), running in the browser. Add a note's title after `#` in the address, as in `/#Sync engine design`, to open it first. Edits from the browser are recorded as `human:<you>`, and edits made anywhere else (another editor, `kb` in a terminal, `git pull`) show up in open tabs straight away.

It listens on this computer only, and every API call needs the token in the printed link. `--host 0.0.0.0` makes it reachable from other computers; `--token` or `KB_SERVE_TOKEN` fixes the token instead of making a new one each time.

The server keeps an index in `.kb/cache/index.sqlite`: note summaries for fast lists, a full-text index for search, and every note's text compressed with zstd, along with versions read from history. The markdown files and git stay the source of truth, and the index can be deleted at any time; it's rebuilt on the next start.

`kb`, `kb serve` and the desktop app can all be open on one vault at once. They read and write the same markdown files and git history, and take turns through a lock in `.kb/cache/write.lock`, so writes made at the same moment all land, each as its own commit. The server and the desktop app both watch the vault's folder, so a change made in any of them shows in the others straight away.

The API, for scripts that prefer HTTP to the CLI:

| Request | Returns |
|---|---|
| `GET /api/info` | the vault, status counts and storage sizes |
| `GET /api/notes?status=&type=&tag=` | note summaries |
| `GET /api/search?q=` | matches with snippets |
| `GET /api/note?note=` | a note with its links, backlinks, parent and children |
| `GET /api/tree`, `/api/graph?note=&depth=` | the parent tree and the link graph |
| `GET /api/log?note=`, `/api/diff?note=&at=`, `/api/version?note=&at=` | history |
| `GET /api/events?note=`, `/api/comments?note=`, `/api/thread?thread=` | events and comments |
| `GET /api/changes` | server-sent events, one `revision` per change |
| `POST /api/op` | one change, such as `{"op": "set_status", "note": "Sync", "status": "done"}` |

Errors use the same JSON shape and codes as `kb --json`, with HTTP statuses 404, 409, 422, 403 and 400.

The app's own screens come from `GET /api/screens/library`, `/detail?note=`, `/search?q=`, `/revisions?note=`, `/version?note=&at=` and `/attachment-diff?note=&name=&refresh=`, which return what the desktop app reads from the vault.

Release builds of `kb` carry the web app. From a checkout, build it into `target/web` and serve it from there:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
scripts/build-web.sh
kb serve --web-dir target/web
```

`KB_WEB_DIST=target/web cargo build --release -p knowledge-base` builds it into `kb`. The module is about 5.5 MB gzipped, and the browser keeps it for five minutes between visits.

## The desktop app

The first time it opens, the app lists the vaults this computer knows (the ones `kb` has used) and asks for one, or for any folder, which it makes a vault (with its own git history) if it isn't one yet. After that it opens the default vault, else the one used last, and **File › Open Vault…** (⌘O) shows the same list to open another in a new window. From a checkout:

```sh
cargo run --release -p knowledge-base-app -- ~/notes            # open a vault
cargo run --release -p knowledge-base-app -- ~/notes "Sync"     # and a note in it
```

The window has the library and the note tree on the left, the note in the middle (headings, lists, ticking tasks, code, links you can follow, and mermaid flowcharts drawn natively), and its status, tags, links, backlinks and latest history on the right. Edits are saved and committed as you, `human:<login>`, and changes made outside the app (another editor, `kb`, a `git pull`) show up on their own.

- **⌘K** or **⌘⇧O** (Ctrl K or Ctrl Shift O elsewhere): the palette. Type to jump to a note, `#` for tags, `>` for commands, or a new title to make a note.
- **⌘⇧P** (Ctrl Shift P elsewhere): the palette, opened straight to its commands, such as **Install agent skills**.
- **⌘⇧B**: the board, a column per status. Drag a card to change its status, or press **+** on a column to make a note in it. The same notes show as a table.
- **⌘Y**: the note's history. Each version shows who made it and what it changed, unified, side by side or as the note read then. Filter to your changes, agents' or events such as status changes, then undo one change (keeping the ones after it) or restore a whole version. Both are new commits, so nothing is lost. Above the versions, **Edits** is a small tree of the note's edits in the app this session (in Source, Source preview and task ticks): undo then edit again and the undone edits stay on their own branch. Click any edit to go back to it; that saves its text as a new version, so again nothing is lost. **⌘Z** and **⌘⇧Z** walk the same tree after an edit in the app (undo to the edit before, redo down the branch last visited), and undo the vault's changes otherwise; inside a text field they undo its typing.
- **⌘G**: the graph, every note as a dot sized by its links. Pick one to see its card and light up its links, double click to open it, or show only the notes a few links from it. Filter by status, type or tag, show each note's line to its parent, and drag or scroll to move and zoom.
- **⌘⇧M**: the note's comments. Select text in the note and press **Comment** to start a thread on it; each open thread's passage is highlighted in its own colour, and clicking a highlight picks its thread. Reply, resolve or reopen a thread. Comments are kept with the note in git, so agents read and answer them with `kb comments`.
- **Reviewing code:** an attached `.diff` or `.patch`, a code file, or a GitHub pull request link opens as a diff of its own: **Review** on an attached diff, or the comment button on a picked attachment in the inspector. Code is highlighted by each file's language, unified or side by side. Drag down the line numbers to pick lines, then press **+** to comment on them; the thread shows under those lines and in the comments panel as `file:line`, and agents read it with `kb comments list`. A pull request's diff is fetched once (with `GH_TOKEN` or `GITHUB_TOKEN` for a private repository) and kept in `.kb/cache/pulls/`; **Fetch again** reads it anew.
- **The board and table** show every note but archived ones, a column per status. **Last updated** and **Created** switch the order, newest first, and **Due** puts the soonest due date first; the app remembers your pick. A card with a to-do list shows how much of it is done, and a card with a due date shows it, in red once it's late.
- **The Archive**, at the end of the sidebar's Status list, holds archived notes. Opening one shows it read only, with **Unarchive** to bring it back; nothing else shows them.
- **Drag** a note in the sidebar onto another note to put it under that note, or onto the **Notes** heading (or the space under the tree) to move it to the top level. A note can't go under one of its own children. This works in the web app too.
- **Three ways to show a note**, switched at the top right of it. **Rendered** is for reading and commenting: select text to comment on it. **Source preview** (**⌘⇧E**) draws the note the same way, but click a paragraph, heading, list item, quote or code block to edit its markdown where it is, or click under the last block to add a paragraph, and tasks tick. It saves when you click away, on **⌘Enter** or **⌘S**; **Escape** puts it back as it was. **Source** (**⌘E**, or **Edit source** under a flowchart) is the whole file, frontmatter and all; it saves when you pause typing, on **⌘S**, and when you switch away. These work in the web app too.
- **Compacting:** **Compact** at the top of the note compacts everything so far into a pill at the bottom of the note. To compact any text where it is, select it: in Rendered, press **Compact** beside **Comment** over the selection; in Source or Source preview, press Cmd-Shift-K (Ctrl-Shift-K elsewhere) or run **Compact selection** from the palette. The selection becomes a pill right where it was. Click it to open its text in place, and again to close it; pills inside it open the same way. **Uncompact** in an open pill puts the text back in the note. To move a pill, move its `{{compacted:…}}` line in Source or Source preview.
- **Due dates** show under the status in the inspector: **Add due date** (or **Set due date…** in the palette) lets you type a day, like `fri`, `tomorrow`, `+3d` or `2027-01-15`, or pick one, and **Clear** takes it away. A late date shows in red until the note is done.
- **Memory settings…** (`>memory` in the palette) turns lessons, history and speaking up on or off for a vault, picks which vault the agents in a folder save to, and connects an agent. Turning history on says first where its records will go. This is in the desktop app; the terminal has `kb memory`.
- **To-do lists** can be switched off for every vault on this computer from the palette (**Turn off to-do lists**), or with `kb config todos off`. The inspector and the board then hide them; the lists stay in the notes.
- **The inspector** on the right folds: click a section's name (Attachments, Status, Type and tags, To-do, Parent, Links, Backlinks, History) to fold it away, and the app remembers. **To-do** is the note's optional checklist: **Add…** adds an item, a click ticks one, and **Compact done** squashes the ticked ones into one pill at the top of the list, which opens in place like any pill. **Links** lists every note this one links to; the ones under its Links heading can be removed there, and the ones in its sentences go when you edit the sentence.
- **⌘B** (or `⌘\`): hide or show the sidebar, and **⌘I** the inspector. Drag the sidebar's edge to widen it, or double click the edge to put it back; the app keeps its width, which sections are folded and what's hidden for next time.
- **The sidebar**: type in its filter to narrow the tree to the notes whose titles have those words, and press Enter for the first match. The arrow keys move through the tree, Left and Right fold a note's children or go to its parent or first child, and Enter opens the note. Click Library, Status or Notes to fold the section away, and **+** to make a note.

`scripts/demo-vault.sh <folder>` makes a small vault to try it with.

The snapshot tests in `crates/kb-app/tests/snapshots.rs` drive the desktop app and the web app (the same screens over `kb serve`'s API) through every main screen, render each offscreen and compare it with its picture in `crates/kb-app/tests/snapshots/`. They run on Linux, with the Inter font and Mesa's Vulkan driver installed (`fonts-inter` and `mesa-vulkan-drivers` on Ubuntu). A screen that changed is written to `target/snapshots/` beside a copy with the changed pixels in red; run `KB_UPDATE_SNAPSHOTS=1 cargo test -p knowledge-base-app --test snapshots` to accept the new pictures.

On Linux, building needs `libxkbcommon-dev` and `libxkbcommon-x11-dev`.

## Homebrew

```sh
brew upgrade uhvesta/tap/kb uhvesta/tap/rb && brew upgrade --cask uhvesta/tap/knowledge-base
brew uninstall uhvesta/tap/kb uhvesta/tap/rb && brew uninstall --cask uhvesta/tap/knowledge-base
```

The [tap's README](https://github.com/uhvesta/homebrew-tap#knowledge-base) walks through first steps: a vault, `kb serve`, the agent skills, and opening the app.

The tap is updated after each release. With the tap's deploy key set as the `HOMEBREW_TAP_DEPLOY_KEY` secret, the release workflow does it and then installs all three from the tap on Linux and macOS and uses them; without it, that step is skipped and the tap is updated by hand. The Homebrew workflow can also be run by hand to check the tap. `scripts/homebrew.sh` writes the formulas and the cask.

## Downloads

Each release on GitHub has:

- **kb** for macOS (Apple silicon and Intel), Linux (x86-64 and ARM) and Windows, with the web app built in.
- **rb** for the same, and review-base's VS Code extension as `review-base.vsix`.
- **Knowledge Base** for macOS as a `.zip` (one app for both kinds of Mac), and for Linux and Windows as an archive.

The macOS app is signed ad hoc, not by an Apple developer ID, so the first time macOS says it can't check it. Right-click the app and choose **Open**, or run `xattr -dr com.apple.quarantine "/Applications/Knowledge Base.app"`. `SHA256SUMS` lists each file's checksum.

CI makes the releases by itself. `release.toml` names the series releases are in, like `series = "0.2"`. Each push to `main` that passes CI and changes what ships becomes the next patch in that series: with `v0.2.1` out, the next is `0.2.2`. The release workflow stamps that version on every crate, builds everything, tags the commit `v<version>` and publishes the GitHub Release with the downloads and `SHA256SUMS`.

- To start a new series, set `series = "0.3"`: the next release is `0.3.0`. A series behind one already released stops the workflow with an error.
- After the release, the Homebrew tap gets the new version.
- A push that changes only docs (`*.md`, `docs/`), tests, CI or the release files themselves makes no release.
- Releases run one at a time, and each works out its version once it starts, so two pushes close together get two versions, or one release with both changes. A commit that already has a release, or is older than the newest one, isn't released again.
- If CI fails, nothing is released. Re-running CI until it passes releases that push.

The Mac downloads are built on Linux with Bazel (`MODULE.bazel`), which brings its own LLVM and Apple's SDK, so a release never waits for a Mac runner. `scripts/package.sh macos` does it, and `bazel build --config=macos_arm64 //crates/kb //crates/kb-app:knowledge-base` builds just the binaries. The Mac test suite runs in its own workflow, which doesn't hold releases back.

The version in `Cargo.toml` is what local builds report; releases carry the version CI gave them. `scripts/release-version.sh` prints the version the current commit would get, and `scripts/package.sh` builds the same files locally.

## Building

```sh
cargo test --workspace
cargo build --release -p knowledge-base   # target/release/kb
```

Rust 1.100 or newer.

## Status

Feature complete as of 0.3.0: the vault, the `kb` CLI with its vault store, HTTP vaults and `kb ssh`, the skill installer and plugin switch, the web server, and the app's screens, history and edit tree, graph, comments, code review, compacting and source editing, on the desktop and in the browser. Releases are built and published by CI.

## Contributing

Knowledge Base is open source, and contributions are welcome.

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
