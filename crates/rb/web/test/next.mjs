// rb web --next, the new editor built with GPUI, in a real Chrome: it
// draws its window, reads the review through rb web's API and shows a new
// comment by itself, and with --terminal opens a shell in the review's
// folder. Saves screenshots in $OUT.
//
//   RB=target/debug/rb CHROME=/usr/bin/google-chrome OUT=target/rb-web node crates/rb/web/test/next.mjs
//
// rb has to be built with RB_WEB_DIST=target/web-rb (scripts/build-web.sh).

import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync, unlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import assert from "node:assert/strict";
import puppeteer from "puppeteer-core";

const rb = resolve(process.env.RB || "target/debug/rb");
const chrome = process.env.CHROME || "/usr/bin/google-chrome";
const out = resolve(process.env.OUT || "target/rb-web");
mkdirSync(out, { recursive: true });

const root = mkdtempSync(join(tmpdir(), "rb-web-next-"));
const env = {
  ...process.env,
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
write("src/lib.rs", "mod server;\nmod legacy;\n");
write("src/server.rs", "pub struct Server {\n    workers: usize,\n}\n\nimpl Server {\n    pub fn new() -> Server {\n        Server { workers: 4 }\n    }\n}\n");
write("src/legacy.rs", "pub fn serve() {}\n");
git("add", "-A");
git("commit", "-q", "-m", "main");
git("checkout", "-q", "-b", "auth");
write("src/lib.rs", "mod auth;\nmod server;\n");
write("src/server.rs", "pub struct Server {\n    workers: usize,\n}\n\nimpl Server {\n    pub fn new() -> Server {\n        Server { workers: 8 }\n    }\n}\n");
write("src/auth.rs", "pub fn require(token: &str) {\n    assert!(!token.is_empty());\n}\n");
unlinkSync(join(repo, "src/legacy.rs"));
git("add", "-A");
git("commit", "-q", "-m", "auth");
run("local", "--base", "main");
run("comment", "src/server.rs:7", "--as", "Claude Code", "Eight workers matches the box this runs on.");

const web = spawn(rb, ["web", "--next", "--terminal", "--port", "0", "--no-open", "--json"], {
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
  web.on("exit", (code) => fail(new Error(`rb web exited with ${code}`)));
});

const browser = await puppeteer.launch({
  executablePath: chrome,
  headless: true,
  // No GPU on CI: WebGL through SwiftShader.
  args: ["--no-sandbox", "--enable-unsafe-swiftshader", "--use-angle=swiftshader", "--ignore-gpu-blocklist"],
});
const errors = [];
const asked = [];
try {
  const page = await browser.newPage();
  await page.setViewport({ width: 1440, height: 860, deviceScaleFactor: 1 });
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  page.on("request", (r) => asked.push(new URL(r.url()).pathname + new URL(r.url()).search));
  const until = async (what, test, ms = 60000) => {
    const end = Date.now() + ms;
    while (!test()) {
      assert.ok(Date.now() < end, `timed out waiting for ${what}; asked for ${asked.join(", ")}`);
      await new Promise((r) => setTimeout(r, 200));
    }
  };

  await page.goto(ready.url, { waitUntil: "load" });
  await page.waitForSelector("canvas", { timeout: 60000 });
  await page.waitForFunction(() => !document.getElementById("loading"), { timeout: 60000 });
  // It opens the review, then its first change, both sides.
  await until("the review", () => asked.some((a) => a.startsWith("/api/review?r=")));
  // The first change here is a new file, so only its new side.
  await until("a file", () => asked.some((a) => a.startsWith("/api/file?r=widgets&p=src/auth.rs")));
  await new Promise((r) => setTimeout(r, 1500));
  await page.screenshot({ path: join(out, "next-01-opens-the-review.png") });

  // An agent's comment made while it's open makes it read the review again.
  const before = asked.filter((a) => a.startsWith("/api/review?r=")).length;
  run("comment", "src/auth.rs:2", "--as", "Claude Code", "An empty token should be a 401, not a panic.");
  await until("the review again", () => asked.filter((a) => a.startsWith("/api/review?r=")).length > before, 15000);
  await new Promise((r) => setTimeout(r, 1000));

  // ⇧⌘P (Ctrl+Shift+P here) opens the command palette.
  await page.mouse.click(720, 430);
  await page.keyboard.down("Control");
  await page.keyboard.down("Shift");
  await page.keyboard.press("KeyP");
  await page.keyboard.up("Shift");
  await page.keyboard.up("Control");
  await new Promise((r) => setTimeout(r, 1000));
  await page.screenshot({ path: join(out, "next-02-command-palette.png") });
  await page.keyboard.press("Escape");
  await new Promise((r) => setTimeout(r, 500));

  // ⌃` opens a shell on the right, in the review's folder.
  await page.keyboard.down("Control");
  await page.keyboard.press("Backquote");
  await page.keyboard.up("Control");
  await new Promise((r) => setTimeout(r, 2000));
  await page.keyboard.type("echo from-the-terminal > made-here.txt; ls src", { delay: 20 });
  await page.keyboard.press("Enter");
  const made = join(repo, "made-here.txt");
  await until("the shell to run the command", () => existsSync(made), 20000);
  assert.equal(readFileSync(made, "utf8").trim(), "from-the-terminal");
  await new Promise((r) => setTimeout(r, 1000));
  await page.screenshot({ path: join(out, "next-03-terminal.png") });

  // gpui skips an icon whose box is empty for a frame and says so; that
  // draws nothing wrong.
  const real = errors.filter((e) => !/favicon|can't render at a zero size/.test(e));
  assert.deepEqual(real, [], "no errors in the page");
  console.log("rb web --next: opened the review, read its files, followed a new comment and ran a shell in the review's folder.");
} finally {
  await browser.close();
  web.kill();
}
