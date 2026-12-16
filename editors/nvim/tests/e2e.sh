#!/usr/bin/env bash
# Neovim against a real review: a repository with a change, reviewed with
# `rb local`. Needs rb on PATH or RB, and nvim.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rb=${RB:-rb}
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export RB_HOME="$work/rb" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
export GIT_AUTHOR_NAME=Ada GIT_AUTHOR_EMAIL=ada@example.com GIT_COMMITTER_NAME=Ada GIT_COMMITTER_EMAIL=ada@example.com
repo="$work/repo"
mkdir -p "$repo/src"
cd "$repo"
git init -q -b main
echo before > src/a.txt
echo kept > b.txt
git add -A && git commit -qm main
git checkout -qb work
echo after > src/a.txt
echo new > src/c.txt
"$rb" local --base main >/dev/null
RB="$rb" nvim --headless -u NONE -l "$here/e2e_spec.lua"
