---
name: kb-capture
description: Capture something in the user's Knowledge Base for later, such as an idea, a follow-up, a decision and its reason, a lesson learned, a gotcha, or a note to their future self. Use this when the user says to remember, jot down, note for later, save for the future, add to the backlog, record a decision or "don't let me forget", or when you finish work and something worth knowing next time came out of it. Writes through the `kb` CLI; read the kb skill for the general rules.
---

# Notes for the future

A note for later is only useful if it can be found when it's needed and read without the conversation it came from. Write it for someone who wasn't here: the user in three months, or another agent.

## 1. Decide what kind of note it is

| What | Type | Status | Example title |
|---|---|---|---|
| An idea or something to do later | `idea` or `work` | `todo` | "Cache search results per vault" |
| A decision and why it was made | `decision` | `done` | "Use gitoxide for mobile sync" |
| A lesson, gotcha or how-to | `reference` | `done` | "Notarizing fails with a stale keychain" |
| Something to come back to on a date | `work` | `todo`, with `due=YYYY-MM-DD` | "Check the free tier limits again" |

If it's something broken, or a wish whose problem isn't clear yet, use the kb-goal skill instead.

Reuse the types already in the vault (`kb ls --json` shows them) when one fits better.

## 2. Look before you write

`kb find "<subject words>" --json`. If a note on the same subject exists, add to it (`kb note append "<note>" --section "<heading>"`) instead of starting a second one. Ideas pile up into duplicates fast.

## 3. Put it where it'll be found

Give it a parent: the project or area it belongs to, so it shows up in that part of the tree. Add a link to the note it came out of (the work it was learned on, the doc it's about), and two to four tags that already exist where they fit.

If there's no obvious home, or the user's words could fit two places, ask in one short question with your best guess ("Under 'Sync engine design'?"). For a quick "jot this down", don't hold the user up with more than that.

## 4. Write it so it stands alone

- **Title:** what someone would search for, not when it happened.
- **First lines:** the point in one or two sentences. For a decision, the decision and the main reason. For a follow-up, what to do and what would trigger it.
- **Then the context:** what was tried or considered, the evidence (an error message, a link, a number), and what would change the conclusion. Attach logs, screenshots or pull requests rather than pasting them.
- **Dates and versions:** write them out ("as of kb 0.2.5, Dec 2026"); "now" and "recently" mean nothing later.

```bash
kb --agent <your-name> new "<title>" --type decision --status done \
  --parent "<project>" --link "<note it came from>" --tag <tag> --body - --json <<'NOTE'
We chose X over Y because Z.

## Considered
- Y: ... (why not)

## Would change if
- ...
NOTE
kb --agent <your-name> meta set "<title>" due=2027-03-01 --json   # only for a dated follow-up
```

## 5. Confirm

One line: the title and where it went. Nothing more unless they asked.
