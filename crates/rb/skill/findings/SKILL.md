---
name: rb-findings
description: >-
  Put another review's findings inline in review-base (rb): after a code
  review skill, a linter or your own self-review has listed what it found,
  put each finding on its line in rb as a self-review comment the person
  accepts, dismisses or answers, without reviewing again. Use when the user
  asks to put review findings inline, in rb, in review-base, on the lines, or
  chains this skill after another review, such as "review this, then
  rb-findings".
---

# Put a review's findings inline in rb

Another review has already run and said what it found. Your job is only to
hand those findings to rb, each on its line. Don't review again, don't add
findings of your own, don't drop any, and don't change code.

## 1. Collect the findings

Take them from the review that ran just before, in this conversation: its
report, its list, or the file it wrote. For each one, keep:

- **file**: relative to the repository's top, as the review named it.
- **line**: the line in the file as it is now. For several lines, `start_line`
  and `line` as the last.
- **side**: `base` only for a line the change removed, counted in the old
  file. Leave it out otherwise.
- **body**: the finding in the review's own words, in Markdown. Keep its
  reasoning and any suggested fix. Don't shorten it.
- **severity** and **title**, when the review gave them.

A finding with no file or line still goes in, with only its body. rb puts it
on the review itself.

## 2. Hand them to rb, all at once

With the rb MCP server, call `add_findings` once with the whole list, the
repository's folder as `folder` (or `review` when you know its number), and
`meta` with your session id.

Without it, write the list as JSON and run:

```
rb findings findings.json --as "NAME OF THE REVIEW" --meta '{"session": "SESSION_ID"}'
```

or pipe it: `... | rb findings --as "NAME OF THE REVIEW"`. `--as` names who
found them, such as the review skill's name. Run it in the repository, and
rb uses that branch's review, or makes one for what the branch changed. Plain
lines like `src/main.rs:12: text` work too, when JSON isn't to hand.

Running it again adds only findings that aren't there yet, so it's safe to
repeat after a second review. A finding the person dismissed doesn't come
back.

## 3. Say what happened

In a sentence or two: how many went on their lines, how many were already
there, how many went on the review because they had no line, and rb's link.
The findings wait in rb for the person to accept, dismiss or answer. Nothing
goes to GitHub; don't post them.
