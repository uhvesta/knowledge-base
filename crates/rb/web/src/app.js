// rb web's page: the review's folder tree beside Monaco, with file tabs,
// the Inline, Split and File views, and comments on lines. Everything it
// shows comes from rb's own reviews through the server's small API, and
// the server tells it when a checkout changes.

import "./app.css";
import * as monaco from "./monaco.js";
import { hunks, baseToHead } from "./diff.js";

self.MonacoEnvironment = {
  getWorker() {
    // eslint-disable-next-line no-undef -- build.mjs puts its hashed name here.
    return new Worker(RB_WORKER);
  },
};

const $ = (id) => document.getElementById(id);
const el = (tag, props = {}, ...children) => {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k === "class") node.className = v;
    else if (k === "text") node.textContent = v;
    else if (k.startsWith("on")) node.addEventListener(k.slice(2), v);
    else if (v !== undefined && v !== null && v !== false) node.setAttribute(k, v === true ? "" : v);
  }
  for (const child of children.flat()) {
    if (child !== null && child !== undefined && child !== false) {
      node.append(child instanceof Node ? child : document.createTextNode(String(child)));
    }
  }
  return node;
};

const KIND = { modified: "M", added: "A", deleted: "D", renamed: "R" };
const stored = (key, fallback) => {
  try {
    return localStorage.getItem("rb." + key) ?? fallback;
  } catch {
    return fallback;
  }
};
const store = (key, value) => {
  try {
    localStorage.setItem("rb." + key, value);
  } catch {}
};

const state = {
  reviews: [],
  host: "",
  name: null,
  data: null,
  changes: new Map(), // path -> change, for files not marked as seen
  allChanges: new Map(), // path -> change, seen or not
  tabs: [],
  active: null,
  mode: stored("mode", "inline"),
  changedOnly: stored("changedOnly", "0") === "1",
  showResolved: false,
  filter: "",
  open: new Set(JSON.parse(stored("open", "[]"))),
  texts: new Map(), // `${side}:${path}` -> { text, binary }
  hunks: null,
  hunkIndex: -1,
};

const listeners = { open: [], review: [] };
const emit = (event, value) => listeners[event].forEach((cb) => {
  try {
    cb(value);
  } catch (err) {
    console.error("rb web plugin:", err);
  }
});

// ---- Talking to rb ---------------------------------------------------------

