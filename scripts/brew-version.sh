#!/usr/bin/env bash
# Checks the version Homebrew installed against the one a release asked to
# check: the same, or a newer one when the tap has moved on to a later
# release since (a check GitHub ran late, waiting for a Mac). Older fails.
#   scripts/brew-version.sh WANT HAVE
set -euo pipefail
want=$1
have=$2
if [ "$have" = "$want" ]; then
  echo "Installed $have."
  exit 0
fi
newest=$(printf '%s\n%s\n' "$want" "$have" | sort -V | tail -n 1)
if [ "$newest" = "$have" ]; then
  echo "::notice::The tap has moved on from $want to $have since this check was asked for, so it checked $have."
  exit 0
fi
echo "Wanted $want, and Homebrew installed $have." >&2
exit 1
