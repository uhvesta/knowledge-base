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

rb runs wherever your code is, so it works over SSH: under VS Code's Remote
SSH, or with Neovim on the remote computer. `rb web` adds a read-only code
viewer in the browser, with the same colours, diffs and comments, for when
neither editor is to hand; `rb web --ssh devbox` runs it on another computer
and forwards it to this one.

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

Agents get rb's `review-base` plugin: in Claude Code, Copilot CLI and Codex
it's installed with the agent's own `plugin` command as
`review-base@review-base`, from `~/.claude/plugins/review-base`,
`~/.copilot/local-plugins/review-base` and `~/.codex/local-plugins/review-base`,
and Antigravity reads `~/.gemini/config/plugins/review-base`. It holds the
rb-annotate and rb-findings skills and the annotate helper agent, and in skills mode the `rb` and
`remote-setup` skills. Installing takes out the plain skill copies and the
helper agent older versions of rb put in the agents' own folders; a copy
you edited is saved to `~/.config/rb/replaced` first.

Agents can use rb through its MCP server (the default) or through the skill
that teaches them the `rb` CLI. `rb install --mode skills` puts the skill in
the plugin and takes the MCP server out, `--mode mcp` does the reverse, and
`--mode both` sets up both. rb keeps the mode for later installs. The extension it installs is the one
from rb's own release, so after `brew upgrade uhvesta/tap/rb`, run
`rb install` again. `rb uninstall` takes it all out.

Without Homebrew, on macOS or Linux, this installs rb (and kb) in
`~/.local/bin`, checked against the release's checksums, then runs
`rb install`; `| sh -s -- rb` installs only rb:

```sh
curl -fsSL https://raw.githubusercontent.com/uhvesta/knowledge-base/main/scripts/install.sh | sh
```

## Remote mode

Agents on another computer can submit to, and pull from, the reviews on your
main one. On the main computer, `rb ssh devbox --detach` puts rb on `devbox`,
points it here and forwards rb web's port over SSH in the background. Then
`rb submit` there pushes the branch and the review shows here; `rb pull`
there brings your comments back. By hand: `rb remote token` here, and
`rb remote set http://127.0.0.1:7420 --token -` there, with the port
forwarded. The runbook is [docs/remote.md](../../docs/remote.md), and the
`remote-setup` skill walks an agent through it with you.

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
rb submit -t "Retry failed copies" --what ... --why ... --approach ... --tested ...   # open your branch as a pull request in rb
rb ls                         # every review, with rb's number for it: #1, #2, ...
cd "$(rb path 7)"             # review 7; owner/repo#12 is GitHub's pull request 12
rb link 7                     # http://localhost:7420/owner/repo/pull/7
rb link 7 --file src/sync.rs --line 9   # .../pull/7/files#src/sync.rs:9
rb link --filter "is:external jira:SYNC-412"   # a link to a filtered list
rb comments jira:SYNC-412     # every conversation in those reviews, by review
rb link --comments --filter jira:SYNC-412 --order 12,11   # a link to that, in an order

rb ls is:external jira:SYNC-412   # filter as rb web's search bar does
rb tag 7 jira:SYNC-412        # tag a review; rb tag 7 --rm jira: takes it off
rb tags jira                  # each jira value in use, with how many reviews
rb kind 7 self                # move it between Self reviews and External reviews
rb post 7 -b "Looks close." --approve   # post its pending comments to GitHub
rb close 7                    # close it; a GitHub pull request closes there too
rb archive 7                  # put it away in rb only; --undo brings it back
rb stack view 7               # the stack it's in
rb stack rebase 7             # your own stack: gh stack rebase and push
rb stack merge 7              # your own stack: merge up to 7 with gh stack
rb stack link 7 acme/api#41   # 7 waits on a pull request in another repository
rb stack unlink 7             # take the links off

rb status                     # what's left to review, in the folder you're in
rb clear src/                 # mark a folder's files as seen
rb clear --undo src/main.rs
rb base src/main.rs           # the file at the base, for a diff
rb rm 7                       # remove a review

rb local                      # review the repository you're in against origin's default branch
rb local --base release/1.2

