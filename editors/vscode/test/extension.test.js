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
  const registered = { commands: {}, decorations: null, content: null, sc: [], threads: [] };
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
    Range: class { constructor(l1, c1, l2, c2) { this.start = { line: l1, character: c1 }; this.end = { line: l2, character: c2 }; } },
    MarkdownString: class { constructor(value) { this.value = value; } },
    CommentMode: { Editing: 0, Preview: 1 },
    CommentThreadState: { Unresolved: 0, Resolved: 1 },
    CommentThreadCollapsibleState: { Collapsed: 0, Expanded: 1 },
    comments: {
      createCommentController: (id, label) => {
        registered.controller = {
          id,
          label,
          createCommentThread: (uri, range, comments) => {
            const thread = { uri, range, comments, disposed: false, dispose() { this.disposed = true; } };
            registered.threads.push(thread);
            return thread;
          },
          dispose() {},
        };
        return registered.controller;
      },
    },
    ProgressLocation: { Notification: 15 },
    env: { clipboard: { writeText: async (t) => { registered.clipboard = t; } } },
    window: {
      createStatusBarItem: () => bar,
      registerFileDecorationProvider: (p) => ((registered.decorations = p), disposable),
      showWarningMessage: () => undefined,
      showErrorMessage: (m) => { registered.error = m; },
      showInformationMessage: (m) => { registered.info = m; },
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
        // As in VS Code, a source control's id, label and root can't be set.
        const sc = { get id() { return id; }, get label() { return label; }, get rootUri() { return root; }, root, groups: [], createResourceGroup: (gid, glabel) => { const g = { id: gid, label: glabel, resourceStates: [] }; sc.groups.push(g); return g; }, dispose() {} };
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
  assert.strictEqual(registered.sc.length, 1);
  assert.ok(registered.sc[0].label, "the Source Control view names the review");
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

test("comments show under their lines, and the editor's comment box adds, answers and resolves them", { skip: !RB && "set RB to rb's path" }, async () => {
  const work = fs.mkdtempSync(path.join(os.tmpdir(), "rb-vscode-"));
  Object.assign(process.env, { RB_HOME: path.join(work, "rb"), GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: "/dev/null" });
  fs.mkdirSync(path.join(work, "repo"));
  const repo = fs.realpathSync(path.join(work, "repo"));
  git(repo, "init", "-q", "-b", "main");
  fs.writeFileSync(path.join(repo, "a.txt"), "one\ntwo\nthree\n");
  git(repo, "add", "-A");
  git(repo, "commit", "-qm", "main");
  git(repo, "checkout", "-qb", "work");
  fs.writeFileSync(path.join(repo, "a.txt"), "one\nTWO\nthree\n");
  execFileSync(RB, ["local", "--base", "main"], { cwd: repo });
  execFileSync(RB, ["comment", "a.txt:2", "--as", "Claude Code", "Why upper case?"], { cwd: repo });

  const { vscode, registered, bar } = fakeVscode(repo, { rbPath: RB, refreshSeconds: 0 });
  require.cache.vscode = { id: "vscode", filename: "vscode", loaded: true, exports: vscode };
  delete require.cache[require.resolve("../extension")];
  const extension = require("../extension");
  extension.activate({ subscriptions: [] });
  await registered.commands["reviewBase.refresh"]();

  const live = () => registered.threads.filter((t) => !t.disposed);
  assert.strictEqual(registered.controller.id, "reviewBase");
  assert.strictEqual(live().length, 1);
  const [thread] = live();
  assert.strictEqual(thread.uri.fsPath, path.join(repo, "a.txt"));
  assert.strictEqual(thread.range.start.line, 1);
  assert.strictEqual(thread.comments[0].author.name, "Claude Code");
  assert.strictEqual(thread.comments[0].body.value, "Why upper case?");
  // Claude's comment is new to you until you answer or ack it.
  assert.strictEqual(thread.contextValue, "rbOpen rbNew");
  assert.strictEqual(thread.label, "New");
  assert.match(bar.text, /\$\(comment\) 1 new$/);
  await registered.commands["reviewBase.ack"](thread);
  assert.strictEqual(registered.error, undefined);
  assert.strictEqual(live()[0].contextValue, "rbOpen");
  assert.doesNotMatch(bar.text, /new/);
  execFileSync(RB, ["ack", "1", "--undo"], { cwd: repo });
  await registered.commands["reviewBase.refresh"]();
  assert.strictEqual(live()[0].contextValue, "rbOpen rbNew");

  // Any line of a file in the review can take a comment; others can't.
  const doc = (p) => ({ uri: vscode.Uri.file(p), lineCount: 3 });
  assert.strictEqual(registered.controller.commentingRangeProvider.provideCommentingRanges(doc(path.join(repo, "a.txt"))).length, 1);
  assert.deepStrictEqual(registered.controller.commentingRangeProvider.provideCommentingRanges(doc(path.join(work, "elsewhere.txt"))), []);

  // A reply, then a new comment on another line, from the comment box.
  await registered.commands["reviewBase.comment"]({ thread, text: "It's a constant now." });
  const blank = registered.controller.createCommentThread(vscode.Uri.file(path.join(repo, "a.txt")), new vscode.Range(2, 0, 2, 0), []);
  await registered.commands["reviewBase.comment"]({ thread: blank, text: "--and this one?" });
  assert.strictEqual(registered.error, undefined);
  assert.strictEqual(blank.disposed, true);
  let listed = JSON.parse(execFileSync(RB, ["comments", "--json"], { cwd: repo, encoding: "utf8" })).comments;
  assert.strictEqual(listed[0].replies[0].body, "It's a constant now.");
  assert.strictEqual(listed[1].line, 3);
  assert.strictEqual(listed[1].body, "--and this one?");
  assert.strictEqual(live().length, 2);
  assert.strictEqual(live()[0].comments.length, 2);

  // Resolve, and open again.
  await registered.commands["reviewBase.resolve"](live()[0]);
  listed = JSON.parse(execFileSync(RB, ["comments", "--json", "--all"], { cwd: repo, encoding: "utf8" })).comments;
  assert.strictEqual(listed[0].resolved, true);
  assert.strictEqual(live()[0].contextValue, "rbResolved");
  await registered.commands["reviewBase.reopen"](live()[0]);
  assert.strictEqual(live()[0].contextValue, "rbOpen");
  assert.strictEqual(registered.error, undefined);

  // Copy Comments as Prompt puts what `rb pull` prints on the clipboard.
  await registered.commands["reviewBase.copyPrompt"]();
  assert.strictEqual(registered.error, undefined);
  assert.strictEqual(registered.info, "Copied 2 comments as a prompt. Paste it into your agent.");
  assert.strictEqual(registered.clipboard, JSON.parse(execFileSync(RB, ["pull", "--json"], { cwd: repo, encoding: "utf8" })).prompt);

  // An agent's self-review comment waits for Accept or Dismiss.
  execFileSync(RB, ["comment", "a.txt:3", "--self-review", "--as", "Claude Code", "Is three right?"], { cwd: repo });
  await registered.commands["reviewBase.refresh"]();
  const own = live().find((t) => t.comments[0].body.value === "Is three right?");
  assert.strictEqual(own.contextValue, "rbSuggested rbNew");
  assert.strictEqual(own.label, "New · Self-review: waiting for you");
  await registered.commands["reviewBase.accept"](own);
  const accepted = live().find((t) => t.comments[0].body.value === "Is three right?");
  assert.strictEqual(accepted.contextValue, "rbOpen");
  assert.strictEqual(accepted.label, "Self-review: accepted");
  assert.match(JSON.parse(execFileSync(RB, ["pull", "--json"], { cwd: repo, encoding: "utf8" })).prompt, /Is three right\?/);
  await registered.commands["reviewBase.copySelfReview"]();
  assert.strictEqual(registered.error, undefined);
  assert.match(registered.clipboard, /^Review your own change/);
  fs.rmSync(work, { recursive: true, force: true });
});