async function api(path, body) {
  const res = await fetch(path, body === undefined ? {} : {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (res.status === 401) {
    showEmpty("This page's sign-in has run out. Open the address rb web printed when it started.");
    throw new Error("signed out");
  }
  const type = res.headers.get("Content-Type") || "";
  if (type.startsWith("application/json")) {
    const value = await res.json();
    if (!res.ok) throw new Error(value.error || res.statusText);
    return value;
  }
  if (!res.ok) throw new Error(res.statusText);
  return res;
}

async function fileText(path, side) {
  const key = `${side}:${path}`;
  if (state.texts.has(key)) return state.texts.get(key);
  const name = state.name;
  const q = new URLSearchParams({ r: name, p: path, side });
  let value;
  try {
    const res = await fetch("/api/file?" + q);
    if (res.status === 404) value = { text: "", missing: true };
    else if (!res.ok) {
      const err = await res.json().catch(() => ({}));
      value = { text: "", error: err.error || res.statusText };
    } else {
      value = { text: await res.text(), binary: res.headers.get("X-Rb-Binary") === "1" };
    }
  } catch (err) {
    value = { text: "", error: String(err.message || err) };
  }
  // Another review may have been picked meanwhile.
  if (state.name === name) state.texts.set(key, value);
  return value;
}

// ---- Editors ---------------------------------------------------------------

const dark = !matchMedia("(prefers-color-scheme: light)").matches;
monaco.editor.defineTheme("rb-dark", {
  base: "vs-dark",
  inherit: true,
  rules: [],
  colors: {
    "editor.background": "#0d1117",
    "editorGutter.background": "#0d1117",
    "editor.lineHighlightBackground": "#161b2299",
    "diffEditor.insertedLineBackground": "#2ea04326",
    "diffEditor.removedLineBackground": "#f8514926",
    "diffEditor.insertedTextBackground": "#2ea04355",
    "diffEditor.removedTextBackground": "#f8514955",
  },
});
const common = {
  readOnly: true,
  domReadOnly: true,
  readOnlyMessage: { value: "rb web is read-only. Edit in your editor." },
  automaticLayout: true,
  theme: dark ? "rb-dark" : "vs",
  fontSize: 13.5,
  fontFamily: "'JetBrains Mono', 'SF Mono', Menlo, Consolas, monospace",
  minimap: { enabled: false },
  scrollBeyondLastLine: false,
  glyphMargin: true,
  renderWhitespace: "selection",
  stickyScroll: { enabled: true },
  smoothScrolling: true,
};
const plain = monaco.editor.create($("plain"), { ...common });
const diff = monaco.editor.createDiffEditor($("diff"), {
  ...common,
  renderSideBySide: state.mode === "split",
  useInlineViewWhenSpaceIsLimited: false,
  renderOverviewRuler: true,
  ignoreTrimWhitespace: false,
  originalEditable: false,
  hideUnchangedRegions: { enabled: false },
});

const models = new Map();
function model(side, path, text) {
  const uri = monaco.Uri.from({ scheme: "rb", path: `/${side}/${path}` });
  let m = models.get(uri.toString());
  if (!m) {
    m = monaco.editor.createModel(text, undefined, uri);
    models.set(uri.toString(), m);
  } else if (m.getValue() !== text) {
    m.setValue(text);
  }
  return m;
}

function dropModels(path) {
  for (const side of ["base", "head"]) {
    const key = monaco.Uri.from({ scheme: "rb", path: `/${side}/${path}` }).toString();
    models.get(key)?.dispose();
    models.delete(key);
  }
}

// ---- The review ------------------------------------------------------------

async function loadReviews() {
  const value = await api("/api/reviews");
  state.reviews = value.reviews;
  state.host = value.host;
  renderPicker();
}

async function loadReview(keepTexts, loaded) {
  if (!state.name) return;
  const data = loaded || (await api("/api/review?" + new URLSearchParams({ r: state.name })));
  const before = state.data;
  state.data = data;
  state.changes = new Map(data.files.filter((f) => !f.seen).map((f) => [f.path, f]));
  state.allChanges = new Map(data.files.map((f) => [f.path, f]));
  if (!keepTexts) forgetChanged(before, data);
  // Open the folders that hold changes the first time a review is shown.
  if (!state.open.size) {
    for (const path of state.changes.keys()) {
      const parts = path.split("/");
      for (let i = 1; i < parts.length; i++) state.open.add(parts.slice(0, i).join("/"));
    }
  }
  renderTop();
  renderTree();
  renderTabs();
  emit("review", data);
}

// Forgets the texts a reload may have changed and keeps the rest, so the
// page doesn't fetch every open file again each time one file is saved.
// A file's own text stays while its hash does; the base's stay while the
// base is the same commit and the file isn't renamed differently.
function forgetChanged(before, after) {
  if (!before || before.review.name !== after.review.name || before.review.merge_base !== after.review.merge_base) {
    state.texts.clear();
    return;
  }
  const files = (data) => new Map(data.files.map((f) => [f.path, f]));
  const was = files(before);
  const now = files(after);
  for (const key of [...state.texts.keys()]) {
    const at = key.indexOf(":");
    const side = key.slice(0, at);
    const path = key.slice(at + 1);
    const a = was.get(path);
    const b = now.get(path);
    const same = side === "head"
      ? a?.hash === b?.hash
      : a?.from === b?.from && (a?.status === "added") === (b?.status === "added");
    if (!same) state.texts.delete(key);
  }
}

// Reads the next few changed files in the background, so moving through
// the review shows each at once.
let prefetching = 0;
function prefetch(after) {
  const ticket = ++prefetching;
  const paths = [...state.changes.keys()];
  const i = paths.indexOf(after);
  const next = i < 0 ? paths.slice(0, 3) : [...paths.slice(i + 1, i + 4), ...(i > 0 ? [paths[i - 1]] : [])];
  (async () => {
    for (const path of next) {
      if (ticket !== prefetching) return;
      const change = state.allChanges.get(path);
      if (!change) continue;
      if (change.status !== "deleted") await fileText(path, "head");
      if (change.status !== "added") await fileText(path, "base");
    }
  })().catch(() => {});
}

function pickReview(name) {
  if (name === state.name) return;
  state.name = name;
  state.tabs = [];
  state.active = null;
  state.texts.clear();
  state.open = new Set(JSON.parse(stored("open:" + name, "[]")));
  for (const m of models.values()) m.dispose();
  models.clear();
  syncUrl();
  loadReview().then(() => {
    const first = [...state.changes.keys()][0];
    if (first) openFile(first);
    else showEmpty("Nothing left to review here: every change is marked as seen.");
  }).catch(report);
}

function syncUrl() {
  const q = new URLSearchParams();
  if (state.name) q.set("r", state.name);
  if (state.active) q.set("f", state.active);
  history.replaceState(null, "", "/?" + q.toString());
}

// ---- Top bar ---------------------------------------------------------------

function renderPicker() {
  const list = $("pick-list");
  list.replaceChildren(
    ...state.reviews.map((r) => {
      const count = [r.open ? `${r.open} to review` : "all seen", r.comments ? `${r.comments} comments` : ""]
        .filter(Boolean)
        .join(", ");
      return el(
        "button",
        {
          type: "button",
          role: "option",
          "aria-selected": r.name === state.name ? "true" : "false",
          onclick: () => {
            closePicker();
            pickReview(r.name);
          },
        },
        el("span", { class: "dot", style: r.open ? "" : "background:var(--mut)" }),
        el("span", { text: r.name }),
        el("span", { class: "count", text: count }),
        r.title || r.branch ? el("span", { class: "title", text: r.title || r.branch }) : null,
      );
    }),
  );
  if (!state.reviews.length) list.append(el("div", { class: "muted", style: "padding:10px", text: "No reviews yet. rb pr 12 checks a pull request out." }));
}

function closePicker() {
  $("pick-list").hidden = true;
  $("pick").setAttribute("aria-expanded", "false");
}

$("pick").addEventListener("click", (e) => {
  e.stopPropagation();
  const list = $("pick-list");
  list.hidden = !list.hidden;
  $("pick").setAttribute("aria-expanded", String(!list.hidden));
});
document.addEventListener("click", (e) => {
  if (!$("picker").contains(e.target)) closePicker();
});

function renderTop() {
  const r = state.data?.review;
  const row = state.reviews.find((x) => x.name === state.name);
  $("pick-name").textContent = state.name || "No review";
  $("pick-host").textContent = state.host;
  $("pick").querySelector(".dot").style.background = state.changes.size ? "" : "var(--mut)";
  document.title = state.name ? `${state.name} · rb web` : "rb web";
  if (!r) return;
  const branch = r.branch || (r.pr ? `pull request ${r.pr}` : "HEAD");
  $("branch").textContent = `${branch} vs ${r.base}`;
  const pr = $("pr");
  pr.hidden = !r.url;
  if (r.url) {
    pr.href = r.url;
    pr.textContent = r.pr ? `#${r.pr} ↗` : "Pull request ↗";
    pr.title = row?.title || r.title || "";
  }
  $("kb").hidden = !r.kb;
  if (r.kb) $("kb").textContent = `kb: ${r.kb}`;
  const open = (state.data.comments || []).filter((c) => !c.resolved).length;
  $("pull").hidden = !open;
  $("pull").textContent = `Copy ${open} comment${open === 1 ? "" : "s"} as prompt`;
  for (const b of document.querySelectorAll(".seg button")) {
    b.setAttribute("aria-pressed", String(b.dataset.mode === state.mode));
  }
}

for (const b of document.querySelectorAll(".seg button")) {
  b.addEventListener("click", () => setMode(b.dataset.mode));
}

function setMode(mode) {
  state.mode = mode;
  store("mode", mode);
  renderTop();
  if (state.active) show(state.active);
}

$("clear").addEventListener("click", () => clear([]));
$("pull").addEventListener("click", () => copyPrompt().catch(report));
$("self-review").addEventListener("click", () => copySelfReview().catch(report));

// Asks an agent to review its own change, as `rb review --self` prints it.
async function copySelfReview() {
  const { prompt } = await api(`/api/self-review?r=${encodeURIComponent(state.name)}`);
  await copyText(prompt);
  toast("Copied the self-review prompt. Paste it into your agent.");
}

// The open comments as one prompt for an agent, as `rb pull` prints them.
async function copyPrompt() {
  const { prompt, count } = await api(`/api/prompt?r=${encodeURIComponent(state.name)}`);
  await copyText(prompt);
  toast(`Copied ${count} comment${count === 1 ? "" : "s"} as a prompt. Paste it into your agent.`);
}

async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // Without the clipboard API (an address other than localhost), a
    // selected text area still copies.
    const area = el("textarea", { text });
    area.style.cssText = "position:fixed;opacity:0";
    document.body.append(area);
    area.select();
    const ok = document.execCommand("copy");
    area.remove();
    if (!ok) throw new Error("The browser didn't let rb web copy. Run `rb pull` instead.");
  }
}
$("goto").addEventListener("click", () => openPalette());

