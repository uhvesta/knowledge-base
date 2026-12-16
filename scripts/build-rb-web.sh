#!/usr/bin/env bash
# Builds the page `rb web` serves into crates/rb/web/dist, which rb
# includes when it's compiled. The built page is committed, so building
# rb needs neither Node nor npm; run this after changing crates/rb/web.
#
#   scripts/build-rb-web.sh          build
#   scripts/build-rb-web.sh --check  fail if dist doesn't match the source
set -euo pipefail

cd "$(dirname "$0")/../crates/rb/web"
if [ ! -d node_modules ] || [ package-lock.json -nt node_modules ]; then
  npm ci --no-audit --no-fund
fi

if [ "${1:-}" != "--check" ]; then
  node build.mjs
  exit 0
fi

# gzip's bytes can differ between zlib versions, so compare what's inside.
before=$(mktemp -d)
after=$(mktemp -d)
trap 'rm -rf "$before" "$after"' EXIT
unpack() {
  for f in dist/*; do
    case "$f" in
      *.gz) gzip -dc "$f" >"$1/$(basename "$f" .gz)" ;;
      *) cp "$f" "$1/" ;;
    esac
  done
}
unpack "$before"
node build.mjs >/dev/null
unpack "$after"
if ! diff -rq "$before" "$after"; then
  echo "crates/rb/web/dist is out of date: run scripts/build-rb-web.sh and commit it." >&2
  exit 1
fi
echo "crates/rb/web/dist matches its source."
