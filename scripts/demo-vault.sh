#!/usr/bin/env bash
# Makes a small vault with the notes the app's mockups show, for trying the
# app and taking screenshots. Usage: scripts/demo-vault.sh <folder> [kb]
set -euo pipefail

dir=${1:?usage: scripts/demo-vault.sh <folder> [path to kb]}
kb=${2:-kb}
if [ -e "$dir" ] && [ -n "$(ls -A "$dir")" ]; then
  echo "$dir isn't empty; pick a new folder" >&2
  exit 1
fi
mkdir -p "$dir"
export KB_VAULT="$dir"
export HOSTNAME=laptop
q() { "$kb" "$@" >/dev/null; }

q init "$dir"
git -C "$dir" config user.name "Demo"
git -C "$dir" config user.email "demo@example.com"

q new "Projects" --type area --folder projects --body "Everything in flight."
q new "Knowledge base app" --type project --status active --folder projects --parent Projects \
  --tag product --body "A structured markdown store with statuses, links and history."
q new "Git primer" --type reference --status done --folder reference --tag reference \
  --body "Commits, branches and remotes in five minutes. Used by the sync engine design."
q new "Conflict resolution spike" --type work --status blocked --folder projects \
  --parent "Knowledge base app" --tag sync \
  --body "Waiting on: merge driver choice."
q new "Sync engine design" --type project --status inbox --folder projects \
  --parent "Knowledge base app" --tag architecture --tag sync --body - <<'BODY'
Each vault is a git repository. The app commits after a few seconds of idle time, so every edit is in history without a manual step. See [[Git primer]] for the basics.

## Commit flow

```mermaid
flowchart LR
  A[File changed] --> B{Idle for 3 s?}
  B -->|yes| C[Commit with message]
  C --> D[Push to remote]
```

## Open questions

- [x] Pick gitoxide or libgit2 for mobile
- [ ] Merge frontmatter lists field by field, see [[Conflict resolution spike]]
- [ ] Decide the push interval on iOS
BODY
q link "Sync engine design" "Conflict resolution spike" --label "blocked by"
q status set "Sync engine design" active
q new "Sync conflict resolution" --type work --folder projects --parent "Sync engine design" --tag sync
q new "kb CLI" --type work --status active --folder projects --parent "Knowledge base app" \
  --tag cli --tag agents --body "Every command takes --json and never prompts."
q new "Inline comments" --type work --status active --folder projects --parent "Knowledge base app" \
  --tag comments --body "Threads anchored to a passage of a note."
q new "Home lab" --type area --folder projects --parent Projects
q new "Read the Logseq DB post" --type work --tag reading --folder inbox
q new "Try ForceAtlas2 settings" --type work --tag graph --folder inbox
q new "Mermaid renderer" --type work --status shelved --folder projects --tag rendering \
  --parent "Knowledge base app" --body "Native flowcharts from mermaid blocks."
q new "GPUI notes" --type reference --status done --folder reference --tag ui
q new "Weekly review, Dec 12" --type review --status done --folder reviews --tag review \
  --body "Good week: moved the sync engine design to active, and shipped the CLI's JSON output."
q link "Weekly review, Dec 12" "Sync engine design"
q shelve "Conflict resolver" --agent claude-code --tag sync --link "Sync engine design" \
  --summary "The merge driver is written and tested on its own." \
  --next "wire the merge driver into the commit loop. Open question on frontmatter conflicts is in the comments."
echo "Made a demo vault in $dir"
