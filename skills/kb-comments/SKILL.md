---
name: kb-comments
description: Work through the comments the user left on notes in their Knowledge Base, making the changes they ask for and answering their questions. Use this when the user says they left comments, reviewed or marked up a doc, wants feedback addressed, or asks you to go through, answer, resolve or apply comments on a note in kb. Edits and replies through the `kb` CLI; read the kb skill for the general rules.
---

# Working through comments

The user comments on rendered notes in the desktop or web app: each thread quotes a passage and holds their comment and any replies. Your job is to act on every open thread, answer it, and resolve the ones that are done, so the user can see at a glance what's settled and what still needs them.

## 1. Find the threads

If the user named a note, use it. If not, ask which, or look for notes with open threads they've been working on: `kb ls --status active --json`, then `kb comments list <note> --open --json` on the likely ones.

```bash
kb comments list "<note>" --open --json   # every open thread
kb comments show <thread> --json          # one thread: its quote, comments and replies
kb show "<note>" --json                   # the note as it is now
```

Read every open thread before changing anything; later comments can change what earlier ones mean. Work through threads written by people. Threads an agent started (an earlier review, for example) only need action where a person replied to them.

## 2. Decide what each thread needs

- **A change to the note** you can make: make it, reply with what you changed, and resolve.
- **A change to code or something outside the note** ("this should be async", "rename this in the API"): do it only if the user asked you to apply comments to the code too; otherwise reply with what it would take and leave the thread open.
- **A question you can answer:** answer it in the thread. Resolve it only if the answer settles it and nothing in the note needs to change; if the answer means the note was unclear, fix the note too.
- **A question only the user can answer, or a change you disagree with:** reply with your reasoning or the options, and leave the thread open. Never resolve a thread just to clear the list.
- **Unclear:** ask in the thread what they meant, and leave it open.

## 3. Make the changes

Small, local edits keep the other threads anchored, since each thread finds its passage by its quoted text. Prefer `kb note append` for additions. For edits inside the body, rewrite the note once with all the changes rather than once per thread:

```bash
cp "$(kb whoami --json | jq -r .vault)/$(kb show "<note>" --json | jq -r .note.path)" updated.md   # a copy of the current file; edit the copy
kb --agent <your-name> --dry-run note write "<note>" --body - < updated.md
kb --agent <your-name> note write "<note>" --body - < updated.md
```

Edit the copy, never the vault's own file, and keep the frontmatter as it was. Check the dry-run diff touches only what the comments asked for.

## 4. Reply and resolve

```bash
kb --agent <your-name> comments reply <thread> --resolve --body - <<'R'
Done: <what changed, in a sentence>.
R
kb --agent <your-name> comments reply <thread> --body - <<'R'
<your answer or question>
R
```

Keep replies short and specific: what you changed, or the one thing you need from them.

## 5. Report

Tell the user how many threads you resolved, and list the ones still waiting on them, each with the question in a few words.