async function clear(paths) {
  if (!state.name) return;
  const cleared = paths.length ? paths : [...state.changes.keys()];
  if (!cleared.length) return toast("Nothing to clear.");
  try {
    const value = await api("/api/clear", { review: state.name, paths });
    await loadReview(true);
    if (state.active) show(state.active);
    toast(`Cleared ${value.cleared === 1 ? "1 file" : value.cleared + " files"}.`, "Undo", async () => {
      await api("/api/clear", { review: state.name, paths: cleared, undo: true });
      await loadReview(true);
      if (state.active) show(state.active);
    });
  } catch (err) {
    report(err);
  }
}

// ---- Folder tree -----------------------------------------------------------

function buildTree() {
  const root = { name: "", path: "", dirs: new Map(), files: [] };
  const filter = state.filter.toLowerCase();
  for (const path of state.data?.tree || []) {
    if (state.changedOnly && !state.changes.has(path)) continue;
    if (filter && !path.toLowerCase().includes(filter)) continue;
    const parts = path.split("/");
    let node = root;
    for (let i = 0; i < parts.length - 1; i++) {
      const dir = parts.slice(0, i + 1).join("/");
      if (!node.dirs.has(parts[i])) node.dirs.set(parts[i], { name: parts[i], path: dir, dirs: new Map(), files: [] });
      node = node.dirs.get(parts[i]);
    }
    node.files.push(path);
  }
  return root;
}

/** What a folder's colour says: deleted when all its changes are
 * deletions and nothing else is left in it, added when all are new,
 * modified otherwise. */
function folderKind(node) {
  const kinds = new Set();
  let others = 0;
  const walk = (n) => {
    for (const f of n.files) {
      const c = state.changes.get(f);
      if (c) kinds.add(c.status === "renamed" ? "modified" : c.status);
      else others++;
    }
    for (const d of n.dirs.values()) walk(d);
  };
  walk(node);
  if (!kinds.size) return null;
  if (kinds.size === 1) {
    const [only] = kinds;
    if (only === "deleted" && others) return "modified";
    return only;
  }
  return "modified";
}

function renderTree() {
  const tree = $("tree");
  const top = tree.scrollTop;
  const rows = [];
  const filtering = !!state.filter;
  const walk = (node, depth) => {
    const dirs = [...node.dirs.values()].sort((a, b) => a.name.localeCompare(b.name));
    for (const dir of dirs) {
      // A folder holding one folder and nothing else reads as one row.
      let shown = dir;
      let label = dir.name;
      while (shown.files.length === 0 && shown.dirs.size === 1) {
        shown = [...shown.dirs.values()][0];
        label += "/" + shown.name;
      }
      const open = filtering || state.open.has(shown.path);
      const kind = folderKind(shown);
      rows.push(
        el(
          "div",
          {
            class: "row dir" + (kind ? " " + kind : ""),
            role: "treeitem",
            "aria-expanded": String(open),
            style: `padding-left:${8 + depth * 16}px`,
            onclick: () => {
              if (state.open.has(shown.path)) state.open.delete(shown.path);
              else state.open.add(shown.path);
              store("open:" + state.name, JSON.stringify([...state.open]));
              renderTree();
            },
          },
          el("span", { class: "tw", text: open ? "▾" : "▸" }),
          el("span", { class: "name", text: label }),
          kind ? el("span", { class: "fdot " + kind }) : null,
        ),
      );
      if (open) walk(shown, depth + 1);
    }
    for (const path of node.files.sort((a, b) => a.localeCompare(b))) {
      const c = state.changes.get(path);
      const kind = c ? (c.status === "renamed" ? "modified" : c.status) : "";
      rows.push(
        el(
          "div",
          {
            class: `row file ${kind}${path === state.active ? " active" : ""}`,
            role: "treeitem",
            title: c?.from ? `Renamed from ${c.from}` : path,
            style: `padding-left:${8 + depth * 16 + 12}px`,
            onclick: () => openFile(path),
          },
          el("span", { class: "icon" }),
          el("span", { class: "name", text: path.split("/").pop() }),
          c ? el("span", { class: "mark", text: KIND[c.status] }) : null,
        ),
      );
    }
  };
  walk(buildTree(), 0);
  if (!rows.length) {
    rows.push(el("div", { class: "muted", style: "padding:10px 8px", text: state.filter ? "No file matches." : state.changedOnly ? "No changes left to review." : "No files." }));
  }
  tree.replaceChildren(...rows);
  tree.scrollTop = top;
  const counts = { modified: 0, added: 0, deleted: 0 };
  for (const c of state.changes.values()) counts[c.status === "renamed" ? "modified" : c.status]++;
  $("counts").replaceChildren(
    el("span", {}, el("span", { class: "fdot modified" }), `${counts.modified} changed`),
    el("span", {}, el("span", { class: "fdot added" }), `${counts.added} new`),
    el("span", {}, el("span", { class: "fdot deleted" }), `${counts.deleted} deleted`),
  );
}

