# review-base for VS Code

Colours what a review changed in the Explorer you already use: changed files
yellow, new ones green, deleted ones red, with a letter beside each. Folders
take the colour of what changed inside them.

It needs the `rb` command (see [review-base](../../crates/rb/README.md)).

- **Review: Check Out Pull Request…** checks one out and opens it.
- **Review: Open Review…** opens a review you checked out before.
- **Review: Review This Repository Against a Branch…** marks what your
  branch and working tree changed.
- **Mark as Seen** (right-click a file or folder) takes its colour off.
- **Open Changes Against Base** shows a file's diff against the base.

The Source Control view lists the files left to review, deletions struck
through, and the gutter shows each file's changes against the base.

Over SSH it runs on the remote computer, beside `rb`.

Install it from a release's `review-base-<version>.vsix`:

```sh
code --install-extension review-base-<version>.vsix
```

Settings: `reviewBase.rbPath` if `rb` isn't on PATH, and
`reviewBase.refreshSeconds` for how often it looks again.
