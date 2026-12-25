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
# Each workspace crate's entry in the lock file is its name, then its
# version; agent-setup and host-link are shared by kb and rb, and
# review-names and review-query are rb's own.
sed -i.bak -E "/^name = \"(knowledge-base[a-z-]*|review-base[a-z-]*|review-names|review-query|agent-setup|host-link)\"$/{n;s/^version = \".*\"/version = \"$version\"/;}" Cargo.lock
# The VS Code extension ships with each release too.
sed -i.bak -E "s/^  \"version\": \".*\",$/  \"version\": \"$version\",/" editors/vscode/package.json
rm -f Cargo.toml.bak Cargo.lock.bak editors/vscode/package.json.bak
echo "set-version: $version"
