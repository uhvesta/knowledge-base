---
name: kb
description: Read and write the user's Knowledge Base (a git-backed store of markdown notes with metadata, statuses, links and history) through the `kb` CLI. Use this whenever the user asks you to save, record, note down, track, tag, link, look up or update something "in kb", "in my notes" or "in the knowledge base", or to set or check a note's status (todo, active, shelved, blocked, done, archived). Also use it before starting work that may already have notes, to check what is recorded, and when the user asks what was done before, such as "what was that bazel bug we hit", "what did the agent do on Tuesday" or "which tickets were there". For specific jobs, the specialist kb skills build on this one. They are kb-push (put a doc into kb), kb-pull (read a note and what changed), kb-design-review (review a doc and leave comments), kb-comments (work through comments left on a note), kb-capture (notes for the future), kb-goal (turn a trace, a bug report or a rough idea into a goal), kb-child (child sessions), kb-handoff (pause and resume work) and kb-compact (compact part of a note into a pill, like compacting a chat).
---

# Knowledge Base (`kb`)

The Knowledge Base is a folder of plain markdown files in a git repo. Each note has YAML frontmatter (id, title, type, status, tags, free-form metadata) and a markdown body, where its links to other notes and its optional to-do list live as ordinary markdown. Every change is a git commit and a line in the event log, so nothing you do is lost and the user can see exactly what you changed.

You work with it only through the `kb` CLI. Never edit files in the vault directly, never run git commands in the vault, and never touch `.kb/`.

## Specialist skills

These skills cover common jobs step by step. They all follow the rules on this page.

| The user wants to | Skill |
|---|---|
| Put a design doc or other document into kb, or push edits back | kb-push |
| Read a note, see what changed in it, or bring it out to a file | kb-pull |
| Review a design doc and leave comments on it | kb-design-review |
| Work through comments they or others left on a note | kb-comments |
| Note something for later: an idea, a decision, a lesson, a follow-up | kb-capture |
| Turn a stack trace, a bug report or a rough idea into a short goal with a check for solved | kb-goal |
| Split part of the work off to a child session, or work as one | kb-child |
| Hand work off, or pick it back up | kb-handoff |
| Compact part of a note into a pill, or open it again | kb-compact |

## Ground rules

1. **Always pass `--json`** on read commands and parse the output. Do not scrape the human-readable output.
2. **Always identify yourself.** Put `--agent <your-name>` on every write (for example `--agent claude-code`). Your changes are then recorded as `agent:<your-name> via cli:<machine>`, which is how the user tells your edits and comments from theirs.
3. **Look before you write.** Search for an existing note before creating one. Duplicates are the most common way agents make a knowledge base worse.
4. **Never delete notes.** There is no note delete for agents. To retire a note, set its status to `done` and say why in a short appended section. If the user wants it out of sight for good, `kb archive` it: an archived note leaves the board, tree and graph and can't be changed until `kb unarchive`. Removing attachments is fine when the user asks you to prune them (see "Pruning attachments").
5. **Preview anything large.** Add `--dry-run` to see the exact diff before a change that rewrites a section, touches more than one note, or replaces body text.
6. **No secrets.** Never write passwords, tokens, API keys, private keys, `.env` contents or personal data about other people into a note, a tag, metadata or a comment.
7. **Stay within limits.** `.kb/agents.yaml` sets what agents may do. If a command is refused, tell the user what was refused and why; do not look for another way to make the same change.
8. **Write back what you use.** Whenever you read a note to do some work (`kb show`, `kb resume`), update it before you finish: append what you did, decided or learned to a section such as "Progress" or "Decisions", tick its to-dos, set its status, and link anything new. The user relies on kb being current. In Claude Code the kb plugin's Stop hook checks this: if you read a note this turn and wrote nothing back, it stops you once and asks you to update it.

## Commands