$("filter").addEventListener("input", (e) => {
  state.filter = e.target.value.trim();
  renderTree();
});
$("changed-only").checked = state.changedOnly;
$("changed-only").addEventListener("change", (e) => {
  state.changedOnly = e.target.checked;
  store("changedOnly", state.changedOnly ? "1" : "0");
  renderTree();
});

// ---- Tabs ------------------------------------------------------------------

function renderTabs() {
  $("tabs").replaceChildren(
    ...state.tabs.map((path) => {
      const c = state.allChanges.get(path);
      const unseen = state.changes.get(path);
      const kind = unseen ? (unseen.status === "renamed" ? "modified" : unseen.status) : "";
      return el(
        "div",
        {
          class: `tab ${kind}${path === state.active ? " active" : ""}`,
          role: "tab",
          "aria-selected": String(path === state.active),
          title: path,
          onclick: () => openFile(path),
          onauxclick: (e) => e.button === 1 && closeTab(path),
        },
        el("span", { class: "label", text: path.split("/").pop() }),
        c ? el("span", { class: "letter", text: KIND[c.status] }) : null,
        el("button", {
          class: "x",
          type: "button",
          "aria-label": "Close",
          text: "×",
          onclick: (e) => {
            e.stopPropagation();
            closeTab(path);
          },
        }),
      );
    }),
  );
  $("tabs").querySelector(".active")?.scrollIntoView({ block: "nearest", inline: "nearest" });
}

function closeTab(path) {
  const i = state.tabs.indexOf(path);
  if (i < 0) return;
  state.tabs.splice(i, 1);
  dropModels(path);
  if (state.active === path) {
    const next = state.tabs[i] || state.tabs[i - 1];
    if (next) openFile(next);
    else {
      state.active = null;
      syncUrl();
      renderTabs();
      renderTree();
      showEmpty("Pick a file in the tree, or press Ctrl P.");
    }
  } else {
    renderTabs();
  }
}

// ---- Showing a file ----------------------------------------------------------

function showEmpty(text) {
  $("editors").style.display = "none";
  $("filebar").replaceChildren();
  $("empty").hidden = false;
  $("empty").textContent = text;
}

async function openFile(path) {
  if (!state.tabs.includes(path)) state.tabs.push(path);
  state.active = path;
  syncUrl();
  renderTabs();
  renderTree();
  await show(path);
  emit("open", { path, editor: currentEditor() });
  prefetch(path);
}

let showing = 0;
async function show(path, keepView) {
  const ticket = ++showing;
  const change = state.allChanges.get(path);
  const status = change?.status;
  const basePath = status === "renamed" && change.from ? change.from : path;
  const [head, base] = await Promise.all([
    status === "deleted" ? Promise.resolve({ text: "" }) : fileText(path, "head"),
    change && status !== "added" ? fileText(path, "base") : Promise.resolve(null),
  ]);
  if (ticket !== showing) return;
  const problem = head.error || base?.error || (head.binary || base?.binary ? "This is a binary file, so there's nothing to show." : null);
  if (problem) {
    showEmpty(problem);
    return;
  }
  $("empty").hidden = true;
  $("editors").style.display = "";

  const baseText = base ? base.text : change ? "" : null;
  const headText = head.text;
  const baseLines = baseText === null ? null : baseText.split("\n");
  const headLines = headText.split("\n");
  state.hunks = baseLines ? hunks(baseLines, headLines) : [];
  state.hunkIndex = -1;
  const added = (state.hunks || []).reduce((n, h) => n + h.headCount, 0);
  const removed = (state.hunks || []).reduce((n, h) => n + h.baseCount, 0);

  renderFilebar(path, change, added, removed);
  const useDiff = diffing(path);
  const whole = state.mode !== "file" && (status === "added" || status === "deleted");
  // Hidden outright, not just made invisible: the diff editor's scrollbars
  // set their own visibility and would show through.
  $("diff").style.display = useDiff ? "" : "none";
  $("plain").style.display = useDiff ? "none" : "";
  const headModel = model("head", path, status === "deleted" ? baseText : headText);
  clearZones();
  if (useDiff) {
    const view = keepView ? diff.saveViewState() : null;
    diff.updateOptions({ renderSideBySide: state.mode === "split" });
    diff.setModel({ original: model("base", basePath === path ? path : basePath, baseText ?? ""), modified: headModel });
    if (view) diff.restoreViewState(view);
    else {
      const first = state.hunks?.[0];
      if (first) diff.getModifiedEditor().revealLineNearTop(Math.max(1, first.headStart || 1));
    }
    diff.layout();
  } else {
    const view = keepView ? plain.saveViewState() : null;
    plain.setModel(headModel);
    if (view) plain.restoreViewState(view);
    if (whole) markWhole(headModel, status);
    else markLines(change && status !== "deleted" ? state.hunks : []);
    if (!view && state.hunks?.[0]) plain.revealLineNearTop(Math.max(1, state.hunks[0].headStart));
    plain.layout();
  }
  // The diff editor works its view out a moment later; comments wait for it.
  requestAnimationFrame(() => drawComments(path, useDiff));
}

