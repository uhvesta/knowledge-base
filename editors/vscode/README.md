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
- **Comments**: rb's comments show under their lines, an agent's
  included. Click the gutter beside a line to add one; reply and resolve in
  the thread. They're the same comments as `rb comments` and `rb web`.
  A thread someone else answered since you last did says **New**, and the
  status bar counts them; reply or press **Ack** (the eye) to mark it read.

The Source Control view lists the files left to review, deletions struck
through, and the gutter shows each file's changes against the base.

Over SSH it runs on the remote computer, beside `rb`.

Install it with `rb`, which fetches the extension that matches it and
installs it in each VS Code it finds (or `--editor cursor` and so on):

```sh
rb install vscode
```

Or without `rb` on this computer yet:

```sh
curl -fsSLo /tmp/review-base.vsix https://github.com/uhvesta/knowledge-base/releases/latest/download/review-base.vsix
code --install-extension /tmp/review-base.vsix
```

Settings: `reviewBase.rbPath` if `rb` isn't on PATH, and
`reviewBase.refreshSeconds` for how often it looks again.
