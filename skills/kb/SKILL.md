---
name: kb
description: Read and write the user's Knowledge Base (a git-backed store of markdown notes with metadata, statuses, links and history) through the `kb` CLI. Use this whenever the user asks you to save, record, note down, track, tag, link, look up or update something "in kb", "in my notes" or "in the knowledge base", or to set or check a note's status (inbox, active, shelved, blocked, done). Also use it before starting work that may already have notes, to check what is recorded. For specific jobs, the specialist kb skills build on this one: kb-push (put a doc into kb), kb-pull (read a note and what changed), kb-design-review (review a doc and leave comments), kb-comments (work through comments left on a note), kb-capture (notes for the future), kb-child (child sessions) and kb-handoff (pause and resume work).
---

# Knowledge Base (`kb`)

The Knowledge Base is a folder of plain markdown files in a git repo. Each note has YAML frontmatter (id, title, type, status, tags, typed links, free-form metadata) and a markdown body. Every change is a git commit and a line in the event log, so nothing you do is lost and the user can see exactly what you changed.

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
| Split part of the work off to a child session, or work as one | kb-child |
| Shelve work and hand it off, or pick it back up | kb-handoff |

## Ground rules

1. **Always pass `--json`** on read commands and parse the output. Do not scrape the human-readable output.
2. **Always identify yourself.** Put `--agent <your-name>` on every write (for example `--agent claude-code`). Your changes are then recorded as `agent:<your-name> via cli:<machine>`, which is how the user tells your edits and comments from theirs.
3. **Look before you write.** Search for an existing note before creating one. Duplicates are the most common way agents make a knowledge base worse.
4. **Never delete notes.** There is no note delete for agents. To retire a note, set its status to `done` and say why in a short appended section. Removing attachments is fine when the user asks you to prune them (see "Pruning attachments").
5. **Preview anything large.** Add `--dry-run` to see the exact diff before a change that rewrites a section, touches more than one note, or replaces body text.
6. **No secrets.** Never write passwords, tokens, API keys, private keys, `.env` contents or personal data about other people into a note, a tag, metadata or a comment.
7. **Stay within limits.** `.kb/agents.yaml` sets what agents may do. If a command is refused, tell the user what was refused and why; do not look for another way to make the same change.

## Commands

| Task | Command |
|---|---|
| Who am I writing as | `kb whoami --json` |
| Search | `kb find "<words>" --json` |
| List by status, tag or type | `kb ls --status active --tag sync --type project --json` |
| Read one note | `kb show <note> --json` (body, frontmatter, links, backlinks) |
| Create a note | `kb new "<title>" --type <type> --body - --agent <name>` (body on stdin) |
| Append to a section | `kb note append <note> --section "<heading>" --body - --agent <name>` |
| Set status | `kb status set <note> <inbox\|active\|shelved\|blocked\|done> --agent <name>` |
| Add tags | `kb tag add <note> <tag> [<tag> ...] --agent <name>` |
| Link two notes (an edge in the graph) | `kb link <a> <b> [--label "<text>"] --agent <name>` |
| Put a note under a parent (the sidebar tree) | `kb move <note> --parent <note> --agent <name>` (`--parent none` for the top level) |
| Set metadata | `kb meta set <note> key=value [key=value ...] --agent <name>` |
| Attach a file (a diff, a screenshot, a log) | `kb attach <note> <file> [<file> ...] --agent <name>` (`-` reads stdin, with `--name`; `--link` or `--no-mention` instead of showing it in the note) |
| Attach a web link (a pull request, an issue, a doc) | `kb attach <note> <url> [<url> ...] --agent <name>` (listed with the note; add `--link` for a chip in the body) |
| List or fetch attachments | `kb attachments <note> --json` (a link has `url`), `kb attachments <note> <name> -o <path>` |
| Remove attachments | `kb detach <note> <name-or-url> [...] --agent <name>`, or `--links` for every link, `--all` for everything |
| History of a note | `kb log <note> --json`, `kb diff <note>` |

`<note>` can be a title, a path such as `work/sync-engine.md`, or a note id. If a title matches more than one note, the CLI refuses and lists the matches; pick by id.

## Writing good notes

- **Title:** a plain noun phrase a person would search for ("Sync conflict resolution"), not a sentence or a date.
- **Type:** reuse an existing type (`kb ls --json` shows the types in use). Common ones: `project`, `work`, `decision`, `reference`, `meeting`, `doc`.
- **Status:** new notes start in `inbox` unless the user said otherwise. Use `active` for work in progress, `shelved` for paused work, `blocked` when something outside the note must happen first, and `done` when finished.
- **Tags:** two to four, lowercase, reusing existing tags where they fit (`kb ls --json` lists them). Do not invent near-duplicates such as `bug` and `bugs`.
- **Tree and links:** notes relate in two ways. Give the note one parent, the note it belongs under, so it shows in the right place in the sidebar tree. Then add links to any other notes it touches; links are free edges in the graph, and a short label such as "blocked by" or "replaces" helps when the relation isn't obvious. Add a parent whenever there is an obvious home, and at least one link when the note clearly relates to others.
- **Metadata:** facts a person would filter on, such as `repo=kb`, `branch=fix/merge`, `pr=142`, `due=2027-01-10`. Keep values short.
- **Body:** markdown. Lead with what the note is for in one or two sentences. Prefer short sections with headings over one long block. Mermaid diagrams in ```mermaid blocks render in the app.

## Attaching files

Attach the artifacts a note is about rather than pasting them into the body: the diff of a fix (`git diff | kb attach <note> - --name fix.diff --agent <name>`), a screenshot of a bug, a failing log. Diffs and pictures show in the note as a preview; other files are linked. Files over 25 MB are refused.

Attach a web link the same way: `kb attach <note> https://github.com/owner/repo/pull/142 --agent <name>`. Any http or https address works. A GitHub pull request or issue shows as `owner/repo #142`, a GitLab merge request as `group/project !7`, anything else by its host and path. When you open a pull request for work a note tracks, attach it. Attaching the same address twice changes nothing.

## Pruning attachments

When the user asks you to clean up or prune a note's attachments, do it with `kb detach`; it asks nothing first. Check `kb attachments <note> --json`, then remove what they asked for in one command so it is one change: `kb detach <note> old.log stale.diff https://example.com/old --agent <name>`. `--links` removes every link and keeps the files; `--all` removes everything. History keeps every removed file: `kb undo --agent <name>` (or `kb undo <commit>`) brings them back, and so does restoring the note to an earlier version with `kb restore <note> --at <commit>`. Tell the user what you removed.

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

To work through the open comments on a note, use the kb-comments skill. To review a doc and leave comments, use kb-design-review. Never resolve a thread just to clear the list.

## When something goes wrong

- **Command not found:** `kb` is not installed on this machine. Tell the user; do not try to write the files by hand.
- **Not in a vault:** run commands from inside the vault, or pass `--vault <path>` if the user gave you one.
- **Refused by limits:** report the refusal as it was given. Do not retry under another name or through another command.
- **A change went wrong:** `kb undo --agent <name>` reverts your most recent change as a new commit; `kb undo <commit> --agent <name>` reverts one named commit and keeps the changes after it. Tell the user what you undid.
