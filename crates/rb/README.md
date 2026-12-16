# review-base (rb)

Review pull requests in the editor you already use. rb checks each pull
request out in its own folder and knows which files it changed against the
branch it merges into. The VS Code extension and the Neovim plugin colour
those files in the editor's own file tree:

- **changed** files yellow,
- **new** files green,
- **deleted** files red (struck through in Neovim). rb writes each deleted
  file back read-only, so you can still open it; git ignores these copies.

Mark files as seen with `rb clear` and their colour goes. A file that
changes again after that is marked again, as GitHub's "Viewed" box works.

rb has no window of its own. It runs wherever your code is, so it works over
SSH: under VS Code's Remote SSH, or with Neovim on the remote computer.

## Install

```sh
brew install uhvesta/tap/rb
rb install
```

`rb install` sets up what this computer has: the VS Code extension in each
VS Code it finds (also Insiders, Cursor, VSCodium, Windsurf and
Antigravity), the Neovim plugin, and rb's MCP server in Claude Code, Codex,
Copilot CLI, Copilot in VS Code and Antigravity. Name parts to do only
those: `rb install vscode`, `rb install nvim`, `rb install mcp`,
`rb install skills`; `--editor cursor` picks the editor.

Agents can use rb through its MCP server (the default) or through a skill
that teaches them the `rb` CLI. `rb install --mode skills` puts the skill in
and takes the MCP server out, `--mode mcp` does the reverse, and
`--mode both` sets up both. rb keeps the mode for later installs. The extension it installs is the one
from rb's own release, so after `brew upgrade uhvesta/tap/rb`, run
`rb install` again. `rb uninstall` takes it all out.

Without Homebrew, on macOS or Linux, this installs rb in `~/.local/bin`,
checked against the release's checksums, then runs `rb install`:

```sh
curl -fsSL https://raw.githubusercontent.com/uhvesta/knowledge-base/main/scripts/install-rb.sh | sh
```

Over SSH, install rb on the remote computer, since that's where it works. For
VS Code's Remote SSH, run `rb install vscode` in VS Code's terminal on that
computer: its `code` command installs the extension on the remote side.

## Many checkouts, one clone

Each repository is cloned once, without file contents (`--filter=blob:none`),
and each pull request is a git worktree of that clone. A new checkout costs
the files you open, not the whole history again.

```text
~/.rb/repos/<owner>/<repo>.git          the clone
~/.rb/checkouts/<owner>-<repo>/pr-12    a pull request
~/.rb/state.json                        reviews and the files seen in each
```

Set `RB_HOME` to keep them elsewhere.

## Commands

```sh
rb pr 12                      # in a checkout of the repository
rb pr owner/repo#12           # anywhere
rb pr https://github.com/owner/repo/pull/12 --code   # and open VS Code
cd "$(rb path 12)"

rb status                     # what's left to review, in the folder you're in
rb clear src/                 # mark a folder's files as seen
rb clear --undo src/main.rs
rb base src/main.rs           # the file at the base, for a diff
rb ls                         # every review
rb rm 12                      # remove a checkout

rb local                      # review the repository you're in against origin's default branch
rb local --base release/1.2
```

`rb pr` asks GitHub for the pull request's title and base branch, with a
token from `GITHUB_TOKEN`, `GH_TOKEN` or `gh auth token` when there is one.
Without one it compares with the repository's default branch; `--base`
names another. It clones over HTTPS unless you're in a checkout of the
repository, when it uses that checkout's `origin`; `--remote` names any
other address, such as an SSH one. Every git step is your own `git`, with
your credentials.

`--json` gives any command's answer as JSON, which is what the editors read.

## With Knowledge Base

rb works on its own. With [kb](../../README.md) installed, `rb pr 12 --kb
"Sync engine"` attaches the pull request to that note, and `rb ls` shows
the note beside the review.

## Agents

`rb mcp` serves rb over the Model Context Protocol: `checkout_pr`,
`review_status`, `base_file`, `mark_seen`, `list_reviews`, `review_local`
and `remove_review`. `rb install mcp` adds it to Claude Code and Codex, or
by hand:

```sh
claude mcp add --scope user rb -- rb mcp   # Claude Code
codex mcp add rb -- rb mcp                 # Codex
```

Any other agent can run it as a stdio server:

```json
{ "mcpServers": { "rb": { "command": "rb", "args": ["mcp"] } } }
```

## Editors

- VS Code: [editors/vscode](../../editors/vscode)
- Neovim: [editors/nvim](../../editors/nvim)
