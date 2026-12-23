// review-base for VS Code: colours what a review changed in the Explorer
// you already use (changed yellow, new green, deleted red), lists the
// files in the Source Control view, shows the gutter's changes against the
// review's base, and shows rb's comments under their lines. rb does the
// work; this asks `rb status --json` and `rb comments --json`.

"use strict";

const vscode = require("vscode");
const { execFile } = require("child_process");
const os = require("os");
const path = require("path");
const lib = require("./lib");

const SCHEME = "rb-base";

/** One per workspace folder. */
class Folder {
  constructor(folder, ext) {
    this.folder = folder;
    this.ext = ext;
    this.state = { review: null, files: new Map() };
    this.sc = null;
    this.group = null;
    this.threads = [];
    this.said = "";
  }

  async refresh() {
    let status;
    try {
      status = JSON.parse(await rb(["status", "--json"], this.folder.uri.fsPath));
    } catch (err) {
      this.ext.missing(err);
      return;
    }
    const before = this.state;
    this.state = lib.parse(status);
    this.sync();
    const changed = lib.changedPaths(before, this.state);
    if (changed.length) this.ext.decorations.fire(changed.map((p) => vscode.Uri.file(p)));
    this.ext.status();
    await this.refreshComments();
  }

  /** Shows the review's comments as comment threads under their lines. */
  async refreshComments() {
    const review = this.state.review;
    let said = "";
    if (review) {
      try {
        said = await rb(["comments", "--all", "--json", "--in", review.path], review.path);
      } catch {
        said = "";
      }
    }
    // Only redraw when something changed, so open threads stay as they are.
    if (said === this.said) return;
    this.said = said;
    this.threads.forEach((t) => t.dispose());
    this.threads = [];
    this.fresh = 0;
    if (!said) {
      this.ext.status();
      return;
    }
    const all = JSON.parse(said).comments;
    // Threads someone else answered since you last did, or acked.
    this.fresh = all.filter((c) => c.new).length;
    this.ext.status();
    for (const c of all) {
      const file = vscode.Uri.file(path.join(review.path, c.path));
      const uri = c.side === "base" ? baseUri(file, review) : file;
      const line = Math.max(0, c.line - 1);
      const first = Math.max(0, (c.from || c.line) - 1);
      const comment = (author, body) => ({
        author: { name: author },
        body: new vscode.MarkdownString(body),
        mode: vscode.CommentMode.Preview,
      });
      const thread = this.ext.comments.createCommentThread(uri, new vscode.Range(first, 0, line, 0), [
        comment(c.author, c.body),
        ...(c.replies || []).map((r) => comment(r.author, r.body)),
      ]);
      thread.rb = { id: c.id, review: review.path };
      const verdict = c.suggested ? `Self-review: ${c.verdict || "waiting for you"}` : undefined;
      thread.label = [c.new ? "New" : undefined, c.resolved ? "Resolved" : undefined, verdict, c.outdated ? "Its line has changed" : undefined].filter(Boolean).join(" · ") || undefined;
      thread.canReply = true;
      thread.contextValue = lib.threadContext(c);
      if (vscode.CommentThreadState) thread.state = c.resolved ? vscode.CommentThreadState.Resolved : vscode.CommentThreadState.Unresolved;
      // A resolved thread stays open where it is, marked, with Reopen.
      thread.collapsibleState = vscode.CommentThreadCollapsibleState.Expanded;
      this.threads.push(thread);
    }
  }

  /** Keeps the Source Control view's list in step. */
  sync() {
    const review = this.state.review;
    if (!review) {
      if (this.sc) {
        this.sc.dispose();
        this.sc = null;
      }
      return;
    }
    // VS Code fixes a source control's label when it's made, so a review
    // with a new name or title gets a new one.
    const label = review.title ? `${review.name}: ${review.title}` : review.name;
    if (this.sc && this.scLabel !== label) {
      this.sc.dispose();
      this.sc = null;
    }
    if (!this.sc) {
      this.scLabel = label;
      this.sc = vscode.scm.createSourceControl("reviewBase", label, vscode.Uri.file(review.path));
      this.sc.quickDiffProvider = {
        provideOriginalResource: (uri) => (this.state.files.has(uri.fsPath) || insideReview(uri, review) ? baseUri(uri, review) : undefined),
      };
      this.group = this.sc.createResourceGroup("changes", "To review");
      this.group.hideWhenEmpty = false;
    }
    this.sc.count = this.state.files.size;
    this.group.resourceStates = [...this.state.files.entries()]
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([file, change]) => {
        const uri = vscode.Uri.file(file);
        const d = lib.decoration(change, review);
        return {
          resourceUri: uri,
          command: { command: "reviewBase.openDiff", title: "Open changes", arguments: [uri] },
          decorations: { strikeThrough: change.status === "deleted", tooltip: d.tooltip },
          contextValue: change.status,
        };
      });
  }

  dispose() {
    if (this.sc) this.sc.dispose();
    this.threads.forEach((t) => t.dispose());
  }
}

