#!/usr/bin/env bash
# Stamps a version on every crate in the workspace, in Cargo.toml and
# Cargo.lock, so a release's binaries report the version they ship as.
#
#   scripts/set-version.sh 0.2.2
set -euo pipefail
cd "$(dirname "$0")/.."

version=${1:?usage: scripts/set-version.sh X.Y.Z}
if ! [[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "set-version: $version is not X.Y.Z" >&2
  exit 1
fi

sed -i.bak "/^\[workspace.package\]/,/^\[/ s/^version = \".*\"/version = \"$version\"/" Cargo.toml
# Each workspace crate's entry in the lock file is its name, then its version.
sed -i.bak "/^name = \"knowledge-base[a-z-]*\"$/{n;s/^version = \".*\"/version = \"$version\"/;}" Cargo.lock
rm -f Cargo.toml.bak Cargo.lock.bak
echo "set-version: $version"
