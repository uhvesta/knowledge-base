---
name: kb-goal
description: Turn a messy problem into a short goal note in the user's Knowledge Base, with the outcome wanted, how to tell it's solved, what not to do, the evidence, and ideas. Use this when the user pastes a stack trace, an error, a log, a bug report, a complaint or a half-formed idea and wants it condensed, written up, made clear, turned into a goal or put in kb as something to solve, or says "kb goal this". It investigates first and asks only what is being solved and why. Writes through the `kb` CLI; read the kb skill for the general rules.
---

# Goals

The user hands you a mess. You hand back a note that says what should be true when it's solved and how anyone can check. They shouldn't have to write details or make small decisions: those are yours.

Don't fix the problem. The note is the job.

## 1. Investigate

Before any question, and without changing anything of theirs:

- **Existing notes:** `kb find "<word>" --json` with one or two distinctive words (a function, an error phrase, a feature). Every word must match, so try a few short searches. If a note already covers this problem, go to "Already noted".
- **The source:** the code, logs and files the input points at, recent changes, and the user's other vaults (`kb vaults --json`) if the trouble is in one.
- **The failure:** see it happen, on a copy in a scratch folder. If that would take more than a few minutes, skip it and call the failure a Guess. kb remembers every vault it opens, so `kb vaults rm` the copy after.

Stop when you can write the goal and its check. Finding the fix is later work.

## 2. Ask only if the goal forks

Write the goal for each way of reading the input. If the evidence picks one, or one note with a check for each covers them all, don't ask. Most bugs need no question.

A loose idea usually names a feature, not a problem. Work out what goes wrong without it. If two different problems would make someone want it, that's a fork, so ask which one they have, even if you have a favorite.

Ask only **what is being solved** or **why it matters**. How it works, the title, place, tags, wording, numbers and severity are yours to decide. Never ask for constraints: use the ones they gave and the ones you find.

One question at a time, two at most. It must make sense to someone who has forgotten the input:

> <What you found, in a sentence or two.> That could be two different goals:
>
> 1. **<Outcome A>** (my guess). For example, <a real moment: what they'd do and see>.
> 2. **<Outcome B>**. For example, <the same moment, turning out differently>.
>
> I'm asking because <what gets built or skipped depending on the answer>. Which one are we solving? "Yes" takes 1.

If nobody is there to answer, take your guess and say so in the note.

## 3. Write the note

```markdown
<The goal: one sentence saying what is true once it's solved, and for whom.>

## Solved when
- <a check with a yes or no answer: do this, see that. Today: what happens instead.>

## Don't
- Don't <something whoever solves this might do>: <why>.

## Evidence
- **Seen:** <a fact, and where: file:line, a command and its output, who said it>
- **Guess:** <what you believe but didn't confirm, and what would confirm it>

## Ideas
- <a way to get there>
```

Aim for 150 words and never pass 200. One check is best and three is the most; the same goes for the other sections. Run `wc -w draft.md` as its own step and cut before you create the note. Drop anything that wouldn't change what someone does, starting with setup steps and details they could work out.

- **Goal:** the outcome, never the fix. "Any note opens, whatever characters it holds", not "Use char_indices in snippet()".
- **Solved when:** one line a stranger or an agent could act on: the input, the action, the result. No "works properly" or "is faster". If the exact commands don't fit, attach them as a file and keep the line readable without it.
- **Don't:** a limit on the solution, such as a tempting shortcut that would hurt something else. Put the user's in as they said them. Add your own only when the code, the notes or the project's rules back it, and end it with "(guess)". A don't that only restates the goal or good practice is noise. If there's none, leave the section out.
- **Evidence:** why this is worth solving. Seen means you ran it, read it or the user said it, their answer to your question included. The rest is a Guess: a likely cause, a number you picked.

```bash
kb --agent <your-name> new "<title>" --type goal --status todo \
  --parent "<project>" --tag <tag> --body - --json < draft.md
```

If the input was longer than a line or two, attach it so nothing is lost. Work on a scratch copy, with every secret (tokens, passwords, keys, `?token=` in URLs, personal data) replaced by `[removed]`:

`kb --agent <your-name> attach "<title>" raw-input.txt --no-mention --json`

## Already noted

Don't make a second note. Run its "Solved when" checks again, append only what's new to its Evidence (`kb note append "<note>" --section "Evidence" --body -`), and attach the new input under a new name.

If the note was `done` and a check fails, set it back to `todo`. If they all pass, leave it `done` and tell the user what's different about this report, such as an older version. Change the goal only if the new input shows it was wrong.

## 4. Confirm

First, anything they need now: their data is safe, a workaround, a secret to replace, a `done` note that isn't. Then the note's title, the goal, the "Solved when" lines, and any guess the goal rests on. An unrelated problem you ran into gets one line at the end. Nothing else.
