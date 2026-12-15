---
name: kb-pull
description: Pull notes from the user's Knowledge Base into this session to work from them. Use this when the user says to pull, load, fetch, open or read a note, doc, plan or spec "from kb" or "from my notes", to work from a design doc kept there, to check what changed in a note since they last looked, or to write a note out to a file in the repo. Reads through the `kb` CLI; read the kb skill for the general rules.
---

# Pulling from the Knowledge Base

Pulling brings a note, and what hangs off it, into your working context so you can act on it. It changes nothing in the vault unless the user asks you to write the note out to a file.

## 1. Find the note

`kb find "<words>" --json`. If more than one note matches and the user's words don't settle it, list the candidates (title, type, status, parent) and ask which. Pick by id from then on.

## 2. Read it with its context

```bash
kb show "<note>" --json                 # body, frontmatter, links, backlinks
kb comments list "<note>" --open --json # what's still being discussed
kb attachments "<note>" --json          # files and links attached to it
kb tree --json                          # where it sits, and its children
```

Read the body in full. Then read what it depends on, only as far as the task needs: notes it links to with labels such as "blocked by" or "depends on", its parent when the note assumes the parent's context, and attachments that the task is about (`kb attachments "<note>" <name> -o <path>` writes one out).

Open comment threads are part of the document: a decision in a thread can overrule the body. Mention any that bear on what you're about to do.

## 3. What changed since last time

When the user asks what changed, or you're picking up from an earlier pull:

```bash
kb log "<note>" --json                  # who changed it and when
kb diff "<note>" --at <commit>          # everything since that commit
```

Say who made each change: the log names a person (`human:<login>`) or an agent (`agent:<name>`).

## 4. Write it out, when asked

If the user wants the note as a file (to edit in the repo, or to hand to a tool), write the body to the path they name and record the version you wrote:

```bash
kb show "<note>" --json | jq -r .body > docs/design.md
kb log "<note>" --limit 1 --json        # note this commit: the kb-push skill compares against it
```

Writing a file in the repo is a change to their code, so only do it when they asked for a file.

## 5. Tell the user

Say what you pulled in a line (title, and anything you also read), then get on with the task the note is for. Don't paste the note back to the user; they have it.

## 6. Write back when you're done

Once the work the note is for is done, or you stop, update the note: append what you did, decided or learned under a heading such as "Progress", tick the to-dos you finished (`kb todo done "<note>" <n>`), and set its status if it changed. In Claude Code the kb plugin's Stop hook reminds you if you read a note and wrote nothing back.
