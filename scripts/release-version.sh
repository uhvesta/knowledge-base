#!/usr/bin/env bash
# Works out whether a commit on main is released, and as which version.
#
# The series in release.toml, like "0.2", says which minor version releases
# are in. The next release is the newest vX.Y.N tag in that series plus one,
# or X.Y.0 when the series has none yet. A commit is not released when:
#   - it already has a release tag,
#   - it isn't newer than the series' newest release (an old commit's CI run
#     again), or
#   - nothing that ships changed since that release: docs, tests, CI and
#     these release files alone don't make one.
#
# Prints version=… and release=true|false, and appends them to
# $GITHUB_OUTPUT when that is set. Needs the tags, so check out with
# fetch-depth 0.
#
#   scripts/release-version.sh [commit]
set -euo pipefail
cd "$(dirname "$0")/.."

commit=$(git rev-parse "${1:-HEAD}^{commit}")

series=$(sed -n 's/^series *= *"\(.*\)" *$/\1/p' release.toml)
if ! [[ $series =~ ^[0-9]+\.[0-9]+$ ]]; then
  echo "release-version: release.toml's series must be like \"0.2\", not \"$series\"" >&2
  exit 1
fi

# The paths that don't change what ships.
not_shipped='(\.md$|^docs/|^\.github/|/tests/|^release\.toml$|^scripts/release-version\.sh$|^scripts/set-version\.sh$|^scripts/homebrew\.sh$|^LICENSE$|^rustfmt\.toml$|^\.gitignore$)'

output() {
  echo "version=$1"
  echo "release=$2"
  if [ -n "${GITHUB_OUTPUT:-}" ]; then
    { echo "version=$1"; echo "release=$2"; } >> "$GITHUB_OUTPUT"
  fi
}

# A series that is behind one already released is a mistake, not a
# release: 0.1.x after 0.2.0 would read as the newest.
newest=$(git tag -l 'v[0-9]*.[0-9]*.[0-9]*' | sed 's/^v//' | grep -E '^[0-9]+\.[0-9]+\.[0-9]+$' | sort -V | tail -1 || true)
if [ -n "$newest" ]; then
  newest_series=${newest%.*}
  if [ "$(printf '%s\n%s\n' "$series" "$newest_series" | sort -V | tail -1)" != "$series" ]; then
    echo "release-version: release.toml says $series, but $newest is already out" >&2
    exit 1
  fi
fi

last=$(git tag -l "v$series.*" | sed "s/^v$series\.//" | grep -E '^[0-9]+$' | sort -n | tail -1 || true)
if [ -z "$last" ]; then
  echo "release-version: $series has no release yet, so this is $series.0."
  output "$series.0" true
  exit 0
fi

next="$series.$((last + 1))"
tag="v$series.$last"
if git tag --points-at "$commit" | grep -qE '^v[0-9]+\.[0-9]+\.[0-9]+$'; then
  echo "release-version: $commit is released already."
  output "$next" false
  exit 0
fi
if ! git merge-base --is-ancestor "$tag" "$commit"; then
  echo "release-version: $commit is older than $tag, so it isn't released."
  output "$next" false
  exit 0
fi
shipped=$(git diff --name-only "$tag" "$commit" | grep -Ev "$not_shipped" || true)
if [ -z "$shipped" ]; then
  echo "release-version: nothing that ships changed since $tag."
  output "$next" false
  exit 0
fi
echo "release-version: changed since $tag:"
echo "$shipped" | sed 's/^/  /'
output "$next" true
