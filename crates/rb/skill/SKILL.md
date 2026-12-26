---
name: rb
description: >-
  Review pull requests and local branches with review-base (rb): check a pull
  request out in its own folder, list the files it changed that nobody has
  marked as seen, read a file as it was at the base, and mark files as seen.
  Use when the user asks to review, check out or look at a pull request, or
  to see what a branch changed, when they ask you to pull, fetch, read,
  address or answer their review comments or feedback, and when they ask you
  to self-review or review your own change. Also use it to open your own
  change for the user to review, like a pull request, with rb submit.
---

# review-base (rb)

`rb` checks each pull request out in its own folder (a worktree of one shared
clone) and keeps track of which changed files have been looked at. The user's
editor colours the same files, so marking a file as seen clears it for them
too. Work only through the `rb` CLI, and pass `--json` to read its output.

## Commands

```sh
export RB_AGENT_SESSION="<your session id>"   # first, once: tags what you do below (strongly encouraged)
rb --json submit --title "Failed copies are retried" --what "..." --why "..." --approach "..." --tested "..." --as "<your name>"  # open your branch for review
rb --json pr 12                         # in a checkout of the repository
rb --json pr owner/repo#12              # anywhere; or the pull request's address
rb --json pr owner/repo#12 --tag jira:SYNC-412   # a review someone asked for goes in External reviews, tagged
rb link                                 # the review's link in rb web, like http://localhost:7420/owner/repo/pull/7
rb link 7 --file src/sync.rs --line 9   # a link to one line of one file
rb link 7 8 9                           # one link to a list of several reviews
rb link --filter "is:external jira:SYNC-412"   # one link to every review a filter keeps
rb --json comments jira:SYNC-412        # every open conversation in those reviews, with its diff hunk
rb link --comments --filter jira:SYNC-412 --order 12,11   # one link to those conversations, reviews in your order
rb tag 7 jira:SYNC-412 kb:"Rate limiting"   # tag a review: any key:value; case doesn't matter
rb --json ls is:external jira:SYNC-412  # reviews a filter keeps, as rb web's search bar takes it
rb stack view 7                         # the stack a review is in, bottom to top
rb --json local                         # the repository you're in, against its default branch
rb --json local --base release/1.2
rb --json status                        # changed files not yet seen, in the review you're in
rb --json status --all                  # every changed file
rb base path/to/file                    # the file as it was at the base, to diff against
rb --json clear path/to/file            # mark files (or a folder) as seen
rb --json clear --undo path/to/file
rb --json ls                            # every review
rb path 12                              # a review's folder
rb rm 12                                # remove a checkout
rb pull                                 # the open comments as one prompt: what to answer and change
rb --json comments                      # open comments, on the line each belongs to now
rb comment path/to/file:42 --as "<your name>" Text of the comment
rb comment path/to/file:42 --base --as "<your name>" On the line as it was
rb comment path/to/file:40-48 --as "<your name>" -  # several lines; Markdown from stdin
rb context                              # what the review is about: PR description, notes, links, files
rb context add --text - --title "Summary" --as "<your name>"   # attach a note in Markdown, from stdin
rb context add --kb "<note>" | --url <url> | --file <path>    # attach a Knowledge Base note, link or file
rb reply 3 --as "<your name>" Text of the reply
rb resolve 3 --as "<your name>" --reason "Renamed it to retry_copy as asked."  # only once it's fully handled
rb --json sessions 7                    # the agent sessions that worked on review 7
rb review --self                        # how to review your own change, as a prompt
rb comment path/to/file:42 --self-review --as "<your name>" Text  # a self-review comment
```

Every review has rb's own number, shown by `rb ls`: `7` and `#7` name review
7 in any command, and `owner/repo#12` names GitHub's pull request 12. When you
tell the user about a review, a file or a comment, give them its `rb link`, so
one click opens it in rb web. When you add or touch several reviews, hand
the user one `rb link 7 8 9` or `rb link --filter ...` for all of them.

## Self reviews and external reviews

rb keeps two lists. Self reviews are the user's own changes (`rb submit`,
`rb local`); external reviews are pull requests someone asked them to review
(`rb pr`). `--self` or `--external` puts a review in the other one. On an
external review your comments stay pending in rb until the user posts them to
GitHub themselves: never post, close, rebase or merge for them.