class Extension {
  constructor(context) {
    this.context = context;
    this.folders = new Map();
    this.decorations = new vscode.EventEmitter();
    this.comments = vscode.comments.createCommentController("reviewBase", "Review");
    this.bar = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 50);
    this.bar.command = "workbench.view.scm";
    this.warned = false;
    this.timer = null;
  }

  start() {
    const c = this.context.subscriptions;
    c.push(this.decorations, this.bar, this.comments);
    // Any line of a file in a review can take a comment.
    this.comments.commentingRangeProvider = {
      provideCommentingRanges: (doc) => {
        const review = this.reviewOf(doc.uri);
        return review && doc.lineCount ? [new vscode.Range(0, 0, doc.lineCount - 1, 0)] : [];
      },
    };
    this.comments.options = { prompt: "Comment on this line", placeHolder: "Comment, kept with the review" };
    c.push(
      vscode.window.registerFileDecorationProvider({
        onDidChangeFileDecorations: this.decorations.event,
        provideFileDecoration: (uri) => {
          const found = this.find(uri);
          if (!found) return undefined;
          const d = lib.decoration(found.change, found.review);
          const out = new vscode.FileDecoration(d.badge, d.tooltip, new vscode.ThemeColor(d.color));
          out.propagate = d.propagate;
          return out;
        },
      }),
    );
    c.push(
      vscode.workspace.registerTextDocumentContentProvider(SCHEME, {
        provideTextDocumentContent: async (uri) => {
          try {
            return await rb(["base", uri.path, "--in", uri.query], uri.query);
          } catch {
            return "";
          }
        },
      }),
    );
    const command = (name, fn) => c.push(vscode.commands.registerCommand(name, fn));
    command("reviewBase.checkoutPr", () => this.checkoutPr());
    command("reviewBase.openReview", () => this.openReview());
    command("reviewBase.reviewLocal", () => this.reviewLocal());
    command("reviewBase.clear", (uri, uris) => this.clear(targets(uri, uris), false));
    command("reviewBase.undo", (uri, uris) => this.clear(targets(uri, uris), true));
    command("reviewBase.clearAll", () => this.clear([], false));
    command("reviewBase.openDiff", (uri) => this.openDiff(uri));
    command("reviewBase.remove", () => this.remove());
    command("reviewBase.refresh", () => this.refreshAll());
    command("reviewBase.comment", (reply) => this.comment(reply));
    command("reviewBase.resolve", (thread) => this.resolve(thread, true));
    command("reviewBase.ack", (thread) => this.ack(thread));
    command("reviewBase.reopen", (thread) => this.resolve(thread, false));
    command("reviewBase.copyPrompt", () => this.copyPrompt());
    command("reviewBase.accept", (thread) => this.judge(thread, "accept"));
    command("reviewBase.dismiss", (thread) => this.judge(thread, "dismiss"));
    command("reviewBase.copySelfReview", () => this.copySelfReview());

    c.push(vscode.workspace.onDidChangeWorkspaceFolders(() => this.syncFolders()));
    c.push(vscode.workspace.onDidSaveTextDocument(() => this.soon()));
    c.push(vscode.window.onDidChangeWindowState((s) => s.focused && this.soon()));
    const watcher = vscode.workspace.createFileSystemWatcher("**/*");
    c.push(watcher, watcher.onDidCreate(() => this.soon()), watcher.onDidDelete(() => this.soon()), watcher.onDidChange(() => this.soon()));
    const every = vscode.workspace.getConfiguration("reviewBase").get("refreshSeconds", 10);
    if (every > 0) {
      const interval = setInterval(() => this.refreshAll(), every * 1000);
      c.push({ dispose: () => clearInterval(interval) });
    }
    c.push({ dispose: () => this.folders.forEach((f) => f.dispose()) });
    this.syncFolders();
  }

  syncFolders() {
    const now = new Set((vscode.workspace.workspaceFolders || []).map((f) => f.uri.toString()));
    for (const [key, folder] of this.folders) {
      if (!now.has(key)) {
        folder.dispose();
        this.folders.delete(key);
      }
    }
    for (const f of vscode.workspace.workspaceFolders || []) {
      if (!this.folders.has(f.uri.toString())) this.folders.set(f.uri.toString(), new Folder(f, this));
    }
    this.refreshAll();
  }

  refreshAll() {
    return Promise.all([...this.folders.values()].map((f) => f.refresh()));
  }

  /** Looks again shortly, once a burst of file events settles. */
  soon() {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.refreshAll(), 400);
  }

  find(uri) {
    for (const f of this.folders.values()) {
      const change = f.state.files.get(uri.fsPath);
      if (change) return { change, review: f.state.review, folder: f };
    }
    return null;
  }

  review() {
    for (const f of this.folders.values()) if (f.state.review) return f.state.review;
    return null;
  }

  /** The review a file, or the base of one, belongs to. */
  reviewOf(uri) {
    for (const f of this.folders.values()) {
      const review = f.state.review;
      if (!review) continue;
      if (uri.scheme === SCHEME ? uri.query === review.path : uri.scheme === "file" && insideReview(uri, review)) return review;
    }
    return null;
  }

  /** A new comment, or a reply to one, from the editor's comment box. */
  async comment(reply) {
    const thread = reply.thread;
    const text = (reply.text || "").trim();
    if (!text) return;
    let review;
    try {
      if (thread.rb) {
        review = thread.rb.review;
        await rb(["reply", String(thread.rb.id), "--in", review, "--", text], review);
      } else {
        const found = this.reviewOf(thread.uri);
        if (!found) return vscode.window.showInformationMessage("This file isn't in a review.");
        review = found.path;
        const file = thread.uri.scheme === SCHEME ? thread.uri.path : thread.uri.fsPath;
        const { start, end } = thread.range;
        const at = end.line > start.line ? `${file}:${start.line + 1}-${end.line + 1}` : `${file}:${start.line + 1}`;
        const base = thread.uri.scheme === SCHEME ? ["--base"] : [];
        await rb(["comment", at, ...base, "--in", review, "--", text], review);
        thread.dispose();
      }
    } catch (err) {
      return failed(err);
    }
    await this.refreshComments(review);
  }

  async resolve(thread, resolved) {
    if (!thread || !thread.rb) return;
    try {
      // The reviewer resolving from the editor needn't say why; agents do.
      await rb(["resolve", String(thread.rb.id), "--reviewer", ...(resolved ? [] : ["--undo"]), "--in", thread.rb.review], thread.rb.review);
    } catch (err) {
      return failed(err);
    }
    await this.refreshComments(thread.rb.review);
  }

  /** Marks a thread as read, so it stops counting as new until someone else answers. */
  async ack(thread) {
    if (!thread || !thread.rb) return;
    try {
      await rb(["ack", String(thread.rb.id), "--in", thread.rb.review], thread.rb.review);
    } catch (err) {
      return failed(err);
    }
    await this.refreshComments(thread.rb.review);
  }

  /** Accepts or dismisses a comment an agent left in a self-review. */
  async judge(thread, verb) {
    if (!thread || !thread.rb) return;
    try {
      await rb([verb, String(thread.rb.id), "--in", thread.rb.review], thread.rb.review);
    } catch (err) {
      return failed(err);
    }
    await this.refreshComments(thread.rb.review);
  }

  refreshComments(review) {
    return Promise.all([...this.folders.values()].filter((f) => f.state.review && f.state.review.path === review).map((f) => f.refreshComments()));
  }

  status() {
    const reviewing = [...this.folders.values()].filter((f) => f.state.review);
    vscode.commands.executeCommand("setContext", "reviewBase.inReview", reviewing.length > 0);
    if (!reviewing.length) return this.bar.hide();
    const files = reviewing.reduce((n, f) => n + f.state.files.size, 0);
    const words = lib.summary({ review: true, files: { size: files } });
    const fresh = reviewing.reduce((n, f) => n + (f.fresh || 0), 0);
    this.bar.text = `$(git-pull-request) ${words}` + (fresh ? ` $(comment) ${fresh} new` : "");
    this.bar.tooltip = reviewing.map((f) => f.state.review.name + (f.state.review.title ? `: ${f.state.review.title}` : "")).join("\n");
    this.bar.show();
  }

  missing(err) {
    if (err && err.code === "ENOENT" && !this.warned) {
      this.warned = true;
      vscode.window.showWarningMessage(
        "review-base needs the rb command: brew install uhvesta/tap/rb, or see the extension's README. If rb is installed, set reviewBase.rbPath to where it is.",
      );
    }
  }

  cwd() {
    const f = vscode.workspace.workspaceFolders;
    return f && f.length ? f[0].uri.fsPath : os.homedir();
  }

  async checkoutPr() {
    const pr = await vscode.window.showInputBox({
      prompt: "Pull request to check out",
      placeHolder: "12, owner/repo#12 or its address",
    });
    if (!pr) return;
    let status;
    try {
      status = await vscode.window.withProgress(
        { location: vscode.ProgressLocation.Notification, title: `Checking out ${pr}…` },
        async () => JSON.parse(await rb(["pr", pr.trim(), "--json"], this.cwd())),
      );
    } catch (err) {
      return failed(err);
    }
    await openFolder(status.review.path);
  }

  async openReview() {
    let reviews;
    try {
      reviews = JSON.parse(await rb(["ls", "--json"], this.cwd())).reviews;
    } catch (err) {
      return failed(err);
    }
    if (!reviews.length) return vscode.window.showInformationMessage("No reviews yet. Check a pull request out first.");
    const pick = await vscode.window.showQuickPick(
      reviews.map((r) => ({
        label: r.name,
        description: r.title || "",
        detail: `${r.open == null ? "gone" : r.open + " to review"} · ${r.path}`,
        review: r,
      })),
      { placeHolder: "Open a review" },
    );
    if (pick) await openFolder(pick.review.path);
  }

  async reviewLocal() {
    const folder = vscode.workspace.workspaceFolders && (await vscode.window.showWorkspaceFolderPick());
    if (!folder) return;
    const base = await vscode.window.showInputBox({
      prompt: "Branch to compare with",
      placeHolder: "Leave empty for origin's default branch",
    });
    if (base === undefined) return;
    const args = ["local", "--json"];
    if (base.trim()) args.push("--base", base.trim());
    try {
      await rb(args, folder.uri.fsPath);
    } catch (err) {
      return failed(err);
    }
    await this.refreshAll();
  }

  /** Copies the open comments as one prompt for an agent, as `rb pull` prints them. */
  async copyPrompt() {
    const editor = vscode.window.activeTextEditor;
    const review = (editor && this.reviewOf(editor.document.uri)) || this.review();
    if (!review) return vscode.window.showInformationMessage("Open a review's folder first.");
    try {
      const pulled = JSON.parse(await rb(["pull", "--json", "--in", review.path], review.path));
      const count = pulled.comments.length;
      if (!count) return vscode.window.showInformationMessage(`${pulled.review} has no open comments.`);
      await vscode.env.clipboard.writeText(pulled.prompt);
      vscode.window.showInformationMessage(`Copied ${count} comment${count === 1 ? "" : "s"} as a prompt. Paste it into your agent.`);
    } catch (err) {
      failed(err);
    }
  }

  /** Copies the prompt that asks an agent to review its own change. */
  async copySelfReview() {
    const editor = vscode.window.activeTextEditor;
    const review = (editor && this.reviewOf(editor.document.uri)) || this.review();
    if (!review) return vscode.window.showInformationMessage("Open a review's folder first.");
    try {
      const asked = JSON.parse(await rb(["review", "--self", "--json", "--in", review.path], review.path));
      await vscode.env.clipboard.writeText(asked.prompt);
      vscode.window.showInformationMessage("Copied the self-review prompt. Paste it into your agent.");
    } catch (err) {
      failed(err);
    }
  }

  async clear(uris, undo) {
    if (!uris.length && vscode.window.activeTextEditor && undo) uris = [vscode.window.activeTextEditor.document.uri];
    const byFolder = new Map();
    for (const f of this.folders.values()) if (f.state.review) byFolder.set(f, []);
    if (uris.length) {
      for (const uri of uris) {
        const f = [...byFolder.keys()].find((f) => insideReview(uri, f.state.review));
        if (f) byFolder.get(f).push(uri.fsPath);
      }
      for (const [f, paths] of byFolder) if (!paths.length) byFolder.delete(f);
    }
    for (const [f, paths] of byFolder) {
      const args = ["clear", "--in", f.state.review.path, ...(undo ? ["--undo"] : []), ...paths];
      try {
        await rb(args, f.state.review.path);
      } catch (err) {
        failed(err);
      }
      await f.refresh();
    }
  }

  async openDiff(uri) {
    uri = uri || (vscode.window.activeTextEditor && vscode.window.activeTextEditor.document.uri);
    if (!uri) return;
    const found = this.find(uri);
    const review = found ? found.review : [...this.folders.values()].map((f) => f.state.review).find((r) => r && insideReview(uri, r));
    if (!review) return vscode.window.showInformationMessage("This file isn't in a review.");
    const name = path.basename(uri.fsPath);
    const status = found && found.change.status;
    if (status === "deleted") {
      const exists = await vscode.workspace.fs.stat(uri).then(() => true, () => false);
      return vscode.window.showTextDocument(exists ? uri : baseUri(uri, review), { preview: true });
    }
    if (status === "added") return vscode.window.showTextDocument(uri, { preview: true });
    await vscode.commands.executeCommand("vscode.diff", baseUri(uri, review), uri, `${name} (base ↔ review)`);
  }

  async remove() {
    let reviews;
    try {
      reviews = JSON.parse(await rb(["ls", "--json"], this.cwd())).reviews;
    } catch (err) {
      return failed(err);
    }
    const pick = await vscode.window.showQuickPick(
      reviews.map((r) => ({ label: r.name, description: r.title || "", review: r })),
      { placeHolder: "Remove a review" },
    );
    if (!pick) return;
    const what = pick.review.local
      ? "Only review-base's marks go; the repository stays as it is."
      : "Its folder is deleted, with any changes you made in it.";
    const sure = await vscode.window.showWarningMessage(`Remove ${pick.review.name}?`, { modal: true, detail: what }, "Remove");
    if (sure !== "Remove") return;
    try {
      await rb(["rm", pick.review.name], this.cwd());
    } catch (err) {
      return failed(err);
    }
    await this.refreshAll();
  }
}

