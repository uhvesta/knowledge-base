---
name: kb-compact
description: Compact finished or stale sections of a note in the user's Knowledge Base so they stop taking up room, while keeping them, and open them again when they're needed. Use this when the user says to compact, fold, collapse, tidy or slim down a note, to put away an old data run, results or a log they no longer care about, or to uncompact or bring a section back. Always ask which sections before compacting. Writes through the `kb` CLI; read the kb skill for the general rules.
---

# Compacting a note

A compacted section stays in the note's file, but `kb show` prints it as one line and the app draws it closed behind a chevron. It's the way to set aside finished work, like an old data run, without deleting it: the note reads short again, and the section is one command away.

Compacting is by heading. A section runs from its heading down to the next heading of the same or a higher level, so compacting `## Run 3` also hides any `### ...` under it.

## 1. Read the note in full

`kb show "<note>" --full --json`. The `body` is the whole text, and `compacted` lists the headings already compacted. Without `--full`, compacted sections come back as one line each.

## 2. Ask which sections, every time

Never compact on your own guess. Even when the user said "compact the old stuff", ask before you run anything, because a wrong guess hides something they still read.

List the note's sections as choices, with the ones you'd suggest first and a few words on why: finished runs, results superseded by a later one, logs, resolved questions. Mark the ones already compacted. For example:

> Which sections of "Sync engine design" should I compact?
> 1. **Run 1 results:** superseded by Run 3.
> 2. **Run 2 results:** superseded by Run 3.
> 3. **Debug log:** 140 lines from the crash you fixed.
>
> Open questions and Run 3 stay open unless you say so.

If two headings have the same text, say so and ask which one; `kb compact` takes the first match. If the user names something that isn't a heading, show them the headings there are.

## 3. Compact what they picked

`kb --agent <your-name> compact "<note>" "<heading>" --json`, once for each section. Then say in one line which sections you compacted, and that `kb uncompact` or the chevron in the app opens them again.

Headings match without regard to case or markup, so `"run 3"` finds `## Run **3**`.

## 4. Open a section again

When the user asks to bring a section back, or you need what's in it:

- To read it without changing anything, `kb show "<note>" --full --json`.
- To open it for good, `kb --agent <your-name> uncompact "<note>" "<heading>" --json`. If they didn't say which, list the compacted sections (`compacted` in `kb show --json`) and ask.

## Rules

- Compacting changes only how the note is drawn. Don't delete, move or rewrite text to make a note shorter unless the user asks for that.
- Don't compact sections other agents or the user are still working in, like an open `## Todo` or the latest results, unless the user picks them.
- An archived note can't be changed. Say so, and offer `kb unarchive` if they want to compact it.