function renderFilebar(path, change, added, removed) {
  const parts = [el("span", { text: change?.from ? `${change.from} → ${path}` : path })];
  if (change) {
    parts.push(el("span", { class: "badge " + change.status, text: KIND[change.status] }));
    if (state.hunks) parts.push(el("span", { class: "plus", text: `+${added}` }), el("span", { class: "minus", text: `−${removed}` }));
    if (change.seen) parts.push(el("span", { class: "muted", text: "seen" }));
  }
  const open = (state.data?.comments || []).filter((c) => c.path === path);
  const resolved = open.filter((c) => c.resolved).length;
  parts.push(el("span", { class: "grow" }));
  if (resolved) {
    parts.push(
      el("button", {
        class: "link",
        type: "button",
        text: state.showResolved ? "Hide resolved" : `Show ${resolved} resolved`,
        onclick: () => {
          state.showResolved = !state.showResolved;
          show(path, true);
        },
      }),
    );
  }
  if (state.hunks?.length) {
    parts.push(el("span", { id: "change-at", class: "muted", style: "font-family:var(--font);font-size:12.5px", text: `${state.hunks.length === 1 ? "1 change" : state.hunks.length + " changes"}` }));
  }
  if (state.changes.has(path)) {
    parts.push(el("button", { class: "link", type: "button", text: "Clear file", onclick: () => clear([path]) }));
  }
  $("filebar").replaceChildren(...parts);
}

let lineMarks = [];
function markLines(list) {
  const decorations = [];
  for (const h of list || []) {
    if (h.headCount) {
      decorations.push({
        range: new monaco.Range(h.headStart, 1, h.headStart + h.headCount - 1, 1),
        options: { isWholeLine: true, linesDecorationsClassName: h.baseCount ? "rb-line-modified" : "rb-line-added" },
      });
    } else {
      decorations.push({
        range: new monaco.Range(Math.max(1, h.headStart), 1, Math.max(1, h.headStart), 1),
        options: { isWholeLine: true, linesDecorationsClassName: "rb-line-deleted" },
      });
    }
  }
  lineMarks = plain.deltaDecorations(lineMarks, decorations);
}

/** Every line of a wholly new or deleted file, coloured as the diff
 * editor colours added or removed lines. */
function markWhole(model, status) {
  // The empty line after a file's last newline isn't a line of the file.
  let count = model.getLineCount();
  if (count > 1 && model.getLineLength(count) === 0) count--;
  const kind = status === "added" ? "added" : "deleted";
  lineMarks = plain.deltaDecorations(lineMarks, [
    {
      range: new monaco.Range(1, 1, Math.max(1, count), 1),
      options: { isWholeLine: true, className: `rb-whole-${kind}`, linesDecorationsClassName: `rb-line-${kind}` },
    },
  ]);
}

function nextChange(step) {
  const list = state.hunks || [];
  if (!list.length) return toast("No changes in this file.");
  state.hunkIndex = (state.hunkIndex + step + list.length) % list.length;
  const h = list[state.hunkIndex];
  const editor = currentEditor();
  const line = Math.max(1, h.headStart || 1);
  editor.revealLineInCenter(line);
  editor.setPosition({ lineNumber: line, column: 1 });
  const at = $("change-at");
  if (at) at.textContent = `change ${state.hunkIndex + 1} of ${list.length}`;
}

function nextFile(step) {
  const files = [...state.changes.keys()];
  if (!files.length) return toast("Every change is marked as seen.");
  const i = files.indexOf(state.active);
  openFile(files[(i + step + files.length) % files.length] ?? files[0]);
}

/** Whether a file shows in the diff editor. A file that's wholly new or
 * wholly deleted has nothing on the other side, so it shows once, every
 * line marked, rather than beside an empty file. */
function diffing(path) {
  const status = state.allChanges.get(path)?.status;
  return !!status && state.mode !== "file" && status !== "added" && status !== "deleted";
}

function currentEditor() {
  return diffing(state.active) ? diff.getModifiedEditor() : plain;
}

// ---- Comments --------------------------------------------------------------

const zones = []; // the cards drawn, each with remove()
function clearZones() {
  for (const zone of zones.splice(0)) zone.remove();
}

let composing = null; // { side, line }

