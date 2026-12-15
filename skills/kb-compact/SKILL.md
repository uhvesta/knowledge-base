---
name: kb-compact
description: Compact part of a note in the user's Knowledge Base into a pill, the way a chat compacts its history, so old work stops taking up room but stays one explicit step away, and open or uncompact a pill when it's needed. Use this when the user says to compact, fold, collapse, tidy, summarize away or slim down a note, to put away an old data run, results or a log they no longer care about, to "start fresh" in a note, to read what a pill holds, or to uncompact or bring a part back. Always ask what to compact before compacting. Writes through the `kb` CLI; read the kb skill for the general rules.
---

# Compacting a note into pills

Compacting moves part of a note out of the note and keeps it aside in the vault. In its place a pill points to it:

```markdown
{{compacted:a3f9c2|Run 1: B was 12% faster than A at 4 workers; C crashed. Superseded by Run 3.}}
```

The pill is all the note holds of that text. A section's pill goes at the bottom of the note; a run of text compacted in place leaves its pill right where the text was, inside the sentence or on a line of its own. Pills can be moved anywhere in the note, even into a sentence. Nothing is deleted: `kb expand` reads what's behind a pill, and `kb uncompact` puts it back where the pill is. People click a pill in the app to open it in place.

You can compact one heading's section (the heading and everything down to the next heading of the same or a higher level), with no heading everything in the note so far, or any run of text where it is: a few words, a sentence, a list, some lines, headings or not. Compacting takes the pills inside along, so pills end up inside pills.

## 1. Read the note

`kb show "<note>" --json`. The `body` is the note with its pills closed, and `pills` lists them, each with its `id` and `label`.

## 2. Ask what to compact, every time

Never compact on your own guess. Even when the user said "compact the old stuff", ask before you run anything, because a wrong guess hides something they still read.

List the choices, the ones you'd suggest first, with a few words on why: finished runs, results superseded by a later one, logs, resolved questions, or the whole note so far. For example:

> What should I compact in "Sync engine design"?
> 1. **Run 1 results:** superseded by Run 3.
> 2. **Run 2 results:** superseded by Run 3.
> 3. **Debug log:** 140 lines from the crash you fixed.
> 4. **Everything so far:** the note starts fresh with one pill.
>
> Open questions and Run 3 stay as they are unless you say so.

If two headings have the same text, say so and ask which one; `kb compact` takes the first match. If the user names something that isn't a heading, show them the headings there are.

## 3. Write a label that points the way

The pill's label is what readers and agents see instead of the text, so make it specific. Keep:

- decisions and their reasons;
- numbers and results that later work depends on;
- what's still open or was left unfinished;
- names of files, notes, branches, PRs and commands, so a reader can find them.

Leave out the story of how the work went. One or two sentences on one line. Never put secrets or anything you wouldn't write in the note itself. Without `--summary`, the pill says the heading, or for text compacted in place its first few words.

## 4. Compact what they picked

`kb --agent <your-name> compact "<note>" "<heading>" --summary "<label>" --json` for a section, or leave the heading out for everything so far. For a long label, pass `--summary -` and give it on stdin.

For a run of text that isn't a section, compact it in place:

- `kb --agent <your-name> compact "<note>" --text "<exact text>" --summary "<label>" --json` takes that exact text, copied from the `body` of `kb show --json`, markup and all. If it's in the note more than once, the error says how many times: add `--occurrence N` (from 1) or give more of the text.
- `kb --agent <your-name> compact "<note>" --lines A-B --summary "<label>" --json` takes whole lines A to B of the body, counting from 1 at the body's first line (the `body` of `kb show --json`, after the frontmatter). `--lines 7` is one line.

The text can't cut a pill token or a code block in half: take all of it or none. Without `--summary`, the pill says the text's first few words. Then say in one line what you compacted and that it can be opened with a click in the app, `kb expand` or `kb uncompact`.

Headings match without regard to case or markup, so `"run 3"` finds `## Run **3**`. New writing goes in the note as usual; the pill stays where it is.

## 5. Expand pills on purpose

A label is a lead, not the whole story. `kb show` never opens a pill. When a question depends on what a pill holds (an exact number, an error, a command), open it before you answer:

`kb expand "<note>" <pill id or label>`

It prints the text one level down. Pills inside it stay closed: expand each one you need, one at a time. Don't answer from a label alone when the detail matters, and don't expand pills you don't need.

## 6. Uncompact

When the user asks to bring a part back:

`kb --agent <your-name> uncompact "<note>" <pill id or label> --json`. The text goes back exactly where the pill is, and the kept-aside copy goes. A pill inside another pill uncompacts into that pill's text. If they didn't say which, list the pills and ask.

## Rules

- Compacting moves text aside; it never deletes or rewrites it. Don't edit kept-aside text unless the user asks.
- Ask before compacting a run of text too, quoting what you'd take.
- Don't compact sections other agents or the user are still working in, like an open `## Todo` or the latest results, unless the user picks them.
- Moving a pill means editing the note's text: keep the `{{compacted:id|label}}` token whole.
- Links inside compacted text don't count as the note's links until it's uncompacted.
- An archived note can't be changed. Say so, and offer `kb unarchive` if they want to compact it.
