"use strict";
// The extension against a real review, with a stand-in for VS Code's API.
// Needs rb: set RB to its path, or the test is skipped.
const test = require("node:test");
const assert = require("node:assert");
const Module = require("module");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { execFileSync } = require("child_process");

const RB = process.env.RB;

function fakeVscode(folder, settings) {
  const registered = { commands: {}, decorations: null, content: null, sc: [] };
  class EventEmitter {
    constructor() {
      this.listeners = [];
      this.event = (fn) => this.listeners.push(fn);
    }
    fire(v) {
      this.listeners.forEach((fn) => fn(v));
    }
    dispose() {}
  }
  class Uri {
    constructor(scheme, p, query) {
      this.scheme = scheme;
      this.path = p;
      this.fsPath = p;
      this.query = query || "";
    }
    static file(p) {
      return new Uri("file", p);
    }
    static from(o) {
      return new Uri(o.scheme, o.path, o.query);
    }
    toString() {
      return `${this.scheme}://${this.path}?${this.query}`;
    }
  }
  const disposable = { dispose() {} };
  const bar = { show() { bar.shown = true; }, hide() { bar.shown = false; }, dispose() {} };
  const vscode = {
    EventEmitter,
    Uri,
    ThemeColor: class { constructor(id) { this.id = id; } },
    FileDecoration: class { constructor(badge, tooltip, color) { Object.assign(this, { badge, tooltip, color }); } },
    StatusBarAlignment: { Left: 1 },
    ProgressLocation: { Notification: 15 },
    window: {
      createStatusBarItem: () => bar,
      registerFileDecorationProvider: (p) => ((registered.decorations = p), disposable),
      showWarningMessage: () => undefined,
      showErrorMessage: (m) => { registered.error = m; },
      showInformationMessage: () => undefined,
      onDidChangeWindowState: () => disposable,
      activeTextEditor: undefined,
    },
    workspace: {
      workspaceFolders: [{ uri: Uri.file(folder), name: "repo", index: 0 }],
      registerTextDocumentContentProvider: (s, p) => ((registered.content = p), disposable),
      onDidChangeWorkspaceFolders: () => disposable,
      onDidSaveTextDocument: () => disposable,
      createFileSystemWatcher: () => ({ onDidCreate: () => disposable, onDidDelete: () => disposable, onDidChange: () => disposable, dispose() {} }),
      getConfiguration: () => ({ get: (k, d) => (k in settings ? settings[k] : d) }),
    },
    commands: {
      registerCommand: (n, fn) => ((registered.commands[n] = fn), disposable),
      executeCommand: async () => undefined,
    },
    scm: {
      createSourceControl: (id, label, root) => {
        const sc = { id, label, root, groups: [], createResourceGroup: (gid, glabel) => { const g = { id: gid, label: glabel, resourceStates: [] }; sc.groups.push(g); return g; }, dispose() {} };
        registered.sc.push(sc);
        return sc;
      },
    },
  };
  return { vscode, registered, bar };
}

function git(cwd, ...args) {
  return execFileSync("git", args, { cwd, env: process.env, encoding: "utf8" });
}

test("the Explorer colours a review's files, and Mark as Seen takes the colour off", { skip: !RB && "set RB to rb's path" }, async () => {
  const work = fs.mkdtempSync(path.join(os.tmpdir(), "rb-vscode-"));
  Object.assign(process.env, {
    RB_HOME: path.join(work, "rb"),
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_AUTHOR_NAME: "Ada",
    GIT_AUTHOR_EMAIL: "ada@example.com",
    GIT_COMMITTER_NAME: "Ada",
    GIT_COMMITTER_EMAIL: "ada@example.com",
  });
  fs.mkdirSync(path.join(work, "repo"));
  const repo = fs.realpathSync(path.join(work, "repo"));
  fs.mkdirSync(path.join(repo, "src"));
  git(repo, "init", "-q", "-b", "main");
  fs.writeFileSync(path.join(repo, "src/a.txt"), "before\n");
  fs.writeFileSync(path.join(repo, "gone.txt"), "going\n");
  git(repo, "add", "-A");
  git(repo, "commit", "-qm", "main");
  git(repo, "checkout", "-qb", "work");
  fs.writeFileSync(path.join(repo, "src/a.txt"), "after\n");
  fs.writeFileSync(path.join(repo, "src/new.txt"), "new\n");
  fs.rmSync(path.join(repo, "gone.txt"));
  execFileSync(RB, ["local", "--base", "main"], { cwd: repo });

  const { vscode, registered, bar } = fakeVscode(repo, { rbPath: RB, refreshSeconds: 0 });
  const resolve = Module._resolveFilename;
  Module._resolveFilename = function (request, ...rest) {
    return request === "vscode" ? "vscode" : resolve.call(this, request, ...rest);
  };
  require.cache.vscode = { id: "vscode", filename: "vscode", loaded: true, exports: vscode };
  const extension = require("../extension");
  extension.activate({ subscriptions: [] });
  await registered.commands["reviewBase.refresh"]();

  const deco = (p) => registered.decorations.provideFileDecoration(vscode.Uri.file(path.join(repo, p)));
  assert.strictEqual(deco("src/a.txt").color.id, "reviewBase.modified");
  assert.strictEqual(deco("src/new.txt").color.id, "reviewBase.added");
  assert.strictEqual(deco("gone.txt").badge, "D");
  assert.strictEqual(deco("src/a.txt").propagate, true);
  assert.strictEqual(bar.text, "$(git-pull-request) 3 files to review");

  // The Source Control view lists them, a deletion struck through.
  const states = registered.sc[0].groups[0].resourceStates;
  assert.deepStrictEqual(states.map((s) => path.relative(repo, s.resourceUri.fsPath)), ["gone.txt", "src/a.txt", "src/new.txt"]);
  assert.strictEqual(states[0].decorations.strikeThrough, true);

  // The base side of a diff comes from rb.
  const base = vscode.Uri.from({ scheme: "rb-base", path: path.join(repo, "src/a.txt"), query: repo });
  assert.strictEqual(await registered.content.provideTextDocumentContent(base), "before\n");
  const original = registered.sc[0].quickDiffProvider.provideOriginalResource(vscode.Uri.file(path.join(repo, "src/a.txt")));
  assert.strictEqual(original.scheme, "rb-base");

  // Mark as Seen from the Explorer.
  await registered.commands["reviewBase.clear"](vscode.Uri.file(path.join(repo, "src/a.txt")));
  assert.strictEqual(deco("src/a.txt"), undefined);
  assert.strictEqual(deco("src/new.txt").color.id, "reviewBase.added");
  assert.strictEqual(bar.text, "$(git-pull-request) 2 files to review");
  assert.strictEqual(registered.error, undefined);
  fs.rmSync(work, { recursive: true, force: true });
});