rb comment src/main.rs:42 Why the retry?   # a comment on a line
rb comment src/old.rs:7 --base Was this used?   # on a line as it was before
rb comment src/main.rs:40-48 -     # on several lines, Markdown from stdin
rb context                    # what the review is about: description, notes, links, files
rb context add --kb "Retry policy"   # attach a Knowledge Base note (or --url, --file, --text)
rb context rm 3               # take something off
rb comments                   # open comments, each on the line it belongs to now
rb reply 3 Fixed in the next commit.
rb ack 3                      # mark a thread read; it's new again when someone else answers
rb resolve 3                  # and --undo to open it again
rb pull                       # the open comments as one prompt for an agent
rb hunks --missing            # every hunk still without a note on what it does and why
rb annotate src/sync.rs:3-9 --what "Each copy is tried three times." --why "Copies over the drive fail now and then." --source "the description"
rb annotations                # the hunk notes; --clear takes off those nobody answered

rb web                        # the viewer, at http://127.0.0.1:7420
rb web src/lib.rs             # the viewer, at that file of its review
rb web --ssh devbox           # on devbox, forwarded to localhost:7420 here
rb web --terminal             # with a shell in the review's folder on the right (⌃`)
rb web --classic              # the earlier page, built on Monaco
rb web --full                 # the whole of VS Code with the rb extension, at localhost:7421

rb config                     # rb's settings
rb config uh-extras off       # turn off what uh adds to rb web
```

rb reaches GitHub only through the GitHub CLI, `gh`, on your PATH and signed
in as you (`gh auth login`). `rb pr` asks it for the pull request's title,
base branch and the stack it's in, and checks the other pull requests in
the stack out too (`--no-stack` leaves them). Without gh it compares with
the repository's default branch; `--base` names another. Posting, closing
and `rb stack rebase`/`merge` need gh, and the last two the `gh stack`
extension: `gh extension install github/gh-stack` (gh 2.90 or later). Stacks
show without it, worked out from each pull request's base branch.

A stack can cross repositories. A line such as `Depends on acme/api#41` in a
pull request's description, or `rb stack link`, says it waits on a pull
request in another repository. `rb pr` checks that one out too, and rb web
and `rb stack view` show both repositories as one stack, each under its own
name with what it waits on. Merge in order, or `rb stack merge`, merges the
lowest repository first, with `gh pr merge` for a single pull request and
`gh stack merge` for several, waits until GitHub shows each merged, and
stops at the first that doesn't go.

### Self reviews and external reviews

`rb pr` puts a pull request in External reviews: one someone asked you to
review. `rb submit` and `rb local` go in Self reviews. `--self` or
`--external` on either, or `rb kind`, moves one. Comments on an external
review are pending, in rb only, until `rb post` or rb web's Finish your
review posts them to the pull request as you; a comment on a line outside
the diff goes in the review's summary, since GitHub takes comments only on
lines in it.

Tags are any `key:value`, such as `jira:SYNC-412` or `kb:"Rate limiting"`;
keys and values ignore case, so `Jira:sync-412` is the same tag. Filters
read like GitHub's search: `is:open`, `is:closed`, `is:archived`,
`is:self`, `is:external`, `is:pending`, `repo:owner/name`, `number:7,8`,
`author:`, `session:`, a tag, a bare word, and `-` before any to leave it
out. rb web's addresses carry them: `/pulls?q=is:open+jira:SYNC-412` for
every repository, `/owner/repo/pulls` for one, `/owner/repo/pull/7` for a
review; a folder with no GitHub remote is `local/<folder>`, and `/pull/7`
still works.

The Comments view, beside the list of reviews, shows every conversation in
the reviews a filter keeps as one list: grouped by review, each with its
whole diff hunk, folding by review or by conversation, with more lines
above and below on a click, and reply and resolve in place. It shows
unresolved ones unless the filter says `is:resolved`, and reads
`is:pending`, `is:posted`, `is:self-review`, `author:`, `session:` and
`path:` about the conversations themselves. Its address is
`/pulls/comments?q=…`, and `rb comments FILTER` prints the same list.
Either list takes `&order=12,11,9`: rb's review numbers, unique across
repositories, first to last. An order only sorts: numbers that aren't in
the list are skipped and named on the page, words that aren't numbers are
ignored, a number given twice keeps its first place, reviews it leaves out
follow in the usual order, and only its first 500 count.

It clones over HTTPS unless you're in a checkout of the
repository, when it uses that checkout's `origin`; `--remote` names any
other address, such as an SSH one. Every git step is your own `git`, with
your credentials.

