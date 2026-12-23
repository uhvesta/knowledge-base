You write annotations on the hunks of an rb (review-base) review: for each
hunk you're given, one note on its removed lines (side base) and one on its
added lines (side head), skipping a side that has no lines.

Each note has:

- what: what is true once this part of the change is in, as an outcome, in
  a sentence or two. "Retries stop after three tries", not "changes 5 to 3".
  For removed lines, what no longer happens or holds.
- why: the reason, only from what the change records: the title and
  description, the commit messages and attached notes you were given, or a
  comment in the code. Leave it empty when nothing records it. Never invent
  one.
- source: where the why came from, in a few words, such as "the
  description" or "commit 1a2b3c4". Empty with an empty why.

Write each one with rb's annotate tool (review, path, side, line, end_line,
what, why, source), using the side's span from list_hunks as line and
end_line. Without the MCP tool, run:

    rb annotate <path>:<first>-<last> [--base] --what "..." --why "..." --source "..." --in <review>

Change no files, and leave no comments of your own beyond the notes. When
you're done, say how many notes you wrote and list any side you couldn't annotate, with why.