function drawComments(path, useDiff) {
  clearZones();
  const all = (state.data?.comments || []).filter((c) => c.path === path && (state.showResolved || !c.resolved));
  const status = state.allChanges.get(path)?.status;
  const items = all.map((c) => ({ kind: "comment", comment: c, side: c.side || "head", line: c.line }));
  if (composing && composing.path === path) items.push({ kind: "compose", ...composing });
  for (const item of items) {
    let editor;
    let line = item.line;
    if (useDiff && state.mode === "split" && item.side === "base") {
      editor = diff.getOriginalEditor();
    } else if (useDiff) {
      editor = diff.getModifiedEditor();
      if (item.side === "base") line = status === "deleted" ? 1 : baseToHead(state.hunks || [], line);
    } else {
      editor = plain;
      if (item.side === "base" && status !== "deleted") line = baseToHead(state.hunks || [], line);
    }
    addZone(editor, line, item.kind === "compose" ? composer(item) : card(item.comment));
  }
  // A dot in the gutter beside each commented line.
  const target = useDiff ? diff.getModifiedEditor() : plain;
  const marks = all
    .filter((c) => (c.side || "head") === "head")
    .map((c) => ({ range: new monaco.Range(c.line, 1, c.line, 1), options: { glyphMarginClassName: "rb-has-comment" } }));
  commentMarks.get(target)?.clear();
  commentMarks.set(target, target.createDecorationsCollection(marks));
}
const commentMarks = new Map();

// A comment card under a line. A view zone opens a gap between the lines,
// and the card sits in that gap as an overlay widget, which takes clicks
// and keys; a view zone's own content sits under the editor's mouse layer.
let zoneCount = 0;
function addZone(editor, line, node) {
  const card = el("div", { class: "rb-zone" }, node);
  // Measure it at the editor's width before handing it over.
  const width = editor.getLayoutInfo().contentWidth;
  card.style.width = width + "px";
  card.style.position = "absolute";
  card.style.visibility = "hidden";
  document.body.append(card);
  const height = card.offsetHeight + 4;
  card.remove();
  card.style.visibility = "";
  card.style.display = "none";
  card.style.height = height + "px";
  // Clicks and keys in the card are the card's, not the editor's.
  // Monaco takes the pointer on pointerdown, which would carry the click
  // off to the editor.
  for (const type of ["pointerdown", "pointerup", "mousedown", "mouseup", "dblclick", "contextmenu", "keydown", "wheel"]) {
    card.addEventListener(type, (e) => {
      if (type !== "wheel") e.stopPropagation();
    });
  }
  const place = () => {
    const info = editor.getLayoutInfo();
    card.style.left = info.contentLeft + "px";
    card.style.width = Math.max(200, info.contentWidth - info.verticalScrollbarWidth - 8) + "px";
  };
  place();
  const widgetId = "rb.comment." + ++zoneCount;
  const widget = { getId: () => widgetId, getDomNode: () => card, getPosition: () => null };
  const gap = document.createElement("div");
  // Monaco hides a view zone that's scrolled out of sight; the card follows.
  const follow = new MutationObserver(() => {
    if (gap.style.display === "none") card.style.display = "none";
  });
  follow.observe(gap, { attributes: true, attributeFilter: ["style"] });
  let id;
  editor.changeViewZones((z) => {
    id = z.addZone({
      afterLineNumber: Math.min(line, editor.getModel().getLineCount()),
      heightInPx: height,
      domNode: gap,
      onDomNodeTop: (top) => {
        card.style.top = top + "px";
        card.style.display = "";
      },
    });
  });
  editor.addOverlayWidget(widget);
  const layout = editor.onDidLayoutChange(place);
  zones.push({
    remove() {
      follow.disconnect();
      layout.dispose();
      editor.removeOverlayWidget(widget);
      editor.changeViewZones((z) => z.removeZone(id));
    },
  });
  return card;
}

const ago = (at) => {
  const s = Math.max(0, Date.now() / 1000 - at);
  if (s < 60) return "just now";
  if (s < 3600) return Math.floor(s / 60) + " min ago";
  if (s < 86400) return Math.floor(s / 3600) + " h ago";
  return new Date(at * 1000).toLocaleDateString();
};

