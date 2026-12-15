---
name: kb-handoff
description: Leave a clean handoff in the user's Knowledge Base when work stops, and pick work back up from one. Use this when the user says to hand off, park, pause, put aside or "save for later" what you are working on, when they say they're done for the day or switching to something else, when a session is about to end with work unfinished, or when they ask you to resume, continue or pick up something from before (for example "pick up the sync work"). Before writing, it asks the user where the handoff should go. Writes through the `kb` CLI; read the kb skill for the general rules on writing to the knowledge base.
---

# Handoffs in the Knowledge Base

A handoff lets a future session, or the user, continue the work without asking you anything. It lives on the work's own note: a dated "Where I left off" section, a status that says who picks it up and when, tags, links and metadata. The next agent runs `kb resume` and has everything it needs.

The test for a good handoff: **could a fresh agent with no memory of this conversation take the next step within five minutes, using only the note?** If not, it is not done.

All the rules of the kb skill apply: use `--json` on reads, `--agent <your-name>` on writes, never delete, and never write secrets.

## Handing work off

### 1. Ask where the handoff goes

A handoff in the wrong place is one nobody finds. Before you write anything, look first, then ask the user in **one message** with your best guess for each question, so they can answer with a word or just "yes". Use your agent's ask-the-user tool if it has one; otherwise ask in plain text and wait.

Look first:

- `kb find "<subject>" --json` for work notes this could go on.
- `kb tree --json` for the project it would sit under.
- `git status` and `git branch --show-current` for uncommitted work.

Then ask:

1. **Which note:** the existing note you found ("Put it on 'Sync conflict resolution'?"), or a new one with the title you'd give it. If several notes match, list them.
2. **Where in the tree:** the parent it goes under, if it's new or has none.
3. **Status:** `todo` (the default: paused, and someone picks it up next), `blocked` (waiting on something: a review, a decision, another note; ask on what) or `shelved` (neat but not urgent: worth keeping, and nobody is meant to pick it up soon). Shelved is not "paused": only suggest it when the user says the work can wait indefinitely.
4. **Who picks it up:** the user later, a child session or another agent, or a teammate. A handoff for someone else needs more context and fewer shortcuts; for a child session, use the kb-child skill instead.
5. **Uncommitted code:** only if there is some. Leave it where it is, commit it to the branch, or stash it? Do nothing to it until they answer.
6. **Tags:** the two to four you'd use.

Skip any question the user has already answered, and don't ask about what you can see for yourself. If no one is there to answer (the session is ending on its own), use your best guesses, write the handoff, and say in it and to the user what you assumed.

Use a title a person would search for later ("Sync conflict resolution", not "Fix stuff"). Only create a new note when nothing matches.

### 2. Gather the facts before you write

Check these yourself rather than recalling them:

- What was the goal, in one sentence?
- What is done and verified (tests passing, merged, deployed)?
- What is in progress and in what state (uncommitted changes, a branch, a draft PR)?
- What is the single next step, concrete enough to start immediately?
- What did you try that failed, and why? This is what stops the next session repeating it.
- Decisions made and their reasons, and questions still open for the user.
- Where things live: repo, branch, PR, files, commands to run tests.

If there is uncommitted code, say so plainly in the handoff and name the branch and files. Do with it only what the user chose in step 1; never commit or push code just to hand off unless they said to.

### 3. Write the handoff

```bash
kb --agent <your-name> handoff "<title>" \
  --summary "<two or three sentences: goal, where it stands>" \
  --next "<the one next step, as an instruction>" \
  --tag <tag> --tag <tag> \
  --parent "<project it belongs under>" \
  --meta repo=<repo> --meta branch=<branch> \
  --body - --json <<'NOTE'
### Done
- ...

### In progress
- ...

### Tried and ruled out
- ... (why it failed)

### Decisions
- ... (and the reason)

### Open questions for the user
- ...

### How to pick this up
- Branch: ...
- Run tests with: ...
- Key files: ...
NOTE
```

`kb handoff` appends a dated "Where I left off" section built from `--summary`, `--next` and the body, and makes one commit. Active work goes back to `todo`, and a note in any other status keeps it; add `--status blocked` or `--status shelved` for the answer to question 3. A new note starts in `todo`. (`kb shelve` is the older name of the same command.) Earlier handoffs stay in the note, so the history of the work reads top to bottom.

Leave out any section that would be empty. Keep each line short and factual; this is a working note, not a report.

### 4. Link what it touches

Add a link labeled "blocked by" to anything the work waits on, and plain links to notes the next session should read. Use `--dry-run` first if you are linking more than two notes.

Attach the work's pull request, if it has one, so the next session finds it from the note: `kb attach "<title>" https://github.com/owner/repo/pull/142 --agent <name>`. Attaching the same link again changes nothing.

### 5. Confirm to the user

Tell the user in one or two lines: the note's title and where it sits, its status, and the next step you recorded. If you left uncommitted work, say where. If you guessed any answer in step 1, say which.

## Resuming work

1. `kb resume "<title>" --json`. It returns the note, its newest handoff, its links and backlinks, and open comment threads, and sets the status to `active`.
2. Read the newest handoff first, then "Tried and ruled out", then any open comments.
3. Check the state is still true: the branch exists, the PR is still open, tests behave as described. If something has changed since the handoff, tell the user before acting on it.
4. Tell the user in one line what you are picking up and the first step, then start.
5. When the work finishes, set the status to `done` and append a short "Outcome" section with what shipped and where. If it stops again, hand it off again.

## Blocked

If work cannot continue until something outside it happens (a review, a decision, another fix), add `--status blocked`, add a link labeled "blocked by" to the note it waits on, and say in the handoff exactly what would unblock it.

## Example

```bash
kb --agent claude-code handoff "Sync conflict resolution" \
  --summary "Three-way merge works for body text; frontmatter merge still drops list fields." \
  --next "Write a failing test for tag merging, then fix merge_frontmatter()" \
  --tag sync --tag bug \
  --parent "Sync engine design" \
  --meta repo=kb --meta branch=fix/frontmatter-merge \
  --json
```
