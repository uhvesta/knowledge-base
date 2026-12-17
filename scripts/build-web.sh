#!/usr/bin/env bash
# Builds the browser app into target/web, which `kb serve --web-dir target/web`
# serves, and which a release build of kb embeds with KB_WEB_DIST=target/web.
# Builds rb web's new editor into target/web-rb too, which rb embeds with
# RB_WEB_DIST=target/web-rb, the editor `rb web` serves.
# target/web is under the repository even when CARGO_TARGET_DIR puts cargo's
# own output elsewhere.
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

cargo build --profile web --target wasm32-unknown-unknown -p knowledge-base-web -p review-base-web --locked
rm -rf "$out"
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section --out-dir "$out" --out-name kb \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/web/kb_web.wasm"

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
  // Anything that goes wrong while the app starts shows on the page, not
  // only in the console, so a failed start never looks like a blank page.
  const loading = document.getElementById("loading");
  let failed = false;
  const fail = (what) => {
    if (failed) return;
    failed = true;
    loading.style.cssText += ";z-index:10;background:#fbfbfd;padding:24px;text-align:left;white-space:pre-wrap;color:#c0392b";
    loading.textContent = "Knowledge Base couldn't start in this browser.\n\n" + what +
      "\n\nThe desktop app and the kb command still work.";
    document.body.appendChild(loading);
  };
  const error = console.error.bind(console);
  console.error = (...parts) => {
    error(...parts);
    const text = parts.map(String).join(" ");
    if (/panicked at|initialization failed|Tried WebGPU/.test(text)) fail(text);
  };
  addEventListener("error", (e) => fail(String(e.error ?? e.message)));
  addEventListener("unhandledrejection", (e) => fail(String(e.reason)));
  setTimeout(() => {
    if (!failed && !document.querySelector("canvas")) {
      fail("It didn't draw its window within 20 seconds. Reload to try again.");
    }
  }, 20000);
  import("/kb.js")
    .then((kb) => kb.default())
    .then(() => { if (!failed) loading.remove(); }, (e) => fail(String(e)));
</script>
</body>
</html>
HTML

# kb serve sends these gzipped to browsers, which all take gzip, and
# unpacks them for anything else, so the kb binary carries them once.
gzip -9 -n "$out/kb_bg.wasm" "$out/kb.js"

echo "build-web: $out ($(du -sh "$out" | cut -f1))"

# rb web's new editor.
rb=target/web-rb
rm -rf "$rb"
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section --out-dir "$rb" --out-name rb \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/web/rb_web.wasm"
cat > "$rb/index.html" <<'HTML'
<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<title>rb web</title>
<style>
  html, body { margin: 0; height: 100%; overflow: hidden; background: #1f1f1f; }
  #loading { position: fixed; inset: 0; display: grid; place-items: center;
    font: 13px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; color: #9d9d9d; }
</style>
</head>
<body>
<div id="loading">Opening the review…</div>
<script type="module" src="/start.js"></script>
</body>
</html>
HTML
# A file of its own, as rb web's page rules allow no script in the page.
cat > "$rb/start.js" <<'JS'
// Anything that goes wrong while the editor starts shows on the page, not
// only in the console, so a failed start never looks like a blank page.
const loading = document.getElementById("loading");
let failed = false;
const fail = (what) => {
  if (failed) return;
  failed = true;
  loading.style.cssText += ";z-index:10;background:#1f1f1f;padding:24px;text-align:left;white-space:pre-wrap;color:#f14c4c";
  loading.textContent = "rb web's new editor couldn't start in this browser.\n\n" + what +
    "\n\nrb web --classic still works.";
  document.body.appendChild(loading);
};
const error = console.error.bind(console);
console.error = (...parts) => {
  error(...parts);
  const text = parts.map(String).join(" ");
  if (/panicked at|initialization failed|Tried WebGPU/.test(text)) fail(text);
};
addEventListener("error", (e) => fail(String(e.error ?? e.message)));
addEventListener("unhandledrejection", (e) => fail(String(e.reason)));
setTimeout(() => {
  if (!failed && !document.querySelector("canvas")) {
    fail("It didn't draw its window within 20 seconds. Reload to try again.");
  }
}, 20000);
import("/rb.js")
  .then((rb) => rb.default())
  .then(() => { if (!failed) loading.remove(); }, (e) => fail(String(e)));
JS
# rb web sends every file gzipped, so all of them are.
gzip -9 -n "$rb"/*
echo "build-web: $rb ($(du -sh "$rb" | cut -f1))"
