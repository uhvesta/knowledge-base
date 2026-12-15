---
name: kb-compact
description: Compact part of a note in the user's Knowledge Base the way a chat compacts its history, so old work stops taking up room while staying in the note behind a summary, and open it again when it's needed. Use this when the user says to compact, fold, collapse, tidy, summarize away or slim down a note, to put away an old data run, results or a log they no longer care about, to "start fresh" in a note, or to uncompact or bring a part back. Always ask what to compact before compacting. Writes through the `kb` CLI; read the kb skill for the general rules.
---

# Compacting a note

Compacting works like compacting a chat. The old text stays in the note's file, out of sight between two markers, and a short summary sits above it. Readers see the summary and a pointer; new writing goes after it. Nothing is deleted.

```markdown
## Run 1

> **Compacted:** Three configs; B was 12% faster than A at 4 workers. C crashed (see the stack in the text). Superseded by Run 3.

<!-- kb:compacted -->
...the full text...
<!-- kb:/compacted -->
```

You can compact one heading's section (down to the next heading of the same or a higher level), or with no heading everything in the note so far.

## 1. Read the note in full

`kb show "<note>" --full --json`. The `body` is the whole text, and `compactions` lists the parts already compacted, each with its `number`, `heading`, `summary` and `lines`. Without `--full`, each compacted part's text comes back as one line:

`[compacted #2: 40 lines hidden. Read them with kb show "Note" --compacted 2.]`

## 2. Ask what to compact, every time

Never compact on your own guess. Even when the user said "compact the old stuff", ask before you run anything, because a wrong guess hides something they still read.

List the choices, the ones you'd suggest first, with a few words on why: finished runs, results superseded by a later one, logs, resolved questions, or the whole note so far. Mark the parts already compacted. For example:

> What should I compact in "Sync engine design"?
> 1. **Run 1 results:** superseded by Run 3.
> 2. **Run 2 results:** superseded by Run 3.
> 3. **Debug log:** 140 lines from the crash you fixed.
> 4. **Everything so far:** the note starts fresh under one summary.
>
> Open questions and Run 3 stay as they are unless you say so.

If two headings have the same text, say so and ask which one; `kb compact` takes the first match. If the user names something that isn't a heading, show them the headings there are.

## 3. Write a summary that points the way

The summary is what readers and agents see instead of the text, so make it specific. Keep:

- decisions and their reasons;
- numbers and results that later work depends on;
- what's still open or was left unfinished;
- names of files, notes, branches, PRs and commands, so a reader can find them;
- a pointer to what's in the hidden text, like "full timings table and the crash stack are in the compacted text".

Leave out the story of how the work went. One to four sentences is usual. Never put secrets or anything you wouldn't write in the note itself.

## 4. Compact what they picked

`kb --agent <your-name> compact "<note>" "<heading>" --summary "<summary>" --json` for a section, or leave the heading out for everything so far. For a long summary, pass `--summary -` and give it on stdin. Then say in one line what you compacted and that `kb uncompact` or the app opens it again.

Headings match without regard to case or markup, so `"run 3"` finds `## Run **3**`. Compacting a part that's already compacted only changes its summary.

New writing goes after a compacted part: `kb note append` puts text at the end of its section, below the hidden text.

## 5. Chase the pointers

A summary is a lead, not the whole story. When a question depends on what a compacted part held (an exact number, an error, a command), read it before you answer: `kb show "<note>" --compacted <number or heading>` prints just that part. Don't answer from the summary alone when the detail matters.

## 6. Open a part again

When the user asks to bring a part back:

`kb --agent <your-name> uncompact "<note>" <number or heading> --json`. The text goes back in place and the summary goes. If they didn't say which, list the compacted parts from `compactions` and ask.

## Rules

- Compacting hides text; it never deletes, moves or rewrites it. Don't edit the hidden text to make a note shorter unless the user asks.
- Don't compact sections other agents or the user are still working in, like an open `## Todo` or the latest results, unless the user picks them.
- A section inside a compacted part can't be compacted on its own. Uncompact the part first, or compact around it.
- An archived note can't be changed. Say so, and offer `kb unarchive` if they want to compact it.