function insideReview(uri, review) {
  if (!review) return false;
  const rel = path.relative(review.path, uri.fsPath);
  return rel !== "" && !rel.startsWith("..") && !path.isAbsolute(rel);
}

function baseUri(uri, review) {
  return vscode.Uri.from({ scheme: SCHEME, path: uri.fsPath, query: review.path });
}

/** The files a command from the Explorer or the editor was run on. */
function targets(uri, uris) {
  if (Array.isArray(uris) && uris.length) return uris;
  if (uri && uri.resourceUri) return [uri.resourceUri];
  if (uri instanceof vscode.Uri) return [uri];
  return [];
}

async function openFolder(folder) {
  const uri = vscode.Uri.file(folder);
  const open = vscode.workspace.workspaceFolders && vscode.workspace.workspaceFolders.length;
  await vscode.commands.executeCommand("vscode.openFolder", uri, { forceNewWindow: !!open });
}

function failed(err) {
  const said = (err && (err.stderr || err.message)) || String(err);
  vscode.window.showErrorMessage(said.replace(/^rb: /, "").trim());
}

/** Runs rb and returns what it printed. */
function rb(args, cwd) {
  const bin = vscode.workspace.getConfiguration("reviewBase").get("rbPath", "rb") || "rb";
  return new Promise((resolve, reject) => {
    execFile(
      bin,
      args,
      { cwd, maxBuffer: 64 * 1024 * 1024, env: { ...process.env, RB_NO_PROMPT: "1" } },
      (err, stdout, stderr) => {
        if (err) {
          err.stderr = stderr;
          return reject(err);
        }
        resolve(stdout);
      },
    );
  });
}

function activate(context) {
  new Extension(context).start();
}

function deactivate() {}

module.exports = { activate, deactivate };