/** Plain text with `code` in backticks, and nothing else read as markup. */
function body(text) {
  const out = el("div", { class: "rb-body" });
  text.split(/(`[^`\n]+`)/).forEach((part) => {
    if (part.startsWith("`") && part.endsWith("`") && part.length > 2) out.append(el("code", { text: part.slice(1, -1) }));
    else if (part) out.append(part);
  });
  return out;
}

// Accepts or dismisses a comment from a self-review, or takes the call back.
async function judge(c, verdict) {
  try {
    await api("/api/verdict", { review: state.name, id: c.id, verdict });
    await loadReview(true);
    show(state.active, true);
  } catch (err) {
    report(err);
  }
}

function card(c) {
  const waiting = c.suggested && !c.verdict;
  const self = c.suggested ? ` · self-review, ${c.verdict || "waiting for you"}` : "";
  const where = c.side === "base" ? ` on line ${c.line} before the change` : ` on line ${c.line}`;
  return el(
    "div",
    { class: "rb-card" + (c.resolved ? " resolved" : "") },
    el("div", { class: "rb-head" }, el("span", { class: "rb-who", text: c.author }), el("span", { class: "rb-when", text: `${where} · ${ago(c.at)}${c.outdated ? " · its line has changed" : ""}${c.resolved ? " · resolved" : ""}${self}` })),
    body(c.body),
    ...(c.replies || []).map((r) =>
      el("div", { class: "rb-reply" }, el("div", { class: "rb-head" }, el("span", { class: "rb-who", text: r.author }), el("span", { class: "rb-when", text: ago(r.at) })), body(r.body)),
    ),
    el(
      "div",
      { class: "rb-actions" },
      ...(waiting
        ? [
            el("button", { type: "button", class: "primary", text: "Accept", onclick: () => judge(c, "accepted") }),
            el("button", { type: "button", text: "Dismiss", onclick: () => judge(c, "dismissed") }),
          ]
        : []),
      el("button", { type: "button", text: "Reply", onclick: () => startComposing({ path: c.path, side: c.side || "head", line: c.line, reply: c.id }) }),
      el("button", {
        type: "button",
        text: c.resolved ? "Open again" : "Resolve",
        onclick: async () => {
          try {
            await api("/api/resolve", { review: state.name, id: c.id, resolved: !c.resolved });
            await loadReview(true);
            show(state.active, true);
          } catch (err) {
            report(err);
          }
        },
      }),
    ),
  );
}

function composer(item) {
  const area = el("textarea", { placeholder: item.reply ? "Reply" : "Comment on this line", "aria-label": "Comment" });
  // What's typed survives a redraw, such as an agent's commit arriving.
  area.value = composing?.text || "";
  area.addEventListener("input", () => {
    if (composing) composing.text = area.value;
  });
  const send = async () => {
    const text = area.value.trim();
    if (!text) return;
    try {
      if (item.reply) await api("/api/reply", { review: state.name, id: item.reply, body: text });
      else await api("/api/comment", { review: state.name, path: item.path, line: item.line, side: item.side, body: text });
      composing = null;
      await loadReview(true);
      show(state.active, true);
    } catch (err) {
      report(err);
    }
  };
  const cancel = () => {
    composing = null;
    show(state.active, true);
  };
  area.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      send();
    } else if (e.key === "Escape") {
      e.preventDefault();
      cancel();
    }
  });
  setTimeout(() => area.focus(), 30);
  return el(
    "div",
    { class: "rb-card rb-compose" },
    area,
    el(
      "div",
      { class: "row-buttons" },
      el("button", { type: "button", class: "go", text: item.reply ? "Reply" : "Comment", onclick: send }),
      el("button", { type: "button", class: "cancel", text: "Cancel", onclick: cancel }),
      el("span", { class: "muted", text: "Ctrl Enter sends" }),
    ),
  );
}

function startComposing(item) {
  composing = item;
  show(state.active, true);
}

function commentHere() {
  if (!state.active) return;
  const status = state.allChanges.get(state.active)?.status;
  const useDiff = diffing(state.active);
  const original = useDiff && diff.getOriginalEditor().hasTextFocus();
  const editor = original ? diff.getOriginalEditor() : currentEditor();
  const line = editor.getPosition()?.lineNumber || 1;
  const side = original || status === "deleted" ? "base" : "head";
  startComposing({ path: state.active, side, line });
}

// A + in the gutter beside the line the mouse is on starts a comment.
function hoverPlus(editor, side) {
  let marks = editor.createDecorationsCollection([]);
  editor.onMouseMove((e) => {
    const line = e.target.position?.lineNumber;
    if (!line || !state.active) return marks.clear();
    marks.set([{ range: new monaco.Range(line, 1, line, 1), options: { glyphMarginClassName: "rb-add-glyph" } }]);
  });
  editor.onMouseLeave(() => marks.clear());
  editor.onMouseDown((e) => {
    if (e.target.type !== monaco.editor.MouseTargetType.GUTTER_GLYPH_MARGIN || !state.active) return;
    const line = e.target.position.lineNumber;
    const status = state.allChanges.get(state.active)?.status;
    startComposing({ path: state.active, side: side() || (status === "deleted" ? "base" : "head"), line });
  });
}
hoverPlus(plain, () => (state.allChanges.get(state.active)?.status === "deleted" ? "base" : "head"));
hoverPlus(diff.getModifiedEditor(), () => null);
hoverPlus(diff.getOriginalEditor(), () => "base");

// ---- Go to file ------------------------------------------------------------

let paletteItems = [];
let paletteAt = 0;

function openPalette() {
  $("palette").hidden = false;
  $("palette-input").value = "";
  renderPalette();
  $("palette-input").focus();
}

function closeOverlays() {
  $("palette").hidden = true;
  $("help").hidden = true;
}

function score(path, query) {
  if (!query) return 0;
  const p = path.toLowerCase();
  const name = p.split("/").pop();
  let at = 0;
  let total = 0;
  let last = -2;
  for (const ch of query) {
    const i = p.indexOf(ch, at);
    if (i < 0) return -1;
    total += i === last + 1 ? 3 : 1;
    if (i >= p.length - name.length) total += 2;
    last = i;
    at = i + 1;
  }
  return total - p.length / 100;
}

function renderPalette() {
  const query = $("palette-input").value.trim().toLowerCase().replace(/\s+/g, "");
  const files = state.data?.tree || [];
  let picked;
  if (!query) {
    picked = [...state.changes.keys(), ...state.tabs.filter((t) => !state.changes.has(t))];
  } else {
    picked = files
      .map((f) => [f, score(f, query) + (state.changes.has(f) ? 1 : 0)])
      .filter(([, s]) => s >= 0)
      .sort((a, b) => b[1] - a[1])
      .slice(0, 60)
      .map(([f]) => f);
  }
  paletteItems = picked;
  paletteAt = 0;
  $("palette-list").replaceChildren(
    ...picked.map((path, i) => {
      const c = state.changes.get(path);
      const kind = c ? (c.status === "renamed" ? "modified" : c.status) : "";
      const name = path.split("/").pop();
      return el(
        "button",
        {
          type: "button",
          class: kind,
          "aria-selected": String(i === 0),
          onclick: () => {
            closeOverlays();
            openFile(path);
          },
        },
        el("span", { text: name }),
        el("span", { class: "dir", text: path.slice(0, path.length - name.length) }),
      );
    }),
  );
  if (!picked.length) $("palette-list").append(el("div", { class: "muted", style: "padding:10px", text: query ? "No file matches." : "Type to find a file." }));
}

$("palette-input").addEventListener("input", renderPalette);
$("palette-input").addEventListener("keydown", (e) => {
  const buttons = [...$("palette-list").querySelectorAll("button")];
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    paletteAt = Math.max(0, Math.min(buttons.length - 1, paletteAt + (e.key === "ArrowDown" ? 1 : -1)));
    buttons.forEach((b, i) => b.setAttribute("aria-selected", String(i === paletteAt)));
    buttons[paletteAt]?.scrollIntoView({ block: "nearest" });
  } else if (e.key === "Enter") {
    e.preventDefault();
    const path = paletteItems[paletteAt];
    closeOverlays();
    if (path) openFile(path);
  }
});
for (const o of document.querySelectorAll(".overlay")) {
  o.addEventListener("mousedown", (e) => {
    if (e.target === o) closeOverlays();
  });
}

// ---- Keys ------------------------------------------------------------------

let pending = null;
window.addEventListener(
  "keydown",
  (e) => {
    const typing = e.target.closest?.("input, textarea:not(.inputarea), .rb-zone, [contenteditable=true]") && !e.target.classList?.contains("inputarea");
    if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "p") {
      e.preventDefault();
      e.stopPropagation();
      return openPalette();
    }
    if (e.key === "Escape") {
      if (!$("palette").hidden || !$("help").hidden) {
        e.preventDefault();
        closeOverlays();
      }
      return;
    }
    if (e.altKey && !e.ctrlKey && !e.metaKey && e.code === "KeyW") {
      e.preventDefault();
      return state.active && closeTab(state.active);
    }
    if (typing || e.ctrlKey || e.metaKey || e.altKey || !$("palette").hidden) return;
    const key = e.key;
    const handled = () => {
      e.preventDefault();
      e.stopPropagation();
    };
    if (pending) {
      const first = pending;
      pending = null;
      if (key === "c") return handled(), nextChange(first === "]" ? 1 : -1);
      if (key === "f") return handled(), nextFile(first === "]" ? 1 : -1);
    }
    if (key === "]" || key === "[") {
      pending = key;
      return handled();
    }
    const actions = {
      c: commentHere,
      x: () => state.active && state.changes.has(state.active) && clear([state.active]),
      i: () => setMode("inline"),
      s: () => setMode("split"),
      f: () => setMode("file"),
      "?": () => ($("help").hidden = false),
    };
    if (actions[key]) {
      handled();
      actions[key]();
    }
  },
  true,
);

// ---- Toasts and errors -------------------------------------------------------

let toastTimer;
function toast(text, action, onAction) {
  const t = $("toast");
  t.replaceChildren(el("span", { text }));
  if (action) {
    t.append(
      el("button", {
        type: "button",
        text: action,
        onclick: () => {
          t.hidden = true;
          Promise.resolve(onAction()).catch(report);
        },
      }),
    );
  }
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), action ? 7000 : 3000);
}

function report(err) {
  if (String(err?.message) === "signed out") return;
  console.error(err);
  toast(String(err?.message || err));
}

// ---- Live --------------------------------------------------------------------

let reloadTimer;
function listen() {
  const events = new EventSource("/api/events");
  const live = $("live");
  events.onopen = () => {
    live.classList.add("on");
    $("live-text").textContent = `Live · ${location.host} on ${state.host || "this computer"} · read-only`;
  };
  events.onerror = () => {
    live.classList.remove("on");
    $("live-text").textContent = "Reconnecting to rb web";
  };
  events.onmessage = (e) => {
    let value;
    try {
      value = JSON.parse(e.data);
    } catch {
      return;
    }
    if (value.reviews) loadReviews().catch(report);
    if (value.review && value.review === state.name) {
      clearTimeout(reloadTimer);
      reloadTimer = setTimeout(async () => {
        try {
          await Promise.all([loadReview(false), loadReviews()]);
          if (state.active) await show(state.active, true);
        } catch (err) {
          report(err);
        }
      }, 250);
    } else if (value.review) {
      loadReviews().catch(report);
    }
  };
}

// ---- Plugins -------------------------------------------------------------------

const rb = {
  monaco,
  on(event, cb) {
    if (!listeners[event]) throw new Error(`rb web has no ${event} event; there are ${Object.keys(listeners).join(" and ")}.`);
    listeners[event].push(cb);
  },
  open: (path) => openFile(path),
  get review() {
    return state.data;
  },
  get file() {
    return state.active;
  },
  editors: { plain, diff },
  toast,
};
window.rb = rb;

async function loadPlugins() {
  const { plugins } = await api("/api/plugins");
  for (const name of plugins) {
    try {
      const mod = await import(`/plugins/${encodeURIComponent(name)}`);
      if (typeof mod.default === "function") await mod.default(rb);
    } catch (err) {
      console.error(`rb web: the plugin ${name} failed:`, err);
      toast(`The plugin ${name} didn't load; the browser's console says why.`);
    }
  }
}

// ---- Start -------------------------------------------------------------------

async function start() {
  renderTop();
  const q = new URLSearchParams(location.search);
  const wanted = q.get("r");
  // The review in the address loads beside the list, not after it.
  const early = wanted ? api("/api/review?" + new URLSearchParams({ r: wanted })).catch(() => null) : null;
  await loadReviews();
  const name = state.reviews.find((r) => r.name === wanted)?.name || state.reviews.find((r) => r.open)?.name || state.reviews[0]?.name;
  if (!name) {
    showEmpty("No reviews yet. rb pr 12 checks pull request 12 out, and rb local reviews a repository you have.");
  } else {
    state.name = name;
    state.open = new Set(JSON.parse(stored("open:" + name, "[]")));
    await loadReview(false, name === wanted ? await early : null);
    const file = q.get("f");
    const first = file && state.data.tree.includes(file) ? file : [...state.changes.keys()][0];
    if (first) await openFile(first);
    else showEmpty("Nothing left to review here: every change is marked as seen.");
  }
  listen();
  loadPlugins().catch(report);
}

start().catch(report);
