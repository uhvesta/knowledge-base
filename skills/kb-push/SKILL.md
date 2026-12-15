---
name: kb-push
description: Push a document from this session into the user's Knowledge Base as a note, or update the note it came from. Use this when the user asks to push, save, publish, upload or "put in kb" a design doc, plan, spec, RFC, write-up, meeting notes or a markdown file from the repo, or to sync a file they edited locally back into kb. Asks where the note goes when that isn't clear. Writes through the `kb` CLI; read the kb skill for the general rules.
---

# Pushing a document into the Knowledge Base

Pushing turns something you or the user wrote in this session (a design doc, a plan, a file in the repo, a summary) into a note the user can read, comment on and track in the app. All the rules of the kb skill apply: `--json` on reads, `--agent <your-name>` on writes, never delete, never write secrets.

## 1. Know what you're pushing

Settle the source first: a file path, a document you drafted in this conversation, or a section of one. Read it in full. If it holds secrets, tokens, internal hostnames the user wouldn't want stored, or other people's personal data, stop and ask what to leave out.

## 2. Find where it goes

Search before you create: `kb find "<subject words>" --json`, and `kb ls --type doc --json` for docs in the same area.

- **One clear match** (same subject, or a note whose `source` metadata is this file): update it.
- **Several possible matches, or none and no obvious parent:** ask the user before writing. Ask in one message, with your best guess as the default so they can just say yes:
  - New note, or update one of the matches (name them)?
  - Its title, if new.
  - Which note it goes under (the parent in the tree). Offer the likely project.
  - Its type (`doc` unless it's a `decision`, `meeting`, `reference` or `project`) and two to four tags.
  If your agent has a tool for asking the user with choices, use it.
- **The user already said where:** don't ask again.

## 3. Write it

A new note:

```bash
kb --agent <your-name> new "<title>" --type doc --parent "<parent>" \
  --tag <tag> --tag <tag> --body - --json < <file>
kb --agent <your-name> meta set "<title>" source=<repo-relative path> --json   # when it came from a file
```

Updating a note: the body replaces the old one, so preview first.

```bash
kb show "<note>" --json                      # read what's there now, comments included
cp "$(kb whoami --json | jq -r .vault)/$(kb show "<note>" --json | jq -r .note.path)" new.md   # a copy of the current file; edit the copy
kb --agent <your-name> --dry-run note write "<note>" --body - < new.md
```

`kb note write` replaces the whole file, frontmatter included, so start from a copy of the current file as above and change only the body below its frontmatter; never drop its id, status, tags or links. If the diff removes most of the body, or removes text that open comment threads quote, tell the user what will go and ask before writing. Then run it without `--dry-run`.

Add links to notes the document refers to (`kb link`), and attach anything it depends on rather than pasting it in: diagrams as files, the pull request it describes as a link (`kb attach "<note>" <url>`).

## 4. Tell the user

One or two lines: the note's title, whether it's new or updated, where it sits in the tree, and that they can open it in the app to comment. If they will comment, mention that the kb-comments skill answers those comments later.

## Pushing back a pulled note

If the user pulled a note into a file with the kb-pull skill and edited it, push compares against the version they pulled: `kb log "<note>" --json` shows whether anyone changed the note since. If someone did, show the user both changes and ask which to keep before writing; never overwrite another person's edit silently.
