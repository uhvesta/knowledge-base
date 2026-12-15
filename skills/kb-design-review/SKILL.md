---
name: kb-design-review
description: Review a design doc, plan, RFC or spec kept in the user's Knowledge Base and leave the review as comment threads on the passages it's about. Use this when the user asks you to review, critique, poke holes in, sanity-check or give feedback on a design doc or plan in kb, or says they're reviewing one and want a second reader. Comments through the `kb` CLI and never rewrites the doc unless asked; read the kb skill for the general rules.
---

# Reviewing a design doc

A review in the Knowledge Base is a set of comment threads, each anchored to the passage it's about, so the author sees your point right where it applies and can answer, fix and resolve it in the app. You leave the doc's text alone unless the user asks you to make changes.

## 1. Read it properly

```bash
kb find "<words>" --json                 # if the user didn't name the note exactly
kb show "<doc>" --json                   # the doc, its links and backlinks
kb comments list "<doc>" --json          # threads already there, open and resolved
```

Read the whole doc before commenting. Read what it links to when its argument depends on it (the problem statement it answers, a decision it builds on). If the doc describes code in this repository, check its claims against the code; a review that catches "this function doesn't exist" is worth more than ten style notes.

Don't repeat a point an existing thread already makes. Add to that thread with `kb comments reply` if you have something new.

## 2. Ask what kind of review, if it isn't clear

If the user only said "review this", a quick question saves a review they didn't want: a full critique, or only blocking problems? Anything to focus on (security, migration, cost, API shape)? If they're reviewing it themselves and want a second reader, ask whether your comments should go on the doc where the author sees them, or come back to them first. If they already said, don't ask.

## 3. What to look for

- **The problem:** is it stated, and does the design solve that problem rather than a nearby one?
- **Gaps:** failure modes, rollback, migration of existing data, concurrency, limits, security and privacy, observability, how it's tested.
- **Alternatives:** were the obvious ones considered, and is the reason for rejecting them sound?
- **Claims:** numbers, behavior of existing code and dependencies, compatibility. Check what you can.
- **Clarity:** terms used before they're defined, steps a reader can't follow, decisions left implicit.

Rank what you find. Lead with anything that would make the design fail or need redoing; keep nits few and mark them as nits.

## 4. Leave the comments

One thread per point, anchored to the shortest exact passage it's about. `--quote` must be words that appear in the doc's body exactly as written, inside one paragraph and with no markdown symbols such as `**`, `` ` `` or `[[` in them, so it matches both the file and the rendered note. Pick a run of plain words.

```bash
kb --agent <your-name> comments add "<doc>" --quote "<exact passage>" --body - <<'C'
Blocking: <the problem, in a sentence or two>. <What would fix it, or the question to answer.>
C
```

Start each comment with its weight: **Blocking**, **Question**, **Suggestion** or **Nit**. Say why, briefly, and propose a fix where you have one. One point per thread, so each can be resolved on its own.

For a point about the whole doc rather than a passage (a missing section, the overall approach), anchor it to the title line or the first sentence of the summary.

## 5. Summarize to the user

In a few lines: how many threads you left, how many are blocking, and the one or two that matter most. Don't repeat every comment; they're on the doc. If the user wants the doc updated from the review, that's the kb-comments skill's job once the threads have answers.