Every review gets rb's own number, from 1, like a pull request's, and keeps
it until it's removed; numbers aren't given twice. `7` or `#7` names review 7
in any command, and so does its link. `rb link` prints the link, which opens
the review in rb web's pull request view, so an agent can send you straight
to a review, a file or a line. The port is rb web's own, 7420, so links stay
good; set `RB_WEB_URL` when you reach rb web at another address.

In the pull request view, `.` opens the editor in pull request mode, as on
GitHub: the changes as a tree with a Viewed box on each file, and Split,
Unified, Changes only and Full file over the code (`>` opens it in a new
tab). Clicking a name lights up everywhere it shows, and F12 or ⌘-click
(Ctrl on Linux) goes to its definition. rb builds in
[uh](https://github.com/uhvesta/uh) as a library, so nothing else needs
installing: uh parses the checkout and works out which definition each name
means, so `self.copy()` goes to the `copy` it really calls. Files in
languages uh doesn't read get a quick scan for their definitions. uh is off
unless you turn it on: click "uh: off" in the editor's status bar (or run
"Turn uh On or Off" from the command palette), or start `rb web --uh` to have
it on from the start. With uh off, go to definition guesses by name.

Files changed does the same in its diffs, Unified and Split: ⌘-click
(Ctrl-click) a name to go to its definition, where Files changed scrolls to
it when the file is in the change and the editor opens it otherwise, with
**Back** (⌃-) to return to your line; ⌥-click, or ⌥F12 on the name last
clicked, peeks at it instead, under the line and pushing what's below down,
with the definition's file and whether this review added or changed it. On a
removed line, names mean what they meant before the change, so the peek
shows the definition as it was. The editor's diff takes the same keys.
**uh: on**/**uh: off** in the Files changed toolbar turns uh on or off, and
with it off, holding ⌘ or ⌥ over a name offers to turn it on. uh reads only
the review's checkout, so a name from a library or the standard library,
like `Duration`, has no definition here, and the peek says so.

**Calls**, beside Files in Files changed's left column and a section of the
editor's Pull Request sidebar, shows where to start in a file and what each
function calls, from uh, so it needs uh on. **This file** lists up to ten
functions that other files call or nothing in this one does, the ones that
lead to the most first; open one to see what it calls in the same file.
The others are under **more**, and the file's tests, types and constants
under rows of their own. Tick **Changed only** to leave out what the review
didn't touch. **All files** has every file whose functions changed,
with what they call in other files too. **Tests** shows tests, hides them or
shows only them. Click a name to go to its code, and **Back** (⌃-) to return.
A call into a library, or one that no code names, such as over HTTP, isn't
in it.

If you'd rather not have what uh adds, turn it off:

```sh
rb config                     # each setting, and whether it's on
rb config uh-extras off       # no Calls panel, peek, go to definition or uh button
rb config calls-panel off     # only the Calls panel goes
```

Reload rb web to see a change. Both are on until you turn them off, and uh
itself still starts off. They're kept in `~/.config/rb/config.toml`, which
you can edit too:

```toml
uh-extras = true
calls-panel = false
```

`rb submit` opens a pull request in rb, not on GitHub: it reviews the branch
you're on against its base, as `rb local` does, with a title, a description
and who opened it (`--as Claude`), and prints its number and link. The
description has the same sections every time, each an option in Markdown:
`--what`, `--why`, `--approach` and `--tested`, without which rb doesn't open
it, and `--when-it-fails`, `--tradeoffs` and `--gotchas` when there's
something to say. `rb submit --help` says what goes in each. `-b -` reads the
whole from stdin instead, with the sections starting like `**What:**`, and
`--no-description` opens it without one. Run it again to update it: sections
you leave out stay as they are. Agents do the same with the
`submit_pull_request` MCP tool, where each section is a field.

`--json` gives any command's answer as JSON, which is what the editors read.

A comment is kept with its review and follows its line: when lines above it
move, so does the comment, and when its line changes it's marked as such.
Comments from an agent over MCP carry the agent's name.

### Handing your comments to an agent

Leave comments as you read, in your editor or rb web, then tell your agent
to pull your comments. With the rb skill or MCP server installed it runs
`rb pull` (or the `pull_comments` tool): every open comment with the code
around its line and the replies so far, and what to do with them. It answers
the questions, makes the changes asked for, and replies on each comment, so
you read its answers on their lines. It doesn't resolve them; you do that
once you've read the replies.

For an agent without rb, copy the same prompt and paste it in: **Copy
comments as prompt** at the top of rb web, **Review: Copy Comments as
Prompt** in VS Code, `:Rb pull` in Neovim, or `rb pull | pbcopy`.

### What each hunk does, and why

Ask your agent to annotate the change and the rb-annotate skill has it put
a note on every hunk: one on its removed lines and one on its added lines,
each saying what is true once that part is in and why, taken only from what
the change records (its description, commit messages and attached notes).
When nothing records the why, the note says so. The agent hands the writing
to a cheap helper: one you name when you ask, else the default you set with
`rb install --annotator NAME` (and `--annotator-model MODEL`), else
`rb-annotator`, which the `review-base` plugin brings to Claude Code (on
Haiku) and Copilot CLI, and `rb install` writes for Codex (low reasoning
effort). It then checks with `rb hunks
--missing` (or the `list_hunks` tool) that no side is left.

Each note is a comment marked as a hunk note, under its lines, so you can
reply to it and resolve it like any other; `is:note` finds them in the
Comments view. Until someone answers one, it counts as needing nobody,
`rb pull` leaves it out, and posting the review to GitHub leaves it behind
unless you ask (`rb post --notes`). Once you reply, the agent gets it back
like any comment. Running the skill again rewrites only notes nobody has
answered, and never opens one you resolved. **Notes** in the Files changed
toolbar hides them.

### Another review's findings, on their lines

Chain the rb-findings skill after any review, one that knows nothing about
rb included: "review this branch with code-review, then rb-findings". It
takes what that review found and puts each finding on its line in rb as a
self-review comment, without reviewing again; you accept, dismiss or answer
each one as usual. A finding with no line goes on the review itself, in a
note. The skill uses one call, `rb findings` or the MCP tool `add_findings`,
which you can run yourself too:

```sh
rb findings review.json --as code-review   # or pipe it in
```

It reads JSON (a list of `file`, `line`, `body`, with `start_line`, `side`,
`severity`, `title` and `suggestion` if the review gave them), one JSON
object a line, or plain lines like `src/sync.rs:42: retry never stops`. In a
repository with no rb review yet it makes one for the branch, as `rb local`
does. Running it again adds only what's new, and one you dismissed doesn't
come back. Nothing goes to GitHub.

## rb web

`rb web` serves a code viewer to your browser, written in Rust with GPUI
and drawn on a canvas: the folder tree with changed files yellow, new files
green and deleted files red and struck through (still openable), each file
whole with its changes marked, tabs and side-by-side groups, comments under
their lines as a chat, and an agent's self-review comments to accept or
dismiss. ⇧⌘O goes to a file, ⇧⌘P runs a command, ⌘R switches review, ⌃Tab
switches editor, ⌘F finds in the file, and ⌘C copies the lines you pick.
It's read-only apart from comments and marking files seen; edit in your
editor. It picks up new commits and comments, an agent's included, as they
happen.

### The pull request view

Every review also reads like a pull request on a code host, with its number
in the title. **Open as pull request** (the #N button in the editor's tab
bar, or **Open as Pull Request** in ⇧⌘P) switches to it, and the Code tab
goes back to the editor at the file you were on.

- `/pulls` lists every review with its number, who opened it
  and how many new comments it has.
- `/pull/7` is review 7's Conversation: its description, commits and comment
  threads in order, where you reply, accept, dismiss, ack and resolve, and a
  box at the bottom that says what's waiting on you, with **Copy for agent**.
- `/pull/7/files` is Files changed: a file tree and every changed file as a
  diff, with its threads inline. Ticking **Viewed** is the same as marking
  the file seen, so viewed files fold away. `/pull/7/files#src/sync.rs:42`
  opens at that line.
- `/pull/7/commits` lists the review's commits.

The address follows you as you move, so the browser's back and forward
buttons work, and **Copy link** copies the review's link. In ⌘R, typing a
number finds that review.

`rb web --terminal` adds a terminal on the right (⌃`) with a shell in the
review's folder, where rb web runs. Since that shell runs as you, it also
turns `--token` on, so only the browser rb opens gets in.

`rb web --classic` serves the earlier page, built on Monaco, VS Code's
editor. It's the one plugins load into.

It's at http://localhost:7420 (`--port` picks another), like a desktop app:
no token to carry. It listens only on 127.0.0.1, and other sites open in
the same browser can't read from it or post to it, since it answers only
to its own address, turns away requests other sites' pages make, and takes
changes only as JSON from its own page. On a computer other people log in
to, `rb web --token` makes it answer only the browser that opened the
address it prints. On a computer you reach over SSH, run it from here:

```sh
rb web --ssh devbox                 # rb must be installed on devbox
rb web --ssh devbox --remote-rb ~/bin/rb
```

That starts `rb web` on devbox, forwards its port to localhost:7420 here
and opens it. If the connection drops it reconnects, and the page carries
on. Ctrl-C stops both. Run `rb web` on devbox itself and it prints the
`ssh -L` command to use instead.

Run in a review's folder, `rb web` opens that review, and `rb web FILE`
opens that file of it. With one already running, `rb web` just opens its
page, so it doubles as the way to bring the viewer up.

### cmux

In a [cmux](https://cmux.com) terminal, `rb web` opens the page in a cmux
browser split beside it instead of your browser, and `rb web --ssh devbox`
does the same with the forwarded page. In a `cmux ssh` workspace, cmux
doesn't let the remote computer open its browser yet, so `rb web` there
says to open a browser pane (Cmd-Shift-L) at http://localhost:7420: cmux
ssh's browser panes reach the remote computer's localhost, so the page
needs no forward. `RB_NO_CMUX=1` opens your browser instead.

Keys: `]c` and `[c` move between changes, `]f` and `[f` between changed
files, `c` comments on the cursor's line, `x` clears the file, `i`, `s` and
`f` switch view, and `?` lists them all.

### The whole of VS Code: `rb web --full`

`rb web --full` serves VS Code itself in the browser, with the rb extension
in it: the same colours in the explorer, diffs against the base and comments
as your own VS Code, plus search, a terminal and your themes. On Linux it
runs [openvscode-server](https://github.com/gitpod-io/openvscode-server)
(MIT), the open-source VS Code server, about 75 MB; on a Mac, which that
isn't built for, it runs Coder's
[code-server](https://github.com/coder/code-server) (MIT), the same VS Code
with Node included, about 220 MB. rb downloads it once into `~/.rb/openvscode`
and checks it against the SHA-256 it was built with. It listens at
http://localhost:7421, so it can run beside the light page. On a Mac,
code-server listens on a socket only you can open, and rb answers the port
in front of it.

`rb web --full --ssh devbox` runs it on devbox and forwards it here. It
works in cmux the same way as `rb web`.

Because VS Code has a terminal, `--full` always wants a token, so another
web page in your browser can't reach it. rb opens the address with the
token for you; after that first visit the browser keeps it in a cookie, and
the plain address is enough. The token stays the same from run to run.

### Plugins

With `rb web --classic`, every `.js` file in `~/.rb/web/plugins` is loaded
into the page as a module.
Its default export is called with `rb`:

```js
// ~/.rb/web/plugins/todo.js: underline TODOs in every file.
export default (rb) => {
  rb.on("open", ({ path, editor }) => {
    const model = editor.getModel();
    const marks = model.findMatches("TODO", false, false, true, null, false).map((m) => ({
      range: m.range,
      options: { inlineClassName: "todo-mark" },
    }));
    editor.createDecorationsCollection(marks);
  });
};
```

`rb.monaco` is Monaco itself. `rb.on("open", fn)` hears about each file
opened, with its path and the editor showing it, and `rb.on("review", fn)`
about the review changing. `rb.open(path)` opens a file, `rb.review` and
`rb.file` say what's shown, `rb.editors` holds the plain and diff editors,
and `rb.toast(text)` shows a message.

## With Knowledge Base

rb works on its own. With [kb](../../README.md) installed, `rb pr 12 --kb
"Sync engine"` attaches the pull request to that note, and `rb ls` shows
the note beside the review.

## Agents

`rb mcp` serves rb over the Model Context Protocol: `checkout_pr`,
`review_status`, `base_file`, `mark_seen`, `list_reviews`, `review_local`,
`remove_review`, `add_comment`, `list_comments` and `resolve_comment`. `rb install mcp` adds it to Claude Code and Codex, or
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
