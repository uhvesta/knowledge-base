// Builds the page rb web serves into dist/: the page, its script and
// styles with Monaco inside, and Monaco's worker, each gzipped, plus
// dist/assets.rs, which rb includes. scripts/build-rb-web.sh runs this.
//
// Monaco comes with its editor features and the syntax colouring for its
// languages, which load as each is needed; its language services (the
// TypeScript, CSS, HTML and JSON checkers) stay out, since a read-only
// review doesn't need them and they'd triple the size.

import * as esbuild from "esbuild";
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import crypto from "node:crypto";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const editor = path.join(here, "node_modules/monaco-editor/esm/vs/editor");
const out = path.join(here, "dist");
const work = path.join(here, "dist/.build");

// editor.main.js without the language services, the LSP client, and the
// editing features a read-only page never uses.
const editing = [
  "codeAction", "codelens", "colorPicker", "dnd", "dropOrPasteInto", "format", "gpu", "inlayHints",
  "inlineCompletions", "inlineProgress", "inPlaceReplace", "insertFinalNewLine", "inspectTokens",
  "iPadShowKeyboard", "linkedEditing", "parameterHints", "rename", "snippet", "suggest",
  "toggleHighContrast", "caretOperations", "linesOperations", "comment", "indentation",
  "multicursor", "unusualLineTerminators", "floatingMenu", "placeholderText", "middleScroll",
];
const dropped = new RegExp(`/(${editing.join("|")})/`);
const entry = fs
  .readFileSync(path.join(editor, "editor.main.js"), "utf8")
  .split("\n")
  .filter((line) => !/monaco-lsp-client|languages\/features\/|export \{ __src_languages_features|export \{ index as lsp \}/.test(line))
  .filter((line) => !(line.startsWith("import './contrib/") || line.startsWith("import './standalone/browser/")) || !dropped.test(line))
  .join("\n");

const monacoEntry = {
  name: "monaco-entry",
  setup(build) {
    build.onResolve({ filter: /^\.\/monaco\.js$/ }, () => ({ path: "monaco", namespace: "monaco-entry" }));
    build.onLoad({ filter: /.*/, namespace: "monaco-entry" }, () => ({ contents: entry, resolveDir: editor, loader: "js" }));
  },
};

fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(work, { recursive: true });

// Every file's name carries a hash of what's in it, so a browser can keep
// each for good and still gets the new one after an upgrade.
await esbuild.build({
  entryPoints: { "editor.worker": path.join(editor, "editor.worker.js") },
  bundle: true,
  format: "iife",
  minify: true,
  target: ["es2022"],
  outdir: work,
  entryNames: "[name]-[hash]",
  legalComments: "linked",
  logLevel: "warning",
});
const built = () => fs.readdirSync(work);
const worker = built().find((n) => /^editor\.worker-.*\.js$/.test(n));
await esbuild.build({
  entryPoints: { app: path.join(here, "src/app.js") },
  bundle: true,
  format: "esm",
  splitting: true,
  minify: true,
  target: ["es2022"],
  outdir: work,
  entryNames: "[name]-[hash]",
  chunkNames: "chunk-[hash]",
  assetNames: "[name]-[hash]",
  publicPath: "/assets/",
  loader: { ".ttf": "file" },
  define: { RB_WORKER: JSON.stringify("/assets/" + worker) },
  legalComments: "linked",
  plugins: [monacoEntry],
  logLevel: "warning",
});
const script = built().find((n) => /^app-.*\.js$/.test(n));
const style = built().find((n) => /^app-.*\.css$/.test(n));
fs.writeFileSync(
  path.join(work, "index.html"),
  fs
    .readFileSync(path.join(here, "src/index.html"), "utf8")
    .replace('"/assets/app.css"', JSON.stringify("/assets/" + style))
    .replace('"/assets/app.js"', JSON.stringify("/assets/" + script)),
);

const kinds = {
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".html": "text/html; charset=utf-8",
  ".ttf": "font/ttf",
  ".txt": "text/plain; charset=utf-8",
};
const files = fs.readdirSync(work).sort();
const rows = [];
let total = 0;
for (const name of files) {
  const kind = kinds[path.extname(name)] || (name.endsWith(".LEGAL.txt") ? kinds[".txt"] : null);
  if (!kind) throw new Error(`build.mjs doesn't know what ${name} is`);
  const raw = fs.readFileSync(path.join(work, name));
  // From what's inside, since gzip's bytes can differ between zlib versions.
  const etag = crypto.createHash("sha256").update(raw).digest("hex").slice(0, 16);
  const gz = zlib.gzipSync(raw, { level: 9 });
  // A fixed time in the gzip header, so a rebuild with no changes is the same.
  gz.writeUInt32LE(0, 4);
  fs.writeFileSync(path.join(out, name + ".gz"), gz);
  total += gz.length;
  const served = name === "index.html" ? "/index.html" : "/assets/" + name;
  rows.push(`    (${JSON.stringify(served)}, ${JSON.stringify(kind)}, ${JSON.stringify(etag)}, include_bytes!(${JSON.stringify(name + ".gz")})),`);
}
fs.writeFileSync(
  path.join(out, "assets.rs"),
  "// Written by crates/rb/web/build.mjs: the page rb web serves, gzipped.\n" +
    "// Each is its path, its type, a hash of what's in it, and its bytes.\n" +
    "pub static ASSETS: &[(&str, &str, &str, &[u8])] = &[\n" +
    rows.join("\n") +
    "\n];\n",
);
fs.rmSync(work, { recursive: true, force: true });
console.log(`rb web: ${files.length} files, ${(total / 1024).toFixed(0)} KB gzipped`);
