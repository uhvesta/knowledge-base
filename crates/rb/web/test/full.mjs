// `rb web --full` for real: rb downloads VS Code's server (openvscode-server
// on Linux, code-server on a Mac), checks it,
// installs the rb extension from RB_VSIX and serves VS Code for a review,
// which this opens in Chrome. Saves screenshots in $OUT as full-*.png.
//
//   RB=target/debug/rb RB_VSIX=dist/review-base.vsix CHROME=/usr/bin/google-chrome \
//     OUT=target/rb-web node crates/rb/web/test/full.mjs

import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import assert from "node:assert/strict";
import puppeteer from "puppeteer-core";

const rb = resolve(process.env.RB || "target/debug/rb");
const chrome = process.env.CHROME || "/usr/bin/google-chrome";
const out = resolve(process.env.OUT || "target/rb-web");
assert.ok(process.env.RB_VSIX && existsSync(process.env.RB_VSIX), "set RB_VSIX to the extension");
mkdirSync(out, { recursive: true });

const root = mkdtempSync(join(tmpdir(), "rb-web-full-"));
const env = {
  ...process.env,
  RB_VSIX: resolve(process.env.RB_VSIX),
  HOME: join(root, "home"),
  RB_HOME: join(root, "rb"),
  RB_GITHUB_API: "off",
  GIT_CONFIG_NOSYSTEM: "1",
  GIT_CONFIG_GLOBAL: join(root, "home/.gitconfig"),
  GIT_AUTHOR_NAME: "Ada",
  GIT_AUTHOR_EMAIL: "ada@example.com",
  GIT_COMMITTER_NAME: "Ada",
  GIT_COMMITTER_EMAIL: "ada@example.com",
};
mkdirSync(env.HOME, { recursive: true });
const repo = join(root, "widgets");
const git = (...args) => execFileSync("git", args, { cwd: repo, env, stdio: "pipe" });
const run = (...args) => execFileSync(rb, args, { cwd: repo, env, encoding: "utf8" });
const write = (path, text) => {
  mkdirSync(dirname(join(repo, path)), { recursive: true });
  writeFileSync(join(repo, path), text);
};

mkdirSync(repo, { recursive: true });
git("init", "-q", "-b", "main");
write("README.md", "# Widgets\n\nA small API for widgets.\n");
write("src/lib.rs", "mod server;\nmod legacy;\n\npub fn workers() -> usize {\n    4\n}\n");
write("src/server.rs", "/// Serves the widgets API.\npub fn serve(addr: &str) {\n    let _ = addr;\n}\n");
write("src/legacy.rs", "// The old way of serving widgets.\npub fn serve() {\n    todo!()\n}\n");
write("docs/guide.md", "# Guide\n\nStart the server with `serve`.\n");
git("add", "-A");
git("commit", "-q", "-m", "main");
git("checkout", "-q", "-b", "auth");
write("src/lib.rs", "mod auth;\nmod server;\n\npub fn workers() -> usize {\n    8\n}\n");
write("src/auth.rs", "/// Checks a request's token.\npub fn require(token: &str) {\n    assert!(!token.is_empty(), \"a token is needed\");\n}\n");
git("rm", "-q", "src/legacy.rs");
git("add", "-A");
git("commit", "-q", "-m", "Require a token");
git("update-ref", "refs/pull/7/head", "auth");
git("checkout", "-q", "main");
git("checkout", "-q", "-b", "docs");
write("docs/guide.md", "# Guide\n\nStart the server with `serve`, then open /widgets.\n");
git("commit", "-qam", "Say where to look");
git("update-ref", "refs/pull/8/head", "docs");
git("checkout", "-q", "main");
const remote = `file://${repo}`;
const pr = (n) =>
  JSON.parse(execFileSync(rb, ["pr", String(n), "--repo", "acme/widgets", "--remote", remote, "--json"], { cwd: env.HOME, env, encoding: "utf8" }));
const seven = pr(7).review.path;
pr(8);
execFileSync(rb, ["comment", "src/lib.rs:5", "--as", "Claude Code", "Eight matches the box this runs on."], { cwd: seven, env });

