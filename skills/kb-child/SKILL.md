---
name: kb-child
description: Split a piece of work off to a child session through the user's Knowledge Base, or work as that child session. Use this when the user wants a child session, a sub-task for another agent, to fan work out, to "spin off", "start a new session for" or "hand this part to another agent", or when a session is started on a child note to do its work and report back. Writes the child's brief as a note under the parent work through the `kb` CLI; read the kb skill for the general rules.
---

# Child sessions

A child session is a separate agent session that does one part of a larger piece of work. The Knowledge Base is how the two talk: the parent writes a child note with a brief, the child works from it and writes its result back, and the parent reads the result. Neither session needs to see the other's conversation.

## As the parent: starting a child

### 1. Agree the split

Before writing anything, settle with the user, in one message with your proposal so they can just say yes:

- **What the child does,** in one sentence, and what is out of its scope.
- **Where it works:** this repository and branch, another branch, or another repository. Two sessions editing the same files on one branch will collide, so propose a separate branch or worktree when they'd touch code.
- **What "done" means:** a pull request, a note with findings, a passing test.
- **Whether it may finish on its own** (open a PR, commit) or should stop and report first.

### 2. Write the child note

The child note goes under the parent's work note, so it shows as its child in the tree. Its body is the brief: everything the child needs, since it starts with nothing but this note.

```bash
kb --agent <your-name> new "<child title>" --type work --status inbox \
  --parent "<parent work note>" --tag <tag> --body - --json <<'BRIEF'
<What to do, in one or two sentences, and why it matters to the parent work.>

## Scope
- In: ...
- Out: ...

## Where
- Repo: ...  Branch: ... (create it from ...)
- Key files: ...
- Run tests with: ...

## Done when
- ...

## Report back
Append a "Result" section to this note, set it to done, and add a line under
"Child work" on the parent note. Stop and ask the user before anything outside
the scope above.
BRIEF
kb --agent <your-name> meta set "<child title>" repo=<repo> branch=<branch> --json
```

Add a "Child work" section to the parent note listing the child, so the parent's own handoff shows what's out with whom.

### 3. Give the user the way to start it

You can't start another session yourself. Give the user one line to start it, for the agent they use, for example:

```
claude "Use the kb-child skill to work on the kb note '<child title>'"
```

`codex`, `copilot` and Antigravity take the same sentence as their first message.

### 4. Pick up the result

When the user says the child is done, or you resume the parent, read the child note: `kb show "<child title>" --json`, its "Result" section, and its open comments. Check its result (the PR exists, tests pass) before building on it.

## As the child: doing the work

1. `kb resume "<child title>" --json` reads the brief, its newest handoff if any, and open comments, and sets it active. Read the parent note too (`kb show "<parent>" --json`) for context, but your scope is the brief.
2. If the brief is unclear or conflicts with what you find, ask the user before working around it.
3. Keep to the scope and the branch. If you find something outside it that matters, note it in your result rather than doing it.
4. When done, append the result and report back:

```bash
kb --agent <your-name> note append "<child title>" --section "Result" --body - <<'R'
<What you did, where it is (branch, PR), and anything the parent needs to know.>
R
kb --agent <your-name> status set "<child title>" done
kb --agent <your-name> note append "<parent>" --section "Child work" --body - <<'R'
- <child title>: done. <one line on the result>
R
```

Attach the pull request to the child note if you opened one. If you have to stop before you're done, use the kb-handoff skill on the child note instead, and say so on the parent.
