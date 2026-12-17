// `rb web --full` for real: rb downloads openvscode-server, checks it,
// installs the rb extension from RB_VSIX and serves VS Code for a review,
// which this opens in Chrome. Saves screenshots in $OUT as full-*.png.
//
//   RB=target/debug/rb RB_VSIX=dist/review-base.vsix CHROME=/usr/bin/google-chrome \
//     OUT=target/rb-web node crates/rb/web/test/full.mjs

import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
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
write("README.md", "# Widgets\n");
write("src/lib.rs", "pub fn workers() -> usize {\n    4\n}\n");
write("src/legacy.rs", "// The old way.\n");
git("add", "-A");
git("commit", "-q", "-m", "main");
git("checkout", "-q", "-b", "more");
write("src/lib.rs", "pub fn workers() -> usize {\n    8\n}\n");
write("src/auth.rs", "pub fn require(token: &str) {\n    assert!(!token.is_empty());\n}\n");
git("rm", "-q", "src/legacy.rs");
git("add", "-A");
git("commit", "-q", "-m", "more");
run("local", "--base", "main");
run("comment", "src/lib.rs:2", "--as", "Claude Code", "Eight matches the box this runs on.");

const web = spawn(rb, ["web", "--full", "--port", "0", "--no-open", "--lifeline", "--json"], {
  cwd: repo,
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
  const untrusted = await page.waitForFunction(
    () => [...document.querySelectorAll(".monaco-dialog-box button, .dialog-buttons a, .dialog-buttons button")].find((b) => /don't trust/i.test(b.textContent)),
    { timeout: 30000 },
  ).catch(() => null);
  if (untrusted) await untrusted.asElement()?.click();
  await page.evaluate(() => [...document.querySelectorAll(".explorer-item")].find((n) => n.textContent.trim() === "src")?.click());
  await page.waitForFunction(() => [...document.querySelectorAll(".explorer-item")].some((n) => n.textContent.trim() === "lib.rs"), { timeout: 30000 });
  await page.evaluate(() => [...document.querySelectorAll(".explorer-item")].find((n) => n.textContent.trim() === "lib.rs").click());
  // The agent's comment shows on its line, from the rb extension.
  await page.waitForFunction(() => document.body.innerText.includes("Eight matches the box this runs on."), { timeout: 60000 });
  await shot("a-comment-from-rb-in-restricted-mode");

  // Now the plain address works, from the cookie.
  const again = await page.goto(ready.url.replace(/\?.*/, "") + `?folder=${encodeURIComponent(repo)}`, { waitUntil: "load" });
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