const web = spawn(rb, ["web", "--full", "--port", "0", "--no-open", "--lifeline", "--json"], {
  cwd: seven,
  env,
  stdio: ["pipe", "pipe", "inherit"],
});
const ready = await new Promise((done, fail) => {
  let text = "";
  web.stdout.on("data", (d) => {
    text += d;
    if (text.includes("\n")) done(JSON.parse(text.split("\n")[0]));
  });
  web.on("exit", (code) => fail(new Error(`rb web --full exited with ${code}`)));
  setTimeout(() => fail(new Error("rb web --full didn't start in 5 minutes")), 300000);
});
console.log(`rb web --full: ${ready.url.replace(/tkn=[^&]+/, "tkn=…")}`);
assert.match(ready.url, /^http:\/\/127\.0\.0\.1:\d+\/\?tkn=[0-9a-f]{48}&folder=/);
const installed = readdirSync(join(env.RB_HOME, "openvscode/extensions"));
assert.ok(installed.some((d) => d.includes("review-base")), `the extension is installed: ${installed}`);

const browser = await puppeteer.launch({
  executablePath: chrome,
  headless: true,
  args: ["--no-sandbox", "--font-render-hinting=none"],
});
let step = 0;
try {
  const page = await browser.newPage();
  await page.setViewport({ width: 1440, height: 860, deviceScaleFactor: 2 });
  await page.emulateMediaFeatures([{ name: "prefers-color-scheme", value: "dark" }]);
  const shot = async (name) => {
    await new Promise((r) => setTimeout(r, 1500));
    step++;
    await page.screenshot({ path: join(out, `full-${String(step).padStart(2, "0")}-${name}.png`) });
  };

  // Without the token it's turned away.
  const bare = await page.goto(ready.url.replace(/\?.*/, ""), { waitUntil: "load" });
  assert.equal(bare.status(), 403, "no token, no VS Code");

  await page.goto(ready.url, { waitUntil: "load" });
  assert.ok(!page.url().includes("tkn="), "VS Code takes the token out of the address");
  await page.waitForSelector(".monaco-workbench", { timeout: 60000 });
  await shot("workbench");
  // The review's folder is open in the explorer.
  await page.waitForFunction(() => [...document.querySelectorAll(".explorer-item")].some((n) => n.textContent.includes("src")), {
    timeout: 60000,
  });
  await shot("explorer");
  // Reviewing someone's code, you'd keep the folder in Restricted Mode, and
  // the rb extension still works there.
  const untrusted = await page
    .waitForFunction(
      () => [...document.querySelectorAll(".monaco-dialog-box .monaco-button, .monaco-dialog-box button, .monaco-dialog-box a")].find((b) => /^\s*No\b/.test(b.textContent)),
      { timeout: 10000 },
    )
    .catch(() => null);
  if (untrusted) await untrusted.asElement()?.click();
  await page.waitForFunction(() => !document.querySelector(".monaco-dialog-box"), { timeout: 10000 }).catch(() => null);
  // A real click, as the explorer listens for the mouse.
  const item = async (name) => {
    const found = await page.evaluateHandle((name) => [...document.querySelectorAll(".explorer-item")].find((n) => n.textContent.trim() === name), name);
    await found.asElement()?.click();
    await new Promise((r) => setTimeout(r, 500));
  };
  const listed = (name) =>
    page.waitForFunction((name) => [...document.querySelectorAll(".explorer-item")].some((n) => n.textContent.trim() === name), { timeout: 30000 }, name);
  const optional = async (name, fn) => {
    try {
      await fn();
    } catch (err) {
      console.log(`tour step ${name} didn't finish: ${err.message}`);
    }
  };
  // VS Code's own shortcuts use ⌘ on a Mac and Ctrl elsewhere.
  const mod = process.platform === "darwin" ? "Meta" : "Control";
  const keys = async (...combo) => {
    for (const k of combo.slice(0, -1)) await page.keyboard.down(k);
    await page.keyboard.press(combo[combo.length - 1]);
    for (const k of combo.slice(0, -1).reverse()) await page.keyboard.up(k);
  };
  const palette = async (text, enter) => {
    await page.keyboard.press("F1");
    await page.waitForSelector(".quick-input-widget input", { visible: true, timeout: 10000 });
    await page.keyboard.type(text, { delay: 20 });
    await new Promise((r) => setTimeout(r, 1000));
    if (enter) await page.keyboard.press("Enter");
  };
  // Close the welcome page, so the screens show the work.
  await optional("close-welcome", () => palette("View: Close All Editors", true));
  await item("src");
  await listed("lib.rs");
  await item("docs");
  await optional("docs", () => listed("guide.md"));
  await shot("explorer-coloured-by-rb");

  // Open lib.rs the way a person would: Go to File.
  await keys(mod, "p");
  await page.waitForSelector(".quick-input-widget input", { visible: true, timeout: 10000 });
  await page.keyboard.type("src/lib.rs", { delay: 20 });
  await new Promise((r) => setTimeout(r, 1500));
  await page.keyboard.press("Enter");
  // The agent's comment shows on its line, from the rb extension.
  try {
    await page.waitForFunction(() => document.body.innerText.includes("Eight matches the box this runs on."), { timeout: 60000 });
  } catch (err) {
    await shot("comment-missing");
    console.log("rb comments says:", execFileSync(rb, ["comments", "--all", "--json", "--in", seven], { env }).toString());
    // What VS Code and the extension said, to see why.
    const walk = (dir) => readdirSync(dir).flatMap((n) => (statSync(join(dir, n)).isDirectory() ? walk(join(dir, n)) : [join(dir, n)]));
    for (const f of walk(join(env.RB_HOME, "openvscode")).filter((f) => f.endsWith(".log"))) {
      console.log(`--- ${f}`);
      console.log(readFileSync(f, "utf8").split("\n").slice(-60).join("\n"));
    }
    throw err;
  }
  await shot("a-comment-on-its-line");

  // Only the tree and the files: no activity bar and no chat panel.
  await optional("trimmed", async () => {
    const shown = await page.evaluate(() => {
      const visible = (sel) => [...document.querySelectorAll(sel)].some((e) => e.offsetWidth > 0 && e.offsetHeight > 0);
      return { activity: visible(".part.activitybar"), chat: visible(".part.auxiliarybar") };
    });
    console.log("visible parts", JSON.stringify(shown));
    if (shown.activity || shown.chat) throw new Error("the activity bar or the chat panel shows");
  });

  await optional("diff", async () => {
    await palette("Review: Open Changes Against Base", true);
    await page.waitForSelector(".monaco-diff-editor", { timeout: 20000 });
    await shot("changes-against-the-base");
  });
  await optional("source-control", async () => {
    await keys(mod, "Shift", "g");
    await page.waitForFunction(() => document.body.innerText.includes("acme/widgets#7"), { timeout: 20000 });
    await shot("source-control-review-list");
  });
  await optional("commands", async () => {
    await palette("Review: ", false);
    await shot("review-commands");
    await page.keyboard.press("Escape");
  });
  await optional("switch", async () => {
    await palette("Review: Open Review", true);
    await page.waitForFunction(() => document.body.innerText.includes("acme/widgets#8"), { timeout: 20000 });
    await shot("switch-between-reviews");
    await page.keyboard.press("Escape");
  });
  await optional("clear", async () => {
    await palette("Review: Mark Everything as Seen", true);
    await new Promise((r) => setTimeout(r, 2500));
    await keys(mod, "Shift", "e");
    await shot("everything-marked-as-seen");
  });

  // Now the plain address works, from the cookie.
  const again = await page.goto(ready.url.replace(/\?.*/, "") + `?folder=${encodeURIComponent(seven)}`, { waitUntil: "load" });
  assert.equal(again.status(), 200, "the cookie stands in for the token");
  await page.waitForSelector(".monaco-workbench", { timeout: 60000 });
  console.log(`ok: ${step} screens in ${out}`);
} finally {
  await browser.close();
  web.stdin.end();
  await new Promise((r) => setTimeout(r, 1000));
  web.kill();
  rmSync(root, { recursive: true, force: true });
}