Tag reviews with what they're about, such as `jira:SYNC-412` or `kb:<note
name>`, so the user can filter by it; pass your session so they see who
tagged it. Filters: `is:open`, `is:closed`, `is:archived`, `is:self`,
`is:external`, `is:pending`, `repo:owner/name`, `number:7,8`, `session:ID`,
any `key:value` tag, or a bare word. `rb comments FILTER` and its link
(`rb link --comments`) also take `is:resolved`, `is:pending`, `is:posted`,
`is:self-review`, `author:`, `session:` and `path:` for the conversations.
`--order 12,11,9` on either link puts those reviews first, in that order;
a wrong entry is skipped, never an error, so the user still sees everything.

## Tag your work (strongly encouraged)

Tagging is optional, but do it every time: the user can then trace each
review, commit, comment and reply back to the session that made it, copy its
id and resume that session. Set your session id once, before your first rb
command:

```sh
export RB_AGENT_SESSION="<your session id>"
export RB_AGENT_META="tool=<your tool>,model=<your model>,resume=<the command that resumes this session>"
```

If your shell doesn't keep variables between commands, pass
`--meta session=<id>` on each `submit`, `comment`, `reply` and `resolve`
instead (MCP: the `meta` field of `submit_pull_request`, `add_comment` and
`resolve_comment`). Add `tool`, `model`, `link`, `resume` or any other
`key=value` you know. Use your real session id and leave out what you don't
know rather than guess. It stays with the review, on this computer.

`rb pr` prints the folder: `cd` there to read and run the code. Deleted files
are written back read-only so they can still be read; git ignores them.

## Reviewing

1. Check the pull request out with `rb pr`, then `rb status` for what's left.
2. For each file, read it and `rb base <file>` to see what it was. Read
   `rb comments` first, and leave what you find as comments on the lines it
   concerns, under your own name with `--as`; the user sees them in their
   editor and in `rb web`.
3. Mark only the files you actually reviewed with `rb clear`. Don't clear
   files the user hasn't asked you to review; they use the marks too.

Comments are Markdown: lists, `code` and fenced blocks show as written in the
editors and in `rb web`. Give `-` as the text and write it on stdin to keep
line breaks.

## Opening a pull request in rb

When you finish a change and the user wants to review it, or asks you to open
a pull request in rb, run `rb submit` in the repository with a title, the
sections of the description, and `--as` your name (MCP:
`submit_pull_request`). `rb submit --help` says what goes in each section:
`--what`, `--why`, `--approach` and `--tested` are always there, and
`--when-it-fails`, `--tradeoffs` and `--gotchas` only when there's something
to say. It reviews your branch against its base, like
`rb local`, and prints the review's number and link: give the user the link.
Run it again after more commits to update the review in place: the number
stays, the new commits show in it, and you can change the title or any
section by naming it. It doesn't push or open anything on GitHub. Tag it with your
session, as in Tag your work above, and keep the same session when you run it
again.

## What the review is about

`rb context` shows what's attached to the review: the pull request's
description, which rb keeps in step with GitHub, and Knowledge Base notes,
links, files and notes people or agents attached. Read it before you review.
When the user asks for a summary or write-up of a change, attach it with
`rb context add --text -` (MCP: `add_context` with kind `note`) so it shows in
About this review; don't attach things they didn't ask for. `rb pull` includes
the context ahead of the comments.

## Reviewing your own change

When the user asks you to self-review, or to review your own work before
they read it, run `rb review --self` (MCP: `self_review`) and follow it. Look
for bugs, missed cases, risks and choices the user should know about, and
leave each as a comment on its line with `--self-review` (MCP: `add_comment`
with `self_review` true). Don't change code during a self-review, and leave
nothing that only praises or restates the code. The user accepts or dismisses
each one, and can answer it; `rb pull` gives back the ones they accepted or
answered, and leaves out the ones they dismissed or haven't looked at yet.

## Answering the user's comments

When the user asks you to pull their comments, fetch their feedback, or
address or answer what they left, run `rb pull` in the review's folder (or
`rb pull --in <review>`; the MCP tool `pull_comments` gives the same). It
prints every open comment with the code around its line and the replies so
far. Then, for each one:

- Some are questions: answer them, after reading the code. Don't change code
  to answer a question unless the comment asks for that.
- The rest ask for a change: make it, then say what you changed.
- A comment marked as from your self-review is one you left that the user
  accepted or answered: act on it and on what they said.
- Reply on the comment with `rb reply <id> --as "<your name>" ...`, so the
  answer shows on its line in their editor and in `rb web`.
- Once a comment is fully handled, such as a change made exactly as asked,
  you may resolve it with `rb resolve <id> --as "<your name>" --reason "..."`
  (MCP: `resolve_comment` with `reason`). The reason is required: one or two
  sentences, at most 280 characters, saying clearly what you changed or why it
  no longer applies. It shows as the thread's last message. Leave questions,
  disagreements and anything you're unsure of open for the user.

## On a remote computer

If `rb remote` says this computer uses a host, every review command runs on
the host's reviews: `rb submit` pushes the branch first, and `rb pull`,
`rb reply` and `rb resolve` work on the host's review of the current branch.
Commit before you submit, since only pushed commits reach the host. To set a
computer up for this, follow the `remote-setup` skill.

`rb --help` and `rb <command> --help` list every command and flag.
