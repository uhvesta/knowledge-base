#!/usr/bin/env bash
# Builds the browser app into target/web, which `kb serve --web-dir target/web`
# serves, and which a release build of kb embeds with KB_WEB_DIST=target/web.
#
# Needs the wasm32-unknown-unknown target (rustup target add
# wasm32-unknown-unknown) and wasm-bindgen-cli at the version in Cargo.lock
# (cargo install wasm-bindgen-cli --version 0.2.130 --locked).
set -euo pipefail

cd "$(dirname "$0")/.."
out=target/web
want=$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/"/, "", $3); print $3; exit }' Cargo.lock)
have=$(wasm-bindgen --version 2>/dev/null | awk '{ print $2 }' || true)
if [ "$have" != "$want" ]; then
  echo "build-web: needs wasm-bindgen-cli $want (found ${have:-none})." >&2
  echo "  cargo install wasm-bindgen-cli --version $want --locked" >&2
  exit 1
fi

cargo build --profile web --target wasm32-unknown-unknown -p knowledge-base-web --locked
rm -rf "$out"
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section --out-dir "$out" --out-name kb \
  target/wasm32-unknown-unknown/web/kb_web.wasm

cat > "$out/index.html" <<'HTML'
<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<title>Knowledge Base</title>
<style>
  html, body { margin: 0; height: 100%; overflow: hidden; background: #fbfbfd; }
  @media (prefers-color-scheme: dark) { html, body { background: #1c1c1e; } }
  #loading { position: fixed; inset: 0; display: grid; place-items: center;
    font: 13px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; color: #86868b; }
</style>
</head>
<body>
<div id="loading">Opening your vault…</div>
<script type="module">
  import start from "./kb.js";
  start().then(
    () => document.getElementById("loading")?.remove(),
    (error) => {
      document.getElementById("loading").textContent =
        "Knowledge Base couldn't start in this browser: " + error;
    },
  );
</script>
</body>
</html>
HTML

# kb serve sends these gzipped to browsers, which all take gzip, and
# unpacks them for anything else, so the kb binary carries them once.
gzip -9 -n "$out/kb_bg.wasm" "$out/kb.js"

echo "build-web: $out ($(du -sh "$out" | cut -f1))"