| Task | Command |
|---|---|
| Who am I writing as | `kb whoami --json` |
| Search | `kb find "<words>" --json` |
| List by status, tag or type | `kb ls --status active --tag sync --type project --json` |
| Read one note | `kb show <note> --json` (body, frontmatter, links, backlinks) |
| Create a note | `kb new "<title>" --type <type> --body - --agent <name>` (body on stdin) |
| Append to a section | `kb note append <note> --section "<heading>" --body - --agent <name>` |
| Set status | `kb status set <note> <todo\|active\|shelved\|blocked\|done> --agent <name>` |
| Set or clear a due date (optional) | `kb due <note> <YYYY-MM-DD\|today\|tomorrow\|fri\|+3d> --agent <name>`, `kb due <note> --clear --agent <name>`; `kb new --due`; `kb ls --due --json` lists notes by due date |
| Archive, or bring back | `kb archive <note> --agent <name>`, `kb unarchive <note> --agent <name>`; `kb ls --status archived --json` lists them. Every note under a note has to be archived before it can be |
| Compact part of a note, or open it again | `kb compact <note> --text "<exact text>" --summary "..." --agent <name>` or `--lines A-B` for a run of text in place, with neither for everything so far, `kb uncompact <note> <pill> --agent <name>`; `kb expand <note> <pill>` reads what's behind a pill (use the kb-compact skill, which asks what to compact first) |
| A note's to-do list | `kb todo ls <note> --json`, `kb todo add <note> "<text>"`, `kb todo done <note> <n>`, `kb todo undo <note> <n>`, `kb todo rm <note> <n>`, `kb todo compact <note>` to squash the finished ones into one pill at the top of the list, only when the user asks (with `--agent <name>`; items count from 1) |
| Add tags | `kb tag add <note> <tag> [<tag> ...] --agent <name>` |
| Link two notes (an edge in the graph) | `kb link <a> <b> [--label "<text>"] --agent <name>` (writes `- [[b]]` or `- label:: [[b]]` under `## Links` in a's text) |
| Put a note under a parent (the sidebar tree) | `kb move <note> --parent <note> --agent <name>` (`--parent none` for the top level) |
| Set metadata | `kb meta set <note> key=value [key=value ...] --agent <name>` |
| Attach a file (a diff, a screenshot, a log) | `kb attach <note> <file> [<file> ...] --agent <name>` (`-` reads stdin, with `--name`; `--link` or `--no-mention` instead of showing it in the note) |
| Attach a web link (a pull request, an issue, a doc) | `kb attach <note> <url> [<url> ...] --agent <name>` (listed with the note; add `--link` for a chip in the body) |
| List or fetch attachments | `kb attachments <note> --json` (a link has `url`), `kb attachments <note> <name> -o <path>` |
| Remove attachments | `kb detach <note> <name-or-url> [...] --agent <name>`, or `--links` for every link, `--all` for everything |
| History of a note | `kb log <note> --json`, `kb diff <note>` |
| An attachment as a diff (a .diff or .patch, a code file's last change, a GitHub pull request) | `kb diff <note> --attachment <name>` (`--json` for `text`; a pull request is fetched once, with `GH_TOKEN` or `GITHUB_TOKEN` if it's private, then read from the vault's cache; `--refresh` fetches it again) |

`<note>` can be a title, a path such as `work/sync-engine.md`, or a note id. If a title matches more than one note, the CLI refuses and lists the matches; pick by id.

## Writing good notes

- **Title:** a plain noun phrase a person would search for ("Sync conflict resolution"), not a sentence or a date.
- **Type:** reuse an existing type (`kb ls --json` shows the types in use). Common ones: `project`, `work`, `decision`, `reference`, `meeting`, `doc`.
- **Status:** new notes start in `todo` unless the user said otherwise. Use `active` for work in progress, `shelved` for things that are neat but not urgent (worth keeping, and nobody is working on them now; paused work goes back to `todo` instead), `blocked` when something outside the note must happen first, and `done` when finished. `archived` is for notes the user wants put away; only archive when they ask.
- **Due dates:** set one only when the user gives a date or a deadline, or asks for one. Don't invent deadlines. When you finish work on a note with a due date, say whether it was on time if it matters.
- **Tags:** two to four, lowercase, reusing existing tags where they fit (`kb ls --json` lists them). Do not invent near-duplicates such as `bug` and `bugs`.
- **Tree and links:** notes relate in two ways. Give the note one parent, the note it belongs under, so it shows in the right place in the sidebar tree. Then link any other notes it touches. Links live in the markdown, as Obsidian keeps them: any `[[Other note]]` in the text is a link, and `kb link` adds a line under the note's `## Links` heading, `- [[Other note]]` or, with a label, `- blocked by:: [[Other note]]`. A short label such as "blocked by" or "replaces" helps when the relation isn't obvious. Add a parent whenever there is an obvious home, and at least one link when the note clearly relates to others. (Older vaults kept links in a frontmatter `links:` list; they still count, and `kb move-links` moves them into the text.)
- **Pills:** a `{{compacted:id|label}}` in a note is compacted text kept aside. `kb show` leaves it closed. The label is a lead: when your answer depends on the detail, run `kb expand <note> <id>`, and expand pills inside it one at a time only as you need them. Only compact after asking what to compact (kb-compact).
- **To-dos:** a note can carry an optional checklist of what's left, kept as `- [ ]` lines under `## Todo`. Use `kb todo` to add and tick items rather than editing the lines by hand, and tick what you finish. The user can switch to-do lists off for the whole computer (`kb config todos off`); then `kb todo` changes are refused and to-dos aren't shown, so don't add them, and don't switch the setting back on unless the user asks.
- **Metadata:** facts a person would filter on, such as `repo=kb`, `branch=fix/merge`, `pr=142`, `due=2027-01-10`. Keep values short.
- **Body:** markdown. Lead with what the note is for in one or two sentences. Prefer short sections with headings over one long block. Mermaid diagrams in ```mermaid blocks render in the app.

## Attaching files

Attach the artifacts a note is about rather than pasting them into the body: the diff of a fix (`git diff | kb attach <note> - --name fix.diff --agent <name>`), a screenshot of a bug, a failing log. Diffs and pictures show in the note as a preview; other files are linked. Files over 25 MB are refused.

Attach a web link the same way: `kb attach <note> https://github.com/owner/repo/pull/142 --agent <name>`. Any http or https address works. A GitHub pull request or issue shows as `owner/repo #142`, a GitLab merge request as `group/project !7`, anything else by its host and path. When you open a pull request for work a note tracks, attach it. Attaching the same address twice changes nothing.

## Pruning attachments

When the user asks you to clean up or prune a note's attachments, do it with `kb detach`; it asks nothing first. Check `kb attachments <note> --json`, then remove what they asked for in one command so it is one change: `kb detach <note> old.log stale.diff https://example.com/old --agent <name>`. `--links` removes every link and keeps the files; `--all` removes everything. History keeps every removed file: `kb undo --agent <name>` (or `kb undo <commit>`) brings them back, and so does restoring the note to an earlier version with `kb restore <note> --at <commit>`. Tell the user what you removed.

## Lessons and history

The user can have kb remember things between sessions. `kb memory --json` says what's on in the vault that agents in this folder save to. Each part is off unless the user turned it on, and a part that's off refuses. Don't turn one on yourself: say that it's off, and that `kb memory on` or `kb memory on history` turns it on.

| Task | Command |
|---|---|
| Look before a task, and when you hit an error | `kb recall "<file names, error text, key words>" --json` (most often there's nothing, and that's fine) |
| Save what would have saved time | `kb remember "<one plain statement>" --kind fix\|decision\|dead-end\|gotcha --agent <name>`, with `--code path:lines` for the code it's about |
| What was done, asked, hit or fixed before | `kb history <the user's words> --json`, with `--day "dec 19"`, `--topic infra`, `--failures` or `--tickets` to narrow it |
| One session in full | `kb history --show <id> --json` |

- **Answer only from what history prints,** with the days. When it prints nothing, say that nothing is recorded. Never fill the gap from what you think happened.
- **Ask before saving a fix for a problem that came back.** Show the user the lesson as you'd save it, and save it when they say yes.
- **A rule is the user's to make.** `--kind rule` from an agent is only a suggestion until they confirm it.

## Pushing a document

Use the kb-push skill. In short: look for an existing note first, update it rather than making a second copy, and ask before replacing most of a body.

## Comments

The user comments on rendered notes in the desktop or web app. You read and answer them through the CLI, and your replies show as yours.

| Task | Command |
|---|---|
| Open threads on a note | `kb comments list <note> --open --json` |
| One thread with its quote and replies | `kb comments show <thread> --json` |
| Reply | `kb --agent <name> comments reply <thread> --body -` |
| Reply and resolve | `kb --agent <name> comments reply <thread> --resolve --body -` |
| Start a thread on a passage | `kb --agent <name> comments add <note> --quote "<exact text>" --body -` |
| Start a thread on lines of code in an attached diff | `kb --agent <name> comments add <note> --file <path> --line N[-M] [--side old\|new] [--attachment <name>] --body -` (lines are numbered as in that side of the diff; new is the default) |

A thread on code has a `code` anchor (`attachment`, `path`, `side`, `start`, `end`); `kb comments list` shows it as `path:line`. To work through the open comments on a note, use the kb-comments skill. To review a doc and leave comments, use kb-design-review. Never resolve a thread just to clear the list.

## When something goes wrong

- **Command not found:** `kb` is not installed on this machine. Tell the user; do not try to write the files by hand.
- **Not in a vault:** inside a vault's folder kb uses that vault; elsewhere it uses the default vault. If there's none, `kb vaults --json` lists the vaults this computer knows: pass `--vault <name or path>` for the one the user means, and ask them if it isn't clear. Don't set a default yourself unless they ask. The vault may be on another computer (`kb whoami --json` shows its provider); commands work the same.
- **"left out <file>" on stderr:** that file can't be read as a note, so the answer doesn't include it. Tell the user which file and what's wrong with it.
- **Refused by limits:** report the refusal as it was given. Do not retry under another name or through another command.
- **A change went wrong:** `kb undo --agent <name>` reverts your most recent change as a new commit; `kb undo <commit> --agent <name>` reverts one named commit and keeps the changes after it. Tell the user what you undid.
