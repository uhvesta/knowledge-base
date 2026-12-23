---
name: rb-annotate
description: >-
  Annotate every hunk of a review-base (rb) review with what it does and why:
  a note on each hunk's removed lines and one on its added lines, stating the
  outcome each part is for and the reason the change records, so a reviewer
  can read the intent beside the code. Hands the writing to a cheap helper
  agent. Use when the user asks you to annotate, explain, narrate or label
  the hunks, the diff or the changes of a pull request or review, or to say
  what and why for each change.
---

# Annotate a review's hunks

An annotation sits on one side of one hunk: its removed lines (side `base`)
or its added lines (side `head`). Each says two things:

- **What:** what is true once this part of the change is in. The outcome,
  declared, not a retelling of the code. "Retries stop after three tries",
  not "Changes the loop bound from 5 to 3". For removed lines, what is no
  longer true: "Sync no longer waits for the lock before reading".
- **Why:** the reason, taken only from what the change records: the pull
  request's title and description, its commit messages, notes attached to
  the review, and comments in the code itself. Leave it empty when nothing
  records it. rb shows that as "not recorded", which is useful to the
  reviewer. Never guess a reason and present it as recorded. Give the
  source in a few words: "the description", "commit 1a2b3c4", "note Sync
  retries".

A note is a comment marked as a hunk note, so the person can reply to it
and resolve it like any other. Until someone answers it, it needs nobody,
`pull_comments` (`rb pull`) leaves it out, and posting the review to GitHub
leaves it behind unless they ask (`rb post --notes`). Once they reply, it
comes back to you like any comment. The person can hide notes in rb web.

## Steps

1. **List the hunks.** With rb's MCP server, call `list_hunks` with the
   review. Without it, run `rb hunks --json --in <review>`. You get every
   hunk with its `removed` and `added` spans (`null` when a side has no
   lines), `why_from` (the title, description, attached notes and every
   commit message) and `annotator` (the helper the person set at install).
2. **Pick the helper.** Write the notes through a cheap helper agent, not
   yourself, in this order:
   1. The agent or model the person names in their request.
   2. Otherwise `annotator` from step 1: the agent `rb install
      --annotator` set, with its model if one was set.
   3. Otherwise `rb-annotator`, which rb's `review-base` plugin brings to
      Claude Code (on Haiku; it may be listed as
      `review-base:rb-annotator`) and Copilot CLI, and `rb install` writes
      for Codex (low reasoning effort).
   4. If none of those exists, start a helper on the cheapest, fastest
      model your tool offers: in Claude Code, the Agent tool with
      `model: "haiku"`.
   If your tool can't start helpers at all, write the notes yourself and
   tell the person that.
3. **Hand out the hunks.** Give each helper a batch of about 20 hunks,
   whole files together, with the review's name, `why_from` and the hunks'
   lines. Run batches side by side when the tool allows. Each helper calls
   `annotate` once per side (or `rb annotate <path>:<first>-<last> [--base]
   --what ... --why ... --source ... --in <review>`), with the side's
   span from `list_hunks` as `line` and `end_line`. Where a side has a note
   already, rb rewrites it if nobody has answered it, and keeps it as it is
   if it's resolved or answered (outcome `kept`), so running this again adds
   none twice and opens none that was closed.
4. **Check none is missing.** Call `list_hunks` with `missing: true` (or
   `rb hunks --missing --json`). If `counts.missing` isn't 0, hand the rest
   to a helper again, then check again. `stale` lists unanswered notes
   whose lines left the change: take them off with `remove_annotations`.
5. **Read a few.** Spot-check notes against the code. Fix any that only
   retell the code, or that give a why nothing records, with `annotate` on
   the same lines.
6. **Tell the person** in a line or two: how many hunks, how many sides
   have a recorded why and how many don't, and anything the change left
   unexplained that they may want to ask about. Point them to the review in
   rb web, where the notes show under their lines.

## Writing good notes

- One or two short sentences each. Present tense, plain words.
- Group by outcome, not by line: a hunk that renames a variable in ten
  places has one what.
- A deleted file gets one note on its removed side: what goes away.
- A pure removal still gets a what: what no longer happens.
- Moved code: say where it went, not what it does again.
- Generated files, lockfiles and snapshots: what regenerated them, if
  recorded, in a few words.
