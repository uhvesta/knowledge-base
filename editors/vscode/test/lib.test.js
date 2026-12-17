"use strict";
const test = require("node:test");
const assert = require("node:assert");
const path = require("path");
const lib = require("../lib");

const status = {
  review: { name: "acme/widgets#7", path: "/r/pr-7", pr: 7, base: "main" },
  files: [
    { path: "src/a.rs", status: "modified" },
    { path: "new.rs", status: "added" },
    { path: "docs/gone.md", status: "deleted", ghost: true },
    { path: "b/name.rs", status: "renamed", from: "a/name.rs" },
  ],
  seen: 1,
};

test("files are found by their absolute path", () => {
  const state = lib.parse(status);
  assert.strictEqual(state.files.size, 4);
  assert.strictEqual(state.files.get(path.join("/r/pr-7", "src", "a.rs")).status, "modified");
});

test("each kind takes its colour and letter", () => {
  const state = lib.parse(status);
  const d = (p) => lib.decoration(state.files.get(path.join("/r/pr-7", ...p.split("/"))), state.review);
  assert.deepStrictEqual([d("src/a.rs").badge, d("src/a.rs").color], ["M", "reviewBase.modified"]);
  assert.deepStrictEqual([d("new.rs").badge, d("new.rs").color], ["A", "reviewBase.added"]);
  assert.deepStrictEqual([d("docs/gone.md").badge, d("docs/gone.md").color], ["D", "reviewBase.deleted"]);
  assert.match(d("docs/gone.md").tooltip, /^Deleted in this pull request\. Kept here read-only/);
  assert.match(d("b/name.rs").tooltip, /from a\/name\.rs/);
  assert.strictEqual(d("src/a.rs").propagate, true);
});

test("outside a review nothing is coloured", () => {
  const state = lib.parse({ review: null, files: [] });
  assert.strictEqual(state.review, null);
  assert.strictEqual(lib.summary(state), null);
  assert.strictEqual(lib.decoration(undefined, null), null);
});

test("only paths whose colour changed are redrawn", () => {
  const before = lib.parse(status);
  const after = lib.parse({ ...status, files: status.files.slice(1) });
  assert.deepStrictEqual(lib.changedPaths(before, after), [path.join("/r/pr-7", "src", "a.rs")]);
  assert.strictEqual(lib.summary(after), "3 files to review");
});

test("a thread's context value says where it stands and whether it's new", () => {
  assert.strictEqual(lib.threadContext({}), "rbOpen");
  assert.strictEqual(lib.threadContext({ new: true }), "rbOpen rbNew");
  assert.strictEqual(lib.threadContext({ resolved: true }), "rbResolved");
  assert.strictEqual(lib.threadContext({ suggested: true, new: true }), "rbSuggested rbNew");
  assert.strictEqual(lib.threadContext({ suggested: true, verdict: "accepted" }), "rbOpen");
});
